use std::collections::HashSet;

use rand::Rng;

use crate::{
    game_config::GameConfig,
    stage::{
        ARMORED_SPAWNS, COLUMN_LIKE_YOU_SEE_EM, FULL_POOL, GIANT_TOSS_ARENA, LIGHTNING_NIGHT,
        MAX_WAVE_ENTRIES, NO_SPAWN_ARMOR, SNOW_SKATING, SpawnArmor, StageConfig, StageMap,
        WATERWAY_TRACKS, ZOMBIE_BALLOON, ZOMBIE_BOBSLED, ZOMBIE_CATAPULT, ZOMBIE_DANCER,
        ZOMBIE_DIGGER, ZOMBIE_DOLPHIN_RIDER, ZOMBIE_DOOR, ZOMBIE_DUCKY_TUBE, ZOMBIE_EXPLORER,
        ZOMBIE_FLAG, ZOMBIE_FOOTBALL, ZOMBIE_GARGANTUAR, ZOMBIE_JACK_IN_THE_BOX, ZOMBIE_LADDER,
        ZOMBIE_NEWSPAPER, ZOMBIE_NORMAL, ZOMBIE_PAIL, ZOMBIE_POGO, ZOMBIE_POLEVAULTER,
        ZOMBIE_REDEYE_GARGANTUAR, ZOMBIE_SNORKEL, ZOMBIE_TRAFFIC_CONE, ZOMBIE_ZAMBONI,
        ZombieSpawn, has_explorer, snow_skating_map_allowed,
    },
    stage_mutator::StageMutatorEntry,
};

pub const SCORE_STAGE_COUNT: usize = 4;
pub const MAX_WAVE_PAYLOAD_BYTES: usize = 1000;
pub const VASE_DROP: &str = "vase_drop";
pub const PROTECT_SUNFLOWER: &str = "protect-sunflower";
pub const BLIND_BOX: &str = "blind_box";
pub const ACID_RAIN: &str = "acid_rain";
pub const PORTAL: &str = "portal";
pub const RANDOM_PROJECTILES: &str = "random_projectiles";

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

#[derive(Debug, Clone)]
pub struct ScoreModeConfig {
    pub opening_sun: i32,
    pub stage_seed_slots: [u8; 4],
    pub stage_plant_picks: [u8; 4],
    pub stage_hex_picks: [u8; 4],
    pub stage_wave_budgets: [u32; 3],
    pub stage_wave_counts: [u32; 3],
    pub stage_clear_bonus: [i64; 4],
    pub mower_bonus_per_slot: i64,
    pub remaining_asset_score_per_sun: i64,
    pub yeti_max_per_run: u8,
    pub yeti_kill_sun: i32,
    pub yeti_kill_score: i64,
    pub element_resistance_min_stage: u8,
    pub endless_duration_ms: u64,
    pub endless_sun_drop_pct: u32,
    pub endless_high_watermark: u32,
    pub endless_low_watermark: u32,
    pub endless_min_batch_interval_ms: u64,
    pub stage_clear_transition_ms: u64,
    pub recycle_full_hp_pct: u32,
    pub recycle_damaged_pct: u32,
    pub recycle_min_pct: u32,
    pub rush_unlock_ms: u64,
    pub rush_fast_unlock_ms: u64,
    pub rush_window_ms: u64,
    pub rush_capsule_duration_ms: u64,
    pub rush_bonus_sun: i32,
    pub rush_temp_wave_budget: u32,
    pub rush_relayed_no_sun_drop_pct: u32,
    pub hoarding_kill_sun_bonus_pct: u32,
    pub hoarding_coin_bonus_pct: u32,
    pub hoarding_score_per_100_coins: i64,
    pub charm_assist_score_multiplier: i64,
    pub excluded_mutators: Vec<String>,
    pub cone_delta: u32,
    pub newspaper_delta: u32,
    pub bucket_delta: u32,
    pub door_delta: u32,
    pub football_delta: u32,
}

