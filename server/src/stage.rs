use crate::game_config::{GameConfig, SeatModifiers};
use rand::Rng;

// Matches ZombieType in client/src/ConstEnums.h.
pub const ZOMBIE_NORMAL: u32 = 0;
pub const ZOMBIE_FLAG: u32 = 1;
pub const ZOMBIE_TRAFFIC_CONE: u32 = 2;
pub const ZOMBIE_POLEVAULTER: u32 = 3;
pub const ZOMBIE_PAIL: u32 = 4;
pub const ZOMBIE_NEWSPAPER: u32 = 5;
pub const ZOMBIE_DOOR: u32 = 6;
pub const ZOMBIE_FOOTBALL: u32 = 7;
pub const ZOMBIE_DANCER: u32 = 8;
pub const ZOMBIE_BACKUP_DANCER: u32 = 9;
pub const ZOMBIE_DUCKY_TUBE: u32 = 10;
pub const ZOMBIE_SNORKEL: u32 = 11;
pub const ZOMBIE_ZAMBONI: u32 = 12;
pub const ZOMBIE_BOBSLED: u32 = 13;
pub const ZOMBIE_DOLPHIN_RIDER: u32 = 14;
pub const ZOMBIE_JACK_IN_THE_BOX: u32 = 15;
pub const ZOMBIE_BALLOON: u32 = 16;
pub const ZOMBIE_DIGGER: u32 = 17;
pub const ZOMBIE_POGO: u32 = 18;
pub const ZOMBIE_YETI: u32 = 19;
pub const ZOMBIE_BUNGEE: u32 = 20;
pub const ZOMBIE_LADDER: u32 = 21;
pub const ZOMBIE_CATAPULT: u32 = 22;
pub const ZOMBIE_GARGANTUAR: u32 = 23;
pub const ZOMBIE_IMP: u32 = 24;
pub const ZOMBIE_BOSS: u32 = 25;
pub const ZOMBIE_WALLNUT_HEAD: u32 = 27;
pub const ZOMBIE_JALAPENO_HEAD: u32 = 28;
pub const ZOMBIE_TALLNUT_HEAD: u32 = 31;
pub const ZOMBIE_REDEYE_GARGANTUAR: u32 = 32;
pub const ZOMBIE_EXPLORER: u32 = 33;
pub const ZOMBIE_PUPPETEER: u32 = 34;
pub const ZOMBIE_PUPPET: u32 = 35;
pub const ZOMBIE_TOMB_RAISER: u32 = 36;
pub(crate) const EXPLORER_SLOT: usize = 6;
pub(crate) const PUPPETEER_SLOT: usize = 7;
pub(crate) const TOMB_RAISER_SLOT: usize = 10;
pub(crate) const MAP_THEME_SLOT_BASE: usize = 32;
pub(crate) const MAP_THEME_SLOT_END: usize = 64;
#[allow(dead_code)]
pub(crate) const ANCIENT_EGYPT_SLOT: usize = 32;
#[allow(dead_code)]
pub(crate) const DARK_AGES_SLOT: usize = 33;

pub(crate) const fn is_map_theme_slot(slot: usize) -> bool {
    slot >= MAP_THEME_SLOT_BASE && slot < MAP_THEME_SLOT_END
}

pub(crate) fn has_extension_slot(extensions: &[u64], slot: usize) -> bool {
    extensions.get(slot).copied().unwrap_or_default() != 0
}

pub(crate) fn has_explorer(extensions: &[u64]) -> bool {
    has_extension_slot(extensions, EXPLORER_SLOT)
}

pub(crate) fn has_puppeteer(extensions: &[u64]) -> bool {
    has_extension_slot(extensions, PUPPETEER_SLOT)
}

pub(crate) fn has_tomb_raiser(extensions: &[u64]) -> bool {
    has_extension_slot(extensions, TOMB_RAISER_SLOT)
}

pub const MAX_DIFFICULTY: u8 = 3;
pub const MAX_MOWER_MASK: u8 = 0x7F;
pub const YETI_MAX_PER_RUN: u8 = 3;
pub const MAX_LEVEL: usize = 6;
pub const FAST_LEVEL_REQUIREMENTS: [u32; 5] = [800, 1_100, 1_500, 1_800, 2_300];
pub const NORMAL_LEVEL_REQUIREMENTS: [u32; 5] = [2_500, 3_500, 4_500, 5_500, 6_000];
pub const HARD_LEVEL_REQUIREMENTS: [u32; 5] = [3_000, 4_000, 5_000, 6_000, 7_000];
pub const EXTREME_LEVEL_REQUIREMENTS: [u32; 5] = [4_800, 6_200, 7_800, 9_400, 10_800];

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum GameMode {
    #[default]
    Race = 0,
    Score = 1,
}

impl GameMode {
    pub fn from_u8(value: u8) -> Option<Self> {
        match value {
            0 => Some(Self::Race),
            1 => Some(Self::Score),
            _ => None,
        }
    }

    pub fn as_u8(self) -> u8 {
        self as u8
    }

    pub fn config_key(self) -> &'static str {
        match self {
            Self::Race => "race",
            Self::Score => "score",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Difficulty {
    Fast = 0,
    Normal = 1,
    Hard = 2,
    Extreme = 3,
}

impl Difficulty {
    pub(crate) fn config_key(self) -> &'static str {
        match self {
            Self::Fast => "fast",
            Self::Normal => "normal",
            Self::Hard => "hard",
            Self::Extreme => "extreme",
        }
    }

    pub fn from_u8(value: u8) -> Option<Self> {
        match value {
            0 => Some(Self::Fast),
            1 => Some(Self::Normal),
            2 => Some(Self::Hard),
            3 => Some(Self::Extreme),
            _ => None,
        }
    }

    pub fn config(self) -> DifficultyConfig {
        match self {
            Self::Fast => DifficultyConfig {
                budget_multiplier: 0.7,
                early_budget_multiplier: 0.65,
                final_budget_multiplier: 1.2,
                elite_weight_multiplier: 0.85,
                giga_weight_multiplier: 0.35,
            },
            Self::Normal => DifficultyConfig {
                budget_multiplier: 0.95,
                early_budget_multiplier: 0.7,
                final_budget_multiplier: 1.35,
                elite_weight_multiplier: 1.15,
                giga_weight_multiplier: 0.65,
            },
            Self::Hard => DifficultyConfig {
                budget_multiplier: 1.15,
                early_budget_multiplier: 0.75,
                final_budget_multiplier: 1.5,
                elite_weight_multiplier: 1.4,
                giga_weight_multiplier: 1.25,
            },
            Self::Extreme => DifficultyConfig {
                budget_multiplier: 1.5,
                early_budget_multiplier: 0.8,
                final_budget_multiplier: 1.65,
                elite_weight_multiplier: 1.75,
                giga_weight_multiplier: 1.85,
            },
        }
    }

    pub fn stage_plant_picks(self, is_first_stage: bool, level_ups: u8) -> u8 {
        match (self, is_first_stage) {
            (Self::Fast, _) => 5,
            (_, true) => 4,
            (Self::Normal, false) => 3 + level_ups,
            (Self::Hard | Self::Extreme, false) => 2 + level_ups,
        }
    }

    pub fn stage_clear_augment_picks(self) -> u8 {
        match self {
            Self::Fast | Self::Normal => 2,
            Self::Hard | Self::Extreme => 1,
        }
    }

    pub fn level_requirements(self) -> [u32; 5] {
        match self {
            Self::Fast => FAST_LEVEL_REQUIREMENTS,
            Self::Normal => NORMAL_LEVEL_REQUIREMENTS,
            Self::Hard => HARD_LEVEL_REQUIREMENTS,
            Self::Extreme => EXTREME_LEVEL_REQUIREMENTS,
        }
    }

    pub fn max_experience(self) -> u32 {
        self.level_requirements().into_iter().sum()
    }
}

#[derive(Debug, Clone, Copy)]
pub struct DifficultyConfig {
    pub budget_multiplier: f32,
    pub early_budget_multiplier: f32,
    pub final_budget_multiplier: f32,
    pub elite_weight_multiplier: f32,
    pub giga_weight_multiplier: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MapCategory {
    Classic,
    Expansion,
}

impl MapCategory {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Classic => "classic",
            Self::Expansion => "expansion",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MapMeta {
    pub id: &'static str,
    pub name: &'static str,
    pub short_name: &'static str,
    pub category: MapCategory,
}

pub const MAP_METAS: &[MapMeta] = &[
    MapMeta { id: "day", name: "白天", short_name: "昼", category: MapCategory::Classic },
    MapMeta { id: "night", name: "黑夜", short_name: "夜", category: MapCategory::Classic },
    MapMeta { id: "pool", name: "白天泳池", short_name: "泳", category: MapCategory::Classic },
    MapMeta { id: "night_pool", name: "黑夜泳池", short_name: "雾", category: MapCategory::Classic },
    MapMeta { id: "roof", name: "屋顶", short_name: "顶", category: MapCategory::Classic },
    MapMeta { id: "boss", name: "僵王挑战", short_name: "僵王", category: MapCategory::Classic },
    MapMeta { id: "waterway_tracks", name: "移花接水", short_name: "水道", category: MapCategory::Classic },
    MapMeta { id: "ancient_egypt", name: "神秘埃及", short_name: "埃及", category: MapCategory::Expansion },
    MapMeta { id: "dark_ages", name: "黑暗时代", short_name: "黑暗", category: MapCategory::Expansion },
];

pub fn map_meta_by_id(id: &str) -> Option<&'static MapMeta> {
    MAP_METAS.iter().find(|meta| meta.id == id)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StageMap {
    Day = 0,
    Night = 1,
    Pool = 2,
    Fog = 3,
    Roof = 4,
}

impl StageMap {
    pub fn rows(self) -> u8 {
        match self {
            Self::Pool | Self::Fog => 6,
            Self::Day | Self::Night | Self::Roof => 5,
        }
    }

    pub fn is_six_row(self) -> bool {
        self.rows() == 6
    }

