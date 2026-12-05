use std::collections::HashMap;

use rand::Rng;
use rand::distr::{Distribution, weighted::WeightedIndex};

use crate::stage::{Difficulty, StageMap, LIGHTNING_NIGHT};

#[derive(Clone, Debug)]
pub struct StageMutatorEntry {
    /// Unique protocol token using ASCII letters, digits, underscores or hyphens (except "-").
    pub id: String,
    pub base_weight: f32,
    pub min_stage: u32,
    pub max_stage: u32,
    pub enabled: bool,
}

pub(crate) fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id != "-"
        && id.len() <= 128
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

pub(crate) struct StageMutators {
    pub(crate) mutator_miss_streak: u32,
    pub(crate) last_stage_had_mutator: bool,
    pub(crate) mutator_weights: HashMap<String, f32>,
    miss_bonus_percent: u32,
    guarantees_first_mutator: bool,
    has_triggered: bool,
    active_mutator_id: Option<String>,
    lightning_nights: u32,
}

impl StageMutators {
    pub(crate) fn new(registry: &[StageMutatorEntry], difficulty: Difficulty) -> Self {
        let miss_bonus_percent = match difficulty {
            Difficulty::Fast => 20,
            Difficulty::Normal => 15,
            Difficulty::Hard => 10,
            Difficulty::Extreme => 5,
        };
        Self {
            mutator_miss_streak: 0,
            last_stage_had_mutator: false,
            mutator_weights: registry
                .iter()
                .map(|entry| (entry.id.clone(), entry.base_weight))
                .collect(),
            miss_bonus_percent,
            guarantees_first_mutator: matches!(difficulty, Difficulty::Fast | Difficulty::Normal),
            has_triggered: false,
            active_mutator_id: None,
            lightning_nights: 0,
        }
    }

    pub(crate) fn active_mutator_id(&self) -> Option<&str> {
        self.active_mutator_id.as_deref()
    }

    fn trigger_probability(&self, stage: u32, max_stages: u32) -> f32 {
        if self.guarantees_first_mutator
            && !self.has_triggered
            && stage == max_stages.saturating_sub(1)
        {
            1.0
        } else if self.last_stage_had_mutator {
            0.05
        } else {
            let bonus = self.mutator_miss_streak.saturating_mul(self.miss_bonus_percent);
            (50 + bonus.min(50)) as f32 / 100.0
        }
    }

