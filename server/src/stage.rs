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
pub const ZOMBIE_REDEYE_GARGANTUAR: u32 = 32;

pub const MAX_DIFFICULTY: u8 = 3;
pub const MAX_MOWER_MASK: u8 = 0x7F;
pub const YETI_MAX_PER_RUN: u8 = 3;
pub const MAX_LEVEL: usize = 6;
pub const FAST_LEVEL_REQUIREMENTS: [u32; 5] = [800, 1_100, 1_500, 1_800, 2_300];
pub const NORMAL_LEVEL_REQUIREMENTS: [u32; 5] = [2_500, 3_500, 4_500, 5_500, 6_000];
pub const HARD_LEVEL_REQUIREMENTS: [u32; 5] = [3_000, 4_000, 5_000, 6_000, 7_000];
pub const EXTREME_LEVEL_REQUIREMENTS: [u32; 5] = [4_800, 6_200, 7_800, 9_400, 10_800];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Difficulty {
    Fast = 0,
    Normal = 1,
    Hard = 2,
    Extreme = 3,
}

impl Difficulty {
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
                budget_multiplier: 0.8,
                elite_weight_multiplier: 1.1,
                giga_weight_multiplier: 0.25,
            },
            Self::Normal => DifficultyConfig {
                budget_multiplier: 1.1,
                elite_weight_multiplier: 1.4,
                giga_weight_multiplier: 0.60,
            },
            Self::Hard => DifficultyConfig {
                budget_multiplier: 1.6,
                elite_weight_multiplier: 1.8,
                giga_weight_multiplier: 1.20,
            },
            Self::Extreme => DifficultyConfig {
                budget_multiplier: 2.3,
                elite_weight_multiplier: 2.5,
                giga_weight_multiplier: 2.00,
            },
        }
    }

    pub fn stage_clear_plant_picks(self) -> u8 {
        match self {
            Self::Fast | Self::Normal => 3,
            Self::Hard | Self::Extreme => 2,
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
    pub elite_weight_multiplier: f32,
    pub giga_weight_multiplier: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StageMap {
    Day = 0,
    Night = 1,
    Pool = 2,
    Fog = 3,
    Roof = 4,
    Lightning = 5,
}

impl StageMap {
    pub fn rows(self) -> u8 {
        match self {
            Self::Pool | Self::Fog => 6,
            Self::Day | Self::Night | Self::Roof | Self::Lightning => 5,
        }
    }

    pub fn is_six_row(self) -> bool {
        self.rows() == 6
    }

    pub fn is_lightning(self) -> bool {
        matches!(self, Self::Lightning)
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
    pub id: u32,
    pub cost: u32,
    pub weight: u32,
    pub min_wave: u32,
    pub row_type: RowConstraint,
    pub is_elite: bool,
    pub requires_ice_trail: bool,
}

pub const ZOMBIE_REGISTRY: &[ZombieConfig] = &[
    ZombieConfig { id: ZOMBIE_FLAG, cost: 1, weight: 0, min_wave: 10, row_type: RowConstraint::Any, is_elite: false, requires_ice_trail: false },
    ZombieConfig { id: ZOMBIE_NORMAL, cost: 1, weight: 4000, min_wave: 1, row_type: RowConstraint::Any, is_elite: false, requires_ice_trail: false },
    ZombieConfig { id: ZOMBIE_TRAFFIC_CONE, cost: 2, weight: 3500, min_wave: 1, row_type: RowConstraint::Any, is_elite: false, requires_ice_trail: false },
    ZombieConfig { id: ZOMBIE_NEWSPAPER, cost: 2, weight: 3500, min_wave: 1, row_type: RowConstraint::LandOnly, is_elite: false, requires_ice_trail: false },
    ZombieConfig { id: ZOMBIE_PAIL, cost: 4, weight: 2800, min_wave: 3, row_type: RowConstraint::Any, is_elite: false, requires_ice_trail: false },
    ZombieConfig { id: ZOMBIE_DOOR, cost: 4, weight: 2800, min_wave: 3, row_type: RowConstraint::LandOnly, is_elite: false, requires_ice_trail: false },
    ZombieConfig { id: ZOMBIE_SNORKEL, cost: 4, weight: 2800, min_wave: 3, row_type: RowConstraint::WaterOnly, is_elite: false, requires_ice_trail: false },
    ZombieConfig { id: ZOMBIE_POLEVAULTER, cost: 4, weight: 2200, min_wave: 3, row_type: RowConstraint::LandOnly, is_elite: true, requires_ice_trail: false },
    ZombieConfig { id: ZOMBIE_DOLPHIN_RIDER, cost: 4, weight: 2200, min_wave: 3, row_type: RowConstraint::WaterOnly, is_elite: true, requires_ice_trail: false },
    ZombieConfig { id: ZOMBIE_DANCER, cost: 5, weight: 2000, min_wave: 4, row_type: RowConstraint::LandOnly, is_elite: true, requires_ice_trail: false },
    ZombieConfig { id: ZOMBIE_BALLOON, cost: 5, weight: 2000, min_wave: 4, row_type: RowConstraint::Any, is_elite: true, requires_ice_trail: false },
    ZombieConfig { id: ZOMBIE_FOOTBALL, cost: 6, weight: 1600, min_wave: 5, row_type: RowConstraint::LandOnly, is_elite: true, requires_ice_trail: false },
    ZombieConfig { id: ZOMBIE_JACK_IN_THE_BOX, cost: 6, weight: 1600, min_wave: 5, row_type: RowConstraint::LandOnly, is_elite: true, requires_ice_trail: false },
    ZombieConfig { id: ZOMBIE_POGO, cost: 6, weight: 1600, min_wave: 5, row_type: RowConstraint::LandOnly, is_elite: true, requires_ice_trail: false },
    ZombieConfig { id: ZOMBIE_DIGGER, cost: 6, weight: 1600, min_wave: 5, row_type: RowConstraint::LandOnly, is_elite: true, requires_ice_trail: false },
    ZombieConfig { id: ZOMBIE_LADDER, cost: 6, weight: 1600, min_wave: 5, row_type: RowConstraint::LandOnly, is_elite: true, requires_ice_trail: false },
    ZombieConfig { id: ZOMBIE_CATAPULT, cost: 6, weight: 1600, min_wave: 5, row_type: RowConstraint::LandOnly, is_elite: true, requires_ice_trail: false },
    ZombieConfig { id: ZOMBIE_BUNGEE, cost: 6, weight: 1600, min_wave: 5, row_type: RowConstraint::Any, is_elite: true, requires_ice_trail: false },
    ZombieConfig { id: ZOMBIE_ZAMBONI, cost: 7, weight: 1500, min_wave: 6, row_type: RowConstraint::LandOnly, is_elite: true, requires_ice_trail: false },
    ZombieConfig { id: ZOMBIE_BOBSLED, cost: 6, weight: 1800, min_wave: 6, row_type: RowConstraint::LandOnly, is_elite: true, requires_ice_trail: true },
    ZombieConfig { id: ZOMBIE_GARGANTUAR, cost: 10, weight: 1200, min_wave: 10, row_type: RowConstraint::LandOnly, is_elite: true, requires_ice_trail: false },
    ZombieConfig { id: ZOMBIE_REDEYE_GARGANTUAR, cost: 15, weight: 1000, min_wave: 15, row_type: RowConstraint::LandOnly, is_elite: false, requires_ice_trail: false },
];

pub fn zombie_config(id: u32) -> Option<&'static ZombieConfig> {
    ZOMBIE_REGISTRY.iter().find(|z| z.id == id)
}

pub fn is_breachable_zombie(kind: u32) -> bool {
    matches!(
        kind,
        ZOMBIE_NORMAL..=ZOMBIE_POGO | ZOMBIE_LADDER..=ZOMBIE_IMP | ZOMBIE_REDEYE_GARGANTUAR
    )
}

pub fn kill_experience(kind: u32) -> Option<u32> {
    match kind {
        ZOMBIE_BACKUP_DANCER | ZOMBIE_IMP => Some(0),
        ZOMBIE_BOBSLED => Some(15),
        ZOMBIE_YETI => Some(100),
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

#[derive(Debug, Clone, Copy)]
pub struct StageConfig {
    pub map: StageMap,
    pub flags: u32,
    pub base: f32,
    pub step: f32,
    pub zombie_pool: &'static [u32],
}

impl StageConfig {
    pub fn total_waves(&self) -> u32 {
        self.flags * 10
    }
}

pub fn base_wave_budget(stage: &StageConfig, wave_index: u32) -> f32 {
    stage.base + ((wave_index - 1) as f32) * stage.step
}

const FAST_DAY_POOL: &[u32] = &[ZOMBIE_NORMAL, ZOMBIE_TRAFFIC_CONE, ZOMBIE_PAIL, ZOMBIE_POLEVAULTER];
const FAST_NIGHT_POOL: &[u32] = &[ZOMBIE_NORMAL, ZOMBIE_TRAFFIC_CONE, ZOMBIE_PAIL, ZOMBIE_NEWSPAPER, ZOMBIE_DOOR, ZOMBIE_DANCER, ZOMBIE_FOOTBALL];
const FAST_POOL_POOL: &[u32] = &[ZOMBIE_NORMAL, ZOMBIE_TRAFFIC_CONE, ZOMBIE_PAIL, ZOMBIE_SNORKEL, ZOMBIE_DOLPHIN_RIDER, ZOMBIE_ZAMBONI, ZOMBIE_BOBSLED];
const FAST_FOG_POOL: &[u32] = &[ZOMBIE_NORMAL, ZOMBIE_TRAFFIC_CONE, ZOMBIE_PAIL, ZOMBIE_DOLPHIN_RIDER, ZOMBIE_BALLOON, ZOMBIE_JACK_IN_THE_BOX, ZOMBIE_POGO, ZOMBIE_DIGGER];
const FAST_ROOF_POOL: &[u32] = &[ZOMBIE_NORMAL, ZOMBIE_TRAFFIC_CONE, ZOMBIE_PAIL, ZOMBIE_BUNGEE, ZOMBIE_CATAPULT, ZOMBIE_LADDER, ZOMBIE_POLEVAULTER, ZOMBIE_BALLOON, ZOMBIE_GARGANTUAR, ZOMBIE_REDEYE_GARGANTUAR];
const LIGHTNING_POOL: &[u32] = &[ZOMBIE_NORMAL, ZOMBIE_PAIL, ZOMBIE_POLEVAULTER, ZOMBIE_DANCER, ZOMBIE_FOOTBALL, ZOMBIE_BALLOON, ZOMBIE_JACK_IN_THE_BOX, ZOMBIE_GARGANTUAR, ZOMBIE_REDEYE_GARGANTUAR];

const NORMAL_POOL_1: &[u32] = &[ZOMBIE_NORMAL, ZOMBIE_TRAFFIC_CONE, ZOMBIE_PAIL, ZOMBIE_SNORKEL, ZOMBIE_DOLPHIN_RIDER];
const NORMAL_ROOF_1: &[u32] = &[ZOMBIE_NORMAL, ZOMBIE_TRAFFIC_CONE, ZOMBIE_PAIL, ZOMBIE_BUNGEE, ZOMBIE_CATAPULT, ZOMBIE_LADDER, ZOMBIE_POLEVAULTER, ZOMBIE_BALLOON];

const HARD_DAY_2: &[u32] = &[ZOMBIE_NORMAL, ZOMBIE_TRAFFIC_CONE, ZOMBIE_PAIL, ZOMBIE_POLEVAULTER, ZOMBIE_FOOTBALL];
const HARD_NIGHT_1: &[u32] = &[ZOMBIE_NORMAL, ZOMBIE_TRAFFIC_CONE, ZOMBIE_PAIL, ZOMBIE_NEWSPAPER, ZOMBIE_DOOR, ZOMBIE_DANCER];
const HARD_NIGHT_2: &[u32] = &[ZOMBIE_NORMAL, ZOMBIE_TRAFFIC_CONE, ZOMBIE_PAIL, ZOMBIE_NEWSPAPER, ZOMBIE_DOOR, ZOMBIE_DANCER, ZOMBIE_FOOTBALL, ZOMBIE_JACK_IN_THE_BOX];
const HARD_POOL_3: &[u32] = &[ZOMBIE_NORMAL, ZOMBIE_TRAFFIC_CONE, ZOMBIE_PAIL, ZOMBIE_SNORKEL, ZOMBIE_DOLPHIN_RIDER, ZOMBIE_ZAMBONI, ZOMBIE_BOBSLED, ZOMBIE_POLEVAULTER, ZOMBIE_FOOTBALL, ZOMBIE_GARGANTUAR];
const HARD_FOG_1: &[u32] = &[ZOMBIE_NORMAL, ZOMBIE_TRAFFIC_CONE, ZOMBIE_PAIL, ZOMBIE_DOLPHIN_RIDER, ZOMBIE_BALLOON, ZOMBIE_POGO, ZOMBIE_DIGGER];
const HARD_FOG_2: &[u32] = &[ZOMBIE_NORMAL, ZOMBIE_TRAFFIC_CONE, ZOMBIE_PAIL, ZOMBIE_DOLPHIN_RIDER, ZOMBIE_BALLOON, ZOMBIE_POGO, ZOMBIE_DIGGER, ZOMBIE_JACK_IN_THE_BOX, ZOMBIE_DANCER, ZOMBIE_ZAMBONI, ZOMBIE_BOBSLED];
const HARD_ROOF_1: &[u32] = &[ZOMBIE_NORMAL, ZOMBIE_TRAFFIC_CONE, ZOMBIE_PAIL, ZOMBIE_BUNGEE, ZOMBIE_CATAPULT, ZOMBIE_LADDER, ZOMBIE_POLEVAULTER];
const HARD_ROOF_2: &[u32] = &[ZOMBIE_NORMAL, ZOMBIE_TRAFFIC_CONE, ZOMBIE_PAIL, ZOMBIE_BUNGEE, ZOMBIE_CATAPULT, ZOMBIE_LADDER, ZOMBIE_POLEVAULTER, ZOMBIE_BALLOON, ZOMBIE_FOOTBALL, ZOMBIE_GARGANTUAR];
const HARD_ROOF_3: &[u32] = &[ZOMBIE_NORMAL, ZOMBIE_TRAFFIC_CONE, ZOMBIE_PAIL, ZOMBIE_BUNGEE, ZOMBIE_CATAPULT, ZOMBIE_LADDER, ZOMBIE_POLEVAULTER, ZOMBIE_BALLOON, ZOMBIE_FOOTBALL, ZOMBIE_GARGANTUAR, ZOMBIE_JACK_IN_THE_BOX, ZOMBIE_REDEYE_GARGANTUAR];

pub const LIGHTNING_STAGE: StageConfig = StageConfig {
    map: StageMap::Lightning,
    flags: 2,
    base: 3.5,
    step: 1.15,
    zombie_pool: LIGHTNING_POOL,
};

pub const FAST_STAGES: &[StageConfig] = &[
    StageConfig { map: StageMap::Day, flags: 1, base: 2.5, step: 1.50, zombie_pool: FAST_DAY_POOL },
    StageConfig { map: StageMap::Night, flags: 2, base: 2.0, step: 0.85, zombie_pool: FAST_NIGHT_POOL },
    StageConfig { map: StageMap::Pool, flags: 2, base: 3.0, step: 1.15, zombie_pool: FAST_POOL_POOL },
    StageConfig { map: StageMap::Fog, flags: 2, base: 3.5, step: 1.30, zombie_pool: FAST_FOG_POOL },
    StageConfig { map: StageMap::Roof, flags: 3, base: 3.5, step: 1.05, zombie_pool: FAST_ROOF_POOL },
];

pub const NORMAL_STAGES: &[StageConfig] = &[
    StageConfig { map: StageMap::Day, flags: 1, base: 2.5, step: 1.50, zombie_pool: FAST_DAY_POOL },
    StageConfig { map: StageMap::Night, flags: 2, base: 2.0, step: 0.85, zombie_pool: FAST_NIGHT_POOL },
    StageConfig { map: StageMap::Pool, flags: 2, base: 2.5, step: 1.00, zombie_pool: NORMAL_POOL_1 },
    StageConfig { map: StageMap::Pool, flags: 3, base: 3.0, step: 1.10, zombie_pool: FAST_POOL_POOL },
    StageConfig { map: StageMap::Fog, flags: 2, base: 3.5, step: 1.30, zombie_pool: FAST_FOG_POOL },
    StageConfig { map: StageMap::Roof, flags: 3, base: 3.0, step: 1.00, zombie_pool: NORMAL_ROOF_1 },
    StageConfig { map: StageMap::Roof, flags: 3, base: 3.5, step: 1.15, zombie_pool: FAST_ROOF_POOL },
];

pub const HARD_STAGES: &[StageConfig] = &[
    StageConfig { map: StageMap::Day, flags: 2, base: 2.0, step: 0.80, zombie_pool: FAST_DAY_POOL },
    StageConfig { map: StageMap::Day, flags: 2, base: 2.5, step: 0.95, zombie_pool: HARD_DAY_2 },
    StageConfig { map: StageMap::Night, flags: 2, base: 2.5, step: 0.90, zombie_pool: HARD_NIGHT_1 },
    StageConfig { map: StageMap::Night, flags: 3, base: 2.5, step: 1.00, zombie_pool: HARD_NIGHT_2 },
    StageConfig { map: StageMap::Pool, flags: 2, base: 2.5, step: 1.00, zombie_pool: NORMAL_POOL_1 },
    StageConfig { map: StageMap::Pool, flags: 3, base: 3.0, step: 1.05, zombie_pool: FAST_POOL_POOL },
    StageConfig { map: StageMap::Pool, flags: 3, base: 3.5, step: 1.15, zombie_pool: HARD_POOL_3 },
    StageConfig { map: StageMap::Fog, flags: 2, base: 3.0, step: 1.15, zombie_pool: HARD_FOG_1 },
    StageConfig { map: StageMap::Fog, flags: 3, base: 3.5, step: 1.20, zombie_pool: HARD_FOG_2 },
    StageConfig { map: StageMap::Roof, flags: 3, base: 3.0, step: 1.05, zombie_pool: HARD_ROOF_1 },
    StageConfig { map: StageMap::Roof, flags: 3, base: 3.5, step: 1.15, zombie_pool: HARD_ROOF_2 },
    StageConfig { map: StageMap::Roof, flags: 4, base: 3.5, step: 1.20, zombie_pool: HARD_ROOF_3 },
];

pub fn stages_for_difficulty(difficulty: Difficulty) -> &'static [StageConfig] {
    match difficulty {
        Difficulty::Fast => FAST_STAGES,
        Difficulty::Normal => NORMAL_STAGES,
        Difficulty::Hard | Difficulty::Extreme => HARD_STAGES,
    }
}

pub fn build_run_stages(difficulty: Difficulty, rng: &mut impl Rng) -> Vec<StageConfig> {
    let base = stages_for_difficulty(difficulty);
    let trigger_lightning = rng.random_range(0..100) < 12; // 10%-15%
    let mut stages = Vec::with_capacity(base.len() + usize::from(trigger_lightning));
    let last_fog = base.iter().rposition(|s| s.map == StageMap::Fog);
    for (index, &stage) in base.iter().enumerate() {
        stages.push(stage);
        if trigger_lightning && Some(index) == last_fog {
            stages.push(LIGHTNING_STAGE);
        }
    }
    stages
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct YetiEvent {
    pub wave_index: u32, // 1-based
    pub target_seat: usize,
}

pub fn generate_stage_waves(
    stage_cfg: &StageConfig,
    diff_cfg: DifficultyConfig,
    rng: &mut impl Rng,
) -> Vec<Vec<u32>> {
    let total_waves = stage_cfg.total_waves();
    let mut waves = Vec::with_capacity(total_waves as usize);
    let mut bobsled_unlock_wave: Option<u32> = None;

    for wave_index in 1..=total_waves {
        let is_flag_wave = wave_index % 10 == 0;
        let mut budget =
            (base_wave_budget(stage_cfg, wave_index) * diff_cfg.budget_multiplier).ceil() as u32;
        if is_flag_wave {
            budget = ((budget as f32) * 2.5).ceil() as u32;
        }

        let mut result = Vec::new();
        if is_flag_wave {
            result.push(ZOMBIE_FLAG);
            budget = budget.saturating_sub(1);
        }

        let mut spawned_zomboni_this_wave = false;

        while budget > 0 {
            let mut total_weight: u64 = 0;
            let mut candidates: Vec<(&'static ZombieConfig, u64)> = Vec::new();
            for &id in stage_cfg.zombie_pool {
                let Some(z) = zombie_config(id) else {
                    continue;
                };
                if z.weight == 0 || z.cost > budget || wave_index < z.min_wave {
                    continue;
                }
                if z.requires_ice_trail
                    && !bobsled_unlock_wave.is_some_and(|unlock_w| wave_index >= unlock_w)
                {
                    continue;
                }
                let eff_weight = if z.id == ZOMBIE_REDEYE_GARGANTUAR {
                    ((z.weight as f32 * diff_cfg.giga_weight_multiplier).floor() as u64).max(1)
                } else if z.is_elite {
                    ((z.weight as f32 * diff_cfg.elite_weight_multiplier).floor() as u64).max(1)
                } else {
                    z.weight as u64
                };
                total_weight += eff_weight;
                candidates.push((z, eff_weight));
            }

            if candidates.is_empty() || total_weight == 0 {
                break;
            }

            let mut roll = rng.random_range(0..total_weight);
            let mut picked = candidates[0].0;
            for (z, weight) in candidates {
                if roll < weight {
                    picked = z;
                    break;
                }
                roll -= weight;
            }

            result.push(picked.id);
            budget -= picked.cost;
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
    let chance_percent = if stage_cfg.map.is_lightning() {
        28
    } else if stage_index == 0 {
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

    #[test]
    fn difficulty_budget_multipliers_match_spec() {
        assert_eq!(Difficulty::Fast.config().budget_multiplier, 0.8);
        assert_eq!(Difficulty::Normal.config().budget_multiplier, 1.1);
        assert_eq!(Difficulty::Hard.config().budget_multiplier, 1.6);
        assert_eq!(Difficulty::Extreme.config().budget_multiplier, 2.3);
        assert_eq!(Difficulty::Fast.stage_clear_plant_picks(), 3);
        assert_eq!(Difficulty::Normal.stage_clear_plant_picks(), 3);
        assert_eq!(Difficulty::Hard.stage_clear_plant_picks(), 2);
        assert_eq!(Difficulty::Extreme.stage_clear_plant_picks(), 2);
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
