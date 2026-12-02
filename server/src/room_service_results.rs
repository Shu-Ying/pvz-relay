use std::{
    collections::BTreeMap,
    fmt::Write as _,
    time::{Duration, Instant},
};

use crate::room::{BreachId, Room, SeatId};

use super::{Phase, RoomState};

pub(super) const STAGE_CLEAR_DISPLAY: Duration = Duration::from_millis(2500);
pub(super) const DEFEAT_SCENE_DISPLAY: Duration = Duration::from_secs(11);
pub(super) const RUN_RESULTS_DISPLAY: Duration = Duration::from_secs(10);
pub(super) const DEFEAT_REPORT_WINDOW: Duration = Duration::from_millis(1500);

#[derive(Default)]
struct ResultRow {
    name: String,
    opted_in: bool,
    damage: u64,
    sun: u64,
    cards: u64,
    epoch: u64,
    local_damage: u64,
}

#[derive(Clone, Copy)]
pub(super) enum FinishReport {
    StageClear,
    AwaitingDamage { until: Instant, seats: u8 },
    Terminal,
}

#[derive(Default)]
pub(super) struct RunResults {
    rows: BTreeMap<SeatId, ResultRow>,
    ice_damage: BTreeMap<(SeatId, BreachId), u64>,
    enhanced: Option<bool>,
    pub(super) finish: Option<FinishReport>,
    pub(super) defeat_scene_until: Option<Instant>,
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
        self.defeat_scene_until = None;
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

    fn report_local_damage(&mut self, seat: SeatId, cumulative: u64) {
        let row = self.rows.get_mut(&seat).expect("active participant");
        let delta = cumulative.saturating_sub(row.local_damage);
        row.local_damage += delta;
        row.damage = row.damage.saturating_add(delta);
    }

    fn attribute_remote_damage(&mut self, owner: SeatId, amount: u64) -> Option<()> {
        let row = self.rows.get_mut(&owner)?;
        row.damage = row.damage.saturating_add(amount);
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
        let Some(FinishReport::AwaitingDamage { until, seats }) = run.results.finish else {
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
        let awaiting = seats & online;
        if awaiting != 0 && now < until {
            run.results.finish = Some(FinishReport::AwaitingDamage {
                until,
                seats: awaiting,
            });
            return;
        }
        if let Some(scene_end) = run.results.defeat_scene_until
            && now < scene_end
        {
            run.results.finish = Some(FinishReport::AwaitingDamage { until, seats: 0 });
            return;
        }
        run.results.finish = Some(FinishReport::Terminal);
        self.phase = Phase::Finished {
            until: run
                .results
                .defeat_scene_until
                .unwrap_or_else(|| now.min(until))
                + RUN_RESULTS_DISPLAY,
            result: 'D',
        };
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
        let (Phase::Finished { until, result }, Some(finish)) = (self.phase, &results.finish)
        else {
            return;
        };
        let (kind, deadline) = match finish {
            FinishReport::StageClear => ('S', until),
            FinishReport::AwaitingDamage { until, .. } => (
                'P',
                results
                    .defeat_scene_until
                    .filter(|_| defeat_scene)
                    .unwrap_or(*until),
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
            && results.defeat_scene_until.is_some()
            && let Some((from, kind, row)) = self.combat.as_ref().and_then(Room::defeat_zombie)
        {
            writeln!(reply, "DEFEATSCENE {from} {kind} {row}").expect("string writer");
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
            ["CLEAR", _, _, _]
                | [
                    "DAMAGE" | "DMGREBUILD" | "DAMAGEDONE" | "BURNDAMAGE" | "ICEDAMAGE",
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
        let results = &mut self.run.as_mut()?.results;
        let awaiting = match results.finish {
            Some(FinishReport::AwaitingDamage { seats, .. }) => seats & seat_bit(seat) != 0,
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
                results.report_local_damage(seat, cumulative.parse().ok()?);
                "OK\n".into()
            }
            ["DAMAGEDONE", generation, cumulative] if awaiting && valid_epoch(generation) => {
                results.report_local_damage(seat, cumulative.parse().ok()?);
                if let Some(FinishReport::AwaitingDamage { seats, .. }) = &mut results.finish {
                    *seats &= !seat_bit(seat);
                }
                "OK\n".into()
            }
            ["CLEAR", revision, generation, cumulative]
                if playing && all_online && valid_epoch(generation) =>
            {
                let (revision, cumulative) = (revision.parse().ok()?, cumulative.parse().ok()?);
                self.combat.as_mut()?.report_clear(seat, revision).ok()?;
                results.report_local_damage(seat, cumulative);
                "OK\n".into()
            }
            [
                "BURNDAMAGE",
                generation,
                from,
                sequence,
                source,
                owner,
                cumulative,
            ] if valid_epoch(generation) => {
                let id = BreachId {
                    seat: from.parse().ok()?,
                    sequence: sequence.parse().ok()?,
                };
                let owner = owner.parse().ok()?;
                if !results.rows.contains_key(&owner) {
                    return None;
                }
                let delta = self
                    .combat
                    .as_mut()?
                    .record_remote_burn_damage(
                        seat,
                        id,
                        source.parse().ok()?,
                        owner,
                        cumulative.parse().ok()?,
                    )
                    .ok()?;
                results.attribute_remote_damage(owner, delta)?;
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
                results.attribute_remote_damage(owner, delta)?;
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
