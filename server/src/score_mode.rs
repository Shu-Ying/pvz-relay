use std::collections::HashSet;

use rand::Rng;

use crate::{
    game_config::GameConfig,
    stage::{
        ARMORED_SPAWNS, COLUMN_LIKE_YOU_SEE_EM, FULL_POOL, GIANT_TOSS_ARENA, LIGHTNING_NIGHT,
        MAX_WAVE_ENTRIES, MapTheme, NO_SPAWN_ARMOR, SNOW_SKATING, SpawnArmor, StageConfig, StageMap,
        WATERWAY_TRACKS, ZOMBIE_BACKUP_DANCER, ZOMBIE_BALLOON, ZOMBIE_BOBSLED, ZOMBIE_BUNGEE,
        ZOMBIE_CATAPULT, ZOMBIE_DANCER, ZOMBIE_DIGGER, ZOMBIE_DOLPHIN_RIDER, ZOMBIE_DOOR,
        ZOMBIE_DUCKY_TUBE, ZOMBIE_EXPLORER, ZOMBIE_FLAG, ZOMBIE_FOOTBALL, ZOMBIE_GARGANTUAR,
        ZOMBIE_IMP, ZOMBIE_JACK_IN_THE_BOX, ZOMBIE_LADDER, ZOMBIE_NEWSPAPER, ZOMBIE_NORMAL,
        ZOMBIE_PAIL, ZOMBIE_POGO, ZOMBIE_POLEVAULTER, ZOMBIE_REDEYE_GARGANTUAR, ZOMBIE_SNORKEL,
        ZOMBIE_TRAFFIC_CONE, ZOMBIE_YETI, ZOMBIE_ZAMBONI, ZOMBIE_TOMB_RAISER, ZombieSpawn,
        has_explorer, has_tomb_raiser, snow_skating_map_allowed,
    },
    stage_mutator::StageMutatorEntry,
};

pub const SCORE_STAGE_COUNT: usize = 4;
// Wire budget for both OPENING_SUN and STAGE_SUN, before the board's wallet cap.
pub const MAX_SCORE_SUN_BUDGET: i32 = 200_000;
pub const MAX_WAVE_PAYLOAD_BYTES: usize = 1000;
pub const VASE_DROP: &str = "vase_drop";
pub const PROTECT_SUNFLOWER: &str = "protect-sunflower";
pub const BLIND_BOX: &str = "blind_box";
pub const ACID_RAIN: &str = "acid_rain";
pub const PORTAL: &str = "portal";
pub const RANDOM_PROJECTILES: &str = "random_projectiles";

/// Score Mode exclusive functional hex perk IDs (Score Mode only, maxStage = 3, maxLevel = 1).
pub const HEX_SCORE_ROOT_RECYCLE_SILVER: &str = "score_root_recycle_silver";
pub const HEX_SCORE_ROOT_RECYCLE_GOLD: &str = "score_root_recycle_gold";
pub const HEX_SCORE_SUN_COMPOUND: &str = "score_sun_compound";
pub const HEX_SCORE_RUSH_HORN: &str = "score_rush_horn";
pub const HEX_SCORE_FRUGAL_REROLL: &str = "score_frugal_reroll";

pub const SCORE_EXCLUSIVE_HEX_IDS: [&str; 5] = [
    HEX_SCORE_ROOT_RECYCLE_SILVER,
    HEX_SCORE_ROOT_RECYCLE_GOLD,
    HEX_SCORE_SUN_COMPOUND,
    HEX_SCORE_RUSH_HORN,
    HEX_SCORE_FRUGAL_REROLL,
];

/// Score Mode banned sun-producing plants (SeedType enum values in ConstEnums.h).
pub const BANNED_SUN_PLANTS: [i32; 4] = [
    1,  // SEED_SUNFLOWER
    9,  // SEED_SUNSHROOM
    41, // SEED_TWINSUNFLOWER
    76, // SEED_PRIMAL_SUNFLOWER
];

/// Score Mode default unlocked starter plants (6 cards).
pub const STARTER_PLANTS: [i32; 6] = [
    0,  // SEED_PEASHOOTER
    3,  // SEED_WALLNUT
    4,  // SEED_POTATOMINE
    16, // SEED_LILYPAD
    32, // SEED_CABBAGEPULT
    33, // SEED_FLOWERPOT
];

/// Score Mode banned hex perk IDs.
pub const BANNED_HEX_IDS: [&str; 3] = [
    "production",
    "sunflower-grow-toward-the-sun",
    "sun-shroom-colony-resonance",
];

pub const DEFAULT_EXCLUDED_MUTATORS: [&str; 3] = [
    COLUMN_LIKE_YOU_SEE_EM,
    GIANT_TOSS_ARENA,
    VASE_DROP,
];

pub fn is_score_exclusive_hex(id: &str) -> bool {
    SCORE_EXCLUSIVE_HEX_IDS.contains(&id)
}

pub fn score_exclusive_hex_max_stage(config: &GameConfig, id: &str) -> usize {
    if !is_score_exclusive_hex(id) {
        return SCORE_STAGE_COUNT;
    }
    config.int(&["perks", id, "maxStage"], 3, 1, 4) as usize
}

pub fn is_score_exclusive_hex_allowed(config: &GameConfig, id: &str, stage_index_zero_based: usize) -> bool {
    if !is_score_exclusive_hex(id) {
        return true;
    }
    (stage_index_zero_based + 1) <= score_exclusive_hex_max_stage(config, id)
}

#[derive(Debug, Clone)]
pub struct ScoreModeConfig {
    pub allow_stage_mutators: bool,
    pub opening_sun: i32,
    pub transition_base_supply_sun: i32,
    pub min_transition_supply_sun: i32,
    pub stage_seed_slots: [u8; 4],
    pub stage_plant_picks: [u8; 4],
    pub stage_hex_picks: [u8; 4],
    pub stage_value_budgets: [u32; 3],
    pub stage_wave_counts: [u32; 3],
    pub bp_per_value: i64,
    pub p1_heavy_waves: [u32; 2],
    pub sun_drop_amount: i32,
    pub p4_sustain_bp_percent: u32,
    pub base_score_per_value: i64,
    pub default_plant_refund_percent: u32,
    pub stage_clear_bonus: [i64; 4],
    pub mower_bonus_per_slot: i64,
    pub remaining_sun_score_per_sun: i64,
    pub surviving_plant_score_per_sun: i64,
    pub yeti_max_per_run: u8,
    pub yeti_kill_sun: i32,
    pub yeti_kill_score: i64,
    pub element_resistance_min_stage: u8,
    pub endless_duration_ms: u64,
    pub endless_high_watermark: u32,
    pub endless_low_watermark: u32,
    pub endless_min_batch_interval_ms: u64,
    pub stage_clear_transition_ms: u64,
    pub rush_unlock_ms: u64,
    pub rush_fast_unlock_ms: u64,
    pub rush_window_ms: u64,
    pub rush_capsule_duration_ms: u64,
    pub rush_bonus_sun: i32,
    pub rush_temp_wave_value: u32,
    pub rush_breach_rescue_bp_percent: u32,
    pub hoarding_kill_sun_bonus_pct: u32,
    pub hoarding_kill_sun_min_bonus: i32,
    pub hoarding_coin_bonus_pct: u32,
    pub hoarding_score_per_100_coins: i64,
    pub charm_assist_score_multiplier_pct: i64,
    pub root_recycle_silver_pct: u32,
    pub root_recycle_gold_pct: u32,
    pub sun_compound_interest_pct: u32,
    pub sun_compound_max_interest: i32,
    pub rush_horn_bonus_sun: i32,
    pub rush_horn_bonus_mult_bp: u32,
    pub frugal_reroll_charges_per_stage: u8,
    pub excluded_mutators: Vec<String>,
}

impl Default for ScoreModeConfig {
    fn default() -> Self {
        Self {
            allow_stage_mutators: false,
            opening_sun: 800,
            transition_base_supply_sun: 400,
            min_transition_supply_sun: 100,
            stage_seed_slots: [8, 9, 10, 10],
            stage_plant_picks: [5, 2, 2, 2],
            stage_hex_picks: [3, 1, 1, 1],
            stage_value_budgets: [300, 440, 600],
            stage_wave_counts: [8, 10, 12],
            bp_per_value: 100,
            p1_heavy_waves: [4, 6],
            sun_drop_amount: 50,
            p4_sustain_bp_percent: 25,
            base_score_per_value: 50,
            default_plant_refund_percent: 0,
            stage_clear_bonus: [4_000, 6_000, 10_000, 15_000],
            mower_bonus_per_slot: 4_000,
            remaining_sun_score_per_sun: 1,
            surviving_plant_score_per_sun: 0,
            yeti_max_per_run: 2,
            yeti_kill_sun: 0,
            yeti_kill_score: 3_000,
            element_resistance_min_stage: 3,
            endless_duration_ms: 150_000,
            endless_high_watermark: 70,
            endless_low_watermark: 15,
            endless_min_batch_interval_ms: 1_500,
            stage_clear_transition_ms: 3_500,
            rush_unlock_ms: 8_000,
            rush_fast_unlock_ms: 2_000,
            rush_window_ms: 16_000,
            rush_capsule_duration_ms: 15_000,
            rush_bonus_sun: 150,
            rush_temp_wave_value: 30,
            rush_breach_rescue_bp_percent: 50,
            hoarding_kill_sun_bonus_pct: 0,
            hoarding_kill_sun_min_bonus: 0,
            hoarding_coin_bonus_pct: 20,
            // Hoarding no longer converts money to score; SCORE_HOARD stays parseable for older clients.
            hoarding_score_per_100_coins: 0,
            charm_assist_score_multiplier_pct: 150,
            root_recycle_silver_pct: 10,
            root_recycle_gold_pct: 20,
            sun_compound_interest_pct: 20,
            sun_compound_max_interest: 400,
            rush_horn_bonus_sun: 75,
            rush_horn_bonus_mult_bp: 25,
            frugal_reroll_charges_per_stage: 2,
            excluded_mutators: DEFAULT_EXCLUDED_MUTATORS.iter().map(|s| (*s).to_owned()).collect(),
        }
    }
}