impl Default for ScoreModeConfig {
    fn default() -> Self {
        Self {
            opening_sun: 1000,
            stage_seed_slots: [8, 9, 10, 10],
            stage_plant_picks: [5, 2, 2, 2],
            stage_hex_picks: [3, 1, 1, 1],
            stage_wave_budgets: [1200, 1800, 2600],
            stage_wave_counts: [5, 6, 7],
            stage_clear_bonus: [4_000, 6_000, 10_000, 15_000],
            mower_bonus_per_slot: 4_000,
            remaining_asset_score_per_sun: 5,
            yeti_max_per_run: 2,
            yeti_kill_sun: 150,
            yeti_kill_score: 3_000,
            element_resistance_min_stage: 3,
            endless_duration_ms: 150_000,
            endless_sun_drop_pct: 40,
            endless_high_watermark: 70,
            endless_low_watermark: 15,
            endless_min_batch_interval_ms: 1_500,
            stage_clear_transition_ms: 3_500,
            recycle_full_hp_pct: 65,
            recycle_damaged_pct: 45,
            recycle_min_pct: 20,
            rush_unlock_ms: 8_000,
            rush_fast_unlock_ms: 2_000,
            rush_window_ms: 16_000,
            rush_capsule_duration_ms: 60_000,
            rush_bonus_sun: 200,
            rush_temp_wave_budget: 200,
            rush_relayed_no_sun_drop_pct: 50,
            hoarding_kill_sun_bonus_pct: 10,
            hoarding_coin_bonus_pct: 20,
            hoarding_score_per_100_coins: 150,
            charm_assist_score_multiplier: 15,
            excluded_mutators: DEFAULT_EXCLUDED_MUTATORS.iter().map(|s| (*s).to_owned()).collect(),
            cone_delta: 25,
            newspaper_delta: 25,
            bucket_delta: 50,
            door_delta: 50,
            football_delta: 75,
        }
    }
}

