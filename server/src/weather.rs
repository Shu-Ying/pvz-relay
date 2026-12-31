use crate::{game_config::GameConfig, stage::MapTheme};
use rand::Rng;
use serde_json::Value;
use std::io;

#[derive(Default, Debug, Copy, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[repr(u8)]
pub enum Weather {
    #[default]
    Clear,
    Rain,
    AcidRain,
    LightSnow,
    HeavySnow,
    Fog,
}
use Weather::*;
const OPTIONS: [(Weather, &str, f32); 6] = [
    (Clear, "clear", 0.45),
    (Rain, "rain", 0.14),
    (AcidRain, "acid_rain", 0.11),
    (LightSnow, "light_snow", 0.12),
    (HeavySnow, "heavy_snow", 0.08),
    (Fog, "fog", 0.10),
];
pub fn retired(id: &str) -> bool {
    matches!(id, "acid_rain" | "snow_skating")
}
pub fn validate(root: &Value) -> io::Result<()> {
    let Some(w) = root.get("weather_system") else {
        return Ok(());
    };
    let invalid = || io::Error::new(io::ErrorKind::InvalidData, "invalid weather_system");
    if !w.is_object() || w.as_object().unwrap().values().any(|v| !v.is_object()) {
        return Err(invalid());
    }
    let mut sum = 0.;
    for (_, key, default) in OPTIONS {
        let n = match w["probabilities"].get(key) {
            Some(v) => v.as_f64().ok_or_else(invalid)?,
            None => default as f64,
        };
        if !(0.0..=1.0).contains(&n) {
            return Err(invalid());
        }
        sum += n;
    }
    if (sum - 1.).abs() > 0.00001 {
        return Err(invalid());
    }
    for (g, k, lo, hi) in [
        ("zombie_speed_modifier", "rain_percent", -99, 0),
        ("zombie_speed_modifier", "acid_rain_percent", -99, 0),
        ("zombie_speed_modifier", "light_snow_percent", -99, 0),
        ("zombie_speed_modifier", "heavy_snow_percent", -99, 0),
        ("zombie_speed_modifier", "ice_bonus_percent", 0, 100),
        ("card_drop", "rain_interval_ticks", 1, 360000),
        ("card_drop", "acid_rain_interval_ticks", 1, 360000),
        ("acid_rain", "pulse_interval_ticks", 1, 360000),
        ("acid_rain", "body_flat_damage", 0, 10000),
        ("acid_rain", "body_percent_bp", 0, 10000),
        ("acid_rain", "armor_damage", 0, 10000),
        ("acid_rain", "poison_buildup_bp", 0, 10000),
        ("acid_rain", "umbrella_damage_per_pulse", 0, 10000),
        ("snow", "light_freeze_interval_ticks", 1, 360000),
        ("snow", "heavy_freeze_interval_ticks", 1, 360000),
        ("snow", "freeze_buildup_percent", 0, 100),
        ("snow", "unsupported_ice_damage_percent", 0, 100),
        ("snow", "non_snow_ice_decay_delay_ticks", 0, 6000),
        ("snow", "non_snow_ice_decay_bp_per_tick", 0, 1000),
        ("snow", "blover_thaw_speed_multiplier", 1, 10),
        ("timing", "onsetDelaySecRace", 0, 600),
        ("timing", "onsetDelaySecScore", 0, 600),
        ("timing", "bloverClearDurationSec", 1, 600),
        ("sun_spawn", "precipitationIntervalMultiplier", 1, 20),
    ] {
        if let Some(v) = w[g].get(k)
            && !v.as_i64().is_some_and(|n| (lo..=hi).contains(&n))
        {
            return Err(io::Error::new(io::ErrorKind::InvalidData, k));
        }
    }
    Ok(())
}
impl Weather {
    pub fn snow(self) -> bool {
        matches!(self, LightSnow | HeavySnow)
    }
    pub fn allowed(self, theme: MapTheme, lightning: bool) -> bool {
        !(self.snow() && theme == MapTheme::AncientEgypt || self == Fog && lightning)
    }
    pub fn roll(cfg: &GameConfig, theme: MapTheme, lightning: bool, rng: &mut impl Rng) -> Self {
        let weights = OPTIONS.map(|(kind, key, default)| {
            if kind.allowed(theme, lightning) {
                cfg.float(&["weather_system", "probabilities", key], default, 0., 1.)
            } else {
                0.
            }
        });
        let mut draw = rng.random::<f32>() * weights.iter().sum::<f32>();
        for ((kind, _, _), weight) in OPTIONS.into_iter().zip(weights) {
            draw -= weight;
            if draw < 0. {
                return kind;
            }
        }
        Clear
    }
}
#[test]
fn distribution_and_exclusions() {
    use rand::SeedableRng;
    let mut rng = rand::rngs::StdRng::seed_from_u64(17);
    let cfg = GameConfig::empty();
    let mut counts = [0; 6];
    for _ in 0..20000 {
        counts[Weather::roll(&cfg, MapTheme::Classic, false, &mut rng) as usize] += 1;
        assert!(!Weather::roll(&cfg, MapTheme::AncientEgypt, false, &mut rng).snow());
        assert_ne!(Weather::roll(&cfg, MapTheme::Classic, true, &mut rng), Fog);
    }
    for (k, _, p) in OPTIONS {
        assert!((counts[k as usize] as f32 / 20000. - p).abs() < 0.015)
    }
    assert!(
        validate(&serde_json::json!({"weather_system":{"acid_rain":{"pulse_interval_ticks":0}}}))
            .is_err()
    );
    assert!(
        validate(&serde_json::json!({"weather_system":{"timing":{"onsetDelaySecRace":40,"onsetDelaySecScore":0,"bloverClearDurationSec":25},"sun_spawn":{"precipitationIntervalMultiplier":4},"snow":{"non_snow_ice_decay_delay_ticks":200,"non_snow_ice_decay_bp_per_tick":10,"blover_thaw_speed_multiplier":2}}}))
            .is_ok()
    );
    assert!(
        validate(&serde_json::json!({"weather_system":{"timing":{"bloverClearDurationSec":0}}}))
            .is_err()
    );
    assert!(
        validate(&serde_json::json!({"weather_system":{"sun_spawn":{"precipitationIntervalMultiplier":0}}}))
            .is_err()
    );
}