    pub(crate) fn prepare_stage(
        &mut self,
        registry: &[StageMutatorEntry],
        stage: u32,
        max_stages: u32,
        map: StageMap,
        lightning_limit: u32,
        snow_allow_fog: bool,
        rng: &mut impl Rng,
    ) {
        let probability = self.trigger_probability(stage, max_stages);
        self.active_mutator_id = None;
        self.last_stage_had_mutator = false;
        if stage == max_stages {
            return;
        }
        if rng.random::<f32>() >= probability {
            self.mutator_miss_streak = self.mutator_miss_streak.saturating_add(1);
            return;
        }

        let candidates: Vec<_> = registry
            .iter()
            .filter(|entry| entry.enabled && (entry.min_stage..=entry.max_stage).contains(&stage))
            .filter(|entry| entry.id != LIGHTNING_NIGHT || (map != StageMap::Fog && self.lightning_nights < lightning_limit))
            .filter(|entry| entry.id != crate::stage::SNOW_SKATING || crate::stage::snow_skating_map_allowed(map, snow_allow_fog))
            .filter_map(|entry| {
                let weight = *self.mutator_weights.get(&entry.id)?;
                (weight.is_finite() && weight > 0.0).then_some((&entry.id, weight))
            })
            .collect();
        let Ok(distribution) =
            WeightedIndex::new(candidates.iter().map(|(_, weight)| f64::from(*weight)))
        else {
            return;
        };
        let (id, weight) = candidates[distribution.sample(rng)];
        self.mutator_weights
            .insert(id.clone(), (weight * 0.25).max(10.0));
        self.lightning_nights += u32::from(id == LIGHTNING_NIGHT);
        self.active_mutator_id = Some(id.clone());
        self.mutator_miss_streak = 0;
        self.last_stage_had_mutator = true;
        self.has_triggered = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rand::{SeedableRng, rngs::StdRng};

    #[test]
    fn lightning_night_skips_fog_and_obeys_the_run_cap() {
        let registry = [StageMutatorEntry {
            id: LIGHTNING_NIGHT.into(),
            base_weight: 100.0,
            min_stage: 1,
            max_stage: 100,
            enabled: true,
        }];
        let mut rng = StdRng::seed_from_u64(8);
        let mut mutators = StageMutators::new(&registry, Difficulty::Normal);
        mutators.mutator_miss_streak = 10;
        mutators.prepare_stage(&registry, 1, 7, StageMap::Fog, 1, false, &mut rng);
        assert_eq!(mutators.active_mutator_id(), None);
        mutators.prepare_stage(&registry, 2, 7, StageMap::Pool, 1, false, &mut rng);
        assert_eq!(mutators.active_mutator_id(), Some(LIGHTNING_NIGHT));
        mutators.last_stage_had_mutator = false;
        mutators.mutator_miss_streak = 10;
        mutators.prepare_stage(&registry, 3, 7, StageMap::Roof, 1, false, &mut rng);
        assert_eq!(mutators.active_mutator_id(), None);
    }

    #[test]
    fn eligible_draws_keep_the_weight_floor_and_empty_draws_keep_pity() {
        let registry = [
            StageMutatorEntry {
                id: "disabled".into(),
                base_weight: 100.0,
                min_stage: 2,
                max_stage: 100,
                enabled: false,
            },
            StageMutatorEntry {
                id: "late".into(),
                base_weight: 100.0,
                min_stage: 3,
                max_stage: 100,
                enabled: true,
            },
        ];
        let mut rng = StdRng::seed_from_u64(1);
        let mut mutators = StageMutators::new(&registry, Difficulty::Hard);
        assert_eq!(mutators.trigger_probability(1, 5), 0.50);

        mutators.mutator_miss_streak = 9;
        mutators.prepare_stage(&registry, 2, 5, StageMap::Day, 1, false, &mut rng);
        assert_eq!(mutators.active_mutator_id(), None);
        assert_eq!(mutators.mutator_miss_streak, 9);
        assert!(!mutators.last_stage_had_mutator);

        mutators.prepare_stage(&registry, 3, 5, StageMap::Day, 1, false, &mut rng);
        assert_eq!(mutators.active_mutator_id(), Some("late"));
        assert_eq!(mutators.trigger_probability(4, 5), 0.05);
        assert_eq!(mutators.mutator_weights["late"], 25.0);

        mutators.last_stage_had_mutator = false;
        mutators.mutator_miss_streak = 9;
        mutators.prepare_stage(&registry, 4, 5, StageMap::Day, 1, false, &mut rng);
        assert_eq!(mutators.active_mutator_id(), Some("late"));
        assert_eq!(mutators.mutator_weights["late"], 10.0);
    }

    #[test]
    fn first_stage_can_draw_a_mutator_but_final_stage_cannot() {
        let registry = [StageMutatorEntry {
            id: "portal".into(),
            base_weight: 100.0,
            min_stage: 1,
            max_stage: 100,
            enabled: true,
        }];
        let mut rng = StdRng::seed_from_u64(1);
        for (difficulty, after_one_miss, after_two_misses) in [
            (Difficulty::Fast, 0.70, 0.90),
            (Difficulty::Normal, 0.65, 0.80),
            (Difficulty::Hard, 0.60, 0.70),
            (Difficulty::Extreme, 0.55, 0.60),
        ] {
            let mut mutators = StageMutators::new(&registry, difficulty);
            assert_eq!(mutators.trigger_probability(1, 5), 0.50);
            mutators.mutator_miss_streak = 1;
            assert_eq!(mutators.trigger_probability(2, 5), after_one_miss);
            mutators.mutator_miss_streak = 2;
            assert_eq!(mutators.trigger_probability(3, 5), after_two_misses);
            mutators.mutator_miss_streak = u32::MAX;
            assert_eq!(mutators.trigger_probability(3, 5), 1.0);
            mutators.prepare_stage(&registry, 1, 5, StageMap::Day, 1, false, &mut rng);
            assert_eq!(mutators.active_mutator_id(), Some("portal"));
            assert_eq!(mutators.mutator_miss_streak, 0);
            assert_eq!(mutators.trigger_probability(2, 5), 0.05);

            mutators.last_stage_had_mutator = false;
            mutators.mutator_miss_streak = 9;
            mutators.prepare_stage(&registry, 5, 5, StageMap::Day, 1, false, &mut rng);
            assert_eq!(mutators.active_mutator_id(), None);
            assert_eq!(mutators.mutator_weights["portal"], 25.0);
        }
    }

    #[test]
    fn fast_and_normal_guarantee_a_first_mutator_before_the_final_stage() {
        let registry = [StageMutatorEntry {
            id: "portal".into(),
            base_weight: 100.0,
            min_stage: 2,
            max_stage: 100,
            enabled: true,
        }];
        let mut rng = StdRng::seed_from_u64(1);
        for (difficulty, total) in [
            (Difficulty::Fast, 5),
            (Difficulty::Fast, 6),
            (Difficulty::Normal, 7),
        ] {
            let mut mutators = StageMutators::new(&registry, difficulty);
            assert!(mutators.trigger_probability(total - 2, total) < 1.0);
            mutators.prepare_stage(&registry, total - 1, total, StageMap::Day, 1, false, &mut rng);
            assert_eq!(mutators.active_mutator_id(), Some("portal"));
            assert_eq!(mutators.trigger_probability(total - 1, total), 0.05);
            mutators.prepare_stage(&registry, total, total, StageMap::Day, 1, false, &mut rng);
            assert_eq!(mutators.active_mutator_id(), None);
        }
    }
}
