use super::*;
use rand::seq::SliceRandom;
use std::fmt::Write;

const VOTE_MS: u64 = 15_000;
pub(crate) const POOLS: [&[&str]; 3] = [
    &[
        "thick_hide",
        "reinforced_plating",
        "forced_march",
        "razor_bite",
        "elemental_ward",
    ],
    &[
        "heavy_tenacity",
        "low_hp_frenzy",
        "anti_magnet_rivets",
        "deflective_armor",
        "corrosive_deathrattle",
        "emergency_barrier",
        "jack_death_box",
        "armor_relay",
    ],
    &[
        "damage_cap",
        "unyielding_march",
        "nano_repair",
        "steel_reinforcement",
        "gargantuar_ally_throw",
    ],
];
#[cfg_attr(not(feature = "online-server"), allow(dead_code))]
pub(super) const LEGACY_POOLS: [&[&str]; 3] = [
    &[
        "thick_hide",
        "reinforced_plating",
        "forced_march",
        "razor_bite",
        "elemental_ward",
        "relay_momentum",
    ],
    &[
        "heavy_tenacity",
        "low_hp_frenzy",
        "anti_magnet_rivets",
        "deflective_armor",
        "corrosive_deathrattle",
        "emergency_barrier",
        "jack_death_box",
        "armor_relay",
    ],
    &[
        "damage_cap",
        "unyielding_march",
        "nano_repair",
        "lethal_relay",
        "steel_reinforcement",
        "gargantuar_ally_throw",
    ],
];

pub(super) fn tier_at(
    difficulty: Difficulty,
    _stages: &[StageConfig],
    index: usize,
) -> Option<usize> {
    let regular = index + 1;
    let nodes: &[(usize, usize)] = match difficulty {
        Difficulty::Fast => &[(3, 1), (5, 2)],
        Difficulty::Normal => &[(3, 1), (5, 2), (7, 3)],
        Difficulty::Hard => &[(3, 1), (6, 2), (9, 3)],
        Difficulty::Extreme => &[(3, 1), (5, 2), (8, 2), (10, 3), (12, 3)],
    };
    nodes
        .iter()
        .find_map(|&(stage, tier)| (stage == regular).then_some(tier))
}

pub(super) struct EnemyHexVote {
    pub(super) tier: usize,
    pub(super) candidates: [&'static str; 2],
    pub(super) votes: BTreeMap<u64, usize>,
    pub(super) deadline: Instant,
    pub(super) selected: Option<usize>,
}

fn online_voters(members: &[Option<Member>]) -> impl Iterator<Item = u64> + '_ {
    members.iter().flatten().flat_map(|primary| {
        let partner = primary.partner.as_deref().filter(|p| p.coop_capable && !p.coop_departed);
        std::iter::once(primary).chain(partner).filter(|m| m.online()).map(|m| m.id)
    })
}

impl RoomState {
    pub(super) fn enemy_hex_blocks_pick(&self) -> bool {
        self.run.as_ref().is_some_and(|run| {
            run.enemy_hex_tier.is_some()
                && run
                    .enemy_hex_vote
                    .as_ref()
                    .is_none_or(|vote| vote.selected.is_none())
        })
    }

    pub(super) fn enemy_hex_ready(&mut self, seat: SeatId, now: Instant) -> Result<(), RoomError> {
        if self.phase != Phase::Choosing
            || self
                .run
                .as_ref()
                .is_none_or(|run| run.enemy_hex_tier.is_none())
            || self
                .member(seat)
                .augments
                .iter()
                .any(|slot| slot.draft.status == 0)
        {
            return Err("READY");
        }
        self.member_mut(seat).enemy_hex_ready = true;
        self.tick_enemy_hex(now);
        Ok(())
    }

    pub(super) fn cast_enemy_hex(
        &mut self,
        seat: SeatId,
        id: &str,
        now: Instant,
    ) -> Result<(), RoomError> {
        self.cast_enemy_hex_for_player(seat, id, now, false)
    }

