use std::collections::{BTreeMap, BTreeSet};

pub type SeatId = usize;

// These IDs match ZombieType in the current C++ client.
const NORMAL_ZOMBIE: u32 = 0;
const CONEHEAD_ZOMBIE: u32 = 2;
pub const BUCKETHEAD_ZOMBIE: u32 = 4;
pub const MAX_SUN: u32 = 9990;
const SUN_GIFT_AMOUNT: u32 = 80;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct BreachId {
    pub seat: SeatId,
    pub sequence: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct GiftId {
    pub seat: SeatId,
    pub sequence: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SunDrop {
    pub id: GiftId,
    pub to: SeatId,
    pub amount: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Zombie {
    pub kind: u32,
    pub row: u8,
    pub body_hp: u32,
    pub helmet_hp: u32,
    pub chilled_ticks: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Relayed { to: SeatId },
    Defeat,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MatchStatus {
    Running,
    Victory,
    Defeat,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Pause {
    Manual,
    LevelUp,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    InvalidLayout,
    UnknownSeat,
    Offline,
    MatchEnded,
    InvalidZombie,
    IncompatibleRow { to: SeatId, row: u8 },
    BreachIdReused,
    UnknownDelivery,
    StaleClear,
    PendingRelays,
    InvalidGift,
    GiftIdReused,
}

struct Seat {
    rows: u8,
    active: bool,
    online: bool,
    pauses: BTreeSet<Pause>,
    pending: Vec<BreachId>,
    board_revision: u64,
    cleared: bool,
    pending_sun: Vec<GiftId>,
}

struct Receipt {
    zombie: Zombie,
    outcome: Outcome,
}

pub struct Room {
    seats: Vec<Seat>,
    receipts: BTreeMap<BreachId, Receipt>,
    gifts: BTreeMap<GiftId, SunDrop>,
    status: MatchStatus,
}

impl Room {
    pub fn new(layout: &[u8]) -> Result<Self, Error> {
        if layout.is_empty() || layout.iter().any(|rows| !matches!(rows, 5 | 6)) {
            return Err(Error::InvalidLayout);
        }
        let seats = layout
            .iter()
            .map(|&rows| Seat {
                rows,
                active: true,
                online: true,
                pauses: BTreeSet::new(),
                pending: Vec::new(),
                board_revision: 0,
                cleared: false,
                pending_sun: Vec::new(),
            })
            .collect();
        Ok(Self {
            seats,
            receipts: BTreeMap::new(),
            gifts: BTreeMap::new(),
            status: MatchStatus::Running,
        })
    }

    pub fn report_breach(&mut self, id: BreachId, zombie: Zombie) -> Result<Outcome, Error> {
        let from = Self::seat_index(id.seat, self.seats.len())?;
        self.require_online(from)?;
        if let Some(receipt) = self.receipts.get(&id) {
            return if receipt.zombie == zombie {
                Ok(receipt.outcome)
            } else {
                Err(Error::BreachIdReused)
            };
        }
        self.require_active()?;
        if zombie.row >= self.seats[from].rows
            || zombie.body_hp == 0
            || !matches!(
                zombie.kind,
                NORMAL_ZOMBIE | CONEHEAD_ZOMBIE | BUCKETHEAD_ZOMBIE
            )
        {
            return Err(Error::InvalidZombie);
        }
        let outcome = match self
            .seats
            .iter_mut()
            .enumerate()
            .skip(from + 1)
            .find(|(_, seat)| seat.active)
        {
            Some((to, destination)) => {
                if zombie.row >= destination.rows {
                    return Err(Error::IncompatibleRow {
                        to: to + 1,
                        row: zombie.row,
                    });
                }
                destination.pending.push(id);
                destination.board_revision += 1;
                destination.cleared = false;
                Outcome::Relayed { to: to + 1 }
            }
            None => {
                self.status = MatchStatus::Defeat;
                Outcome::Defeat
            }
        };
        self.seats[from].board_revision += 1;
        self.seats[from].cleared = false;
        self.receipts.insert(id, Receipt { zombie, outcome });
        Ok(outcome)
    }

    pub fn has_breach_receipt(&self, id: BreachId) -> bool {
        self.receipts.contains_key(&id)
    }

    pub fn pending(&self, seat: SeatId) -> Result<Vec<(BreachId, &Zombie)>, Error> {
        let index = Self::seat_index(seat, self.seats.len())?;
        self.require_online(index)?;
        self.require_active()?;
        Ok(self.seats[index]
            .pending
            .iter()
            .map(|id| (*id, &self.receipts[id].zombie))
            .collect())
    }

    pub fn acknowledge(&mut self, seat: SeatId, id: BreachId) -> Result<(), Error> {
        let index = Self::seat_index(seat, self.seats.len())?;
        self.require_online(index)?;
        let outcome = self.receipts.get(&id).map(|receipt| receipt.outcome);
        if outcome != Some(Outcome::Relayed { to: seat }) {
            return Err(Error::UnknownDelivery);
        }
        self.seats[index].pending.retain(|pending| *pending != id);
        Ok(())
    }

    pub fn board_revision(&self, seat: SeatId) -> Result<u64, Error> {
        let index = Self::seat_index(seat, self.seats.len())?;
        Ok(self.seats[index].board_revision)
    }

    pub fn report_clear(
        &mut self,
        seat: SeatId,
        board_revision: u64,
    ) -> Result<MatchStatus, Error> {
        let index = Self::seat_index(seat, self.seats.len())?;
        self.require_online(index)?;
        self.require_active()?;
        let board = &mut self.seats[index];
        if board_revision != board.board_revision {
            return Err(Error::StaleClear);
        }
        if !board.pending.is_empty() {
            return Err(Error::PendingRelays);
        }
        board.cleared = true;
        self.check_victory();
        Ok(self.status)
    }

    pub fn gift_sun(&mut self, id: GiftId, to: SeatId) -> Result<SunDrop, Error> {
        let sender = Self::seat_index(id.seat, self.seats.len())?;
        let recipient = Self::seat_index(to, self.seats.len())?;
        self.require_online(sender)?;
        let drop = SunDrop {
            id,
            to,
            amount: SUN_GIFT_AMOUNT,
        };
        if let Some(previous) = self.gifts.get(&id) {
            return if *previous == drop {
                Ok(drop)
            } else {
                Err(Error::GiftIdReused)
            };
        }
        self.require_active()?;
        if self.all_lawns_cleared() {
            return Err(Error::MatchEnded);
        }
        if sender == recipient {
            return Err(Error::InvalidGift);
        }
        self.require_online(recipient)?;
        self.gifts.insert(id, drop);
        self.seats[recipient].pending_sun.push(id);
        Ok(drop)
    }

    pub fn pending_sun(&self, seat: SeatId) -> Result<Vec<SunDrop>, Error> {
        let index = Self::seat_index(seat, self.seats.len())?;
        self.require_online(index)?;
        self.require_active()?;
        Ok(self.seats[index]
            .pending_sun
            .iter()
            .map(|id| self.gifts[id])
            .collect())
    }

    pub fn acknowledge_sun_spawn(&mut self, seat: SeatId, id: GiftId) -> Result<(), Error> {
        let index = Self::seat_index(seat, self.seats.len())?;
        self.require_online(index)?;
        if self.gifts.get(&id).map(|drop| drop.to) != Some(seat) {
            return Err(Error::UnknownDelivery);
        }
        self.seats[index]
            .pending_sun
            .retain(|pending| *pending != id);
        self.check_victory();
        Ok(())
    }

    pub fn set_online(&mut self, seat: SeatId, online: bool) -> Result<(), Error> {
        self.set_match_online(seat, online)?;
        if !online {
            self.seats[seat - 1].pauses.clear();
        }
        Ok(())
    }

    pub fn set_match_online(&mut self, seat: SeatId, online: bool) -> Result<(), Error> {
        let index = Self::seat_index(seat, self.seats.len())?;
        if !self.seats[index].active {
            return Err(Error::UnknownSeat);
        }
        self.seats[index].online = online;
        Ok(())
    }

    pub fn remove_seat(&mut self, seat: SeatId) -> Result<(), Error> {
        let index = Self::seat_index(seat, self.seats.len())?;
        let slot = &mut self.seats[index];
        slot.active = false;
        slot.online = false;
        slot.pauses.clear();
        slot.pending.clear();
        slot.pending_sun.clear();
        self.check_victory();
        Ok(())
    }

    pub fn set_pause(&mut self, seat: SeatId, reason: Pause, held: bool) -> Result<(), Error> {
        let index = Self::seat_index(seat, self.seats.len())?;
        self.require_online(index)?;
        self.require_active()?;
        if held {
            self.seats[index].pauses.insert(reason);
        } else {
            self.seats[index].pauses.remove(&reason);
        }
        Ok(())
    }

    pub fn is_paused(&self) -> bool {
        self.status == MatchStatus::Running && self.seats.iter().any(|seat| !seat.pauses.is_empty())
    }

    pub fn status(&self) -> MatchStatus {
        self.status
    }

    fn all_lawns_cleared(&self) -> bool {
        self.seats.iter().all(|seat| !seat.active || seat.cleared)
    }

    fn check_victory(&mut self) {
        if self.status == MatchStatus::Running
            && self.all_lawns_cleared()
            && self.seats.iter().all(|seat| seat.pending_sun.is_empty())
        {
            self.status = MatchStatus::Victory;
        }
    }

    fn require_online(&self, index: usize) -> Result<(), Error> {
        if self.seats[index].online {
            Ok(())
        } else {
            Err(Error::Offline)
        }
    }

    fn require_active(&self) -> Result<(), Error> {
        if self.status != MatchStatus::Running {
            Err(Error::MatchEnded)
        } else {
            Ok(())
        }
    }

    fn seat_index(seat: SeatId, count: usize) -> Result<usize, Error> {
        if (1..=count).contains(&seat) {
            Ok(seat - 1)
        } else {
            Err(Error::UnknownSeat)
        }
    }
}