impl ScoreModeConfig {
    fn allowed_spawn(&self, stage: usize, wave: u32, kind: u32) -> bool {
        match kind {
            ZOMBIE_BUNGEE => stage >= 3,
            ZOMBIE_BALLOON | ZOMBIE_DIGGER | ZOMBIE_REDEYE_GARGANTUAR | ZOMBIE_TOMB_RAISER => stage > 0,
            ZOMBIE_EXPLORER => stage > 0 || wave >= 4,
            ZOMBIE_FOOTBALL => stage > 0 || wave >= self.p1_heavy_waves[0],
            ZOMBIE_GARGANTUAR => stage > 0 || wave >= self.p1_heavy_waves[1],
            _ => true,
        }
    }

    pub fn from_game_config(config: &GameConfig) -> Self {
        let mut out = Self::default();
        out.allow_stage_mutators = config.boolean(&["score_mode", "allowStageMutators"], out.allow_stage_mutators);
        out.opening_sun = config.int(&["score_mode", "openingSun"], out.opening_sun, 50, 9990);
        out.transition_base_supply_sun =
            config.int(&["score_mode", "transitionBaseSupplySun"], out.transition_base_supply_sun, 0, 5000);
        out.min_transition_supply_sun =
            config.int(&["score_mode", "minTransitionSupplySun"], out.min_transition_supply_sun, 0, 5000);
        for i in 0..4 {
            let k = i.to_string();
            out.stage_seed_slots[i] = config.int(&["score_mode", "stageSeedSlots", &k], i32::from(out.stage_seed_slots[i]), 6, 11) as u8;
            out.stage_plant_picks[i] = config.int(&["score_mode", "stagePlantPicks", &k], i32::from(out.stage_plant_picks[i]), 0, 10) as u8;
            out.stage_hex_picks[i] = config.int(&["score_mode", "stageHexPicks", &k], i32::from(out.stage_hex_picks[i]), 0, 6) as u8;
            out.stage_clear_bonus[i] = i64::from(config.int(&["score_mode", "stageClearBonus", &k], out.stage_clear_bonus[i] as i32, 0, 1_000_000));
        }
        for i in 0..3 {
            let k = i.to_string();
            out.stage_value_budgets[i] =
                config.int(&["score_mode", "stageValueBudgets", &k], out.stage_value_budgets[i] as i32, 20, 5_000) as u32;
            out.stage_wave_counts[i] =
                config.int(&["score_mode", "stageWaveCounts", &k], out.stage_wave_counts[i] as i32, 1, 20) as u32;
        }
        out.bp_per_value = i64::from(config.int(&["score_mode", "bpPerValue"], out.bp_per_value as i32, 10, 1000));
        out.p1_heavy_waves = [
            config.int(&["score_mode", "p1FootballMinWave"], 4, 4, 8) as u32,
            config.int(&["score_mode", "p1GargantuarMinWave"], 6, 6, 8) as u32,
        ];
        out.sun_drop_amount = config.int(&["score_mode", "sunDropAmount"], out.sun_drop_amount, 5, 500);
        out.p4_sustain_bp_percent = config.int(&["score_mode", "p4SustainBpPercent"], out.p4_sustain_bp_percent as i32, 0, 100) as u32;
        out.base_score_per_value = i64::from(config.int(&["score_mode", "baseScorePerValue"], out.base_score_per_value as i32, 1, 10_000));
        out.default_plant_refund_percent =
            config.int(&["score_mode", "defaultPlantRefundPercent"], out.default_plant_refund_percent as i32, 0, 100) as u32;
        out.mower_bonus_per_slot = i64::from(config.int(&["score_mode", "mowerBonusPerSlot"], out.mower_bonus_per_slot as i32, 0, 100_000));
        out.remaining_sun_score_per_sun =
            i64::from(config.int(&["score_mode", "remainingSunScorePerSun"], out.remaining_sun_score_per_sun as i32, 0, 1_000));
        out.surviving_plant_score_per_sun =
            i64::from(config.int(&["score_mode", "survivingPlantScorePerSun"], out.surviving_plant_score_per_sun as i32, 0, 1_000));
        out.yeti_max_per_run = config.int(&["score_mode", "yetiMaxPerRun"], i32::from(out.yeti_max_per_run), 0, 4) as u8;
        out.yeti_kill_sun = config.int(&["score_mode", "yetiKillSun"], out.yeti_kill_sun, 0, 1000);
        out.yeti_kill_score = i64::from(config.int(&["score_mode", "yetiKillScore"], out.yeti_kill_score as i32, 0, 100_000));
        out.element_resistance_min_stage = config.int(&["score_mode", "elementResistanceMinStage"], i32::from(out.element_resistance_min_stage), 1, 5) as u8;
        out.endless_duration_ms = config.int(&["score_mode", "endlessDurationMs"], out.endless_duration_ms as i32, 10_000, 600_000) as u64;
        out.endless_high_watermark = config.int(&["score_mode", "endlessHighWatermark"], out.endless_high_watermark as i32, 20, 200) as u32;
        out.endless_low_watermark = config.int(&["score_mode", "endlessLowWatermark"], out.endless_low_watermark as i32, 1, 100) as u32;
        out.endless_min_batch_interval_ms = config.int(&["score_mode", "endlessMinBatchIntervalMs"], out.endless_min_batch_interval_ms as i32, 200, 10_000) as u64;
        out.stage_clear_transition_ms = config.int(&["score_mode", "stageClearTransitionMs"], out.stage_clear_transition_ms as i32, 1_000, 10_000) as u64;
        out.rush_unlock_ms = config.int(&["score_mode", "rushUnlockMs"], out.rush_unlock_ms as i32, 1_000, 60_000) as u64;
        out.rush_fast_unlock_ms = config.int(&["score_mode", "rushFastUnlockMs"], out.rush_fast_unlock_ms as i32, 500, 10_000) as u64;
        out.rush_window_ms = config.int(&["score_mode", "rushWindowMs"], out.rush_window_ms as i32, 3_000, 60_000) as u64;
        out.rush_capsule_duration_ms = config.int(&["score_mode", "rushCapsuleDurationMs"], out.rush_capsule_duration_ms as i32, 5_000, 180_000) as u64;
        out.rush_bonus_sun = config.int(&["score_mode", "rushBonusSun"], out.rush_bonus_sun, 0, 2_000);
        out.rush_temp_wave_value = config.int(&["score_mode", "rushTempWaveValue"], out.rush_temp_wave_value as i32, 1, 500) as u32;
        out.rush_breach_rescue_bp_percent =
            config.int(&["score_mode", "rushBreachRescueBpPercent"], out.rush_breach_rescue_bp_percent as i32, 0, 100) as u32;
        out.hoarding_kill_sun_bonus_pct = config.int(&["score_mode", "hoardingKillSunBonusPercent"], out.hoarding_kill_sun_bonus_pct as i32, 0, 100) as u32;
        out.hoarding_kill_sun_min_bonus = config.int(&["score_mode", "hoardingKillSunMinBonus"], out.hoarding_kill_sun_min_bonus, 0, 100);
        out.hoarding_coin_bonus_pct = config.int(&["score_mode", "hoardingCoinBonusPercent"], out.hoarding_coin_bonus_pct as i32, 0, 100) as u32;
        out.hoarding_score_per_100_coins = i64::from(config.int(&["score_mode", "hoardingScorePer100Coins"], out.hoarding_score_per_100_coins as i32, 0, 10_000));
        out.charm_assist_score_multiplier_pct =
            i64::from(config.int(&["score_mode", "charmAssistScoreMultiplierPercent"], out.charm_assist_score_multiplier_pct as i32, 0, 1000));

        out.root_recycle_silver_pct =
            config.int(&["perks", HEX_SCORE_ROOT_RECYCLE_SILVER, "recyclePercent"], out.root_recycle_silver_pct as i32, 0, 100) as u32;
        out.root_recycle_gold_pct =
            config.int(&["perks", HEX_SCORE_ROOT_RECYCLE_GOLD, "recyclePercent"], out.root_recycle_gold_pct as i32, 0, 100) as u32;
        out.sun_compound_interest_pct =
            config.int(&["perks", HEX_SCORE_SUN_COMPOUND, "interestPercent"], out.sun_compound_interest_pct as i32, 0, 100) as u32;
        out.sun_compound_max_interest =
            config.int(&["perks", HEX_SCORE_SUN_COMPOUND, "maxInterestSun"], out.sun_compound_max_interest, 0, 5000);
        out.rush_horn_bonus_sun =
            config.int(&["perks", HEX_SCORE_RUSH_HORN, "bonusSun"], out.rush_horn_bonus_sun, 0, 1000);
        out.rush_horn_bonus_mult_bp =
            config.int(&["perks", HEX_SCORE_RUSH_HORN, "bonusMultBp"], out.rush_horn_bonus_mult_bp as i32, 0, 200) as u32;
        out.frugal_reroll_charges_per_stage =
            config.int(&["perks", HEX_SCORE_FRUGAL_REROLL, "freeRerollsPerStage"], i32::from(out.frugal_reroll_charges_per_stage), 0, 10) as u8;

        if let Some(arr) = config.value(&["score_mode", "excludedMutators"]).and_then(serde_json::Value::as_array) {
            let parsed: Vec<String> = arr.iter().filter_map(|v| v.as_str().map(str::to_owned)).collect();
            if !parsed.is_empty() {
                out.excluded_mutators = parsed;
            }
        }
        out
    }

    pub fn is_mutator_excluded(&self, id: &str) -> bool {
        self.excluded_mutators.iter().any(|entry| entry == id)
    }