    pub const fn meta(self) -> &'static MapMeta {
        match self {
            Self::Day => &MAP_METAS[0],
            Self::Night => &MAP_METAS[1],
            Self::Pool => &MAP_METAS[2],
            Self::Fog => &MAP_METAS[3],
            Self::Roof => &MAP_METAS[4],
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowConstraint {
    LandOnly,
    WaterOnly,
    Any,
}

#[derive(Debug, Clone, Copy)]
pub struct ZombieConfig {
    pub armor: SpawnArmor,
    pub id: u32,
    pub cost: u32,
    pub weight: u32,
    pub min_wave: u32,
    pub row_type: RowConstraint,
    pub is_elite: bool,
    pub requires_ice_trail: bool,
}

// Optional enum values from HelmType and ShieldType in client/src/ConstEnums.h.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SpawnArmor {
    pub helm_type: Option<u8>,
    pub extra_helm_type: Option<u8>,
    pub shield_type: Option<u8>,
}

pub(crate) const NO_SPAWN_ARMOR: SpawnArmor = SpawnArmor {
    helm_type: None,
    extra_helm_type: None,
    shield_type: None,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ZombieSpawn {
    pub kind: u32,
    pub armor: SpawnArmor,
}

pub const ZOMBIE_REGISTRY: &[ZombieConfig] = &[
    ZombieConfig { armor: NO_SPAWN_ARMOR, id: ZOMBIE_EXPLORER, cost: 5, weight: 1400, min_wave: 4, row_type: RowConstraint::LandOnly, is_elite: true, requires_ice_trail: false },
    ZombieConfig { armor: NO_SPAWN_ARMOR, id: ZOMBIE_TOMB_RAISER, cost: 5, weight: 1300, min_wave: 4, row_type: RowConstraint::LandOnly, is_elite: false, requires_ice_trail: false },
    ZombieConfig { armor: NO_SPAWN_ARMOR, id: ZOMBIE_FLAG, cost: 1, weight: 0, min_wave: 10, row_type: RowConstraint::Any, is_elite: false, requires_ice_trail: false },
    ZombieConfig { armor: NO_SPAWN_ARMOR, id: ZOMBIE_NORMAL, cost: 1, weight: 4000, min_wave: 1, row_type: RowConstraint::Any, is_elite: false, requires_ice_trail: false },
    ZombieConfig { armor: NO_SPAWN_ARMOR, id: ZOMBIE_TRAFFIC_CONE, cost: 2, weight: 3500, min_wave: 1, row_type: RowConstraint::Any, is_elite: false, requires_ice_trail: false },
    ZombieConfig { armor: NO_SPAWN_ARMOR, id: ZOMBIE_NEWSPAPER, cost: 2, weight: 3500, min_wave: 1, row_type: RowConstraint::LandOnly, is_elite: false, requires_ice_trail: false },
    ZombieConfig { armor: NO_SPAWN_ARMOR, id: ZOMBIE_PAIL, cost: 4, weight: 2800, min_wave: 3, row_type: RowConstraint::Any, is_elite: false, requires_ice_trail: false },
    ZombieConfig { armor: NO_SPAWN_ARMOR, id: ZOMBIE_DOOR, cost: 4, weight: 2800, min_wave: 3, row_type: RowConstraint::LandOnly, is_elite: false, requires_ice_trail: false },
    ZombieConfig { armor: NO_SPAWN_ARMOR, id: ZOMBIE_DUCKY_TUBE, cost: 1, weight: 0, min_wave: 1, row_type: RowConstraint::WaterOnly, is_elite: false, requires_ice_trail: false },
    ZombieConfig { armor: NO_SPAWN_ARMOR, id: ZOMBIE_SNORKEL, cost: 4, weight: 2800, min_wave: 3, row_type: RowConstraint::WaterOnly, is_elite: false, requires_ice_trail: false },
    ZombieConfig { armor: NO_SPAWN_ARMOR, id: ZOMBIE_POLEVAULTER, cost: 4, weight: 2200, min_wave: 3, row_type: RowConstraint::LandOnly, is_elite: true, requires_ice_trail: false },
    ZombieConfig { armor: NO_SPAWN_ARMOR, id: ZOMBIE_DOLPHIN_RIDER, cost: 4, weight: 2200, min_wave: 3, row_type: RowConstraint::WaterOnly, is_elite: true, requires_ice_trail: false },
    ZombieConfig { armor: NO_SPAWN_ARMOR, id: ZOMBIE_DANCER, cost: 5, weight: 2000, min_wave: 4, row_type: RowConstraint::LandOnly, is_elite: true, requires_ice_trail: false },
    ZombieConfig { armor: NO_SPAWN_ARMOR, id: ZOMBIE_BALLOON, cost: 5, weight: 2000, min_wave: 4, row_type: RowConstraint::Any, is_elite: true, requires_ice_trail: false },
    ZombieConfig { armor: NO_SPAWN_ARMOR, id: ZOMBIE_FOOTBALL, cost: 6, weight: 1900, min_wave: 5, row_type: RowConstraint::LandOnly, is_elite: true, requires_ice_trail: false },
    ZombieConfig { armor: NO_SPAWN_ARMOR, id: ZOMBIE_JACK_IN_THE_BOX, cost: 6, weight: 1600, min_wave: 5, row_type: RowConstraint::LandOnly, is_elite: true, requires_ice_trail: false },
    ZombieConfig { armor: NO_SPAWN_ARMOR, id: ZOMBIE_POGO, cost: 6, weight: 1600, min_wave: 5, row_type: RowConstraint::LandOnly, is_elite: true, requires_ice_trail: false },
    ZombieConfig { armor: NO_SPAWN_ARMOR, id: ZOMBIE_DIGGER, cost: 6, weight: 1600, min_wave: 5, row_type: RowConstraint::LandOnly, is_elite: true, requires_ice_trail: false },
    ZombieConfig { armor: NO_SPAWN_ARMOR, id: ZOMBIE_LADDER, cost: 6, weight: 1600, min_wave: 5, row_type: RowConstraint::LandOnly, is_elite: true, requires_ice_trail: false },
    ZombieConfig { armor: NO_SPAWN_ARMOR, id: ZOMBIE_CATAPULT, cost: 6, weight: 1600, min_wave: 5, row_type: RowConstraint::LandOnly, is_elite: true, requires_ice_trail: false },
    ZombieConfig { armor: NO_SPAWN_ARMOR, id: ZOMBIE_BUNGEE, cost: 6, weight: 1600, min_wave: 5, row_type: RowConstraint::Any, is_elite: true, requires_ice_trail: false },
    ZombieConfig { armor: NO_SPAWN_ARMOR, id: ZOMBIE_ZAMBONI, cost: 7, weight: 1500, min_wave: 6, row_type: RowConstraint::LandOnly, is_elite: true, requires_ice_trail: false },
    ZombieConfig { armor: NO_SPAWN_ARMOR, id: ZOMBIE_BOBSLED, cost: 6, weight: 1150, min_wave: 6, row_type: RowConstraint::LandOnly, is_elite: true, requires_ice_trail: true },
    ZombieConfig { armor: NO_SPAWN_ARMOR, id: ZOMBIE_GARGANTUAR, cost: 9, weight: 1500, min_wave: 10, row_type: RowConstraint::LandOnly, is_elite: true, requires_ice_trail: false },
    ZombieConfig { armor: NO_SPAWN_ARMOR, id: ZOMBIE_REDEYE_GARGANTUAR, cost: 13, weight: 1300, min_wave: 15, row_type: RowConstraint::LandOnly, is_elite: false, requires_ice_trail: false },
];

pub fn zombie_config(id: u32) -> Option<&'static ZombieConfig> {
    ZOMBIE_REGISTRY.iter().find(|z| z.id == id)
}

pub fn is_breachable_zombie(kind: u32) -> bool {
    matches!(
        kind,
        ZOMBIE_NORMAL..=ZOMBIE_POGO | ZOMBIE_LADDER..=ZOMBIE_IMP | ZOMBIE_REDEYE_GARGANTUAR | ZOMBIE_EXPLORER | ZOMBIE_TOMB_RAISER
    )
}

pub fn is_breachable_charmed_zombie(kind: u32) -> bool {
    is_breachable_zombie(kind) || matches!(kind, ZOMBIE_YETI | 26..=31)
}

pub fn kill_experience(kind: u32) -> Option<u32> {
    match kind {
        ZOMBIE_BACKUP_DANCER | ZOMBIE_IMP => Some(0),
        ZOMBIE_BOBSLED => Some(15),
        // Keep progression independent of the reduced giant spawn costs.
        ZOMBIE_YETI | ZOMBIE_GARGANTUAR => Some(100),
        ZOMBIE_REDEYE_GARGANTUAR => Some(150),
        ZOMBIE_EXPLORER | ZOMBIE_TOMB_RAISER => Some(50),
        ZOMBIE_DUCKY_TUBE => Some(10),
        0..=ZOMBIE_REDEYE_GARGANTUAR => {
            if let Some(cfg) = zombie_config(kind) {
                Some(cfg.cost * 10)
            } else {
                Some(30)
            }
        }
        _ => None,
    }
}

pub fn kill_experience_with_armor(kind: u32, armor_experience: u32) -> Option<u32> {
    let maximum = match kind {
        ZOMBIE_NORMAL => 110,
        ZOMBIE_DUCKY_TUBE => 80,
        _ => 0,
    };
    if armor_experience > maximum || armor_experience % 10 != 0 {
        return None;
    }
    Some(kill_experience(kind)? + armor_experience)
}

pub(crate) fn configured_kill_xp(config: &GameConfig, kind: u32, armor: u32) -> Option<u32> {
    let xp = kill_experience_with_armor(kind, armor)?;
    Some(if kind == ZOMBIE_EXPLORER {
        config.int(&["waves", "zombies", "33", "killXp"], xp as i32, 1, 100_000) as u32
    } else if kind == ZOMBIE_TOMB_RAISER {
        config.int(&["waves", "zombies", "36", "killXp"], xp as i32, 1, 100_000) as u32
    } else {
        xp
    })
}

pub fn row_to_mower_slot(row: u8, is_six_row: bool) -> Option<u8> {
    if !is_six_row {
        match row {
            0 => Some(0),
            1 => Some(1),
            2 => Some(2),
            3 => Some(3),
            4 => Some(4),
            _ => None,
        }
    } else {
        match row {
            0 => Some(0),
            1 => Some(1),
            2 => Some(5),
            3 => Some(6),
            4 => Some(3),
            5 => Some(4),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MapTheme {
    #[default]
    Classic = 0,
    AncientEgypt = 1,
    DarkAges = 2,
}

impl MapTheme {
    pub fn from_u8(value: u8) -> Self {
        match value {
            1 => Self::AncientEgypt,
            2 => Self::DarkAges,
            _ => Self::Classic,
        }
    }

    pub fn base_map(self) -> Option<StageMap> {
        match self {
            Self::Classic => None,
            Self::AncientEgypt => Some(StageMap::Day),
            Self::DarkAges => Some(StageMap::Night),
        }
    }

    pub const fn meta(self) -> Option<&'static MapMeta> {
        match self {
            Self::Classic => None,
            Self::AncientEgypt => Some(&MAP_METAS[7]),
            Self::DarkAges => Some(&MAP_METAS[8]),
        }
    }
}

pub fn resolve_effective_map_theme(
    mut map: StageMap,
    mut map_theme: MapTheme,
    mutator_id: Option<&str>,
    is_boss: bool,
) -> (StageMap, MapTheme) {
    if is_boss {
        map = StageMap::Roof;
        map_theme = MapTheme::Classic;
    } else if mutator_id == Some(FULL_POOL) {
        map = StageMap::Pool;
        map_theme = MapTheme::Classic;
    } else if mutator_id == Some(COLUMN_LIKE_YOU_SEE_EM) {
        map = StageMap::Roof;
        map_theme = MapTheme::Classic;
    } else if mutator_id == Some(WATERWAY_TRACKS)
        || (mutator_id == Some(LIGHTNING_NIGHT) && map_theme == MapTheme::AncientEgypt)
    {
        map_theme = MapTheme::Classic;
    }
    if map_theme.base_map().is_some_and(|base| base != map) {
        map_theme = MapTheme::Classic;
    }
    (map, map_theme)
}

#[derive(Debug, Clone, Copy)]
pub struct StageConfig {
    pub map: StageMap,
    pub map_theme: MapTheme,
    pub flags: u32,
    pub base: f32,
    pub step: f32,
    pub zombie_pool: &'static [u32],
}

const fn classic_stage(map: StageMap, flags: u32, base: f32, step: f32, zombie_pool: &'static [u32]) -> StageConfig {
    StageConfig {
        map,
        map_theme: MapTheme::Classic,
        flags,
        base,
        step,
        zombie_pool,
    }
}

impl StageConfig {
    pub fn total_waves(&self) -> u32 {
        self.flags * 10
    }

    pub fn resolve_effective(&self, mutator_id: Option<&str>, is_boss: bool) -> StageConfig {
        let (map, map_theme) =
            resolve_effective_map_theme(self.map, self.map_theme, mutator_id, is_boss);
        StageConfig { map, map_theme, ..*self }
    }
}

pub fn effective_map_meta(
    stage: &StageConfig,
    mutator_id: Option<&str>,
    is_boss: bool,
) -> &'static MapMeta {
    let effective = stage.resolve_effective(mutator_id, is_boss);
    if is_boss {
        &MAP_METAS[5]
    } else if mutator_id == Some(WATERWAY_TRACKS) {
        &MAP_METAS[6]
    } else if let Some(meta) = effective.map_theme.meta() {
        meta
    } else {
        effective.map.meta()
    }
}

pub fn base_wave_budget(stage: &StageConfig, wave_index: u32) -> f32 {
    stage.base + ((wave_index - 1) as f32) * stage.step
}

const FAST_DAY_POOL: &[u32] = &[ZOMBIE_NORMAL, ZOMBIE_TRAFFIC_CONE, ZOMBIE_PAIL, ZOMBIE_POLEVAULTER];
const FAST_NIGHT_POOL: &[u32] = &[ZOMBIE_NORMAL, ZOMBIE_TRAFFIC_CONE, ZOMBIE_PAIL, ZOMBIE_NEWSPAPER, ZOMBIE_DOOR, ZOMBIE_DANCER, ZOMBIE_FOOTBALL];
const FAST_POOL_POOL: &[u32] = &[ZOMBIE_NORMAL, ZOMBIE_DUCKY_TUBE, ZOMBIE_TRAFFIC_CONE, ZOMBIE_PAIL, ZOMBIE_SNORKEL, ZOMBIE_DOLPHIN_RIDER, ZOMBIE_ZAMBONI, ZOMBIE_BOBSLED];
const FAST_FOG_POOL: &[u32] = &[ZOMBIE_NORMAL, ZOMBIE_DUCKY_TUBE, ZOMBIE_TRAFFIC_CONE, ZOMBIE_PAIL, ZOMBIE_DOLPHIN_RIDER, ZOMBIE_BALLOON, ZOMBIE_JACK_IN_THE_BOX, ZOMBIE_POGO, ZOMBIE_DIGGER];
const FAST_ROOF_POOL: &[u32] = &[ZOMBIE_NORMAL, ZOMBIE_TRAFFIC_CONE, ZOMBIE_PAIL, ZOMBIE_BUNGEE, ZOMBIE_CATAPULT, ZOMBIE_LADDER, ZOMBIE_POLEVAULTER, ZOMBIE_BALLOON, ZOMBIE_GARGANTUAR, ZOMBIE_REDEYE_GARGANTUAR];

const NORMAL_POOL_1: &[u32] = &[ZOMBIE_NORMAL, ZOMBIE_DUCKY_TUBE, ZOMBIE_TRAFFIC_CONE, ZOMBIE_PAIL, ZOMBIE_SNORKEL, ZOMBIE_DOLPHIN_RIDER];
const NORMAL_ROOF_1: &[u32] = &[ZOMBIE_NORMAL, ZOMBIE_TRAFFIC_CONE, ZOMBIE_PAIL, ZOMBIE_BUNGEE, ZOMBIE_CATAPULT, ZOMBIE_LADDER, ZOMBIE_POLEVAULTER, ZOMBIE_BALLOON, ZOMBIE_FOOTBALL, ZOMBIE_GARGANTUAR];

const HARD_DAY_2: &[u32] = &[ZOMBIE_NORMAL, ZOMBIE_TRAFFIC_CONE, ZOMBIE_PAIL, ZOMBIE_POLEVAULTER, ZOMBIE_FOOTBALL];
const HARD_NIGHT_1: &[u32] = &[ZOMBIE_NORMAL, ZOMBIE_TRAFFIC_CONE, ZOMBIE_PAIL, ZOMBIE_NEWSPAPER, ZOMBIE_DOOR, ZOMBIE_DANCER];
const HARD_NIGHT_2: &[u32] = &[ZOMBIE_NORMAL, ZOMBIE_TRAFFIC_CONE, ZOMBIE_PAIL, ZOMBIE_NEWSPAPER, ZOMBIE_DOOR, ZOMBIE_DANCER, ZOMBIE_FOOTBALL, ZOMBIE_JACK_IN_THE_BOX];
const HARD_POOL_3: &[u32] = &[ZOMBIE_NORMAL, ZOMBIE_DUCKY_TUBE, ZOMBIE_TRAFFIC_CONE, ZOMBIE_PAIL, ZOMBIE_SNORKEL, ZOMBIE_DOLPHIN_RIDER, ZOMBIE_ZAMBONI, ZOMBIE_BOBSLED, ZOMBIE_POLEVAULTER, ZOMBIE_FOOTBALL, ZOMBIE_GARGANTUAR];
const HARD_FOG_1: &[u32] = &[ZOMBIE_NORMAL, ZOMBIE_DUCKY_TUBE, ZOMBIE_TRAFFIC_CONE, ZOMBIE_PAIL, ZOMBIE_DOLPHIN_RIDER, ZOMBIE_BALLOON, ZOMBIE_POGO, ZOMBIE_DIGGER, ZOMBIE_FOOTBALL];
const HARD_FOG_2: &[u32] = &[ZOMBIE_NORMAL, ZOMBIE_DUCKY_TUBE, ZOMBIE_TRAFFIC_CONE, ZOMBIE_PAIL, ZOMBIE_DOLPHIN_RIDER, ZOMBIE_BALLOON, ZOMBIE_POGO, ZOMBIE_DIGGER, ZOMBIE_JACK_IN_THE_BOX, ZOMBIE_DANCER, ZOMBIE_ZAMBONI, ZOMBIE_BOBSLED, ZOMBIE_FOOTBALL, ZOMBIE_GARGANTUAR];
const HARD_ROOF_1: &[u32] = &[ZOMBIE_NORMAL, ZOMBIE_TRAFFIC_CONE, ZOMBIE_PAIL, ZOMBIE_BUNGEE, ZOMBIE_CATAPULT, ZOMBIE_LADDER, ZOMBIE_POLEVAULTER, ZOMBIE_FOOTBALL, ZOMBIE_GARGANTUAR];
const HARD_ROOF_2: &[u32] = &[ZOMBIE_NORMAL, ZOMBIE_TRAFFIC_CONE, ZOMBIE_PAIL, ZOMBIE_BUNGEE, ZOMBIE_CATAPULT, ZOMBIE_LADDER, ZOMBIE_POLEVAULTER, ZOMBIE_BALLOON, ZOMBIE_FOOTBALL, ZOMBIE_GARGANTUAR, ZOMBIE_REDEYE_GARGANTUAR];
const HARD_ROOF_3: &[u32] = &[ZOMBIE_NORMAL, ZOMBIE_TRAFFIC_CONE, ZOMBIE_PAIL, ZOMBIE_BUNGEE, ZOMBIE_CATAPULT, ZOMBIE_LADDER, ZOMBIE_POLEVAULTER, ZOMBIE_BALLOON, ZOMBIE_FOOTBALL, ZOMBIE_GARGANTUAR, ZOMBIE_JACK_IN_THE_BOX, ZOMBIE_REDEYE_GARGANTUAR];

pub const SNOW_SKATING: &str = "snow_skating";
pub const WATERWAY_TRACKS: &str = "waterway_tracks";

pub(crate) fn snow_skating_map_allowed(map: StageMap, allow_fog: bool) -> bool {
    matches!(map, StageMap::Day | StageMap::Night | StageMap::Pool) ||
        (map == StageMap::Fog && allow_fog)
}

pub const FULL_POOL: &str = "full_pool";
const FULL_POOL_ZOMBIES: &[u32] = &[ZOMBIE_NORMAL, ZOMBIE_TRAFFIC_CONE, ZOMBIE_PAIL, ZOMBIE_DUCKY_TUBE, ZOMBIE_SNORKEL, ZOMBIE_DOLPHIN_RIDER, ZOMBIE_BALLOON];

pub const LIGHTNING_NIGHT: &str = "lightning_night";
pub const COLUMN_LIKE_YOU_SEE_EM: &str = "column_like_you_see_em";

pub const FAST_STAGES: &[StageConfig] = &[
    classic_stage(StageMap::Day, 1, 2.5, 1.50, FAST_DAY_POOL),
    classic_stage(StageMap::Night, 2, 2.0, 0.85, FAST_NIGHT_POOL),
    classic_stage(StageMap::Pool, 2, 3.0, 1.15, FAST_POOL_POOL),
    classic_stage(StageMap::Fog, 2, 3.5, 1.30, FAST_FOG_POOL),
    classic_stage(StageMap::Roof, 3, 3.5, 1.05, FAST_ROOF_POOL),
];

pub const NORMAL_STAGES: &[StageConfig] = &[
    classic_stage(StageMap::Day, 1, 2.5, 1.50, FAST_DAY_POOL),
    classic_stage(StageMap::Night, 2, 2.0, 0.85, FAST_NIGHT_POOL),
    classic_stage(StageMap::Pool, 2, 2.5, 1.00, NORMAL_POOL_1),
    classic_stage(StageMap::Pool, 3, 3.0, 1.10, FAST_POOL_POOL),
    classic_stage(StageMap::Fog, 2, 3.5, 1.30, FAST_FOG_POOL),
    classic_stage(StageMap::Roof, 3, 3.0, 1.00, NORMAL_ROOF_1),
    classic_stage(StageMap::Roof, 3, 3.5, 1.15, FAST_ROOF_POOL),
];

pub const HARD_STAGES: &[StageConfig] = &[
    classic_stage(StageMap::Day, 2, 2.0, 0.80, FAST_DAY_POOL),
    classic_stage(StageMap::Day, 2, 2.5, 0.95, HARD_DAY_2),
    classic_stage(StageMap::Night, 2, 2.5, 0.90, HARD_NIGHT_1),
    classic_stage(StageMap::Night, 3, 2.5, 1.00, HARD_NIGHT_2),
    classic_stage(StageMap::Pool, 2, 2.5, 1.00, NORMAL_POOL_1),
    classic_stage(StageMap::Pool, 3, 3.5, 1.15, HARD_POOL_3),
    classic_stage(StageMap::Fog, 3, 3.5, 1.20, HARD_FOG_2),
    classic_stage(StageMap::Roof, 3, 3.5, 1.15, HARD_ROOF_2),
    classic_stage(StageMap::Roof, 4, 3.5, 1.20, HARD_ROOF_3),
];

pub const EXTREME_STAGES: &[StageConfig] = &[
    classic_stage(StageMap::Day, 2, 2.0, 0.80, FAST_DAY_POOL),
    classic_stage(StageMap::Day, 2, 2.5, 0.95, HARD_DAY_2),
    classic_stage(StageMap::Night, 2, 2.5, 0.90, HARD_NIGHT_1),
    classic_stage(StageMap::Night, 3, 2.5, 1.00, HARD_NIGHT_2),
    classic_stage(StageMap::Pool, 2, 2.5, 1.00, NORMAL_POOL_1),
    classic_stage(StageMap::Pool, 3, 3.0, 1.05, FAST_POOL_POOL),
    classic_stage(StageMap::Pool, 3, 3.5, 1.15, HARD_POOL_3),
    classic_stage(StageMap::Fog, 2, 3.0, 1.15, HARD_FOG_1),
    classic_stage(StageMap::Fog, 3, 3.5, 1.20, HARD_FOG_2),
    classic_stage(StageMap::Roof, 3, 3.0, 1.05, HARD_ROOF_1),
    classic_stage(StageMap::Roof, 3, 3.5, 1.15, HARD_ROOF_2),
    classic_stage(StageMap::Roof, 4, 3.5, 1.20, HARD_ROOF_3),
];

pub const MAP_THEME_CLASSIC_BASE_WEIGHT: u64 = 100;

pub(crate) enum ThemeDraw<'a> {
    Race { difficulty: Difficulty, used: &'a [u32; 256] },
    Score,
}

pub(crate) fn roll_stage_map_theme(
    map: StageMap,
    stage_index: usize,
    draw: ThemeDraw<'_>,
    config: &GameConfig,
    shared_extensions: &[u64],
    wave_seed: u64,
) -> MapTheme {
    if !matches!(map, StageMap::Day | StageMap::Night) {
        return MapTheme::Classic;
    }
    let stage_number = stage_index as u32 + 1;
    let mut candidates: Vec<(MapTheme, u64)> = Vec::new();
    let mut total_weight = MAP_THEME_CLASSIC_BASE_WEIGHT;
    for entry in config.map_themes() {
        if entry.base_map != map {
            continue;
        }
        let theme = MapTheme::from_u8(entry.theme_id);
        if theme == MapTheme::Classic || theme.base_map() != Some(map) {
            continue;
        }
        if !has_extension_slot(shared_extensions, entry.ext_slot) {
            continue;
        }
        let gates = &entry.gates;
        let w = u64::from(match draw {
            ThemeDraw::Score => {
                if !gates.score_allowed_stages.contains(&stage_number) {
                    continue;
                }
                entry.score_weight
            }
            ThemeDraw::Race { difficulty, used } => {
                if stage_number < gates.race_min_stage
                    || gates.race_max_stage.is_some_and(|max| stage_number > max)
                    || gates.race_allowed_difficulties.as_ref().is_some_and(|names| {
                        !names.iter().any(|name| name == difficulty.config_key())
                    })
                    || used[entry.theme_id as usize] >= gates.race_max_per_run
                {
                    continue;
                }
                entry.race_weight
            }
        });
        if w == 0 {
            continue;
        }
        total_weight += w;
        candidates.push((theme, w));
    }
    if candidates.is_empty() {
        return MapTheme::Classic;
    }
    let mode_salt = if matches!(draw, ThemeDraw::Score) { 0x5343_4f52_4500_0000u64 } else { 0u64 };
    let mut state = wave_seed
        ^ 0x4d41_5054_4845_4d45u64
        ^ mode_salt
        ^ (stage_index as u64 + 1).wrapping_mul(0x9e37_79b9_7f4a_7c15);
    state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
    let mut z = state;
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    let roll = z ^ (z >> 31);
    let mut pick = roll % total_weight;
    if pick < MAP_THEME_CLASSIC_BASE_WEIGHT {
        return MapTheme::Classic;
    }
    pick -= MAP_THEME_CLASSIC_BASE_WEIGHT;
    for (theme, w) in candidates {
        if pick < w {
            return theme;
        }
        pick -= w;
    }
    MapTheme::Classic
}

pub(crate) fn assign_stage_map_themes(
    stages: &mut [StageConfig],
    difficulty: Difficulty,
    config: &GameConfig,
    shared_extensions: &[u64],
    wave_seed: u64,
) {
    // Validated theme IDs are unique u8 values. Count draws before mutator overrides.
    let mut used = [0u32; 256];
    for (index, stage) in stages.iter_mut().enumerate() {
        stage.map_theme = roll_stage_map_theme(
            stage.map,
            index,
            ThemeDraw::Race { difficulty, used: &used },
            config,
            shared_extensions,
            wave_seed,
        );
        if stage.map_theme != MapTheme::Classic {
            used[stage.map_theme as usize] += 1;
        }
    }
}

pub fn stages_for_difficulty(difficulty: Difficulty) -> &'static [StageConfig] {
    match difficulty {
        Difficulty::Fast => FAST_STAGES,
        Difficulty::Normal => NORMAL_STAGES,
        Difficulty::Hard => HARD_STAGES,
        Difficulty::Extreme => EXTREME_STAGES,
    }
}

pub fn build_run_stages(difficulty: Difficulty, _rng: &mut impl Rng) -> Vec<StageConfig> {
    build_configured_run_stages(difficulty, &GameConfig::empty())
}

pub(crate) fn build_configured_run_stages(
    difficulty: Difficulty, config: &GameConfig,
) -> Vec<StageConfig> {
    stages_for_difficulty(difficulty)
        .iter()
        .enumerate()
        .map(|(index, &stage)| configured_stage(stage, config, difficulty.config_key(), &(index + 1).to_string()))
        .collect()
}

fn configured_stage(mut stage: StageConfig, config: &GameConfig, difficulty: &str, index: &str) -> StageConfig {
    stage.flags = config.int(&["waves", "stages", difficulty, index, "flags"], stage.flags as i32, 1, 6) as u32;
    stage.base = config.float(&["waves", "stages", difficulty, index, "base"], stage.base, 0.0, 1000.0);
    stage.step = config.float(&["waves", "stages", difficulty, index, "step"], stage.step, 0.0, 100.0);
    stage
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct YetiEvent {
    pub wave_index: u32, // 1-based
    pub target_seat: usize,
}

pub fn stage_progress(stages: &[StageConfig], index: usize) -> f32 {
    index as f32 / stages.len().saturating_sub(1).max(1) as f32
}

// Armor values match the client HelmType and ShieldType enums.
const CONE: u8 = 1;
const BUCKET: u8 = 2;
const FOOTBALL: u8 = 3;
const DOOR: u8 = 1;
const NEWSPAPER: u8 = 2;

const fn armored(
    kind: u32, helm: u8, extra: Option<u8>, shield: Option<u8>,
    cost: u32, min_wave: u32, weight: u32, is_elite: bool,
) -> ZombieConfig {
    ZombieConfig {
        armor: SpawnArmor { helm_type: Some(helm), extra_helm_type: extra, shield_type: shield },
        id: kind, cost, weight, min_wave, is_elite, requires_ice_trail: false,
        row_type: if kind == ZOMBIE_DUCKY_TUBE { RowConstraint::WaterOnly } else { RowConstraint::LandOnly },
    }
}

pub(crate) const ARMORED_SPAWNS: &[(f32, ZombieConfig)] = &[
    (0.15, armored(ZOMBIE_NORMAL, CONE, None, Some(NEWSPAPER), 3, 2, 2200, false)),
    (0.25, armored(ZOMBIE_NORMAL, CONE, Some(CONE), None, 4, 4, 1800, true)),
    (0.25, armored(ZOMBIE_NORMAL, CONE, None, Some(DOOR), 5, 4, 1800, true)),
    (0.25, armored(ZOMBIE_NORMAL, BUCKET, Some(CONE), None, 5, 4, 1600, true)),
    (0.33, armored(ZOMBIE_DUCKY_TUBE, BUCKET, Some(CONE), None, 5, 4, 1800, true)),
    (0.45, armored(ZOMBIE_NORMAL, BUCKET, None, Some(NEWSPAPER), 6, 5, 1700, true)),
    (0.45, armored(ZOMBIE_NORMAL, BUCKET, None, Some(DOOR), 6, 5, 1500, true)),
    (0.45, armored(ZOMBIE_NORMAL, BUCKET, Some(BUCKET), None, 6, 5, 1500, true)),
    (0.45, armored(ZOMBIE_DUCKY_TUBE, BUCKET, Some(BUCKET), None, 6, 5, 1500, true)),
    (0.60, armored(ZOMBIE_NORMAL, FOOTBALL, None, Some(DOOR), 7, 6, 1200, true)),
    (0.60, armored(ZOMBIE_DUCKY_TUBE, FOOTBALL, Some(FOOTBALL), None, 8, 7, 1000, true)),
    (0.70, armored(ZOMBIE_NORMAL, BUCKET, Some(BUCKET), Some(NEWSPAPER), 8, 7, 1100, true)),
    (0.70, armored(ZOMBIE_NORMAL, BUCKET, Some(BUCKET), Some(DOOR), 8, 8, 1000, true)),
    (0.82, armored(ZOMBIE_NORMAL, FOOTBALL, Some(FOOTBALL), Some(NEWSPAPER), 9, 9, 800, true)),
    (0.82, armored(ZOMBIE_NORMAL, FOOTBALL, Some(FOOTBALL), Some(DOOR), 9, 10, 700, true)),
];

pub(crate) const GIANT_TOSS_ARENA: &str = "giant_toss_arena";
const GIANT_TOSS_POOL: &[u32] = &[ZOMBIE_NORMAL, ZOMBIE_TRAFFIC_CONE, ZOMBIE_PAIL, ZOMBIE_GARGANTUAR, ZOMBIE_REDEYE_GARGANTUAR];

pub(crate) fn is_giant_toss_escort(id: u32) -> bool {
    matches!(id, ZOMBIE_NORMAL | ZOMBIE_TRAFFIC_CONE | ZOMBIE_PAIL)
}

const DEFAULT_FLAG_BUDGET_MULTIPLIER: f32 = 2.5;
pub(crate) const MAX_WAVE_ENTRIES: usize = 199;

fn late_assault_enabled(progress: f32, config: &GameConfig) -> bool {
    progress >= config.float(&["waves", "lateAssault", "minProgress"], 0.45, 0.0, 1.0)
}

fn is_giant(id: u32) -> bool {
    matches!(id, ZOMBIE_GARGANTUAR | ZOMBIE_REDEYE_GARGANTUAR)
}

fn is_heavy(id: u32) -> bool {
    is_giant(id) || matches!(id, ZOMBIE_FOOTBALL | ZOMBIE_ZAMBONI)
}

fn stage_candidates(stage: &StageConfig, pool: &[u32], difficulty: DifficultyConfig, progress: f32, config: &GameConfig, waterway_tracks: bool) -> Vec<(ZombieConfig, u64)> {
    let waterways = (stage.map == StageMap::Day).then(|| config.day_waterways()).flatten();
    let mixed_water = waterway_tracks || waterways.is_some_and(|cells| cells.iter().flatten().any(|&cell| cell != 0));
    let mixed_zombies = [ZOMBIE_DUCKY_TUBE, ZOMBIE_SNORKEL, ZOMBIE_DOLPHIN_RIDER];
    let added = mixed_zombies.iter().filter(|id| mixed_water && !pool.contains(id));
    let base = pool.iter().chain(added).filter_map(|&id| zombie_config(id)).filter(|z| {
        (z.id != ZOMBIE_EXPLORER || !mixed_water) &&
        (z.id != ZOMBIE_TOMB_RAISER || !mixed_water) &&
        (z.row_type != RowConstraint::WaterOnly || stage.map.is_six_row() || mixed_water) &&
            (z.id != ZOMBIE_DIGGER || waterway_tracks || waterways.is_none_or(|cells| cells.iter().any(|row| row[0] == 0)))
    }).map(|&z| {
        let key = z.id.to_string();
        ZombieConfig {
            cost: config.int(&["waves", "zombies", &key, "cost"], z.cost as i32, 1, 10_000) as u32,
            weight: config.int(&["waves", "zombies", &key, "weight"], z.weight as i32, 0, 1_000_000) as u32,
            min_wave: config.int(&["waves", "zombies", &key, "minWave"], z.min_wave as i32, 1, 100) as u32,
            is_elite: if z.id == ZOMBIE_EXPLORER {
                config.boolean(&["waves", "zombies", "33", "elite"], true)
            } else if z.id == ZOMBIE_TOMB_RAISER {
                config.boolean(&["waves", "zombies", "36", "elite"], false)
            } else {
                z.is_elite
            },
            ..z
        }
    });
    let armored = ARMORED_SPAWNS.iter().enumerate().filter_map(|(index, &(min_progress, default))| {
        let key = (index + 1).to_string();
        let field = |name| ["variants", key.as_str(), name];
        if !config.boolean(&field("enabled"), true)
            || progress < config.float(&field("minProgress"), min_progress, 0.0, 1.0)
        {
            return None;
        }
        let kind = config.int(&field("kind"), default.id as i32, 0, 10) as u32;
        let kind = if matches!(kind, ZOMBIE_NORMAL | ZOMBIE_DUCKY_TUBE) { kind } else { default.id };
        let water = kind == ZOMBIE_DUCKY_TUBE;
        if water && !stage.map.is_six_row() && !mixed_water {
            return None;
        }
        let armor_id = |name: &'static str, value: Option<u8>, max| {
            let id = config.int(&field(name), i32::from(value.unwrap_or(0)), 0, max) as u8;
            (id != 0).then_some(id)
        };
        Some(ZombieConfig {
            id: kind,
            row_type: if water { RowConstraint::WaterOnly } else { RowConstraint::LandOnly },
            armor: SpawnArmor {
                helm_type: armor_id("helm", default.armor.helm_type, 3),
                extra_helm_type: armor_id("extraHelm", default.armor.extra_helm_type, 3),
                shield_type: if water { None } else { armor_id("shield", default.armor.shield_type, 2) },
            },
            cost: config.int(&field("cost"), default.cost as i32, 1, 10_000) as u32,
            weight: config.int(&field("weight"), default.weight as i32, 0, 1_000_000) as u32,
            min_wave: config.int(&field("minWave"), default.min_wave as i32, 1, 100) as u32,
            // The first recipe is the T2.5 Cone + Newspaper variant.
            is_elite: index != 0 && config.boolean(&field("elite"), default.is_elite),
            ..default
        })
    });
    let armored_decay = config.float(&["waves", "lateAssault", "armoredWeightDecay"], 0.55, 0.0, 1.0);
    let assault_multiplier = if late_assault_enabled(progress, config) {
        config.float(&["waves", "lateAssault", "heavyWeightMultiplier"], 2.4, 0.0, 100.0)
    } else {
        1.0
    };
    let earlier_giants = progress >= config.float(&["waves", "lateAssault", "giantEarlyMinProgress"], 0.65, 0.0, 1.0);
    // Keep track of recipe origin even when hot config removes every piece of armor.
    base.map(|z| (z, false)).chain(armored.map(|z| (z, true)))
        .filter(|(z, _)| z.weight > 0).map(|(mut z, is_variant)| {
        let decay = if is_variant {
            if z.cost <= 6 { armored_decay } else { 0.0 }
        } else {
            match z.id {
                ZOMBIE_EXPLORER => config.float(&["waves", "zombies", "33", "decay"], 0.0, 0.0, 1.0),
                ZOMBIE_TOMB_RAISER => config.float(&["waves", "zombies", "36", "decay"], 0.0, 0.0, 1.0),
                ZOMBIE_NORMAL => 0.80,
                ZOMBIE_TRAFFIC_CONE => 0.70,
                ZOMBIE_NEWSPAPER => 0.65,
                ZOMBIE_PAIL | ZOMBIE_DOOR => 0.40,
                _ => 0.0,
            }
        };
        let weight = (z.weight as f32 * (1.0 - decay * progress)).round().max(1.0);
        let multiplier = if z.id == ZOMBIE_REDEYE_GARGANTUAR {
            difficulty.giga_weight_multiplier
        } else if z.is_elite {
            difficulty.elite_weight_multiplier
        } else {
            1.0
        };
        let heavy = if z.id == ZOMBIE_FOOTBALL || is_giant(z.id) { assault_multiplier } else { 1.0 };
        if earlier_giants && is_giant(z.id) {
            let (key, default) = if z.id == ZOMBIE_GARGANTUAR {
                ("gargantuarMinWave", 6)
            } else {
                ("redeyeGargantuarMinWave", 9)
            };
            z.min_wave = z.min_wave.min(config.int(&["waves", "lateAssault", key], default, 1, 100) as u32);
        }
        let theme_mult = if stage.map_theme == MapTheme::AncientEgypt && z.id == ZOMBIE_EXPLORER {
            config.ancient_egypt_explorer_weight_multiplier()
        } else if stage.map_theme == MapTheme::AncientEgypt && z.id == ZOMBIE_TOMB_RAISER {
            config.ancient_egypt_tomb_raiser_weight_multiplier()
        } else {
            1.0
        };
        (z, (f64::from(weight) * f64::from(multiplier) * f64::from(heavy) * theme_mult).floor().max(1.0) as u64)
    }).collect()
}

pub fn generate_stage_waves(
    stage_cfg: &StageConfig,
    diff_cfg: DifficultyConfig,
    progress: f32,
    rng: &mut impl Rng,
) -> Vec<Vec<ZombieSpawn>> {
    generate_configured_stage_waves(stage_cfg, stage_cfg.zombie_pool, diff_cfg, progress, DEFAULT_FLAG_BUDGET_MULTIPLIER, false, rng, &GameConfig::empty(), SeatModifiers::STANDARD)
}

fn is_column_threat_zombie(id: u32) -> bool {
    matches!(id, ZOMBIE_EXPLORER | ZOMBIE_JACK_IN_THE_BOX)
}

pub(crate) fn generate_column_waves(
    rng: &mut impl Rng, config: &GameConfig, seat: SeatModifiers,
) -> Vec<Vec<ZombieSpawn>> {
    let setting = |key| ["stage_mutators", COLUMN_LIKE_YOU_SEE_EM, key];
    let wave_count = config.int(&setting("waveCount"), 20, 10, 30) as usize;
    let warmup_waves = config.int(&setting("warmupWaves"), 3, 0, 10) as usize;
    let flag_budget_mult = config.float(&setting("flagBudgetMultiplier"), 1.85, 0.5, 10.0);
    let elite_weight_mult = config.float(&setting("eliteWeightMultiplier"), 0.50, 0.0, 10.0);
    let variant_weight_mult = config.float(&setting("variantWeightMultiplier"), 0.30, 0.0, 10.0);
    let max_variant_id = config.int(&setting("maxVariantId"), 8, 0, 20) as usize;
    let seat_budget_cap = config.float(&setting("seatBudgetMultiplierCap"), 1.35, 1.0, 10.0);
    let threat_weight_mult = config.float(&setting("threatZombieWeightMultiplier"), 0.30, 0.0, 10.0);
    let max_threat_per_wave = config.int(&setting("maxThreatZombiesPerWave"), 2, 0, 50) as usize;
    let disallow_giga = config.boolean(&setting("disallowGigaGargantuar"), true);
    let capped_seat_mult = seat.budget_mult.min(seat_budget_cap);

    let mut waves = Vec::with_capacity(wave_count);
    for wave in 1..=wave_count {
        let is_flag_wave = wave % 10 == 0 || wave == wave_count;
        let (base_count, weights): (usize, &[(u32, u64)]) = if wave <= warmup_waves {
            (rng.random_range(6..=12), &[(ZOMBIE_NORMAL, 120), (ZOMBIE_TRAFFIC_CONE, 80)])
        } else if !is_flag_wave && wave < 10 {
            (rng.random_range(18..=26), &[(ZOMBIE_NORMAL, 80), (ZOMBIE_TRAFFIC_CONE, 70),
                (ZOMBIE_PAIL, 30), (ZOMBIE_LADDER, 10), (ZOMBIE_POGO, 10)])
        } else if is_flag_wave && wave < wave_count {
            (rng.random_range(40..=50), &[(ZOMBIE_NORMAL, 50), (ZOMBIE_TRAFFIC_CONE, 50),
                (ZOMBIE_PAIL, 50), (ZOMBIE_FOOTBALL, 20), (ZOMBIE_LADDER, 16), (ZOMBIE_POGO, 14),
                (ZOMBIE_JACK_IN_THE_BOX, 10), (ZOMBIE_GARGANTUAR, 6)])
        } else if !is_flag_wave {
            (rng.random_range(30..=40), &[(ZOMBIE_TRAFFIC_CONE, 60), (ZOMBIE_PAIL, 75),
                (ZOMBIE_FOOTBALL, 24), (ZOMBIE_LADDER, 20), (ZOMBIE_POGO, 10),
                (ZOMBIE_JACK_IN_THE_BOX, 10), (ZOMBIE_GARGANTUAR, 6)])
        } else {
            (rng.random_range(50..=62), &[(ZOMBIE_TRAFFIC_CONE, 64), (ZOMBIE_PAIL, 80),
                (ZOMBIE_FOOTBALL, 20), (ZOMBIE_LADDER, 12), (ZOMBIE_POGO, 10),
                (ZOMBIE_JACK_IN_THE_BOX, 10), (ZOMBIE_GARGANTUAR, 10), (ZOMBIE_REDEYE_GARGANTUAR, 4)])
        };

        let mut candidates: Vec<(ZombieConfig, u64)> = Vec::new();
        for &(id, weight) in weights {
            if disallow_giga && id == ZOMBIE_REDEYE_GARGANTUAR {
                continue;
            }
            let zombie = *zombie_config(id).expect("column pool zombie");
            let mut w = seat_elite_weight(zombie, weight, seat) as f64;
            if zombie.is_elite && zombie.id != ZOMBIE_REDEYE_GARGANTUAR {
                w *= f64::from(elite_weight_mult);
            }
            if is_column_threat_zombie(zombie.id) {
                w *= f64::from(threat_weight_mult);
            }
            let final_weight = if w > 0.0 { w.round().max(1.0) as u64 } else { 0 };
            if final_weight > 0 {
                candidates.push((zombie, final_weight));
            }
        }

        if wave > warmup_waves && max_variant_id > 0 && variant_weight_mult > 0.0 {
            for (index, &(_, default)) in ARMORED_SPAWNS.iter().enumerate() {
                let variant_id = index + 1;
                if variant_id > max_variant_id {
                    break;
                }
                let key = variant_id.to_string();
                let field = |name| ["variants", key.as_str(), name];
                if !config.boolean(&field("enabled"), true) {
                    continue;
                }
                let kind = config.int(&field("kind"), default.id as i32, 0, 10) as u32;
                let kind = if matches!(kind, ZOMBIE_NORMAL | ZOMBIE_DUCKY_TUBE) { kind } else { default.id };
                if kind == ZOMBIE_DUCKY_TUBE {
                    continue;
                }
                let min_wave = config.int(&field("minWave"), default.min_wave as i32, 1, 100) as usize;
                if wave < min_wave {
                    continue;
                }
                let raw_weight = config.int(&field("weight"), default.weight as i32, 0, 1_000_000) as u32;
                if raw_weight == 0 {
                    continue;
                }
                let armor_id = |name: &'static str, value: Option<u8>, max| {
                    let id = config.int(&field(name), i32::from(value.unwrap_or(0)), 0, max) as u8;
                    (id != 0).then_some(id)
                };
                let is_elite = index != 0 && config.boolean(&field("elite"), default.is_elite);
                let mut w = (f64::from(raw_weight) / 100.0) * f64::from(variant_weight_mult);
                if is_elite {
                    w *= f64::from(seat.elite_weight_mult) * f64::from(elite_weight_mult);
                }
                let final_weight = w.round() as u64;
                if final_weight == 0 {
                    continue;
                }
                candidates.push((
                    ZombieConfig {
                        id: kind,
                        row_type: RowConstraint::LandOnly,
                        armor: SpawnArmor {
                            helm_type: armor_id("helm", default.armor.helm_type, 3),
                            extra_helm_type: armor_id("extraHelm", default.armor.extra_helm_type, 3),
                            shield_type: armor_id("shield", default.armor.shield_type, 2),
                        },
                        cost: config.int(&field("cost"), default.cost as i32, 1, 10_000) as u32,
                        weight: raw_weight,
                        min_wave: min_wave as u32,
                        is_elite,
                        ..default
                    },
                    final_weight,
                ));
            }
        }

        let scaled = if is_flag_wave {
            base_count as f32 * flag_budget_mult * capped_seat_mult
        } else {
            base_count as f32 * capped_seat_mult
        };
        let count = (scaled.round() as usize).min(MAX_WAVE_ENTRIES);
        let mut wave_spawns = Vec::with_capacity(count);
        let mut threat_count = 0usize;
        for _ in 0..count {
            let eligible = candidates.iter().copied().filter(|(z, _)| {
                threat_count < max_threat_per_wave || !is_column_threat_zombie(z.id)
            });
            let Some(picked) = pick_weighted_spawn(eligible, rng) else {
                break;
            };
            if is_column_threat_zombie(picked.id) {
                threat_count += 1;
            }
            wave_spawns.push(ZombieSpawn { kind: picked.id, armor: picked.armor });
        }
        waves.push(wave_spawns);
    }
    waves
}

fn seat_elite_weight(zombie: ZombieConfig, weight: u64, seat: SeatModifiers) -> u64 {
    if zombie.is_elite && zombie.id != ZOMBIE_REDEYE_GARGANTUAR {
        (weight as f64 * f64::from(seat.elite_weight_mult)).round().max(1.0) as u64
    } else {
        weight
    }
}

pub(crate) fn generate_room_waves(
    stage_cfg: &StageConfig, stage_key: &str, extensions: &[u64], difficulty: Difficulty, progress: f32, giant_toss_arena: bool, full_pool: bool, snow_skating: bool, lightning_night: bool, rng: &mut impl Rng, config: &GameConfig, seat: SeatModifiers,
) -> Vec<Vec<ZombieSpawn>> {
    let mut diff = difficulty.config();
    let key = difficulty.config_key();
    diff.budget_multiplier = config.float(&["waves", "difficulty", key, "budgetMultiplier"], diff.budget_multiplier, 0.0, 100.0);
    diff.early_budget_multiplier = config.float(&["waves", "difficulty", key, "earlyBudgetMultiplier"], diff.early_budget_multiplier, 0.0, 100.0);
    diff.final_budget_multiplier = config.float(&["waves", "difficulty", key, "finalBudgetMultiplier"], diff.final_budget_multiplier, 0.0, 100.0);
    diff.elite_weight_multiplier = config.float(&["waves", "difficulty", key, "eliteWeightMultiplier"], diff.elite_weight_multiplier, 0.0, 100.0);
    diff.giga_weight_multiplier = config.float(&["waves", "difficulty", key, "gigaWeightMultiplier"], diff.giga_weight_multiplier, 0.0, 100.0);
    let flag_multiplier = config.float(&["waves", "flagBudgetMultiplier"], DEFAULT_FLAG_BUDGET_MULTIPLIER, 0.0, 100.0);
    if full_pool {
        return generate_configured_stage_waves(stage_cfg, FULL_POOL_ZOMBIES, diff, progress, flag_multiplier, false, rng, config, seat);
    }
    if giant_toss_arena {
        return generate_configured_stage_waves(stage_cfg, GIANT_TOSS_POOL, diff, progress, flag_multiplier, true, rng, config, seat);
    }
    let custom_pool = config.value(&["waves", "stages", key, stage_key, "zombiePool"])
        .and_then(serde_json::Value::as_array)
        .filter(|entries| entries.len() <= ZOMBIE_REGISTRY.len())
        .and_then(|entries| {
            let mut ids = Vec::with_capacity(entries.len());
            for entry in entries {
                let id = u32::try_from(entry.as_u64()?).ok()?;
                zombie_config(id)?;
                if id == ZOMBIE_FLAG || ids.contains(&id) {
                    return None;
                }
                ids.push(id);
            }
            Some(ids)
        });
    // Parse the complete configured pool before capability filtering. Old checkpoints
    // keep their recorded capability set, even when all new peers own more units.
    let mut selected = custom_pool.unwrap_or_else(|| {
        let mut pool = stage_cfg.zombie_pool.to_vec();
        pool.push(ZOMBIE_EXPLORER);
        pool.push(ZOMBIE_TOMB_RAISER);
        pool
    });
    let allow_stage1_egypt_ext = stage_cfg.map_theme == MapTheme::AncientEgypt && !snow_skating;
    if allow_stage1_egypt_ext && stage_key == "1" && has_explorer(extensions) && !selected.contains(&ZOMBIE_EXPLORER) {
        selected.push(ZOMBIE_EXPLORER);
    }
    if (!allow_stage1_egypt_ext && stage_key == "1") || !has_explorer(extensions) {
        selected.retain(|&id| id != ZOMBIE_EXPLORER);
    }
    if stage_key == "1" || !has_tomb_raiser(extensions) {
        selected.retain(|&id| id != ZOMBIE_TOMB_RAISER);
    }
    if snow_skating {
        selected.retain(|id| !matches!(*id, ZOMBIE_DUCKY_TUBE | ZOMBIE_SNORKEL | ZOMBIE_DOLPHIN_RIDER));
        if !selected.contains(&ZOMBIE_BOBSLED) {
            selected.push(ZOMBIE_BOBSLED);
        }
    }
    if lightning_night && stage_cfg.map != StageMap::Roof && !selected.contains(&ZOMBIE_DIGGER) {
        selected.push(ZOMBIE_DIGGER);
    }
    generate_stage_waves_with_snow(
        stage_cfg,
        &selected,
        diff,
        progress,
        flag_multiplier,
        false,
        rng,
        config,
        snow_skating,
        false,
        seat,
    )
}

fn generate_configured_stage_waves(
    stage_cfg: &StageConfig, pool: &[u32], diff_cfg: DifficultyConfig, progress: f32, flag_multiplier: f32,
    giant_toss_arena: bool, rng: &mut impl Rng, config: &GameConfig, seat: SeatModifiers,
) -> Vec<Vec<ZombieSpawn>> {
    generate_stage_waves_with_snow(stage_cfg, pool, diff_cfg, progress, flag_multiplier, giant_toss_arena, rng, config, false, false, seat)
}

pub(crate) fn generate_waterway_tracks_waves(
    stage: &StageConfig, difficulty: Difficulty, progress: f32, rng: &mut impl Rng,
    config: &GameConfig, seat: SeatModifiers,
) -> Vec<Vec<ZombieSpawn>> {
    generate_stage_waves_with_snow(stage, FAST_POOL_POOL, difficulty.config(), progress, 1.0,
        false, rng, config, false, true, seat)
}

fn generate_stage_waves_with_snow(
    stage_cfg: &StageConfig, pool: &[u32], diff_cfg: DifficultyConfig, progress: f32, flag_multiplier: f32,
    giant_toss_arena: bool, rng: &mut impl Rng, config: &GameConfig, snow_skating: bool, waterway_tracks: bool, seat: SeatModifiers,
) -> Vec<Vec<ZombieSpawn>> {
    let total_waves = stage_cfg.total_waves();
    let mut waves = Vec::with_capacity(total_waves as usize);
    let mut bobsled_unlock_wave: Option<u32> = None;
    let mut stage_pool = stage_candidates(stage_cfg, pool, diff_cfg, progress, config, waterway_tracks);
    if snow_skating {
        if stage_cfg.map.is_six_row() {
            stage_pool.retain(|(z, _)| z.row_type != RowConstraint::WaterOnly);
        }
        for (z, weight) in &mut stage_pool {
            if z.id == ZOMBIE_BOBSLED {
                z.requires_ice_trail = false;
                z.min_wave = z.min_wave.min(3);
                *weight = (*weight as f32 * config.float(&["stage_mutators", SNOW_SKATING, "bobsledWeightMultiplier"], 4.0, 1.0, 20.0)) as u64;
            }
        }
    }
    let arena_setting = |key| ["stage_mutators", GIANT_TOSS_ARENA, key];
    let arena_warmup = config.int(&arena_setting("warmupWaves"), 2, 1, 5) as u32;
    let arena_percent = config.int(&arena_setting("giantBudgetPercent"), 50, 40, 55) as u32;
    let arena_escorts = config.int(&arena_setting("escortsPerGiant"), 2, 1, 2) as u32;
    if giant_toss_arena {
        stage_pool.retain(|(z, _)| is_giant_toss_escort(z.id) || is_giant(z.id));
        let red_min_wave = config.int(&arena_setting("redeyeMinWave"), 6, 1, 60) as u32;
        for (z, _) in &mut stage_pool {
            if is_giant(z.id) {
                z.min_wave = if z.id == ZOMBIE_REDEYE_GARGANTUAR {
                    red_min_wave.max(arena_warmup + 1)
                } else {
                    arena_warmup + 1
                };
            }
        }
    }
    let heavy_ratio = if late_assault_enabled(progress, config) {
        config.float(&["waves", "lateAssault", "flagHeavyBudgetRatio"], 0.55, 0.0, 1.0)
    } else {
        0.0
    };
    let early_wave_count = config.int(&["waves", "seatBuffer", "earlyWaveCount"], 4, 0, 60) as u32;
    let late_start = (total_waves / 2 + 1).max(early_wave_count + 1);
    let late_span = total_waves.saturating_sub(late_start).max(1);

    for wave_index in 1..=total_waves {
        let is_flag_wave = wave_index % 10 == 0;
        let base_budget = (base_wave_budget(stage_cfg, wave_index) * diff_cfg.budget_multiplier).ceil();
        let budget_multiplier = if wave_index <= early_wave_count {
            diff_cfg.early_budget_multiplier
        } else {
            let late_progress = wave_index.saturating_sub(late_start) as f32 / late_span as f32;
            1.0 + late_progress * (diff_cfg.final_budget_multiplier - 1.0)
        };
        let mut budget = (base_budget * budget_multiplier * seat.budget_mult).round() as u32;
        if is_flag_wave {
            budget = ((budget as f32) * flag_multiplier).ceil() as u32;
        }

        let mut result = Vec::new();
        if is_flag_wave && !giant_toss_arena {
            result.push(ZombieSpawn { kind: ZOMBIE_FLAG, armor: NO_SPAWN_ARMOR });
            budget = budget.saturating_sub(1);
        }

        let wave_pool: Vec<_> = stage_pool.iter().copied().filter(|(z, _)| {
            wave_index >= z.min_wave &&
                (!z.requires_ice_trail || bobsled_unlock_wave.is_some_and(|unlock| wave_index >= unlock))
        }).map(|(z, weight)| (z, seat_elite_weight(z, weight, seat))).collect();
        if giant_toss_arena {
            let escort = wave_pool.iter().filter(|(z, _)| is_giant_toss_escort(z.id)).min_by_key(|(z, _)| z.cost);
            let cheapest_giant = wave_pool.iter().filter(|(z, _)| is_giant(z.id)).min_by_key(|(z, _)| z.cost);
            if let (Some((escort, _)), Some((giant, _))) = (escort, cheapest_giant) {
                let escort_cost = escort.cost * arena_escorts;
                let group_size = arena_escorts as usize + 1;
                budget = budget.max((giant.cost * 100).div_ceil(arena_percent))
                    .max(giant.cost + escort_cost);
                let mut giant_budget = (u64::from(budget) * u64::from(arena_percent) / 100) as u32;
                while result.len() + group_size <= MAX_WAVE_ENTRIES {
                    let giants = wave_pool.iter().copied().filter(|(z, _)| {
                        is_giant(z.id) && z.cost <= giant_budget && z.cost + escort_cost <= budget
                    });
                    let Some(giant) = pick_weighted_spawn(giants, rng) else { break };
                    for _ in 0..arena_escorts {
                        result.push(ZombieSpawn { kind: escort.id, armor: escort.armor });
                    }
                    result.push(ZombieSpawn { kind: giant.id, armor: giant.armor });
                    giant_budget -= giant.cost;
                    budget -= giant.cost + escort_cost;
                }
            }
        }

        let mut heavy_budget = if is_flag_wave && !giant_toss_arena {
            ((f64::from(budget) * f64::from(heavy_ratio)).floor() as u32).min(budget)
        } else {
            0
        };
        let mut needs_giant = false;
        if let Some((football, _)) = wave_pool.iter().find(|(z, _)| z.id == ZOMBIE_FOOTBALL) {
            // When the reserved budget can pay for both, guarantee the pair.
            if wave_pool.iter().any(|(z, _)| is_giant(z.id) && football.cost + z.cost <= heavy_budget) {
                result.push(ZombieSpawn { kind: football.id, armor: football.armor });
                budget -= football.cost;
                heavy_budget -= football.cost;
                needs_giant = true;
            }
        }

        let mut spawned_zomboni_this_wave = false;
        while budget > 0 && result.len() < MAX_WAVE_ENTRIES {
            let spending_heavy_budget = heavy_budget > 0;
            let candidates = wave_pool.iter().copied().filter(|(z, _)| {
                if spending_heavy_budget {
                    z.cost <= heavy_budget && is_heavy(z.id) && (!needs_giant || is_giant(z.id))
                } else {
                    z.cost <= budget && (!giant_toss_arena || is_giant_toss_escort(z.id))
                }
            });
            let Some(picked) = pick_weighted_spawn(candidates, rng) else {
                if spending_heavy_budget {
                    // The reservation is part of the total remaining budget.
                    heavy_budget = 0;
                    continue;
                }
                break;
            };

            result.push(ZombieSpawn { kind: picked.id, armor: picked.armor });
            budget -= picked.cost;
            heavy_budget = heavy_budget.saturating_sub(picked.cost);
            needs_giant = false;
            if picked.id == ZOMBIE_ZAMBONI {
                spawned_zomboni_this_wave = true;
            }
        }

        if spawned_zomboni_this_wave && bobsled_unlock_wave.is_none() {
            bobsled_unlock_wave = Some(wave_index + 2);
        }

        waves.push(result);
    }

    waves
}

fn pick_weighted_spawn(
    candidates: impl Iterator<Item = (ZombieConfig, u64)> + Clone,
    rng: &mut impl Rng,
) -> Option<ZombieConfig> {
    let total_weight: u64 = candidates.clone().map(|(_, weight)| weight).sum();
    if total_weight == 0 {
        return None;
    }
    let mut roll = rng.random_range(0..total_weight);
    for (zombie, weight) in candidates {
        if roll < weight {
            return Some(zombie);
        }
        roll -= weight;
    }
    None
}

pub(crate) fn enforce_full_pool_waves(waves: &mut [Vec<ZombieSpawn>]) {
    for wave in waves {
        for spawn in wave {
            if matches!(spawn.kind, ZOMBIE_SNORKEL | ZOMBIE_DOLPHIN_RIDER | ZOMBIE_BALLOON) {
                continue;
            }
            let base_helm = match spawn.kind {
                ZOMBIE_TRAFFIC_CONE => Some(CONE),
                ZOMBIE_PAIL => Some(BUCKET),
                _ => None,
            };
            spawn.kind = ZOMBIE_DUCKY_TUBE;
            spawn.armor.helm_type = spawn.armor.helm_type.or(base_helm);
            spawn.armor.shield_type = None;
        }
    }
}

pub(crate) fn limit_wave_payloads(waves: &mut [Vec<ZombieSpawn>]) {
    // Leave room for the WAVE header and respect the 64 KiB online response limit.
    const MAX_WAVE_PAYLOAD: usize = 1000;
    for wave in waves {
        let mut bytes = 0;
        let count = wave.iter().take_while(|spawn| {
            bytes += if spawn.armor == NO_SPAWN_ARMOR { 3 } else { 9 };
            bytes <= MAX_WAVE_PAYLOAD
        }).count();
        wave.truncate(count);
    }
}

pub(crate) fn reinforce_stage_waves(waves: &mut [Vec<ZombieSpawn>], rng: &mut impl Rng) {
    for (index, wave) in waves.iter_mut().enumerate() {
        let number = index + 1;
        if number % 10 != 0 && number % 3 != 0 {
            continue;
        }
        for spawn in wave {
            let mut armor = match spawn.kind {
                ZOMBIE_NORMAL | ZOMBIE_DUCKY_TUBE => spawn.armor,
                ZOMBIE_TRAFFIC_CONE => SpawnArmor { helm_type: Some(CONE), ..NO_SPAWN_ARMOR },
                ZOMBIE_PAIL => SpawnArmor { helm_type: Some(BUCKET), ..NO_SPAWN_ARMOR },
                ZOMBIE_NEWSPAPER => SpawnArmor { shield_type: Some(NEWSPAPER), ..NO_SPAWN_ARMOR },
                ZOMBIE_DOOR => SpawnArmor { shield_type: Some(DOOR), ..NO_SPAWN_ARMOR },
                _ => continue,
            };
            let add_helm = armor.extra_helm_type.is_none();
            let add_shield = spawn.kind != ZOMBIE_DUCKY_TUBE && armor.shield_type.is_none();
            if !(add_helm || add_shield) || !rng.random_bool(0.35) {
                continue;
            }
            if add_helm && (!add_shield || rng.random_bool(0.5)) {
                let helm = [CONE, BUCKET, FOOTBALL][rng.random_range(0..3)];
                if armor.helm_type.is_none() {
                    armor.helm_type = Some(helm);
                } else {
                    armor.extra_helm_type = Some(helm);
                }
            } else {
                armor.shield_type = Some(if rng.random_bool(0.5) { DOOR } else { NEWSPAPER });
            }
            if spawn.kind != ZOMBIE_DUCKY_TUBE {
                spawn.kind = ZOMBIE_NORMAL;
            }
            spawn.armor = armor;
        }
    }
}

pub fn roll_yeti_event(
    stage_cfg: &StageConfig,
    stage_index: usize,
    total_stages: usize,
    yeti_spawned: u8,
    active_seats: &[usize],
    rng: &mut impl Rng,
) -> Option<YetiEvent> {
    if yeti_spawned >= YETI_MAX_PER_RUN || active_seats.is_empty() {
        return None;
    }
    // Guarantee at least 1 Yeti per run on the penultimate stage (so the team can claim the reward on the final stage).
    let must_spawn = yeti_spawned == 0 && total_stages >= 2 && stage_index + 2 == total_stages;
    let chance_percent = if stage_index == 0 {
        0
    } else {
        12
    };
    if !must_spawn && rng.random_range(0..100) >= chance_percent {
        return None;
    }
    let total_waves = stage_cfg.total_waves();
    let min_w = (total_waves / 2).max(1);
    let max_w = total_waves.saturating_sub(2).max(min_w);
    let wave_index = rng.random_range(min_w..=max_w);
    let target_seat = active_seats[rng.random_range(0..active_seats.len())];
    Some(YetiEvent {
        wave_index,
        target_seat,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn egypt_config(overrides: serde_json::Value) -> GameConfig {
        let mut doc: serde_json::Value = serde_json::from_str(include_str!("../game_config.json")).unwrap();
        let theme = &mut doc["mapThemes"][0];
        theme["raceWeight"] = 1_000_000.into();
        theme.as_object_mut().unwrap().extend(overrides.as_object().unwrap().clone());
        GameConfig::parse(doc.to_string().as_bytes()).unwrap()
    }

    #[test]
    fn egypt_first_stage_and_difficulty_gates() {
        use Difficulty::*;
        let cfg = egypt_config(serde_json::json!({}));
        for difficulty in [Fast, Normal, Hard, Extreme] {
            let mut stages = build_configured_run_stages(difficulty, &cfg);
            let mut seen = false;
            for seed in 0..1024 {
                assign_stage_map_themes(&mut stages, difficulty, &cfg, &[1; 34], seed);
                for (i, stage) in stages.iter().enumerate() {
                    if i == 1 && matches!(difficulty, Hard | Extreme) {
                        seen |= stage.map_theme == MapTheme::AncientEgypt;
                    } else {
                        assert_eq!(stage.map_theme, MapTheme::Classic);
                    }
                }
            }
            assert_eq!(seen, matches!(difficulty, Hard | Extreme));
        }
    }

    #[test]
    fn egypt_race_cap_and_inclusive_bounds() {
        use serde_json::json;
        let hits = |overrides| {
            let cfg = egypt_config(overrides);
            let mut stages = [HARD_STAGES[0]; 4];
            let mut seen = [false; 4];
            for seed in 0..512 {
                assign_stage_map_themes(&mut stages, Difficulty::Hard, &cfg, &[1; 34], seed);
                let mut total = 0;
                for (i, stage) in stages.iter().enumerate() {
                    if stage.map_theme == MapTheme::AncientEgypt {
                        seen[i] = true;
                        total += 1;
                    }
                }
                assert!(total <= cfg.map_themes()[0].gates.race_max_per_run);
            }
            seen
        };
        assert!(hits(json!({"raceMaxPerRun":1}))[1]);
        assert_eq!(hits(json!({"raceMaxPerRun":0})), [false; 4]);
        assert_eq!(hits(json!({"raceAllowedDifficulties":[]})), [false; 4]);
        assert_eq!(hits(json!({"raceMaxStage":3, "raceMaxPerRun":4})), [false, true, true, false]);
        assert_eq!(hits(json!({"raceMaxStage":2, "raceMaxPerRun":4})), [false, true, false, false]);
    }

    #[test]
    fn difficulty_budget_multipliers_match_spec() {
        for (difficulty, budget, early, final_wave) in [
            (Difficulty::Fast, 0.70, 0.65, 1.20),
            (Difficulty::Normal, 0.95, 0.70, 1.35),
            (Difficulty::Hard, 1.15, 0.75, 1.50),
            (Difficulty::Extreme, 1.50, 0.80, 1.65),
        ] {
            let cfg = difficulty.config();
            assert_eq!((cfg.budget_multiplier, cfg.early_budget_multiplier, cfg.final_budget_multiplier),
                (budget, early, final_wave));
        }
        assert_eq!(Difficulty::Fast.stage_plant_picks(true, 0), 5);
        assert_eq!(Difficulty::Fast.stage_plant_picks(false, 0), 5);
        assert_eq!(Difficulty::Fast.stage_plant_picks(false, 2), 5);
        assert_eq!(Difficulty::Normal.stage_plant_picks(true, 0), 4);
        assert_eq!(Difficulty::Normal.stage_plant_picks(false, 2), 5);
        assert_eq!(Difficulty::Hard.stage_plant_picks(false, 2), 4);
        assert_eq!(Difficulty::Extreme.stage_plant_picks(false, 2), 4);
        assert_eq!(Difficulty::Fast.stage_clear_augment_picks(), 2);
        assert_eq!(Difficulty::Normal.stage_clear_augment_picks(), 2);
        assert_eq!(Difficulty::Hard.stage_clear_augment_picks(), 1);
        assert_eq!(Difficulty::Extreme.stage_clear_augment_picks(), 1);
        assert_eq!(Difficulty::Fast.max_experience(), 7_500);
        assert_eq!(Difficulty::Normal.max_experience(), 22_000);
        assert_eq!(Difficulty::Hard.max_experience(), 25_000);
        assert_eq!(Difficulty::Extreme.max_experience(), 39_000);
        assert_eq!(kill_experience(ZOMBIE_NORMAL), Some(10));
        assert_eq!(kill_experience(ZOMBIE_TRAFFIC_CONE), Some(20));
        assert_eq!(kill_experience(ZOMBIE_PAIL), Some(40));
        assert_eq!(kill_experience(ZOMBIE_DANCER), Some(50));
        assert_eq!(kill_experience(ZOMBIE_FOOTBALL), Some(60));
        assert_eq!(kill_experience(ZOMBIE_ZAMBONI), Some(70));
        assert_eq!(kill_experience(ZOMBIE_BOBSLED), Some(15));
        assert_eq!(kill_experience(ZOMBIE_GARGANTUAR), Some(100));
        assert_eq!(kill_experience(ZOMBIE_REDEYE_GARGANTUAR), Some(150));
        assert_eq!(kill_experience(ZOMBIE_YETI), Some(100));
        assert_eq!(kill_experience(ZOMBIE_BACKUP_DANCER), Some(0));
        assert_eq!(kill_experience(ZOMBIE_IMP), Some(0));
    }
}

#[cfg(test)]
mod progression_tests {
    use super::*;
    use rand::{SeedableRng, rngs::StdRng};

    #[test]
    fn explorer_is_filtered_before_sampling_without_resetting_custom_pool() {
        let stage = StageConfig { map: StageMap::Night, map_theme: MapTheme::Classic, flags: 2, base: 32.0, step: 1.0, zombie_pool: FAST_NIGHT_POOL };
        let config = GameConfig::parse(br#"{"waves":{"stages":{"fast":{"1":{"zombiePool":[0,33]},"2":{"zombiePool":[0,33]}}}}}"#).unwrap();
        let sample = |key, ext: &[u64], full| generate_room_waves(
            &stage, key, ext, Difficulty::Fast, 0.0, false, full, false, false,
            &mut StdRng::seed_from_u64(42), &config, SeatModifiers::STANDARD);
        let enabled = [1; 7];
        let waves = sample("2", &enabled, false);
        assert!(waves.iter().skip(3).flatten().any(|z| z.kind == ZOMBIE_EXPLORER && z.armor == NO_SPAWN_ARMOR));
        assert!(waves.iter().take(3).flatten().all(|z| z.kind != ZOMBIE_EXPLORER));
        for waves in [sample("1", &enabled, false), sample("2", &[], false), sample("2", &[0; 7], false)] {
            assert!(waves.iter().flatten().all(|z| matches!(z.kind, ZOMBIE_NORMAL | ZOMBIE_FLAG)));
        }
        assert!(sample("2", &enabled, true).iter().flatten().all(|z| z.kind != ZOMBIE_EXPLORER));
        assert!(stage_candidates(&stage, &[33], Difficulty::Fast.config(), 0.0, &config, true)
            .iter().all(|(z, _)| z.id != ZOMBIE_EXPLORER));
        assert_eq!(configured_kill_xp(&config, ZOMBIE_EXPLORER, 0), Some(50));
        let custom = GameConfig::parse(br#"{"waves":{"zombies":{"33":{"killXp":88}}}}"#).unwrap();
        assert_eq!(configured_kill_xp(&custom, ZOMBIE_EXPLORER, 0), Some(88));
    }

    #[test]
    fn seat_elite_weight_leaves_tier_two_and_a_half_and_redeyes_at_baseline() {
        let config = GameConfig::parse(br#"{"variants":[null,{"elite":true}]}"#).unwrap();
        let seat = config.seat_modifiers(3);
        for id in [ZOMBIE_PAIL, ZOMBIE_DOOR, ZOMBIE_SNORKEL, ZOMBIE_REDEYE_GARGANTUAR] {
            assert_eq!(seat_elite_weight(*zombie_config(id).unwrap(), 100, seat), 100);
        }
        assert_eq!(seat_elite_weight(*zombie_config(ZOMBIE_FOOTBALL).unwrap(), 100, seat), 160);

        let stage = &stages_for_difficulty(Difficulty::Hard)[0];
        let pool = stage_candidates(stage, stage.zombie_pool, Difficulty::Hard.config(), 0.2, &config, false);
        let (recipe, weight) = pool.iter().find(|(z, _)| z.armor == ARMORED_SPAWNS[0].1.armor).unwrap();
        assert_eq!(seat_elite_weight(*recipe, *weight, seat), *weight);

        let mut rng = StdRng::seed_from_u64(1);
        let waves = generate_room_waves(stage, "1", &[], Difficulty::Hard, 0.0, false, false, false, false,
            &mut rng, &config, seat);
        assert!(!waves[0].is_empty());
        assert!(waves[0].iter().all(|spawn| {
            spawn.armor == NO_SPAWN_ARMOR && zombie_config(spawn.kind).unwrap().min_wave == 1
        }));
    }

    #[test]
    fn giant_toss_arena_keeps_warmup_pure_then_pairs_every_giant() {
        let mut rng = StdRng::seed_from_u64(67);
        for difficulty in [Difficulty::Fast, Difficulty::Normal, Difficulty::Hard, Difficulty::Extreme] {
            for stage in stages_for_difficulty(difficulty) {
                let mut waves = generate_room_waves(stage, "2", &[], difficulty, 0.75, true, false, false, false, &mut rng, &GameConfig::empty(), SeatModifiers::STANDARD);
                reinforce_stage_waves(&mut waves, &mut rng);
                limit_wave_payloads(&mut waves);
                for (index, wave) in waves.iter().enumerate() {
                    assert!(wave.len() <= MAX_WAVE_ENTRIES);
                    assert!(wave.iter().all(|spawn| is_giant_toss_escort(spawn.kind) || is_giant(spawn.kind)));
                    if index < 2 {
                        assert!(!wave.is_empty() && wave.iter().all(|spawn| is_giant_toss_escort(spawn.kind)));
                        continue;
                    }
                    assert!(wave.iter().any(|spawn| is_giant(spawn.kind)));
                    for (index, spawn) in wave.iter().enumerate().filter(|(_, spawn)| is_giant(spawn.kind)) {
                        assert_eq!(index % 3, 2);
                        assert!(wave[index - 2..index].iter().all(|escort| is_giant_toss_escort(escort.kind)));
                        assert!(spawn.armor == NO_SPAWN_ARMOR);
                    }
                }
            }
        }
    }

    #[test]
    fn late_giants_enter_the_pool_earlier() {
        let stage = HARD_STAGES.last().unwrap();
        for (progress, white, red) in [(0.64, 10, 15), (0.65, 6, 9)] {
            let candidates = stage_candidates(stage, stage.zombie_pool, Difficulty::Hard.config(), progress, &GameConfig::empty(), false);
            for (kind, expected_wave) in [(ZOMBIE_GARGANTUAR, white), (ZOMBIE_REDEYE_GARGANTUAR, red)] {
                let (candidate, _) = candidates.iter().find(|(z, _)| z.id == kind).unwrap();
                assert_eq!(candidate.min_wave, expected_wave);
            }
        }
    }

    #[test]
    fn late_flag_waves_concentrate_heavies_and_respect_limits() {
        let stage = HARD_STAGES.last().unwrap();
        let mut rng = StdRng::seed_from_u64(53);
        for progress in [0.55, 0.75, 1.0] {
            let mut counts = [(0, 0); 2];
            for _ in 0..32 {
                let mut waves = generate_stage_waves(stage, Difficulty::Hard.config(), progress, &mut rng);
                assert!(waves.iter().all(|wave| wave.len() <= MAX_WAVE_ENTRIES));
                limit_wave_payloads(&mut waves);
                assert!(waves[19].iter().any(|z| z.kind == ZOMBIE_FOOTBALL));
                assert!(waves[19].iter().any(|z| is_giant(z.kind)));
                for (index, wave) in waves.iter().enumerate().skip(5) {
                    let (heavy, total) = &mut counts[usize::from((index + 1) % 10 == 0)];
                    *heavy += wave.iter().filter(|z| is_heavy(z.kind)).count();
                    *total += wave.len();
                    assert!(wave.iter().map(|z| if z.armor == NO_SPAWN_ARMOR { 3 } else { 9 }).sum::<usize>() <= 1000);
                }
            }
            let [(regular_heavy, regular_total), (flag_heavy, flag_total)] = counts;
            assert!(flag_heavy * regular_total * 4 > regular_heavy * flag_total * 5);
        }
    }

    #[test]
    fn unspendable_heavy_reservation_returns_to_the_regular_pool() {
        let mut rng = StdRng::seed_from_u64(15);
        let stage = FAST_STAGES[0];
        let difficulty = Difficulty::Fast.config();
        let waves = generate_stage_waves(&stage, difficulty, 1.0, &mut rng);
        let flag_budget = (base_wave_budget(&stage, 10) * difficulty.budget_multiplier).ceil();
        let flag_budget = ((flag_budget * difficulty.final_budget_multiplier).round() * DEFAULT_FLAG_BUDGET_MULTIPLIER).ceil() as u32;
        let costs: u32 = waves[9].iter().map(|z| {
            if z.armor == NO_SPAWN_ARMOR {
                zombie_config(z.kind).unwrap().cost
            } else {
                ARMORED_SPAWNS.iter().find(|(_, recipe)| recipe.id == z.kind && recipe.armor == z.armor).unwrap().1.cost
            }
        }).sum();
        assert_eq!(costs, flag_budget);
    }

    #[test]
    fn candidate_weights_follow_regular_progress_and_water_gates() {
        // Each case expects the basic weight and the armored counts (total, water-only).
        for (difficulty, index, basic_weight, armored_count, water_armored_count) in [
            (Difficulty::Fast, 0, 4000, 0, 0),
            (Difficulty::Normal, 3, 2400, 9, 2),
            (Difficulty::Hard, 8, 800, 12, 0),
            (Difficulty::Extreme, 11, 800, 12, 0),
        ] {
            let stages = stages_for_difficulty(difficulty);
            let stage = &stages[index];
            let progress = stage_progress(stages, index);
            let candidates = stage_candidates(stage, stage.zombie_pool, difficulty.config(), progress, &GameConfig::empty(), false);
            let basic = candidates
                .iter()
                .find(|(z, _)| z.id == ZOMBIE_NORMAL && z.armor == NO_SPAWN_ARMOR)
                .unwrap();
            assert_eq!(basic.1, basic_weight, "{difficulty:?} {:?}", stage.map);

            let armored = || candidates.iter().filter(|(z, _)| z.armor != NO_SPAWN_ARMOR);
            assert_eq!(
                armored().count(),
                armored_count,
                "{difficulty:?} {:?} armored candidates",
                stage.map
            );
            assert_eq!(
                armored()
                    .filter(|(z, _)| z.row_type == RowConstraint::WaterOnly)
                    .count(),
                water_armored_count,
                "{difficulty:?} {:?} water-only armored candidates",
                stage.map
            );
        }
    }

    #[test]
    fn snow_skating_map_filter_excludes_roof_even_with_fog_enabled() {
        for map in [StageMap::Day, StageMap::Night, StageMap::Pool] {
            assert!(snow_skating_map_allowed(map, false));
        }
        assert!(!snow_skating_map_allowed(StageMap::Fog, false));
        assert!(snow_skating_map_allowed(StageMap::Fog, true));
        assert!(!snow_skating_map_allowed(StageMap::Roof, true));
    }

    #[test]
    fn full_pool_converts_flag_waves_and_preserves_duck_armor() {
        let mut rng = StdRng::seed_from_u64(41);
        let stage = StageConfig { map: StageMap::Pool, ..HARD_STAGES[0] };
        let mut waves = generate_room_waves(&stage, "1", &[], Difficulty::Hard, 0.5, false, true, false, false, &mut rng, &GameConfig::empty(), SeatModifiers::STANDARD);
        let armored = SpawnArmor { helm_type: Some(BUCKET), extra_helm_type: Some(CONE), shield_type: None };
        waves[0].push(ZombieSpawn { kind: ZOMBIE_DUCKY_TUBE, armor: armored });
        enforce_full_pool_waves(&mut waves);
        assert_eq!(waves.len(), stage.total_waves() as usize);
        assert!(waves.iter().flatten().all(|spawn| matches!(spawn.kind, ZOMBIE_DUCKY_TUBE | ZOMBIE_SNORKEL | ZOMBIE_DOLPHIN_RIDER | ZOMBIE_BALLOON)));
        assert_eq!(waves[0].last().unwrap().armor, armored);
    }

    #[test]
    fn regular_run_keeps_stage_progress_and_waves_fit() {
        let mut rng = StdRng::seed_from_u64(17);
        for difficulty in [Difficulty::Fast, Difficulty::Normal, Difficulty::Hard, Difficulty::Extreme] {
            let stages = build_run_stages(difficulty, &mut rng);
            assert_eq!(stages.len(), stages_for_difficulty(difficulty).len());
            assert_eq!(stage_progress(&stages, 3), 3.0 / (stages.len() - 1) as f32);
            assert_eq!(stage_progress(&stages, stages.len() - 1), 1.0);
            for (index, stage) in stages.iter().enumerate() {
                for _ in 0..16 {
                    let waves = generate_stage_waves(stage, difficulty.config(), stage_progress(&stages, index), &mut rng);
                    assert_eq!(waves.len(), stage.total_waves() as usize);
                    assert!(waves.iter().all(|wave| !wave.is_empty() && wave.len() <= 159));
                    assert!(stage.map.is_six_row() || waves.iter().flatten().all(|z| z.kind != ZOMBIE_DUCKY_TUBE));
                }
            }
        }
    }

    #[test]
    fn lightning_night_adds_digger_except_on_roof() {
        let mut rng = StdRng::seed_from_u64(99);
        let config = GameConfig::parse(br#"{"waves":{"zombies":{"17":{"weight":1000000}}}}"#).unwrap();
        let day_stage = StageConfig { map: StageMap::Day, ..NORMAL_STAGES[0] };
        let day_waves = generate_room_waves(&day_stage, "1", &[], Difficulty::Normal, 0.5, false, false, false, true, &mut rng, &config, SeatModifiers::STANDARD);
        assert!(day_waves.iter().skip(4).flatten().any(|z| z.kind == ZOMBIE_DIGGER));

        let roof_stage = StageConfig { map: StageMap::Roof, ..NORMAL_STAGES[5] };
        let roof_waves = generate_room_waves(&roof_stage, "1", &[], Difficulty::Normal, 0.9, false, false, false, true, &mut rng, &config, SeatModifiers::STANDARD);
        assert!(roof_waves.iter().flatten().all(|z| z.kind != ZOMBIE_DIGGER));
    }

    #[test]
    fn column_waves_honor_nerf_config_and_caps() {
        let config = GameConfig::parse(include_bytes!("../game_config.json")).unwrap();
        let mut rng = StdRng::seed_from_u64(42);
        let front_seat = config.seat_modifiers(3);
        assert_eq!(front_seat.budget_mult, 2.0);
        let allowed_variants: Vec<(u32, SpawnArmor)> = ARMORED_SPAWNS
            .iter()
            .take(8)
            .filter(|(_, cfg)| cfg.id != ZOMBIE_DUCKY_TUBE)
            .map(|(_, cfg)| (cfg.id, cfg.armor))
            .collect();

        for _ in 0..8 {
            let waves = generate_column_waves(&mut rng, &config, front_seat);
            assert_eq!(waves.len(), 20);
            for (index, wave) in waves.iter().enumerate() {
                let wave_num = index + 1;
                if wave_num <= 3 {
                    assert!(wave.len() <= (12.0_f32 * 1.35).round() as usize);
                }
                if wave_num == 20 {
                    assert!(wave.len() <= (62.0_f32 * 1.85 * 1.35).round() as usize);
                }
                let threats = wave
                    .iter()
                    .filter(|z| matches!(z.kind, ZOMBIE_JACK_IN_THE_BOX | ZOMBIE_EXPLORER))
                    .count();
                assert!(threats <= 2, "wave {wave_num} had {threats} threat zombies");
                for spawn in wave {
                    assert_ne!(spawn.kind, ZOMBIE_REDEYE_GARGANTUAR);
                    assert_ne!(spawn.kind, ZOMBIE_DUCKY_TUBE);
                    if spawn.armor != NO_SPAWN_ARMOR {
                        assert!(allowed_variants.contains(&(spawn.kind, spawn.armor)));
                    }
                }
            }
        }
    }

    #[test]
    fn ancient_egypt_race_stage1_exempts_explorer_with_bias_and_early_wave_guard() {
        let cfg = GameConfig::parse(include_bytes!("../game_config.json")).unwrap();
        let mut ext = vec![0u64; 34];
        ext[6] = 0xDEAD_BEEF; // Explorer slot 6
        ext[ANCIENT_EGYPT_SLOT] = 0x1111_2222;

        let mut classic_stage = FAST_STAGES[0];
        classic_stage.map_theme = MapTheme::Classic;
        let mut egypt_stage = FAST_STAGES[0];
        egypt_stage.map_theme = MapTheme::AncientEgypt;

        // Weight boost in stage_candidates: 1.5x for Explorer only on AncientEgypt
        let pool = [ZOMBIE_NORMAL, ZOMBIE_EXPLORER];
        let classic_w = stage_candidates(&classic_stage, &pool, Difficulty::Fast.config(), 0.0, &cfg, false)
            .into_iter().find(|(z, _)| z.id == ZOMBIE_EXPLORER).unwrap().1;
        let egypt_w = stage_candidates(&egypt_stage, &pool, Difficulty::Fast.config(), 0.0, &cfg, false)
            .into_iter().find(|(z, _)| z.id == ZOMBIE_EXPLORER).unwrap().1;
        assert_eq!(egypt_w, ((classic_w as f64) * 1.5).floor() as u64);
        assert!(!is_heavy(ZOMBIE_EXPLORER));

        // Stage 1 Classic still excludes Explorer; Stage 1 AncientEgypt allows Explorer from wave 4+
        let mut seen_egypt_explorer = false;
        for seed in 0..64u64 {
            let mut rng_c = StdRng::seed_from_u64(seed);
            let classic_waves = generate_room_waves(
                &classic_stage, "1", &ext, Difficulty::Fast, 0.0,
                false, false, false, false, &mut rng_c, &cfg, SeatModifiers::STANDARD,
            );
            assert!(classic_waves.iter().flatten().all(|s| s.kind != ZOMBIE_EXPLORER));

            let mut rng_e = StdRng::seed_from_u64(seed);
            let egypt_waves = generate_room_waves(
                &egypt_stage, "1", &ext, Difficulty::Fast, 0.0,
                false, false, false, false, &mut rng_e, &cfg, SeatModifiers::STANDARD,
            );
            for (idx, w) in egypt_waves.iter().enumerate() {
                if idx < 3 {
                    assert!(w.iter().all(|s| s.kind != ZOMBIE_EXPLORER), "waves 1-3 must protect against Explorer");
                } else if w.iter().any(|s| s.kind == ZOMBIE_EXPLORER) {
                    seen_egypt_explorer = true;
                }
            }
        }
        assert!(seen_egypt_explorer, "expected Explorer to spawn in AncientEgypt Stage 1 wave 4+");
    }

    #[test]
    fn ancient_egypt_custom_pool_on_later_stage_respects_explorer_exclusion() {
        let cfg = GameConfig::parse(br#"{
            "waves": {
                "stages": {
                    "fast": {
                        "2": {
                            "zombiePool": [0, 2, 4]
                        }
                    }
                }
            }
        }"#).unwrap();
        let mut ext = vec![0u64; 34];
        ext[6] = 0xDEAD_BEEF;
        ext[ANCIENT_EGYPT_SLOT] = 0x1111_2222;
        let mut egypt_stage = FAST_STAGES[0];
        egypt_stage.map_theme = MapTheme::AncientEgypt;
        for seed in 0..32u64 {
            let mut rng = StdRng::seed_from_u64(seed);
            let waves = generate_room_waves(
                &egypt_stage, "2", &ext, Difficulty::Fast, 0.5,
                false, false, false, false, &mut rng, &cfg, SeatModifiers::STANDARD,
            );
            assert!(
                waves.iter().flatten().all(|s| s.kind != ZOMBIE_EXPLORER),
                "Stage 2 custom zombiePool excluding Explorer must not be overridden on AncientEgypt"
            );
        }
    }

    #[test]
    fn map_meta_ids_unique_and_exhaustive() {
        let mut seen = std::collections::BTreeSet::new();
        assert_eq!(MAP_METAS.len(), 9);
        for meta in MAP_METAS {
            assert!(!meta.id.is_empty());
            assert!(!meta.name.is_empty());
            assert!(!meta.short_name.is_empty());
            assert!(seen.insert(meta.id), "duplicate MapMeta id {}", meta.id);
            assert_eq!(map_meta_by_id(meta.id), Some(meta));
        }
        assert_eq!(map_meta_by_id("unknown_map"), None);

        for (map, expected_id) in [
            (StageMap::Day, "day"),
            (StageMap::Night, "night"),
            (StageMap::Pool, "pool"),
            (StageMap::Fog, "night_pool"),
            (StageMap::Roof, "roof"),
        ] {
            let meta = map.meta();
            assert_eq!(meta.id, expected_id);
            assert_eq!(meta.category, MapCategory::Classic);
        }
        assert_eq!(MapTheme::Classic.meta(), None);
        let egypt = MapTheme::AncientEgypt.meta().unwrap();
        assert_eq!((egypt.id, egypt.name, egypt.short_name, egypt.category), ("ancient_egypt", "神秘埃及", "埃及", MapCategory::Expansion));
        let dark = MapTheme::DarkAges.meta().unwrap();
        assert_eq!((dark.id, dark.name, dark.short_name, dark.category), ("dark_ages", "黑暗时代", "黑暗", MapCategory::Expansion));
    }

    #[test]
    fn resolve_effective_and_effective_map_meta_fallbacks() {
        let mut egypt_day = FAST_STAGES[0];
        egypt_day.map = StageMap::Day;
        egypt_day.map_theme = MapTheme::AncientEgypt;

        // Normal AncientEgypt on Day (and with non-conflicting mutator)
        assert_eq!(effective_map_meta(&egypt_day, None, false).id, "ancient_egypt");
        assert_eq!(effective_map_meta(&egypt_day, Some("portal"), false).id, "ancient_egypt");

        // 6 fallback/override classes
        let boss_eff = egypt_day.resolve_effective(None, true);
        assert_eq!((boss_eff.map, boss_eff.map_theme), (StageMap::Roof, MapTheme::Classic));
        assert_eq!(effective_map_meta(&egypt_day, None, true).id, "boss");

        let pool_eff = egypt_day.resolve_effective(Some(FULL_POOL), false);
        assert_eq!((pool_eff.map, pool_eff.map_theme), (StageMap::Pool, MapTheme::Classic));
        assert_eq!(effective_map_meta(&egypt_day, Some(FULL_POOL), false).id, "pool");

        let col_eff = egypt_day.resolve_effective(Some(COLUMN_LIKE_YOU_SEE_EM), false);
        assert_eq!((col_eff.map, col_eff.map_theme), (StageMap::Roof, MapTheme::Classic));
        assert_eq!(effective_map_meta(&egypt_day, Some(COLUMN_LIKE_YOU_SEE_EM), false).id, "roof");

        let ww_eff = egypt_day.resolve_effective(Some(WATERWAY_TRACKS), false);
        assert_eq!((ww_eff.map, ww_eff.map_theme), (StageMap::Day, MapTheme::Classic));
        assert_eq!(effective_map_meta(&egypt_day, Some(WATERWAY_TRACKS), false).id, "waterway_tracks");

        let ln_eff = egypt_day.resolve_effective(Some(LIGHTNING_NIGHT), false);
        assert_eq!((ln_eff.map, ln_eff.map_theme), (StageMap::Day, MapTheme::Classic));
        assert_eq!(effective_map_meta(&egypt_day, Some(LIGHTNING_NIGHT), false).id, "day");

        // Base map mismatch guard
        let mismatched = StageConfig { map: StageMap::Night, map_theme: MapTheme::AncientEgypt, ..FAST_STAGES[1] };
        assert_eq!(mismatched.resolve_effective(None, false).map_theme, MapTheme::Classic);
        assert_eq!(effective_map_meta(&mismatched, None, false).id, "night");

        let dark_mismatch = StageConfig { map: StageMap::Day, map_theme: MapTheme::DarkAges, ..FAST_STAGES[0] };
        assert_eq!(dark_mismatch.resolve_effective(None, false).map_theme, MapTheme::Classic);
        assert_eq!(effective_map_meta(&dark_mismatch, None, false).id, "day");
    }

    #[test]
    fn tomb_raiser_slot_gating_egypt_weight_and_water_exclusion() {
        let config = GameConfig::empty();
        assert_eq!(configured_kill_xp(&config, ZOMBIE_TOMB_RAISER, 0), Some(50));
        assert!(is_breachable_zombie(ZOMBIE_TOMB_RAISER));
        let disabled = [0u64; 11];
        let mut enabled = [0u64; 11];
        enabled[TOMB_RAISER_SLOT] = 0xDEAD_BEEF;
        assert!(!has_tomb_raiser(&disabled));
        assert!(has_tomb_raiser(&enabled));

        let mut egypt_stage = FAST_STAGES[0];
        egypt_stage.map = StageMap::Day;
        egypt_stage.map_theme = MapTheme::AncientEgypt;
        let classic_stage = FAST_STAGES[1];
        let pool = [ZOMBIE_NORMAL, ZOMBIE_TOMB_RAISER];
        let w_classic = stage_candidates(&classic_stage, &pool, Difficulty::Normal.config(), 0.2, &config, false)
            .into_iter().find(|(z, _)| z.id == ZOMBIE_TOMB_RAISER).unwrap().1;
        let w_egypt = stage_candidates(&egypt_stage, &pool, Difficulty::Normal.config(), 0.2, &config, false)
            .into_iter().find(|(z, _)| z.id == ZOMBIE_TOMB_RAISER).unwrap().1;
        assert!(w_egypt > w_classic, "Egypt theme should boost Tomb Raiser weight: {w_egypt} vs {w_classic}");
        // Mixed-water (waterway_tracks) must exclude Tomb Raiser
        assert!(stage_candidates(&classic_stage, &pool, Difficulty::Normal.config(), 0.2, &config, true)
            .into_iter().all(|(z, _)| z.id != ZOMBIE_TOMB_RAISER));
    }

    #[test]
    fn race_mode_tomb_raiser_excluded_on_stage1_and_enabled_on_stage2_plus() {
        let config = GameConfig::parse(include_bytes!("../game_config.json")).unwrap();
        let mut ext_on = [0u64; 11];
        ext_on[TOMB_RAISER_SLOT] = 0xCAFE_BABE;
        let ext_off = [0u64; 11];

        for difficulty in [Difficulty::Fast, Difficulty::Normal, Difficulty::Hard, Difficulty::Extreme] {
            let stages = stages_for_difficulty(difficulty);
            // Stage 1 (both Classic and AncientEgypt) must NEVER spawn Tomb Raiser (36).
            for theme in [MapTheme::Classic, MapTheme::AncientEgypt] {
                let mut s1 = stages[0];
                s1.map_theme = theme;
                for seed in 0..32u64 {
                    let mut rng = rand::rngs::StdRng::seed_from_u64(seed);
                    let waves = generate_room_waves(
                        &s1, "1", &ext_on, difficulty, 0.0, false, false, false, false, &mut rng, &config, SeatModifiers::STANDARD,
                    );
                    assert!(
                        waves.iter().flatten().all(|z| z.kind != ZOMBIE_TOMB_RAISER),
                        "Race {difficulty:?} stage 1 ({theme:?}) must forbid Tomb Raiser"
                    );
                }
            }
            // Stage 2..end: config zombiePool includes 36, and waves spawn 36 when slot 10 is enabled
            // (and never when slot 10 is disabled).
            let key = difficulty.config_key();
            for (idx, st) in stages.iter().enumerate().skip(1) {
                let stage_key = (idx + 1).to_string();
                let pool_json = config
                    .value(&["waves", "stages", key, &stage_key, "zombiePool"])
                    .and_then(serde_json::Value::as_array)
                    .expect("configured zombiePool");
                assert!(
                    pool_json.iter().any(|v| v.as_u64() == Some(u64::from(ZOMBIE_TOMB_RAISER))),
                    "game_config.json {key} stage {stage_key} must include 36"
                );
                let mut seen_on = false;
                for seed in 0..64u64 {
                    let mut rng = rand::rngs::StdRng::seed_from_u64(seed);
                    let waves_on = generate_room_waves(
                        st, &stage_key, &ext_on, difficulty, 0.5, false, false, false, false, &mut rng, &config, SeatModifiers::STANDARD,
                    );
                    if waves_on.iter().flatten().any(|z| z.kind == ZOMBIE_TOMB_RAISER) {
                        seen_on = true;
                        break;
                    }
                }
                assert!(seen_on, "Race {difficulty:?} stage {stage_key} should spawn Tomb Raiser with slot 10");

                let mut rng = rand::rngs::StdRng::seed_from_u64(42);
                let waves_off = generate_room_waves(
                    st, &stage_key, &ext_off, difficulty, 0.5, false, false, false, false, &mut rng, &config, SeatModifiers::STANDARD,
                );
                assert!(
                    waves_off.iter().flatten().all(|z| z.kind != ZOMBIE_TOMB_RAISER),
                    "Race {difficulty:?} stage {stage_key} must forbid Tomb Raiser without slot 10"
                );
            }
        }
    }

    #[test]
    fn race_mode_snow_weather_honors_custom_pool_gates_tomb_raiser_and_filters_water_zombies() {
        let config = GameConfig::parse(include_bytes!("../game_config.json")).unwrap();
        let mut ext_on = [0u64; 11];
        ext_on[EXPLORER_SLOT] = 0xDEAD_BEEF;
        ext_on[TOMB_RAISER_SLOT] = 0xCAFE_BABE;
        let ext_off = [0u64; 11];

        // 1. Stage 1 in snow weather must strictly forbid both Tomb Raiser (36) and Explorer (33) across all difficulties.
        for difficulty in [Difficulty::Fast, Difficulty::Normal, Difficulty::Hard, Difficulty::Extreme] {
            let s1 = stages_for_difficulty(difficulty)[0];
            let mut saw_bobsled = false;
            for seed in 0..32u64 {
                let mut rng = StdRng::seed_from_u64(seed);
                let waves = generate_room_waves(
                    &s1, "1", &ext_on, difficulty, 0.0, false, false, true, false, &mut rng, &config, SeatModifiers::STANDARD,
                );
                assert!(
                    waves.iter().flatten().all(|z| z.kind != ZOMBIE_TOMB_RAISER && z.kind != ZOMBIE_EXPLORER),
                    "Race {difficulty:?} stage 1 snow must forbid 33 and 36"
                );
                if waves.iter().flatten().any(|z| z.kind == ZOMBIE_BOBSLED) {
                    saw_bobsled = true;
                }
            }
            assert!(saw_bobsled, "Race {difficulty:?} stage 1 snow should spawn Bobsled");
        }

        // 2. Stage 2+ in snow weather (both 5-row land and 6-row frozen pool) honors game_config.json zombiePool:
        //    spawns 33, 36, and Bobsled when slots 6+10 are enabled, and NEVER spawns water-only zombies (10/11/14).
        let cases = [
            (Difficulty::Fast, 1usize, "2"),   // Night (5-row)
            (Difficulty::Hard, 1usize, "2"),   // Day (5-row)
            (Difficulty::Fast, 2usize, "3"),   // Pool (6-row frozen pool)
            (Difficulty::Normal, 4usize, "5"), // Fog (6-row frozen pool)
        ];
        for (difficulty, stage_idx, stage_key) in cases {
            let st = stages_for_difficulty(difficulty)[stage_idx];
            let mut saw_explorer = false;
            let mut saw_tomb_raiser = false;
            let mut saw_bobsled = false;
            for seed in 0..64u64 {
                let mut rng = StdRng::seed_from_u64(seed);
                let waves = generate_room_waves(
                    &st, stage_key, &ext_on, difficulty, 0.5, false, false, true, false, &mut rng, &config, SeatModifiers::STANDARD,
                );
                for z in waves.iter().flatten() {
                    assert!(
                        !matches!(z.kind, ZOMBIE_DUCKY_TUBE | ZOMBIE_SNORKEL | ZOMBIE_DOLPHIN_RIDER),
                        "Race {difficulty:?} stage {stage_key} snow must filter water-only zombie {}",
                        z.kind
                    );
                    if z.kind == ZOMBIE_EXPLORER { saw_explorer = true; }
                    if z.kind == ZOMBIE_TOMB_RAISER { saw_tomb_raiser = true; }
                    if z.kind == ZOMBIE_BOBSLED { saw_bobsled = true; }
                }
            }
            assert!(saw_explorer, "Race {difficulty:?} stage {stage_key} snow should spawn Explorer (33) with slot 6");
            assert!(saw_tomb_raiser, "Race {difficulty:?} stage {stage_key} snow should spawn Tomb Raiser (36) with slot 10");
            assert!(saw_bobsled, "Race {difficulty:?} stage {stage_key} snow should spawn Bobsled");

            // 3. Without slots 6 & 10, snow stage 2+ must NEVER spawn 33 or 36.
            let mut rng = StdRng::seed_from_u64(42);
            let waves_off = generate_room_waves(
                &st, stage_key, &ext_off, difficulty, 0.5, false, false, true, false, &mut rng, &config, SeatModifiers::STANDARD,
            );
            assert!(
                waves_off.iter().flatten().all(|z| z.kind != ZOMBIE_EXPLORER && z.kind != ZOMBIE_TOMB_RAISER),
                "Race {difficulty:?} stage {stage_key} snow must forbid 33/36 without extension slots"
            );
        }

        // 4. Custom zombiePool in game_config.json is respected in snow weather instead of falling back to static pools.
        let custom_cfg = GameConfig::parse(
            br#"{"waves":{"stages":{"fast":{"2":{"zombiePool":[0,36]}}}}}"#,
        ).unwrap();
        let st = FAST_STAGES[1];
        let mut saw_tr = false;
        let mut saw_bobsled = false;
        for seed in 0..32u64 {
            let mut rng = StdRng::seed_from_u64(seed);
            let waves = generate_room_waves(
                &st, "2", &ext_on, Difficulty::Fast, 0.0, false, false, true, false, &mut rng, &custom_cfg, SeatModifiers::STANDARD,
            );
            for z in waves.iter().flatten() {
                assert!(
                    matches!(z.kind, ZOMBIE_NORMAL | ZOMBIE_FLAG | ZOMBIE_TOMB_RAISER | ZOMBIE_BOBSLED),
                    "Custom snow zombiePool [0,36] must not leak static pool zombie {}",
                    z.kind
                );
                if z.kind == ZOMBIE_TOMB_RAISER { saw_tr = true; }
                if z.kind == ZOMBIE_BOBSLED { saw_bobsled = true; }
            }
        }
        assert!(saw_tr && saw_bobsled, "Custom snow zombiePool [0,36] should spawn both Tomb Raiser and Bobsled");
    }
}
