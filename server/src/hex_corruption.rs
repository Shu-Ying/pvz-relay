use rand::Rng;
use serde::{Deserialize, Serialize};

use crate::{game_config::GameConfig, stage::GameMode};

pub const CORRUPT_HP: &str = "corrupt_hp";
pub const CORRUPT_ARMOR: &str = "corrupt_armor";
pub const CORRUPT_SPEED: &str = "corrupt_speed";
pub const CORRUPT_BITE: &str = "corrupt_bite";
pub const CORRUPT_ELEM_RESIST: &str = "corrupt_elem_resist";
pub const CORRUPT_OPENING_SUN: &str = "corrupt_opening_sun";
pub const CORRUPT_SUPPLY_SHORTAGE: &str = "corrupt_supply_shortage";
pub const CORRUPT_GLOBAL_DR: &str = "global_damage_reduction";
pub const CORRUPT_EXPLOSION_RESIST: &str = "explosion_resistance";
pub const MULTIPLICATIVE_START: usize = 7;

fn gcd_u64(mut a: u64, mut b: u64) -> u64 {
    while b != 0 {
        let t = a % b;
        a = b;
        b = t;
    }
    a
}

pub(crate) fn resolve_multiplicative_bp(bps: &[i32], cap_bp: i32) -> i32 {
    let cap_bp = cap_bp.clamp(0, 10_000);
    if cap_bp == 0 || bps.is_empty() {
        return 0;
    }
    let mut sorted = Vec::with_capacity(bps.len());
    for &raw in bps {
        let bp = raw.clamp(0, 10_000) as u32;
        if bp == 10_000 {
            return cap_bp;
        }
        if bp > 0 {
            sorted.push(bp);
        }
    }
    if sorted.is_empty() {
        return 0;
    }
    sorted.sort_unstable();

    let mut num: u64 = 1;
    let mut den: u64 = 1;
    let mut exact = true;
    const MAX_DEN: u64 = u64::MAX / 10;
    for &bp in &sorted {
        let mut factor = 10_000u64 - u64::from(bp);
        let mut base = 10_000u64;
        let g0 = gcd_u64(factor, base);
        factor /= g0;
        base /= g0;
        let g1 = gcd_u64(num, base);
        let g2 = gcd_u64(den, factor);
        let next_num = num / g1;
        let next_den = den / g2;
        let nf = factor / g2;
        let df = base / g1;
        if next_den > MAX_DEN / df || next_num > u64::MAX / nf {
            exact = false;
            break;
        }
        num = next_num * nf;
        den = next_den * df;
    }
    if exact {
        let mut q: u64 = 0;
        let mut r: u64 = den - num;
        for _ in 0..4 {
            r *= 10;
            q = q * 10 + r / den;
            r %= den;
        }
        if r >= (den + 1) / 2 {
            q += 1;
        }
        return q.min(cap_bp as u64) as i32;
    }
    let mut rem = 1.0f64;
    for &bp in &sorted {
        rem *= 1.0 - f64::from(bp) / 10_000.0;
    }
    (((1.0 - rem) * 10_000.0).round() as i32).clamp(0, cap_bp)
}

// Keep index 4 ("lethal_relay") as a retired tombstone so "steel_reinforcement" stays locked on bit 5.
pub const PRISMATIC_AFFIXES: [&str; 6] = [
    "damage_cap",
    "unyielding_march",
    "nano_repair",
    "gargantuar_ally_throw",
    "lethal_relay",
    "steel_reinforcement",
];

pub const ACTIVE_PRISMATIC_AFFIXES: [&str; 5] = [
    "damage_cap",
    "unyielding_march",
    "nano_repair",
    "gargantuar_ally_throw",
    "steel_reinforcement",
];

pub const NUMERIC_AFFIXES_COMMON: [&str; 5] = [
    CORRUPT_HP,
    CORRUPT_ARMOR,
    CORRUPT_SPEED,
    CORRUPT_BITE,
    CORRUPT_ELEM_RESIST,
];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[repr(u8)]
pub enum HexSlotFrameState {
    #[default]
    CleanNormal = 0,
    PollutedNormal = 1,
    AmplifiedLocked = 2,
    PactLocked = 3,
}

impl HexSlotFrameState {
    pub fn from_u8(value: u8) -> Option<Self> {
        match value {
            0 => Some(Self::CleanNormal),
            1 => Some(Self::PollutedNormal),
            2 => Some(Self::AmplifiedLocked),
            3 => Some(Self::PactLocked),
            _ => None,
        }
    }

