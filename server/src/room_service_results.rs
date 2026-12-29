use std::{
    collections::BTreeMap,
    fmt::Write as _,
    time::{Duration, Instant},
};

use crate::room::{BreachId, Room, SeatId};

use super::{Phase, RoomState};

pub(super) const STAGE_CLEAR_DISPLAY: Duration = Duration::from_secs(5);
pub(super) const DEFEAT_SCENE_DISPLAY: Duration = Duration::from_secs(11);
pub(super) const RUN_RESULTS_DISPLAY: Duration = Duration::from_secs(10);
pub(super) const DEFEAT_REPORT_WINDOW: Duration = Duration::from_millis(1500);

#[derive(Default)]
pub(super) struct ResultRow {
    pub(super) name: String,
    pub(super) opted_in: bool,
    pub(super) damage: u64,
    pub(super) sun: u64,
    pub(super) cards: u64,
    pub(super) epoch: u64,
    pub(super) local_damage: u64,
}

#[derive(Clone, Copy)]
pub(super) enum FinishReport {
    StageClear,
    DefeatPending { damage_until: Instant, seats: u8 },
    Terminal,
}

pub(super) struct DefeatScene {
    pub(super) seat: SeatId,
    pub(super) kind: u32,
    pub(super) row: u8,
    pub(super) until: Instant,
}

#[derive(Default)]
pub(super) struct RunResults {
    pub(super) rows: BTreeMap<SeatId, ResultRow>,
    pub(super) ice_damage: BTreeMap<(SeatId, BreachId), u64>,
    pub(super) enhanced: Option<bool>,
    pub(super) finish: Option<FinishReport>,
    pub(super) defeat_scene: Option<DefeatScene>,
}

impl RunResults {
    pub(super) fn new(members: impl Iterator<Item = (SeatId, String, bool)>) -> Self {
        Self {
            rows: members
                .map(|(seat, name, opted_in)| {
                    (
                        seat,
                        ResultRow {
                            name,
                            opted_in,
                            ..ResultRow::default()
                        },
                    )
                })
                .collect(),
            ..Self::default()
        }
    }

    pub(super) fn use_enhanced_finish(&mut self) -> bool {
        // Decide once for the run so late negotiation cannot change stage timing midway.
        *self
            .enhanced
            .get_or_insert_with(|| self.rows.values().all(|row| row.opted_in))
    }

    pub(super) fn prepare_stage(&mut self) {
        self.ice_damage.clear();
        self.finish = None;
        self.defeat_scene = None;
        for row in self.rows.values_mut() {
            row.epoch = 1;
            row.local_damage = 0;
        }
    }

    pub(super) fn count_confirmed_support(&mut self, combat: &Room) {
        for (&seat, row) in &mut self.rows {
            let (sun, cards) = combat.confirmed_support(seat);
            row.sun = row.sun.saturating_add(sun);
            row.cards = row.cards.saturating_add(cards);
        }
    }

    pub(super) fn record_boss_damage(&mut self, seat: SeatId, amount: u64) {
        if let Some(row) = self.rows.get_mut(&seat) {
            row.damage = row.damage.saturating_add(amount);
        }
    }

    fn report_local_damage(&mut self, seat: SeatId, cumulative: u64, count_into_total: bool) {
        let row = self.rows.get_mut(&seat).expect("active participant");
        let delta = cumulative.saturating_sub(row.local_damage);
        row.local_damage += delta;
        if count_into_total {
            row.damage = row.damage.saturating_add(delta);
        }
    }

    fn attribute_remote_damage(&mut self, owner: SeatId, amount: u64, count_into_total: bool) -> Option<()> {
        let row = self.rows.get_mut(&owner)?;
        if count_into_total {
            row.damage = row.damage.saturating_add(amount);
        }
        Some(())
    }
}

fn seat_bit(seat: SeatId) -> u8 {
    1 << (seat - 1)
}

impl RoomState {
    pub(super) fn enable_results_for(&mut self, seat: SeatId) {
        self.member_mut(seat).results_capable = true;
        if let Some(run) = &mut self.run {
            run.results
                .rows
                .get_mut(&seat)
                .expect("active participant")
                .opted_in = true;
        }
    }