impl ScoreModeConfig {
    pub fn from_game_config(config: &GameConfig) -> Self {
        let mut out = Self::default();
        out.opening_sun = config.int(&["score_mode", "openingSun"], out.opening_sun, 50, 9990);
        for i in 0..4 {
            let k = i.to_string();
            out.stage_seed_slots[i] = config.int(&["score_mode", "stageSeedSlots", &k], i32::from(out.stage_seed_slots[i]), 6, 11) as u8;
            out.stage_plant_picks[i] = config.int(&["score_mode", "stagePlantPicks", &k], i32::from(out.stage_plant_picks[i]), 0, 10) as u8;
            out.stage_hex_picks[i] = config.int(&["score_mode", "stageHexPicks", &k], i32::from(out.stage_hex_picks[i]), 0, 6) as u8;
            out.stage_clear_bonus[i] = i64::from(config.int(&["score_mode", "stageClearBonus", &k], out.stage_clear_bonus[i] as i32, 0, 1_000_000));
        }
        for i in 0..3 {
            let k = i.to_string();
            let raw_budget = config.int(&["score_mode", "stageWaveBudgets", &k], out.stage_wave_budgets[i] as i32, 250, 50_000) as u32;
            out.stage_wave_budgets[i] = (raw_budget / 25).max(1) * 25;
            out.stage_wave_counts[i] = config.int(&["score_mode", "stageWaveCounts", &k], out.stage_wave_counts[i] as i32, 1, 20) as u32;
        }
        out.mower_bonus_per_slot = i64::from(config.int(&["score_mode", "mowerBonusPerSlot"], out.mower_bonus_per_slot as i32, 0, 100_000));
        out.remaining_asset_score_per_sun = i64::from(config.int(&["score_mode", "remainingAssetScorePerSun"], out.remaining_asset_score_per_sun as i32, 0, 1_000));
        out.yeti_max_per_run = config.int(&["score_mode", "yetiMaxPerRun"], i32::from(out.yeti_max_per_run), 0, 4) as u8;
        out.yeti_kill_sun = config.int(&["score_mode", "yetiKillSun"], out.yeti_kill_sun, 0, 1000);
        out.yeti_kill_score = i64::from(config.int(&["score_mode", "yetiKillScore"], out.yeti_kill_score as i32, 0, 100_000));
        out.element_resistance_min_stage = config.int(&["score_mode", "elementResistanceMinStage"], i32::from(out.element_resistance_min_stage), 1, 5) as u8;
        out.endless_duration_ms = config.int(&["score_mode", "endlessDurationMs"], out.endless_duration_ms as i32, 10_000, 600_000) as u64;
        out.endless_sun_drop_pct = config.int(&["score_mode", "endlessSunDropPercent"], out.endless_sun_drop_pct as i32, 0, 100) as u32;
        out.endless_high_watermark = config.int(&["score_mode", "endlessHighWatermark"], out.endless_high_watermark as i32, 20, 200) as u32;
        out.endless_low_watermark = config.int(&["score_mode", "endlessLowWatermark"], out.endless_low_watermark as i32, 1, 100) as u32;
        out.endless_min_batch_interval_ms = config.int(&["score_mode", "endlessMinBatchIntervalMs"], out.endless_min_batch_interval_ms as i32, 200, 10_000) as u64;
        out.stage_clear_transition_ms = config.int(&["score_mode", "stageClearTransitionMs"], out.stage_clear_transition_ms as i32, 1_000, 10_000) as u64;
        out.recycle_full_hp_pct = config.int(&["score_mode", "recycleFullHpPercent"], out.recycle_full_hp_pct as i32, 20, 100) as u32;
        out.recycle_damaged_pct = config.int(&["score_mode", "recycleDamagedPercent"], out.recycle_damaged_pct as i32, 20, 100) as u32;
        out.recycle_min_pct = config.int(&["score_mode", "recycleMinPercent"], out.recycle_min_pct as i32, 0, 100) as u32;
        out.rush_unlock_ms = config.int(&["score_mode", "rushUnlockMs"], out.rush_unlock_ms as i32, 1_000, 60_000) as u64;
        out.rush_fast_unlock_ms = config.int(&["score_mode", "rushFastUnlockMs"], out.rush_fast_unlock_ms as i32, 500, 10_000) as u64;
        out.rush_window_ms = config.int(&["score_mode", "rushWindowMs"], out.rush_window_ms as i32, 3_000, 60_000) as u64;
        out.rush_capsule_duration_ms = config.int(&["score_mode", "rushCapsuleDurationMs"], out.rush_capsule_duration_ms as i32, 5_000, 180_000) as u64;
        out.rush_bonus_sun = config.int(&["score_mode", "rushBonusSun"], out.rush_bonus_sun, 0, 2_000);
        let raw_rush_budget = config.int(&["score_mode", "rushTempWaveBudget"], out.rush_temp_wave_budget as i32, 25, 2_000) as u32;
        out.rush_temp_wave_budget = (raw_rush_budget / 25).max(1) * 25;
        out.rush_relayed_no_sun_drop_pct = config.int(&["score_mode", "rushRelayedNoSunDropPercent"], out.rush_relayed_no_sun_drop_pct as i32, 0, 100) as u32;
        out.hoarding_kill_sun_bonus_pct = config.int(&["score_mode", "hoardingKillSunBonusPercent"], out.hoarding_kill_sun_bonus_pct as i32, 0, 100) as u32;
        out.hoarding_coin_bonus_pct = config.int(&["score_mode", "hoardingCoinBonusPercent"], out.hoarding_coin_bonus_pct as i32, 0, 100) as u32;
        out.hoarding_score_per_100_coins = i64::from(config.int(&["score_mode", "hoardingScorePer100Coins"], out.hoarding_score_per_100_coins as i32, 0, 10_000));
        out.charm_assist_score_multiplier = i64::from(config.int(&["score_mode", "charmAssistScoreMultiplier"], out.charm_assist_score_multiplier as i32, 0, 100));
        if let Some(arr) = config.value(&["score_mode", "excludedMutators"]).and_then(serde_json::Value::as_array) {
            let parsed: Vec<String> = arr.iter().filter_map(|v| v.as_str().map(str::to_owned)).collect();
            if !parsed.is_empty() {
                out.excluded_mutators = parsed;
            }
        }
        out.cone_delta = config.int(&["score_mode", "armorValueDeltas", "cone"], out.cone_delta as i32, 0, 500) as u32;
        out.newspaper_delta = config.int(&["score_mode", "armorValueDeltas", "newspaper"], out.newspaper_delta as i32, 0, 500) as u32;
        out.bucket_delta = config.int(&["score_mode", "armorValueDeltas", "bucket"], out.bucket_delta as i32, 0, 500) as u32;
        out.door_delta = config.int(&["score_mode", "armorValueDeltas", "door"], out.door_delta as i32, 0, 500) as u32;
        out.football_delta = config.int(&["score_mode", "armorValueDeltas", "football"], out.football_delta as i32, 0, 500) as u32;
        out
    }

    pub fn is_mutator_excluded(&self, id: &str) -> bool {
        self.excluded_mutators.iter().any(|entry| entry == id)
    }

    pub fn helm_delta(&self, helm: Option<u8>) -> u32 {
        match helm {
            Some(1) => self.cone_delta,
            Some(2) => self.bucket_delta,
            Some(3) => self.football_delta,
            _ => 0,
        }
    }

    pub fn shield_delta(&self, shield: Option<u8>) -> u32 {
        match shield {
            Some(1) => self.door_delta,
            Some(2) => self.newspaper_delta,
            _ => 0,
        }
    }

