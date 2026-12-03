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
    pub armor: Option<ArmorState>,
    pub chilled_ticks: u32,
    pub freeze_meter_bp: u16,
    pub freeze_immune_ticks: u32,
    pub shield_hp: u32,
    pub flags: u32,
    pub element: ElementState,
}

// Values match HelmType and ShieldType in client/src/ConstEnums.h.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EnemyHexCarry {
    pub body_max: u32,
    pub helm_max: u32,
    pub extra_max: u32,
    pub shield_max: u32,
    pub initial_points: u8,
    pub initial_max: u32,
    pub age: u16,
    pub barrier_triggered: bool,
    pub barrier_hp: u16,
    pub barrier_ticks: u16,
    pub lethal_buffed: bool,
    pub repair_ticks: u16,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ArmorState {
    pub helm_type: u8,
    pub extra_helm_type: u8,
    pub extra_helm_hp: u32,
    pub shield_type: u8,
    pub is_enraged: bool,
    pub initial_armor_experience: u32,
    pub enemy_hex: Option<EnemyHexCarry>,
}

impl ArmorState {
    fn is_valid(self, kind: u32, body_hp: u32, helm_hp: u32, shield_hp: u32) -> bool {
        use crate::stage::{
            ZOMBIE_BOBSLED, ZOMBIE_DIGGER, ZOMBIE_DOOR, ZOMBIE_DUCKY_TUBE, ZOMBIE_FOOTBALL,
            ZOMBIE_LADDER, ZOMBIE_NEWSPAPER, ZOMBIE_NORMAL, ZOMBIE_PAIL, ZOMBIE_TRAFFIC_CONE,
        };

        if crate::stage::kill_experience_with_armor(kind, self.initial_armor_experience).is_none()
            || (self.helm_type == 0) != (helm_hp == 0)
            || (self.extra_helm_type == 0) != (self.extra_helm_hp == 0)
            || (self.shield_type == 0) != (shield_hp == 0)
        {
            return false;
        }

        if let Some(hex) = self.enemy_hex {
            if !(body_hp..=100_000).contains(&hex.body_max)
                || !(helm_hp..=10_000).contains(&hex.helm_max)
                || !(self.extra_helm_hp..=1_750).contains(&hex.extra_max)
                || !(shield_hp..=10_000).contains(&hex.shield_max)
                || hex.initial_points > 32 || !(hex.body_max..=120_000).contains(&hex.initial_max)
                || hex.age > 4_800 || hex.barrier_hp > 500 || hex.barrier_ticks > 400 || hex.repair_ticks >= 300
                || (hex.barrier_hp > 0 && (!hex.barrier_triggered || hex.barrier_ticks == 0))
            {
                return false;
            }
        }

        let helms = [0, 370, 1100, 1400];
        let shields = [0, 1100, 150];
        if matches!(kind, ZOMBIE_NORMAL | ZOMBIE_DUCKY_TUBE) {
            let max_armor = |max| if self.enemy_hex.is_some() { (max * 5 + 2) / 4 } else { max };
            return helms.get(usize::from(self.helm_type)).is_some_and(|&max| helm_hp <= max_armor(max))
                && helms.get(usize::from(self.extra_helm_type)).is_some_and(|&max| self.extra_helm_hp <= max_armor(max))
                && shields.get(usize::from(self.shield_type)).is_some_and(|&max| shield_hp <= max_armor(max))
                && (kind != ZOMBIE_DUCKY_TUBE || (shield_hp == 0 && !self.is_enraged))
                && (self.shield_type != 2 || !self.is_enraged);
        }

        let native_helm = match kind {
            ZOMBIE_TRAFFIC_CONE => 1,
            ZOMBIE_PAIL => 2,
            ZOMBIE_FOOTBALL => 3,
            ZOMBIE_DIGGER => 4,
            ZOMBIE_BOBSLED => 7,
            _ => 0,
        };
        let native_shield = match kind {
            ZOMBIE_DOOR => 1,
            ZOMBIE_NEWSPAPER => 2,
            ZOMBIE_LADDER => 3,
            _ => 0,
        };
        (self.helm_type == 0 || self.helm_type == native_helm ||
            (self.helm_type == 2 && self.enemy_hex.is_some_and(|hex| hex.lethal_buffed || kind == crate::stage::ZOMBIE_IMP)))
            && (self.extra_helm_hp == 0 ||
                (self.extra_helm_type == 2 && self.enemy_hex.is_some_and(|hex| hex.lethal_buffed)))
            && (self.shield_type == 0 || self.shield_type == native_shield)
            && (!self.is_enraged || (kind == ZOMBIE_NEWSPAPER && shield_hp == 0))
    }
}