    /// Exact zombie value `cost` (1..=15) shared strictly between wave budget deduction and kill credit.
    pub fn zombie_value_cost(&self, config: Option<&GameConfig>, kind: u32, armor: SpawnArmor) -> u32 {
        if armor != NO_SPAWN_ARMOR {
            for (idx, &(_, variant)) in ARMORED_SPAWNS.iter().enumerate() {
                if variant.id == kind && variant.armor == armor {
                    let key = (idx + 1).to_string();
                    if let Some(cfg) = config {
                        return cfg.int(&["variants", &key, "cost"], variant.cost as i32, 1, 15) as u32;
                    }
                    return variant.cost;
                }
            }
            // Fallback for custom armor combinations
            let helm_v = |h: Option<u8>| match h {
                Some(1) => 1,
                Some(2) => 3,
                Some(3) => 4,
                _ => 0,
            };
            let shield_v = |s: Option<u8>| match s {
                Some(1) => 3,
                Some(2) => 1,
                _ => 0,
            };
            return (1 + helm_v(armor.helm_type) + helm_v(armor.extra_helm_type) + shield_v(armor.shield_type)).clamp(1, 15);
        }
        let default = match kind {
            ZOMBIE_NORMAL | ZOMBIE_FLAG | ZOMBIE_DUCKY_TUBE => 1,
            ZOMBIE_TRAFFIC_CONE | ZOMBIE_NEWSPAPER => 2,
            ZOMBIE_PAIL | ZOMBIE_DOOR | ZOMBIE_POLEVAULTER | ZOMBIE_SNORKEL | ZOMBIE_DOLPHIN_RIDER => 4,
            ZOMBIE_DANCER | ZOMBIE_BALLOON | ZOMBIE_EXPLORER | ZOMBIE_TOMB_RAISER => 5,
            ZOMBIE_FOOTBALL
            | ZOMBIE_JACK_IN_THE_BOX
            | ZOMBIE_POGO
            | ZOMBIE_DIGGER
            | ZOMBIE_LADDER
            | ZOMBIE_CATAPULT
            | ZOMBIE_BUNGEE
            | ZOMBIE_BOBSLED => 6,
            ZOMBIE_ZAMBONI => 7,
            ZOMBIE_GARGANTUAR => 10,
            ZOMBIE_REDEYE_GARGANTUAR => 15,
            ZOMBIE_BACKUP_DANCER | ZOMBIE_IMP | ZOMBIE_YETI => 0,
            _ => 0,
        };
        if let Some(cfg) = config {
            let key = kind.to_string();
            cfg.int(&["score_mode", "zombieValueCosts", &key], default as i32, 0, 15) as u32
        } else {
            default
        }
    }
}

pub fn is_banned_hex(id: &str) -> bool {
    BANNED_HEX_IDS.contains(&id)
}

/// Standard Sebastiano Vigna SplitMix64 step (must match C++ SplitMix64 identically).
#[inline]
pub fn splitmix64_next(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

#[inline]
pub fn splitmix64_seed(seed: u64, seq: u64) -> u64 {
    let mut state = seed ^ seq.wrapping_mul(0x9e37_79b9_7f4a_7c15);
    let _ = splitmix64_next(&mut state);
    state
}

pub fn terrain_id(map: StageMap) -> &'static str {
    match map {
        StageMap::Day => "day",
        StageMap::Night => "night",
        StageMap::Pool => "pool",
        StageMap::Fog => "fog",
        StageMap::Roof => "roof",
    }
}

pub fn terrain_name(map: StageMap) -> &'static str {
    match map {
        StageMap::Day => "前院白天",
        StageMap::Night => "前院黑夜",
        StageMap::Pool => "泳池",
        StageMap::Fog => "浓雾",
        StageMap::Roof => "屋顶",
    }
}

pub fn mutator_name(id: &str) -> &str {
    match id {
        BLIND_BOX => "盲盒僵尸",
        PROTECT_SUNFLOWER => "守护金向日葵",
        FULL_POOL => "全水路泳池",
        WATERWAY_TRACKS => "水道轨路",
        LIGHTNING_NIGHT => "雷电之夜",
        ACID_RAIN => "酸雨侵蚀",
        PORTAL => "传送门",
        RANDOM_PROJECTILES => "随机子弹",
        SNOW_SKATING => "暴雪冰道",
        COLUMN_LIKE_YOU_SEE_EM => "排山倒海",
        GIANT_TOSS_ARENA => "巨人投掷场",
        VASE_DROP => "砸罐空投",
        _ => id,
    }
}

#[derive(Debug, Clone)]
pub struct ScoreStagePlan {
    pub map: StageMap,
    pub map_theme: MapTheme,
    pub mutator_id: Option<String>,
}

const ALL_MAPS: [StageMap; 5] = [
    StageMap::Day,
    StageMap::Night,
    StageMap::Pool,
    StageMap::Fog,
    StageMap::Roof,
];

fn mutator_allowed_on_map(id: &str, map: StageMap, snow_allow_fog: bool) -> bool {
    match id {
        WATERWAY_TRACKS => map == StageMap::Day,
        // Forced backgrounds must agree with the pre-rolled terrain.
        FULL_POOL => map == StageMap::Pool,
        COLUMN_LIKE_YOU_SEE_EM => map == StageMap::Roof,
        LIGHTNING_NIGHT => map != StageMap::Fog,
        SNOW_SKATING => snow_skating_map_allowed(map, snow_allow_fog),
        _ => true,
    }
}

/// Pre-roll 4 distinct standard terrains from 5 maps.
/// When `cfg.allow_stage_mutators == false` (default), all 10 stage mutators are skipped cleanly.
pub fn build_score_stage_plans(
    registry: &[StageMutatorEntry],
    snow_allow_fog: bool,
    cfg: &ScoreModeConfig,
    rng: &mut impl Rng,
) -> Vec<ScoreStagePlan> {
    // Reserve one front yard for P1, then shuffle only the four remaining maps.
    let mut maps = ALL_MAPS;
    maps.swap(0, rng.random_range(0..=1));
    for i in (2..maps.len()).rev() {
        let j = rng.random_range(1..=i);
        maps.swap(i, j);
    }
    let chosen_maps = &maps[..SCORE_STAGE_COUNT];
    if !cfg.allow_stage_mutators {
        return chosen_maps
            .iter()
            .map(|&map| ScoreStagePlan { map, map_theme: MapTheme::Classic, mutator_id: None })
            .collect();
    }

    let mut used_mutators = HashSet::new();
    let mut plans = Vec::with_capacity(SCORE_STAGE_COUNT);
    for (index, &map) in chosen_maps.iter().enumerate() {
        let candidates: Vec<&StageMutatorEntry> = registry
            .iter()
            .filter(|entry| {
                entry.enabled
                    && entry.base_weight > 0.0
                    && !crate::weather::retired(&entry.id)
                    && !cfg.is_mutator_excluded(&entry.id)
                    && !used_mutators.contains(entry.id.as_str())
                    && (index != 0 || entry.id != WATERWAY_TRACKS)
                    && mutator_allowed_on_map(&entry.id, map, snow_allow_fog)
            })
            .collect();
        let mutator_id = if candidates.is_empty() {
            None
        } else {
            let total_w: f64 = candidates.iter().map(|c| f64::from(c.base_weight)).sum();
            let mut pick = rng.random::<f64>() * total_w;
            let mut chosen = candidates[0].id.clone();
            for entry in &candidates {
                pick -= f64::from(entry.base_weight);
                if pick <= 0.0 {
                    chosen = entry.id.clone();
                    break;
                }
            }
            used_mutators.insert(chosen.clone());
            Some(chosen)
        };
        plans.push(ScoreStagePlan { map, map_theme: MapTheme::Classic, mutator_id });
    }
    plans
}

pub fn assign_score_stage_themes(
    plans: &mut [ScoreStagePlan],
    config: &GameConfig,
    shared_extensions: &[u64],
    wave_seed: u64,
) {
    for (index, plan) in plans.iter_mut().enumerate() {
        plan.map_theme = crate::stage::roll_stage_map_theme(
            plan.map,
            index,
            crate::stage::ThemeDraw::Score,
            config,
            shared_extensions,
            wave_seed,
        );
    }
}

pub fn build_score_stage_configs(plans: &[ScoreStagePlan]) -> Vec<StageConfig> {
    const EMPTY: &[u32] = &[ZOMBIE_NORMAL];
    plans
        .iter()
        .map(|plan| StageConfig {
            map: plan.map,
            map_theme: plan.map_theme,
            flags: 1,
            base: 1.0,
            step: 1.0,
            zombie_pool: EMPTY,
        })
        .collect()
}

fn spawn_wire_bytes(spawn: ZombieSpawn) -> usize {
    let mut len = if spawn.kind >= 10 { 2 } else { 1 };
    if spawn.armor != NO_SPAWN_ARMOR {
        // ":h:e:s" = 6 bytes
        len += 6;
    }
    len + 1 // comma separator
}

