use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, Instant};

pub type SeatId = usize;

// Matches ZombieType::ZOMBIE_PAIL in the C++ client.
pub const BUCKETHEAD_ZOMBIE: u32 = 4;
pub const MAX_SUN: u32 = 9990;
pub const RELAY_ZOMBIE_NO_SUN_DROP: u32 = 1 << 7;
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
    pub slot_damage: u16,
    pub chosen: Option<u16>,
    pub rebate: u32,
}

pub(crate) fn is_imitater_target(seed: u8) -> bool {
    matches!(seed, 0..=47 | 53 | 75..=81)
}

impl GiftCard {
    pub(crate) fn target(self) -> Option<u8> {
        let seed = match (self.seed, self.imitater) {
            (48, target) => u8::try_from(target).ok()?,
            (seed, -1) => seed,
            _ => return None,
        };
        is_imitater_target(seed).then_some(seed)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RelayDirection {
    #[default]
    Downstream = 0,
    Upstream = 1,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BlindBoxState {
    pub shell_hp: i32,
    pub is_sun_egg: bool,
    pub real_kind: u32,
    pub real_helm: u8,
    pub real_extra_helm: u8,
    pub real_shield: u8,
    pub real_body_max: u32,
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
    pub mind_controlled: bool,
    pub relay_direction: RelayDirection,
    pub charm_owner_seat: i8,
    pub special_phase: u8,
    pub charm_stats: Option<CharmStats>,
    pub element_slots: [ElementSlot; 2],
    pub element_resistance_ticks: [u16; 4],
    pub reactions: Option<ElementReactions>,
    pub blind_box: Option<BlindBoxState>,
    pub personal_corruption: Option<crate::hex_corruption::PersonalCorruptionSnapshot>,
    pub thrown: ThrownZombie,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ThrownZombie {
    pub source: BounceSource,
    pub column: u8,
    pub bounced: bool,
    pub ally_throws: u8,
    pub cooldown_ticks: u16,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BounceSource {
    #[default]
    None,
    Umbrella,
    Blover,
}

impl BounceSource {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Umbrella => "umbrella",
            Self::Blover => "blover",
        }
    }

    pub fn column(self) -> u8 {
        match self {
            Self::None => 0,
            Self::Umbrella => 5,
            Self::Blover => 6,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ElementReactions {
    pub timers: [u16; 9],
    pub shock_cd_ticks: u16,
    pub pyro_accumulator: u8,
    pub pyro_source: i8,
    pub pyro_owner: i8,
}

impl ElementReactions {
    fn has_pyro_dot(self) -> bool {
        self.timers[8] > 0
    }

    fn is_valid(self) -> bool {
        self.timers.iter().zip([70, 500, 250, 350, 300, 300, 350, 300, 300])
            .all(|(&value, max)| value <= max)
            && self.shock_cd_ticks <= 6000
            && self.pyro_accumulator <= 99
            && matches!(self.pyro_source, -1..=48 | 53 | 75..=81)
            && (self.pyro_owner == -1 || (1..=4).contains(&self.pyro_owner))
            && (self.has_pyro_dot()
                || (self.pyro_accumulator == 0 && self.pyro_source == -1 && self.pyro_owner == -1))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CharmStats {
    pub body_max: u32,
    pub health_percent: u8,
    pub damage_percent: u8,
    pub armor: Option<CharmArmor>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CharmArmor {
    pub helm_max: u32,
    pub extra_max: u32,
    pub shield_max: u32,
    pub relay_armor: bool,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct ElementSlot {
    pub kind: u8,
    pub gauge_bp: u16,
    pub age: u16,
}

impl ElementSlot {
    fn is_valid(self) -> bool {
        if self.kind == 0 {
            self == Self::default()
        } else {
            self.kind <= 4 && (1..10_000).contains(&self.gauge_bp) && self.age <= 1_200
        }
    }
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
    pub secondhand_armor_mask: u8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ArmorState {
    pub helm_type: u8,
    pub extra_helm_type: u8,
    pub extra_helm_hp: u32,
    pub shield_type: u8,
    pub is_enraged: bool,
    pub initial_armor_experience: u32,
    pub initial_score_bp: Option<u16>,
    pub enemy_hex: Option<EnemyHexCarry>,
}

impl ArmorState {
    fn is_valid(
        self,
        kind: u32,
        body_hp: u32,
        helm_hp: u32,
        shield_hp: u32,
        charm: Option<CharmStats>,
        personal: Option<crate::hex_corruption::PersonalCorruptionSnapshot>,
        config: &crate::game_config::GameConfig,
    ) -> bool {
        use crate::stage::{
            ZOMBIE_BOBSLED, ZOMBIE_DIGGER, ZOMBIE_DOOR, ZOMBIE_DUCKY_TUBE, ZOMBIE_FOOTBALL,
            ZOMBIE_IMP, ZOMBIE_LADDER, ZOMBIE_NEWSPAPER, ZOMBIE_NORMAL, ZOMBIE_PAIL,
            ZOMBIE_TALLNUT_HEAD, ZOMBIE_TRAFFIC_CONE, ZOMBIE_WALLNUT_HEAD,
        };

        if crate::stage::kill_experience_with_armor(kind, self.initial_armor_experience).is_none()
            || (self.helm_type == 0) != (helm_hp == 0)
            || (self.extra_helm_type == 0) != (self.extra_helm_hp == 0)
            || (self.shield_type == 0) != (shield_hp == 0)
        {
            return false;
        }

        let personal_armor_pct = personal.map_or(0u32, |p| u32::from(p.armor_bonus_pct));
        let personal_hp_pct = personal.map_or(0u32, |p| u32::from(p.hp_bonus_pct));
        let max_body_limit = 100_000u32.saturating_add(100_000u32.saturating_mul(personal_hp_pct) / 100).min(1_000_000);
        let max_armor_limit = 10_000u32.saturating_add(10_000u32.saturating_mul(personal_armor_pct) / 100).min(200_000);

        if let Some(hex) = self.enemy_hex {
            if !(body_hp..=max_body_limit).contains(&hex.body_max)
                || !(helm_hp..=max_armor_limit).contains(&hex.helm_max)
                || !(self.extra_helm_hp..=max_armor_limit).contains(&hex.extra_max)
                || !(shield_hp..=max_armor_limit).contains(&hex.shield_max)
                || hex.initial_points > 32
                || !(hex.body_max..=max_body_limit.saturating_add(max_armor_limit.saturating_mul(3))).contains(&hex.initial_max)
                || hex.age > 4_800 || hex.barrier_hp > 500 || hex.barrier_ticks > 400 || hex.repair_ticks >= 300
                || hex.secondhand_armor_mask > 7
                || (hex.barrier_hp > 0 && (!hex.barrier_triggered || hex.barrier_ticks == 0))
            {
                return false;
            }
        }

        let charm_armor = charm.and_then(|stats| stats.armor);
        if let Some(armor) = charm_armor {
            if self.enemy_hex.is_some()
                || !(helm_hp..=max_armor_limit).contains(&armor.helm_max)
                || !(self.extra_helm_hp..=max_armor_limit).contains(&armor.extra_max)
                || !(shield_hp..=max_armor_limit).contains(&armor.shield_max)
            {
                return false;
            }
        }
        let relay_armor = self.enemy_hex.is_some_and(|hex| hex.lethal_buffed)
            || charm_armor.is_some_and(|armor| armor.relay_armor);
        let helms = [0, config.int(&["armor", "helm", "1"], 420, 1, 8000) as u32,
            config.int(&["armor", "helm", "2"], 1300, 1, 8000) as u32,
            config.int(&["armor", "helm", "3"], 1700, 1, 8000) as u32];
        let shields = [0, config.int(&["armor", "shield", "1"], 1300, 1, 8000) as u32,
            config.int(&["armor", "shield", "2"], 180, 1, 8000) as u32];
        let scaled_armor_cap = |base: u32, extra_global_pct: u32| -> u32 {
            let pct = 100u32.saturating_add(extra_global_pct.max(personal_armor_pct));
            ((u64::from(base) * u64::from(pct) + 50) / 100).min(u64::from(max_armor_limit)) as u32
        };
        if matches!(
            kind,
            ZOMBIE_NORMAL | ZOMBIE_TRAFFIC_CONE | ZOMBIE_PAIL | ZOMBIE_DOOR | ZOMBIE_DUCKY_TUBE
        ) {
            let max_armor = |base: u32, carried: fn(EnemyHexCarry) -> u32| {
                if base == 0 { 0 }
                else if let Some(hex) = self.enemy_hex { carried(hex) }
                else if charm_armor.is_some() { scaled_armor_cap(base, 100) }
                else { scaled_armor_cap(base, 0) }
            };
            return helms.get(usize::from(self.helm_type)).is_some_and(|&max| helm_hp <= max_armor(max, |hex| hex.helm_max))
                && helms.get(usize::from(self.extra_helm_type)).is_some_and(|&max| self.extra_helm_hp <= max_armor(max, |hex| hex.extra_max))
                && shields.get(usize::from(self.shield_type)).is_some_and(|&max| shield_hp <= max_armor(max, |hex| hex.shield_max))
                && (kind != ZOMBIE_DUCKY_TUBE || (shield_hp == 0 && !self.is_enraged))
                && (self.shield_type != 2 || !self.is_enraged);
        }
        if kind == ZOMBIE_IMP {
            let max_helm = |base: u32| {
                if base == 0 { 0 }
                else if let Some(hex) = self.enemy_hex { hex.helm_max }
                else if charm_armor.is_some() { scaled_armor_cap(base, 100) }
                else { scaled_armor_cap(base, 0) }
            };
            return helms.get(usize::from(self.helm_type)).is_some_and(|&max| helm_hp <= max_helm(max))
                && self.extra_helm_hp == 0
                && shield_hp == 0
                && !self.is_enraged;
        }

        let special_helm_limit = match (kind, self.helm_type) {
            (ZOMBIE_WALLNUT_HEAD, 8) => Some(scaled_armor_cap(config.int(&["armor", "helm", "8"], 1300, 1, 8000) as u32, 25)),
            (ZOMBIE_TALLNUT_HEAD, 9) => Some(scaled_armor_cap(config.int(&["armor", "helm", "9"], 2600, 1, 8000) as u32, 25)),
            _ => None,
        };
        if special_helm_limit.is_some_and(|limit| {
            helm_hp > limit || charm_armor.is_some_and(|armor| armor.helm_max > limit)
        }) {
            return false;
        }
        let native_helm = match kind {
            ZOMBIE_TRAFFIC_CONE => 1,
            ZOMBIE_PAIL => 2,
            ZOMBIE_FOOTBALL => 3,
            ZOMBIE_DIGGER => 4,
            ZOMBIE_BOBSLED => 7,
            ZOMBIE_WALLNUT_HEAD => 8,
            ZOMBIE_TALLNUT_HEAD => 9,
            _ => 0,
        };
        let native_shield = match kind {
            ZOMBIE_DOOR => 1,
            ZOMBIE_NEWSPAPER => 2,
            ZOMBIE_LADDER => 3,
            _ => 0,
        };
        (self.helm_type == 0 || self.helm_type == native_helm ||
            (self.helm_type == 2 && (relay_armor || (kind == ZOMBIE_IMP && (self.enemy_hex.is_some() || charm_armor.is_some())))))
            && (self.extra_helm_hp == 0 ||
                (self.extra_helm_type == 2 && relay_armor))
            && (self.shield_type == 0 || self.shield_type == native_shield)
            && (!self.is_enraged || (kind == ZOMBIE_NEWSPAPER && shield_hp == 0))
    }
}

const ELEMENT_ICE: u8 = 1;
const ELEMENT_FIRE: u8 = 2;
const ELEMENT_POISON: u8 = 3;
const ELEMENT_ACTIVE: u8 = 1;
const ICE_SHROOM_SEED: i8 = 14;
const MAX_ICE_SHROOM_FREEZE_TICKS: u16 = 1000;
const MAX_POISON_EXTENSION: u16 = 300;
const MAX_POISON_CHILDREN: usize = 64;
const MAX_DERIVED_PYRO_PER_RECEIPT: usize = 4096;
const HYPNO_SHROOM_SEED: i8 = 12;
const DAMAGE_SCALE: u64 = 10_000;
const RELAY_ZOMBIE_P2_CHARM: u32 = 1 << 6;
const RELAY_ZOMBIE_P2_ELEMENT: u32 = 1 << 30;
const RELAY_ZOMBIE_P2_PYRO: u32 = 1 << 31;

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
    fn is_valid(self, seat_count: usize) -> bool {
        const MAX_SCALED_DAMAGE: u64 = i32::MAX as u64 * DAMAGE_SCALE;
        if self.kind > ELEMENT_POISON
            || self.gauge_bp > 10_000
            || self.decay_ticks > 200
            || self.poison_extended_ticks > MAX_POISON_EXTENSION
            || !matches!(self.trigger_plant, -1..=48 | 53 | 75..=81)
            || self.owner != -1
                && !usize::try_from(self.owner)
                    .is_ok_and(|owner| (1..=seat_count.min(4)).contains(&owner))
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
                ELEMENT_ICE => self.ticks <= if self.frostbite == 1 {
                    150
                } else if self.trigger_plant == ICE_SHROOM_SEED {
                    MAX_ICE_SHROOM_FREEZE_TICKS
                } else {
                    200
                }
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
    Exited,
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
    accepts_card_hex: bool,
    next_sun_gift_at: Option<Instant>,
    next_prep_card: Option<Instant>,
    pending_sun: Vec<GiftId>,
    pending_refunds: Vec<GiftId>,
}

pub(crate) struct ElementKill {
    pub parent: BreachId,
    pub child: Option<(u64, u32, u32)>,
    pub pyro: bool,
    pub pyro_reaction: Option<u64>,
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

struct DerivedPyro {
    target: u64,
    source: i8,
    owner: SeatId,
    damage_reported: u64,
}

struct Receipt {
    zombie: Zombie,
    source_row: u8,
    outcome: Outcome,
    element_kill: KillCredit,
    element_children: BTreeMap<u64, (u32, u32, KillCredit)>,
    derived_pyro: BTreeMap<u64, DerivedPyro>,
    burn_damage_reported: u64,
    pyro_damage_reported: u64,
}

impl Receipt {
    fn derived_pyro_effect(
        &mut self,
        seat: SeatId,
        source: i8,
        owner: SeatId,
        reaction: u64,
        target: u64,
    ) -> Result<&mut DerivedPyro, Error> {
        let from_charmed_jalapeno = source == HYPNO_SHROOM_SEED
            && self.zombie.kind == crate::stage::ZOMBIE_JALAPENO_HEAD
            && self.zombie.mind_controlled
            && usize::try_from(self.zombie.charm_owner_seat) == Ok(owner);
        let from_spread_poison = self.remote_element_dot(seat, source, owner)
            .is_ok_and(|element| element.kind == ELEMENT_POISON);
        if self.outcome != (Outcome::Relayed { to: seat }) || owner == 0 || owner == seat
            || reaction == 0 || target == 0 || !(from_charmed_jalapeno || from_spread_poison)
        {
            return Err(Error::UnknownDelivery);
        }
        let has_capacity = self.derived_pyro.len() < MAX_DERIVED_PYRO_PER_RECEIPT;
        match self.derived_pyro.entry(reaction) {
            std::collections::btree_map::Entry::Occupied(entry) => {
                let effect = entry.into_mut();
                if (effect.target, effect.source, effect.owner) != (target, source, owner) {
                    return Err(Error::UnknownDelivery);
                }
                Ok(effect)
            }
            std::collections::btree_map::Entry::Vacant(entry) if has_capacity => {
                Ok(entry.insert(DerivedPyro { target, source, owner, damage_reported: 0 }))
            }
            std::collections::btree_map::Entry::Vacant(_) => Err(Error::UnknownDelivery),
        }
    }

    fn remote_pyro_dot(&self, seat: SeatId, source: i8, owner: SeatId) -> Result<ElementReactions, Error> {
        self.zombie.reactions.filter(|reactions| {
            self.outcome == (Outcome::Relayed { to: seat }) && source >= 0 && owner != seat
                && reactions.has_pyro_dot() && reactions.pyro_source == source
                && usize::try_from(reactions.pyro_owner) == Ok(owner)
        }).ok_or(Error::UnknownDelivery)
    }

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
    explorer_enabled: bool,
    tomb_raiser_enabled: bool,
    #[cfg(feature = "online-server")]
    pub(crate) stats_leaks: [u64; 4],
    game_config: std::sync::Arc<crate::game_config::GameConfig>,
    seats: Vec<Seat>,
    receipts: BTreeMap<BreachId, Receipt>,
    gifts: BTreeMap<GiftId, GiftReceipt>,
    colony_sun_requests: BTreeSet<GiftId>,
    status: MatchStatus,
    snow_handoff_pending: bool,
    defeat_zombie: Option<(SeatId, u32, u8)>,
}

impl Room {
    pub fn new(layout: &[u8]) -> Result<Self, Error> {
        Self::with_game_config(layout, crate::game_config::GameConfig::empty(), &[])
    }

    pub(crate) fn with_game_config(
        layout: &[u8],
        game_config: std::sync::Arc<crate::game_config::GameConfig>,
        extensions: &[u64],
    ) -> Result<Self, Error> {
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
                accepts_card_hex: false,
                next_sun_gift_at: None,
                next_prep_card: None,
                pending_sun: Vec::new(),
                pending_refunds: Vec::new(),
            })
            .collect();
        Ok(Self {
            game_config,
            explorer_enabled: crate::stage::has_explorer(extensions),
            tomb_raiser_enabled: crate::stage::has_tomb_raiser(extensions),
            seats,
            receipts: BTreeMap::new(),
            gifts: BTreeMap::new(),
            colony_sun_requests: BTreeSet::new(),
            status: MatchStatus::Running,
            snow_handoff_pending: false,
            defeat_zombie: None,
            #[cfg(feature = "online-server")]
            stats_leaks: [0; 4],
        })
    }

    pub fn report_breach(&mut self, id: BreachId, mut zombie: Zombie) -> Result<Outcome, Error> {
        let from = Self::seat_index(id.seat, self.seats.len())?;
        self.require_online(from)?;
        let source_row = zombie.row;
        if let Some(receipt) = self.receipts.get(&id) {
            zombie.row = receipt.zombie.row;
            return if receipt.source_row == source_row && receipt.zombie == zombie {
                Ok(receipt.outcome)
            } else {
                Err(Error::BreachIdReused)
            };
        }
        self.require_active()?;
        let bounce = zombie.thrown.source != BounceSource::None;
        let valid_kind = if zombie.mind_controlled || zombie.thrown.bounced {
            crate::stage::is_breachable_charmed_zombie(zombie.kind)
        } else {
            crate::stage::is_breachable_zombie(zombie.kind)
        };
        let personal_hp_pct = zombie.personal_corruption.map_or(0u32, |p| u32::from(p.hp_bonus_pct));
        let max_charm_body = 150_000u32
            .saturating_add(150_000u32.saturating_mul(personal_hp_pct) / 100)
            .min(1_000_000);
        let valid_charm = if zombie.mind_controlled {
            (zombie.charm_owner_seat == -1
                || (zombie.charm_owner_seat >= 1
                    && usize::try_from(zombie.charm_owner_seat).is_ok_and(|s| s <= self.seats.len())))
                && (zombie.special_phase == 0
                    || (zombie.kind == crate::stage::ZOMBIE_DIGGER && zombie.special_phase <= 2))
                && zombie.charm_stats.is_some_and(|stats| {
                    (zombie.body_hp..=max_charm_body).contains(&stats.body_max)
                        && stats.health_percent <= 100
                        && stats.damage_percent <= 100
                })
        } else {
            zombie.relay_direction == RelayDirection::Downstream
                && zombie.charm_owner_seat == -1
                && zombie.special_phase == 0
                && zombie.charm_stats.is_none()
        };
        let [first_slot, second_slot] = zombie.element_slots;
        let valid_slots = first_slot.is_valid() && second_slot.is_valid()
            && (first_slot.kind == 0 || first_slot.kind != second_slot.kind)
            && (first_slot.kind == 0 && second_slot.kind == 0
                || zombie.element.state != 0 || zombie.element.gauge_bp == 0);
        let valid_blind_box = zombie.blind_box.is_none_or(|bb| {
            // An unopened Explorer travels as a normal shell, without torch state.
            (bb.real_kind != crate::stage::ZOMBIE_EXPLORER
                || (self.explorer_enabled && zombie.kind == crate::stage::ZOMBIE_NORMAL
                    && bb.real_helm == 0 && bb.real_extra_helm == 0 && bb.real_shield == 0
                    && bb.real_body_max <= 150_000))
                && bb.real_kind != crate::stage::ZOMBIE_TOMB_RAISER
                && bb.shell_hp > 0
                && bb.shell_hp <= self.game_config.blind_box_health()
                && bb.real_helm <= 4
                && bb.real_extra_helm <= 4
                && bb.real_shield <= 3
                && (crate::stage::is_breachable_zombie(bb.real_kind)
                    || crate::stage::is_breachable_charmed_zombie(bb.real_kind)
                    || bb.real_kind == 20)
        });
        let valid_throw = zombie.thrown.column == zombie.thrown.source.column()
            && (!bounce || (zombie.thrown.bounced && !zombie.mind_controlled))
            && zombie.thrown.cooldown_ticks <= 6000
            && match zombie.kind {
                crate::stage::ZOMBIE_GARGANTUAR => zombie.thrown.ally_throws <= 1 && zombie.thrown.cooldown_ticks == 0,
                crate::stage::ZOMBIE_REDEYE_GARGANTUAR => zombie.thrown.ally_throws <= 2
                    && (zombie.thrown.cooldown_ticks == 0 || zombie.thrown.ally_throws > 0),
                _ => zombie.thrown.ally_throws == 0 && zombie.thrown.cooldown_ticks == 0,
            };
        let valid_explorer = zombie.kind != crate::stage::ZOMBIE_EXPLORER
            || (self.explorer_enabled && ((zombie.flags >> 16) & 0x3fff) <= 7
                && zombie.helmet_hp == 0 && zombie.shield_hp == 0 && zombie.blind_box.is_none()
                && zombie.armor.is_none_or(|a| a.extra_helm_hp == 0));
        let valid_tomb_raiser = zombie.kind != crate::stage::ZOMBIE_TOMB_RAISER
            || (self.tomb_raiser_enabled && ((zombie.flags >> 16) & 0x3fff) <= 63
                && zombie.helmet_hp == 0 && zombie.shield_hp == 0 && zombie.blind_box.is_none()
                && zombie.armor.is_none_or(|a| a.extra_helm_hp == 0));
        if !valid_explorer || !valid_tomb_raiser || zombie.row >= self.seats[from].rows
            || !valid_throw
            || zombie.body_hp == 0
            || zombie.freeze_meter_bp > 10_000
            || !zombie.element.is_valid(self.seats.len())
            || zombie.reactions.is_some_and(|reactions| !reactions.is_valid())
            || zombie.personal_corruption.is_some_and(|p| !p.is_valid())
            || zombie.armor.is_some_and(|armor| !armor.is_valid(
                zombie.kind, zombie.body_hp, zombie.helmet_hp, zombie.shield_hp, zombie.charm_stats, zombie.personal_corruption, &self.game_config))
            || !valid_kind
            || !valid_charm
            || !valid_slots
            || zombie.element_resistance_ticks.iter().any(|&ticks| ticks > 6000)
            || !valid_blind_box
        {
            return Err(Error::InvalidZombie);
        }
        // Bounces and charm routing scan upstream for the nearest active seat, skipping evicted gaps.
        let target = if bounce {
            self.seats[..from].iter_mut().enumerate()
                .rev().find(|(_, seat)| seat.active)
        } else {
            match zombie.relay_direction {
                RelayDirection::Downstream => self.seats.iter_mut().enumerate()
                    .skip(from + 1).find(|(_, seat)| seat.active),
                RelayDirection::Upstream => self.seats[..from].iter_mut().enumerate()
                    .rev().find(|(_, seat)| seat.active),
            }
        };
        let outcome = match target {
            Some((to, destination)) => {
                if bounce {
                    zombie.row = rand::random_range(0..destination.rows);
                }
                if zombie.row >= destination.rows {
                    return Err(Error::IncompatibleRow {
                        to: to + 1,
                        row: zombie.row,
                    });
                }
                destination.pending.push(id);
                if !zombie.mind_controlled {
                    destination.board_revision += 1;
                    destination.cleared = false;
                }
                Outcome::Relayed { to: to + 1 }
            }
            None if zombie.mind_controlled || bounce => Outcome::Exited,
            None => {
                self.status = MatchStatus::Defeat;
                self.defeat_zombie = Some((id.seat, zombie.kind, zombie.row));
                self.close_pending_gifts();
                Outcome::Defeat
            }
        };
        if !zombie.mind_controlled {
            self.seats[from].board_revision += 1;
            self.seats[from].cleared = false;
        }
        #[cfg(feature = "online-server")]
        if !zombie.mind_controlled && !bounce && from < 4 {
            self.stats_leaks[from] += 1;
        }
        self.receipts.insert(id, Receipt {
            zombie,
            source_row,
            outcome,
            element_kill: KillCredit::default(),
            element_children: BTreeMap::new(),
            derived_pyro: BTreeMap::new(),
            burn_damage_reported: 0,
            pyro_damage_reported: 0,
        });
        Ok(outcome)
    }

    pub(crate) fn record_remote_element_kill(
        &mut self,
        seat: SeatId,
        report: ElementKill,
    ) -> Result<(u32, u32, bool, bool, bool), Error> {
        let receipt = self.receipts.get_mut(&report.parent).ok_or(Error::UnknownDelivery)?;
        let partner_effect = if report.pyro_reaction.is_some() {
            let from_charmed_jalapeno = report.source == HYPNO_SHROOM_SEED
                && receipt.zombie.kind == crate::stage::ZOMBIE_JALAPENO_HEAD
                && receipt.zombie.mind_controlled;
            let flag = if from_charmed_jalapeno { RELAY_ZOMBIE_P2_CHARM } else { RELAY_ZOMBIE_P2_ELEMENT };
            receipt.zombie.flags & flag != 0
        } else if report.pyro {
            receipt.zombie.flags & RELAY_ZOMBIE_P2_PYRO != 0
        } else {
            receipt.zombie.flags & RELAY_ZOMBIE_P2_ELEMENT != 0
        };
        let max_children = if let Some(reaction) = report.pyro_reaction {
            let Some((target, _, _)) = report.child else {
                return Err(Error::UnknownDelivery);
            };
            receipt.derived_pyro_effect(seat, report.source, report.owner, reaction, target)?;
            MAX_DERIVED_PYRO_PER_RECEIPT
        } else if report.pyro {
            receipt.remote_pyro_dot(seat, report.source, report.owner)?;
            0
        } else {
            let element = receipt.remote_element_dot(seat, report.source, report.owner)?;
            if element.kind == ELEMENT_POISON { MAX_POISON_CHILDREN } else { 0 }
        };
        let (kind, amount, credit) = if let Some((child, kind, bonus)) = report.child {
            if max_children == 0 || child == 0 {
                return Err(Error::UnknownDelivery);
            }
            let amount = crate::stage::configured_kill_xp(&self.game_config, kind, bonus).ok_or(Error::InvalidZombie)?;
            let has_capacity = receipt.element_children.len() < max_children;
            let (original_kind, original_bonus, credit) = match receipt.element_children.entry(child) {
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
            let amount = crate::stage::configured_kill_xp(&self.game_config, kind, bonus).ok_or(Error::InvalidZombie)?;
            (kind, amount, &mut receipt.element_kill)
        };
        let (experience, star) = credit.award(report);
        Ok((kind, amount, experience, star, partner_effect))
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

    pub(crate) fn record_remote_pyro_damage(
        &mut self,
        seat: SeatId,
        id: BreachId,
        source: i8,
        owner: SeatId,
        cumulative: u64,
        derived: Option<(u64, u64)>,
    ) -> Result<u64, Error> {
        let receipt = self.receipts.get_mut(&id).ok_or(Error::UnknownDelivery)?;
        if let Some((reaction, target)) = derived {
            // A newly applied reaction lasts 300 ticks at 20 hundredths per tick.
            if cumulative > 60 {
                return Err(Error::InvalidZombie);
            }
            let effect = receipt.derived_pyro_effect(seat, source, owner, reaction, target)?;
            let delta = cumulative.saturating_sub(effect.damage_reported);
            effect.damage_reported += delta;
            return Ok(delta);
        }
        let reactions = receipt.remote_pyro_dot(seat, source, owner)?;
        // Each remaining tick adds 20 hundredths toward a single damage point.
        let budget = (u64::from(reactions.timers[8]) * 20 + u64::from(reactions.pyro_accumulator)) / 100;
        if cumulative > budget {
            return Err(Error::InvalidZombie);
        }
        let delta = cumulative.saturating_sub(receipt.pyro_damage_reported);
        receipt.pyro_damage_reported += delta;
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
        if board
            .pending
            .iter()
            .any(|id| !self.receipts[id].zombie.mind_controlled)
        {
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
        self.gift_sun_phase(id, to, now, false)
    }

    pub(crate) fn gift_sun_phase(&mut self, id: GiftId, to: SeatId, now: Instant, prep: bool) -> Result<SunDrop, Error> {
        let amount = self.gifts.get(&id).map_or(
            if prep { SUN_GIFT_COST } else { SUN_GIFT_AMOUNT }, |r| r.drop.amount);
        self.gift(
            SunDrop { id, to, amount, card: None },
            Some(now),
        )
    }

    pub fn gift_card(&mut self, id: GiftId, to: SeatId, card: GiftCard) -> Result<SunDrop, Error> {
        self.gift_card_phase(id, to, card, None, false)
    }

    pub(crate) fn gift_card_phase(&mut self, id: GiftId, to: SeatId, mut card: GiftCard,
        prep: Option<Instant>, score: bool) -> Result<SunDrop, Error> {
        // Always quote the regular gross price. A score client requests the fee
        // waiver via the existing rebate field. Never honor a stale prep quote.
        let retry = self.gifts.get(&id).and_then(|r| r.drop.card);
        let waived = retry.map_or(prep.is_some(), |old| score && old.rebate == 50);
        if score {
            if card.rebate != 0 && !(waived && card.rebate == 50) {
                return Err(Error::InvalidGift);
            }
            card.rebate = if waived { 50 } else { 0 };
        }
        // IDs 49 through 52 are special seeds and cannot be gifted.
        if !(50..=MAX_SUN).contains(&card.cost)
            || card.target().is_none()
            || card.slot_damage > 1000
            || card.chosen.is_some_and(|bonus| bonus > 1000)
            || card.rebate > card.cost - if waived { 0 } else { 50 }
            || card.chosen.is_some() && card.seed == 48 && card.imitater_stars.is_none()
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
        if card.chosen.is_some() && (!self.seats[sender].accepts_card_hex || !self.seats[recipient].accepts_card_hex) {
            return Err(Error::InvalidGift);
        }
        let fresh = prep.filter(|_| retry.is_none());
        if let Some(now) = fresh {
            if self.seats[sender].next_prep_card.is_some_and(|deadline| now < deadline)
                || self.seats[recipient].pending_sun.len() >= SUN_DELIVERY_BATCH {
                return Err(Error::GiftCoolingDown);
            }
        }
        let drop = self.gift(SunDrop { id, to, amount: 0, card: Some(card) }, None)?;
        if let Some(now) = fresh {
            self.seats[sender].next_prep_card = Some(now + Duration::from_millis(500));
        }
        Ok(drop)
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

    pub fn allow_card_hex(&mut self, seat: SeatId) -> Result<(), Error> {
        self.allow_card_gifts(seat)?;
        let index = Self::seat_index(seat, self.seats.len())?;
        self.seats[index].accepts_card_hex = true;
        Ok(())
    }

    pub fn card_hex_seats(&self) -> usize {
        self.seats.iter().enumerate().fold(0, |mask, (index, seat)| {
            mask | (usize::from(seat.active && seat.accepts_card_hex) << index)
        })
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
        drop.card.map_or(SUN_GIFT_COST, |card| card.cost - card.rebate)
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

    pub(crate) fn all_lawns_cleared(&self) -> bool {
        self.seats.iter().all(|seat| !seat.active || seat.cleared)
    }

    pub fn is_seat_cleared(&self, seat: SeatId) -> bool {
        self.seats
            .get(seat.wrapping_sub(1))
            .is_some_and(|s| s.active && s.cleared)
    }

    // Keep CLEAR receipts valid while the final slide is in flight.
    pub(crate) fn set_snow_handoff_pending(&mut self, pending: bool) {
        if self.snow_handoff_pending != pending {
            self.snow_handoff_pending = pending;
            if !pending {
                self.check_victory();
            }
        }
    }

    fn check_victory(&mut self) {
        if self.status == MatchStatus::Running
            && !self.snow_handoff_pending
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