const ELEMENT_ICE: u8 = 1;
const ELEMENT_FIRE: u8 = 2;
const ELEMENT_POISON: u8 = 3;
const ELEMENT_ACTIVE: u8 = 1;
const MAX_POISON_EXTENSION: u16 = 300;
const MAX_POISON_CHILDREN: usize = 64;
const DAMAGE_SCALE: u64 = 10_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ElementState {
    pub kind: u8,
    pub state: u8,
    pub gauge_bp: u16,
    pub ticks: u16,
    pub decay_ticks: u16,
    pub poison_extended_ticks: u16,
    pub dot_remaining_scaled: u64,
    pub trigger_plant: i8,
    pub owner: i8,
    pub dot_rate_scaled: u64,
    pub dot_carry_scaled: u16,
    pub frostbite: u8,
    pub corrosion_ticks: u16,
    pub mist_slow_ticks: u16,
}

impl Default for ElementState {
    fn default() -> Self {
        Self {
            kind: 0,
            state: 0,
            gauge_bp: 0,
            ticks: 0,
            decay_ticks: 0,
            poison_extended_ticks: 0,
            dot_remaining_scaled: 0,
            trigger_plant: -1,
            owner: -1,
            dot_rate_scaled: 0,
            dot_carry_scaled: 0,
            frostbite: 0,
            corrosion_ticks: 0,
            mist_slow_ticks: 0,
        }
    }
}

impl ElementState {
    fn is_valid(self, source_seat: SeatId) -> bool {
        const MAX_SCALED_DAMAGE: u64 = i32::MAX as u64 * DAMAGE_SCALE;
        if self.kind > ELEMENT_POISON
            || self.gauge_bp > 10_000
            || self.decay_ticks > 200
            || self.poison_extended_ticks > MAX_POISON_EXTENSION
            || !(-1..49).contains(&self.trigger_plant)
            || self.owner != -1
                && (self.owner < 1
                    || self.owner > 4
                    || self.kind != ELEMENT_ICE && self.owner as SeatId > source_seat)
            || self.dot_remaining_scaled > MAX_SCALED_DAMAGE
            || self.dot_rate_scaled > MAX_SCALED_DAMAGE
            || u64::from(self.dot_carry_scaled) >= DAMAGE_SCALE
            || self.frostbite > 1
            || self.corrosion_ticks > 400
            || self.mist_slow_ticks > 300
        {
            return false;
        }

        let has_dot = self.dot_remaining_scaled != 0 || self.dot_rate_scaled != 0 || self.dot_carry_scaled != 0;
        if self.state == ELEMENT_ACTIVE {
            if self.gauge_bp != 10_000 || self.ticks == 0 || self.decay_ticks != 0 {
                return false;
            }
            return match self.kind {
                ELEMENT_ICE => self.ticks <= if self.frostbite == 1 { 150 } else { 200 }
                    && self.poison_extended_ticks == 0 && !has_dot,
                ELEMENT_FIRE => self.ticks <= 300 && self.frostbite == 0 && self.poison_extended_ticks == 0,
                ELEMENT_POISON => self.ticks <= 600 + self.poison_extended_ticks && self.frostbite == 0,
                _ => false,
            };
        }

        if has_dot || self.poison_extended_ticks != 0 || self.frostbite != 0
            || self.trigger_plant != -1 || self.owner != -1
        {
            return false;
        }
        match self.state {
            0 => self.ticks == 0 && self.gauge_bp < 10_000 && if self.gauge_bp > 0 {
                self.kind != 0
            } else {
                self.kind == 0 && self.decay_ticks == 0
            },
            2 => self.kind == 0 && self.gauge_bp == 0 && self.decay_ticks == 0
                && (1..=800).contains(&self.ticks),
            _ => false,
        }
    }

