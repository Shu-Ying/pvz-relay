use rand::Rng;
use serde::{Deserialize, Serialize};

use crate::{game_config::GameConfig, stage::GameMode};

pub const CORRUPT_HP: &str = "corrupt_hp";
pub const CORRUPT_ARMOR: &str = "corrupt_armor";
pub const CORRUPT_SPEED: &str = "corrupt_speed";
pub const CORRUPT_BITE: &str = "corrupt_bite";
pub const CORRUPT_ELEM_RESIST: &str = "corrupt_elem_resist";
pub const CORRUPT_OPENING_SUN: &str = "corrupt_opening_sun";
pub const CORRUPT_RECYCLE_LOSS: &str = "corrupt_recycle_loss";

pub const PRISMATIC_AFFIXES: [&str; 6] = [
    "emergency_barrier",
    "low_hp_frenzy",
    "corrosive_deathrattle",
    "nano_repair",
    "deflective_armor",
    "heavy_tenacity",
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

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HexSlotState {
    pub frame_state: HexSlotFrameState,
    pub effective_tier: u8,
    pub promotion_steps: u8,
    pub pollution_id: Option<String>,
    pub reroll_tier: u8,
}

impl HexSlotState {
    pub fn clean(tier: u8) -> Self {
        Self {
            frame_state: HexSlotFrameState::CleanNormal,
            effective_tier: tier.clamp(1, 3),
            promotion_steps: 0,
            pollution_id: None,
            reroll_tier: 0,
        }
    }

    pub fn encode(&self) -> String {
        let pollution = self.pollution_id.as_deref().unwrap_or("-");
        format!(
            "{}:{}:{}:{}:{}",
            self.frame_state.as_u8(),
            self.effective_tier,
            self.promotion_steps,
            self.reroll_tier,
            pollution
        )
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
}

impl PersonalCorruptionSnapshot {
    pub fn is_empty(self) -> bool {
        self.hp_bonus_pct == 0
            && self.armor_bonus_pct == 0
            && self.speed_bonus_pct == 0
            && self.bite_bonus_pct == 0
            && self.elem_resist_pct == 0
            && self.prismatic_mask == 0
    }

    pub fn is_valid(self) -> bool {
        self.hp_bonus_pct <= 2_000
            && self.armor_bonus_pct <= 2_000
            && self.speed_bonus_pct <= 500
            && self.bite_bonus_pct <= 2_000
            && self.elem_resist_pct <= 500
            && (self.prismatic_mask & !0x3F) == 0
    }
}

#[derive(Clone, Debug)]
pub struct HexCorruptionConfig {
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
    pub opening_sun_eligible_silver: i32,
    pub opening_sun_eligible_gold: i32,
    pub recycle_loss_silver: i32,
    pub recycle_loss_gold: i32,
    pub min_recycle_percent: i32,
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
                    && prismatic_bit(id).is_some()
                    && !prismatic_affixes.iter().any(|existing| existing == id)
                {
                    prismatic_affixes.push(id.to_owned());
                }
            }
        }
        if prismatic_affixes.is_empty() {
            prismatic_affixes = PRISMATIC_AFFIXES.iter().map(|s| (*s).to_owned()).collect();
        }

        Self {
            race_start_stage: config.int(&["hex_corruption", "raceStartStage"], 3, 1, 99) as usize,
            score_start_stage: config.int(&["hex_corruption", "scoreStartStage"], 1, 1, 99) as usize,
            initial_slot_pollute_chance: config.float(&["hex_corruption", "initialSlotPolluteChance"], 0.45, 0.0, 1.0),
            refresh_clean_to_pollute_chance: config.float(&["hex_corruption", "refreshCleanToPolluteChance"], 0.08, 0.0, 1.0),
            amp_chance_from_clean: config.float(&["hex_corruption", "ampChanceFromClean"], 0.04, 0.0, 1.0),
            amp_chance_from_polluted: config.float(&["hex_corruption", "ampChanceFromPolluted"], 0.015, 0.0, 1.0),
            pact_chance: config.float(&["hex_corruption", "pactChance"], 0.05, 0.0, 1.0),
            second_step_amp_chance: config.float(&["hex_corruption", "secondStepAmpChance"], 0.04, 0.0, 1.0),
            second_step_pact_chance: config.float(&["hex_corruption", "secondStepPactChance"], 0.05, 0.0, 1.0),
            score_mode_refresh_sun_costs: sun_costs,
            hp_silver: config.int(&["hex_corruption", "affixes", CORRUPT_HP, "silver"], 15, 0, 500) as u16,
            hp_gold: config.int(&["hex_corruption", "affixes", CORRUPT_HP, "gold"], 28, 0, 500) as u16,
            armor_silver: config.int(&["hex_corruption", "affixes", CORRUPT_ARMOR, "silver"], 18, 0, 500) as u16,
            armor_gold: config.int(&["hex_corruption", "affixes", CORRUPT_ARMOR, "gold"], 32, 0, 500) as u16,
            speed_silver: config.int(&["hex_corruption", "affixes", CORRUPT_SPEED, "silver"], 6, 0, 200) as u16,
            speed_gold: config.int(&["hex_corruption", "affixes", CORRUPT_SPEED, "gold"], 12, 0, 200) as u16,
            bite_silver: config.int(&["hex_corruption", "affixes", CORRUPT_BITE, "silver"], 20, 0, 500) as u16,
            bite_gold: config.int(&["hex_corruption", "affixes", CORRUPT_BITE, "gold"], 38, 0, 500) as u16,
            elem_resist_silver: config.int(&["hex_corruption", "affixes", CORRUPT_ELEM_RESIST, "silver"], 12, 0, 100) as u16,
            elem_resist_gold: config.int(&["hex_corruption", "affixes", CORRUPT_ELEM_RESIST, "gold"], 22, 0, 100) as u16,
            opening_sun_silver: config.int(&["hex_corruption", "affixes", CORRUPT_OPENING_SUN, "silver"], 25, 0, 1000),
            opening_sun_gold: config.int(&["hex_corruption", "affixes", CORRUPT_OPENING_SUN, "gold"], 50, 0, 1000),
            min_opening_sun: config.int(&["hex_corruption", "affixes", CORRUPT_OPENING_SUN, "minOpeningSun"], 50, 0, 1000),
            opening_sun_eligible_silver: config.int(&["hex_corruption", "affixes", CORRUPT_OPENING_SUN, "minEligibleSilver"], 75, 0, 2000),
            opening_sun_eligible_gold: config.int(&["hex_corruption", "affixes", CORRUPT_OPENING_SUN, "minEligibleGold"], 100, 0, 2000),
            recycle_loss_silver: config.int(&["hex_corruption", "affixes", CORRUPT_RECYCLE_LOSS, "silver"], 8, 0, 100),
            recycle_loss_gold: config.int(&["hex_corruption", "affixes", CORRUPT_RECYCLE_LOSS, "gold"], 15, 0, 100),
            min_recycle_percent: config.int(&["hex_corruption", "affixes", CORRUPT_RECYCLE_LOSS, "minRecyclePercent"], 20, 0, 100),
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
        let open = game_config.int(&["perks", "reserve", "qualityPercents", key], default_open, 0, 2000);
        let flag = game_config.int(&["perks", "reserve", "flagSun", key], default_flag, 0, 2000);
        open + flag
    }

    pub fn aggregate_snapshot(&self, entries: &[PersonalCorruptionEntry]) -> PersonalCorruptionSnapshot {
        let mut snap = PersonalCorruptionSnapshot::default();
        for entry in entries {
            match (entry.id.as_str(), entry.tier) {
                (CORRUPT_HP, 1) => snap.hp_bonus_pct = snap.hp_bonus_pct.saturating_add(self.hp_silver),
                (CORRUPT_HP, 2) => snap.hp_bonus_pct = snap.hp_bonus_pct.saturating_add(self.hp_gold),
                (CORRUPT_ARMOR, 1) => snap.armor_bonus_pct = snap.armor_bonus_pct.saturating_add(self.armor_silver),
                (CORRUPT_ARMOR, 2) => snap.armor_bonus_pct = snap.armor_bonus_pct.saturating_add(self.armor_gold),
                (CORRUPT_SPEED, 1) => snap.speed_bonus_pct = snap.speed_bonus_pct.saturating_add(self.speed_silver),
                (CORRUPT_SPEED, 2) => snap.speed_bonus_pct = snap.speed_bonus_pct.saturating_add(self.speed_gold),
                (CORRUPT_BITE, 1) => snap.bite_bonus_pct = snap.bite_bonus_pct.saturating_add(self.bite_silver),
                (CORRUPT_BITE, 2) => snap.bite_bonus_pct = snap.bite_bonus_pct.saturating_add(self.bite_gold),
                (CORRUPT_ELEM_RESIST, 1) => snap.elem_resist_pct = snap.elem_resist_pct.saturating_add(self.elem_resist_silver),
                (CORRUPT_ELEM_RESIST, 2) => snap.elem_resist_pct = snap.elem_resist_pct.saturating_add(self.elem_resist_gold),
                (id, 3) => {
                    if let Some(bit) = prismatic_bit(id) {
                        snap.prismatic_mask |= 1 << bit;
                    }
                }
                _ => {}
            }
        }
        snap.hp_bonus_pct = snap.hp_bonus_pct.min(2_000);
        snap.armor_bonus_pct = snap.armor_bonus_pct.min(2_000);
        snap.speed_bonus_pct = snap.speed_bonus_pct.min(500);
        snap.bite_bonus_pct = snap.bite_bonus_pct.min(2_000);
        snap.elem_resist_pct = snap.elem_resist_pct.min(500);
        snap
    }

    pub fn opening_sun_penalty(&self, entries: &[PersonalCorruptionEntry]) -> i32 {
        entries.iter().fold(0i32, |acc, entry| {
            if entry.id == CORRUPT_OPENING_SUN {
                acc.saturating_add(match entry.tier {
                    1 => self.opening_sun_silver,
                    2 => self.opening_sun_gold,
                    _ => 0,
                })
            } else {
                acc
            }
        })
    }

    pub fn recycle_loss_pct(&self, entries: &[PersonalCorruptionEntry]) -> i32 {
        entries.iter().fold(0i32, |acc, entry| {
            if entry.id == CORRUPT_RECYCLE_LOSS {
                acc.saturating_add(match entry.tier {
                    1 => self.recycle_loss_silver,
                    2 => self.recycle_loss_gold,
                    _ => 0,
                })
            } else {
                acc
            }
        })
    }

    pub fn clamp_opening_sun(&self, base_plus_bonuses: i32, entries: &[PersonalCorruptionEntry]) -> i32 {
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
        match tier {
            1 | 2 => {
                let mut pool: Vec<String> = NUMERIC_AFFIXES_COMMON.iter().map(|s| (*s).to_owned()).collect();
                match mode {
                    GameMode::Race => {
                        let min_eligible = if tier == 1 {
                            self.opening_sun_eligible_silver
                        } else {
                            self.opening_sun_eligible_gold
                        };
                        if projected_opening_sun >= min_eligible {
                            pool.push(CORRUPT_OPENING_SUN.to_owned());
                        }
                    }
                    GameMode::Score => {
                        pool.push(CORRUPT_RECYCLE_LOSS.to_owned());
                    }
                }
                pool
            }
            3 => {
                let has_unyielding = active_global_hexes.contains(&"unyielding_march");
                let preferred: Vec<String> = self
                    .prismatic_affixes
                    .iter()
                    .filter(|id| {
                        let bit_held = prismatic_bit(id).is_some_and(|b| (held_prismatic_mask & (1 << b)) != 0);
                        let global_held = active_global_hexes.contains(&id.as_str());
                        let blocked_tenacity = has_unyielding && id.as_str() == "heavy_tenacity";
                        !bit_held && !global_held && !blocked_tenacity
                    })
                    .cloned()
                    .collect();
                if !preferred.is_empty() {
                    return preferred;
                }
                let fallback: Vec<String> = self
                    .prismatic_affixes
                    .iter()
                    .filter(|id| !(has_unyielding && id.as_str() == "heavy_tenacity"))
                    .cloned()
                    .collect();
                if !fallback.is_empty() {
                    fallback
                } else {
                    self.prismatic_affixes.clone()
                }
            }
            _ => Vec::new(),
        }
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
        let pool = self.eligible_pollutions(tier, mode, projected_opening_sun, held_prismatic_mask, active_global_hexes);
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
            slot
        })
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
        rng: &mut R,
    ) -> Result<(u8, bool, bool), &'static str> {
        let can_use_tier = |t: u8| -> bool {
            (1..=3).contains(&t) && available_tiers[usize::from(t - 1)]
        };

        let mut just_purified = false;
        let mut just_promoted = false;

        if !corruption_enabled {
            let clamped = clamp_available_tier(slot.effective_tier, available_tiers).ok_or("INVALID")?;
            slot.effective_tier = clamped;
            slot.frame_state = HexSlotFrameState::CleanNormal;
            slot.pollution_id = None;
            slot.reroll_tier = slot.reroll_tier.saturating_add(1);
            return Ok((slot.effective_tier, false, false));
        }

        let r1: f32 = rng.random();
        let r2: f32 = rng.random();
        let prev_pollution = slot.pollution_id.clone();

        match slot.frame_state {
            HexSlotFrameState::CleanNormal => {
                let next_tier = slot.effective_tier.saturating_add(1);
                let can_promote = slot.effective_tier < 3 && can_use_tier(next_tier);
                if can_promote && r1 < self.amp_chance_from_clean {
                    slot.effective_tier = next_tier;
                    slot.promotion_steps = slot.promotion_steps.saturating_add(1).min(2);
                    slot.frame_state = HexSlotFrameState::AmplifiedLocked;
                    slot.pollution_id = None;
                    just_promoted = true;
                } else if can_promote && r1 < self.amp_chance_from_clean + self.pact_chance {
                    slot.effective_tier = next_tier;
                    slot.promotion_steps = slot.promotion_steps.saturating_add(1).min(2);
                    slot.frame_state = HexSlotFrameState::PactLocked;
                    slot.pollution_id = self.roll_pollution(
                        slot.effective_tier,
                        mode,
                        projected_opening_sun,
                        held_prismatic_mask,
                        active_global_hexes,
                        None,
                        rng,
                    );
                    just_promoted = true;
                } else {
                    let clamped = clamp_available_tier(slot.effective_tier, available_tiers).ok_or("INVALID")?;
                    slot.effective_tier = clamped;
                    if r2 < self.refresh_clean_to_pollute_chance {
                        if let Some(pid) = self.roll_pollution(
                            slot.effective_tier,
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
                }
            }
            HexSlotFrameState::PollutedNormal => {
                let next_tier = slot.effective_tier.saturating_add(1);
                let can_promote = slot.effective_tier < 3 && can_use_tier(next_tier);
                if can_promote && r1 < self.pact_chance {
                    slot.effective_tier = next_tier;
                    slot.promotion_steps = slot.promotion_steps.saturating_add(1).min(2);
                    slot.frame_state = HexSlotFrameState::PactLocked;
                    slot.pollution_id = self.roll_pollution(
                        slot.effective_tier,
                        mode,
                        projected_opening_sun,
                        held_prismatic_mask,
                        active_global_hexes,
                        None,
                        rng,
                    );
                    just_promoted = true;
                } else if can_promote && r1 < self.pact_chance + self.amp_chance_from_polluted {
                    slot.effective_tier = next_tier;
                    slot.promotion_steps = slot.promotion_steps.saturating_add(1).min(2);
                    slot.frame_state = HexSlotFrameState::AmplifiedLocked;
                    slot.pollution_id = None;
                    just_purified = true;
                    just_promoted = true;
                } else {
                    let clamped = clamp_available_tier(slot.effective_tier, available_tiers).ok_or("INVALID")?;
                    slot.effective_tier = clamped;
                    slot.pollution_id = self.roll_pollution(
                        slot.effective_tier,
                        mode,
                        projected_opening_sun,
                        held_prismatic_mask,
                        active_global_hexes,
                        prev_pollution.as_deref(),
                        rng,
                    );
                }
            }
            HexSlotFrameState::AmplifiedLocked => {
                if slot.effective_tier == 2 && can_use_tier(3) && r1 < self.second_step_amp_chance {
                    slot.effective_tier = 3;
                    slot.promotion_steps = slot.promotion_steps.saturating_add(1).min(2);
                    slot.pollution_id = None;
                    just_promoted = true;
                } else {
                    let clamped = clamp_available_tier(slot.effective_tier, available_tiers).ok_or("INVALID")?;
                    slot.effective_tier = clamped;
                    slot.pollution_id = None;
                }
            }
            HexSlotFrameState::PactLocked => {
                if slot.effective_tier == 2 && can_use_tier(3) && r1 < self.second_step_pact_chance {
                    slot.effective_tier = 3;
                    slot.promotion_steps = slot.promotion_steps.saturating_add(1).min(2);
                    slot.pollution_id = self.roll_pollution(
                        3,
                        mode,
                        projected_opening_sun,
                        held_prismatic_mask,
                        active_global_hexes,
                        None,
                        rng,
                    );
                    just_promoted = true;
                } else {
                    let clamped = clamp_available_tier(slot.effective_tier, available_tiers).ok_or("INVALID")?;
                    slot.effective_tier = clamped;
                    slot.pollution_id = self.roll_pollution(
                        slot.effective_tier,
                        mode,
                        projected_opening_sun,
                        held_prismatic_mask,
                        active_global_hexes,
                        prev_pollution.as_deref(),
                        rng,
                    );
                }
            }
        }

        slot.reroll_tier = slot.reroll_tier.saturating_add(1);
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
                | CORRUPT_RECYCLE_LOSS
        ),
        3 => prismatic_bit(id).is_some(),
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
    fn four_state_slot_transitions_and_second_step_prismatic() {
        let cfg = HexCorruptionConfig::from_game_config(&GameConfig::empty());

        // 1. CleanNormal (Silver) -> AmplifiedLocked (Gold, clean) -> 2nd-step AmplifiedLocked (Prismatic, clean)
        let mut slot = HexSlotState::clean(1);
        let mut rng = FixedRng::from_f32s(&[0.01, 0.5]); // r1 < 0.04 -> Amp
        let (tier, purified, promoted) = cfg
            .step_slot_refresh(&mut slot, true, GameMode::Score, 200, 0, &[], [true, true, true], &mut rng)
            .unwrap();
        assert_eq!(tier, 2);
        assert!(!purified);
        assert!(promoted);
        assert_eq!(slot.frame_state, HexSlotFrameState::AmplifiedLocked);
        assert_eq!(slot.effective_tier, 2);
        assert_eq!(slot.promotion_steps, 1);
        assert!(slot.pollution_id.is_none());
        assert_eq!(slot.reroll_tier, 1);

        let mut rng2 = FixedRng::from_f32s(&[0.01, 0.5]); // r1 < 0.04 -> 2nd-step Amp
        let (tier2, purified2, promoted2) = cfg
            .step_slot_refresh(&mut slot, true, GameMode::Score, 200, 0, &[], [true, true, true], &mut rng2)
            .unwrap();
        assert_eq!(tier2, 3);
        assert!(!purified2);
        assert!(promoted2);
        assert_eq!(slot.frame_state, HexSlotFrameState::AmplifiedLocked);
        assert_eq!(slot.effective_tier, 3);
        assert_eq!(slot.promotion_steps, 2);
        assert!(slot.pollution_id.is_none());
        assert_eq!(slot.reroll_tier, 2);

        // 2. PollutedNormal (Silver) -> Amp purification (Gold, clean, just_purified=true)
        let mut pslot = HexSlotState {
            frame_state: HexSlotFrameState::PollutedNormal,
            effective_tier: 1,
            promotion_steps: 0,
            pollution_id: Some(CORRUPT_HP.into()),
            reroll_tier: 0,
        };
        // pact_chance=0.05, amp_from_polluted=0.015 => r1=0.055 hits Amp purification!
        let mut rng_purify = FixedRng::from_f32s(&[0.055, 0.5]);
        let (tier_p, purified_p, promoted_p) = cfg
            .step_slot_refresh(&mut pslot, true, GameMode::Score, 200, 0, &[], [true, true, true], &mut rng_purify)
            .unwrap();
        assert_eq!(tier_p, 2);
        assert!(purified_p);
        assert!(promoted_p);
        assert_eq!(pslot.frame_state, HexSlotFrameState::AmplifiedLocked);
        assert!(pslot.pollution_id.is_none());

        // 3. PollutedNormal (Silver) -> PactLocked (Gold, upgraded pollution) -> 2nd-step PactLocked (Prismatic, tier-3 mechanic pollution)
        let mut pact_slot = HexSlotState {
            frame_state: HexSlotFrameState::PollutedNormal,
            effective_tier: 1,
            promotion_steps: 0,
            pollution_id: Some(CORRUPT_HP.into()),
            reroll_tier: 0,
        };
        let mut rng_pact = FixedRng::from_f32s(&[0.01, 0.5, 0.0]); // r1 < 0.05 -> Pact
        let (tier_pact, purified_pact, promoted_pact) = cfg
            .step_slot_refresh(&mut pact_slot, true, GameMode::Score, 200, 0, &[], [true, true, true], &mut rng_pact)
            .unwrap();
        assert_eq!(tier_pact, 2);
        assert!(!purified_pact);
        assert!(promoted_pact);
        assert_eq!(pact_slot.frame_state, HexSlotFrameState::PactLocked);
        assert_eq!(pact_slot.promotion_steps, 1);
        assert!(pact_slot.pollution_id.is_some());

        let mut rng_pact2 = FixedRng::from_f32s(&[0.01, 0.5, 0.0]); // r1 < 0.05 -> 2nd-step Pact to Prismatic
        let (tier_pact2, _, promoted_pact2) = cfg
            .step_slot_refresh(&mut pact_slot, true, GameMode::Score, 200, 0, &[], [true, true, true], &mut rng_pact2)
            .unwrap();
        assert_eq!(tier_pact2, 3);
        assert!(promoted_pact2);
        assert_eq!(pact_slot.frame_state, HexSlotFrameState::PactLocked);
        assert_eq!(pact_slot.promotion_steps, 2);
        let pid = pact_slot.pollution_id.as_deref().unwrap();
        assert!(prismatic_bit(pid).is_some(), "Prismatic pact must roll a prismatic affix, got {pid}");

        // 4. Higher-tier candidate exhausted -> safely clamp without promoting
        let mut clamp_slot = HexSlotState::clean(1);
        let mut rng_clamp = FixedRng::from_f32s(&[0.01, 0.99]); // would amp to T2, but T2 unavailable!
        let (tier_c, _, promoted_c) = cfg
            .step_slot_refresh(&mut clamp_slot, true, GameMode::Score, 200, 0, &[], [true, false, false], &mut rng_clamp)
            .unwrap();
        assert_eq!(tier_c, 1);
        assert!(!promoted_c);
        assert_eq!(clamp_slot.frame_state, HexSlotFrameState::CleanNormal);
    }

    #[test]
    fn opening_sun_corruption_eligibility_and_floor_50() {
        let cfg = HexCorruptionConfig::from_game_config(&GameConfig::empty());
        // Race mode: <75 cannot roll silver corrupt_opening_sun; >=75 can roll silver; >=100 can roll gold.
        assert!(!cfg.eligible_pollutions(1, GameMode::Race, 50, 0, &[]).contains(&CORRUPT_OPENING_SUN.to_owned()));
        assert!(cfg.eligible_pollutions(1, GameMode::Race, 75, 0, &[]).contains(&CORRUPT_OPENING_SUN.to_owned()));
        assert!(!cfg.eligible_pollutions(2, GameMode::Race, 75, 0, &[]).contains(&CORRUPT_OPENING_SUN.to_owned()));
        assert!(cfg.eligible_pollutions(2, GameMode::Race, 100, 0, &[]).contains(&CORRUPT_OPENING_SUN.to_owned()));
        // Race mode never rolls corrupt_recycle_loss; Score mode rolls corrupt_recycle_loss and never corrupt_opening_sun.
        assert!(!cfg.eligible_pollutions(1, GameMode::Race, 200, 0, &[]).contains(&CORRUPT_RECYCLE_LOSS.to_owned()));
        assert!(!cfg.eligible_pollutions(1, GameMode::Score, 500, 0, &[]).contains(&CORRUPT_OPENING_SUN.to_owned()));
        assert!(cfg.eligible_pollutions(1, GameMode::Score, 500, 0, &[]).contains(&CORRUPT_RECYCLE_LOSS.to_owned()));

        // Opening sun penalty hard floor >= 50.
        let entries = vec![
            PersonalCorruptionEntry { id: CORRUPT_OPENING_SUN.into(), tier: 2 }, // -50
            PersonalCorruptionEntry { id: CORRUPT_OPENING_SUN.into(), tier: 1 }, // -25
        ];
        assert_eq!(cfg.opening_sun_penalty(&entries), 75);
        assert_eq!(cfg.clamp_opening_sun(100, &entries), 50);
        assert_eq!(cfg.clamp_opening_sun(150, &entries), 75);
    }
}
