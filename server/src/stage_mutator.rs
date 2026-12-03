use std::collections::HashMap;

use rand::Rng;
use rand::distr::{Distribution, weighted::WeightedIndex};

#[derive(Clone, Debug)]
pub struct StageMutatorEntry {
    /// Unique protocol token using ASCII letters, digits, underscores or hyphens (except "-").
    pub id: String,
    pub base_weight: f32,
    pub min_stage: u32,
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
    active_mutator_id: Option<String>,
}

impl StageMutators {
    pub(crate) fn new(registry: &[StageMutatorEntry]) -> Self {
        Self {
            mutator_miss_streak: 0,
            last_stage_had_mutator: false,
            mutator_weights: registry
                .iter()
                .map(|entry| (entry.id.clone(), entry.base_weight))
                .collect(),
            active_mutator_id: None,
        }
    }

    pub(crate) fn active_mutator_id(&self) -> Option<&str> {
        self.active_mutator_id.as_deref()
    }

    fn trigger_probability(&self) -> f32 {
        if self.last_stage_had_mutator {
            0.05
        } else {
            (0.15 + 0.10 * self.mutator_miss_streak as f32).min(1.0)
        }
    }

    pub(crate) fn prepare_stage(
        &mut self,
        registry: &[StageMutatorEntry],
        stage: u32,
        max_stages: u32,
        rng: &mut impl Rng,
    ) {
        let probability = self.trigger_probability();
        self.active_mutator_id = None;
        self.last_stage_had_mutator = false;
        if stage == 1 {
            self.mutator_miss_streak = 1;
            return;
        }
        if stage == max_stages {
            return;
        }
        if rng.random::<f32>() >= probability {
            self.mutator_miss_streak = self.mutator_miss_streak.saturating_add(1);
            return;
        }

        let candidates: Vec<_> = registry
            .iter()
            .filter(|entry| entry.enabled && stage >= entry.min_stage)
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
        self.active_mutator_id = Some(id.clone());
        self.mutator_miss_streak = 0;
        self.last_stage_had_mutator = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rand::{SeedableRng, rngs::StdRng};

    #[test]
    fn eligible_draws_keep_the_weight_floor_and_empty_draws_keep_pity() {
        let registry = [
            StageMutatorEntry {
                id: "disabled".into(),
                base_weight: 100.0,
                min_stage: 2,
                enabled: false,
            },
            StageMutatorEntry {
                id: "late".into(),
                base_weight: 100.0,
                min_stage: 3,
                enabled: true,
            },
        ];
        let mut rng = StdRng::seed_from_u64(1);
        let mut mutators = StageMutators::new(&registry);
        mutators.prepare_stage(&registry, 1, 5, &mut rng);
        assert_eq!(mutators.trigger_probability(), 0.25);

        mutators.mutator_miss_streak = 9;
        mutators.prepare_stage(&registry, 2, 5, &mut rng);
        assert_eq!(mutators.active_mutator_id(), None);
        assert_eq!(mutators.mutator_miss_streak, 9);
        assert!(!mutators.last_stage_had_mutator);

        mutators.prepare_stage(&registry, 3, 5, &mut rng);
        assert_eq!(mutators.active_mutator_id(), Some("late"));
        assert_eq!(mutators.trigger_probability(), 0.05);
        assert_eq!(mutators.mutator_weights["late"], 25.0);

        mutators.last_stage_had_mutator = false;
        mutators.mutator_miss_streak = 9;
        mutators.prepare_stage(&registry, 4, 5, &mut rng);
        assert_eq!(mutators.active_mutator_id(), Some("late"));
        assert_eq!(mutators.mutator_weights["late"], 10.0);
    }
}