    pub(super) fn cast_enemy_hex_for_player(
        &mut self,
        seat: SeatId,
        id: &str,
        now: Instant,
        is_partner: bool,
    ) -> Result<(), RoomError> {
        if self.phase != Phase::Choosing {
            return Err("STARTED");
        }
        if !self.member(seat).enemy_hex_ready {
            return Err("READY");
        }
        let primary = self.member(seat);
        let player_id = if is_partner {
            primary.partner.as_deref().ok_or("COOP_ROLE")?.id
        } else {
            primary.id
        };
        self.tick_enemy_hex(now);
        let vote = self
            .run
            .as_mut()
            .and_then(|run| run.enemy_hex_vote.as_mut())
            .ok_or("READY")?;
        let choice = vote
            .candidates
            .iter()
            .position(|candidate| *candidate == id)
            .ok_or("INVALID")?;
        if vote.selected.is_some() {
            return Ok(());
        }
        vote.votes.insert(player_id, choice);
        self.tick_enemy_hex(now);
        Ok(())
    }

    pub(super) fn tick_enemy_hex(&mut self, now: Instant) {
        if self.phase != Phase::Choosing {
            return;
        }
        let online = self
            .members
            .iter()
            .enumerate()
            .filter_map(|(index, member)| {
                member
                    .as_ref()
                    .filter(|member| member.online())
                    .map(|member| (index, member))
            })
            .collect::<Vec<_>>();
        if self.run.as_ref().is_none_or(|run|run.enemy_hex_tier.is_none()) {return;}
        let cfg = self.corruption_config();
        let Some(run) = &mut self.run else { return };
        let Some(tier) = run.enemy_hex_tier else {
            return;
        };

        if run.enemy_hex_vote.is_none() {
            if online.is_empty() || online.iter().any(|(_, member)| !member.enemy_hex_ready) {
                return;
            }
            let mut pool = POOLS[tier - 1]
                .iter()
                .copied()
                .filter(|id| {
                    online.iter().any(|(_,m)|cfg.vote_ok(id,cfg.resolve(&m.personal_corruptions)))
                        && !run.active_enemy_hexes.contains(id)
                        && !(*id == "heavy_tenacity"
                            && run.active_enemy_hexes.contains(&"unyielding_march"))
                        && !(*id == "unyielding_march"
                            && run.active_enemy_hexes.contains(&"heavy_tenacity"))
                })
                .collect::<Vec<_>>();
            if pool.len() < 2 {
                run.enemy_hex_tier = None;
                #[cfg(feature = "online-server")]
                self.try_build_stage_checkpoint();
                return;
            }
            pool.shuffle(&mut rand::rng());
            let candidates: [&'static str; 2] = pool[..2].try_into().expect("two candidates per node");
            #[cfg(feature = "online-server")]
            if let Some(stats) = &mut self.stats {
                stats.offer(now, 4, 0, &candidates, None, 0);
            }
            run.enemy_hex_vote = Some(EnemyHexVote {
                tier,
                candidates,
                votes: BTreeMap::new(),
                deadline: now + Duration::from_millis(VOTE_MS),
                selected: None,
            });
        }

        let vote = run.enemy_hex_vote.as_mut().expect("vote started");
        if vote.selected.is_some() {
            return;
        }
        let voters = online_voters(&self.members).collect::<BTreeSet<_>>();
        if now < vote.deadline && (voters.is_empty() || voters.iter().any(|id| !vote.votes.contains_key(id))) {
            return;
        }
        // Freeze the ballots used in the result, even if a player disconnects afterwards.
        vote.votes.retain(|id, _| voters.contains(id));
        let mut totals = [0; 2];
        for &choice in vote.votes.values() {
            totals[choice] += 1;
        }
        let selected = match totals[0].cmp(&totals[1]) {
            std::cmp::Ordering::Greater => 0,
            std::cmp::Ordering::Less => 1,
            std::cmp::Ordering::Equal => rand::random_range(0..2),
        };
        vote.selected = Some(selected);
        let id = vote.candidates[selected];
        #[cfg(feature = "online-server")]
        if let Some(stats) = &mut self.stats {
            stats.offer(now, 4, 0, &vote.candidates, Some(id), 0);
        }
        run.active_enemy_hexes.push(id);
        if id == "steel_reinforcement" {
            #[cfg(feature = "online-server")]
            if !run.cloud.run_id.is_empty() {
                super::reinforce_vote(run);
                self.try_build_stage_checkpoint();
                return;
            }
            let mut rng = rand::rng();
            for stage in run.seats.iter_mut().flatten() {
                crate::stage::reinforce_stage_waves(&mut stage.waves, &mut rng);
                crate::stage::limit_wave_payloads(&mut stage.waves);
            }
        }
        #[cfg(feature = "online-server")]
        self.try_build_stage_checkpoint();
    }

    pub(super) fn append_enemy_hexes(&self, seat: SeatId, is_partner: bool, now: Instant, reply: &mut String) {
        let Some(run) = &self.run else { return };
        #[cfg(feature = "online-server")]
        let restored = run.cloud.restored;
        #[cfg(not(feature = "online-server"))]
        let restored = false;
        if !restored && let Some(tier) = run.enemy_hex_tier {
            writeln!(
                reply,
                "ENEMY_HEX_NODE {} {tier} {}",
                self.match_id,
                u8::from(self.member(seat).enemy_hex_ready)
            )
            .expect("string writer");
        }
        if !restored && run.enemy_hex_tier.is_none() && self.member(seat).enemy_hex_ready {
            writeln!(reply, "ENEMY_HEX_NODE {} 0 0", self.match_id).expect("string writer");
        }
        if !restored && let Some(vote) = &run.enemy_hex_vote {
            let [a, b] = vote.candidates;
            let stage = run.stage_index + 1;
            let remaining = vote
                .deadline
                .saturating_duration_since(now)
                .as_millis()
                .min(u128::from(VOTE_MS));
            // Older clients ignore the optional tail and read their seat projection below.
            write!(
                reply,
                "ENEMY_HEX_VOTE_START {} {stage} {} {a} {b} {VOTE_MS} {remaining} PLAYERS",
                self.match_id, vote.tier
            )
            .expect("string writer");
            let voters = online_voters(&self.members).collect::<BTreeSet<_>>();
            for (id, choice) in &vote.votes {
                if vote.selected.is_some() || voters.contains(id) {
                    write!(reply, " {id}:{choice}").expect("string writer");
                }
            }
            writeln!(reply).expect("string writer");
            write!(reply, "ENEMY_HEX_VOTE_UPDATE {}", self.match_id).expect("string writer");
            for (index, member) in self.members.iter().enumerate() {
                let Some(primary) = member else { continue };
                let player = if index + 1 == seat && is_partner {
                    primary.partner.as_deref().unwrap_or(primary)
                } else {
                    primary
                };
                if let Some(&choice) = vote.votes.get(&player.id).filter(|_| player.online()) {
                    write!(reply, " {}:{}", index + 1, vote.candidates[choice])
                        .expect("string writer");
                }
            }
            reply.push('\n');
            if let Some(selected) = vote.selected {
                write!(
                    reply,
                    "ENEMY_HEX_VOTE_RESULT {} {}",
                    self.match_id, vote.candidates[selected]
                )
                .expect("string writer");
                for id in &run.active_enemy_hexes {
                    write!(reply, " {id}").expect("string writer");
                }
                reply.push('\n');
            }
        }
        write!(reply, "ACTIVE_ENEMY_HEXES {}", self.match_id).expect("string writer");
        for id in &run.active_enemy_hexes {
            write!(reply, " {id}").expect("string writer");
        }
        reply.push('\n');
    }
}