/// Deterministic candidate table shared between Rust P1-P3 / P4 and C++ P4 SplitMix64.
/// Order is canonical and MUST match C++ `BuildEndlessCandidates`!
/// P1-P3 (`stage_index < 3`) strictly excludes `ZOMBIE_BUNGEE`; P4 (`stage_index >= 3`) allows it.
pub fn build_score_candidates(
    map: StageMap,
    map_theme: MapTheme,
    mutator_id: Option<&str>,
    has_explorer_ext: bool,
    stage_index: usize, // 0=P1, 1=P2, 2=P3, 3=P4
    explorer_weight_mult: f64,
) -> Vec<(ZombieSpawn, u32)> {
    build_score_candidates_with_ext(
        map,
        map_theme,
        mutator_id,
        has_explorer_ext,
        false,
        stage_index,
        explorer_weight_mult,
        1.5,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn build_score_candidates_with_ext(
    map: StageMap,
    map_theme: MapTheme,
    mutator_id: Option<&str>,
    has_explorer_ext: bool,
    has_tomb_raiser_ext: bool,
    stage_index: usize, // 0=P1, 1=P2, 2=P3, 3=P4
    explorer_weight_mult: f64,
    tomb_raiser_weight_mult: f64,
) -> Vec<(ZombieSpawn, u32)> {
    let full_pool = mutator_id == Some(FULL_POOL);
    let waterway = mutator_id == Some(WATERWAY_TRACKS);
    let snow = matches!(mutator_id, Some(SNOW_SKATING | "frozen_pool"));
    let is_water_map = map.is_six_row() || waterway;
    let is_mixed_water = is_water_map || full_pool;

    let mut out: Vec<(ZombieSpawn, u32)> = Vec::new();
    let mut push = |kind: u32, armor: SpawnArmor, weight: u32| {
        if weight > 0 {
            out.push((ZombieSpawn { kind, armor }, weight));
        }
    };

    if full_pool {
        push(ZOMBIE_DUCKY_TUBE, NO_SPAWN_ARMOR, 30);
        push(ZOMBIE_NORMAL, NO_SPAWN_ARMOR, 20);
        push(ZOMBIE_TRAFFIC_CONE, NO_SPAWN_ARMOR, 26);
        push(ZOMBIE_PAIL, NO_SPAWN_ARMOR, 22);
        push(ZOMBIE_SNORKEL, NO_SPAWN_ARMOR, 24);
        push(ZOMBIE_DOLPHIN_RIDER, NO_SPAWN_ARMOR, 22);
        push(ZOMBIE_BALLOON, NO_SPAWN_ARMOR, if stage_index >= 1 { 20 } else { 10 });
        if stage_index >= 3 {
            push(ZOMBIE_BUNGEE, NO_SPAWN_ARMOR, 10);
        }
        for &(_, variant) in ARMORED_SPAWNS.iter() {
            if variant.id == ZOMBIE_DUCKY_TUBE {
                push(variant.id, variant.armor, if stage_index >= 1 { 12 } else { 6 });
            }
        }
        return out;
    }

    push(ZOMBIE_NORMAL, NO_SPAWN_ARMOR, 28);
    push(ZOMBIE_TRAFFIC_CONE, NO_SPAWN_ARMOR, 30);
    push(ZOMBIE_NEWSPAPER, NO_SPAWN_ARMOR, 22);
    push(ZOMBIE_POLEVAULTER, NO_SPAWN_ARMOR, 20);
    push(ZOMBIE_PAIL, NO_SPAWN_ARMOR, 24);
    push(ZOMBIE_DOOR, NO_SPAWN_ARMOR, 20);

    if has_explorer_ext && !is_mixed_water {
        let explorer_w = if map_theme == MapTheme::AncientEgypt {
            (18.0_f64 * explorer_weight_mult).round().max(1.0) as u32
        } else {
            18
        };
        push(ZOMBIE_EXPLORER, NO_SPAWN_ARMOR, explorer_w);
    }
    if has_tomb_raiser_ext && !is_mixed_water && stage_index >= 1 {
        let tomb_raiser_w = if map_theme == MapTheme::AncientEgypt {
            (16.0_f64 * tomb_raiser_weight_mult).round().max(1.0) as u32
        } else {
            16
        };
        push(ZOMBIE_TOMB_RAISER, NO_SPAWN_ARMOR, tomb_raiser_w);
    }
    if map != StageMap::Roof {
        push(ZOMBIE_DANCER, NO_SPAWN_ARMOR, if stage_index >= 1 { 16 } else { 8 });
        push(ZOMBIE_DIGGER, NO_SPAWN_ARMOR, if stage_index >= 1 { 14 } else { 6 });
    }
    if is_water_map && !snow {
        push(ZOMBIE_DUCKY_TUBE, NO_SPAWN_ARMOR, 18);
        push(ZOMBIE_SNORKEL, NO_SPAWN_ARMOR, 18);
        push(ZOMBIE_DOLPHIN_RIDER, NO_SPAWN_ARMOR, 18);
    }
    if snow {
        push(ZOMBIE_BOBSLED, NO_SPAWN_ARMOR, 22);
    }
    push(ZOMBIE_GARGANTUAR, NO_SPAWN_ARMOR, 10);
    push(ZOMBIE_FOOTBALL, NO_SPAWN_ARMOR, 16);
    if stage_index >= 1 {
        push(ZOMBIE_REDEYE_GARGANTUAR, NO_SPAWN_ARMOR, 8);
        push(ZOMBIE_BALLOON, NO_SPAWN_ARMOR, 14);
        push(ZOMBIE_POGO, NO_SPAWN_ARMOR, 14);
        push(ZOMBIE_JACK_IN_THE_BOX, NO_SPAWN_ARMOR, 12);
        push(ZOMBIE_LADDER, NO_SPAWN_ARMOR, 14);
    }
    if stage_index >= 2 {
        if map != StageMap::Roof {
            push(ZOMBIE_ZAMBONI, NO_SPAWN_ARMOR, 12);
        }
        push(ZOMBIE_CATAPULT, NO_SPAWN_ARMOR, 12);
    }
    if stage_index >= 3 {
        push(ZOMBIE_BUNGEE, NO_SPAWN_ARMOR, 10);
    }

    // 15 multi-armor variants (canonical order matches ARMORED_SPAWNS)
    let variant_max_stage = match stage_index {
        0 => 4,
        1 => 10,
        _ => ARMORED_SPAWNS.len(),
    };
    for &(_, variant) in ARMORED_SPAWNS.iter().take(variant_max_stage) {
        let water_variant = variant.id == ZOMBIE_DUCKY_TUBE;
        if water_variant && (!is_water_map || snow) {
            continue;
        }
        push(variant.id, variant.armor, 10);
    }

    out
}

/// Fill an exact integer value budget (`cost` units, 0 remainder) within `max_entries` (<= 199)
/// and `max_payload_bytes`. When approaching entry or byte limits, automatically merges/upgrades
/// multiple low-cost entries into equal-total-value legal higher-tier/armored zombies so zero
/// value is ever lost or truncated.
pub fn fill_value_budget_exact(
    budget: u32,
    max_entries: usize,
    max_payload_bytes: usize,
    candidates: &[(ZombieSpawn, u32, u32)], // (spawn, weight, cost)
    fallback_1: ZombieSpawn,
    rng_state: &mut u64,
) -> Vec<ZombieSpawn> {
    let mut wave: Vec<(ZombieSpawn, u32)> = Vec::new();
    let mut remaining = budget;
    let mut payload_bytes = 0usize;

    while remaining > 0 && wave.len() < max_entries {
        let slots_left = max_entries - wave.len();
        let min_value_needed = if slots_left == 1 {
            remaining
        } else {
            ((remaining as usize + slots_left - 1) / slots_left) as u32
        };
        let mut eligible: Vec<(ZombieSpawn, u32, u32)> = candidates
            .iter()
            .copied()
            .filter(|&(spawn, weight, cost)| {
                weight > 0
                    && cost >= 1
                    && cost <= remaining
                    && cost >= min_value_needed
                    && payload_bytes + spawn_wire_bytes(spawn) <= max_payload_bytes
            })
            .collect();
        if eligible.is_empty() {
            eligible = candidates
                .iter()
                .copied()
                .filter(|&(spawn, weight, cost)| {
                    weight > 0
                        && cost >= 1
                        && cost <= remaining
                        && payload_bytes + spawn_wire_bytes(spawn) <= max_payload_bytes
                })
                .collect();
            if !eligible.is_empty() && slots_left <= 6 {
                let max_val = eligible.iter().map(|e| e.2).max().unwrap_or(1);
                eligible.retain(|e| e.2 == max_val);
            }
        }
        let Some((chosen, cost)) = (if eligible.is_empty() {
            if payload_bytes + spawn_wire_bytes(fallback_1) <= max_payload_bytes {
                Some((fallback_1, 1))
            } else {
                None
            }
        } else {
            let total_w: u64 = eligible.iter().map(|e| u64::from(e.1)).sum();
            let mut roll = splitmix64_next(rng_state) % total_w.max(1);
            let mut pick = (eligible[0].0, eligible[0].2);
            for &(spawn, weight, cost) in &eligible {
                if roll < u64::from(weight) {
                    pick = (spawn, cost);
                    break;
                }
                roll -= u64::from(weight);
            }
            Some(pick)
        }) else {
            break;
        };

        wave.push((chosen, cost));
        payload_bytes += spawn_wire_bytes(chosen);
        remaining -= cost;
    }

    // Merge / upgrade conservation pass: if entry cap (199) or wire byte cap left remaining value > 0,
    // upgrade low-cost entries in place (or merge two low-cost entries into a single higher-cost entry
    // to free a slot & wire bytes) until remaining == 0.
    let mut safety = 0usize;
    while remaining > 0 && safety < 1024 {
        safety += 1;
        // 1. Try direct in-place upgrade of the cheapest entry to absorb up to `remaining` cost.
        let mut best_upgrade: Option<(usize, ZombieSpawn, u32, usize)> = None;
        for (idx, &(cur_sp, cur_cost)) in wave.iter().enumerate() {
            let cur_bytes = spawn_wire_bytes(cur_sp);
            for &(cand_sp, _, cand_cost) in candidates {
                if cand_cost <= cur_cost {
                    continue;
                }
                let gain = cand_cost - cur_cost;
                if gain > remaining {
                    continue;
                }
                let cand_bytes = spawn_wire_bytes(cand_sp);
                if payload_bytes - cur_bytes + cand_bytes > max_payload_bytes {
                    continue;
                }
                if best_upgrade.map_or(true, |b| gain > b.2 - wave[b.0].1) {
                    best_upgrade = Some((idx, cand_sp, cand_cost, cand_bytes));
                }
            }
        }
        if let Some((idx, cand_sp, cand_cost, cand_bytes)) = best_upgrade {
            let (old_sp, old_cost) = wave[idx];
            payload_bytes = payload_bytes - spawn_wire_bytes(old_sp) + cand_bytes;
            remaining -= cand_cost - old_cost;
            wave[idx] = (cand_sp, cand_cost);
            continue;
        }

        // 2. Otherwise merge two low-cost entries into one higher-cost legal candidate with exact
        //    value `c1 + c2 + extra` (0 <= extra <= remaining) to shrink count/bytes and absorb value.
        let mut merged = false;
        let mut indices: Vec<usize> = (0..wave.len()).collect();
        indices.sort_by_key(|&i| wave[i].1);
        'outer: for a_pos in 0..indices.len() {
            for b_pos in (a_pos + 1)..indices.len() {
                let ia = indices[a_pos];
                let ib = indices[b_pos];
                let combined_cost = wave[ia].1 + wave[ib].1;
                let freed_bytes = spawn_wire_bytes(wave[ia].0) + spawn_wire_bytes(wave[ib].0);
                if let Some(&(cand_sp, _, cand_cost)) = candidates
                    .iter()
                    .filter(|&&(sp, _, c)| {
                        c >= combined_cost
                            && c - combined_cost <= remaining
                            && payload_bytes - freed_bytes + spawn_wire_bytes(sp) <= max_payload_bytes
                    })
                    .max_by_key(|e| e.2)
                {
                    let (hi, lo) = if ia > ib { (ia, ib) } else { (ib, ia) };
                    wave.remove(hi);
                    wave[lo] = (cand_sp, cand_cost);
                    payload_bytes = payload_bytes - freed_bytes + spawn_wire_bytes(cand_sp);
                    remaining -= cand_cost - combined_cost;
                    merged = true;
                    break 'outer;
                }
            }
        }
        if merged {
            // If merging freed a slot and bytes, try appending one more entry if needed.
            if remaining > 0 && wave.len() < max_entries {
                if let Some(&(cand_sp, _, cand_cost)) = candidates
                    .iter()
                    .filter(|&&(sp, _, c)| {
                        c >= 1 && c <= remaining && payload_bytes + spawn_wire_bytes(sp) <= max_payload_bytes
                    })
                    .max_by_key(|e| e.2)
                {
                    wave.push((cand_sp, cand_cost));
                    payload_bytes += spawn_wire_bytes(cand_sp);
                    remaining -= cand_cost;
                }
            }
            continue;
        }
        break;
    }

    wave.into_iter().map(|(sp, _)| sp).collect()
}

/// Generate heterogeneous equal-value waves for a single seat in Score Mode (P1..P3).
/// Guarantees `sum(zombie_value_cost) == stage_value_budgets[stage_index]` (0 remainder) across the stage!
pub fn generate_score_stage_waves(
    stage_index: usize,
    map: StageMap,
    map_theme: MapTheme,
    mutator_id: Option<&str>,
    extensions: &[u64],
    wave_seed: u64,
    seat_salt: u64,
    cfg: &ScoreModeConfig,
    game_config: &GameConfig,
) -> Vec<Vec<ZombieSpawn>> {
    if stage_index >= 3 {
        // P4 endless does not use pre-generated fixed waves.
        return Vec::new();
    }
    let total_budget = cfg.stage_value_budgets[stage_index];
    let wave_count = cfg.stage_wave_counts[stage_index].max(1) as usize;
    let mut rng_state = splitmix64_seed(wave_seed ^ seat_salt, stage_index as u64 + 1);

    let fallback_1 = if mutator_id == Some(FULL_POOL) {
        ZombieSpawn { kind: ZOMBIE_DUCKY_TUBE, armor: NO_SPAWN_ARMOR }
    } else {
        ZombieSpawn { kind: ZOMBIE_NORMAL, armor: NO_SPAWN_ARMOR }
    };

    let raw_candidates = build_score_candidates_with_ext(
        map,
        map_theme,
        mutator_id,
        has_explorer(extensions),
        has_tomb_raiser(extensions),
        stage_index,
        game_config.ancient_egypt_explorer_weight_multiplier(),
        game_config.ancient_egypt_tomb_raiser_weight_multiplier(),
    );
    let stage_candidates: Vec<(ZombieSpawn, u32, u32)> = raw_candidates
        .into_iter()
        .map(|(spawn, weight)| {
            let cost = cfg.zombie_value_cost(Some(game_config), spawn.kind, spawn.armor);
            (spawn, weight, cost)
        })
        .filter(|&(sp, _, cost)| cost >= 1 && sp.kind != ZOMBIE_BUNGEE)
        .collect();

    // Gentle early 2-3 waves, steep mid/late ramp, final flag wave peak.
    let wave_weights: Vec<u32> = (0..wave_count)
        .map(|i| {
            let n = wave_count as u32;
            let idx = i as u32;
            let mut w = if idx == 0 {
                3
            } else if idx == 1 {
                5
            } else if idx == 2 && n >= 10 {
                8
            } else {
                // Quadratic-like ramp in mid/late waves
                let shifted = idx.saturating_sub(1);
                6 + shifted * 4 + (shifted * shifted) / 2
            };
            if i + 1 == wave_count {
                w += 10 + n;
            }
            w
        })
        .collect();
    let weight_sum: u32 = wave_weights.iter().sum::<u32>().max(1);
    let mut wave_budgets = vec![0u32; wave_count];
    let mut assigned = 0u32;
    for (i, &w) in wave_weights.iter().enumerate() {
        let min_b = if i + 1 == wave_count { 2 } else { 1 };
        let b = ((total_budget * w) / weight_sum).max(min_b);
        wave_budgets[i] = b;
        assigned += b;
    }
    while assigned < total_budget {
        wave_budgets[wave_count - 1] += 1;
        assigned += 1;
    }
    while assigned > total_budget {
        if let Some(slot) = wave_budgets.iter_mut().rev().find(|b| **b > 2) {
            *slot -= 1;
            assigned -= 1;
        } else {
            break;
        }
    }

    let mut waves = Vec::with_capacity(wave_count);
    for (wave_idx, mut wave_budget) in wave_budgets.into_iter().enumerate() {
        let is_final = wave_idx + 1 == wave_count;
        let mut wave = Vec::new();
        let mut used_bytes = 0usize;
        if is_final && wave_budget >= 1 {
            let flag = ZombieSpawn { kind: ZOMBIE_FLAG, armor: NO_SPAWN_ARMOR };
            wave.push(flag);
            used_bytes += spawn_wire_bytes(flag);
            wave_budget -= 1;
        }
        // Early 2-3 waves suppress heavy elites and damp elite weights so low opening sun can ramp cleanly.
        let candidates: Vec<_> = stage_candidates.iter().copied()
            .filter(|(sp, _, _)| cfg.allowed_spawn(stage_index, wave_idx as u32 + 1, sp.kind))
            .collect();
        let wave_candidates: Vec<(ZombieSpawn, u32, u32)> = if wave_idx == 0 {
            candidates
                .iter()
                .copied()
                .filter(|&(sp, _, c)| c <= 4 && sp.kind != ZOMBIE_GARGANTUAR && sp.kind != ZOMBIE_REDEYE_GARGANTUAR)
                .map(|(sp, w, c)| (sp, if c >= 4 { (w / 2).max(1) } else { w }, c))
                .collect()
        } else if wave_idx == 1 {
            candidates
                .iter()
                .copied()
                .filter(|&(sp, _, c)| c <= 6 && sp.kind != ZOMBIE_GARGANTUAR && sp.kind != ZOMBIE_REDEYE_GARGANTUAR)
                .map(|(sp, w, c)| (sp, if c >= 5 { (w * 2 / 3).max(1) } else { w }, c))
                .collect()
        } else if wave_idx == 2 && wave_count >= 10 {
            candidates
                .iter()
                .copied()
                .filter(|&(sp, _, _)| sp.kind != ZOMBIE_GARGANTUAR && sp.kind != ZOMBIE_REDEYE_GARGANTUAR)
                .collect()
        } else {
            candidates.clone()
        };
        let effective_candidates = if wave_candidates.is_empty() {
            &candidates
        } else {
            &wave_candidates
        };
        let rest = fill_value_budget_exact(
            wave_budget,
            MAX_WAVE_ENTRIES.saturating_sub(wave.len()),
            MAX_WAVE_PAYLOAD_BYTES.saturating_sub(used_bytes),
            effective_candidates,
            fallback_1,
            &mut rng_state,
        );
        wave.extend(rest);
        waves.push(wave);
    }
    waves
}

/// Deterministic P4 Endless batch generator (identical algorithm in C++).
#[allow(clippy::too_many_arguments)]
pub fn generate_endless_batch(
    seed: u64,
    batch_seq: u32,
    map: StageMap,
    map_theme: MapTheme,
    mutator_id: Option<&str>,
    has_explorer_ext: bool,
    has_tomb_raiser_ext: bool,
    cfg: &ScoreModeConfig,
    game_config: Option<&GameConfig>,
) -> Vec<ZombieSpawn> {
    let mut state = splitmix64_seed(seed, u64::from(batch_seq));
    let budget = 20 + batch_seq.min(40) * 2;
    let fallback_1 = if mutator_id == Some(FULL_POOL) {
        ZombieSpawn { kind: ZOMBIE_DUCKY_TUBE, armor: NO_SPAWN_ARMOR }
    } else {
        ZombieSpawn { kind: ZOMBIE_NORMAL, armor: NO_SPAWN_ARMOR }
    };
    let explorer_mult = game_config.map_or(1.5, GameConfig::ancient_egypt_explorer_weight_multiplier);
    let tomb_raiser_mult = game_config.map_or(1.5, GameConfig::ancient_egypt_tomb_raiser_weight_multiplier);
    let candidates: Vec<(ZombieSpawn, u32, u32)> =
        build_score_candidates_with_ext(map, map_theme, mutator_id, has_explorer_ext, has_tomb_raiser_ext, 3, explorer_mult, tomb_raiser_mult)
            .into_iter()
            .map(|(sp, w)| (sp, w, cfg.zombie_value_cost(game_config, sp.kind, sp.armor)))
            .filter(|&(_, _, c)| c >= 1)
            .collect();
    fill_value_budget_exact(budget, 24, MAX_WAVE_PAYLOAD_BYTES, &candidates, fallback_1, &mut state)
}

/// Generate `rush_temp_wave_value` (30 value) temporary `no_sun_drop` zombies on rush-wave trigger.
/// Strictly excludes `ZOMBIE_BUNGEE` in P1-P3.
pub fn generate_rush_temp_zombies(
    seed: u64,
    seq: u64,
    wave: u32,
    stage_index: usize,
    map: StageMap,
    map_theme: MapTheme,
    mutator_id: Option<&str>,
    has_explorer_ext: bool,
    cfg: &ScoreModeConfig,
    game_config: &GameConfig,
) -> Vec<ZombieSpawn> {
    generate_rush_temp_zombies_with_ext(
        seed,
        seq,
        wave,
        stage_index,
        map,
        map_theme,
        mutator_id,
        has_explorer_ext,
        false,
        cfg,
        game_config,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn generate_rush_temp_zombies_with_ext(
    seed: u64,
    seq: u64,
    wave: u32,
    stage_index: usize,
    map: StageMap,
    map_theme: MapTheme,
    mutator_id: Option<&str>,
    has_explorer_ext: bool,
    has_tomb_raiser_ext: bool,
    cfg: &ScoreModeConfig,
    game_config: &GameConfig,
) -> Vec<ZombieSpawn> {
    let mut state = splitmix64_seed(seed ^ 0x5255_5348_5741_5645, seq);
    let fallback_1 = if mutator_id == Some(FULL_POOL) {
        ZombieSpawn { kind: ZOMBIE_DUCKY_TUBE, armor: NO_SPAWN_ARMOR }
    } else {
        ZombieSpawn { kind: ZOMBIE_NORMAL, armor: NO_SPAWN_ARMOR }
    };
    let candidates: Vec<(ZombieSpawn, u32, u32)> = build_score_candidates_with_ext(
        map,
        map_theme,
        mutator_id,
        has_explorer_ext,
        has_tomb_raiser_ext,
        stage_index,
        game_config.ancient_egypt_explorer_weight_multiplier(),
        game_config.ancient_egypt_tomb_raiser_weight_multiplier(),
    )
        .into_iter()
        .map(|(sp, w)| (sp, w, cfg.zombie_value_cost(Some(game_config), sp.kind, sp.armor)))
        .filter(|&(sp, _, c)| c >= 1 && c <= cfg.rush_temp_wave_value && cfg.allowed_spawn(stage_index, wave, sp.kind))
        .collect();
    fill_value_budget_exact(cfg.rush_temp_wave_value, 16, 240, &candidates, fallback_1, &mut state)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RushCapsule {
    pub mult_bp: u32, // 125..225
    pub remaining_ms: u64,
}

pub fn tick_capsules(capsules: &mut Vec<RushCapsule>, elapsed_ms: u64) {
    for capsule in capsules.iter_mut() {
        capsule.remaining_ms = capsule.remaining_ms.saturating_sub(elapsed_ms);
    }
    capsules.retain(|c| c.remaining_ms > 0);
}

/// Map rush progress (basis points 0..=10000) to capsule multiplier in basis points (100 = 1.00x).
/// With `score_rush_horn`, any non-zero rush progress gains `+bonus_mult_bp` (+0.25x -> 150/175/200/225).
pub fn rush_multiplier_bp(progress_bp: u16, has_rush_horn: bool, cfg: &ScoreModeConfig) -> u32 {
    let base: u32 = match progress_bp {
        7500..=10000 => 200,
        5000..=7499 => 175,
        2500..=4999 => 150,
        1..=2499 => 125,
        _ => 100,
    };
    if has_rush_horn && progress_bp > 0 {
        base.saturating_add(cfg.rush_horn_bonus_mult_bp)
    } else {
        base
    }
}

/// Uncapped additive stack multiplier (Scheme A): 1.00 + sum(mult_i - 1.00), in bp (100 = 1.00x).
pub fn total_multiplier_bp(capsules: &[RushCapsule]) -> i64 {
    let bonus: i64 = capsules
        .iter()
        .filter(|c| c.remaining_ms > 0)
        .map(|c| i64::from(c.mult_bp.saturating_sub(100)))
        .sum();
    100 + bonus
}

/// Overflow-safe 64-bit score multiplication.
pub fn apply_multiplier(base_score: i64, total_mult_bp: i64) -> i64 {
    let scaled = (i128::from(base_score.max(0)) * i128::from(total_mult_bp.max(100)) + 50) / 100;
    scaled.min(i128::from(i64::MAX)) as i64
}

/// Exact kill score from value in basis points (100 bp = 1 value, 150 bp = 1.5 value bobsled rider).
pub fn kill_score_for_bp(value_bp: i64, total_mult_bp: i64, base_score_per_value: i64) -> i64 {
    let num = i128::from(value_bp.max(0))
        * i128::from(base_score_per_value.max(0))
        * i128::from(total_mult_bp.max(100));
    ((num + 5_000) / 10_000).min(i128::from(i64::MAX)) as i64
}

/// Exact charm-assist cross-seat kill score (`charm_assist_pct` = 150 -> 1.5x).
pub fn charm_assist_score_for_bp(
    value_bp: i64,
    total_mult_bp: i64,
    base_score_per_value: i64,
    charm_assist_pct: i64,
) -> i64 {
    let num = i128::from(value_bp.max(0))
        * i128::from(base_score_per_value.max(0))
        * i128::from(charm_assist_pct.max(0))
        * i128::from(total_mult_bp.max(100));
    ((num + 500_000) / 1_000_000).min(i128::from(i64::MAX)) as i64
}

#[inline]
pub fn round_nearest_5(sun: i64) -> i32 {
    if sun <= 0 {
        return 0;
    }
    (((sun + 2) / 5) * 5).min(i64::from(i32::MAX)) as i32
}

/// Flat plant recycle calculation (0% default; 10% Silver / 20% Gold / 30% Silver+Gold via `score_root_recycle_*`).
/// Uses `min(paid_sun, current_card_cost)` regardless of remaining HP, rounded to nearest 5.
pub fn plant_refund_sun(paid_sun: i32, current_card_cost: i32, recycle_pct: u32) -> i32 {
    let base = paid_sun.max(0).min(current_card_cost.max(0));
    if base <= 0 || recycle_pct == 0 {
        return 0;
    }
    (((i64::from(base) * i64::from(recycle_pct)) + 250) / 500 * 5) as i32
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ScoreTransitionLedger {
    pub wallet_carryover: i32,
    pub interest_sun: i32,
    pub plant_refund_sun: i32,
    pub transition_supply_sun: i32,
    pub reserve_sun: i32,
    pub total_next_sun: i32,
}

/// Strict 5-step transition economy settlement (P1->P2, P2->P3, P3->P4):
/// 1. `wallet_carryover` (full unspent sun after auto-collect)
/// 2. `interest_sun` (20% of `wallet_carryover` ONLY, rounded to nearest 5, cap 400)
/// 3. `plant_refund_sun` (from `score_root_recycle_silver` / `score_root_recycle_gold`, 0 if none)
/// 4. `transition_supply_sun` (`max(minTransitionSupplySun, transitionBaseSupplySun - shortage_penalty)`)
/// 5. `reserve_sun` (held `reserve` Silver/Gold/Prismatic)
pub fn compute_transition_ledger(
    wallet_carryover: i32,
    has_sun_compound: bool,
    plant_refund_sun: i32,
    supply_shortage_penalty: i32,
    reserve_sun: i32,
    cfg: &ScoreModeConfig,
) -> ScoreTransitionLedger {
    let wallet = wallet_carryover.max(0);
    let interest = if has_sun_compound && wallet > 0 {
        let raw = (((i64::from(wallet) * i64::from(cfg.sun_compound_interest_pct)) + 250) / 500 * 5) as i32;
        raw.min(cfg.sun_compound_max_interest)
    } else {
        0
    };
    let refund = plant_refund_sun.max(0);
    let supply = (cfg.transition_base_supply_sun - supply_shortage_penalty.max(0))
        .max(cfg.min_transition_supply_sun);
    let reserve = reserve_sun.max(0);
    let total = wallet
        .saturating_add(interest)
        .saturating_add(refund)
        .saturating_add(supply)
        .saturating_add(reserve)
        .min(MAX_SCORE_SUN_BUDGET);
    ScoreTransitionLedger {
        wallet_carryover: wallet,
        interest_sun: interest,
        plant_refund_sun: refund,
        transition_supply_sun: supply,
        reserve_sun: reserve,
        total_next_sun: total,
    }
}

/// Formula 1 normalized rank score: team_public + round(sum(seat_output) / N).
pub fn normalized_rank_score(team_public: i64, seat_scores: &[i64], initial_seat_count: usize) -> i64 {
    let n = i128::from(initial_seat_count.max(1) as u64);
    let sum: i128 = seat_scores.iter().map(|&s| i128::from(s.max(0))).sum();
    let avg = ((sum + n / 2) / n).min(i128::from(i64::MAX)) as i64;
    team_public.saturating_add(avg)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rand::SeedableRng;

    #[test]
    fn egypt_score_stage_allowlist() {
        let mut doc: serde_json::Value = serde_json::from_str(include_str!("../game_config.json")).unwrap();
        doc["mapThemes"][0]["scoreWeight"] = 1_000_000.into();
        let config = GameConfig::parse(doc.to_string().as_bytes()).unwrap();
        doc["mapThemes"][0]["scoreAllowedStages"] = serde_json::json!([]);
        let disabled = GameConfig::parse(doc.to_string().as_bytes()).unwrap();
        let score = ScoreModeConfig::from_game_config(&config);
        let mut seen_day = [false; 4];
        let mut seen_egypt = [false; 4];
        for seed in 0..4096 {
            let mut rng = rand::rngs::StdRng::seed_from_u64(seed);
            let mut plans = build_score_stage_plans(&[], false, &score, &mut rng);
            assign_score_stage_themes(&mut plans, &config, &[1; 34], seed);
            for (i, plan) in plans.iter().enumerate() {
                seen_day[i] |= plan.map == StageMap::Day;
                if plan.map == StageMap::Day && matches!(i, 1 | 2) {
                    seen_egypt[i] |= plan.map_theme == MapTheme::AncientEgypt;
                } else {
                    assert_eq!(plan.map_theme, MapTheme::Classic);
                }
            }
            assign_score_stage_themes(&mut plans, &disabled, &[1; 34], seed);
            assert!(plans.iter().all(|p| p.map_theme == MapTheme::Classic));
        }
        assert_eq!(seen_day, [true; 4]);
        assert_eq!(seen_egypt, [false, true, true, false]);
    }

    #[test]
    fn score_stage_waves_sum_to_exact_value_budget_zero_remainder_and_no_bungee() {
        let cfg = ScoreModeConfig::default();
        let game_cfg = GameConfig::empty();
        for (stage_index, &expected_budget) in cfg.stage_value_budgets.iter().enumerate() {
            for map in ALL_MAPS {
                let waves_s1 = generate_score_stage_waves(
                    stage_index, map, MapTheme::Classic, None, &[0, 0, 0, 0, 0, 0, 1], 0x1234_5678_9abc_def0, 1, &cfg, &game_cfg,
                );
                let waves_s2 = generate_score_stage_waves(
                    stage_index, map, MapTheme::Classic, None, &[0, 0, 0, 0, 0, 0, 1], 0x1234_5678_9abc_def0, 2, &cfg, &game_cfg,
                );
                assert_eq!(waves_s1.len(), cfg.stage_wave_counts[stage_index] as usize);
                for w in &waves_s1 {
                    assert!(w.len() <= MAX_WAVE_ENTRIES);
                    let wire_len: usize = w.iter().map(|&s| spawn_wire_bytes(s)).sum();
                    assert!(wire_len <= MAX_WAVE_PAYLOAD_BYTES, "wire_len={wire_len}");
                    assert!(w.iter().all(|s| s.kind != ZOMBIE_BUNGEE), "P1-P3 must never spawn Bungee");
                }
                let sum1: u32 = waves_s1.iter().flatten().map(|&s| cfg.zombie_value_cost(Some(&game_cfg), s.kind, s.armor)).sum();
                let sum2: u32 = waves_s2.iter().flatten().map(|&s| cfg.zombie_value_cost(Some(&game_cfg), s.kind, s.armor)).sum();
                assert_eq!(sum1, expected_budget, "stage={stage_index} map={map:?}");
                assert_eq!(sum2, expected_budget, "stage={stage_index} map={map:?}");
                assert_ne!(waves_s1, waves_s2, "seats must be heterogeneous");
            }
        }
    }

    #[test]
    fn fill_value_budget_merges_entries_to_conserve_value_under_199_cap() {
        let cfg = ScoreModeConfig::default();
        let game_cfg = GameConfig::empty();
        // Force heavy value budget (400) into a tight max_entries (60) and tight wire cap to exercise merge conservation.
        let candidates: Vec<(ZombieSpawn, u32, u32)> = build_score_candidates(StageMap::Day, MapTheme::Classic, None, true, 2, 1.5)
            .into_iter()
            .map(|(sp, w)| (sp, w, cfg.zombie_value_cost(Some(&game_cfg), sp.kind, sp.armor)))
            .filter(|&(_, _, c)| c >= 1)
            .collect();
        let fallback_1 = ZombieSpawn { kind: ZOMBIE_NORMAL, armor: NO_SPAWN_ARMOR };
        let mut rng = splitmix64_seed(0xdead_beef, 7);
        let wave = fill_value_budget_exact(400, 60, 420, &candidates, fallback_1, &mut rng);
        assert!(wave.len() <= 60);
        let wire_len: usize = wave.iter().map(|&s| spawn_wire_bytes(s)).sum();
        assert!(wire_len <= 420, "wire_len={wire_len}");
        let total: u32 = wave.iter().map(|&s| cfg.zombie_value_cost(Some(&game_cfg), s.kind, s.armor)).sum();
        assert_eq!(total, 400, "merge-upgrade pass must preserve exact value budget");
    }

    #[test]
    fn hoarding_defaults_disable_score_conversion_and_kill_sun_bonus() {
        let defaults = ScoreModeConfig::default();
        assert_eq!(defaults.hoarding_score_per_100_coins, 0);
        assert_eq!(defaults.hoarding_kill_sun_bonus_pct, 0);
        assert_eq!(defaults.hoarding_kill_sun_min_bonus, 0);
        assert_eq!(defaults.hoarding_coin_bonus_pct, 20);

        for source in [
            &include_bytes!("../game_config.json")[..],
            &include_bytes!("../game_config.example.json")[..],
        ] {
            let game_cfg = GameConfig::parse(source).unwrap();
            let cfg = ScoreModeConfig::from_game_config(&game_cfg);
            assert_eq!(cfg.hoarding_score_per_100_coins, 0);
            assert_eq!(cfg.hoarding_kill_sun_bonus_pct, 0);
            assert_eq!(cfg.hoarding_kill_sun_min_bonus, 0);
            assert_eq!(cfg.hoarding_coin_bonus_pct, 20);
            assert!(game_cfg.boolean(&["score_mode", "coinDrop", "enabled"], false));
            assert_eq!(game_cfg.int(&["score_mode", "coinDrop", "maxGroundCoinsSoftCap"], 0, 0, 200), 24);
            assert_eq!(game_cfg.int(&["score_mode", "coinDrop", "gargExtraGoldCount"], 0, 0, 10), 2);
            assert_eq!(game_cfg.float(&["score_mode", "coinDrop", "p1ToP3RateMultiplier"], 0.0, 0.0, 10.0), 1.6);
            assert!(game_cfg.boolean(&["stage_mutators", "clearCoinBag", "enabled"], false));
            assert_eq!(game_cfg.int(&["stage_mutators", "clearCoinBag", "baseCoins"], 0, 0, 100_000), 1000);
            assert_eq!(game_cfg.int(&["stage_mutators", "clearCoinBag", "hexRewardBaseCoins"], 0, 0, 100_000), 500);
            assert_eq!(game_cfg.int(&["stage_mutators", "clearCoinBag", "perPlayerBonusPercent"], 0, 0, 1000), 25);
        }
    }

    #[test]
    fn score_stage_plans_disable_all_mutators_by_default_and_draw_4_unique_maps() {
        let cfg = ScoreModeConfig::default();
        assert!(!cfg.allow_stage_mutators);
        let all_ids = [
            BLIND_BOX, PROTECT_SUNFLOWER, FULL_POOL, WATERWAY_TRACKS, LIGHTNING_NIGHT,
            ACID_RAIN, PORTAL, RANDOM_PROJECTILES, SNOW_SKATING,
            COLUMN_LIKE_YOU_SEE_EM, GIANT_TOSS_ARENA, VASE_DROP,
        ];
        let registry: Vec<_> = all_ids
            .iter()
            .map(|&id| StageMutatorEntry {
                id: id.into(),
                base_weight: 1.0,
                min_stage: 1,
                max_stage: 99,
                enabled: true,
            })
            .collect();
        let mut rng = rand::rngs::StdRng::seed_from_u64(42);
        for _ in 0..32 {
            let plans = build_score_stage_plans(&registry, false, &cfg, &mut rng);
            assert_eq!(plans.len(), 4);
            let mut seen_maps = HashSet::new();
            for plan in &plans {
                assert!(plan.mutator_id.is_none(), "mutators must be disabled in Score Mode by default");
                assert!(seen_maps.insert(plan.map as u8), "duplicate terrain drawn");
            }
        }
    }

    #[test]
    fn score_front_yard_opening_and_later_terrain_coverage() {
        let registry: Vec<_> = [FULL_POOL, COLUMN_LIKE_YOU_SEE_EM, WATERWAY_TRACKS]
            .into_iter()
            .map(|id| StageMutatorEntry {
                id: id.into(),
                base_weight: 1.0,
                min_stage: 1,
                max_stage: 99,
                enabled: true,
            })
            .collect();
        for enabled in [false, true] {
            let cfg = ScoreModeConfig {
                allow_stage_mutators: enabled,
                excluded_mutators: Vec::new(),
                ..Default::default()
            };
            let mut coverage = [0_u32; 4];
            for seed in 0..256 {
                let draw = || {
                    let mut rng = rand::rngs::StdRng::seed_from_u64(seed);
                    build_score_stage_plans(&registry, false, &cfg, &mut rng)
                };
                let plans = draw();
                assert_eq!(plans.len(), 4);
                assert!(matches!(plans[0].map, StageMap::Day | StageMap::Night));
                assert!(plans[0].mutator_id.is_none());
                let mut seen = HashSet::new();
                for (i, (plan, replay)) in plans.iter().zip(draw()).enumerate() {
                    assert_eq!(plan.map, replay.map);
                    assert_eq!(plan.mutator_id, replay.mutator_id);
                    assert!(seen.insert(plan.map as u8), "duplicate at seed {seed}");
                    coverage[i] |= 1 << (plan.map as u8);
                    match plan.mutator_id.as_deref() {
                        Some(FULL_POOL) => assert_eq!(plan.map, StageMap::Pool),
                        Some(COLUMN_LIKE_YOU_SEE_EM) => assert_eq!(plan.map, StageMap::Roof),
                        Some(WATERWAY_TRACKS) => assert_eq!(plan.map, StageMap::Day),
                        None => continue,
                        _ => unreachable!(),
                    }
                    assert!(enabled);
                }
            }
            assert_eq!(coverage, [0b00011, 0b11111, 0b11111, 0b11111]);
        }
    }

    #[test]
    fn rush_temp_zombies_exclude_bungee_in_p1_p3_and_match_30_value() {
        let cfg = ScoreModeConfig::default();
        let game_cfg = GameConfig::empty();
        for stage_index in 0..3 {
            for seq in 1..=16 {
                let spawns = generate_rush_temp_zombies(0x9999, seq, 8, stage_index, StageMap::Day, MapTheme::Classic, None, true, &cfg, &game_cfg);
                assert!(spawns.iter().all(|s| s.kind != ZOMBIE_BUNGEE));
                let sum: u32 = spawns.iter().map(|&s| cfg.zombie_value_cost(Some(&game_cfg), s.kind, s.armor)).sum();
                assert_eq!(sum, cfg.rush_temp_wave_value);
            }
        }
        // P4 endless candidate pool allows Bungee.
        let p4_cands = build_score_candidates(StageMap::Day, MapTheme::Classic, None, true, 3, 1.5);
        assert!(p4_cands.iter().any(|(sp, _)| sp.kind == ZOMBIE_BUNGEE));
    }

    #[test]
    fn five_step_transition_ledger_order_and_shortage_floor() {
        let cfg = ScoreModeConfig::default();
        // Wallet 1500, sun compound active (+20% = 300, strictly on wallet ONLY, not refund/supply),
        // plant refund 180, supply shortage -200 (400-200 = 200), reserve +150 => 1500+300+180+200+150 = 2330
        let ledger = compute_transition_ledger(1500, true, 180, 200, 150, &cfg);
        assert_eq!(ledger.wallet_carryover, 1500);
        assert_eq!(ledger.interest_sun, 300);
        assert_eq!(ledger.plant_refund_sun, 180);
        assert_eq!(ledger.transition_supply_sun, 200);
        assert_eq!(ledger.reserve_sun, 150);
        assert_eq!(ledger.total_next_sun, 2330);

        // High wallet (3000) hits 400 interest cap; heavy shortage (-500) hits 100 supply floor.
        let capped = compute_transition_ledger(3000, true, 0, 500, 0, &cfg);
        assert_eq!(capped.interest_sun, 400);
        assert_eq!(capped.transition_supply_sun, 100);
        assert_eq!(capped.total_next_sun, 3500);

        // No sun compound -> 0 interest.
        let plain = compute_transition_ledger(1000, false, 0, 0, 0, &cfg);
        assert_eq!(plain.interest_sun, 0);
        assert_eq!(plain.transition_supply_sun, 400);
        assert_eq!(plain.total_next_sun, 1400);
    }

    #[test]
    fn plant_refund_clamps_paid_cost_and_scales_flat_rate() {
        // Default 0%
        assert_eq!(plant_refund_sun(200, 200, 0), 0);
        // Silver 10%, Gold 20%, Silver+Gold 30%
        assert_eq!(plant_refund_sun(375, 125, 10), 15); // 12.5 -> 15
        assert_eq!(plant_refund_sun(375, 125, 20), 25); // 25.0 -> 25
        assert_eq!(plant_refund_sun(375, 125, 30), 40); // 37.5 -> 40
        assert_eq!(plant_refund_sun(0, 150, 30), 0);
    }

    #[test]
    fn p1_wave_gates_and_later_unlocks() {
        let g = GameConfig::empty();
        let cfg = ScoreModeConfig::default();
        let mut seen = [[false; 2]; 2];
        let mut later = [[false; 3]; 3];
        for seed in 0..256 {
            let waves = generate_score_stage_waves(0, StageMap::Day, MapTheme::Classic, None, &[], seed, 1, &cfg, &g);
            assert_eq!(waves.len(), 8);
            assert_eq!(waves.iter().flatten().map(|s| cfg.zombie_value_cost(Some(&g), s.kind, s.armor)).sum::<u32>(), 300);
            for (i, wave) in waves.iter().enumerate() {
                let n = i as u32 + 1;
                let rush = generate_rush_temp_zombies(seed, 1, n, 0, StageMap::Day, MapTheme::Classic, None, false, &cfg, &g);
                for (pool, list) in [wave, &rush].iter().enumerate() {
                    for s in list.iter() {
                        assert!(!matches!(s.kind, ZOMBIE_BUNGEE | ZOMBIE_DIGGER | ZOMBIE_BALLOON | ZOMBIE_REDEYE_GARGANTUAR));
                        if s.kind == ZOMBIE_FOOTBALL { assert!(n >= 4); seen[pool][0] = true; }
                        if s.kind == ZOMBIE_GARGANTUAR { assert!(n >= 6); seen[pool][1] = true; }
                    }
                }
            }
            for stage in 1..=3 {
                for s in generate_rush_temp_zombies(seed, 1, 1, stage, StageMap::Day, MapTheme::Classic, None, false, &cfg, &g) {
                    for (i, k) in [ZOMBIE_DIGGER, ZOMBIE_BALLOON, ZOMBIE_REDEYE_GARGANTUAR].iter().enumerate() {
                        later[stage-1][i] |= s.kind == *k;
                    }
                }
            }
        }
        assert_eq!(seen, [[true; 2]; 2]);
        assert_eq!(later, [[true; 3]; 3]);
    }

    #[test]
    fn score_ladders_and_rush_expiry() {
        let g = GameConfig::parse(include_bytes!("../game_config.json")).unwrap();
        let cfg = ScoreModeConfig::from_game_config(&g);
        assert_eq!((cfg.opening_sun, cfg.rush_capsule_duration_ms), (800, 15000));
        for (i, steps) in [vec![1,1,2,2,4,4,6,8,10], vec![4,6,8,10], vec![6,8,10], vec![10]].iter().enumerate() {
            for (j, v) in steps.iter().enumerate() {
                assert_eq!(g.sun_threshold(i as u32+1, j as u32), *v);
            }
            assert_eq!(g.sun_threshold(i as u32+1, 999), 10);
        }
        let settle = |stage, mut bp, gain| {
            let mut count = 0;
            bp += gain;
            while gain > 0 && bp >= 100 * g.sun_threshold(stage, count) {
                bp -= 100 * g.sun_threshold(stage, count);
                count += 1;
            }
            (count, bp)
        };
        assert_eq!(settle(1, 0, 200), (2,0));
        assert_eq!(settle(2, 500, 0), (0,500));
        assert_eq!(settle(2, 500, 100), (1,200));
        let mut caps = vec![RushCapsule { mult_bp: 150, remaining_ms: 15000 }; 2];
        tick_capsules(&mut caps, 14999);
        assert_eq!(total_multiplier_bp(&caps), 200);
        tick_capsules(&mut caps, 1);
        assert!(caps.is_empty());
    }

    #[test]
    fn rush_horn_and_kill_scoring_math() {
        let cfg = ScoreModeConfig::default();
        assert_eq!(rush_multiplier_bp(9000, false, &cfg), 200);
        assert_eq!(rush_multiplier_bp(9000, true, &cfg), 225);
        assert_eq!(rush_multiplier_bp(6000, true, &cfg), 200);
        assert_eq!(rush_multiplier_bp(3000, true, &cfg), 175);
        assert_eq!(rush_multiplier_bp(1000, true, &cfg), 150);
        assert_eq!(rush_multiplier_bp(0, true, &cfg), 100);

        // Normal zombie (100 bp) at 1.00x = 50; Bobsled rider (150 bp) at 1.00x = 75; Gargantuar (1000 bp) at 2.75x = 1375.
        assert_eq!(kill_score_for_bp(100, 100, 50), 50);
        assert_eq!(kill_score_for_bp(150, 100, 50), 75);
        assert_eq!(kill_score_for_bp(1000, 275, 50), 1375);
        // Charm assist 1.5x on normal (100 bp) at 2.00x = 150.
        assert_eq!(charm_assist_score_for_bp(100, 200, 50, 150), 150);
    }

    #[test]
    fn splitmix64_endless_batch_is_deterministic_and_matches_value_budget() {
        let mut s = splitmix64_seed(0x0123_4567_89ab_cdef, 1);
        let first = splitmix64_next(&mut s);
        let second = splitmix64_next(&mut s);
        assert_eq!(first, 0x8fb9_46e0_2b1d_cb29);
        assert_eq!(second, 0xc5b2_f4f5_9a35_af22);

        let cfg = ScoreModeConfig::default();
        let b1 = generate_endless_batch(0x0123_4567_89ab_cdef, 1, StageMap::Day, MapTheme::Classic, None, true, false, &cfg, None);
        let b2 = generate_endless_batch(0x0123_4567_89ab_cdef, 1, StageMap::Day, MapTheme::Classic, None, true, false, &cfg, None);
        assert_eq!(b1, b2);
        let sum: u32 = b1.iter().map(|&sp| cfg.zombie_value_cost(None, sp.kind, sp.armor)).sum();
        assert_eq!(sum, 22);

        let mut saw_tomb_raiser = false;
        for seq in 1..=32 {
            let batch_on = generate_endless_batch(0x0123_4567_89ab_cdef, seq, StageMap::Day, MapTheme::AncientEgypt, None, false, true, &cfg, None);
            if batch_on.iter().any(|sp| sp.kind == ZOMBIE_TOMB_RAISER) {
                saw_tomb_raiser = true;
            }
            let batch_off = generate_endless_batch(0x0123_4567_89ab_cdef, seq, StageMap::Day, MapTheme::AncientEgypt, None, false, false, &cfg, None);
            assert!(batch_off.iter().all(|sp| sp.kind != ZOMBIE_TOMB_RAISER));
        }
        assert!(saw_tomb_raiser, "P4 endless batch should spawn Tomb Raiser when slot 10 is enabled");
    }

    #[test]
    fn ancient_egypt_score_explorer_weight_and_p1_early_wave_guard() {
        let g = GameConfig::parse(include_bytes!("../game_config.json")).unwrap();
        let cfg = ScoreModeConfig::default();

        let classic_w = build_score_candidates(StageMap::Day, MapTheme::Classic, None, true, 0, 1.5)
            .into_iter().find(|(sp, _)| sp.kind == ZOMBIE_EXPLORER).unwrap().1;
        let egypt_w = build_score_candidates(StageMap::Day, MapTheme::AncientEgypt, None, true, 0, g.ancient_egypt_explorer_weight_multiplier())
            .into_iter().find(|(sp, _)| sp.kind == ZOMBIE_EXPLORER).unwrap().1;
        assert_eq!(classic_w, 18);
        assert_eq!(egypt_w, 27);
        // f64 precision rounding parity with C++ std::llround(18.0 * mult)
        for &(mult, expected) in &[(1.15_f64, 21_u32), (1.25_f64, 23_u32), (1.5_f64, 27_u32)] {
            let w = build_score_candidates(StageMap::Day, MapTheme::AncientEgypt, None, true, 0, mult)
                .into_iter().find(|(sp, _)| sp.kind == ZOMBIE_EXPLORER).unwrap().1;
            assert_eq!(w, expected);
        }

        let mut ext = vec![0u64; 34];
        ext[6] = 1;
        let mut seen_wave4_plus = false;
        for seed in 0..64u64 {
            let waves = generate_score_stage_waves(
                0, StageMap::Day, MapTheme::AncientEgypt, None, &ext, seed, 1, &cfg, &g,
            );
            for (i, w) in waves.iter().enumerate() {
                if i < 3 {
                    assert!(w.iter().all(|s| s.kind != ZOMBIE_EXPLORER), "Score P1 waves 1-3 must forbid Explorer");
                } else if w.iter().any(|s| s.kind == ZOMBIE_EXPLORER) {
                    seen_wave4_plus = true;
                }
            }
            for wave_num in 1..=3 {
                let rush = generate_rush_temp_zombies(
                    seed, 1, wave_num, 0, StageMap::Day, MapTheme::AncientEgypt, None, true, &cfg, &g,
                );
                assert!(rush.iter().all(|s| s.kind != ZOMBIE_EXPLORER), "Score P1 rush waves 1-3 must forbid Explorer");
            }
        }
        assert!(seen_wave4_plus, "expected Explorer in Score P1 AncientEgypt wave 4+");
    }

    #[test]
    fn score_mode_tomb_raiser_excluded_on_stage1_and_enabled_on_stage2_plus() {
        let g = GameConfig::parse(include_bytes!("../game_config.json")).unwrap();
        let cfg = ScoreModeConfig::from_game_config(&g);
        let mut ext = vec![0u64; 11];
        ext[crate::stage::TOMB_RAISER_SLOT] = 0x1234_5678;

        // Stage 0 (Stage 1) must NEVER spawn Tomb Raiser (36) in regular waves or rush spawns.
        for theme in [MapTheme::Classic, MapTheme::AncientEgypt] {
            for seed in 0..64u64 {
                let waves = generate_score_stage_waves(
                    0, StageMap::Day, theme, None, &ext, seed, 1, &cfg, &g,
                );
                assert!(
                    waves.iter().flatten().all(|s| s.kind != ZOMBIE_TOMB_RAISER),
                    "Score P1 ({theme:?}) must forbid Tomb Raiser"
                );
                for wave_num in 1..=8 {
                    let rush = generate_rush_temp_zombies_with_ext(
                        seed, 1, wave_num, 0, StageMap::Day, theme, None, false, true, &cfg, &g,
                    );
                    assert!(
                        rush.iter().all(|s| s.kind != ZOMBIE_TOMB_RAISER),
                        "Score P1 rush ({theme:?}) wave {wave_num} must forbid Tomb Raiser"
                    );
                }
            }
        }

        // Stage 1+ (Stage 2+) DOES spawn Tomb Raiser (36) when slot 10 is enabled.
        for stage_idx in 1..=2 {
            let mut seen = false;
            for seed in 0..64u64 {
                let waves = generate_score_stage_waves(
                    stage_idx, StageMap::Day, MapTheme::Classic, None, &ext, seed, 1, &cfg, &g,
                );
                if waves.iter().flatten().any(|s| s.kind == ZOMBIE_TOMB_RAISER) {
                    seen = true;
                    break;
                }
            }
            assert!(seen, "Score stage {} should spawn Tomb Raiser with slot 10", stage_idx + 1);
        }
    }
}
