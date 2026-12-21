use super::{names, unix};
use crate::room::Room;
use std::{collections::HashMap, time::Instant};

pub struct Stage {
    pub level: &'static str,
    start: Instant,
    pub duration: u64,
    pub result: Option<&'static str>,
    pub killer: Option<&'static str>,
}
pub struct Choice {
    pub stage: usize,
    pub round: usize,
    pub enemy: bool,
    pub id: &'static str,
    pub tier: u8,
    pub decision: Option<u64>,
}
#[derive(Default)]
pub struct Seat {
    pub sun: u64,
    pub cards: u64,
    pub leaks: u64,
}
struct Draft {
    start: Instant,
    round: usize,
    slots: [Option<usize>; 3],
}
pub struct MatchStatsEvent {
    pub id: uuid::Uuid,
    pub started: i64,
    pub ended: i64,
    start: Instant,
    pub duration: u64,
    pub hash: String,
    pub difficulty: u8,
    pub coop: usize,
    pub is_score_mode: bool,
    pub seats: [Option<Seat>; 4],
    pub stages: Vec<Stage>,
    pub choices: Vec<Choice>,
    pub outputs: Vec<(u8, u8, &'static str)>,
    pub mowers: Option<u32>,
    pub result: &'static str,
    drafts: HashMap<(usize, usize), Draft>,
    rounds: [usize; 5],
}
impl MatchStatsEvent {
    pub fn new(now: Instant, hash: &str, difficulty: u8, coop: usize, occupied: [bool; 4]) -> Self {
        Self {
            id: uuid::Uuid::new_v4(),
            started: unix(),
            ended: 0,
            start: now,
            duration: 0,
            hash: hash.chars().take(8).collect(),
            difficulty,
            coop,
            is_score_mode: false,
            seats: occupied.map(|b| b.then(Seat::default)),
            stages: vec![],
            choices: vec![],
            outputs: vec![],
            mowers: None,
            result: "error",
            drafts: HashMap::new(),
            rounds: [0; 5],
        }
    }
    pub fn stage(&mut self, now: Instant, level: &'static str) {
        self.drafts.clear();
        self.stages.push(Stage {
            start: now,
            level,
            duration: 0,
            result: None,
            killer: None,
        });
    }
    pub fn output(&mut self, source: u8, target: u8, id: &str) {
        if let Some((id, _)) = names::perk(id) {
            self.outputs.push((source, target, id));
        }
    }
    // Only called on accepted revisions. A refresh changes exactly one slot.
    pub fn offer(
        &mut self,
        now: Instant,
        seat: usize,
        slot: usize,
        options: &[&str],
        selected: Option<&str>,
        tier: u8,
    ) {
        let enemy = seat == 4;
        let draft = self.drafts.entry((seat, slot)).or_insert_with(|| {
            self.rounds[seat] += 1;
            Draft {
                start: now,
                round: self.rounds[seat],
                slots: [None; 3],
            }
        });
        for (pos, id) in options.iter().take(3).enumerate() {
            let Some(id) = (if enemy {
                super::names::enemy(id)
            } else {
                names::perk(id).map(|p| p.0)
            }) else {
                draft.slots[pos] = None;
                continue;
            };
            if draft.slots[pos].is_none_or(|i| self.choices[i].id != id) {
                if self.choices.len() >= 4096 {
                    continue;
                }
                draft.slots[pos] = Some(self.choices.len());
                self.choices.push(Choice {
                    stage: self.stages.len(),
                    round: draft.round,
                    enemy,
                    tier,
                    id,
                    decision: None,
                });
            }
            if selected == Some(id)
                && let Some(i) = draft.slots[pos]
            {
                self.choices[i].decision =
                    Some(now.saturating_duration_since(draft.start).as_millis() as u64);
            }
        }
    }
    pub fn end_stage(&mut self, now: Instant, result: &'static str, room: Option<&Room>) {
        let Some(s) = self.stages.last_mut() else {
            return;
        };
        if s.result.is_some() {
            return;
        }
        s.duration = now.saturating_duration_since(s.start).as_secs();
        s.result = Some(result);
        if let Some(room) = room {
            if result == "lose" {
                s.killer = room
                    .defeat_zombie()
                    .and_then(|(_, kind, _)| names::ZOMBIES.get(kind as usize))
                    .map(|x| x.0)
                    .filter(|s| !s.is_empty());
            }
            for (i, seat) in self.seats.iter_mut().enumerate() {
                if let Some(seat) = seat {
                    let (sun, cards) = room.confirmed_support(i + 1);
                    seat.sun += sun;
                    seat.cards += cards;
                    seat.leaks += room.stats_leaks[i];
                }
            }
        }
    }
    pub fn finish(&mut self, now: Instant, result: &'static str, room: Option<&Room>) {
        self.end_stage(now, result, room);
        self.ended = unix();
        self.duration = now.saturating_duration_since(self.start).as_secs();
        self.result = result;
    }
}
