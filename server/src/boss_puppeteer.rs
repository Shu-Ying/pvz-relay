use crate::game_config::PuppeteerConfig;
use crate::room::SeatId;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum PuppeteerStatus {
    Scheduled = 0,
    Active = 1,
    Finished = 2,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PuppeteerState {
    pub status: PuppeteerStatus,
    pub generation: u64,
    pub last_generation: u64,
    pub seat: SeatId,
    pub boss_hp: u32,
    pub puppet_hp: u32,
    pub max_boss_hp: u32,
    pub max_puppet_hp: u32,
}

impl PuppeteerState {
    pub fn new(initial_seat: SeatId, cfg: &PuppeteerConfig) -> Self {
        Self {
            status: PuppeteerStatus::Scheduled,
            generation: 1,
            last_generation: 1,
            seat: initial_seat,
            boss_hp: cfg.boss_hp,
            puppet_hp: cfg.puppet_hp,
            max_boss_hp: cfg.boss_hp,
            max_puppet_hp: cfg.puppet_hp,
        }
    }

    pub fn activate(&mut self) {
        if self.status == PuppeteerStatus::Scheduled {
            self.status = PuppeteerStatus::Active;
        }
    }

    pub fn blocks_clear(&self, seat: SeatId) -> bool {
        self.status == PuppeteerStatus::Active && self.seat == seat
    }

    pub fn sync_line(&self, match_id: u64, stage_index: usize) -> String {
        if self.status == PuppeteerStatus::Finished {
            format!("PUPPETEER {match_id} {stage_index} 2 0 0 0 0")
        } else {
            format!(
                "PUPPETEER {match_id} {stage_index} {} {} {} {} {}",
                self.status as u8, self.generation, self.seat, self.boss_hp, self.puppet_hp
            )
        }
    }

    fn finish(&mut self) {
        self.status = PuppeteerStatus::Finished;
        self.generation = 0;
        self.seat = 0;
        self.boss_hp = 0;
        self.puppet_hp = 0;
    }

    pub fn handle_end(
        &mut self,
        seat: SeatId,
        generation: u64,
        boss_hp: u32,
        puppet_hp: u32,
        eligible_next_seats: &[SeatId],
    ) -> Result<(), &'static str> {
        if generation == 0 || boss_hp > self.max_boss_hp || puppet_hp > self.max_puppet_hp {
            return Err("INVALID");
        }
        match self.status {
            PuppeteerStatus::Scheduled => Err("STARTED"),
            PuppeteerStatus::Finished => {
                if generation <= self.last_generation {
                    Ok(())
                } else {
                    Err("INVALID")
                }
            }
            PuppeteerStatus::Active => {
                if generation < self.generation {
                    return Ok(());
                }
                if generation > self.generation {
                    return Err("INVALID");
                }
                if seat != self.seat {
                    return Err("SEAT");
                }
                if boss_hp == 0 {
                    self.finish();
                    return Ok(());
                }
                self.boss_hp = boss_hp.min(self.boss_hp);
                self.puppet_hp = puppet_hp;
                let next = eligible_next_seats
                    .iter()
                    .copied()
                    .find(|&s| s > seat)
                    .or_else(|| eligible_next_seats.iter().copied().find(|&s| s < seat));
                if let Some(next_seat) = next {
                    self.seat = next_seat;
                    self.generation += 1;
                    self.last_generation = self.generation;
                } else {
                    self.finish();
                }
                Ok(())
            }
        }
    }

    pub fn on_seat_removed(&mut self, removed_seat: SeatId, eligible_remaining_seats: &[SeatId]) {
        if self.status == PuppeteerStatus::Finished || self.seat != removed_seat {
            return;
        }
        let next = match self.status {
            PuppeteerStatus::Scheduled => eligible_remaining_seats.first().copied(),
            PuppeteerStatus::Active => eligible_remaining_seats
                .iter()
                .copied()
                .find(|&s| s > removed_seat)
                .or_else(|| {
                    eligible_remaining_seats
                        .iter()
                        .copied()
                        .find(|&s| s < removed_seat)
                }),
            PuppeteerStatus::Finished => None,
        };
        if let Some(next_seat) = next {
            self.seat = next_seat;
            self.generation += 1;
            self.last_generation = self.generation;
        } else {
            self.finish();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg() -> PuppeteerConfig {
        PuppeteerConfig {
            enabled: true,
            ..PuppeteerConfig::default()
        }
    }

    #[test]
    fn lifecycle_rotation_defeat_and_bounds() {
        let mut st = PuppeteerState::new(1, &cfg());
        assert_eq!(st.sync_line(7, 2), "PUPPETEER 7 2 0 1 1 13500 2700");
        assert!(!st.blocks_clear(1));
        assert_eq!(st.handle_end(1, 1, 10000, 1000, &[1, 2]), Err("STARTED"));

        st.activate();
        assert!(st.blocks_clear(1));
        assert!(!st.blocks_clear(2));
        assert_eq!(st.sync_line(7, 2), "PUPPETEER 7 2 1 1 1 13500 2700");

        // Out-of-range HP rejected without mutating state
        assert_eq!(st.handle_end(1, 1, 13501, 0, &[1, 2]), Err("INVALID"));
        assert_eq!(st.handle_end(1, 1, 10000, 2701, &[1, 2]), Err("INVALID"));
        assert_eq!(st.handle_end(1, 0, 10000, 1000, &[1, 2]), Err("INVALID"));
        assert_eq!(st.handle_end(2, 1, 10000, 1000, &[1, 2]), Err("SEAT"));
        assert_eq!(st.boss_hp, 13500);
        assert_eq!(st.generation, 1);

        // Rotate 1 -> 2
        assert_eq!(st.handle_end(1, 1, 9000, 1200, &[1, 2]), Ok(()));
        assert_eq!(st.sync_line(7, 2), "PUPPETEER 7 2 1 2 2 9000 1200");
        // Idempotent retry of gen 1
        assert_eq!(st.handle_end(1, 1, 9000, 1200, &[1, 2]), Ok(()));
        assert_eq!(st.generation, 2);

        // Boss HP cannot increase across visits; puppet HP can respawn up to max
        assert_eq!(st.handle_end(2, 2, 11000, 2700, &[1, 2]), Ok(()));
        assert_eq!(st.sync_line(7, 2), "PUPPETEER 7 2 1 3 1 9000 2700");

        // Boss defeated
        assert_eq!(st.handle_end(1, 3, 0, 0, &[1, 2]), Ok(()));
        assert_eq!(st.sync_line(7, 2), "PUPPETEER 7 2 2 0 0 0 0");
        assert!(!st.blocks_clear(1));
        assert_eq!(st.handle_end(1, 3, 0, 0, &[1, 2]), Ok(()));
        assert_eq!(st.handle_end(1, 4, 0, 0, &[1, 2]), Err("INVALID"));
    }

    #[test]
    fn solo_or_last_remaining_seat_finishes_tour_instead_of_looping() {
        let mut st = PuppeteerState::new(1, &cfg());
        st.activate();
        assert_eq!(st.handle_end(1, 1, 8000, 500, &[1]), Ok(()));
        assert_eq!(st.status, PuppeteerStatus::Finished);
        assert_eq!(st.sync_line(1, 0), "PUPPETEER 1 0 2 0 0 0 0");
    }

    #[test]
    fn seat_removal_hands_off_or_finishes() {
        let mut st = PuppeteerState::new(2, &cfg());
        st.activate();
        st.on_seat_removed(2, &[1, 3]);
        assert_eq!(st.seat, 3);
        assert_eq!(st.generation, 2);

        st.on_seat_removed(3, &[]);
        assert_eq!(st.status, PuppeteerStatus::Finished);
    }
}
