use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, Instant};

pub type SeatId = usize;

// Matches ZombieType::ZOMBIE_PAIL in the C++ client.
pub const BUCKETHEAD_ZOMBIE: u32 = 4;
pub const MAX_SUN: u32 = 9990;
const SUN_GIFT_AMOUNT: u32 = 80;
const COLONY_SUN_AMOUNT: u32 = 15;
pub const SUN_GIFT_COST: u32 = 100;
const SUN_GIFT_COOLDOWN: Duration = Duration::from_secs(3);
const SUN_DELIVERY_BATCH: usize = 32;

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
    pub card: Option<GiftCard>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GiftCard {
    pub seed: u8,
    pub imitater: i8,
    pub cost: u32,
    pub stars: Option<u8>,
    pub imitater_stars: Option<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Zombie {
    pub kind: u32,
    pub row: u8,
    pub body_hp: u32,
    pub helmet_hp: u32,
    pub chilled_ticks: u32,
    pub freeze_meter_bp: u16,
    pub freeze_immune_ticks: u32,
    pub shield_hp: u32,
    pub flags: u32,
    pub burn: Option<BurnState>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BurnState {
    pub meter_bp: u16,
    pub decay_delay: u16,
    pub ticks_left: u16,
    pub damage_left: u32,
    pub damage_total: u32,
    pub immune_ticks: u16,
    pub source: i8,
    pub owner: i8,
}

impl BurnState {
    fn is_valid(self) -> bool {
        self.meter_bp < 10_000
            && self.decay_delay <= 200
            && self.ticks_left <= 300
            && self.immune_ticks <= 500
            && self.damage_total <= i32::MAX as u32
            && self.damage_left <= self.damage_total
            && (-1..49).contains(&self.source)
            && (self.owner == -1 || (1..=4).contains(&self.owner))
            && if self.ticks_left == 0 {
                self.damage_left == 0 && self.damage_total == 0 && self.source == -1 && self.owner == -1
                    && (self.meter_bp != 0 || self.decay_delay == 0)
                    && (self.meter_bp == 0 || self.immune_ticks == 0)
            } else {
                let elapsed = 300 - u64::from(self.ticks_left);
                let dealt = (u64::from(self.damage_total) * elapsed / 300) as u32;
                self.meter_bp == 0 && self.decay_delay == 0 && self.immune_ticks == 0
                    && self.damage_left == self.damage_total - dealt
            }
    }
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
    GiftPaused,
    GiftCoolingDown,
}

struct Seat {
    rows: u8,
    active: bool,
    online: bool,
    pauses: BTreeSet<Pause>,
    pending: Vec<BreachId>,
    board_revision: u64,
    cleared: bool,
    accepts_cards: bool,
    next_sun_gift_at: Option<Instant>,
    pending_sun: Vec<GiftId>,
    pending_refunds: Vec<GiftId>,
}

struct Receipt {
    zombie: Zombie,
    outcome: Outcome,
    burn_experience_awarded: bool,
    burn_star_awarded: bool,
    burn_damage_reported: u64,
}

impl Receipt {
    fn remote_burn(&self, seat: SeatId, source: i8, owner: SeatId) -> Result<BurnState, Error> {
        self.zombie.burn.filter(|burn| {
            self.outcome == (Outcome::Relayed { to: seat })
                && burn.ticks_left != 0
                && burn.damage_left != 0
                && source >= 0
                && burn.source == source
                && burn.owner > 0
                && burn.owner as SeatId == owner
                && owner != seat
        }).ok_or(Error::UnknownDelivery)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum GiftState {
    Held,
    Offered,
    Spawned,
    RefundPending,
    Refunded,
    Closed,
    RejectedWhilePaused,
    RejectedDuringCooldown,
}

struct GiftReceipt {
    drop: SunDrop,
    state: GiftState,
}

pub struct Room {
    seats: Vec<Seat>,
    receipts: BTreeMap<BreachId, Receipt>,
    gifts: BTreeMap<GiftId, GiftReceipt>,
    colony_sun_requests: BTreeSet<GiftId>,
    status: MatchStatus,
    defeat_zombie: Option<(SeatId, u32, u8)>,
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
                accepts_cards: false,
                next_sun_gift_at: None,
                pending_sun: Vec::new(),
                pending_refunds: Vec::new(),
            })
            .collect();
        Ok(Self {
            seats,
            receipts: BTreeMap::new(),
            gifts: BTreeMap::new(),
            colony_sun_requests: BTreeSet::new(),
            status: MatchStatus::Running,
            defeat_zombie: None,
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
            || zombie.freeze_meter_bp > 10_000
            || zombie.burn.is_some_and(|burn| !burn.is_valid() || (burn.owner > 0 && burn.owner as SeatId > id.seat))
            || !crate::stage::is_breachable_zombie(zombie.kind)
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
                self.defeat_zombie = Some((id.seat, zombie.kind, zombie.row));
                self.close_pending_gifts();
                Outcome::Defeat
            }
        };
        self.seats[from].board_revision += 1;
        self.seats[from].cleared = false;
        self.receipts.insert(id, Receipt {
            zombie,
            outcome,
            burn_experience_awarded: false,
            burn_star_awarded: false,
            burn_damage_reported: 0,
        });
        Ok(outcome)
    }

    pub(crate) fn record_remote_burn_kill(
        &mut self,
        seat: SeatId,
        id: BreachId,
        source: i8,
        owner: SeatId,
        award_experience: bool,
        award_star: bool,
    ) -> Result<(u32, bool, bool), Error> {
        let receipt = self.receipts.get_mut(&id).ok_or(Error::UnknownDelivery)?;
        receipt.remote_burn(seat, source, owner)?;
        let experience = award_experience && !receipt.burn_experience_awarded;
        let star = award_star && !receipt.burn_star_awarded;
        receipt.burn_experience_awarded |= experience;
        receipt.burn_star_awarded |= star;
        Ok((receipt.zombie.kind, experience, star))
    }

    pub(crate) fn record_remote_burn_damage(
        &mut self,
        seat: SeatId,
        id: BreachId,
        source: i8,
        owner: SeatId,
        cumulative: u64,
    ) -> Result<u64, Error> {
        let receipt = self.receipts.get_mut(&id).ok_or(Error::UnknownDelivery)?;
        let burn = receipt.remote_burn(seat, source, owner)?;
        let health = u64::from(receipt.zombie.body_hp)
            + u64::from(receipt.zombie.helmet_hp)
            + u64::from(receipt.zombie.shield_hp);
        if cumulative > u64::from(burn.damage_left).min(health) {
            return Err(Error::InvalidZombie);
        }
        let delta = cumulative.saturating_sub(receipt.burn_damage_reported);
        receipt.burn_damage_reported += delta;
        Ok(delta)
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
        self.gift_sun_at(id, to, Instant::now())
    }

    pub fn gift_sun_at(&mut self, id: GiftId, to: SeatId, now: Instant) -> Result<SunDrop, Error> {
        self.gift(
            SunDrop { id, to, amount: SUN_GIFT_AMOUNT, card: None },
            Some(now),
        )
    }

    pub fn gift_card(&mut self, id: GiftId, to: SeatId, card: GiftCard) -> Result<SunDrop, Error> {
        // Relay seed chooser offers the 48 plants and Imitater.
        if !(50..=MAX_SUN).contains(&card.cost)
            || !matches!((card.seed, card.imitater), (0..=47, -1) | (48, 0..=47))
            || card.stars.is_some_and(|stars| stars > 3)
            || card
                .imitater_stars
                .is_some_and(|stars| stars > 3 || card.seed != 48 || card.stars.is_none())
        {
            return Err(Error::InvalidGift);
        }
        let sender = Self::seat_index(id.seat, self.seats.len())?;
        let recipient = Self::seat_index(to, self.seats.len())?;
        if !self.seats[sender].accepts_cards || !self.seats[recipient].accepts_cards {
            return Err(Error::InvalidGift);
        }
        self.gift(
            SunDrop { id, to, amount: 0, card: Some(card) },
            None,
        )
    }

    pub(crate) fn share_colony_sun(&mut self, request: GiftId) -> Result<(), Error> {
        let sender = Self::seat_index(request.seat, self.seats.len())?;
        self.require_online(sender)?;
        if self.colony_sun_requests.contains(&request) {
            return Ok(());
        }
        self.require_active()?;
        if self.all_lawns_cleared() {
            return Err(Error::MatchEnded);
        }
        let mut recipients: Vec<_> = self.seats.iter().enumerate()
            .filter_map(|(index, seat)| (seat.active && index != sender).then_some(index))
            .collect();
        if recipients.is_empty() {
            recipients.push(sender);
        }
        let mut drops = Vec::with_capacity(recipients.len());
        for recipient in recipients {
            let sequence = request.sequence.checked_add(recipient as u64).ok_or(Error::InvalidGift)?;
            let id = GiftId { seat: request.seat, sequence };
            if self.gifts.contains_key(&id) {
                return Err(Error::GiftIdReused);
            }
            drops.push(SunDrop { id, to: recipient + 1, amount: COLONY_SUN_AMOUNT, card: None });
        }
        for drop in drops {
            self.gifts.insert(drop.id, GiftReceipt { drop, state: GiftState::Held });
            self.seats[drop.to - 1].pending_sun.push(drop.id);
        }
        self.colony_sun_requests.insert(request);
        Ok(())
    }

    pub fn allow_card_gifts(&mut self, seat: SeatId) -> Result<(), Error> {
        let index = Self::seat_index(seat, self.seats.len())?;
        self.require_online(index)?;
        self.seats[index].accepts_cards = true;
        Ok(())
    }

    pub fn card_gift_seats(&self) -> usize {
        self.seats
            .iter()
            .enumerate()
            .fold(0, |mask, (index, seat)| {
                mask | (usize::from(seat.active && seat.accepts_cards) << index)
            })
    }

    fn gift(&mut self, drop: SunDrop, sun_gift_at: Option<Instant>) -> Result<SunDrop, Error> {
        let id = drop.id;
        let sender = Self::seat_index(id.seat, self.seats.len())?;
        self.require_online(sender)?;
        if let Some(previous) = self.gifts.get(&id) {
            return match previous {
                receipt if receipt.drop != drop => Err(Error::GiftIdReused),
                receipt if receipt.state == GiftState::RejectedWhilePaused => {
                    Err(Error::GiftPaused)
                }
                receipt if receipt.state == GiftState::RejectedDuringCooldown => {
                    Err(Error::GiftCoolingDown)
                }
                _ => Ok(drop),
            };
        }
        self.require_active()?;
        if self.is_paused() || self.is_reconnect_held() {
            self.gifts.insert(
                id,
                GiftReceipt {
                    drop,
                    state: GiftState::RejectedWhilePaused,
                },
            );
            return Err(Error::GiftPaused);
        }
        if self.all_lawns_cleared() {
            return Err(Error::MatchEnded);
        }
        let recipient = Self::seat_index(drop.to, self.seats.len())?;
        if sender == recipient {
            return Err(Error::InvalidGift);
        }
        self.require_online(recipient)?;
        if let Some(now) = sun_gift_at {
            let sender = &mut self.seats[sender];
            if sender.next_sun_gift_at.is_some_and(|deadline| now < deadline) {
                self.gifts.insert(
                    id,
                    GiftReceipt { drop, state: GiftState::RejectedDuringCooldown },
                );
                return Err(Error::GiftCoolingDown);
            }
            sender.next_sun_gift_at = Some(now + SUN_GIFT_COOLDOWN);
        }
        self.gifts.insert(
            id,
            GiftReceipt {
                drop,
                state: GiftState::Held,
            },
        );
        self.seats[recipient].pending_sun.push(id);
        Ok(drop)
    }

    pub fn pending_sun(&mut self, seat: SeatId) -> Result<Vec<SunDrop>, Error> {
        let index = Self::seat_index(seat, self.seats.len())?;
        self.require_online(index)?;
        self.require_active()?;
        if self.is_paused() || self.is_reconnect_held() {
            return Ok(Vec::new());
        }
        // Only gifts included in this reply cross the offer boundary.
        Ok(self.seats[index]
            .pending_sun
            .iter()
            .take(SUN_DELIVERY_BATCH)
            .map(|id| {
                let receipt = self.gifts.get_mut(id).expect("pending sun receipt");
                receipt.state = GiftState::Offered;
                receipt.drop
            })
            .collect())
    }

    pub fn acknowledge_sun_spawn(&mut self, seat: SeatId, id: GiftId) -> Result<(), Error> {
        let index = Self::seat_index(seat, self.seats.len())?;
        self.require_online(index)?;
        let receipt = self.gifts.get_mut(&id).ok_or(Error::UnknownDelivery)?;
        match receipt.state {
            GiftState::Spawned if receipt.drop.to == seat => return Ok(()),
            GiftState::Offered if receipt.drop.to == seat => receipt.state = GiftState::Spawned,
            _ => return Err(Error::UnknownDelivery),
        }
        self.seats[index]
            .pending_sun
            .retain(|pending| *pending != id);
        self.check_victory();
        Ok(())
    }

    pub fn pending_sun_refunds(&self, seat: SeatId) -> Result<&[GiftId], Error> {
        let index = Self::seat_index(seat, self.seats.len())?;
        self.require_online(index)?;
        self.require_active()?;
        Ok(&self.seats[index].pending_refunds)
    }

    pub(crate) fn confirmed_support(&self, sender: SeatId) -> (u64, u64) {
        let mut sun = 0;
        let mut cards = 0;
        for receipt in self.gifts.values().filter(|receipt| {
            receipt.state == GiftState::Spawned && receipt.drop.id.seat == sender
        }) {
            if receipt.drop.card.is_some() {
                cards += 1;
            } else {
                sun += u64::from(receipt.drop.amount);
            }
        }
        (sun, cards)
    }

    pub fn gift_refund_amount(&self, id: GiftId) -> u32 {
        let drop = self.gifts[&id].drop;
        if drop.amount == COLONY_SUN_AMOUNT {
            return 0;
        }
        drop.card.map_or(SUN_GIFT_COST, |card| card.cost)
    }

    pub fn acknowledge_sun_refund(&mut self, id: GiftId) -> Result<(), Error> {
        let index = Self::seat_index(id.seat, self.seats.len())?;
        self.require_online(index)?;
        let receipt = self.gifts.get_mut(&id).ok_or(Error::UnknownDelivery)?;
        match receipt.state {
            GiftState::Refunded => return Ok(()),
            GiftState::RefundPending => receipt.state = GiftState::Refunded,
            _ => return Err(Error::UnknownDelivery),
        }
        self.seats[index]
            .pending_refunds
            .retain(|pending| *pending != id);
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
        let incoming = std::mem::take(&mut slot.pending_sun);
        for id in std::mem::take(&mut slot.pending_refunds) {
            self.gifts
                .get_mut(&id)
                .expect("pending refund receipt")
                .state = GiftState::Closed;
        }
        for id in incoming {
            let receipt = self.gifts.get_mut(&id).expect("pending sun receipt");
            let sender = &mut self.seats[id.seat - 1];
            if receipt.state == GiftState::Held && sender.active && receipt.drop.amount != COLONY_SUN_AMOUNT {
                receipt.state = GiftState::RefundPending;
                sender.pending_refunds.push(id);
            } else {
                receipt.state = GiftState::Closed;
            }
        }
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

    pub fn is_reconnect_held(&self) -> bool {
        self.seats.iter().any(|seat| seat.active && !seat.online)
    }

    pub fn close_pending_gifts(&mut self) {
        for seat in &mut self.seats {
            for id in seat
                .pending_sun
                .drain(..)
                .chain(seat.pending_refunds.drain(..))
            {
                self.gifts.get_mut(&id).expect("pending gift receipt").state = GiftState::Closed;
            }
        }
    }

    pub fn status(&self) -> MatchStatus {
        self.status
    }

    pub(crate) fn defeat_zombie(&self) -> Option<(SeatId, u32, u8)> {
        self.defeat_zombie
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
            self.close_pending_gifts();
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