    pub fn zombie_sun_value(&self, config: Option<&GameConfig>, kind: u32, armor: SpawnArmor) -> u32 {
        if armor != NO_SPAWN_ARMOR {
            return 25
                + self.helm_delta(armor.helm_type)
                + self.helm_delta(armor.extra_helm_type)
                + self.shield_delta(armor.shield_type);
        }
        let default = match kind {
            ZOMBIE_NORMAL | ZOMBIE_FLAG | ZOMBIE_DUCKY_TUBE => 25,
            ZOMBIE_TRAFFIC_CONE
            | ZOMBIE_POLEVAULTER
            | ZOMBIE_NEWSPAPER
            | ZOMBIE_SNORKEL
            | ZOMBIE_DIGGER
            | ZOMBIE_POGO => 50,
            ZOMBIE_PAIL | ZOMBIE_DOOR | ZOMBIE_DOLPHIN_RIDER | ZOMBIE_BALLOON | ZOMBIE_EXPLORER => 75,
            ZOMBIE_DANCER | ZOMBIE_LADDER => 100,
            ZOMBIE_FOOTBALL | ZOMBIE_BOBSLED | ZOMBIE_JACK_IN_THE_BOX => 125,
            ZOMBIE_ZAMBONI | ZOMBIE_CATAPULT => 150,
            ZOMBIE_GARGANTUAR => 250,
            ZOMBIE_REDEYE_GARGANTUAR => 350,
            _ => 0,
        };
        if let Some(cfg) = config {
            let key = kind.to_string();
            let raw = cfg.int(&["score_mode", "zombieValues", &key], default as i32, 0, 2_000) as u32;
            (raw / 25) * 25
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
        StageMap::Day => "白天草坪",
        StageMap::Night => "黑夜草坪",
        StageMap::Pool => "泳池",
        StageMap::Fog => "雾夜泳池",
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
        FULL_POOL => matches!(map, StageMap::Pool | StageMap::Fog),
        LIGHTNING_NIGHT => map != StageMap::Fog,
        SNOW_SKATING => snow_skating_map_allowed(map, snow_allow_fog),
        _ => true,
    }
}

/// Pre-roll 4 stages (P1..P4) with random terrains and distinct purified mutators.
pub fn build_score_stage_plans(
    registry: &[StageMutatorEntry],
    snow_allow_fog: bool,
    cfg: &ScoreModeConfig,
    rng: &mut impl Rng,
) -> Vec<ScoreStagePlan> {
    let mut maps = ALL_MAPS.to_vec();
    for i in (1..maps.len()).rev() {
        let j = rng.random_range(0..=i);
        maps.swap(i, j);
    }
    let chosen_maps = &maps[..SCORE_STAGE_COUNT];
    let mut used_mutators = HashSet::new();
    let mut plans = Vec::with_capacity(SCORE_STAGE_COUNT);

    for &map in chosen_maps {
        let candidates: Vec<&StageMutatorEntry> = registry
            .iter()
            .filter(|entry| {
                entry.enabled
                    && entry.base_weight > 0.0
                    && !cfg.is_mutator_excluded(&entry.id)
                    && !used_mutators.contains(entry.id.as_str())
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
        plans.push(ScoreStagePlan { map, mutator_id });
    }
    plans
}

pub fn build_score_stage_configs(plans: &[ScoreStagePlan]) -> Vec<StageConfig> {
    const EMPTY: &[u32] = &[ZOMBIE_NORMAL];
    plans
        .iter()
        .map(|plan| StageConfig {
            map: plan.map,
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
/// Order is canonical and MUST match C++ `BuildScoreEndlessCandidates`!
pub fn build_score_candidates(
    map: StageMap,
    mutator_id: Option<&str>,
    has_explorer_ext: bool,
    stage_index: usize, // 0=P1, 1=P2, 2=P3, 3=P4
) -> Vec<(ZombieSpawn, u32)> {
    let full_pool = mutator_id == Some(FULL_POOL);
    let waterway = mutator_id == Some(WATERWAY_TRACKS);
    let snow = mutator_id == Some(SNOW_SKATING);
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
        push(ZOMBIE_EXPLORER, NO_SPAWN_ARMOR, 18);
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
    if stage_index >= 1 {
        push(ZOMBIE_FOOTBALL, NO_SPAWN_ARMOR, 16);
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
        push(ZOMBIE_GARGANTUAR, NO_SPAWN_ARMOR, 10);
    }
    if stage_index >= 3 {
        push(ZOMBIE_REDEYE_GARGANTUAR, NO_SPAWN_ARMOR, 8);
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

fn fill_budget_exact(
    budget: u32,
    max_entries: usize,
    max_payload_bytes: usize,
    candidates: &[(ZombieSpawn, u32, u32)], // (spawn, weight, sun_value)
    fallback_25: ZombieSpawn,
    rng_state: &mut u64,
) -> Vec<ZombieSpawn> {
    let mut wave = Vec::new();
    let mut remaining = (budget / 25) * 25;
    let mut payload_bytes = 0usize;

    while remaining >= 25 && wave.len() < max_entries {
        let slots_left = max_entries - wave.len();
        let min_value_needed = if slots_left == 1 {
            remaining
        } else {
            ((remaining as usize + slots_left - 1) / slots_left) as u32
        };
        let mut eligible: Vec<(ZombieSpawn, u32, u32)> = candidates
            .iter()
            .copied()
            .filter(|&(spawn, weight, value)| {
                weight > 0
                    && value >= 25
                    && value <= remaining
                    && value >= min_value_needed
                    && payload_bytes + spawn_wire_bytes(spawn) <= max_payload_bytes
            })
            .collect();
        if eligible.is_empty() {
            // Relax min_value_needed first if payload_bytes or exact value constrained it
            eligible = candidates
                .iter()
                .copied()
                .filter(|&(spawn, weight, value)| {
                    weight > 0
                        && value >= 25
                        && value <= remaining
                        && payload_bytes + spawn_wire_bytes(spawn) <= max_payload_bytes
                })
                .collect();
            if !eligible.is_empty() && slots_left <= 4 {
                // Pick the largest value affordable to finish within entry/payload limits
                let max_val = eligible.iter().map(|e| e.2).max().unwrap_or(25);
                eligible.retain(|e| e.2 == max_val);
            }
        }
        let Some((chosen, value)) = (if eligible.is_empty() {
            if payload_bytes + spawn_wire_bytes(fallback_25) <= max_payload_bytes {
                Some((fallback_25, 25))
            } else {
                None
            }
        } else {
            let total_w: u64 = eligible.iter().map(|e| u64::from(e.1)).sum();
            let mut roll = splitmix64_next(rng_state) % total_w.max(1);
            let mut pick = (eligible[0].0, eligible[0].2);
            for &(spawn, weight, val) in &eligible {
                if roll < u64::from(weight) {
                    pick = (spawn, val);
                    break;
                }
                roll -= u64::from(weight);
            }
            Some(pick)
        }) else {
            break;
        };

        wave.push(chosen);
        payload_bytes += spawn_wire_bytes(chosen);
        remaining -= value;
    }

    // If payload_bytes ever prevented finishing remaining 25s, upgrade existing cheap spawns in-place.
    if remaining >= 25 {
        for slot in wave.iter_mut() {
            if remaining == 0 {
                break;
            }
            if *slot == fallback_25 {
                if let Some(&(upgrade, _, up_val)) = candidates
                    .iter()
                    .filter(|&&(sp, _, v)| v > 25 && v - 25 <= remaining && sp.armor == NO_SPAWN_ARMOR)
                    .max_by_key(|e| e.2)
                {
                    *slot = upgrade;
                    remaining -= up_val - 25;
                }
            }
        }
    }

    wave
}

/// Generate heterogeneous equal-sun waves for a single seat in Score Mode (P1..P3).
/// Guarantees `sum(zombie_sun_value) == stage_budget` (0 remainder) across the stage!
pub fn generate_score_stage_waves(
    stage_index: usize,
    map: StageMap,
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
    let total_budget = cfg.stage_wave_budgets[stage_index];
    let wave_count = cfg.stage_wave_counts[stage_index].max(1) as usize;
    let mut rng_state = splitmix64_seed(wave_seed ^ seat_salt, stage_index as u64 + 1);

    let fallback_25 = if mutator_id == Some(FULL_POOL) {
        ZombieSpawn { kind: ZOMBIE_DUCKY_TUBE, armor: NO_SPAWN_ARMOR }
    } else {
        ZombieSpawn { kind: ZOMBIE_NORMAL, armor: NO_SPAWN_ARMOR }
    };

    let raw_candidates = build_score_candidates(map, mutator_id, has_explorer(extensions), stage_index);
    let candidates: Vec<(ZombieSpawn, u32, u32)> = raw_candidates
        .into_iter()
        .map(|(spawn, weight)| {
            let val = cfg.zombie_sun_value(Some(game_config), spawn.kind, spawn.armor);
            (spawn, weight, val)
        })
        .filter(|&(_, _, val)| val >= 25)
        .collect();

    // Partition `total_budget` (a multiple of 25) into `wave_count` monotonically ramping waves,
    // all exact multiples of 25, summing to `total_budget`.
    let total_units = total_budget / 25;
    let weight_sum: u32 = (0..wave_count)
        .map(|i| {
            let base = (i as u32) + 2;
            if i + 1 == wave_count { base + 2 } else { base }
        })
        .sum();
    let mut wave_units = vec![0u32; wave_count];
    let mut assigned = 0u32;
    for i in 0..wave_count {
        let w = (i as u32) + 2 + u32::from(i + 1 == wave_count) * 2;
        let units = ((total_units * w) / weight_sum).max(1);
        wave_units[i] = units;
        assigned += units;
    }
    while assigned < total_units {
        wave_units[wave_count - 1] += 1;
        assigned += 1;
    }
    while assigned > total_units {
        if let Some(slot) = wave_units.iter_mut().rev().find(|u| **u > 1) {
            *slot -= 1;
            assigned -= 1;
        } else {
            break;
        }
    }

    let mut waves = Vec::with_capacity(wave_count);
    for (wave_idx, units) in wave_units.into_iter().enumerate() {
        let mut wave_budget = units * 25;
        let is_final = wave_idx + 1 == wave_count;
        let mut wave = Vec::new();
        let mut used_bytes = 0usize;
        if is_final && wave_budget >= 25 {
            let flag = ZombieSpawn { kind: ZOMBIE_FLAG, armor: NO_SPAWN_ARMOR };
            wave.push(flag);
            used_bytes += spawn_wire_bytes(flag);
            wave_budget -= 25;
        }
        // Early wave 1 avoids giant spawns for cleaner pacing.
        let wave_candidates: Vec<_> = if wave_idx == 0 {
            candidates
                .iter()
                .copied()
                .filter(|&(sp, _, v)| v <= 125 && sp.kind != ZOMBIE_GARGANTUAR && sp.kind != ZOMBIE_REDEYE_GARGANTUAR)
                .collect()
        } else {
            candidates.clone()
        };
        let rest = fill_budget_exact(
            wave_budget,
            MAX_WAVE_ENTRIES.saturating_sub(wave.len()),
            MAX_WAVE_PAYLOAD_BYTES.saturating_sub(used_bytes),
            &wave_candidates,
            fallback_25,
            &mut rng_state,
        );
        wave.extend(rest);
        waves.push(wave);
    }
    waves
}

/// Deterministic P4 Endless batch generator (identical algorithm in C++).
pub fn generate_endless_batch(
    seed: u64,
    batch_seq: u32,
    map: StageMap,
    mutator_id: Option<&str>,
    has_explorer_ext: bool,
    cfg: &ScoreModeConfig,
    game_config: Option<&GameConfig>,
) -> Vec<ZombieSpawn> {
    let mut state = splitmix64_seed(seed, u64::from(batch_seq));
    let budget = 300 + batch_seq.min(40) * 25;
    let fallback_25 = if mutator_id == Some(FULL_POOL) {
        ZombieSpawn { kind: ZOMBIE_DUCKY_TUBE, armor: NO_SPAWN_ARMOR }
    } else {
        ZombieSpawn { kind: ZOMBIE_NORMAL, armor: NO_SPAWN_ARMOR }
    };
    let candidates: Vec<(ZombieSpawn, u32, u32)> = build_score_candidates(map, mutator_id, has_explorer_ext, 3)
        .into_iter()
        .map(|(sp, w)| (sp, w, cfg.zombie_sun_value(game_config, sp.kind, sp.armor)))
        .filter(|&(_, _, v)| v >= 25)
        .collect();
    fill_budget_exact(budget, 24, MAX_WAVE_PAYLOAD_BYTES, &candidates, fallback_25, &mut state)
}

/// Generate `rush_temp_wave_budget` (200 sun) temporary `no_sun_drop` zombies on rush-wave trigger.
pub fn generate_rush_temp_zombies(
    seed: u64,
    seq: u64,
    stage_index: usize,
    map: StageMap,
    mutator_id: Option<&str>,
    has_explorer_ext: bool,
    cfg: &ScoreModeConfig,
    game_config: &GameConfig,
) -> Vec<ZombieSpawn> {
    let mut state = splitmix64_seed(seed ^ 0x5255_5348_5741_5645, seq);
    let fallback_25 = if mutator_id == Some(FULL_POOL) {
        ZombieSpawn { kind: ZOMBIE_DUCKY_TUBE, armor: NO_SPAWN_ARMOR }
    } else {
        ZombieSpawn { kind: ZOMBIE_NORMAL, armor: NO_SPAWN_ARMOR }
    };
    let candidates: Vec<(ZombieSpawn, u32, u32)> = build_score_candidates(map, mutator_id, has_explorer_ext, stage_index)
        .into_iter()
        .map(|(sp, w)| (sp, w, cfg.zombie_sun_value(Some(game_config), sp.kind, sp.armor)))
        .filter(|&(_, _, v)| v >= 25 && v <= cfg.rush_temp_wave_budget)
        .collect();
    fill_budget_exact(cfg.rush_temp_wave_budget, 12, 240, &candidates, fallback_25, &mut state)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RushCapsule {
    pub mult_bp: u32, // 125, 150, 175, 200
    pub remaining_ms: u64,
}

/// Map rush progress (basis points 0..=10000) to capsule multiplier in basis points (100 = 1.00x).
pub fn rush_multiplier_bp(progress_bp: u16) -> u32 {
    match progress_bp {
        7500..=10000 => 200,
        5000..=7499 => 175,
        2500..=4999 => 150,
        1..=2499 => 125,
        _ => 100,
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
    let scaled = i128::from(base_score.max(0)) * i128::from(total_mult_bp.max(100)) / 100;
    scaled.min(i128::from(i64::MAX)) as i64
}

/// 2-tier 65% / 45% plant recycle calculation with paid-cost anti-arbitrage clamp and 20% floor.
pub fn recycle_sun(
    paid_sun: i32,
    current_card_cost: i32,
    full_hp: bool,
    recycle_loss_pct: u32,
    cfg: &ScoreModeConfig,
) -> i32 {
    let base = paid_sun.max(0).min(current_card_cost.max(0));
    if base <= 0 {
        return 0;
    }
    let tier_pct = if full_hp {
        cfg.recycle_full_hp_pct
    } else {
        cfg.recycle_damaged_pct
    };
    let effective_pct = tier_pct.saturating_sub(recycle_loss_pct).max(cfg.recycle_min_pct);
    (((i64::from(base) * i64::from(effective_pct)) + 250) / 500 * 5) as i32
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
    fn score_stage_waves_sum_to_exact_budget_and_differ_across_seats() {
        let cfg = ScoreModeConfig::default();
        let game_cfg = GameConfig::empty();
        for (stage_index, &expected_budget) in cfg.stage_wave_budgets.iter().enumerate() {
            for map in ALL_MAPS {
                let mutator = match map {
                    StageMap::Day => Some(WATERWAY_TRACKS),
                    StageMap::Pool => Some(FULL_POOL),
                    StageMap::Night => Some(LIGHTNING_NIGHT),
                    StageMap::Fog => Some(BLIND_BOX),
                    StageMap::Roof => Some(ACID_RAIN),
                };
                let waves_s1 = generate_score_stage_waves(
                    stage_index, map, mutator, &[0, 0, 0, 0, 0, 0, 1], 0x1234_5678_9abc_def0, 1, &cfg, &game_cfg,
                );
                let waves_s2 = generate_score_stage_waves(
                    stage_index, map, mutator, &[0, 0, 0, 0, 0, 0, 1], 0x1234_5678_9abc_def0, 2, &cfg, &game_cfg,
                );
                assert_eq!(waves_s1.len(), cfg.stage_wave_counts[stage_index] as usize);
                for w in &waves_s1 {
                    assert!(w.len() <= MAX_WAVE_ENTRIES);
                    let wire_len: usize = w.iter().map(|&s| spawn_wire_bytes(s)).sum();
                    assert!(wire_len <= MAX_WAVE_PAYLOAD_BYTES, "wire_len={wire_len}");
                }
                let sum1: u32 = waves_s1.iter().flatten().map(|&s| cfg.zombie_sun_value(None, s.kind, s.armor)).sum();
                let sum2: u32 = waves_s2.iter().flatten().map(|&s| cfg.zombie_sun_value(None, s.kind, s.armor)).sum();
                assert_eq!(sum1, expected_budget, "stage={stage_index} map={map:?}");
                assert_eq!(sum2, expected_budget, "stage={stage_index} map={map:?}");
                assert_ne!(waves_s1, waves_s2, "seats must be heterogeneous");
            }
        }
    }

    #[test]
    fn score_mutator_plan_excludes_three_and_keeps_distinct_purified_nine() {
        let cfg = ScoreModeConfig::default();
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
            let mut seen = HashSet::new();
            for plan in &plans {
                let id = plan.mutator_id.as_deref().expect("mutator selected");
                assert!(!DEFAULT_EXCLUDED_MUTATORS.contains(&id), "excluded mutator leaked: {id}");
                assert!(seen.insert(id), "duplicate mutator in run: {id}");
            }
        }
    }

    #[test]
    fn splitmix64_endless_batch_is_deterministic_and_matches_golden_vector() {
        let mut s = splitmix64_seed(0x0123_4567_89ab_cdef, 1);
        let first = splitmix64_next(&mut s);
        let second = splitmix64_next(&mut s);
        // Bit-for-bit parity with C++ ScoreModeRules::SplitMix64Next
        assert_eq!(first, 0x8fb9_46e0_2b1d_cb29);
        assert_eq!(second, 0xc5b2_f4f5_9a35_af22);

        let cfg = ScoreModeConfig::default();
        let b1 = generate_endless_batch(0x0123_4567_89ab_cdef, 1, StageMap::Day, None, true, &cfg, None);
        let b2 = generate_endless_batch(0x0123_4567_89ab_cdef, 1, StageMap::Day, None, true, &cfg, None);
        assert_eq!(b1, b2);
        let wire: Vec<(u32, u8, u8, u8)> = b1
            .iter()
            .map(|sp| (
                sp.kind,
                sp.armor.helm_type.unwrap_or(0),
                sp.armor.extra_helm_type.unwrap_or(0),
                sp.armor.shield_type.unwrap_or(0),
            ))
            .collect();
        // Bit-for-bit parity with C++ ScoreModeRules::GenerateEndlessBatch
        assert_eq!(
            wire,
            vec![(2, 0, 0, 0), (21, 0, 0, 0), (2, 0, 0, 0), (6, 0, 0, 0), (0, 0, 0, 0), (0, 0, 0, 0)]
        );
        let sum: u32 = b1.iter().map(|&sp| cfg.zombie_sun_value(None, sp.kind, sp.armor)).sum();
        assert_eq!(sum, 325);
    }

    #[test]
    fn recycle_two_tier_clamps_first_aid_arbitrage_and_respects_floor_20() {
        let cfg = ScoreModeConfig::default();
        // Tall-nut 125 sun healed twice -> paid_sun=375, must clamp to current card cost 125!
        assert_eq!(recycle_sun(375, 125, true, 0, &cfg), 80); // 125 * 0.65 = 81.25 -> 80
        assert_eq!(recycle_sun(375, 125, false, 0, &cfg), 55); // 125 * 0.45 = 56.25 -> 55
        // Free card / preplaced pot paid_sun = 0 -> always 0
        assert_eq!(recycle_sun(0, 150, true, 0, &cfg), 0);
        // Stacked recycle loss hits hard 20% floor
        assert_eq!(recycle_sun(200, 200, false, 90, &cfg), 40); // 200 * 0.20 = 40
    }

    #[test]
    fn uncapped_rush_multiplier_and_64bit_scoring_never_overflow() {
        let capsules = vec![
            RushCapsule { mult_bp: rush_multiplier_bp(9000), remaining_ms: 60_000 }, // 2.00 (+1.00)
            RushCapsule { mult_bp: rush_multiplier_bp(6000), remaining_ms: 50_000 }, // 1.75 (+0.75)
            RushCapsule { mult_bp: rush_multiplier_bp(3000), remaining_ms: 40_000 }, // 1.50 (+0.50)
            RushCapsule { mult_bp: rush_multiplier_bp(1000), remaining_ms: 30_000 }, // 1.25 (+0.25)
            RushCapsule { mult_bp: rush_multiplier_bp(9500), remaining_ms: 20_000 }, // 2.00 (+1.00)
        ];
        // Total = 1.00 + 1.00 + 0.75 + 0.50 + 0.25 + 1.00 = 4.50x (450 bp)
        assert_eq!(total_multiplier_bp(&capsules), 450);
        // Large 64-bit base score scales cleanly without i32 overflow
        let huge = apply_multiplier(1_000_000_000, 450);
        assert_eq!(huge, 4_500_000_000);
        assert_eq!(normalized_rank_score(35_000, &[10_001, 10_000, 10_000], 3), 45_000);
    }
}