    fn remote_dot_budget(self) -> u64 {
        let extension = if self.kind == ELEMENT_POISON {
            u64::from(MAX_POISON_EXTENSION - self.poison_extended_ticks)
        } else {
            0
        };
        self.dot_remaining_scaled
            .saturating_add(u64::from(self.dot_carry_scaled))
            .saturating_add(self.dot_rate_scaled.saturating_mul(extension))
            / DAMAGE_SCALE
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

pub(crate) struct ElementKill {
    pub parent: BreachId,
    pub child: Option<(u64, u32, u32)>,
    pub source: i8,
    pub owner: SeatId,
    pub experience: bool,
    pub star: bool,
}

#[derive(Default)]
struct KillCredit {
    experience: bool,
    star: bool,
}

impl KillCredit {
    fn award(&mut self, report: ElementKill) -> (bool, bool) {
        let experience = report.experience && !self.experience;
        let star = report.star && !self.star;
        self.experience |= experience;
        self.star |= star;
        (experience, star)
    }
}

struct Receipt {
    zombie: Zombie,
    outcome: Outcome,
    element_kill: KillCredit,
    poison_children: BTreeMap<u64, (u32, u32, KillCredit)>,
    burn_damage_reported: u64,
}

impl Receipt {
    fn remote_element_dot(&self, seat: SeatId, source: i8, owner: SeatId) -> Result<ElementState, Error> {
        let element = self.zombie.element;
        if self.outcome == (Outcome::Relayed { to: seat })
            && element.state == ELEMENT_ACTIVE
            && matches!(element.kind, ELEMENT_FIRE | ELEMENT_POISON)
            && element.remote_dot_budget() != 0
            && source >= 0
            && element.trigger_plant == source
            && element.owner > 0
            && element.owner as SeatId == owner
            && owner != seat
        {
            Ok(element)
        } else {
            Err(Error::UnknownDelivery)
        }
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
            || !zombie.element.is_valid(id.seat)
            || zombie.armor.is_some_and(|armor| !armor.is_valid(zombie.kind, zombie.body_hp, zombie.helmet_hp, zombie.shield_hp))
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
            element_kill: KillCredit::default(),
            poison_children: BTreeMap::new(),
            burn_damage_reported: 0,
        });
        Ok(outcome)
    }

    pub(crate) fn record_remote_element_kill(
        &mut self,
        seat: SeatId,
        report: ElementKill,
    ) -> Result<(u32, u32, bool, bool), Error> {
        let receipt = self.receipts.get_mut(&report.parent).ok_or(Error::UnknownDelivery)?;
        let element = receipt.remote_element_dot(seat, report.source, report.owner)?;
        let (kind, amount, credit) = if let Some((child, kind, bonus)) = report.child {
            if element.kind != ELEMENT_POISON || child == 0 {
                return Err(Error::UnknownDelivery);
            }
            let amount = crate::stage::kill_experience_with_armor(kind, bonus).ok_or(Error::InvalidZombie)?;
            let has_capacity = receipt.poison_children.len() < MAX_POISON_CHILDREN;
            let (original_kind, original_bonus, credit) = match receipt.poison_children.entry(child) {
                std::collections::btree_map::Entry::Occupied(entry) => entry.into_mut(),
                std::collections::btree_map::Entry::Vacant(entry) if has_capacity => {
                    entry.insert((kind, bonus, KillCredit::default()))
                }
                std::collections::btree_map::Entry::Vacant(_) => return Err(Error::UnknownDelivery),
            };
            if *original_kind != kind || *original_bonus != bonus {
                return Err(Error::UnknownDelivery);
            }
            (kind, amount, credit)
        } else {
            let kind = receipt.zombie.kind;
            let bonus = receipt.zombie.armor.map_or(0, |armor| armor.initial_armor_experience);
            let amount = crate::stage::kill_experience_with_armor(kind, bonus).ok_or(Error::InvalidZombie)?;
            (kind, amount, &mut receipt.element_kill)
        };
        let (experience, star) = credit.award(report);
        Ok((kind, amount, experience, star))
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
        let element = receipt.remote_element_dot(seat, source, owner)?;
        let health = u64::from(receipt.zombie.body_hp)
            + u64::from(receipt.zombie.helmet_hp)
            + u64::from(receipt.zombie.armor.map_or(0, |armor| armor.extra_helm_hp))
            + u64::from(receipt.zombie.shield_hp);
        if cumulative > element.remote_dot_budget().min(health) {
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
