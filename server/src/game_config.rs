use std::{
    fmt::Write as _,
    io::{self, Read},
    sync::Arc,
};

use serde_json::Value;

pub const MAX_BYTES: usize = 128 * 1024;

pub fn config_path() -> io::Result<std::path::PathBuf> {
    match std::env::var_os("PVZ_GAME_CONFIG") {
        Some(path) => Ok(path.into()),
        None => Ok(std::env::current_exe()?.with_file_name("game_config.json")),
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct SeatModifiers {
    pub budget_mult: f32,
    pub elite_weight_mult: f32,
    pub bonus_sun: i32,
    pub seed_cd_reduction: f32,
}

impl SeatModifiers {
    pub const STANDARD: Self = Self {
        budget_mult: 1.0,
        elite_weight_mult: 1.0,
        bonus_sun: 0,
        seed_cd_reduction: 0.0,
    };
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SunflowerTrophyBonusConfig {
    pub enabled: bool,
    pub silver_self_percent: i32,
    pub silver_teammate_percent: i32,
    pub gold_self_percent: i32,
    pub gold_teammate_percent: i32,
}

impl Default for SunflowerTrophyBonusConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            silver_self_percent: 3,
            silver_teammate_percent: 1,
            gold_self_percent: 5,
            gold_teammate_percent: 2,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PuppeteerConfig {
    pub enabled: bool,
    pub boss_hp: u32,
    pub puppet_hp: u32,
    pub visit_duration_ticks: u32,
    pub exposed_window_ticks: u32,
    pub summon_interval_ticks: u32,
}

impl Default for PuppeteerConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            boss_hp: 13_500,
            puppet_hp: 2_700,
            visit_duration_ticks: 3_000,
            exposed_window_ticks: 800,
            summon_interval_ticks: 700,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SnapdragonStarsConfig {
    pub thresholds: [u64; 3],
    pub star1_attack_speed_bonus_percent: i32,
    pub star2_burn_buildup_flat_bonus_percent: i32,
    pub star2_elemental_target_damage_bonus_percent: i32,
    pub star3_hits_per_burst: i32,
    pub star3_burst_range_cols_forward: i32,
    pub star3_burst_damage_multiplier: f64,
    pub star3_burst_burn_buildup_multiplier: f64,
}

impl Default for SnapdragonStarsConfig {
    fn default() -> Self {
        Self {
            thresholds: [1500, 7500, 35000],
            star1_attack_speed_bonus_percent: 12,
            star2_burn_buildup_flat_bonus_percent: 5,
            star2_elemental_target_damage_bonus_percent: 15,
            star3_hits_per_burst: 4,
            star3_burst_range_cols_forward: 3,
            star3_burst_damage_multiplier: 1.5,
            star3_burst_burn_buildup_multiplier: 1.5,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SnapdragonConfig {
    pub sun_cost: i32,
    pub cooldown_sec: f64,
    pub max_health: i32,
    pub attack_interval_sec: f64,
    pub base_damage: i32,
    pub burn_buildup_percent: i32,
    pub range_cols_forward: i32,
    pub range_rows_half: i32,
    pub draft_weight: i32,
    pub stars: SnapdragonStarsConfig,
}

impl Default for SnapdragonConfig {
    fn default() -> Self {
        Self {
            sun_cost: 150,
            cooldown_sec: 7.5,
            max_health: 300,
            attack_interval_sec: 1.9,
            base_damage: 30,
            burn_buildup_percent: 20,
            range_cols_forward: 2,
            range_rows_half: 1,
            draft_weight: 100,
            stars: SnapdragonStarsConfig::default(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MeteorShowerConfig {
    pub enabled: bool,
    pub weight: i32,
    pub attack_speed_bonus_percent: i32,
    pub barrage_every_n_attacks: i32,
    pub extra_lob_per_attack_speed_percent: i32,
    pub barrage_damage_percent: i32,
    pub barrage_control_and_element_percent: i32,
    pub barrage_stagger_ticks: i32,
    pub barrage_min_stagger_ticks: i32,
    pub meteor_base_chance_percent: i32,
    pub meteor_base_chance_step_per_50_speed_percent: i32,
    pub meteor_miss_bonus_percent: i32,
    pub meteor_drop_count: i32,
    pub meteor_damage_percent: i32,
    pub meteor_control_and_element_percent: i32,
    pub high_load_merge_pool_ratio: f64,
    pub high_load_direct_settle_pool_ratio: f64,
    pub high_load_merge_max_projectiles: i32,
    pub high_load_direct_settle_max_projectiles: i32,
}

impl Default for MeteorShowerConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            weight: 1,
            attack_speed_bonus_percent: 50,
            barrage_every_n_attacks: 3,
            extra_lob_per_attack_speed_percent: 50,
            barrage_damage_percent: 75,
            barrage_control_and_element_percent: 50,
            barrage_stagger_ticks: 8,
            barrage_min_stagger_ticks: 3,
            meteor_base_chance_percent: 20,
            meteor_base_chance_step_per_50_speed_percent: 5,
            meteor_miss_bonus_percent: 20,
            meteor_drop_count: 2,
            meteor_damage_percent: 30,
            meteor_control_and_element_percent: 50,
            high_load_merge_pool_ratio: 0.55,
            high_load_direct_settle_pool_ratio: 0.75,
            high_load_merge_max_projectiles: 200,
            high_load_direct_settle_max_projectiles: 400,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SoloHexWarehouseConfig {
    pub single_draw_cost_units: i32,
    pub ten_draw_cost_units: i32,
    pub weight_silver: i32,
    pub weight_gold: i32,
    pub weight_prismatic: i32,
    pub pity_gold_every: i32,
    pub pity_prismatic_every: i32,
    pub default_unlocked_slots: i32,
    pub max_slots: i32,
    pub slot_unlock_cost_units: [i32; 3],
    pub charges_silver: i32,
    pub charges_gold: i32,
    pub charges_prismatic: i32,
    pub max_stack_charges: i32,
    pub salvage_units_silver: i32,
    pub salvage_units_gold: i32,
    pub salvage_units_prismatic: i32,
}

impl Default for SoloHexWarehouseConfig {
    fn default() -> Self {
        Self {
            single_draw_cost_units: 150,
            ten_draw_cost_units: 1350,
            weight_silver: 60,
            weight_gold: 30,
            weight_prismatic: 10,
            pity_gold_every: 10,
            pity_prismatic_every: 30,
            default_unlocked_slots: 2,
            max_slots: 5,
            slot_unlock_cost_units: [500, 1500, 3500],
            charges_silver: 7,
            charges_gold: 5,
            charges_prismatic: 3,
            max_stack_charges: 99,
            salvage_units_silver: 5,
            salvage_units_gold: 16,
            salvage_units_prismatic: 70,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ZombieCcImmunityConfig {
    pub enabled: bool,
    pub normal_trigger_sec: f64,
    pub normal_duration_sec: f64,
    pub elite_trigger_sec: f64,
    pub elite_duration_sec: f64,
    pub decay_delay_sec: f64,
    pub decay_rate_per_sec: f64,
    pub warning_threshold_ratio: f64,
    pub immune_popup_cooldown_sec: f64,
}

impl Default for ZombieCcImmunityConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            normal_trigger_sec: 8.0,
            normal_duration_sec: 6.0,
            elite_trigger_sec: 8.0,
            elite_duration_sec: 9.0,
            decay_delay_sec: 2.0,
            decay_rate_per_sec: 1.5,
            warning_threshold_ratio: 0.70,
            immune_popup_cooldown_sec: 0.90,
        }
    }
}

#[test]
fn seat_modifiers_are_indexed_by_distance_and_fall_back_per_field() {
    let config = GameConfig::parse(br#"{"seatModifiers":[{},{},{"bonus_sun":150,"seed_cd_reduction":2}]}"#).unwrap();
    assert_eq!(config.seat_modifiers(0), SeatModifiers::STANDARD);
    assert_eq!(config.seat_modifiers(1).bonus_sun, 75);
    assert_eq!(config.seat_modifiers(2).bonus_sun, 150);
    assert_eq!(config.seat_modifiers(2).seed_cd_reduction, 0.08);
    assert_eq!(config.seat_modifiers(3).budget_mult, 2.0);
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MapThemeConfig {
    pub id: String,
    pub theme_id: u8,
    pub base_map: crate::stage::StageMap,
    pub ext_slot: usize,
    pub race_weight: u32,
    pub score_weight: u32,
    pub gates: MapThemeGates,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct MapThemeGates {
    pub race_min_stage: u32,
    pub race_max_stage: Option<u32>,
    pub race_allowed_difficulties: Option<Vec<String>>,
    pub race_max_per_run: u32,
    pub score_allowed_stages: Vec<u32>,
}

impl Default for MapThemeGates {
    fn default() -> Self {
        Self {
            race_min_stage: 1,
            race_max_stage: None,
            race_allowed_difficulties: None,
            race_max_per_run: 1,
            score_allowed_stages: vec![1, 2, 3, 4],
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct MapMechanicsConfig {
    pub sandstorm: Value,
    pub ancient_egypt_explorer_weight_multiplier: f64,
    pub ancient_egypt_tomb_raiser_weight_multiplier: f64,
    pub ancient_egypt_high_occupancy_mutator_scale: f64,
}

impl Default for MapMechanicsConfig {
    fn default() -> Self {
        Self {
            sandstorm: default_sandstorm(),
            ancient_egypt_explorer_weight_multiplier: 1.5,
            ancient_egypt_tomb_raiser_weight_multiplier: 1.5,
            ancient_egypt_high_occupancy_mutator_scale: 0.6,
        }
    }
}

pub struct GameConfig {
    json: Vec<u8>,
    hash: String,
    values: Value,
    day_waterways: Option<[[u8; 9]; 5]>,
    map_themes: Vec<MapThemeConfig>,
    map_mechanics: MapMechanicsConfig,
}

fn validate_gravestone_tier(name: &str, tier: &Value) -> io::Result<()> {
    let invalid = |reason: &str| {
        io::Error::new(io::ErrorKind::InvalidData, format!("map_mechanics.ancient_egypt.gravestones.{name}: {reason}"))
    };
    let obj = tier.as_object().ok_or_else(|| invalid("must be an object"))?;
    let opt_u64 = |key: &str, max_v: u64| -> io::Result<Option<u64>> {
        match obj.get(key) {
            None | Some(Value::Null) => Ok(None),
            Some(v) => v.as_u64().filter(|&n| n <= max_v).map(Some).ok_or_else(|| invalid(key)),
        }
    };
    let init = opt_u64("initialCount", 45)?;
    let init_max = opt_u64("initialCountMax", 45)?;
    if let (Some(a), Some(b)) = (init, init_max) && b < a {
        return Err(invalid("initialCountMax must be >= initialCount"));
    }
    let _chance = opt_u64("waveChancePercent", 100)?;
    let wc = opt_u64("waveCount", 45)?;
    let wc_max = opt_u64("waveCountMax", 45)?;
    if let (Some(a), Some(b)) = (wc, wc_max) && b < a {
        return Err(invalid("waveCountMax must be >= waveCount"));
    }
    let fc = opt_u64("flagCount", 45)?;
    let fc_max = opt_u64("flagCountMax", 45)?;
    if let (Some(a), Some(b)) = (fc, fc_max) && b < a {
        return Err(invalid("flagCountMax must be >= flagCount"));
    }
    let _max_active = opt_u64("maxActive", 45)?;
    if let Some(hp) = opt_u64("hp", 100_000)? && hp == 0 {
        return Err(invalid("hp must be >= 1"));
    }
    if let Some(cap) = opt_u64("initialRowCap", 9)? && cap == 0 {
        return Err(invalid("initialRowCap must be >= 1"));
    }
    Ok(())
}

fn default_sandstorm() -> Value {
    static DEFAULT: std::sync::OnceLock<Value> = std::sync::OnceLock::new();
    DEFAULT.get_or_init(|| {
        let sample: Value = serde_json::from_str(include_str!("../game_config.example.json")).unwrap();
        sample["map_mechanics"]["ancient_egypt"]["sandstorm"].clone()
    }).clone()
}

// Merge sparse overrides against the shipped schema. Clients use the same ranges.
fn parse_sandstorm(dst: &mut Value, src: &Value) -> io::Result<()> {
    let invalid = |key: &str| io::Error::new(io::ErrorKind::InvalidData, format!("invalid sandstorm.{key}"));
    for (key, value) in src.as_object().ok_or_else(|| invalid("object"))? {
        let field = dst.get_mut(key).ok_or_else(|| invalid(key))?;
        if field.is_object() {
            parse_sandstorm(field, value)?;
        } else if field.is_boolean() {
            *field = Value::Bool(value.as_bool().ok_or_else(|| invalid(key))?);
        } else {
            let range = match key.as_str() {
                "warningTicks" | "flightTicks" | "bloverStunTicks" => 1..=600,
                "normalLandingColMin" | "normalLandingColMax" => 5..=7,
                "explorerLandingColMin" | "explorerLandingColMax" => 6..=7,
                "minZombies" | "maxZombies" => 1..=8,
                "minWave" | "everyNBatches" => 1..=100,
                _ => 0..=100,
            };
            *field = Value::from(value.as_u64().filter(|n| range.contains(n)).ok_or_else(|| invalid(key))?);
        }
    }
    for (low, high) in [
        ("normalLandingColMin", "normalLandingColMax"),
        ("explorerLandingColMin", "explorerLandingColMax"),
        ("minZombies", "maxZombies"),
    ] {
        if dst[low].as_u64() > dst[high].as_u64() {
            return Err(invalid(low));
        }
    }
    Ok(())
}

#[test]
fn sandstorm_null_uses_defaults() {
    let input = serde_json::json!({"map_mechanics":{"ancient_egypt":{"sandstorm":null}}});
    assert_eq!(parse_map_mechanics(&input).unwrap().sandstorm, default_sandstorm());
}

#[test]
fn sandstorm_sparse_defaults_and_bounds() {
    use serde_json::json;
    let parse = |s: Value| parse_map_mechanics(&json!({"map_mechanics":{"ancient_egypt":{"sandstorm":s}}}));
    let cfg = parse(json!({"score":{"p4":{"everyNBatches":1}}})).unwrap();
    assert_eq!(cfg.sandstorm["warningTicks"], 135);
    assert_eq!(cfg.sandstorm["score"]["p4"]["everyNBatches"], 1);
    for bad in [json!({"enabled":1}), json!({"flightTicks":0}), json!({"explorerLandingColMin":5}),
        json!({"score":{"p4":{"everyNBatches":0}}}), json!({"race":{"hard":{"waveChancePercent":101}}}),
        json!({"race":{"normal":{"minZombies":3}}})] {
        assert!(parse(bad).is_err());
    }
}

fn parse_map_mechanics(values: &Value) -> io::Result<MapMechanicsConfig> {
    let mut cfg = MapMechanicsConfig::default();
    let Some(root) = values.get("map_mechanics").filter(|v| !v.is_null()) else {
        return Ok(cfg);
    };
    let invalid = |reason: &str| {
        io::Error::new(io::ErrorKind::InvalidData, format!("map_mechanics: {reason}"))
    };
    let root_obj = root.as_object().ok_or_else(|| invalid("must be an object"))?;
    if let Some(egypt) = root_obj.get("ancient_egypt").filter(|v| !v.is_null()) {
        let egypt_obj = egypt.as_object().ok_or_else(|| invalid("ancient_egypt must be an object"))?;
        if let Some(v) = egypt_obj.get("explorerWeightMultiplier").filter(|v| !v.is_null()) {
            let mult = v
                .as_f64()
                .filter(|m| m.is_finite() && *m > 0.0 && *m <= 10.0)
                .ok_or_else(|| invalid("ancient_egypt.explorerWeightMultiplier must be in (0, 10]"))?;
            cfg.ancient_egypt_explorer_weight_multiplier = mult;
        }
        if let Some(v) = egypt_obj.get("tombRaiserWeightMultiplier").filter(|v| !v.is_null()) {
            let mult = v
                .as_f64()
                .filter(|m| m.is_finite() && *m > 0.0 && *m <= 10.0)
                .ok_or_else(|| invalid("ancient_egypt.tombRaiserWeightMultiplier must be in (0, 10]"))?;
            cfg.ancient_egypt_tomb_raiser_weight_multiplier = mult;
        }
        if let Some(v) = egypt_obj.get("highOccupancyMutatorScale").filter(|v| !v.is_null()) {
            let scale = v
                .as_f64()
                .filter(|s| s.is_finite() && *s > 0.0 && *s <= 1.0)
                .ok_or_else(|| invalid("ancient_egypt.highOccupancyMutatorScale must be in (0, 1]"))?;
            cfg.ancient_egypt_high_occupancy_mutator_scale = scale;
        }
        if let Some(storm) = egypt_obj.get("sandstorm").filter(|v| !v.is_null()) {
            parse_sandstorm(&mut cfg.sandstorm, storm)?;
        }
        if let Some(graves) = egypt_obj.get("gravestones").filter(|v| !v.is_null()) {
            let g_obj = graves.as_object().ok_or_else(|| invalid("ancient_egypt.gravestones must be an object"))?;
            let min_col = match g_obj.get("minCol").filter(|v| !v.is_null()) {
                Some(v) => v.as_u64().filter(|&c| c <= 8).ok_or_else(|| invalid("gravestones.minCol must be in 0..=8"))?,
                None => 4,
            };
            let max_col = match g_obj.get("maxCol").filter(|v| !v.is_null()) {
                Some(v) => v.as_u64().filter(|&c| c <= 8).ok_or_else(|| invalid("gravestones.maxCol must be in 0..=8"))?,
                None => 8,
            };
            if min_col > max_col {
                return Err(invalid("gravestones.minCol must be <= maxCol"));
            }
            if let Some(race) = g_obj.get("race").filter(|v| !v.is_null()) {
                let r_obj = race.as_object().ok_or_else(|| invalid("gravestones.race must be an object"))?;
                for (k, v) in r_obj {
                    validate_gravestone_tier(&format!("race.{k}"), v)?;
                }
            }
            if let Some(score) = g_obj.get("score").filter(|v| !v.is_null()) {
                let s_obj = score.as_object().ok_or_else(|| invalid("gravestones.score must be an object"))?;
                for (k, v) in s_obj {
                    validate_gravestone_tier(&format!("score.{k}"), v)?;
                }
            }
        }
    }
    Ok(cfg)
}

fn parse_map_themes(values: &Value) -> io::Result<Vec<MapThemeConfig>> {
    let Some(raw) = values.get("mapThemes").filter(|v| !v.is_null()) else {
        return Ok(Vec::new());
    };
    let invalid = |reason: &str| {
        io::Error::new(io::ErrorKind::InvalidData, format!("mapThemes: {reason}"))
    };
    let items = raw.as_array().ok_or_else(|| invalid("must be an array"))?;
    let mut out = Vec::with_capacity(items.len());
    let mut seen_ids = std::collections::HashSet::new();
    let mut seen_themes = std::collections::HashSet::new();
    for item in items {
        let obj = item.as_object().ok_or_else(|| invalid("entry must be an object"))?;
        let id = obj
            .get("id")
            .and_then(Value::as_str)
            .filter(|s| {
                !s.is_empty()
                    && s.len() <= 64
                    && s.bytes()
                        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
            })
            .ok_or_else(|| invalid("id must be a non-empty lowercase ASCII identifier"))?;
        if !seen_ids.insert(id.to_owned()) {
            return Err(invalid("duplicate id"));
        }
        let theme_id_raw = obj
            .get("themeId")
            .and_then(Value::as_u64)
            .filter(|&v| (1..=255).contains(&v))
            .ok_or_else(|| invalid("themeId must be an integer in 1..=255"))?;
        let theme_id = theme_id_raw as u8;
        if !seen_themes.insert(theme_id) {
            return Err(invalid("duplicate themeId"));
        }
        let base_map = match obj.get("baseMap").and_then(Value::as_str) {
            Some("day") => crate::stage::StageMap::Day,
            Some("night") => crate::stage::StageMap::Night,
            _ => return Err(invalid("baseMap must be \"day\" or \"night\"")),
        };
        let ext_slot_raw = obj
            .get("extSlot")
            .and_then(Value::as_u64)
            .filter(|&v| (32..64).contains(&v))
            .ok_or_else(|| invalid("extSlot must be an integer in 32..64"))?;
        let race_weight = obj
            .get("raceWeight")
            .and_then(Value::as_u64)
            .filter(|&v| v <= 1_000_000)
            .ok_or_else(|| invalid("raceWeight must be a non-negative integer"))?
            as u32;
        let score_weight = obj
            .get("scoreWeight")
            .and_then(Value::as_u64)
            .filter(|&v| v <= 1_000_000)
            .ok_or_else(|| invalid("scoreWeight must be a non-negative integer"))?
            as u32;
        let gates: MapThemeGates = serde::Deserialize::deserialize(item)
            .map_err(|e| invalid(&format!("{id}: invalid stage gates: {e}")))?;
        if gates.race_min_stage == 0 {
            return Err(invalid("raceMinStage must be at least 1"));
        }
        if gates.race_max_stage.is_some_and(|max| max < gates.race_min_stage) {
            return Err(invalid("raceMaxStage must be >= raceMinStage"));
        }
        if let Some(names) = &gates.race_allowed_difficulties {
            let mut seen = std::collections::HashSet::new();
            for name in names {
                if !matches!(name.as_str(), "fast" | "normal" | "hard" | "extreme") {
                    return Err(invalid("raceAllowedDifficulties accepts only fast, normal, hard, extreme"));
                }
                if !seen.insert(name) {
                    return Err(invalid("raceAllowedDifficulties contains a duplicate"));
                }
            }
        }
        let mut seen = [false; 4];
        for &stage in &gates.score_allowed_stages {
            if !(1..=4).contains(&stage) {
                return Err(invalid("scoreAllowedStages must contain integers in 1..=4"));
            }
            if std::mem::replace(&mut seen[stage as usize - 1], true) {
                return Err(invalid("scoreAllowedStages contains a duplicate"));
            }
        }
        out.push(MapThemeConfig {
            gates,
            id: id.to_owned(),
            theme_id,
            base_map,
            ext_slot: ext_slot_raw as usize,
            race_weight,
            score_weight,
        });
    }
    Ok(out)
}

// 0 is LAND. 1..=4 are POOL with END, LEFT, UP and DOWN respectively.
fn parse_day_waterways(values: &Value) -> io::Result<Option<[[u8; 9]; 5]>> {
    const END: u8 = 1;
    const LEFT: u8 = 2;
    const UP: u8 = 3;
    const DOWN: u8 = 4;
    let Some(map) = values.pointer("/stage_maps/day/waterways").filter(|v| !v.is_null()) else {
        return Ok(None);
    };
    let invalid = |reason: &str| io::Error::new(io::ErrorKind::InvalidData, format!("stage_maps.day.waterways: {reason}"));
    let terrain = map["terrain"].as_array().filter(|rows| rows.len() == 5)
        .ok_or_else(|| invalid("terrain must have five rows"))?;
    let mut water = [[false; 9]; 5];
    for (row, cells) in terrain.iter().enumerate() {
        let cells = cells.as_array().filter(|cells| cells.len() == 9)
            .ok_or_else(|| invalid("terrain rows must have nine cells"))?;
        for (col, cell) in cells.iter().enumerate() {
            water[row][col] = match cell.as_str() {
                Some("POOL") => true,
                Some("LAND") => false,
                _ => return Err(invalid("terrain cells must be LAND or POOL")),
            };
        }
    }
    let is_water = |row: usize, col: usize| water.get(row).and_then(|cells| cells.get(col)).copied().unwrap_or(false);
    let mut flow = [[0; 9]; 5];
    for row in 0..5 {
        for col in 0..9 {
            if !water[row][col] { continue; }
            let top = (0..row).rev().take_while(|&y| water[y][col]).last().unwrap_or(row);
            let bottom = (row + 1..5).take_while(|&y| water[y][col]).last().unwrap_or(row);
            let outlet = (top..=bottom).filter(|&y| is_water(y, col.wrapping_sub(1)))
                .min_by_key(|&y| row.abs_diff(y)).unwrap_or(top);
            flow[row][col] = if outlet < row { UP } else if outlet > row { DOWN }
                else if is_water(row, col.wrapping_sub(1)) { LEFT } else { END };
        }
    }
    if let Some(overrides) = map.get("flow").filter(|v| !v.is_null()) {
        let rows = overrides.as_array().filter(|rows| rows.len() == 5)
            .ok_or_else(|| invalid("flow must have five rows"))?;
        for (row, cells) in rows.iter().enumerate() {
            let cells = cells.as_array().filter(|cells| cells.len() == 9)
                .ok_or_else(|| invalid("flow rows must have nine cells"))?;
            for (col, cell) in cells.iter().enumerate() {
                if cell.is_null() { continue; }
                flow[row][col] = match cell.as_str().filter(|_| water[row][col]) {
                    Some("END") => END,
                    Some("LEFT") if is_water(row, col.wrapping_sub(1)) => LEFT,
                    Some("UP") if is_water(row.wrapping_sub(1), col) => UP,
                    Some("DOWN") if is_water(row + 1, col) => DOWN,
                    _ => return Err(invalid("flow must lead to adjacent water or END")),
                };
            }
        }
    }
    // A cycle cannot change columns, so it must contain two opposing vertical links.
    for rows in flow.windows(2) {
        if (0..9).any(|col| rows[0][col] == DOWN && rows[1][col] == UP) {
            return Err(invalid("flow contains a cycle"));
        }
    }
    Ok(Some(flow))
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct SolarSageLimits {
    #[serde(default)]
    score_mode_direct_sun_enabled: bool,
    #[serde(default = "default_sage_sun_cap")]
    max_lifetime_sun_cap: u32,
}

fn default_sage_sun_cap() -> u32 {
    175
}

fn validate_solar_sage(values: &Value) -> io::Result<()> {
    let Some(raw) = values.get("solar_sage") else {
        return Ok(());
    };
    let invalid = |reason: &str| io::Error::new(io::ErrorKind::InvalidData, format!("solar_sage: {reason}"));
    let limits: SolarSageLimits = serde::Deserialize::deserialize(raw)
        .map_err(|e| invalid(&e.to_string()))?;
    if limits.score_mode_direct_sun_enabled {
        return Err(invalid("scoreModeDirectSunEnabled must be false in Score mode"));
    }
    if limits.max_lifetime_sun_cap > 175 {
        return Err(invalid("maxLifetimeSunCap must be in 0..=175"));
    }
    Ok(())
}

impl GameConfig {
    pub fn empty() -> Arc<Self> {
        Arc::new(Self::parse(b"{}").expect("empty game configuration"))
    }

    pub fn parse(json: &[u8]) -> io::Result<Self> {
        let json = json.strip_prefix(b"\xef\xbb\xbf").unwrap_or(json);
        if json.len() > MAX_BYTES {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "game config too large",
            ));
        }
        let values: Value = serde_json::from_slice(json)?;
        if !values.is_object() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "game config must be an object",
            ));
        }
        for key in ["globalMaxWalkSpeedMultiplier", "globalMaxIceWalkSpeedMultiplier"] {
            if let Some(limit) = values.get("hex_corruption").and_then(|v| v.get(key))
                && !limit.as_f64().is_some_and(|v| (1.0..=10.0).contains(&v))
            {
                return Err(io::Error::new(io::ErrorKind::InvalidData, key));
            }
        }
        validate_solar_sage(&values)?;
        crate::weather::validate(&values)?;
        // Compact the document once so formatting changes do not affect its identity.
        let json = serde_json::to_vec(&values)?;
        if json.len() > MAX_BYTES {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "compacted game config too large",
            ));
        }
        let hash = hex(ring::digest::digest(&ring::digest::SHA256, &json).as_ref());
        let day_waterways = parse_day_waterways(&values)?;
        let map_themes = parse_map_themes(&values)?;
        let map_mechanics = parse_map_mechanics(&values)?;
        Ok(Self { json, hash, values, day_waterways, map_themes, map_mechanics })
    }

    pub(crate) fn day_waterways(&self) -> Option<&[[u8; 9]; 5]> {
        self.day_waterways.as_ref()
    }

    pub fn map_themes(&self) -> &[MapThemeConfig] {
        &self.map_themes
    }

    pub fn ancient_egypt_explorer_weight_multiplier(&self) -> f64 {
        self.map_mechanics.ancient_egypt_explorer_weight_multiplier
    }

    pub fn ancient_egypt_tomb_raiser_weight_multiplier(&self) -> f64 {
        self.map_mechanics.ancient_egypt_tomb_raiser_weight_multiplier
    }

    pub fn from_file(path: &std::path::Path) -> io::Result<Self> {
        let mut bytes = Vec::new();
        std::fs::File::open(path)?
            .take((MAX_BYTES + 4) as u64)
            .read_to_end(&mut bytes)?;
        Self::parse(&bytes)
    }

    pub fn bytes(&self) -> &[u8] {
        &self.json
    }
    pub fn sun_threshold(&self, stage: u32, drops: u32) -> i32 {
        self.value(&["score_mode", "sunValueDropThresholdsByStage", &stage.to_string()])
            .and_then(Value::as_array)
            .and_then(|steps| steps.get(drops as usize).or_else(|| steps.last()))
            .and_then(Value::as_i64)
            .filter(|n| (1..=100).contains(n))
            .unwrap_or(10) as i32
    }

    pub fn hash(&self) -> &str {
        &self.hash
    }

    pub fn value(&self, path: &[&str]) -> Option<&Value> {
        path.iter().try_fold(&self.values, |value, key| match value {
            Value::Array(items) => key.parse::<usize>().ok().and_then(|idx| items.get(idx)),
            _ => value.get(*key),
        }).or_else(|| {
            // Keep the original configuration bytes and hash for older rooms.
            static DEFAULTS: std::sync::LazyLock<Value> = std::sync::LazyLock::new(|| serde_json::json!({
                "baseChargePercent": 10, "chargePercent": 40,
                "primalRewardMinUnits": 1, "primalRewardMaxUnits": 1
            }));
            static BONK_REACH: std::sync::LazyLock<Value> = std::sync::LazyLock::new(|| serde_json::json!({
                "range_px": 116, "back_range_px": 100,
                "ult_range_px": 56, "ult_front_range_px": 116,
                "ult_area_back_px": 120, "ult_area_front_px": 150
            }));
            static EXPLORER: std::sync::LazyLock<Value> = std::sync::LazyLock::new(|| serde_json::json!({
                "speed_multiplier": 1.35, "burn_plant_cooldown_ticks": 30, "throw_min_distance_tiles": 1.5,
                "throw_interval_ticks": 600, "throw_stop_ticks": 35, "throw_max_count": 3,
                "throw_direct_damage": 50, "throw_fire_gauge_percent": 100, "charmed_bite_fire_gauge_percent": 20
            }));
            static EXPLORER_HEALTH: std::sync::LazyLock<Value> = std::sync::LazyLock::new(|| Value::from(450));
            static TOMB_RAISER: std::sync::LazyLock<Value> = std::sync::LazyLock::new(|| serde_json::json!({
                "speed_multiplier": 0.88,
                "trigger_interval_tiles": 2,
                "target_row_span": 1,
                "min_target_col": 1,
                "max_active_tombs_per_row": 4,
                "max_active_tombs_on_board": 18,
                "tomb_health": 350,
                "throw_anim_fps": 45.0,
                "bone_flight_ticks": 65,
                "umbrella_can_block_bone": true,
                "nearest_target_mode": false
            }));
            static TOMB_RAISER_HEALTH: std::sync::LazyLock<Value> = std::sync::LazyLock::new(|| Value::from(450));
            static UMBRELLA: std::sync::LazyLock<Value> = std::sync::LazyLock::new(|| serde_json::json!({
                "basketball_damage": 5,
                "bungee_damage": 20, "gargantuar_throw_damage": 20, "torch_damage": 10, "tomb_bone_damage": 10
            }));
            static FIRE_GAUGE: std::sync::LazyLock<Value> = std::sync::LazyLock::new(|| Value::from(25));
            static BOSS_PUPPETEER: std::sync::LazyLock<Value> = std::sync::LazyLock::new(|| serde_json::json!({
                "enabled": false,
                "bossHp": 13500,
                "puppetHp": 2700,
                "visitDurationTicks": 3000,
                "exposedWindowTicks": 800,
                "summonIntervalTicks": 700
            }));
            static SNAPDRAGON_HEALTH: std::sync::LazyLock<Value> = std::sync::LazyLock::new(|| Value::from(300));
            static SOLAR_SAGE: std::sync::LazyLock<Value> = std::sync::LazyLock::new(|| serde_json::json!({
                "sunCost": 75,
                "cooldownSec": 25.0,
                "maxHealth": 300,
                "armDelaySec": 0.25,
                "maxTargetsBase": 1,
                "sunPerPrimaryPurify": 125,
                "sunPerExtraPurify": 25,
                "maxLifetimeSunCap": 175,
                "scoreModeDirectSunEnabled": false,
                "purifySuppressesCorrosiveDeathrattle": true,
                "smiteDamageBase": 400,
                "smiteSunRefundRace": 50,
                "draft_weight": 100,
                "stars": {
                  "thresholds": [
                    80,
                    320,
                    1200
                  ],
                  "star1CooldownReductionPercent": 15,
                  "star2ExtraTargets": 1,
                  "star2SmiteDamage": 700,
                  "star2SmiteSlowSec": 2.0,
                  "star2SmiteSlowPercent": 40,
                  "star3PlantfoodRangeColsHalf": 1,
                  "star3PlantfoodRangeRowsHalf": 1,
                  "star3PlantfoodMaxTargets": 3,
                  "star3PlantfoodPrecisionPick": true
                }
            }));
            static SNAPDRAGON: std::sync::LazyLock<Value> = std::sync::LazyLock::new(|| serde_json::json!({
                "sunCost": 150,
                "cooldownSec": 7.5,
                "maxHealth": 300,
                "attackIntervalSec": 1.9,
                "baseDamage": 30,
                "burnBuildupPercent": 20,
                "rangeColsForward": 2,
                "rangeRowsHalf": 1,
                "draft_weight": 100,
                "stars": {
                    "thresholds": [1500, 7500, 35000],
                    "star1AttackSpeedBonusPercent": 12,
                    "star2BurnBuildupFlatBonusPercent": 5,
                    "star2ElementalTargetDamageBonusPercent": 15,
                    "star3HitsPerBurst": 4,
                    "star3BurstRangeColsForward": 3,
                    "star3BurstDamageMultiplier": 1.5,
                    "star3BurstBurnBuildupMultiplier": 1.5
                }
            }));
            static ZOMBIE_CC_IMMUNITY: std::sync::LazyLock<Value> = std::sync::LazyLock::new(|| serde_json::json!({
                "enabled": true,
                "normalTriggerSec": 8.0,
                "normalDurationSec": 6.0,
                "eliteTriggerSec": 8.0,
                "eliteDurationSec": 9.0,
                "decayDelaySec": 2.0,
                "decayRatePerSec": 1.5,
                "warningThresholdRatio": 0.70,
                "immunePopupCooldownSec": 0.90
            }));
            static SOLO_HEX_WAREHOUSE: std::sync::LazyLock<Value> = std::sync::LazyLock::new(|| serde_json::json!({
                "singleDrawCostUnits": 150,
                "tenDrawCostUnits": 1350,
                "weights": {
                    "silver": 60,
                    "gold": 30,
                    "prismatic": 10
                },
                "pity": {
                    "goldEvery": 10,
                    "prismaticEvery": 30
                },
                "slots": {
                    "defaultUnlocked": 2,
                    "maxSlots": 5,
                    "unlockCostUnits": [500, 1500, 3500]
                },
                "chargesPerDraw": {
                    "silver": 7,
                    "gold": 5,
                    "prismatic": 3
                },
                "maxStackCharges": 99,
                "salvageUnitsPerCharge": {
                    "silver": 5,
                    "gold": 16,
                    "prismatic": 70
                }
            }));
            match path {
                ["zombie_health", "33"] => Some(&EXPLORER_HEALTH),
                ["zombie_health", "36"] => Some(&TOMB_RAISER_HEALTH),
                ["plant_health", "80"] => Some(&SNAPDRAGON_HEALTH),
                ["zombie_mechanics", "explorer", key] => EXPLORER.get(*key),
                ["zombie_mechanics", "tomb_raiser", key] => TOMB_RAISER.get(*key),
                ["plant_mechanics", "umbrella_leaf", key] => UMBRELLA.get(*key),
                ["zombie_mechanics", "iron_door", "fire_burn_gauge_percent"] => Some(&FIRE_GAUGE),
                ["sun_crit", key] => DEFAULTS.get(*key),
                ["bonkchoy", key] => BONK_REACH.get(*key),
                ["boss_puppeteer", key] => BOSS_PUPPETEER.get(*key),
                ["solar_sage", rest @ ..] => rest.iter().try_fold(&*SOLAR_SAGE, |node, key| {
                    if node.is_array() { node.get(key.parse::<usize>().ok()?) } else { node.get(*key) }
                }),
                ["snapdragon", key] => SNAPDRAGON.get(*key),
                ["snapdragon", "stars", key] => SNAPDRAGON.get("stars").and_then(|s| s.get(*key)),
                ["snapdragon", "stars", "thresholds", idx] => SNAPDRAGON
                    .get("stars")
                    .and_then(|s| s.get("thresholds"))
                    .and_then(Value::as_array)
                    .and_then(|a| idx.parse::<usize>().ok().and_then(|i| a.get(i))),
                ["zombie_cc_immunity", key] => ZOMBIE_CC_IMMUNITY.get(*key),
                ["solo_hex_warehouse", rest @ ..] => rest.iter().try_fold(&*SOLO_HEX_WAREHOUSE, |node, key| {
                    if node.is_array() { node.get(key.parse::<usize>().ok()?) } else { node.get(*key) }
                }),
                _ => None,
            }
        })
    }

    pub fn int(&self, path: &[&str], default: i32, min: i32, max: i32) -> i32 {
        self.value(path)
            .and_then(Value::as_i64)
            .and_then(|n| i32::try_from(n).ok())
            .filter(|n| (min..=max).contains(n))
            .unwrap_or(default)
    }

    pub fn float(&self, path: &[&str], default: f32, min: f32, max: f32) -> f32 {
        self.value(path)
            .and_then(Value::as_f64)
            .map(|n| n as f32)
            .filter(|n| (min..=max).contains(n))
            .unwrap_or(default)
    }

    pub fn boolean(&self, path: &[&str], default: bool) -> bool {
        self.value(path).and_then(Value::as_bool).unwrap_or(default)
    }

    #[cfg(feature = "online-client")]
    pub fn element_resistance_enabled(&self, difficulty: u8) -> bool {
        const DIFFICULTIES: [&str; 4] = ["fast", "normal", "hard", "extreme"];
        let Some(key) = DIFFICULTIES.get(usize::from(difficulty)) else {
            return false;
        };
        self.value(&["element_resistance", "enabledDifficulties"])
            .and_then(Value::as_array)
            .filter(|items| items.iter().all(|item| item.as_str().is_some_and(|name| DIFFICULTIES.contains(&name))))
            .map_or(difficulty >= 2, |items| items.iter().any(|item| item.as_str() == Some(*key)))
    }

    pub(crate) fn seat_modifiers(&self, distance: usize) -> SeatModifiers {
        let (defaults, index) = match distance {
            0 => (SeatModifiers::STANDARD, "0"),
            1 => (SeatModifiers { budget_mult: 1.2, elite_weight_mult: 1.15, bonus_sun: 75, seed_cd_reduction: 0.0 }, "1"),
            2 => (SeatModifiers { budget_mult: 1.5, elite_weight_mult: 1.35, bonus_sun: 125, seed_cd_reduction: 0.08 }, "2"),
            _ => (SeatModifiers { budget_mult: 2.0, elite_weight_mult: 1.6, bonus_sun: 200, seed_cd_reduction: 0.15 }, "3"),
        };
        let field = |key| ["seatModifiers", index, key];
        SeatModifiers {
            budget_mult: self.float(&field("budget_mult"), defaults.budget_mult, 0.01, 100.0),
            elite_weight_mult: self.float(&field("elite_weight_mult"), defaults.elite_weight_mult, 0.01, 100.0),
            bonus_sun: self.int(&field("bonus_sun"), defaults.bonus_sun, 0, 1000),
            seed_cd_reduction: self.float(&field("seed_cd_reduction"), defaults.seed_cd_reduction, 0.0, 0.99),
        }
    }

    pub fn blind_box_health(&self) -> i32 {
        self.int(&["blind_box", "shell_health"], 75, 1, 100_000)
    }

    pub fn multiplayer_body_health_bonus_per_extra_seat(&self) -> f64 {
        self.clamped_number(
            &["waves", "multiplayerBodyHealthBonusPerExtraSeat"],
            0.05,
            0.0,
            1.0,
        )
    }

    pub fn solo_hex_warehouse(&self) -> SoloHexWarehouseConfig {
        let d = SoloHexWarehouseConfig::default();
        SoloHexWarehouseConfig {
            single_draw_cost_units: self.int(
                &["solo_hex_warehouse", "singleDrawCostUnits"],
                d.single_draw_cost_units,
                1,
                100_000,
            ),
            ten_draw_cost_units: self.int(
                &["solo_hex_warehouse", "tenDrawCostUnits"],
                d.ten_draw_cost_units,
                1,
                1_000_000,
            ),
            weight_silver: self.int(&["solo_hex_warehouse", "weights", "silver"], d.weight_silver, 0, 1000),
            weight_gold: self.int(&["solo_hex_warehouse", "weights", "gold"], d.weight_gold, 0, 1000),
            weight_prismatic: self.int(&["solo_hex_warehouse", "weights", "prismatic"], d.weight_prismatic, 0, 1000),
            pity_gold_every: self.int(&["solo_hex_warehouse", "pity", "goldEvery"], d.pity_gold_every, 1, 1000),
            pity_prismatic_every: self.int(
                &["solo_hex_warehouse", "pity", "prismaticEvery"],
                d.pity_prismatic_every,
                1,
                1000,
            ),
            default_unlocked_slots: self.int(
                &["solo_hex_warehouse", "slots", "defaultUnlocked"],
                d.default_unlocked_slots,
                1,
                5,
            ),
            max_slots: self.int(&["solo_hex_warehouse", "slots", "maxSlots"], d.max_slots, 2, 5),
            slot_unlock_cost_units: [
                self.int(&["solo_hex_warehouse", "slots", "unlockCostUnits", "0"], d.slot_unlock_cost_units[0], 1, 1_000_000),
                self.int(&["solo_hex_warehouse", "slots", "unlockCostUnits", "1"], d.slot_unlock_cost_units[1], 1, 1_000_000),
                self.int(&["solo_hex_warehouse", "slots", "unlockCostUnits", "2"], d.slot_unlock_cost_units[2], 1, 1_000_000),
            ],
            charges_silver: self.int(&["solo_hex_warehouse", "chargesPerDraw", "silver"], d.charges_silver, 1, 99),
            charges_gold: self.int(&["solo_hex_warehouse", "chargesPerDraw", "gold"], d.charges_gold, 1, 99),
            charges_prismatic: self.int(&["solo_hex_warehouse", "chargesPerDraw", "prismatic"], d.charges_prismatic, 1, 99),
            max_stack_charges: self.int(&["solo_hex_warehouse", "maxStackCharges"], d.max_stack_charges, 1, 999),
            salvage_units_silver: self.int(
                &["solo_hex_warehouse", "salvageUnitsPerCharge", "silver"],
                d.salvage_units_silver,
                1,
                100_000,
            ),
            salvage_units_gold: self.int(
                &["solo_hex_warehouse", "salvageUnitsPerCharge", "gold"],
                d.salvage_units_gold,
                1,
                100_000,
            ),
            salvage_units_prismatic: self.int(
                &["solo_hex_warehouse", "salvageUnitsPerCharge", "prismatic"],
                d.salvage_units_prismatic,
                1,
                100_000,
            ),
        }
    }

    pub fn sunflower_trophy_bonus(&self) -> SunflowerTrophyBonusConfig {
        let d = SunflowerTrophyBonusConfig::default();
        SunflowerTrophyBonusConfig {
            enabled: self.boolean(&["sunflower_trophy_bonus", "enabled"], d.enabled),
            silver_self_percent: self.int(
                &["sunflower_trophy_bonus", "silver", "selfPercent"],
                d.silver_self_percent,
                0,
                100,
            ),
            silver_teammate_percent: self.int(
                &["sunflower_trophy_bonus", "silver", "teammatePercent"],
                d.silver_teammate_percent,
                0,
                100,
            ),
            gold_self_percent: self.int(
                &["sunflower_trophy_bonus", "gold", "selfPercent"],
                d.gold_self_percent,
                0,
                100,
            ),
            gold_teammate_percent: self.int(
                &["sunflower_trophy_bonus", "gold", "teammatePercent"],
                d.gold_teammate_percent,
                0,
                100,
            ),
        }
    }

    pub fn boss_puppeteer(&self) -> PuppeteerConfig {
        let d = PuppeteerConfig::default();
        PuppeteerConfig {
            enabled: self.boolean(&["boss_puppeteer", "enabled"], d.enabled),
            boss_hp: self.int(&["boss_puppeteer", "bossHp"], d.boss_hp as i32, 1_000, 500_000) as u32,
            puppet_hp: self.int(&["boss_puppeteer", "puppetHp"], d.puppet_hp as i32, 100, 100_000) as u32,
            visit_duration_ticks: self.int(
                &["boss_puppeteer", "visitDurationTicks"],
                d.visit_duration_ticks as i32,
                500,
                12_000,
            ) as u32,
            exposed_window_ticks: self.int(
                &["boss_puppeteer", "exposedWindowTicks"],
                d.exposed_window_ticks as i32,
                100,
                3_000,
            ) as u32,
            summon_interval_ticks: self.int(
                &["boss_puppeteer", "summonIntervalTicks"],
                d.summon_interval_ticks as i32,
                100,
                3_000,
            ) as u32,
        }
    }

    pub fn snapdragon(&self) -> SnapdragonConfig {
        let d = SnapdragonConfig::default();
        let ds = d.stars;
        let parsed_thresholds = self
            .value(&["snapdragon", "stars", "thresholds"])
            .and_then(Value::as_array)
            .filter(|arr| arr.len() == 3)
            .and_then(|arr| {
                let t0 = arr[0].as_u64()?;
                let t1 = arr[1].as_u64()?;
                let t2 = arr[2].as_u64()?;
                (t0 >= 1 && t0 < t1 && t1 < t2).then_some([t0, t1, t2])
            })
            .unwrap_or(ds.thresholds);
        SnapdragonConfig {
            sun_cost: self.int(&["snapdragon", "sunCost"], d.sun_cost, 0, 9999),
            cooldown_sec: self.clamped_number(&["snapdragon", "cooldownSec"], d.cooldown_sec, 0.01, 600.0),
            max_health: self.int(
                &["snapdragon", "maxHealth"],
                self.int(&["plant_health", "80"], d.max_health, 1, 100_000),
                1,
                100_000,
            ),
            attack_interval_sec: self.clamped_number(
                &["snapdragon", "attackIntervalSec"],
                d.attack_interval_sec,
                0.12,
                600.0,
            ),
            base_damage: self.int(&["snapdragon", "baseDamage"], d.base_damage, 1, 100_000),
            burn_buildup_percent: self.int(&["snapdragon", "burnBuildupPercent"], d.burn_buildup_percent, 0, 100),
            range_cols_forward: self.int(&["snapdragon", "rangeColsForward"], d.range_cols_forward, 1, 9),
            range_rows_half: self.int(&["snapdragon", "rangeRowsHalf"], d.range_rows_half, 0, 5),
            draft_weight: self.int(&["snapdragon", "draft_weight"], d.draft_weight, 0, 10_000),
            stars: SnapdragonStarsConfig {
                thresholds: parsed_thresholds,
                star1_attack_speed_bonus_percent: self.int(
                    &["snapdragon", "stars", "star1AttackSpeedBonusPercent"],
                    ds.star1_attack_speed_bonus_percent,
                    0,
                    500,
                ),
                star2_burn_buildup_flat_bonus_percent: self.int(
                    &["snapdragon", "stars", "star2BurnBuildupFlatBonusPercent"],
                    ds.star2_burn_buildup_flat_bonus_percent,
                    0,
                    100,
                ),
                star2_elemental_target_damage_bonus_percent: self.int(
                    &["snapdragon", "stars", "star2ElementalTargetDamageBonusPercent"],
                    ds.star2_elemental_target_damage_bonus_percent,
                    0,
                    500,
                ),
                star3_hits_per_burst: self.int(
                    &["snapdragon", "stars", "star3HitsPerBurst"],
                    ds.star3_hits_per_burst,
                    1,
                    100,
                ),
                star3_burst_range_cols_forward: self.int(
                    &["snapdragon", "stars", "star3BurstRangeColsForward"],
                    ds.star3_burst_range_cols_forward,
                    1,
                    9,
                ),
                star3_burst_damage_multiplier: self.clamped_number(
                    &["snapdragon", "stars", "star3BurstDamageMultiplier"],
                    ds.star3_burst_damage_multiplier,
                    0.1,
                    10.0,
                ),
                star3_burst_burn_buildup_multiplier: self.clamped_number(
                    &["snapdragon", "stars", "star3BurstBurnBuildupMultiplier"],
                    ds.star3_burst_burn_buildup_multiplier,
                    0.1,
                    10.0,
                ),
            },
        }
    }

    pub fn meteor_shower(&self) -> MeteorShowerConfig {
        let d = MeteorShowerConfig::default();
        let read_bool = |key: &str, default: bool| -> bool {
            self.value(&["perks", "family-lobber-meteor-rain", key])
                .and_then(Value::as_bool)
                .or_else(|| self.value(&["meteorShower", key]).and_then(Value::as_bool))
                .unwrap_or(default)
        };
        let read_int = |key: &str, default: i32, min: i32, max: i32| -> i32 {
            let fallback = self.int(&["meteorShower", key], default, min, max);
            self.int(&["perks", "family-lobber-meteor-rain", key], fallback, min, max)
        };
        let read_num_at = |path: &[&str], default: f64, min: f64, max: f64| -> f64 {
            self.value(path)
                .and_then(Value::as_f64)
                .filter(|v| v.is_finite() && (min..=max).contains(v))
                .unwrap_or(default)
        };
        let read_num = |key: &str, default: f64, min: f64, max: f64| -> f64 {
            let fallback = read_num_at(&["meteorShower", key], default, min, max);
            read_num_at(&["perks", "family-lobber-meteor-rain", key], fallback, min, max)
        };
        let barrage_stagger_ticks = read_int("barrageStaggerTicks", d.barrage_stagger_ticks, 1, 100);
        let barrage_min_stagger_ticks = read_int(
            "barrageMinStaggerTicks",
            d.barrage_min_stagger_ticks,
            1,
            100,
        )
        .min(barrage_stagger_ticks);
        let legacy_meteor_damage = self.int(
            &["perks", "family-lobber-meteor-rain", "damagePercent"],
            self.int(&["meteorShower", "meteorDamagePercent"], d.meteor_damage_percent, 1, 500),
            1,
            500,
        );
        let meteor_damage_percent = self.int(
            &["perks", "family-lobber-meteor-rain", "meteorDamagePercent"],
            legacy_meteor_damage,
            1,
            500,
        );
        let high_load_merge_pool_ratio =
            read_num("highLoadMergePoolRatio", d.high_load_merge_pool_ratio, 0.05, 1.0);
        let high_load_direct_settle_pool_ratio = read_num(
            "highLoadDirectSettlePoolRatio",
            d.high_load_direct_settle_pool_ratio,
            0.05,
            1.0,
        )
        .max(high_load_merge_pool_ratio);
        let high_load_merge_max_projectiles = read_int(
            "highLoadMergeMaxProjectiles",
            d.high_load_merge_max_projectiles,
            1,
            4096,
        );
        let high_load_direct_settle_max_projectiles = read_int(
            "highLoadDirectSettleMaxProjectiles",
            d.high_load_direct_settle_max_projectiles,
            1,
            4096,
        )
        .max(high_load_merge_max_projectiles);
        MeteorShowerConfig {
            enabled: read_bool("enabled", d.enabled),
            weight: read_int("weight", d.weight, 0, 10_000),
            attack_speed_bonus_percent: read_int(
                "attackSpeedBonusPercent",
                d.attack_speed_bonus_percent,
                0,
                1_000,
            ),
            barrage_every_n_attacks: read_int(
                "barrageEveryNAttacks",
                d.barrage_every_n_attacks,
                1,
                100,
            ),
            extra_lob_per_attack_speed_percent: read_int(
                "extraLobPerAttackSpeedPercent",
                d.extra_lob_per_attack_speed_percent,
                1,
                1_000,
            ),
            barrage_damage_percent: read_int(
                "barrageDamagePercent",
                d.barrage_damage_percent,
                1,
                500,
            ),
            barrage_control_and_element_percent: read_int(
                "barrageControlAndElementPercent",
                d.barrage_control_and_element_percent,
                0,
                100,
            ),
            barrage_stagger_ticks,
            barrage_min_stagger_ticks,
            meteor_base_chance_percent: read_int(
                "meteorBaseChancePercent",
                d.meteor_base_chance_percent,
                0,
                100,
            ),
            meteor_base_chance_step_per_50_speed_percent: read_int(
                "meteorBaseChanceStepPer50SpeedPercent",
                d.meteor_base_chance_step_per_50_speed_percent,
                0,
                100,
            ),
            meteor_miss_bonus_percent: read_int(
                "meteorMissBonusPercent",
                d.meteor_miss_bonus_percent,
                0,
                100,
            ),
            meteor_drop_count: read_int("meteorDropCount", d.meteor_drop_count, 0, 10),
            meteor_damage_percent,
            meteor_control_and_element_percent: read_int(
                "meteorControlAndElementPercent",
                d.meteor_control_and_element_percent,
                0,
                100,
            ),
            high_load_merge_pool_ratio,
            high_load_direct_settle_pool_ratio,
            high_load_merge_max_projectiles,
            high_load_direct_settle_max_projectiles,
        }
    }

    pub fn zombie_cc_immunity(&self) -> ZombieCcImmunityConfig {
        let d = ZombieCcImmunityConfig::default();
        ZombieCcImmunityConfig {
            enabled: self.boolean(&["zombie_cc_immunity", "enabled"], d.enabled),
            normal_trigger_sec: self.number(
                &["zombie_cc_immunity", "normalTriggerSec"],
                d.normal_trigger_sec,
                0.1,
                60.0,
            ),
            normal_duration_sec: self.number(
                &["zombie_cc_immunity", "normalDurationSec"],
                d.normal_duration_sec,
                0.1,
                60.0,
            ),
            elite_trigger_sec: self.number(
                &["zombie_cc_immunity", "eliteTriggerSec"],
                d.elite_trigger_sec,
                0.1,
                60.0,
            ),
            elite_duration_sec: self.number(
                &["zombie_cc_immunity", "eliteDurationSec"],
                d.elite_duration_sec,
                0.1,
                60.0,
            ),
            decay_delay_sec: self.number(
                &["zombie_cc_immunity", "decayDelaySec"],
                d.decay_delay_sec,
                0.0,
                30.0,
            ),
            decay_rate_per_sec: self.number(
                &["zombie_cc_immunity", "decayRatePerSec"],
                d.decay_rate_per_sec,
                0.0,
                30.0,
            ),
            warning_threshold_ratio: self.number(
                &["zombie_cc_immunity", "warningThresholdRatio"],
                d.warning_threshold_ratio,
                0.0,
                1.0,
            ),
            immune_popup_cooldown_sec: self.number(
                &["zombie_cc_immunity", "immunePopupCooldownSec"],
                d.immune_popup_cooldown_sec,
                0.0,
                10.0,
            ),
        }
    }

    pub fn number(&self, path: &[&str], default: f64, min: f64, max: f64) -> f64 {
        self.value(path)
            .and_then(Value::as_f64)
            .filter(|value| value.is_finite() && (min..=max).contains(value))
            .unwrap_or(default)
    }

    fn clamped_number(&self, path: &[&str], default: f64, min: f64, max: f64) -> f64 {
        self.value(path)
            .and_then(Value::as_f64)
            .unwrap_or(default)
            .clamp(min, max)
    }

    /// Boss-only element gauge buildup efficiency. Missing values default to 0.05
    /// (95% resistance); out-of-range values clamp to [0.0, 1.0].
    pub fn boss_element_buildup_multiplier(&self) -> f64 {
        self.clamped_number(
            &["boss_zomboss", "elementBuildupMultiplier"],
            0.05,
            0.0,
            1.0,
        )
    }

    /// Multiplier for accumulating ice/fire ball charge interrupts. Missing values
    /// default to 0.5 (legacy behaviour); out-of-range values clamp to [0.0, 2.0].
    pub fn boss_element_interrupt_buildup_multiplier(&self) -> f64 {
        self.clamped_number(
            &["boss_zomboss", "elementInterruptBuildupMultiplier"],
            0.5,
            0.0,
            2.0,
        )
    }

    /// Minimum head-down window kept when a charging ball is interrupted or cancelled.
    /// Missing values default to 6.0 seconds; out-of-range values clamp to [0.0, 20.0].
    pub fn min_bend_remaining_ms(&self) -> u64 {
        let seconds = self
            .value(&["boss_zomboss", "minBendRemainingSecAfterInterrupt"])
            .and_then(Value::as_f64)
            .unwrap_or(6.0)
            .clamp(0.0, 20.0);
        (seconds * 1000.0).round() as u64
    }

    /// Duration of a plain (no-ball) HeadDown window.
    /// Missing values default to 10.0 seconds; out-of-range values clamp to [5.0, 20.0].
    pub fn bend_only_duration_ms(&self) -> u64 {
        let seconds = self
            .value(&["boss_zomboss", "bendOnlyDurationSec"])
            .and_then(Value::as_f64)
            .unwrap_or(10.0)
            .clamp(5.0, 20.0);
        (seconds * 1000.0).round() as u64
    }

    /// Whether elemental charge buildup can interrupt a charging ball in Phase 3.
    /// Missing or non-boolean values default to false.
    pub fn allow_element_interrupt_in_phase3(&self) -> bool {
        self.boolean(&["boss_zomboss", "allowElementInterruptInPhase3"], false)
    }

    pub fn wire(&self) -> String {
        let mut wire = format!("GAMECFG {} {}\n", self.hash, self.json.len());
        for chunk in self.json.chunks(480) {
            writeln!(wire, "GAMECFG_DATA {}", hex(chunk)).expect("string writer");
        }
        wire
    }
}

pub fn hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        write!(out, "{byte:02x}").expect("string writer");
    }
    out
}

#[cfg(feature = "online-client")]
mod client_api {
    use super::*;
    use std::{
        ffi::{CStr, c_char},
        slice,
    };

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn pvz_score_threshold(config: *const GameConfig, stage: u32, drops: u32) -> i32 {
        unsafe { config.as_ref() }.map_or(10, |cfg| cfg.sun_threshold(stage, drops))
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn pvz_game_config_open(
        data: *const u8,
        len: usize,
        expected_hash: *const c_char,
    ) -> *mut GameConfig {
        if data.is_null() || expected_hash.is_null() || len > MAX_BYTES {
            return std::ptr::null_mut();
        }
        let expected = unsafe { CStr::from_ptr(expected_hash) }.to_bytes();
        let Ok(config) = GameConfig::parse(unsafe { slice::from_raw_parts(data, len) }) else {
            return std::ptr::null_mut();
        };
        if config.hash().as_bytes() != expected
            || config.bytes() != unsafe { slice::from_raw_parts(data, len) }
        {
            return std::ptr::null_mut();
        }
        Box::into_raw(Box::new(config))
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn pvz_game_config_free(config: *mut GameConfig) {
        if !config.is_null() {
            drop(unsafe { Box::from_raw(config) });
        }
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn pvz_game_config_day_waterways(config: *const GameConfig, cells: *mut u8) -> u8 {
        let Some(map) = (unsafe { config.as_ref() }).and_then(GameConfig::day_waterways) else {
            return 0;
        };
        unsafe { std::ptr::copy_nonoverlapping(map.as_ptr().cast::<u8>(), cells, 45) };
        1
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn pvz_game_config_element_resistance_enabled(
        config: *const GameConfig,
        difficulty: u8,
    ) -> u8 {
        u8::from(unsafe { config.as_ref() }.map_or(
            matches!(difficulty, 2 | 3),
            |config| config.element_resistance_enabled(difficulty),
        ))
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn pvz_game_config_number(
        config: *const GameConfig,
        path: *const u8,
        len: usize,
        default: f64,
        min: f64,
        max: f64,
        kind: u8,
    ) -> f64 {
        let Some(config) = (unsafe { config.as_ref() }) else {
            return default;
        };
        let Ok(path) = std::str::from_utf8(unsafe { slice::from_raw_parts(path, len) }) else {
            return default;
        };
        let keys: Vec<_> = path.split('.').collect();
        let Some(value) = config.value(&keys) else {
            return default;
        };
        let result = match kind {
            0 => value.as_i64().map(|value| value as f64),
            1 => value.as_f64(),
            2 => value.as_bool().map(|value| if value { 1.0 } else { 0.0 }),
            _ => None,
        };
        result
            .filter(|value| value.is_finite() && (min..=max).contains(value))
            .unwrap_or(default)
    }
}

#[test]
fn explorer_defaults_match_shipped_config() {
    let empty = GameConfig::parse(b"{}").unwrap();
    let shipped = GameConfig::parse(include_bytes!("../game_config.json")).unwrap();
    assert_eq!(shipped.values["zombie_health"]["33"], 450);
    assert_eq!(empty.int(&["zombie_health", "33"], -1, 1, 100_000), 450);
    let mechanics = shipped.values["zombie_mechanics"]["explorer"].as_object().unwrap();
    assert_eq!(mechanics.len(), 9);
    for (key, value) in mechanics {
        assert_eq!(empty.value(&["zombie_mechanics", "explorer", key]), Some(value));
    }
    for stages in shipped.values["waves"]["stages"].as_object().unwrap().values() {
        for (index, stage) in stages.as_object().unwrap() {
            assert_eq!(stage["zombiePool"].as_array().unwrap().contains(&Value::from(33)), index != "1");
        }
    }
}

#[test]
fn umbrella_and_reflection_defaults_match_shipped_config() {
    let empty = GameConfig::parse(b"{}").unwrap();
    let shipped = GameConfig::parse(include_bytes!("../game_config.json")).unwrap();
    for (key, expected) in [
        ("basketball_damage", Value::from(5)),
        ("bungee_damage", Value::from(20)),
        ("gargantuar_throw_damage", Value::from(20)),
        ("torch_damage", Value::from(10)),
    ] {
        assert_eq!(empty.value(&["plant_mechanics", "umbrella_leaf", key]), Some(&expected));
        assert_eq!(shipped.values["plant_mechanics"]["umbrella_leaf"][key], expected);
    }
    let path = ["zombie_mechanics", "iron_door", "fire_burn_gauge_percent"];
    assert_eq!(empty.int(&path, -1, 0, 100), 25);
    assert_eq!(shipped.values["zombie_mechanics"]["iron_door"]["fire_burn_gauge_percent"], 25);
    let invalid = GameConfig::parse(br#"{"zombie_mechanics":{"iron_door":{"fire_burn_gauge_percent":101}}}"#).unwrap();
    assert_eq!(invalid.int(&path, 25, 0, 100), 25);
}

#[test]
fn snapdragon_defaults_match_shipped_config() {
    let empty = GameConfig::parse(b"{}").unwrap();
    let shipped = GameConfig::parse(include_bytes!("../game_config.json")).unwrap();
    assert_eq!(shipped.values["plant_health"]["80"], 300);
    assert_eq!(empty.int(&["plant_health", "80"], -1, 1, 100_000), 300);
    assert_eq!(shipped.snapdragon(), SnapdragonConfig::default());
    assert_eq!(empty.snapdragon(), SnapdragonConfig::default());
    assert_eq!(empty.int(&["snapdragon", "stars", "thresholds", "0"], -1, 1, 1_000_000), 1500);
    assert_eq!(empty.int(&["snapdragon", "stars", "thresholds", "2"], -1, 1, 1_000_000), 35000);
    let custom = GameConfig::parse(br#"{
        "snapdragon": {
            "sunCost": 175,
            "baseDamage": 36,
            "stars": {
                "thresholds": [2000, 9000, 40000],
                "star3HitsPerBurst": 5,
                "star3BurstDamageMultiplier": 1.75
            }
        }
    }"#).unwrap();
    let cfg = custom.snapdragon();
    assert_eq!(cfg.sun_cost, 175);
    assert_eq!(cfg.base_damage, 36);
    assert_eq!(cfg.stars.thresholds, [2000, 9000, 40000]);
    assert_eq!(cfg.stars.star3_hits_per_burst, 5);
    assert!((cfg.stars.star3_burst_damage_multiplier - 1.75).abs() < 1e-9);
}

#[test]
fn bonk_reach_defaults_match_config_and_preserve_legacy_overrides() {
    let empty = GameConfig::parse(b"{}").unwrap();
    let shipped = GameConfig::parse(include_bytes!("../game_config.example.json")).unwrap();
    for key in ["range_px", "back_range_px", "ult_range_px", "ult_front_range_px", "ult_area_back_px", "ult_area_front_px"] {
        let path = ["bonkchoy", key];
        assert_eq!(empty.value(&path), shipped.values["bonkchoy"].get(key), "{key}");
    }
    let legacy = GameConfig::parse(br#"{"bonkchoy":{"range_px":107,"ult_range_px":45}}"#).unwrap();
    assert_eq!(legacy.int(&["bonkchoy", "range_px"], 0, 1, 800), 107);
    assert_eq!(legacy.int(&["bonkchoy", "ult_range_px"], 0, 1, 800), 45);
    assert_eq!(legacy.int(&["bonkchoy", "ult_front_range_px"], 0, 1, 800), 116);
    let close = GameConfig::parse(br#"{"bonkchoy":{"ult_front_range_px":56}}"#).unwrap();
    assert_eq!(close.int(&["bonkchoy", "ult_front_range_px"], 0, 1, 800), 56);
}

#[test]
fn min_bend_remaining_defaults_to_six_seconds_and_clamps() {
    assert_eq!(
        GameConfig::parse(b"{}").unwrap().min_bend_remaining_ms(),
        6000
    );
    let cfg = GameConfig::parse(br#"{"boss_zomboss":{"minBendRemainingSecAfterInterrupt":9.25}}"#)
        .unwrap();
    assert_eq!(cfg.min_bend_remaining_ms(), 9250);
    for (raw, expected) in [("-3", 0), ("99", 20000), ("null", 6000), ("\"7\"", 6000)] {
        let bytes = format!(r#"{{"boss_zomboss":{{"minBendRemainingSecAfterInterrupt":{raw}}}}}"#);
        assert_eq!(
            GameConfig::parse(bytes.as_bytes())
                .unwrap()
                .min_bend_remaining_ms(),
            expected,
            "{raw}"
        );
    }
}

#[test]
fn bend_only_duration_and_phase3_interrupt_defaults_and_bounds() {
    let empty = GameConfig::parse(b"{}").unwrap();
    assert_eq!(empty.bend_only_duration_ms(), 10000);
    assert!(!empty.allow_element_interrupt_in_phase3());

    let shipped = GameConfig::parse(include_bytes!("../game_config.json")).unwrap();
    let example = GameConfig::parse(include_bytes!("../game_config.example.json")).unwrap();
    for cfg in [&shipped, &example] {
        assert_eq!(cfg.bend_only_duration_ms(), 10000);
        assert!(!cfg.allow_element_interrupt_in_phase3());
        assert_eq!(cfg.min_bend_remaining_ms(), 6000);
    }

    let custom = GameConfig::parse(
        br#"{"boss_zomboss":{"bendOnlyDurationSec":12.5,"allowElementInterruptInPhase3":true}}"#,
    )
    .unwrap();
    assert_eq!(custom.bend_only_duration_ms(), 12500);
    assert!(custom.allow_element_interrupt_in_phase3());

    for (raw, expected) in [
        ("-3", 5000),
        ("0", 5000),
        ("4.9", 5000),
        ("5.0", 5000),
        ("20.0", 20000),
        ("20.1", 20000),
        ("99", 20000),
        ("null", 10000),
        ("\"10\"", 10000),
    ] {
        let bytes = format!(r#"{{"boss_zomboss":{{"bendOnlyDurationSec":{raw}}}}}"#);
        assert_eq!(
            GameConfig::parse(bytes.as_bytes())
                .unwrap()
                .bend_only_duration_ms(),
            expected,
            "{raw}"
        );
    }

    for (raw, expected) in [
        ("true", true),
        ("false", false),
        ("null", false),
        ("1", false),
        ("\"true\"", false),
    ] {
        let bytes = format!(r#"{{"boss_zomboss":{{"allowElementInterruptInPhase3":{raw}}}}}"#);
        assert_eq!(
            GameConfig::parse(bytes.as_bytes())
                .unwrap()
                .allow_element_interrupt_in_phase3(),
            expected,
            "{raw}"
        );
    }
}

#[test]
fn boss_multipliers_default_and_clamp_independently() {
    let empty = GameConfig::parse(b"{}").unwrap();
    assert_eq!(empty.boss_element_buildup_multiplier(), 0.05);
    assert_eq!(empty.boss_element_interrupt_buildup_multiplier(), 0.5);

    let shipped = GameConfig::parse(include_bytes!("../game_config.json")).unwrap();
    assert_eq!(shipped.values["zombie_mechanics"]["iron_door"]["fire_damage"], 40);
    assert_eq!(shipped.boss_element_buildup_multiplier(), 0.05);
    assert_eq!(shipped.boss_element_interrupt_buildup_multiplier(), 0.5);
    let example = GameConfig::parse(include_bytes!("../game_config.example.json")).unwrap();
    assert_eq!(example.boss_element_buildup_multiplier(), 0.05);
    assert_eq!(example.boss_element_interrupt_buildup_multiplier(), 0.5);
    assert_eq!(
        include_bytes!("../game_config.json").as_slice(),
        include_bytes!("../game_config.example.json").as_slice()
    );

    for (raw, slot, interrupt) in [
        ("-1", 0.0, 0.0),
        ("3", 1.0, 2.0),
        ("0", 0.0, 0.0),
        ("null", 0.05, 0.5),
    ] {
        let bytes = format!(
            r#"{{"boss_zomboss":{{"elementBuildupMultiplier":{raw},"elementInterruptBuildupMultiplier":{raw}}}}}"#
        );
        let cfg = GameConfig::parse(bytes.as_bytes()).unwrap();
        assert_eq!(cfg.boss_element_buildup_multiplier(), slot, "slot {raw}");
        assert_eq!(
            cfg.boss_element_interrupt_buildup_multiplier(),
            interrupt,
            "interrupt {raw}"
        );
    }

    // Backward compatibility: only the slot multiplier present, interrupt falls back.
    let legacy =
        GameConfig::parse(br#"{"boss_zomboss":{"elementBuildupMultiplier":0.05}}"#).unwrap();
    assert_eq!(legacy.boss_element_buildup_multiplier(), 0.05);
    assert_eq!(legacy.boss_element_interrupt_buildup_multiplier(), 0.5);
}

#[test]
fn sun_crit_defaults_preserve_legacy_overrides() {
    let config = GameConfig::parse(br#"{"sun_crit":{"chargePercent":25}}"#).unwrap();
    for (key, expected) in [
        ("baseChargePercent", 10), ("chargePercent", 25),
        ("primalRewardMinUnits", 1), ("primalRewardMaxUnits", 1),
    ] {
        assert_eq!(config.int(&["sun_crit", key], -1, 0, 100), expected);
    }
}

#[test]
fn family_pea_barrage_config_matches_expected_values() {
    let shipped = GameConfig::parse(include_bytes!("../game_config.json")).unwrap();
    let example = GameConfig::parse(include_bytes!("../game_config.example.json")).unwrap();
    for config in [&shipped, &example] {
        let barrage = &config.values["perks"]["family-pea-barrage"];
        assert_eq!(barrage["enabled"], true);
        assert_eq!(barrage["weight"], 1);
        assert_eq!(barrage["damagePercent"], 40);
        assert_eq!(barrage["critRatePercent"], 35);
        assert_eq!(barrage["pierceCount"], 3);
        assert_eq!(barrage["shockwaveRadiusPx"], 115);
        assert_eq!(barrage["secondHitPercent"], 60);
        assert_eq!(barrage["laterHitPercent"], 40);
        assert_eq!(barrage["shockwaveElementRatio"], 0.5);
        assert_eq!(config.values["perks"]["family-mushroom-spore-burst"]["critRatePercent"], 25);
    }
}

#[test]
fn waterway_tracks_config_matches_single_track_and_locked_lilypad() {
    let shipped = GameConfig::parse(include_bytes!("../game_config.json")).unwrap();
    let example = GameConfig::parse(include_bytes!("../game_config.example.json")).unwrap();
    for config in [&shipped, &example] {
        let mutator = &config.values["stage_mutators"]["waterway_tracks"];
        assert_eq!(mutator["enabled"], true);
        assert_eq!(mutator["weight"], 100.0);
        assert_eq!(mutator["trackCol"], 4);
        assert_eq!(mutator["lockLilyPadSlot4"], true);
    }
    let empty = GameConfig::parse(b"{}").unwrap();
    assert_eq!(empty.int(&["stage_mutators", "waterway_tracks", "trackCol"], 4, 0, 8), 4);
    assert!(empty.boolean(&["stage_mutators", "waterway_tracks", "lockLilyPadSlot4"], true));
}

#[test]
fn multiplayer_body_hp_and_sunflower_trophy_config_defaults_and_bounds() {
    let shipped = GameConfig::parse(include_bytes!("../game_config.json")).unwrap();
    let example = GameConfig::parse(include_bytes!("../game_config.example.json")).unwrap();
    for cfg in [&shipped, &example] {
        assert_eq!(cfg.multiplayer_body_health_bonus_per_extra_seat(), 0.05);
        let sf = cfg.sunflower_trophy_bonus();
        assert!(sf.enabled);
        assert_eq!(sf.silver_self_percent, 3);
        assert_eq!(sf.silver_teammate_percent, 1);
        assert_eq!(sf.gold_self_percent, 5);
        assert_eq!(sf.gold_teammate_percent, 2);
    }

    let empty = GameConfig::parse(b"{}").unwrap();
    assert_eq!(empty.multiplayer_body_health_bonus_per_extra_seat(), 0.05);
    let sf_default = empty.sunflower_trophy_bonus();
    assert!(sf_default.enabled);
    assert_eq!(sf_default.silver_self_percent, 3);
    assert_eq!(sf_default.silver_teammate_percent, 1);
    assert_eq!(sf_default.gold_self_percent, 5);
    assert_eq!(sf_default.gold_teammate_percent, 2);

    let clamped = GameConfig::parse(
        br#"{
            "waves": { "multiplayerBodyHealthBonusPerExtraSeat": 2.5 },
            "sunflower_trophy_bonus": {
                "enabled": false,
                "silver": { "selfPercent": -5, "teammatePercent": 200 },
                "gold": { "selfPercent": 150, "teammatePercent": 0 }
            }
        }"#,
    )
    .unwrap();
    assert_eq!(clamped.multiplayer_body_health_bonus_per_extra_seat(), 1.0);
    let sf_clamped = clamped.sunflower_trophy_bonus();
    assert!(!sf_clamped.enabled);
    // Out-of-range percentages (outside 0..=100) fall back to defaults per GameConfig::int
    assert_eq!(sf_clamped.silver_self_percent, 3);
    assert_eq!(sf_clamped.silver_teammate_percent, 1);
    assert_eq!(sf_clamped.gold_self_percent, 5);
    assert_eq!(sf_clamped.gold_teammate_percent, 0);

    let negative = GameConfig::parse(
        br#"{ "waves": { "multiplayerBodyHealthBonusPerExtraSeat": -0.25 } }"#,
    )
    .unwrap();
    assert_eq!(negative.multiplayer_body_health_bonus_per_extra_seat(), 0.0);
}

#[test]
fn jack_in_the_box_config_matches_shipped_and_example() {
    let shipped = GameConfig::parse(include_bytes!("../game_config.json")).unwrap();
    let example = GameConfig::parse(include_bytes!("../game_config.example.json")).unwrap();
    for cfg in [&shipped, &example] {
        let mechanics = &cfg.values["zombie_mechanics"];
        assert_eq!(mechanics["jack_countdown_ticks"], 110);
        assert_eq!(mechanics["jack_rush_speed_multiplier"], 1.65);
        assert_eq!(mechanics["jack_forced_health_percent"], 30);
        assert_eq!(mechanics["jack_risk_start_tiles"], 2);
        assert_eq!(mechanics["jack_risk_check_ticks"], 25);
        assert_eq!(mechanics["jack_risk_start_bp"], 100);
        assert_eq!(mechanics["jack_risk_step_bp"], 100);
        assert_eq!(mechanics["jack_risk_max_bp"], 3500);
    }
}

#[test]
fn boss_puppeteer_config_matches_shipped_example_and_bounds() {
    let raw_shipped = include_bytes!("../game_config.json");
    let raw_example = include_bytes!("../game_config.example.json");
    assert_eq!(raw_shipped.as_slice(), raw_example.as_slice());

    let empty = GameConfig::parse(b"{}").unwrap();
    let shipped = GameConfig::parse(raw_shipped).unwrap();
    let defaults = PuppeteerConfig::default();
    assert_eq!(empty.boss_puppeteer(), defaults);
    assert_eq!(shipped.boss_puppeteer(), defaults);
    for key in [
        "enabled",
        "bossHp",
        "puppetHp",
        "visitDurationTicks",
        "exposedWindowTicks",
        "summonIntervalTicks",
    ] {
        assert_eq!(
            empty.value(&["boss_puppeteer", key]),
            shipped.values["boss_puppeteer"].get(key),
            "{key}"
        );
    }

    let custom = GameConfig::parse(
        br#"{
            "boss_puppeteer": {
                "enabled": true,
                "bossHp": 20000,
                "puppetHp": 4000,
                "visitDurationTicks": 2500,
                "exposedWindowTicks": 600,
                "summonIntervalTicks": 500
            }
        }"#,
    )
    .unwrap();
    assert_eq!(
        custom.boss_puppeteer(),
        PuppeteerConfig {
            enabled: true,
            boss_hp: 20_000,
            puppet_hp: 4_000,
            visit_duration_ticks: 2_500,
            exposed_window_ticks: 600,
            summon_interval_ticks: 500,
        }
    );

    let out_of_range = GameConfig::parse(
        br#"{
            "boss_puppeteer": {
                "enabled": true,
                "bossHp": 999,
                "puppetHp": 200000,
                "visitDurationTicks": 100,
                "exposedWindowTicks": 9999,
                "summonIntervalTicks": 0
            }
        }"#,
    )
    .unwrap();
    let parsed = out_of_range.boss_puppeteer();
    assert!(parsed.enabled);
    assert_eq!(parsed.boss_hp, defaults.boss_hp);
    assert_eq!(parsed.puppet_hp, defaults.puppet_hp);
    assert_eq!(parsed.visit_duration_ticks, defaults.visit_duration_ticks);
    assert_eq!(parsed.exposed_window_ticks, defaults.exposed_window_ticks);
    assert_eq!(parsed.summon_interval_ticks, defaults.summon_interval_ticks);
}

#[test]
fn solar_sage_economy_limits() {
    use serde_json::json;
    let parse = |entry| GameConfig::parse(json!({"solar_sage": entry}).to_string().as_bytes());
    assert!(parse(json!({})).is_ok());
    for cap in [0, 125, 150, 175] {
        let cfg = parse(json!({"maxLifetimeSunCap": cap, "sunPerPrimaryPurify": 150})).unwrap();
        assert_eq!(cfg.int(&["solar_sage", "maxLifetimeSunCap"], -1, 0, 175), cap);
        assert_eq!(cfg.int(&["solar_sage", "sunPerPrimaryPurify"], -1, 0, 150), 150);
    }
    for cap in [json!(-1), json!(176), json!(200), json!(1.5), json!(null), json!("175")] {
        assert!(parse(json!({"maxLifetimeSunCap": cap})).is_err());
    }
    let err = parse(json!({"scoreModeDirectSunEnabled": true})).err().unwrap();
    assert!(err.to_string().contains("scoreModeDirectSunEnabled"));
    assert!(parse(json!({"scoreModeDirectSunEnabled": 1})).is_err());
}

#[test]
fn solar_sage_defaults_and_progress() {
    let empty = GameConfig::parse(b"{}").unwrap();
    let shipped = GameConfig::parse(include_bytes!("../game_config.json")).unwrap();
    assert_eq!(empty.value(&["solar_sage"]), shipped.values.get("solar_sage"));
    for cfg in [empty, shipped] {
        assert_eq!(cfg.int(&["solar_sage", "maxLifetimeSunCap"], -1, 0, 999), 175);
        assert_eq!(cfg.int(&["solar_sage", "stars", "star3PlantfoodMaxTargets"], -1, 0, 9), 3);
        assert_eq!(cfg.int(&["solar_sage", "sunCost"], -1, 0, 9999), 75);
        assert_eq!(cfg.int(&["solar_sage", "draft_weight"], -1, 0, 10000), 100);
        assert_eq!(cfg.value(&["solar_sage", "scoreModeDirectSunEnabled"]), Some(&Value::Bool(false)));
        for (rank, n) in [80, 320, 1200].into_iter().enumerate() {
            assert_eq!(cfg.int(&["solar_sage", "stars", "thresholds", &rank.to_string()], -1, 1, 100000), n);
        }
    }
}

#[test]
fn map_theme_gate_validation() {
    use serde_json::json;
    let entry = json!({
        "id":"ancient_egypt", "themeId":1, "baseMap":"day", "extSlot":32,
        "raceWeight":110, "scoreWeight":120, "raceMinStage":2,
        "raceAllowedDifficulties":[], "scoreAllowedStages":[]
    });
    let parse = |v: &Value| GameConfig::parse(json!({"mapThemes":[v]}).to_string().as_bytes());
    assert!(parse(&entry).is_ok());
    for (key, bad) in [
        ("raceMinStage", json!(0)), ("raceMaxStage", json!(1)),
        ("raceAllowedDifficulties", json!(["easy"])),
        ("raceAllowedDifficulties", json!(["hard", "hard"])),
        ("scoreAllowedStages", json!([0])), ("scoreAllowedStages", json!([5])),
        ("scoreAllowedStages", json!([3, 3])), ("raceWeight", json!(-1)),
        ("scoreWeight", json!(-1)), ("raceMaxPerRun", json!(-1)),
        ("scoreAllowedStages", Value::Null),
    ] {
        let mut invalid = entry.clone();
        invalid[key] = bad;
        assert!(parse(&invalid).is_err(), "{key} accepted {}", invalid[key]);
    }
}

#[test]
fn map_themes_config_matches_shipped_example_and_validation() {
    let raw_shipped = include_bytes!("../game_config.json");
    let raw_example = include_bytes!("../game_config.example.json");
    assert_eq!(raw_shipped.as_slice(), raw_example.as_slice());

    let shipped = GameConfig::parse(raw_shipped).unwrap();
    let themes = shipped.map_themes();
    assert_eq!(themes.len(), 2);
    assert_eq!(themes[0].id, "ancient_egypt");
    assert_eq!(themes[0].theme_id, 1);
    assert_eq!(themes[0].base_map, crate::stage::StageMap::Day);
    assert_eq!(themes[0].ext_slot, 32);
    assert_eq!(themes[0].race_weight, 110);
    assert_eq!(themes[0].score_weight, 120);
    assert_eq!(themes[1].id, "dark_ages");
    assert_eq!(themes[1].theme_id, 2);
    assert_eq!(themes[1].base_map, crate::stage::StageMap::Night);
    assert_eq!(themes[1].ext_slot, 33);
    assert_eq!(themes[1].race_weight, 0);
    assert_eq!(themes[1].score_weight, 0);

    // Omitting mapThemes is valid (defaults to empty).
    let empty = GameConfig::parse(b"{}").unwrap();
    assert!(empty.map_themes().is_empty());

    // Zero weight is valid (hot-disable).
    let disabled = GameConfig::parse(
        br#"{ "mapThemes": [{ "id": "ancient_egypt", "themeId": 1, "baseMap": "day", "extSlot": 32, "raceWeight": 0, "scoreWeight": 0 }] }"#,
    )
    .unwrap();
    assert_eq!(disabled.map_themes()[0].race_weight, 0);
    let legacy = &disabled.map_themes()[0].gates;
    assert_eq!(legacy.race_min_stage, 1);
    assert_eq!(legacy.race_max_stage, None);
    assert_eq!(legacy.race_allowed_difficulties, None);
    assert_eq!(legacy.race_max_per_run, 1);
    assert_eq!(legacy.score_allowed_stages, [1, 2, 3, 4]);
    assert_eq!(themes[0].gates.race_min_stage, 2);
    assert_eq!(themes[0].gates.race_max_stage, None);
    assert_eq!(themes[0].gates.race_max_per_run, 1);
    assert_eq!(themes[0].gates.race_allowed_difficulties.as_ref().unwrap(), &["hard", "extreme"]);
    assert_eq!(themes[0].gates.score_allowed_stages, [2, 3]);
    assert_eq!(themes[1].gates, MapThemeGates {
        score_allowed_stages: vec![1, 2, 3],
        ..Default::default()
    });

    // Invalid themeId == 0
    assert!(GameConfig::parse(
        br#"{ "mapThemes": [{ "id": "bad", "themeId": 0, "baseMap": "day", "extSlot": 32, "raceWeight": 10, "scoreWeight": 10 }] }"#,
    )
    .is_err());

    // Duplicate themeId
    assert!(GameConfig::parse(
        br#"{ "mapThemes": [
            { "id": "a", "themeId": 1, "baseMap": "day", "extSlot": 32, "raceWeight": 10, "scoreWeight": 10 },
            { "id": "b", "themeId": 1, "baseMap": "night", "extSlot": 33, "raceWeight": 10, "scoreWeight": 10 }
        ] }"#,
    )
    .is_err());

    // Invalid baseMap ("pool")
    assert!(GameConfig::parse(
        br#"{ "mapThemes": [{ "id": "bad", "themeId": 1, "baseMap": "pool", "extSlot": 32, "raceWeight": 10, "scoreWeight": 10 }] }"#,
    )
    .is_err());

    // Invalid extSlot (31 and 64)
    assert!(GameConfig::parse(
        br#"{ "mapThemes": [{ "id": "bad", "themeId": 1, "baseMap": "day", "extSlot": 31, "raceWeight": 10, "scoreWeight": 10 }] }"#,
    )
    .is_err());
    assert!(GameConfig::parse(
        br#"{ "mapThemes": [{ "id": "bad", "themeId": 1, "baseMap": "day", "extSlot": 64, "raceWeight": 10, "scoreWeight": 10 }] }"#,
    )
    .is_err());

    // Negative weight
    assert!(GameConfig::parse(
        br#"{ "mapThemes": [{ "id": "bad", "themeId": 1, "baseMap": "day", "extSlot": 32, "raceWeight": -1, "scoreWeight": 10 }] }"#,
    )
    .is_err());
}

#[test]
fn map_mechanics_parses_defaults_and_rejects_invalid_values() {
    let empty = GameConfig::parse(b"{}").unwrap();
    assert!((empty.ancient_egypt_explorer_weight_multiplier() - 1.5).abs() < 1e-6);

    let full = GameConfig::parse(include_bytes!("../game_config.json")).unwrap();
    assert!((full.ancient_egypt_explorer_weight_multiplier() - 1.5).abs() < 1e-6);

    let custom = GameConfig::parse(br#"{
        "map_mechanics": {
            "ancient_egypt": {
                "explorerWeightMultiplier": 2.25,
                "highOccupancyMutatorScale": 0.5,
                "gravestones": { "minCol": 4, "maxCol": 8 }
            }
        }
    }"#).unwrap();
    assert!((custom.ancient_egypt_explorer_weight_multiplier() - 2.25).abs() < 1e-6);

    assert!(GameConfig::parse(br#"{ "map_mechanics": { "ancient_egypt": { "explorerWeightMultiplier": 0.0 } } }"#).is_err());
    assert!(GameConfig::parse(br#"{ "map_mechanics": { "ancient_egypt": { "highOccupancyMutatorScale": 1.5 } } }"#).is_err());
    assert!(GameConfig::parse(br#"{ "map_mechanics": { "ancient_egypt": { "gravestones": { "minCol": 7, "maxCol": 5 } } } }"#).is_err());
    assert!(GameConfig::parse(br#"{ "map_mechanics": { "ancient_egypt": { "gravestones": { "race": { "fast": { "hp": 0 } } } } } }"#).is_err());
    assert!(GameConfig::parse(br#"{ "map_mechanics": { "ancient_egypt": { "gravestones": { "score": { "p1": { "waveChancePercent": 101 } } } } } }"#).is_err());
}

#[test]
fn meteor_shower_config_matches_shipped_and_example() {
    let shipped_bytes = include_bytes!("../game_config.json");
    let example_bytes = include_bytes!("../game_config.example.json");
    assert_eq!(shipped_bytes.as_slice(), example_bytes.as_slice());

    let shipped = GameConfig::parse(shipped_bytes).unwrap();
    let example = GameConfig::parse(example_bytes).unwrap();
    for config in [&shipped, &example] {
        let node = &config.values["perks"]["family-lobber-meteor-rain"];
        assert!(node.get("critRatePercent").is_none());
        assert_eq!(node["enabled"], true);
        assert_eq!(node["weight"], 1);
        assert_eq!(node["attackSpeedBonusPercent"], 50);
        assert_eq!(node["barrageEveryNAttacks"], 3);
        assert_eq!(node["extraLobPerAttackSpeedPercent"], 50);
        assert_eq!(node["barrageDamagePercent"], 75);
        assert_eq!(node["barrageControlAndElementPercent"], 50);
        assert_eq!(node["barrageStaggerTicks"], 8);
        assert_eq!(node["barrageMinStaggerTicks"], 3);
        assert_eq!(node["meteorBaseChancePercent"], 20);
        assert_eq!(node["meteorBaseChanceStepPer50SpeedPercent"], 5);
        assert_eq!(node["meteorMissBonusPercent"], 20);
        assert_eq!(node["meteorDropCount"], 2);
        assert_eq!(node["meteorDamagePercent"], 30);
        assert_eq!(node["meteorControlAndElementPercent"], 50);
        assert_eq!(node["highLoadMergePoolRatio"], 0.55);
        assert_eq!(node["highLoadDirectSettlePoolRatio"], 0.75);
        assert_eq!(node["highLoadMergeMaxProjectiles"], 200);
        assert_eq!(node["highLoadDirectSettleMaxProjectiles"], 400);
        assert_eq!(config.meteor_shower(), MeteorShowerConfig::default());
    }
}

#[test]
fn meteor_shower_config_defaults_legacy_and_alias_compat() {
    let empty = GameConfig::parse(b"{}").unwrap();
    assert_eq!(empty.meteor_shower(), MeteorShowerConfig::default());

    let legacy = GameConfig::parse(
        br#"{"perks":{"family-lobber-meteor-rain":{"enabled":true,"weight":2,"damagePercent":35,"critRatePercent":25}}}"#,
    )
    .unwrap();
    let legacy_cfg = legacy.meteor_shower();
    assert!(legacy_cfg.enabled);
    assert_eq!(legacy_cfg.weight, 2);
    assert_eq!(legacy_cfg.meteor_damage_percent, 35);
    assert_eq!(legacy_cfg.attack_speed_bonus_percent, 50);
    assert_eq!(legacy_cfg.barrage_damage_percent, 75);

    let alias = GameConfig::parse(
        br#"{"meteorShower":{"enabled":false,"weight":3,"attackSpeedBonusPercent":60,"barrageEveryNAttacks":4,"extraLobPerAttackSpeedPercent":40,"barrageDamagePercent":80,"barrageControlAndElementPercent":45,"barrageStaggerTicks":6,"barrageMinStaggerTicks":10,"meteorBaseChancePercent":25,"meteorBaseChanceStepPer50SpeedPercent":10,"meteorMissBonusPercent":15,"meteorDropCount":3,"meteorDamagePercent":40,"meteorControlAndElementPercent":60,"highLoadMergePoolRatio":0.65,"highLoadDirectSettlePoolRatio":0.40}}"#,
    )
    .unwrap();
    let alias_cfg = alias.meteor_shower();
    assert!(!alias_cfg.enabled);
    assert_eq!(alias_cfg.weight, 3);
    assert_eq!(alias_cfg.attack_speed_bonus_percent, 60);
    assert_eq!(alias_cfg.barrage_every_n_attacks, 4);
    assert_eq!(alias_cfg.extra_lob_per_attack_speed_percent, 40);
    assert_eq!(alias_cfg.barrage_damage_percent, 80);
    assert_eq!(alias_cfg.barrage_control_and_element_percent, 45);
    assert_eq!(alias_cfg.barrage_stagger_ticks, 6);
    assert_eq!(alias_cfg.barrage_min_stagger_ticks, 6);
    assert_eq!(alias_cfg.meteor_base_chance_percent, 25);
    assert_eq!(alias_cfg.meteor_base_chance_step_per_50_speed_percent, 10);
    assert_eq!(alias_cfg.meteor_miss_bonus_percent, 15);
    assert_eq!(alias_cfg.meteor_drop_count, 3);
    assert_eq!(alias_cfg.meteor_damage_percent, 40);
    assert_eq!(alias_cfg.meteor_control_and_element_percent, 60);
    assert!((alias_cfg.high_load_merge_pool_ratio - 0.65).abs() < 1e-9);
    assert!((alias_cfg.high_load_direct_settle_pool_ratio - 0.65).abs() < 1e-9);
    assert_eq!(alias_cfg.high_load_merge_max_projectiles, 200);
    assert_eq!(alias_cfg.high_load_direct_settle_max_projectiles, 400);
}

#[test]
fn meteor_shower_config_out_of_range_fallback_and_max_projectiles() {
    // 1. Out-of-range primary without alias falls back to default (0.55), not clamp.
    let oob_no_alias = GameConfig::parse(
        br#"{"perks":{"family-lobber-meteor-rain":{"highLoadMergePoolRatio":2.0}}}"#,
    )
    .unwrap();
    let c1 = oob_no_alias.meteor_shower();
    assert!((c1.high_load_merge_pool_ratio - 0.55).abs() < 1e-9);
    assert!((c1.high_load_direct_settle_pool_ratio - 0.75).abs() < 1e-9);

    // 2. Out-of-range primary with valid alias falls back to alias (0.60).
    let oob_with_alias = GameConfig::parse(
        br#"{"perks":{"family-lobber-meteor-rain":{"highLoadMergePoolRatio":2.0}},"meteorShower":{"highLoadMergePoolRatio":0.60}}"#,
    )
    .unwrap();
    let c2 = oob_with_alias.meteor_shower();
    assert!((c2.high_load_merge_pool_ratio - 0.60).abs() < 1e-9);
    assert!((c2.high_load_direct_settle_pool_ratio - 0.75).abs() < 1e-9);

    // 3. Valid merge (0.65) + out-of-range directSettle (0.01) => directSettle falls back to default 0.75.
    let oob_direct = GameConfig::parse(
        br#"{"perks":{"family-lobber-meteor-rain":{"highLoadMergePoolRatio":0.65,"highLoadDirectSettlePoolRatio":0.01}}}"#,
    )
    .unwrap();
    let c3 = oob_direct.meteor_shower();
    assert!((c3.high_load_merge_pool_ratio - 0.65).abs() < 1e-9);
    assert!((c3.high_load_direct_settle_pool_ratio - 0.75).abs() < 1e-9);

    // 4. Both valid but inverted (0.80 / 0.60) => directSettle raised to max(0.60, 0.80) = 0.80.
    let inverted = GameConfig::parse(
        br#"{"perks":{"family-lobber-meteor-rain":{"highLoadMergePoolRatio":0.80,"highLoadDirectSettlePoolRatio":0.60}}}"#,
    )
    .unwrap();
    let c4 = inverted.meteor_shower();
    assert!((c4.high_load_merge_pool_ratio - 0.80).abs() < 1e-9);
    assert!((c4.high_load_direct_settle_pool_ratio - 0.80).abs() < 1e-9);

    // 5. Absolute projectile caps: defaults, out-of-range fallback, alias fallback, and inversion guard.
    let cap_oob = GameConfig::parse(
        br#"{"perks":{"family-lobber-meteor-rain":{"highLoadMergeMaxProjectiles":0,"highLoadDirectSettleMaxProjectiles":5000}}}"#,
    )
    .unwrap();
    assert_eq!(cap_oob.meteor_shower().high_load_merge_max_projectiles, 200);
    assert_eq!(cap_oob.meteor_shower().high_load_direct_settle_max_projectiles, 400);

    let cap_alias = GameConfig::parse(
        br#"{"perks":{"family-lobber-meteor-rain":{"highLoadMergeMaxProjectiles":9999}},"meteorShower":{"highLoadMergeMaxProjectiles":180,"highLoadDirectSettleMaxProjectiles":360}}"#,
    )
    .unwrap();
    assert_eq!(cap_alias.meteor_shower().high_load_merge_max_projectiles, 180);
    assert_eq!(cap_alias.meteor_shower().high_load_direct_settle_max_projectiles, 360);

    let cap_inverted = GameConfig::parse(
        br#"{"perks":{"family-lobber-meteor-rain":{"highLoadMergeMaxProjectiles":300,"highLoadDirectSettleMaxProjectiles":150}}}"#,
    )
    .unwrap();
    assert_eq!(cap_inverted.meteor_shower().high_load_merge_max_projectiles, 300);
    assert_eq!(cap_inverted.meteor_shower().high_load_direct_settle_max_projectiles, 300);

    // 6. FFI parity check against pvz_game_config_number.
    #[cfg(feature = "online-client")]
    {
        let read_ffi = |cfg: &GameConfig, key: &str, default: f64, min: f64, max: f64, kind: u8| -> f64 {
            let alias_path = format!("meteorShower.{key}");
            let primary_path = format!("perks.family-lobber-meteor-rain.{key}");
            unsafe {
                let alias_val = client_api::pvz_game_config_number(
                    cfg as *const GameConfig,
                    alias_path.as_ptr(),
                    alias_path.len(),
                    default,
                    min,
                    max,
                    kind,
                );
                client_api::pvz_game_config_number(
                    cfg as *const GameConfig,
                    primary_path.as_ptr(),
                    primary_path.len(),
                    alias_val,
                    min,
                    max,
                    kind,
                )
            }
        };
        for cfg in [&oob_no_alias, &oob_with_alias, &oob_direct, &inverted, &cap_oob, &cap_alias, &cap_inverted] {
            let m = cfg.meteor_shower();
            let ffi_merge = read_ffi(cfg, "highLoadMergePoolRatio", 0.55, 0.05, 1.0, 1);
            let ffi_direct = read_ffi(cfg, "highLoadDirectSettlePoolRatio", 0.75, 0.05, 1.0, 1).max(ffi_merge);
            let ffi_cap_merge = read_ffi(cfg, "highLoadMergeMaxProjectiles", 200.0, 1.0, 4096.0, 0) as i32;
            let ffi_cap_direct = (read_ffi(cfg, "highLoadDirectSettleMaxProjectiles", 400.0, 1.0, 4096.0, 0) as i32).max(ffi_cap_merge);
            assert!((m.high_load_merge_pool_ratio - ffi_merge).abs() < 1e-9);
            assert!((m.high_load_direct_settle_pool_ratio - ffi_direct).abs() < 1e-9);
            assert_eq!(m.high_load_merge_max_projectiles, ffi_cap_merge);
            assert_eq!(m.high_load_direct_settle_max_projectiles, ffi_cap_direct);
        }
    }
}

#[test]
fn zombie_cc_immunity_defaults_match_shipped_and_fallback_matches_ffi() {
    let raw_shipped = include_bytes!("../game_config.json");
    let raw_example = include_bytes!("../game_config.example.json");
    assert_eq!(raw_shipped.as_slice(), raw_example.as_slice());

    let empty = GameConfig::parse(b"{}").unwrap();
    let shipped = GameConfig::parse(raw_shipped).unwrap();
    let example = GameConfig::parse(raw_example).unwrap();
    let defaults = ZombieCcImmunityConfig::default();
    assert_eq!(empty.zombie_cc_immunity(), defaults);
    assert_eq!(shipped.zombie_cc_immunity(), defaults);
    assert_eq!(example.zombie_cc_immunity(), defaults);
    for key in [
        "enabled",
        "normalTriggerSec",
        "normalDurationSec",
        "eliteTriggerSec",
        "eliteDurationSec",
        "decayDelaySec",
        "decayRatePerSec",
        "warningThresholdRatio",
        "immunePopupCooldownSec",
    ] {
        assert_eq!(
            empty.value(&["zombie_cc_immunity", key]),
            shipped.values["zombie_cc_immunity"].get(key),
            "{key}"
        );
    }

    let partial = GameConfig::parse(
        br#"{ "zombie_cc_immunity": { "normalTriggerSec": 6.5, "eliteDurationSec": 11.0 } }"#,
    )
    .unwrap();
    let p = partial.zombie_cc_immunity();
    assert!(p.enabled);
    assert!((p.normal_trigger_sec - 6.5).abs() < 1e-9);
    assert!((p.normal_duration_sec - 6.0).abs() < 1e-9);
    assert!((p.elite_duration_sec - 11.0).abs() < 1e-9);
    assert!((p.decay_delay_sec - 2.0).abs() < 1e-9);

    let boundary = GameConfig::parse(
        br#"{ "zombie_cc_immunity": {
            "enabled": true,
            "normalTriggerSec": 0.1,
            "normalDurationSec": 60.0,
            "eliteTriggerSec": 60.0,
            "eliteDurationSec": 0.1,
            "decayDelaySec": 0.0,
            "decayRatePerSec": 30.0,
            "warningThresholdRatio": 1.0,
            "immunePopupCooldownSec": 10.0
        } }"#,
    )
    .unwrap();
    let b = boundary.zombie_cc_immunity();
    assert!(b.enabled);
    assert!((b.normal_trigger_sec - 0.1).abs() < 1e-9);
    assert!((b.normal_duration_sec - 60.0).abs() < 1e-9);
    assert!((b.elite_trigger_sec - 60.0).abs() < 1e-9);
    assert!((b.elite_duration_sec - 0.1).abs() < 1e-9);
    assert!((b.decay_delay_sec - 0.0).abs() < 1e-9);
    assert!((b.decay_rate_per_sec - 30.0).abs() < 1e-9);
    assert!((b.warning_threshold_ratio - 1.0).abs() < 1e-9);
    assert!((b.immune_popup_cooldown_sec - 10.0).abs() < 1e-9);

    // Out-of-range and invalid values fall back to defaults (matching pvz_game_config_number).
    let out_of_range = GameConfig::parse(
        br#"{ "zombie_cc_immunity": {
            "enabled": false,
            "normalTriggerSec": 0.0,
            "normalDurationSec": 999.0,
            "eliteTriggerSec": "bad",
            "eliteDurationSec": -2.0,
            "decayDelaySec": 31.0,
            "decayRatePerSec": -1.0,
            "warningThresholdRatio": 1.5,
            "immunePopupCooldownSec": -1.0
        } }"#,
    )
    .unwrap();
    let e = out_of_range.zombie_cc_immunity();
    assert!(!e.enabled);
    assert!((e.normal_trigger_sec - defaults.normal_trigger_sec).abs() < 1e-9);
    assert!((e.normal_duration_sec - defaults.normal_duration_sec).abs() < 1e-9);
    assert!((e.elite_trigger_sec - defaults.elite_trigger_sec).abs() < 1e-9);
    assert!((e.elite_duration_sec - defaults.elite_duration_sec).abs() < 1e-9);
    assert!((e.decay_delay_sec - defaults.decay_delay_sec).abs() < 1e-9);
    assert!((e.decay_rate_per_sec - defaults.decay_rate_per_sec).abs() < 1e-9);
    assert!((e.warning_threshold_ratio - defaults.warning_threshold_ratio).abs() < 1e-9);
    assert!((e.immune_popup_cooldown_sec - defaults.immune_popup_cooldown_sec).abs() < 1e-9);

    #[cfg(feature = "online-client")]
    {
        let assert_ffi_matches = |cfg: &GameConfig, label: &str| {
            let rust = cfg.zombie_cc_immunity();
            let ffi_flag = |path: &str, default: bool| -> bool {
                let raw = unsafe {
                    client_api::pvz_game_config_number(
                        cfg as *const GameConfig,
                        path.as_ptr(),
                        path.len(),
                        if default { 1.0 } else { 0.0 },
                        0.0,
                        1.0,
                        2,
                    )
                };
                raw != 0.0
            };
            let ffi_num = |path: &str, default: f64, min: f64, max: f64| -> f64 {
                unsafe {
                    client_api::pvz_game_config_number(
                        cfg as *const GameConfig,
                        path.as_ptr(),
                        path.len(),
                        default,
                        min,
                        max,
                        1,
                    )
                }
            };
            assert_eq!(ffi_flag("zombie_cc_immunity.enabled", true), rust.enabled, "{label}.enabled");
            assert_eq!(ffi_num("zombie_cc_immunity.normalTriggerSec", 8.0, 0.1, 60.0), rust.normal_trigger_sec, "{label}.normalTriggerSec");
            assert_eq!(ffi_num("zombie_cc_immunity.normalDurationSec", 6.0, 0.1, 60.0), rust.normal_duration_sec, "{label}.normalDurationSec");
            assert_eq!(ffi_num("zombie_cc_immunity.eliteTriggerSec", 8.0, 0.1, 60.0), rust.elite_trigger_sec, "{label}.eliteTriggerSec");
            assert_eq!(ffi_num("zombie_cc_immunity.eliteDurationSec", 9.0, 0.1, 60.0), rust.elite_duration_sec, "{label}.eliteDurationSec");
            assert_eq!(ffi_num("zombie_cc_immunity.decayDelaySec", 2.0, 0.0, 30.0), rust.decay_delay_sec, "{label}.decayDelaySec");
            assert_eq!(ffi_num("zombie_cc_immunity.decayRatePerSec", 1.5, 0.0, 30.0), rust.decay_rate_per_sec, "{label}.decayRatePerSec");
            assert_eq!(ffi_num("zombie_cc_immunity.warningThresholdRatio", 0.70, 0.0, 1.0), rust.warning_threshold_ratio, "{label}.warningThresholdRatio");
            assert_eq!(ffi_num("zombie_cc_immunity.immunePopupCooldownSec", 0.90, 0.0, 10.0), rust.immune_popup_cooldown_sec, "{label}.immunePopupCooldownSec");
        };
        assert_ffi_matches(&empty, "empty");
        assert_ffi_matches(&shipped, "shipped");
        assert_ffi_matches(&partial, "partial");
        assert_ffi_matches(&boundary, "boundary");
        assert_ffi_matches(&out_of_range, "out_of_range");
    }
}

#[test]
fn tomb_raiser_config_defaults_and_bounds() {
    let raw_shipped = include_bytes!("../game_config.json");
    let raw_example = include_bytes!("../game_config.example.json");
    assert_eq!(raw_shipped.as_slice(), raw_example.as_slice());

    let empty = GameConfig::parse(b"{}").unwrap();
    let shipped = GameConfig::parse(raw_shipped).unwrap();
    for cfg in [&empty, &shipped] {
        assert_eq!(cfg.int(&["zombie_health", "36"], -1, 1, 100_000), 450);
        assert_eq!(cfg.int(&["zombie_mechanics", "tomb_raiser", "trigger_interval_tiles"], -1, 1, 9), 2);
        assert_eq!(cfg.int(&["zombie_mechanics", "tomb_raiser", "target_row_span"], -1, 0, 5), 1);
        assert_eq!(cfg.int(&["zombie_mechanics", "tomb_raiser", "tomb_health"], -1, 1, 100_000), 350);
    }
    assert_eq!(shipped.values["score_mode"]["zombieValueCosts"]["36"], 5);

    let out_of_range = GameConfig::parse(
        br#"{ "zombie_mechanics": { "tomb_raiser": { "trigger_interval_tiles": 0, "target_row_span": 9 } } }"#,
    )
    .unwrap();
    assert_eq!(out_of_range.int(&["zombie_mechanics", "tomb_raiser", "trigger_interval_tiles"], 2, 1, 9), 2);
    assert_eq!(out_of_range.int(&["zombie_mechanics", "tomb_raiser", "target_row_span"], 1, 0, 5), 1);
}

#[test]
fn solo_hex_warehouse_config_defaults_and_bounds() {
    let raw_shipped = include_bytes!("../game_config.json");
    let raw_example = include_bytes!("../game_config.example.json");
    assert_eq!(raw_shipped.as_slice(), raw_example.as_slice());

    let empty = GameConfig::parse(b"{}").unwrap();
    let shipped = GameConfig::parse(raw_shipped).unwrap();
    let defaults = SoloHexWarehouseConfig::default();
    assert_eq!(empty.solo_hex_warehouse(), defaults);
    assert_eq!(shipped.solo_hex_warehouse(), defaults);

    let partial = GameConfig::parse(
        br#"{ "solo_hex_warehouse": { "singleDrawCostUnits": 200, "pity": { "goldEvery": 8 }, "slots": { "unlockCostUnits": [600, 1800, 4000] } } }"#,
    )
    .unwrap();
    let p = partial.solo_hex_warehouse();
    assert_eq!(p.single_draw_cost_units, 200);
    assert_eq!(p.ten_draw_cost_units, 1350);
    assert_eq!(p.pity_gold_every, 8);
    assert_eq!(p.pity_prismatic_every, 30);
    assert_eq!(p.slot_unlock_cost_units, [600, 1800, 4000]);

    let invalid = GameConfig::parse(
        br#"{ "solo_hex_warehouse": { "singleDrawCostUnits": 0, "weights": { "silver": -5 }, "maxStackCharges": 9999 } }"#,
    )
    .unwrap();
    assert_eq!(invalid.solo_hex_warehouse(), defaults);

    #[cfg(feature = "online-client")]
    {
        let ffi_int = |cfg: &GameConfig, path: &str, def: i32, min: i32, max: i32| -> i32 {
            unsafe {
                client_api::pvz_game_config_number(
                    cfg as *const GameConfig,
                    path.as_ptr(),
                    path.len(),
                    f64::from(def),
                    f64::from(min),
                    f64::from(max),
                    0,
                ) as i32
            }
        };
        for cfg in [&empty, &shipped, &partial] {
            let s = cfg.solo_hex_warehouse();
            assert_eq!(ffi_int(cfg, "solo_hex_warehouse.singleDrawCostUnits", 150, 1, 100_000), s.single_draw_cost_units);
            assert_eq!(ffi_int(cfg, "solo_hex_warehouse.tenDrawCostUnits", 1350, 1, 1_000_000), s.ten_draw_cost_units);
            assert_eq!(ffi_int(cfg, "solo_hex_warehouse.pity.goldEvery", 10, 1, 1000), s.pity_gold_every);
            assert_eq!(ffi_int(cfg, "solo_hex_warehouse.pity.prismaticEvery", 30, 1, 1000), s.pity_prismatic_every);
            assert_eq!(ffi_int(cfg, "solo_hex_warehouse.slots.unlockCostUnits.0", 500, 1, 1_000_000), s.slot_unlock_cost_units[0]);
            assert_eq!(ffi_int(cfg, "solo_hex_warehouse.slots.unlockCostUnits.1", 1500, 1, 1_000_000), s.slot_unlock_cost_units[1]);
            assert_eq!(ffi_int(cfg, "solo_hex_warehouse.slots.unlockCostUnits.2", 3500, 1, 1_000_000), s.slot_unlock_cost_units[2]);
            assert_eq!(ffi_int(cfg, "solo_hex_warehouse.chargesPerDraw.silver", 7, 1, 99), s.charges_silver);
            assert_eq!(ffi_int(cfg, "solo_hex_warehouse.chargesPerDraw.gold", 5, 1, 99), s.charges_gold);
            assert_eq!(ffi_int(cfg, "solo_hex_warehouse.chargesPerDraw.prismatic", 3, 1, 99), s.charges_prismatic);
            assert_eq!(ffi_int(cfg, "solo_hex_warehouse.salvageUnitsPerCharge.silver", 5, 1, 100_000), s.salvage_units_silver);
            assert_eq!(ffi_int(cfg, "solo_hex_warehouse.salvageUnitsPerCharge.gold", 16, 1, 100_000), s.salvage_units_gold);
            assert_eq!(ffi_int(cfg, "solo_hex_warehouse.salvageUnitsPerCharge.prismatic", 70, 1, 100_000), s.salvage_units_prismatic);
        }
    }
}