    pub(super) fn update_defeat_report(&mut self, now: Instant) {
        let Some(run) = &mut self.run else { return };
        let Some(FinishReport::DefeatPending { damage_until, seats }) = run.results.finish else {
            return;
        };
        let online = self
            .members
            .iter()
            .enumerate()
            .fold(0, |mask, (index, member)| {
                if member.as_ref().is_some_and(super::Member::online) {
                    mask | seat_bit(index + 1)
                } else {
                    mask
                }
            });
        let seats = if now < damage_until { seats & online } else { 0 };
        let scene_until = run.results.defeat_scene.as_ref().map(|scene| scene.until);
        if seats != 0 || scene_until.is_some_and(|until| now < until) {
            run.results.finish = Some(FinishReport::DefeatPending { damage_until, seats });
            return;
        }
        run.results.finish = Some(FinishReport::Terminal);
        self.phase = Phase::Finished {
            until: scene_until.unwrap_or_else(|| now.min(damage_until)) + RUN_RESULTS_DISPLAY,
            result: 'D',
        };
        if self.settings.game_mode == crate::stage::GameMode::Score && !run.score_terminal_finalized {
            run.score_terminal_finalized = true;
            #[cfg(feature = "online-server")]
            {
                self.finish_speedrun_stage(now, 'D');
                self.end_stats(now, "lose");
            }
        }
    }

    pub(super) fn result_capable_online_seats(&self) -> u8 {
        self.members
            .iter()
            .enumerate()
            .fold(0, |mask, (index, member)| {
                if member
                    .as_ref()
                    .is_some_and(|member| member.results_capable && member.online())
                {
                    mask | seat_bit(index + 1)
                } else {
                    mask
                }
            })
    }

    pub(super) fn append_results(
        &self,
        seat: SeatId,
        defeat_scene: bool,
        now: Instant,
        reply: &mut String,
    ) {
        let Some(run) = &self.run else {
            reply.push_str("RESULTCAP 0 0\n");
            return;
        };
        let results = &run.results;
        let row = results.rows.get(&seat).expect("active participant");
        writeln!(reply, "RESULTCAP {} {}", row.epoch, row.local_damage).expect("string writer");
        self.append_finish(defeat_scene, now, reply);
    }

    pub(super) fn append_finish(&self, defeat_scene: bool, now: Instant, reply: &mut String) {
        let Some(run) = &self.run else {
            return;
        };
        let results = &run.results;
        let (Phase::Finished { until, result }, Some(finish)) = (self.phase, &results.finish)
        else {
            return;
        };
        let (kind, deadline) = match finish {
            FinishReport::StageClear => ('S', until),
            FinishReport::DefeatPending { damage_until, .. } => (
                'P',
                results
                    .defeat_scene
                    .as_ref()
                    .filter(|_| defeat_scene)
                    .map_or(*damage_until, |scene| scene.until),
            ),
            FinishReport::Terminal => (result, until),
        };
        writeln!(
            reply,
            "RESULTS {kind} {}",
            deadline.saturating_duration_since(now).as_millis()
        )
        .expect("string writer");
        if defeat_scene
            && let Some(scene) = &results.defeat_scene
        {
            writeln!(reply, "DEFEATSCENE {} {} {}", scene.seat, scene.kind, scene.row)
                .expect("string writer");
        }
        if matches!(finish, FinishReport::Terminal) {
            for (&seat, row) in &results.rows {
                writeln!(
                    reply,
                    "RESULTROW {seat} {} {} {} {}",
                    row.name, row.damage, row.sun, row.cards
                )
                .expect("string writer");
            }
        }
    }

    pub(super) fn handle_results_command(
        &mut self,
        seat: SeatId,
        match_id: &str,
        fields: &[&str],
        now: Instant,
    ) -> Option<String> {
        if !matches!(
            fields,
            ["CLEAR", _, _, _] | ["CLEAR", _, _, _, _]
                | [
                    "DAMAGE" | "DMGREBUILD" | "DAMAGEDONE" | "BURNDAMAGE" | "PYRODAMAGE" | "ICEDAMAGE",
                    ..
                ]
        ) {
            return None;
        }
        Some(
            self.try_results_command(seat, match_id, fields, now)
                .unwrap_or_else(|| "RETRY\n".into()),
        )
    }

