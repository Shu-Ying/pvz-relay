use super::*;
use rand::seq::SliceRandom;
use std::fmt::Write;

const VOTE_MS: u64 = 15_000;
const POOLS: [&[&str]; 3] = [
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
    tier: usize,
    candidates: [&'static str; 2],
    votes: [Option<usize>; 4],
    partner_votes: [Option<usize>; 4],
    deadline: Instant,
    selected: Option<usize>,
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
        let votes = if is_partner { &mut vote.partner_votes } else { &mut vote.votes };
        votes[seat - 1] = Some(choice);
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
        let Some(run) = &mut self.run else { return };
        let Some(tier) = run.enemy_hex_tier else {
            return;
        };

        if run.enemy_hex_vote.is_none() {
            if online.is_empty() || online.iter().any(|(_, member)| !member.enemy_hex_ready) {
                return;
            }
            let multiplayer = run.initial_multiplayer && online.len() > 1;
            let mut pool = POOLS[tier - 1]
                .iter()
                .copied()
                .filter(|id| {
                    !run.active_enemy_hexes.contains(id)
                        && (multiplayer || !matches!(*id, "relay_momentum" | "lethal_relay"))
                        && !(*id == "heavy_tenacity"
                            && run.active_enemy_hexes.contains(&"unyielding_march"))
                        && !(*id == "unyielding_march"
                            && run.active_enemy_hexes.contains(&"heavy_tenacity"))
                })
                .collect::<Vec<_>>();
            pool.shuffle(&mut rand::rng());
            let candidates = pool[..2].try_into().expect("two candidates per node");
            run.enemy_hex_vote = Some(EnemyHexVote {
                tier,
                candidates,
                votes: [None; 4],
                partner_votes: [None; 4],
                deadline: now + Duration::from_millis(VOTE_MS),
                selected: None,
            });
        }

        let vote = run.enemy_hex_vote.as_mut().expect("vote started");
        let partner_online = |member: &Member| {
            member.partner.as_ref().is_some_and(|partner| partner.online() && partner.coop_capable)
        };
        if vote.selected.is_some()
            || (now < vote.deadline
                && (online.is_empty()
                    || online.iter().any(|(index, member)| {
                        vote.votes[*index].is_none() || (partner_online(member) && vote.partner_votes[*index].is_none())
                    })))
        {
            return;
        }
        let mut totals = [0; 2];
        for (index, member) in online {
            let primary = vote.votes[index];
            let partner = if partner_online(member) { vote.partner_votes[index] } else { None };
            let choice = match (primary, partner) {
                (Some(a), Some(b)) if a != b => Some(if rand::random() { a } else { b }),
                _ => primary.or(partner),
            };
            if let Some(choice) = choice {
                totals[choice] += 1;
            }
        }
        let selected = match totals[0].cmp(&totals[1]) {
            std::cmp::Ordering::Greater => 0,
            std::cmp::Ordering::Less => 1,
            std::cmp::Ordering::Equal => rand::random_range(0..2),
        };
        vote.selected = Some(selected);
        let id = vote.candidates[selected];
        run.active_enemy_hexes.push(id);
        if id == "steel_reinforcement" {
            let mut rng = rand::rng();
            for stage in run.seats.iter_mut().flatten() {
                crate::stage::reinforce_stage_waves(&mut stage.waves, &mut rng);
                crate::stage::limit_wave_payloads(&mut stage.waves);
            }
        }
    }

    pub(super) fn append_enemy_hexes(&self, seat: SeatId, is_partner: bool, now: Instant, reply: &mut String) {
        let Some(run) = &self.run else { return };
        if let Some(tier) = run.enemy_hex_tier {
            writeln!(
                reply,
                "ENEMY_HEX_NODE {} {tier} {}",
                self.match_id,
                u8::from(self.member(seat).enemy_hex_ready)
            )
            .expect("string writer");
        }
        if let Some(vote) = &run.enemy_hex_vote {
            let [a, b] = vote.candidates;
            let stage = run.stage_index + 1;
            let remaining = vote
                .deadline
                .saturating_duration_since(now)
                .as_millis()
                .min(u128::from(VOTE_MS));
            writeln!(
                reply,
                "ENEMY_HEX_VOTE_START {} {stage} {} {a} {b} {VOTE_MS} {remaining}",
                self.match_id, vote.tier
            )
            .expect("string writer");
            write!(reply, "ENEMY_HEX_VOTE_UPDATE {}", self.match_id).expect("string writer");
            for (index, choice) in vote.votes.iter().enumerate() {
                let choice = if index + 1 == seat && is_partner { vote.partner_votes[index] } else { *choice };
                if let Some(choice) = choice.filter(|_| self.members[index].as_ref().is_some_and(Member::online)) {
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