    pub fn as_u8(self) -> u8 {
        self as u8
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[repr(u8)]
pub enum AugmentSource {
    #[default]
    StageClear = 0,
    LevelUp = 1,
    Yeti = 2,
    Lightning = 3,
    Sunflower = 4,
}

impl AugmentSource {
    pub fn as_u8(self) -> u8 {
        self as u8
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(u8)]
pub enum NextRerollGuarantee {
    #[default]
    None = 0,
    Amplify = 1,
    Pact = 2,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HexSlotState {
    pub next_reroll_guarantee: NextRerollGuarantee,
    pub frame_state: HexSlotFrameState,
    pub effective_tier: u8,
    pub promotion_steps: u8,
    pub pollution_id: Option<String>,
    pub reroll_tier: u8,
}

impl HexSlotState {
    pub fn clean(tier: u8) -> Self {
        Self {
            next_reroll_guarantee: Default::default(),
            frame_state: HexSlotFrameState::CleanNormal,
            effective_tier: tier.clamp(1, 3),
            promotion_steps: 0,
            pollution_id: None,
            reroll_tier: 0,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PersonalCorruptionEntry {
    pub id: String,
    pub tier: u8,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PersonalCorruptionSnapshot {
    pub hp_bonus_pct: u16,
    pub armor_bonus_pct: u16,
    pub speed_bonus_pct: u16,
    pub bite_bonus_pct: u16,
    pub elem_resist_pct: u16,
    pub prismatic_mask: u8,
    #[serde(default)]
    pub global_dr_bp: u16,
    #[serde(default)]
    pub explosive_resist_bp: u16,
}

impl PersonalCorruptionSnapshot {
    pub fn is_empty(self) -> bool {
        self.hp_bonus_pct == 0
            && self.armor_bonus_pct == 0
            && self.speed_bonus_pct == 0
            && self.bite_bonus_pct == 0
            && self.elem_resist_pct == 0
            && self.prismatic_mask == 0
            && self.global_dr_bp == 0
            && self.explosive_resist_bp == 0
    }

    pub fn is_valid(self) -> bool {
        self.hp_bonus_pct <= 2_000
            && self.armor_bonus_pct <= 100
            && self.speed_bonus_pct <= 500
            && self.bite_bonus_pct <= 2_000
            && self.elem_resist_pct <= 60
            && (self.prismatic_mask & !0x3F) == 0
            && self.global_dr_bp <= 10_000
            && self.explosive_resist_bp <= 10_000
    }
}

pub const STATS: [&str; 9] = [
    CORRUPT_HP,
    CORRUPT_ARMOR,
    CORRUPT_SPEED,
    CORRUPT_BITE,
    CORRUPT_ELEM_RESIST,
    CORRUPT_OPENING_SUN,
    CORRUPT_SUPPLY_SHORTAGE,
    CORRUPT_GLOBAL_DR,
    CORRUPT_EXPLOSION_RESIST,
];
pub const VOTES: [&str; 5] = [
    "thick_hide",
    "reinforced_plating",
    "forced_march",
    "razor_bite",
    "elemental_ward",
];
#[derive(Clone, Copy, Debug)]
pub enum Effect {
    StatModifier(usize, i32),
    MechanismTrait(u8),
}
#[derive(Clone, Copy, Debug, Default)]
pub struct Effective {
    pub stats: [i32; 9],
    pub mask: u8,
}
#[derive(Clone, Debug)]
pub struct HexCorruptionConfig {
    pub caps: [i32; 9],
    pub prism: [i32; 9],
    pub current: Effective,
    pub peers: Vec<Effective>,
    pub pact: bool,
    pub team: Vec<PersonalCorruptionEntry>,
    pub votes: Vec<&'static str>,
    pub race_start_stage: usize,
    pub score_start_stage: usize,
    pub initial_slot_pollute_chance: f32,
    pub refresh_clean_to_pollute_chance: f32,
    pub amp_chance_from_clean: f32,
    pub amp_chance_from_polluted: f32,
    pub pact_chance: f32,
    pub second_step_amp_chance: f32,
    pub second_step_pact_chance: f32,
    pub score_mode_refresh_sun_costs: Vec<i32>,
    pub hp_silver: u16,
    pub hp_gold: u16,
    pub armor_silver: u16,
    pub armor_gold: u16,
    pub speed_silver: u16,
    pub speed_gold: u16,
    pub bite_silver: u16,
    pub bite_gold: u16,
    pub elem_resist_silver: u16,
    pub elem_resist_gold: u16,
    pub opening_sun_silver: i32,
    pub opening_sun_gold: i32,
    pub min_opening_sun: i32,
    pub supply_shortage_silver: i32,
    pub supply_shortage_gold: i32,
    pub min_transition_supply_sun: i32,
    pub global_dr_silver_bp: i32,
    pub global_dr_gold_bp: i32,
    pub explosive_resist_silver_bp: i32,
    pub explosive_resist_gold_bp: i32,
    pub prismatic_affixes: Vec<String>,
}

impl HexCorruptionConfig {
    pub fn from_game_config(config: &GameConfig) -> Self {
        let mut sun_costs = Vec::new();
        if let Some(items) = config
            .value(&["hex_corruption", "scoreModeRefreshSunCosts"])
            .and_then(serde_json::Value::as_array)
        {
            for item in items {
                if let Some(val) = item.as_i64().and_then(|v| i32::try_from(v).ok())
                    && (0..=9990).contains(&val)
                {
                    sun_costs.push(val);
                }
            }
        }
        if sun_costs.is_empty() {
            sun_costs = vec![5, 25, 50, 100, 200, 400];
        }

        let mut prismatic_affixes = Vec::new();
        if let Some(items) = config
            .value(&["hex_corruption", "prismaticAffixes"])
            .and_then(serde_json::Value::as_array)
        {
            for item in items {
                if let Some(id) = item.as_str()
                    && id != "lethal_relay"
                    && prismatic_bit(id).is_some()
                    && !prismatic_affixes.iter().any(|existing| existing == id)
                {
                    prismatic_affixes.push(id.to_owned());
                }
            }
        }
        if prismatic_affixes.is_empty() {
            prismatic_affixes = ACTIVE_PRISMATIC_AFFIXES.iter().map(|s| (*s).to_owned()).collect();
        }

        Self {
            caps: std::array::from_fn(|i| {
                let raw = config.int(
                    &["hex_corruption", "affixes", STATS[i], "cap"],
                    [100, 100, 36, 120, 60, 125, 300, 25, 55][i],
                    0,
                    [500, 100, 200, 500, 60, 1000, 1000, 100, 100][i],
                );
                if i >= MULTIPLICATIVE_START { raw * 100 } else { raw }
            }),
            prism: std::array::from_fn(|i| {
                let raw = config.int(
                    &["hex_corruption", "affixes", STATS[i], "prismatic"],
                    [45, 50, 18, 60, 35, 75, 0, 15, 35][i],
                    0,
                    if i >= MULTIPLICATIVE_START { 100 } else { 1000 },
                );
                if i >= MULTIPLICATIVE_START { raw * 100 } else { raw }
            }),
            current: Effective::default(),
            peers: vec![],
            pact: false,
            team: vec![],
            votes: vec![],
            race_start_stage: config.int(&["hex_corruption", "raceStartStage"], 3, 1, 99) as usize,
            score_start_stage: config.int(&["hex_corruption", "scoreStartStage"], 1, 1, 99)
                as usize,
            initial_slot_pollute_chance: config.float(
                &["hex_corruption", "initialSlotPolluteChance"],
                0.35,
                0.0,
                1.0,
            ),
            refresh_clean_to_pollute_chance: config.float(
                &["hex_corruption", "refreshCleanToPolluteChance"],
                0.0,
                0.0,
                1.0,
            ),
            amp_chance_from_clean: config.float(
                &["hex_corruption", "ampChanceFromClean"],
                0.06,
                0.0,
                1.0,
            ),
            amp_chance_from_polluted: config.float(
                &["hex_corruption", "ampChanceFromPolluted"],
                0.03,
                0.0,
                1.0,
            ),
            pact_chance: config.float(&["hex_corruption", "pactChance"], 0.07, 0.0, 1.0),
            second_step_amp_chance: config.float(
                &["hex_corruption", "secondStepAmpChance"],
                0.04,
                0.0,
                1.0,
            ),
            second_step_pact_chance: config.float(
                &["hex_corruption", "secondStepPactChance"],
                0.05,
                0.0,
                1.0,
            ),
            score_mode_refresh_sun_costs: sun_costs,
            hp_silver: config.int(
                &["hex_corruption", "affixes", CORRUPT_HP, "silver"],
                15,
                0,
                500,
            ) as u16,
            hp_gold: config.int(
                &["hex_corruption", "affixes", CORRUPT_HP, "gold"],
                28,
                0,
                500,
            ) as u16,
            armor_silver: config.int(
                &["hex_corruption", "affixes", CORRUPT_ARMOR, "silver"],
                18,
                0,
                500,
            ) as u16,
            armor_gold: config.int(
                &["hex_corruption", "affixes", CORRUPT_ARMOR, "gold"],
                32,
                0,
                500,
            ) as u16,
            speed_silver: config.int(
                &["hex_corruption", "affixes", CORRUPT_SPEED, "silver"],
                6,
                0,
                200,
            ) as u16,
            speed_gold: config.int(
                &["hex_corruption", "affixes", CORRUPT_SPEED, "gold"],
                12,
                0,
                200,
            ) as u16,
            bite_silver: config.int(
                &["hex_corruption", "affixes", CORRUPT_BITE, "silver"],
                20,
                0,
                500,
            ) as u16,
            bite_gold: config.int(
                &["hex_corruption", "affixes", CORRUPT_BITE, "gold"],
                38,
                0,
                500,
            ) as u16,
            elem_resist_silver: config.int(
                &["hex_corruption", "affixes", CORRUPT_ELEM_RESIST, "silver"],
                12,
                0,
                100,
            ) as u16,
            elem_resist_gold: config.int(
                &["hex_corruption", "affixes", CORRUPT_ELEM_RESIST, "gold"],
                22,
                0,
                100,
            ) as u16,
            opening_sun_silver: config.int(
                &["hex_corruption", "affixes", CORRUPT_OPENING_SUN, "silver"],
                25,
                0,
                1000,
            ),
            opening_sun_gold: config.int(
                &["hex_corruption", "affixes", CORRUPT_OPENING_SUN, "gold"],
                50,
                0,
                1000,
            ),
            min_opening_sun: config.int(
                &[
                    "hex_corruption",
                    "affixes",
                    CORRUPT_OPENING_SUN,
                    "minOpeningSun",
                ],
                50,
                50,
                1000,
            ),
            supply_shortage_silver: config.int(
                &[
                    "hex_corruption",
                    "affixes",
                    CORRUPT_SUPPLY_SHORTAGE,
                    "silver",
                ],
                100,
                0,
                1000,
            ),
            supply_shortage_gold: config.int(
                &["hex_corruption", "affixes", CORRUPT_SUPPLY_SHORTAGE, "gold"],
                200,
                0,
                1000,
            ),
            min_transition_supply_sun: config.int(
                &[
                    "hex_corruption",
                    "affixes",
                    CORRUPT_SUPPLY_SHORTAGE,
                    "minTransitionSupplySun",
                ],
                100,
                0,
                1000,
            ),
            global_dr_silver_bp: config.int(
                &["hex_corruption", "affixes", CORRUPT_GLOBAL_DR, "silver"],
                5,
                0,
                100,
            ) * 100,
            global_dr_gold_bp: config.int(
                &["hex_corruption", "affixes", CORRUPT_GLOBAL_DR, "gold"],
                10,
                0,
                100,
            ) * 100,
            explosive_resist_silver_bp: config.int(
                &["hex_corruption", "affixes", CORRUPT_EXPLOSION_RESIST, "silver"],
                12,
                0,
                100,
            ) * 100,
            explosive_resist_gold_bp: config.int(
                &["hex_corruption", "affixes", CORRUPT_EXPLOSION_RESIST, "gold"],
                22,
                0,
                100,
            ) * 100,
            prismatic_affixes,
        }
    }

    pub fn is_enabled(&self, mode: GameMode, stage_index_zero_based: usize) -> bool {
        let stage_1based = stage_index_zero_based + 1;
        match mode {
            GameMode::Race => stage_1based >= self.race_start_stage,
            GameMode::Score => stage_1based >= self.score_start_stage,
        }
    }

    pub fn refresh_sun_cost(&self, mode: GameMode, reroll_tier: u8) -> i32 {
        if mode != GameMode::Score {
            return 0;
        }
        let idx = usize::from(reroll_tier);
        self.score_mode_refresh_sun_costs
            .get(idx)
            .or_else(|| self.score_mode_refresh_sun_costs.last())
            .copied()
            .unwrap_or(400)
    }

    pub fn reserve_score_stage_sun(&self, game_config: &GameConfig, tier: u8) -> i32 {
        let (default_open, default_flag, key) = match tier {
            1 => (25, 50, "1"),
            2 => (50, 100, "2"),
            3 => (100, 150, "3"),
            _ => return 0,
        };
        let open = game_config.int(
            &["perks", "reserve", "qualityPercents", key],
            default_open,
            0,
            2000,
        );
        let flag = game_config.int(&["perks", "reserve", "flagSun", key], default_flag, 0, 2000);
        open + flag
    }

    pub fn value(&self, i: usize, t: u8) -> i32 {
        match t {
            1 => [
                self.hp_silver as i32,
                self.armor_silver as i32,
                self.speed_silver as i32,
                self.bite_silver as i32,
                self.elem_resist_silver as i32,
                self.opening_sun_silver,
                self.supply_shortage_silver,
                self.global_dr_silver_bp,
                self.explosive_resist_silver_bp,
            ][i],
            2 => [
                self.hp_gold as i32,
                self.armor_gold as i32,
                self.speed_gold as i32,
                self.bite_gold as i32,
                self.elem_resist_gold as i32,
                self.opening_sun_gold,
                self.supply_shortage_gold,
                self.global_dr_gold_bp,
                self.explosive_resist_gold_bp,
            ][i],
            3 => self.prism[i],
            _ => 0,
        }
    }
    pub fn effect(&self, id: &str, t: u8) -> Option<Effect> {
        if let Some(i) = STATS.iter().position(|&k| k == id) {
            return Some(Effect::StatModifier(i, self.value(i, t)));
        }
        if let Some(i) = VOTES.iter().position(|&k| k == id) {
            return Some(Effect::StatModifier(i, [25, 25, 18, 35, 25][i]));
        }
        prismatic_bit(id).map(|b| Effect::MechanismTrait(1 << b))
    }
    pub fn resolve(&self, entries: &[PersonalCorruptionEntry]) -> Effective {
        let mut e = Effective::default();
        let mut mult_bps: [Vec<i32>; 2] = [Vec::new(), Vec::new()];
        for (id, t) in entries
            .iter()
            .chain(&self.team)
            .map(|a| (a.id.as_str(), a.tier))
            .chain(self.votes.iter().map(|&v| (v, 1)))
        {
            match self.effect(id, t) {
                Some(Effect::StatModifier(i, v)) if i >= MULTIPLICATIVE_START => {
                    mult_bps[i - MULTIPLICATIVE_START].push(v);
                }
                Some(Effect::StatModifier(i, v)) => e.stats[i] = (e.stats[i] + v).min(self.caps[i]),
                Some(Effect::MechanismTrait(m)) => e.mask |= m,
                None => {}
            }
        }
        for k in 0..2 {
            let idx = MULTIPLICATIVE_START + k;
            e.stats[idx] = resolve_multiplicative_bp(&mult_bps[k], self.caps[idx]);
        }
        e
    }
    pub fn aggregate_snapshot(
        &self,
        entries: &[PersonalCorruptionEntry],
    ) -> PersonalCorruptionSnapshot {
        let e = self.resolve(entries);
        PersonalCorruptionSnapshot {
            hp_bonus_pct: e.stats[0] as _,
            armor_bonus_pct: e.stats[1] as _,
            speed_bonus_pct: e.stats[2] as _,
            bite_bonus_pct: e.stats[3] as _,
            elem_resist_pct: e.stats[4] as _,
            prismatic_mask: e.mask,
            global_dr_bp: e.stats[7] as _,
            explosive_resist_bp: e.stats[8] as _,
        }
    }
    pub fn vote_ok(&self, id: &str, e: Effective) -> bool {
        match self.effect(id, 1) {
            Some(Effect::StatModifier(i, v)) => 2 * (self.caps[i] - e.stats[i]) >= v,
            _ => true,
        }
    }
    pub fn opening_sun_penalty(&self, entries: &[PersonalCorruptionEntry]) -> i32 {
        self.resolve(entries).stats[5]
    }
    pub fn supply_shortage_penalty(&self, entries: &[PersonalCorruptionEntry]) -> i32 {
        self.resolve(entries).stats[6]
    }
    pub fn clamp_transition_supply(
        &self,
        base_supply: i32,
        entries: &[PersonalCorruptionEntry],
    ) -> i32 {
        let penalty = self.supply_shortage_penalty(entries);
        (base_supply - penalty).max(self.min_transition_supply_sun)
    }

    pub fn clamp_opening_sun(
        &self,
        base_plus_bonuses: i32,
        entries: &[PersonalCorruptionEntry],
    ) -> i32 {
        let penalty = self.opening_sun_penalty(entries);
        if penalty <= 0 {
            return base_plus_bonuses;
        }
        (base_plus_bonuses - penalty).max(self.min_opening_sun)
    }

    pub fn eligible_pollutions(
        &self,
        tier: u8,
        mode: GameMode,
        projected_opening_sun: i32,
        held_prismatic_mask: u8,
        active_global_hexes: &[&str],
    ) -> Vec<String> {
        let mut best = (0, 1);
        let mut fallback = vec![];
        for team in [false, true] {
            if team && !self.pact {
                break;
            }
            let targets = if team {
                self.peers.as_slice()
            } else {
                std::slice::from_ref(&self.current)
            };
            let mut pool = vec![];
            if tier == 3 && mode == GameMode::Score {
                for id in &self.prismatic_affixes {
                    if id == "lethal_relay"
                        || active_global_hexes.contains(&id.as_str())
                    {
                        continue;
                    }
                    let bit = 1 << prismatic_bit(id).unwrap();
                    if targets
                        .iter()
                        .any(|e| (e.mask | if team { 0 } else { held_prismatic_mask }) & bit == 0)
                    {
                        pool.push(id.clone())
                    }
                }
            } else {
                for (i, &id) in STATS.iter().enumerate() {
                    if i == 5 && mode != GameMode::Race || i == 6 && mode != GameMode::Score {
                        continue;
                    }
                    let val = self.value(i, tier);
                    if val <= 0 {
                        continue;
                    }
                    let mut rem = if i >= MULTIPLICATIVE_START {
                        targets
                            .iter()
                            .map(|e| {
                                let cur = e.stats[i].clamp(0, self.caps[i]);
                                let next = self.caps[i].min(
                                    10_000 - ((10_000 - cur) * (10_000 - val) + 5_000) / 10_000,
                                );
                                (next - cur).max(0)
                            })
                            .max()
                            .unwrap_or(0)
                    } else {
                        targets
                            .iter()
                            .map(|e| self.caps[i] - e.stats[i])
                            .max()
                            .unwrap_or(0)
                    };
                    if i == 5 && !team {
                        rem = rem.min(projected_opening_sun - self.min_opening_sun)
                    }
                    if rem <= 0 {
                        continue;
                    }
                    if 2 * rem >= val {
                        pool.push(id.to_owned())
                    }
                    let lhs = i64::from(rem) * i64::from(best.1);
                    let rhs = i64::from(best.0) * i64::from(val);
                    if lhs > rhs {
                        fallback.clear();
                        best = (rem, val);
                        fallback.push(id.to_owned());
                    } else if lhs == rhs {
                        fallback.push(id.to_owned());
                    }
                }
            }
            if !pool.is_empty() {
                return pool;
            }
        }
        fallback.sort();
        fallback.dedup();
        fallback
    }

    pub fn roll_pollution<R: Rng + ?Sized>(
        &self,
        tier: u8,
        mode: GameMode,
        projected_opening_sun: i32,
        held_prismatic_mask: u8,
        active_global_hexes: &[&str],
        avoid: Option<&str>,
        rng: &mut R,
    ) -> Option<String> {
        let pool = self.eligible_pollutions(
            tier,
            mode,
            projected_opening_sun,
            held_prismatic_mask,
            active_global_hexes,
        );
        if pool.is_empty() {
            return None;
        }
        let filtered: Vec<&String> = match avoid {
            Some(prev) => pool.iter().filter(|id| id.as_str() != prev).collect(),
            None => Vec::new(),
        };
        let choices: Vec<&String> = if filtered.is_empty() {
            pool.iter().collect()
        } else {
            filtered
        };
        let idx = rng.random_range(0..choices.len());
        Some(choices[idx].clone())
    }

    pub fn roll_initial_slots<R: Rng + ?Sized>(
        &self,
        base_tier: u8,
        enabled: bool,
        mode: GameMode,
        projected_opening_sun: i32,
        held_prismatic_mask: u8,
        active_global_hexes: &[&str],
        rng: &mut R,
    ) -> [HexSlotState; 3] {
        std::array::from_fn(|_| {
            let mut slot = HexSlotState::clean(base_tier);
            if enabled && rng.random::<f32>() < self.initial_slot_pollute_chance {
                if let Some(pid) = self.roll_pollution(
                    base_tier,
                    mode,
                    projected_opening_sun,
                    held_prismatic_mask,
                    active_global_hexes,
                    None,
                    rng,
                ) {
                    slot.frame_state = HexSlotFrameState::PollutedNormal;
                    slot.pollution_id = Some(pid);
                }
            }
            if enabled {
                slot.next_reroll_guarantee = self.preview(&slot, mode, projected_opening_sun,
                    held_prismatic_mask, active_global_hexes, rng);
            }
            slot
        })
    }

    fn preview<R: Rng + ?Sized>(&self, slot: &HexSlotState, mode: GameMode, sun: i32,
        mask: u8, globals: &[&str], rng: &mut R) -> NextRerollGuarantee {
        use HexSlotFrameState::*;
        let (amp, pact) = match (slot.frame_state, slot.effective_tier) {
            (CleanNormal, 1 | 2) => (self.amp_chance_from_clean, self.pact_chance),
            (PollutedNormal, 1 | 2) => (self.amp_chance_from_polluted, self.pact_chance),
            (AmplifiedLocked, 2) => (self.second_step_amp_chance, 0.0),
            (PactLocked, 2) => (0.0, self.second_step_pact_chance),
            _ => return NextRerollGuarantee::None,
        };
        let roll = rng.random::<f32>();
        if roll < amp {
            return NextRerollGuarantee::Amplify;
        }
        if roll < amp + pact {
            let mut contract = self.clone();
            contract.pact = true;
            if !contract.eligible_pollutions(slot.effective_tier + 1, mode, sun, mask, globals).is_empty() {
                return NextRerollGuarantee::Pact;
            }
        }
        NextRerollGuarantee::None
    }

    /// Executes the authoritative 4-state slot transition on single-slot refresh.
    /// Returns `(chosen_candidate_tier, just_purified, just_promoted)`.
    /// `available_tiers` is `[t1_ok, t2_ok, t3_ok]`.
    pub fn step_slot_refresh<R: Rng + ?Sized>(
        &self,
        slot: &mut HexSlotState,
        corruption_enabled: bool,
        mode: GameMode,
        projected_opening_sun: i32,
        held_prismatic_mask: u8,
        active_global_hexes: &[&str],
        available_tiers: [bool; 3],
        advance_reroll_tier: bool,
        rng: &mut R,
    ) -> Result<(u8, bool, bool), &'static str> {
        let can_use_tier =
            |t: u8| -> bool { (1..=3).contains(&t) && available_tiers[usize::from(t - 1)] };

        let mut just_purified = false;
        let mut just_promoted = false;

        if !corruption_enabled {
            let clamped =
                clamp_available_tier(slot.effective_tier, available_tiers).ok_or("INVALID")?;
            slot.next_reroll_guarantee = NextRerollGuarantee::None;
            slot.effective_tier = clamped;
            slot.frame_state = HexSlotFrameState::CleanNormal;
            slot.pollution_id = None;
            if advance_reroll_tier {
                slot.reroll_tier = slot.reroll_tier.saturating_add(1);
            }
            return Ok((slot.effective_tier, false, false));
        }

        use HexSlotFrameState::*;
        let mut contract = self.clone();
        contract.pact = true;
        let target = slot.effective_tier + 1;
        if can_use_tier(target) {
            match slot.next_reroll_guarantee {
                NextRerollGuarantee::Amplify if slot.frame_state != PactLocked => {
                    just_purified = slot.frame_state == PollutedNormal;
                    slot.frame_state = AmplifiedLocked;
                    slot.pollution_id = None;
                    just_promoted = true;
                }
                NextRerollGuarantee::Pact if slot.frame_state != AmplifiedLocked => {
                    if let Some(id) = contract.roll_pollution(target, mode, projected_opening_sun,
                        held_prismatic_mask, active_global_hexes, None, rng) {
                        slot.frame_state = PactLocked;
                        slot.pollution_id = Some(id);
                        just_promoted = true;
                    }
                }
                _ => {}
            }
        }
        if just_promoted {
            slot.effective_tier = target;
            slot.promotion_steps += 1;
        } else {
            if !can_use_tier(slot.effective_tier) {
                return Err("INVALID");
            }
            match slot.frame_state {
                PactLocked => {
                    if let Some(id) = contract.roll_pollution(slot.effective_tier, mode, projected_opening_sun,
                        held_prismatic_mask, active_global_hexes, slot.pollution_id.as_deref(), rng) {
                        slot.pollution_id = Some(id);
                    }
                }
                AmplifiedLocked => {}
                _ => {
                    slot.frame_state = CleanNormal;
                    slot.pollution_id = None;
                }
            }
        }
        slot.next_reroll_guarantee = self.preview(slot, mode, projected_opening_sun,
            held_prismatic_mask, active_global_hexes, rng);
        if advance_reroll_tier {
            slot.reroll_tier = slot.reroll_tier.saturating_add(1);
        }
        Ok((slot.effective_tier, just_purified, just_promoted))
    }
}

fn clamp_available_tier(desired: u8, available: [bool; 3]) -> Option<u8> {
    let desired = desired.clamp(1, 3);
    if available[usize::from(desired - 1)] {
        return Some(desired);
    }
    for tier in (1..=desired).rev() {
        if available[usize::from(tier - 1)] {
            return Some(tier);
        }
    }
    for tier in (desired + 1)..=3 {
        if available[usize::from(tier - 1)] {
            return Some(tier);
        }
    }
    None
}

pub fn prismatic_bit(id: &str) -> Option<u8> {
    PRISMATIC_AFFIXES
        .iter()
        .position(|&candidate| candidate == id)
        .map(|idx| idx as u8)
}

pub fn is_valid_corruption_entry(id: &str, tier: u8) -> bool {
    match tier {
        1 | 2 => matches!(
            id,
            CORRUPT_HP
                | CORRUPT_ARMOR
                | CORRUPT_SPEED
                | CORRUPT_BITE
                | CORRUPT_ELEM_RESIST
                | CORRUPT_OPENING_SUN
                | CORRUPT_SUPPLY_SHORTAGE
                | CORRUPT_GLOBAL_DR
                | CORRUPT_EXPLOSION_RESIST
        ),
        3 => {
            prismatic_bit(id).is_some()
                || STATS[..6].contains(&id)
                || matches!(
                    id,
                    CORRUPT_GLOBAL_DR
                        | CORRUPT_EXPLOSION_RESIST
                        | "emergency_barrier"
                        | "low_hp_frenzy"
                        | "corrosive_deathrattle"
                        | "deflective_armor"
                        | "heavy_tenacity"
                )
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rand::RngCore;

    struct FixedRng {
        values: Vec<u32>,
        idx: usize,
    }

    impl FixedRng {
        fn from_f32s(floats: &[f32]) -> Self {
            // rand's StandardUniform for f32 uses top 24 bits of next_u32() >> 8 * 2^-24.
            let values = floats
                .iter()
                .map(|&f| {
                    let scaled = (f.clamp(0.0, 0.9999999) * ((1u32 << 24) as f32)) as u32;
                    scaled << 8
                })
                .collect();
            Self { values, idx: 0 }
        }
    }

    impl RngCore for FixedRng {
        fn next_u32(&mut self) -> u32 {
            let v = self.values.get(self.idx).copied().unwrap_or(0);
            self.idx += 1;
            v
        }
        fn next_u64(&mut self) -> u64 {
            let lo = u64::from(self.next_u32());
            let hi = u64::from(self.next_u32());
            (hi << 32) | lo
        }
        fn fill_bytes(&mut self, dest: &mut [u8]) {
            for chunk in dest.chunks_mut(4) {
                let bytes = self.next_u32().to_le_bytes();
                chunk.copy_from_slice(&bytes[..chunk.len()]);
            }
        }
    }

    #[test]
    fn initial_pollution_and_mutually_exclusive_previews() {
        use NextRerollGuarantee::*;
        let cfg = HexCorruptionConfig::from_game_config(&GameConfig::empty());
        for mode in [GameMode::Race, GameMode::Score] {
            for (roll, polluted) in [(0.349, true), (0.351, false)] {
                let mut rng = FixedRng::from_f32s(&[roll; 32]);
                for slot in cfg.roll_initial_slots(1, true, mode, 800, 0, &[], &mut rng) {
                    assert_eq!(slot.frame_state, if polluted { HexSlotFrameState::PollutedNormal }
                        else { HexSlotFrameState::CleanNormal });
                }
            }
            for (frame, a, p) in [
                (HexSlotFrameState::CleanNormal, 6, 7),
                (HexSlotFrameState::PollutedNormal, 3, 7),
                (HexSlotFrameState::AmplifiedLocked, 4, 0),
                (HexSlotFrameState::PactLocked, 0, 5),
            ] {
                let mut slot = HexSlotState::clean(2);
                slot.frame_state = frame;
                for i in 0..100 {
                    let mut rng = FixedRng::from_f32s(&[(i as f32 + 0.5) / 100.0]);
                    assert_eq!(cfg.preview(&slot, mode, 800, 0, &[], &mut rng),
                        if i < a { Amplify } else if i < a + p { Pact } else { None });
                }
                slot.effective_tier = 3;
                assert_eq!(cfg.preview(&slot, mode, 800, 0, &[], &mut FixedRng::from_f32s(&[0.])), None);
            }
        }
    }

    #[test]
    fn four_state_slot_transitions_and_second_step_prismatic() {
        let cfg = HexCorruptionConfig::from_game_config(&GameConfig::empty());

        assert_eq!(cfg.initial_slot_pollute_chance, 0.35);
        assert_eq!(cfg.refresh_clean_to_pollute_chance, 0.0);
        let mut rng = FixedRng::from_f32s(&[0.99; 100]);
        for mut slot in cfg.roll_initial_slots(1, true, GameMode::Race, 300, 0, &[], &mut rng) {
            assert_eq!(slot, HexSlotState::clean(1));
            for polluted in [false, true] {
                for next in [NextRerollGuarantee::None, NextRerollGuarantee::Amplify, NextRerollGuarantee::Pact] {
                    slot = HexSlotState::clean(1);
                    if polluted {
                        slot.frame_state = HexSlotFrameState::PollutedNormal;
                        slot.pollution_id = Some(CORRUPT_HP.into());
                    }
                    for step in 1..=2 {
                        slot.next_reroll_guarantee = next;
                        let (tier, purified, promoted) = cfg.step_slot_refresh(&mut slot, true,
                            GameMode::Race, 300, 0, &[], [true; 3], true, &mut rng).unwrap();
                        assert_eq!(promoted, next != NextRerollGuarantee::None);
                        assert_eq!(tier, if promoted { step + 1 } else { 1 });
                        assert_eq!(purified, polluted && step == 1 && next == NextRerollGuarantee::Amplify);
                        assert_eq!(slot.pollution_id.is_some(), next == NextRerollGuarantee::Pact);
                        assert_eq!(slot.next_reroll_guarantee, NextRerollGuarantee::None);
                    }
                    let before = slot.frame_state;
                    cfg.step_slot_refresh(&mut slot, true, GameMode::Race, 300, 0, &[], [true;3], false, &mut rng).unwrap();
                    assert_eq!(before, slot.frame_state);
                    assert_eq!(slot.pollution_id.is_some(), next == NextRerollGuarantee::Pact);
                }
            }
        }
        // 4. Higher-tier candidate exhausted -> safely clamp without promoting
        let mut clamp_slot = HexSlotState::clean(1);
        clamp_slot.next_reroll_guarantee = NextRerollGuarantee::Amplify;
        let mut rng_clamp = FixedRng::from_f32s(&[0.01, 0.99]); // would amp to T2, but T2 unavailable!
        let (tier_c, _, promoted_c) = cfg
            .step_slot_refresh(
                &mut clamp_slot,
                true,
                GameMode::Score,
                200,
                0,
                &[],
                [true, false, false],
                true,
                &mut rng_clamp,
            )
            .unwrap();
        assert_eq!(tier_c, 1);
        assert!(!promoted_c);
        assert_eq!(clamp_slot.frame_state, HexSlotFrameState::CleanNormal);
    }

    #[test]
    fn opening_sun_corruption_eligibility_and_floor_50() {
        let cfg = HexCorruptionConfig::from_game_config(&GameConfig::empty());
        // With 75 sun, the 50-sun floor leaves exactly half the gold penalty available.
        assert!(
            !cfg.eligible_pollutions(1, GameMode::Race, 50, 0, &[])
                .contains(&CORRUPT_OPENING_SUN.to_owned())
        );
        assert!(
            cfg.eligible_pollutions(1, GameMode::Race, 75, 0, &[])
                .contains(&CORRUPT_OPENING_SUN.to_owned())
        );
        assert!(
            cfg.eligible_pollutions(2, GameMode::Race, 75, 0, &[])
                .contains(&CORRUPT_OPENING_SUN.to_owned())
        );
        assert!(
            cfg.eligible_pollutions(2, GameMode::Race, 100, 0, &[])
                .contains(&CORRUPT_OPENING_SUN.to_owned())
        );
        // Race mode never rolls corrupt_supply_shortage; Score mode rolls corrupt_supply_shortage and never corrupt_opening_sun.
        assert!(
            !cfg.eligible_pollutions(1, GameMode::Race, 200, 0, &[])
                .contains(&CORRUPT_SUPPLY_SHORTAGE.to_owned())
        );
        assert!(
            !cfg.eligible_pollutions(1, GameMode::Score, 500, 0, &[])
                .contains(&CORRUPT_OPENING_SUN.to_owned())
        );
        assert!(
            cfg.eligible_pollutions(1, GameMode::Score, 500, 0, &[])
                .contains(&CORRUPT_SUPPLY_SHORTAGE.to_owned())
        );

        // Opening sun penalty hard floor >= 50.
        let entries = vec![
            PersonalCorruptionEntry {
                id: CORRUPT_OPENING_SUN.into(),
                tier: 2,
            }, // -50
            PersonalCorruptionEntry {
                id: CORRUPT_OPENING_SUN.into(),
                tier: 1,
            }, // -25
        ];
        assert_eq!(cfg.opening_sun_penalty(&entries), 75);
        assert_eq!(cfg.clamp_opening_sun(100, &entries), 50);
        assert_eq!(cfg.clamp_opening_sun(150, &entries), 75);

        // Supply shortage penalty hard floor >= 100.
        let score_entries = vec![
            PersonalCorruptionEntry {
                id: CORRUPT_SUPPLY_SHORTAGE.into(),
                tier: 2,
            }, // -200
            PersonalCorruptionEntry {
                id: CORRUPT_SUPPLY_SHORTAGE.into(),
                tier: 2,
            }, // -200
        ];
        assert_eq!(cfg.supply_shortage_penalty(&score_entries), 300);
        assert_eq!(cfg.clamp_transition_supply(400, &score_entries), 100);
    }

    #[test]
    fn shared_caps_and_pools() {
        let mut c = HexCorruptionConfig::from_game_config(&GameConfig::empty());
        let hp = |tier| PersonalCorruptionEntry {
            id: CORRUPT_HP.into(),
            tier,
        };
        c.hp_silver = 5;
        let a = vec![hp(1); 17];
        let b = vec![hp(1); 4];
        c.team.push(hp(3));
        assert_eq!((c.resolve(&a).stats[0], c.resolve(&b).stats[0]), (100, 65));
        c.votes.push("thick_hide");
        assert_eq!((c.resolve(&a).stats[0], c.resolve(&b).stats[0]), (100, 90));
        let mut c = HexCorruptionConfig::from_game_config(&GameConfig::empty());
        let race =
            |c: &HexCorruptionConfig, t| c.eligible_pollutions(t, GameMode::Race, 300, 0, &[]);
        c.current.stats[0] = 85;
        for t in 1..=3 {
            assert_eq!(race(&c, t).contains(&CORRUPT_HP.to_string()), t != 3);
        }
        for pact in [false, true] {
            c.pact = pact;
            assert!(race(&c, 3).iter().all(|s| STATS.contains(&s.as_str())));
            let p = c.eligible_pollutions(3, GameMode::Score, 300, 0, &[]);
            assert_eq!(p.len(), 5);
            assert!(!p.contains(&"lethal_relay".to_owned()));
            assert_eq!(prismatic_bit("steel_reinforcement"), Some(5));
        }
        c.current.mask = 63;
        assert!(
            c.eligible_pollutions(3, GameMode::Score, 300, 0, &[])
                .is_empty()
        );
        let mut gold = HexSlotState {
            next_reroll_guarantee: Default::default(),
            frame_state: HexSlotFrameState::PactLocked,
            effective_tier: 2,
            promotion_steps: 1,
            pollution_id: Some(CORRUPT_HP.into()),
            reroll_tier: 0,
        };
        c.second_step_pact_chance = 1.;
        gold.next_reroll_guarantee = NextRerollGuarantee::Pact;
        c.step_slot_refresh(
            &mut gold,
            true,
            GameMode::Score,
            300,
            63,
            &[],
            [true; 3],
            false,
            &mut FixedRng::from_f32s(&[0., 0.]),
        )
        .unwrap();
        assert_eq!(gold.frame_state, HexSlotFrameState::PactLocked);
        assert_eq!(gold.effective_tier, 2);
        assert!(gold.pollution_id.is_some());
        assert_eq!(gold.next_reroll_guarantee, NextRerollGuarantee::None);
        c.current.stats = c.caps;
        c.current.stats[0] -= 1;
        c.current.stats[1] -= 3;
        assert_eq!(race(&c, 3), ["corrupt_armor"]);
        assert!(!c.vote_ok("thick_hide", c.current));
        c.current.stats = c.caps;
        assert!(race(&c, 3).is_empty());
        c.initial_slot_pollute_chance = 1.;
        c.amp_chance_from_clean = 0.;
        c.pact_chance = 1.;
        let mut rng = FixedRng::from_f32s(&[0.; 12]);
        let mut slot =
            c.roll_initial_slots(1, true, GameMode::Race, 300, 0, &[], &mut rng)[0].clone();
        assert_eq!(slot, HexSlotState::clean(1));
        c.step_slot_refresh(
            &mut slot,
            true,
            GameMode::Race,
            300,
            0,
            &[],
            [true; 3],
            false,
            &mut rng,
        )
        .unwrap();
        assert_eq!(slot, HexSlotState::clean(1));
        c.peers.push(Effective::default());
        assert_eq!(race(&c, 2).len(), 8);
        c.current.stats[1] = 0;
        assert_eq!(race(&c, 2), ["corrupt_armor"]);
        assert_eq!(
            include_bytes!("../game_config.json").as_slice(),
            include_bytes!("../game_config.example.json").as_slice()
        );
    }

    #[test]
    fn multiplicative_dr_and_explosion_resist_stacking_and_thresholds() {
        let cfg = HexCorruptionConfig::from_game_config(
            &GameConfig::parse(include_bytes!("../game_config.json")).unwrap(),
        );
        let entry = |id: &str, tier: u8| PersonalCorruptionEntry {
            id: id.to_owned(),
            tier,
        };

        // 1. Standard stacking verification points for global_damage_reduction (500/1000/1500, cap 2500)
        assert_eq!(cfg.resolve(&[entry(CORRUPT_GLOBAL_DR, 1), entry(CORRUPT_GLOBAL_DR, 1)]).stats[7], 975);
        assert_eq!(cfg.resolve(&[entry(CORRUPT_GLOBAL_DR, 2), entry(CORRUPT_GLOBAL_DR, 2)]).stats[7], 1900);
        assert_eq!(cfg.resolve(&[entry(CORRUPT_GLOBAL_DR, 2), entry(CORRUPT_GLOBAL_DR, 3)]).stats[7], 2350);
        assert_eq!(cfg.resolve(&[entry(CORRUPT_GLOBAL_DR, 3), entry(CORRUPT_GLOBAL_DR, 2)]).stats[7], 2350);
        assert_eq!(cfg.resolve(&[entry(CORRUPT_GLOBAL_DR, 3), entry(CORRUPT_GLOBAL_DR, 3)]).stats[7], 2500);

        // 1b. Order invariance on half-bp boundary: 5% + 5% + 10% = exact 1877.5 bp -> 1878 bp in all 3 permutations
        for perm in [[500, 500, 1000], [500, 1000, 500], [1000, 500, 500]] {
            assert_eq!(resolve_multiplicative_bp(&perm, 2500), 1878);
        }
        for tiers in [[1u8, 1, 2], [1, 2, 1], [2, 1, 1]] {
            let items: Vec<_> = tiers.into_iter().map(|t| entry(CORRUPT_GLOBAL_DR, t)).collect();
            assert_eq!(cfg.resolve(&items).stats[7], 1878);
        }
        for perm in [[1200, 1200, 2200], [1200, 2200, 1200], [2200, 1200, 1200]] {
            assert_eq!(resolve_multiplicative_bp(&perm, 5500), 3960);
        }

        // 2. Standard stacking verification points for explosion_resistance (1200/2200/3500, cap 5500)
        assert_eq!(cfg.resolve(&[entry(CORRUPT_EXPLOSION_RESIST, 1), entry(CORRUPT_EXPLOSION_RESIST, 1)]).stats[8], 2256);
        assert_eq!(cfg.resolve(&[entry(CORRUPT_EXPLOSION_RESIST, 2), entry(CORRUPT_EXPLOSION_RESIST, 2)]).stats[8], 3916);
        assert_eq!(cfg.resolve(&[entry(CORRUPT_EXPLOSION_RESIST, 2), entry(CORRUPT_EXPLOSION_RESIST, 3)]).stats[8], 4930);
        assert_eq!(cfg.resolve(&[entry(CORRUPT_EXPLOSION_RESIST, 3), entry(CORRUPT_EXPLOSION_RESIST, 2)]).stats[8], 4930);
        assert_eq!(cfg.resolve(&[entry(CORRUPT_EXPLOSION_RESIST, 3), entry(CORRUPT_EXPLOSION_RESIST, 3)]).stats[8], 5500);

        // 3. Personal + Team Pact order invariance & snapshot export
        let mut with_team = cfg.clone();
        with_team.team.push(entry(CORRUPT_GLOBAL_DR, 3));
        with_team.team.push(entry(CORRUPT_EXPLOSION_RESIST, 3));
        let snap = with_team.aggregate_snapshot(&[
            entry(CORRUPT_GLOBAL_DR, 2),
            entry(CORRUPT_EXPLOSION_RESIST, 2),
        ]);
        assert_eq!(snap.global_dr_bp, 2350);
        assert_eq!(snap.explosive_resist_bp, 4930);

        // 4. 50% real-increment threshold boundaries
        let mut t = cfg.clone();
        t.current.stats = t.caps; // isolate the tested multiplicative stat
        for (idx, id, cases) in [
            (7usize, CORRUPT_GLOBAL_DR, [(1u8, 2250, 2251), (2, 2000, 2001), (3, 1750, 1751)]),
            (8usize, CORRUPT_EXPLOSION_RESIST, [(1u8, 4900, 4901), (2, 4400, 4401), (3, 3750, 3751)]),
        ] {
            for (tier, pass_cur, fail_cur) in cases {
                // Keep another stat uncapped so fallback does not mask the 50% filter.
                t.current.stats = t.caps;
                t.current.stats[0] = 0;
                t.current.stats[idx] = pass_cur;
                let pool_pass = t.eligible_pollutions(tier, GameMode::Race, 300, 0, &[]);
                assert!(pool_pass.contains(&id.to_owned()), "{id} tier {tier} at {pass_cur} should pass");

                t.current.stats[idx] = fail_cur;
                let pool_fail = t.eligible_pollutions(tier, GameMode::Race, 300, 0, &[]);
                assert!(!pool_fail.contains(&id.to_owned()), "{id} tier {tier} at {fail_cur} should fail");
            }
        }

        // 5. Fallback picks highest real_gain_bp / val_bp when all stats are below 50%
        t.current.stats = t.caps;
        t.current.stats[7] = 2400; // gain = 100 / 500 = 20%
        t.current.stats[8] = 5100; // gain = 400 / 1200 = 33.3%
        assert_eq!(
            t.eligible_pollutions(1, GameMode::Race, 300, 0, &[]),
            vec![CORRUPT_EXPLOSION_RESIST.to_owned()]
        );

        // 6. Race team vote pools never include global_damage_reduction / explosion_resistance / retired relay hexes
        for pool in crate::room_service::enemy_hex::POOLS {
            assert!(!pool.contains(&CORRUPT_GLOBAL_DR));
            assert!(!pool.contains(&CORRUPT_EXPLOSION_RESIST));
            assert!(!pool.contains(&"relay_momentum"));
            assert!(!pool.contains(&"lethal_relay"));
        }
    }
}