    fn try_results_command(
        &mut self,
        seat: SeatId,
        match_id: &str,
        fields: &[&str],
        now: Instant,
    ) -> Option<String> {
        self.require_match(match_id).ok()?;
        let playing = self.phase == Phase::Playing;
        let all_online = self.members.iter().flatten().all(super::Member::online);
        let count_into_total = self.settings.game_mode == crate::stage::GameMode::Score;
        let run = self.run.as_mut()?;
        let results = &mut run.results;
        let awaiting = match results.finish {
            Some(FinishReport::DefeatPending { damage_until, seats }) => {
                now < damage_until && seats & seat_bit(seat) != 0
            }
            _ => false,
        };
        if !playing && !awaiting {
            return None;
        }
        let epoch = results.rows.get(&seat)?.epoch;
        let valid_epoch = |value: &str| value.parse::<u64>() == Ok(epoch);
        let reply = match *fields {
            ["DMGREBUILD", expected] if playing => {
                let expected = expected
                    .parse::<u64>()
                    .ok()
                    .filter(|expected| *expected != 0)?;
                let row = results.rows.get_mut(&seat)?;
                let next = expected.checked_add(1)?;
                if epoch == expected {
                    row.epoch = next;
                }
                if row.epoch != next {
                    return None;
                }
                format!("DMGBASE {} {}\n", row.epoch, row.local_damage)
            }
            ["DAMAGE", generation, cumulative] if valid_epoch(generation) => {
                results.report_local_damage(seat, cumulative.parse().ok()?, count_into_total);
                "OK\n".into()
            }
            ["DAMAGEDONE", generation, cumulative] if awaiting && valid_epoch(generation) => {
                results.report_local_damage(seat, cumulative.parse().ok()?, count_into_total);
                if let Some(FinishReport::DefeatPending { seats, .. }) = &mut results.finish {
                    *seats &= !seat_bit(seat);
                }
                "OK\n".into()
            }
            ["CLEAR", revision, generation, cumulative]
                if playing && all_online && valid_epoch(generation) =>
            {
                let (revision, cumulative) = (revision.parse().ok()?, cumulative.parse().ok()?);
                self.combat.as_mut()?.report_clear(seat, revision).ok()?;
                results.report_local_damage(seat, cumulative, count_into_total);
                "OK\n".into()
            }
            ["CLEAR", revision, generation, cumulative, sunflower]
                if playing && all_online && valid_epoch(generation)
                    && run.mutators.active_mutator_id() == Some(super::PROTECT_SUNFLOWER) =>
            {
                let (revision, cumulative) = (revision.parse().ok()?, cumulative.parse().ok()?);
                let alive = match sunflower {
                    "1" => true,
                    "0" => false,
                    _ => return None,
                };
                self.combat.as_mut()?.report_clear(seat, revision).ok()?;
                if alive {
                    run.sunflower_survivors |= seat_bit(seat);
                } else {
                    run.sunflower_survivors &= !seat_bit(seat);
                }
                results.report_local_damage(seat, cumulative, count_into_total);
                "OK\n".into()
            }
            [
                action @ ("BURNDAMAGE" | "PYRODAMAGE"),
                generation,
                from,
                sequence,
                source,
                owner,
                cumulative,
                ref tail @ ..,
            ] if valid_epoch(generation) => {
                let id = BreachId {
                    seat: from.parse().ok()?,
                    sequence: sequence.parse().ok()?,
                };
                let owner = owner.parse().ok()?;
                if !results.rows.contains_key(&owner) {
                    return None;
                }
                let combat = self.combat.as_mut()?;
                let source = source.parse().ok()?;
                let cumulative = cumulative.parse().ok()?;
                let delta = match (action, tail) {
                    ("PYRODAMAGE", []) => combat.record_remote_pyro_damage(seat, id, source, owner, cumulative, None),
                    ("PYRODAMAGE", [reaction, target]) => {
                        let derived = Some((reaction.parse().ok()?, target.parse().ok()?));
                        combat.record_remote_pyro_damage(seat, id, source, owner, cumulative, derived)
                    }
                    ("BURNDAMAGE", []) => combat.record_remote_burn_damage(seat, id, source, owner, cumulative),
                    _ => return None,
                }.ok()?;
                results.attribute_remote_damage(owner, delta, count_into_total)?;
                "OK\n".into()
            }
            ["ICEDAMAGE", generation, owner, sequence, cumulative] if valid_epoch(generation) => {
                let owner = owner.parse().ok()?;
                let id = BreachId {
                    seat: owner,
                    sequence: sequence.parse().ok()?,
                };
                if owner == seat || !self.ice_cast_receipts.contains_key(&id) {
                    return None;
                }
                let accepted = results.ice_damage.entry((seat, id)).or_default();
                let delta = cumulative.parse::<u64>().ok()?.saturating_sub(*accepted);
                *accepted += delta;
                results.attribute_remote_damage(owner, delta, count_into_total)?;
                "OK\n".into()
            }
            _ => return None,
        };
        self.enable_results_for(seat);
        self.update_result(now);
        self.update_defeat_report(now);
        Some(reply)
    }
}
