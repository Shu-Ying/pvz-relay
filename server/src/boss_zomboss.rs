use std::collections::BTreeMap;
use std::time::Duration;

use rand::Rng;
use serde::Deserialize;

// HeadDown uses the otherwise unused column. Legacy ball actions have column 0.
const BEND_ONLY: u8 = 1;
// A HeadDown whose charging ball was interrupted/cancelled. Still head-down (no
// early rise) but the ball is gone, so the client must drop the row warning and
// must not spit a ball.
const BEND_BALL_CANCELLED: u8 = 2;
const RISE_MS: u64 = 2000;
const PHASE_HITSTOP_MS: u64 = 500;
const SPIT_MS: u64 = 3500;
// Two-second spit track, contact at 42%.
const CONTACT_MS: u64 = SPIT_MS - 840;
const SPIT_END_MS: u64 = SPIT_MS - 2000;

fn bungee_delay() -> f64 {
    30.0
}
fn rv_grace() -> f64 {
    18.0
}
fn min_col() -> i32 {
    1
}
fn interrupt_scale() -> [f64; 4] {
    [1., 1.5, 2., 2.5]
}
fn escalation() -> u32 {
    25
}
fn escalation_cap() -> u32 {
    100
}
fn base_threshold() -> u32 {
    260
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
struct Modifiers {
    rv_cooldown_multiplier: Option<f64>,
    rv_weight_multiplier: Option<f64>,
    bungee_cooldown_multiplier: Option<f64>,
    bungee_weight_multiplier: Option<f64>,
    bungee_count_delta: Option<i32>,
    interrupt_threshold_multiplier: Option<f64>,
}

#[derive(Debug, Clone, Copy)]
struct Rates {
    rv_cd: f64,
    rv_weight: f64,
    bungee_cd: f64,
    bungee_weight: f64,
    delta: i32,
    interrupt: f64,
}
impl Modifiers {
    fn resolve(self, difficulty: Difficulty) -> Rates {
        let (rc, rw, bc, bw, n, t) = match difficulty {
            Difficulty::Fast => (1.9, 0.35, 1.7, 0.45, -1, 0.55),
            Difficulty::Normal => (1.45, 0.6, 1.35, 0.7, -1, 0.75),
            Difficulty::Hard => (1.2, 0.8, 1.15, 0.85, 0, 0.85),
            Difficulty::Extreme => (1., 1., 1., 1., 0, 1.),
        };
        Rates {
            rv_cd: self.rv_cooldown_multiplier.unwrap_or(rc).clamp(0., 100.),
            rv_weight: self.rv_weight_multiplier.unwrap_or(rw).clamp(0., 100.),
            bungee_cd: self.bungee_cooldown_multiplier.unwrap_or(bc).clamp(0., 100.),
            bungee_weight: self.bungee_weight_multiplier.unwrap_or(bw).clamp(0., 100.),
            delta: self.bungee_count_delta.unwrap_or(n).clamp(-4, 4),
            interrupt: self.interrupt_threshold_multiplier.unwrap_or(t).clamp(0.01, 10.),
        }
    }
}

fn initial_delay() -> f64 {
    20.0
}
fn initial_ball_delay() -> f64 {
    45.0
}
fn alternate() -> bool {
    true
}
fn millis(seconds: f64) -> u64 {
    ceil_product(seconds.max(0.0) * 1000.0) as u64
}

// Decimal multipliers can land a few ulps above an exact integer.
fn ceil_product(value: f64) -> f64 {
    if value.is_finite() {
        (value - value * (4. * f64::EPSILON)).ceil()
    } else {
        value
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Background {
    #[serde(default = "initial_delay")]
    initial_delay_sec: f64,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Actions {
    #[serde(default = "initial_ball_delay")]
    initial_ice_fire_ball_delay_sec: f64,
    #[serde(default = "alternate")]
    prevent_consecutive_same_ball: bool,
    #[serde(default = "bungee_delay")]
    initial_bungee_delay_sec: f64,
    #[serde(default = "rv_grace")]
    rv_transition_grace_sec: f64,
    #[serde(default = "min_col")]
    rv_min_col: i32,
    #[serde(default = "alternate")]
    prevent_consecutive_rv_throw: bool,
    #[serde(default = "alternate")]
    prevent_consecutive_bungee: bool,
    #[serde(default = "BTreeMap::new")]
    difficulty_modifiers: BTreeMap<String, Modifiers>,
    #[serde(default)]
    phases: BTreeMap<String, PhaseOverrides>,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct PhaseOverrides {
    allow_rv_throw: Option<bool>,
    min_rv_throw_cooldown_sec: Option<f64>,
    allow_bungee: Option<bool>,
    min_bungee_cooldown_sec: Option<f64>,
    bungee_count: Option<i32>,
    bungee_min_col: Option<i32>,
    bungee_allow_heavy: Option<bool>,
    min_bend_cooldown_sec: Option<f64>,
    min_ice_fire_ball_cooldown_sec: Option<f64>,
}

#[derive(Debug, Clone, Copy)]
struct PhaseActions {
    allow_rv: bool,
    rv_ms: u64,
    bungee_ms: u64,
    allow_bungee: bool,
    count: u8,
    min_col: u8,
    heavy: bool,
    bend_ms: u64,
    ball_ms: u64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Timing {
    #[serde(default = "base_threshold")]
    ice_fire_ball_element_interrupt_threshold: u32,
    #[serde(default = "interrupt_scale")]
    ice_fire_ball_interrupt_player_scale: [f64; 4],
    #[serde(default = "escalation")]
    ice_fire_ball_interrupt_escalation_percent: u32,
    #[serde(default = "escalation_cap")]
    ice_fire_ball_interrupt_escalation_max_percent: u32,
    #[serde(default = "default_actions")]
    actions: Actions,
    #[serde(default = "default_background")]
    background_spawner: Background,
}

fn default_actions() -> Actions {
    Actions {
        initial_ice_fire_ball_delay_sec: initial_ball_delay(),
        initial_bungee_delay_sec: bungee_delay(),
        rv_transition_grace_sec: rv_grace(),
        rv_min_col: min_col(),
        prevent_consecutive_rv_throw: true,
        prevent_consecutive_bungee: true,
        difficulty_modifiers: BTreeMap::new(),
        prevent_consecutive_same_ball: alternate(),
        phases: BTreeMap::new(),
    }
}
fn default_background() -> Background {
    Background {
        initial_delay_sec: initial_delay(),
    }
}

use crate::game_config::GameConfig;
use crate::stage::Difficulty;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum BossAction {
    Idle = 0,
    HeadDown = 1,
    Spawn = 2,
    Stomp = 3,
    Bungee = 4,
    RvDrop = 5,
    Death = 6,
}

#[derive(Debug, Clone)]
pub struct BossConfig {
    pub enabled: bool,
    pub base_hp: u32,
    pub player_scale: [f32; 4],
    pub difficulty_mult: f32,
    phase_actions: [PhaseActions; 3],
    initial_ball_ms: u64,
    alternate: bool,
    pub p2_threshold: f64,
    pub p3_threshold: f64,
    pub max_damage_percent_per_bend: u32,
    /// Duration of a plain (no-ball) HeadDown window.
    pub bend_only_duration_ms: u64,
    /// Head-down window kept after a charging ball is interrupted or cancelled.
    pub min_bend_remaining_ms: u64,
    /// Whether elemental charge buildup can interrupt a charging ball in Phase 3.
    pub allow_element_interrupt_in_phase3: bool,
    pub hijack_enabled: bool,
    pub hijack_duration_ms: u64,
    pub hijack_pool: Vec<String>,
    pub bg_spawner_enabled: bool,
    pub bg_initial_delay_ms: u64,
    pub bg_interval_ms: [u64; 3],
    pub surge_enabled: bool,
    pub surge_on_phase_change: bool,
    pub surge_interval_ms: [u64; 2],
    rates: Rates,
    bungee_delay_ms: u64,
    grace_ms: u64,
    rv_min_col: u8,
    prevent_rv: bool,
    prevent_bungee: bool,
    scales: [f64; 4],
    escalation: u32,
    escalation_cap: u32,
    pub interrupt_threshold: u32,
    /// Boss element-slot buildup efficiency (95% resistance at 0.05). Slot gauges
    /// live client-side; the server keeps this value for config parity and tests.
    pub buildup_multiplier: f64,
    interrupt_buildup_multiplier: f64,
}

impl BossConfig {
    fn threshold(&self, players: usize, count: u32) -> u32 {
        let extra = count.saturating_mul(self.escalation).min(self.escalation_cap);
        let value = f64::from(self.interrupt_threshold)
            * self.scales[players.clamp(1, 4) - 1]
            * self.rates.interrupt
            * (1. + f64::from(extra) / 100.);
        ceil_product(value) as u32
    }

    pub fn from_config(config: &GameConfig, difficulty: Difficulty) -> Self {
        let timing = config
            .value(&["boss_zomboss"])
            .and_then(|value| Timing::deserialize(value).ok())
            .unwrap_or_else(|| Timing {
                ice_fire_ball_element_interrupt_threshold: base_threshold(),
                ice_fire_ball_interrupt_player_scale: interrupt_scale(),
                ice_fire_ball_interrupt_escalation_percent: escalation(),
                ice_fire_ball_interrupt_escalation_max_percent: escalation_cap(),
                actions: default_actions(),
                background_spawner: default_background(),
            });
        let mut actions = timing.actions;
        let rates = actions
            .difficulty_modifiers
            .remove(difficulty.config_key())
            .unwrap_or_default()
            .resolve(difficulty);
        let phase_actions = std::array::from_fn(|i| {
            let phase = actions.phases.remove(&(i + 1).to_string()).unwrap_or_default();
            PhaseActions {
                allow_rv: phase.allow_rv_throw.unwrap_or(i != 0),
                rv_ms: millis(
                    phase
                        .min_rv_throw_cooldown_sec
                        .unwrap_or([0., 60., 48.][i])
                        .clamp(0., 86400.)
                        * rates.rv_cd,
                ),
                bungee_ms: millis(
                    phase
                        .min_bungee_cooldown_sec
                        .unwrap_or([48., 42., 34.][i])
                        .clamp(0., 86400.)
                        * rates.bungee_cd,
                ),
                allow_bungee: phase.allow_bungee.unwrap_or(true),
                count: (phase.bungee_count.unwrap_or([2, 3, 3][i]).clamp(1, 4) + rates.delta).clamp(1, 4) as u8,
                min_col: phase.bungee_min_col.unwrap_or([3, 3, 2][i]).clamp(1, 8) as u8,
                heavy: phase.bungee_allow_heavy.unwrap_or(i != 0),
                bend_ms: millis(phase.min_bend_cooldown_sec.unwrap_or([26., 20., 15.][i])),
                ball_ms: millis(phase.min_ice_fire_ball_cooldown_sec.unwrap_or([55., 38., 26.][i])),
            }
        });
        let threshold = |key: &str, default, min, max| {
            config
                .value(&["boss_zomboss", "phaseThresholds", key])
                .and_then(|v| v.as_f64())
                .filter(|n| (min..=max).contains(n))
                .unwrap_or(default)
        };
        let diff_key = difficulty.config_key();
        let default_diff_mult = match difficulty {
            Difficulty::Fast => 0.75,
            Difficulty::Normal => 1.0,
            Difficulty::Hard => 1.35,
            Difficulty::Extreme => 1.8,
        };
        let mut player_scale = [1.0, 1.5, 2.0, 2.5];
        if let Some(arr) = config
            .value(&["boss_zomboss", "playerHealthScale"])
            .and_then(|v| v.as_array())
        {
            for (i, slot) in player_scale.iter_mut().enumerate() {
                if let Some(val) = arr.get(i).and_then(|v| v.as_f64()) {
                    *slot = (val as f32).clamp(0.25, 10.0);
                }
            }
        }
        let mut hijack_pool: Vec<String> = config
            .value(&["boss_zomboss", "mutatorHijack", "pool"])
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|v| {
                        v.as_str()
                            .filter(|s| crate::stage_mutator::valid_id(s) && !crate::weather::retired(s))
                            .map(str::to_string)
                    })
                    .collect()
            })
            .unwrap_or_default();
        if hijack_pool.is_empty() {
            hijack_pool = vec!["lightning_night".into(), "blind_box".into()];
        }
        let bg_p1 = (config.float(
            &["boss_zomboss", "backgroundSpawner", "phases", "1", "intervalSec"],
            15.0,
            1.0,
            60.0,
        ) * 1000.0)
            .round() as u64;
        let bg_p2 = (config.float(
            &["boss_zomboss", "backgroundSpawner", "phases", "2", "intervalSec"],
            9.5,
            1.0,
            60.0,
        ) * 1000.0)
            .round() as u64;
        let bg_p3 = (config.float(
            &["boss_zomboss", "backgroundSpawner", "phases", "3", "intervalSec"],
            6.5,
            1.0,
            60.0,
        ) * 1000.0)
            .round() as u64;
        let interval = |key: &str, default: f32| {
            let legacy = config.float(
                &[
                    "boss_zomboss",
                    "backgroundSpawner",
                    "surge",
                    "periodicIntervalSecInP2P3",
                ],
                default,
                5.0,
                120.0,
            );
            let seconds = config.float(&["boss_zomboss", "backgroundSpawner", "surge", key], legacy, 5.0, 120.0);
            (seconds * 1000.0).round() as u64
        };
        Self {
            enabled: config.boolean(&["boss_zomboss", "enabled"], true),
            base_hp: config.int(&["zombie_health", "25"], 180000, 1000, 1_000_000) as u32,
            player_scale,
            difficulty_mult: config.float(
                &["boss_zomboss", "difficultyHealthMultiplier", diff_key],
                default_diff_mult,
                0.1,
                20.0,
            ),
            phase_actions,
            initial_ball_ms: millis(actions.initial_ice_fire_ball_delay_sec),
            alternate: actions.prevent_consecutive_same_ball,
            p2_threshold: threshold("p2", 0.80, 0.05, 0.99),
            p3_threshold: threshold("p3", 0.25, 0.01, 0.95),
            max_damage_percent_per_bend: config.int(&["boss_zomboss", "maxDamagePercentPerBend"], 20, 1, 100) as u32,
            bend_only_duration_ms: config.bend_only_duration_ms(),
            min_bend_remaining_ms: config.min_bend_remaining_ms(),
            allow_element_interrupt_in_phase3: config.allow_element_interrupt_in_phase3(),
            hijack_enabled: config.boolean(&["boss_zomboss", "mutatorHijack", "enabled"], true),
            hijack_duration_ms: (config.float(&["boss_zomboss", "mutatorHijack", "durationSec"], 20.0, 1.0, 120.0)
                * 1000.0)
                .round() as u64,
            hijack_pool,
            bg_spawner_enabled: config.boolean(&["boss_zomboss", "backgroundSpawner", "enabled"], true),
            bg_initial_delay_ms: millis(timing.background_spawner.initial_delay_sec),
            bg_interval_ms: [bg_p1, bg_p2, bg_p3],
            surge_enabled: config.boolean(&["boss_zomboss", "backgroundSpawner", "surge", "enabled"], true),
            surge_on_phase_change: config.boolean(
                &["boss_zomboss", "backgroundSpawner", "surge", "triggerOnPhaseChange"],
                true,
            ),
            surge_interval_ms: [
                interval("periodicIntervalSecInP2", 42.0),
                interval("periodicIntervalSecInP3", 28.0),
            ],
            buildup_multiplier: config.boss_element_buildup_multiplier(),
            interrupt_buildup_multiplier: config.boss_element_interrupt_buildup_multiplier(),
            rates,
            bungee_delay_ms: millis(actions.initial_bungee_delay_sec),
            grace_ms: millis(actions.rv_transition_grace_sec),
            rv_min_col: actions.rv_min_col.clamp(1, 6) as u8,
            prevent_rv: actions.prevent_consecutive_rv_throw,
            prevent_bungee: actions.prevent_consecutive_bungee,
            scales: timing.ice_fire_ball_interrupt_player_scale.map(|v| v.clamp(0.01, 10.)),
            escalation: timing.ice_fire_ball_interrupt_escalation_percent.min(1000),
            escalation_cap: timing.ice_fire_ball_interrupt_escalation_max_percent.min(1000),
            interrupt_threshold: timing.ice_fire_ball_element_interrupt_threshold.clamp(1, 1000),
        }
    }
}

#[derive(Debug, Clone)]
pub struct BossState {
    pub config: BossConfig,
    pub max_hp: u32,
    pub hp: u32,
    pub phase: u8,
    pub action: BossAction,
    pub action_seq: u64,
    pub action_row: u8,
    pub action_col: u8,
    pub action_is_fire: bool,
    pub action_remaining_ms: u64,
    pub action_cooldown_ms: u64,
    elapsed_ms: u64,
    tick_remainder: Duration,
    risen_at: Option<u64>,
    ball_end: Option<u64>,
    last_ball: Option<(u64, bool)>,
    countered: bool,
    pub head_down_damage: u32,
    pub head_down_action_seq: Option<u64>,
    pub hijack_mutator: String,
    pub hijack_remaining_ms: u64,
    pub bg_cooldown_ms: u64,
    pub bg_wave_seq: u64,
    pub bg_surge_cooldown_ms: u64,
    pub bg_surge_seq: u64,
    next_rv: u64,
    next_bungee: u64,
    last_action: BossAction,
    element_interrupt_count: u32,
    effective_threshold: u32,
    interrupt_totals: BTreeMap<usize, f64>,
    pub killing_hit: Option<(usize, u64, u32)>,
    // Cumulative sequence boundaries let a lagging board replay each wave in its original phase.
    pub phase_ends: [u64; 3],
    damage_receipts: BTreeMap<usize, (u64, u32)>,
}

impl BossState {
    pub fn new(config: &GameConfig, difficulty: Difficulty, active_players: usize) -> Self {
        let boss_cfg = BossConfig::from_config(config, difficulty);
        let idx = active_players.clamp(1, 4) - 1;
        let max_hp =
            ((boss_cfg.base_hp as f64) * f64::from(boss_cfg.player_scale[idx]) * f64::from(boss_cfg.difficulty_mult))
                .round()
                .max(1000.0) as u32;
        let bg_cooldown_ms = boss_cfg.bg_initial_delay_ms;
        let bg_surge_cooldown_ms = boss_cfg.surge_interval_ms[0];
        Self {
            next_rv: 0,
            next_bungee: boss_cfg.bungee_delay_ms,
            last_action: BossAction::Idle,
            element_interrupt_count: 0,
            effective_threshold: boss_cfg.threshold(active_players, 0),
            config: boss_cfg,
            max_hp,
            hp: max_hp,
            phase: 1,
            action: BossAction::Idle,
            action_seq: 0,
            action_row: 0,
            action_col: 0,
            action_is_fire: false,
            action_remaining_ms: 0,
            action_cooldown_ms: 2500,
            elapsed_ms: 0,
            tick_remainder: Duration::ZERO,
            risen_at: None,
            ball_end: None,
            last_ball: None,
            countered: false,
            head_down_damage: 0,
            head_down_action_seq: None,
            hijack_mutator: "-".into(),
            hijack_remaining_ms: 0,
            bg_cooldown_ms,
            bg_wave_seq: 0,
            bg_surge_cooldown_ms,
            bg_surge_seq: 0,
            interrupt_totals: BTreeMap::new(),
            killing_hit: None,
            phase_ends: [0; 3],
            damage_receipts: BTreeMap::new(),
        }
    }

    pub fn is_dead(&self) -> bool {
        self.hp == 0 || self.action == BossAction::Death
    }

    fn trigger_hijack(&mut self, rng: &mut impl Rng) {
        if !self.config.hijack_enabled || self.config.hijack_pool.is_empty() {
            return;
        }
        let idx = rng.random_range(0..self.config.hijack_pool.len());
        self.hijack_mutator = self.config.hijack_pool[idx].clone();
        self.hijack_remaining_ms = self.config.hijack_duration_ms;
    }

    pub fn apply_damage_effective(
        &mut self,
        seat: usize,
        seq: u64,
        amount: u32,
        action_seq: u64,
        rng: &mut impl Rng,
    ) -> Option<u32> {
        let (last_seq, _) = self.damage_receipts.get(&seat).copied().unwrap_or_default();
        if seq <= last_seq {
            return None;
        }
        self.damage_receipts.insert(seat, (seq, 0));
        if self.is_dead() || amount == 0 {
            return Some(0);
        }
        // Acknowledge stale reports without charging them to a later bend.
        if action_seq == 0 || action_seq > self.action_seq || self.head_down_action_seq != Some(action_seq) {
            return Some(0);
        }
        let cap = ((u64::from(self.max_hp) * u64::from(self.config.max_damage_percent_per_bend)) / 100).max(1) as u32;
        let threshold = match self.phase {
            1 => self.config.p2_threshold,
            2 => self.config.p3_threshold,
            _ => 0.0,
        };
        let floor = (f64::from(self.max_hp) * threshold).ceil() as u32;
        let effective = amount
            .min(cap.saturating_sub(self.head_down_damage))
            .min(self.hp.saturating_sub(floor));
        self.damage_receipts.insert(seat, (seq, effective));
        self.head_down_damage += effective;
        self.hp -= effective;
        let prev_phase = self.phase;
        if self.hp == 0 {
            self.killing_hit = Some((seat, seq, effective));
        } else if self.phase == 1 && self.hp <= floor {
            self.phase_ends[0] = self.bg_wave_seq;
            self.phase = 2;
            self.trigger_hijack(rng);
        } else if self.phase == 2 && self.hp <= floor {
            self.phase_ends[1] = self.bg_wave_seq;
            self.phase_ends[2] = self.bg_surge_seq;
            self.phase = 3;
            self.trigger_hijack(rng);
        }
        if self.phase != prev_phase
            && !self.config.phase_actions[usize::from(prev_phase - 1)].allow_rv
            && self.rules().allow_rv
        {
            self.next_rv = self.next_rv.max(self.elapsed_ms.saturating_add(self.config.grace_ms));
        }
        if self.phase != prev_phase || self.head_down_damage >= cap {
            self.head_down_action_seq = None;
            if self.action == BossAction::HeadDown {
                self.end_bend(self.phase != prev_phase);
            }
        }
        if self.hp == 0 {
            self.action = BossAction::Death;
            self.action_seq = self.action_seq.saturating_add(1);
            self.action_remaining_ms = 0;
            self.hijack_remaining_ms = 0;
            self.hijack_mutator = "-".into();
        } else if self.phase > prev_phase && self.config.bg_spawner_enabled && self.config.surge_enabled {
            if self.config.surge_on_phase_change {
                self.bg_surge_seq = self.bg_surge_seq.saturating_add(1);
            }
            self.bg_surge_cooldown_ms = self.config.surge_interval_ms[usize::from(self.phase - 2)];
        }
        Some(effective)
    }

    pub fn apply_damage(&mut self, seat: usize, seq: u64, amount: u32, action_seq: u64, rng: &mut impl Rng) -> bool {
        self.apply_damage_effective(seat, seq, amount, action_seq, rng)
            .is_some()
    }

    /// Cancel only the charging ball while keeping the head-down window alive.
    /// Repeated signals are ignored upstream because `action_col` leaves 0, so the
    /// escalation counter, cooldown, and remaining-time floor are each applied once.
    fn cancel_charged_ball(&mut self, extend_to_floor: bool) {
        // The charge was resolved like a fired ball: write the ball cooldown and
        // leave the color history untouched (a cancelled ball never rolled out).
        self.ball_end = Some(self.elapsed_ms);
        self.interrupt_totals.clear();
        // Reuse the existing synced column field as a "no ball, still head-down"
        // marker. The client drops the row warning and never spits a ball, while
        // the server keeps the full (possibly extended) remaining window.
        self.action_col = BEND_BALL_CANCELLED;
        if extend_to_floor {
            // Guarantee a minimum remaining head-down window. Never shorten it.
            let floor = self.config.min_bend_remaining_ms;
            if self.action_remaining_ms < floor {
                self.action_remaining_ms = floor;
            }
        }
    }

    fn end_bend(&mut self, phase_change: bool) {
        if self.action_col == 0 && self.action_remaining_ms > SPIT_END_MS {
            // Early termination of a charge or spit also consumes its cooldown.
            self.ball_end = Some(self.elapsed_ms);
        }
        self.interrupt_totals.clear();
        // Idle carries the remaining recovery time, including the phase-change hitstop.
        let recovery = RISE_MS + if phase_change { PHASE_HITSTOP_MS } else { 0 };
        self.risen_at = Some(self.elapsed_ms.saturating_add(recovery));
        self.action = BossAction::Idle;
        self.action_remaining_ms = recovery;
        self.action_cooldown_ms = recovery.max(if self.phase >= 3 { 1800 } else { 2800 });
    }

    pub fn interrupt_head(&mut self, seat: usize, action_seq: u64, total: u32) -> bool {
        // Zero reports a rolling ball counter. Ignore retries and older projectiles.
        if total == 0 {
            if self.countered || self.last_ball.map(|b| b.0) != Some(action_seq) {
                return false;
            }
            self.countered = true;
            self.ball_end = Some(self.elapsed_ms);
            return true;
        }
        // In Phase 3 (when element charge interrupts are disabled), direct counters
        // cancel the charging ball without floor extension or escalation.
        if self.phase >= 3 && !self.config.allow_element_interrupt_in_phase3 {
            if self.action_col != 0
                || self.action != BossAction::HeadDown
                || self.action_seq != action_seq
                || self.action_remaining_ms <= SPIT_MS
                || self.is_dead()
            {
                return false;
            }
            self.cancel_charged_ball(false);
            return true;
        }
        // Legacy clients already applied boss resistance.
        self.record_charge(seat, action_seq, f64::from(total))
    }

    pub fn interrupt_raw(&mut self, seat: usize, action_seq: u64, milli: u32) -> bool {
        if self.phase >= 3 && !self.config.allow_element_interrupt_in_phase3 {
            return false;
        }
        // Charge interrupts use their own multiplier so raising boss element-slot
        // resistance never changes the ice/fire ball interrupt difficulty.
        self.record_charge(
            seat,
            action_seq,
            f64::from(milli) / 1000. * self.config.interrupt_buildup_multiplier,
        )
    }

    fn charging_ball(&self) -> bool {
        self.action_col == 0 && self.action == BossAction::HeadDown
            && self.action_remaining_ms > SPIT_MS && !self.is_dead()
    }

    /// Only a permanent vote eviction changes an already locked charge.
    pub(crate) fn on_permanent_eviction(&mut self, players: usize) {
        if self.charging_ball() {
            self.effective_threshold = self.config.threshold(players, self.element_interrupt_count);
            self.check_charge_threshold();
        }
    }

    fn record_charge(&mut self, seat: usize, action_seq: u64, total: f64) -> bool {
        if self.action_seq != action_seq || !self.charging_ball() {
            return false;
        }
        let contribution = self.interrupt_totals.entry(seat).or_default();
        *contribution = (*contribution).max(total.min(f64::from(self.effective_threshold)));
        self.check_charge_threshold()
    }

    fn check_charge_threshold(&mut self) -> bool {
        if self.interrupt_totals.values().sum::<f64>() < f64::from(self.effective_threshold) {
            return false;
        }
        self.element_interrupt_count = self.element_interrupt_count.saturating_add(1);
        // Scheme B: cancel the ball only; stay head-down for the remaining window.
        // Damage keeps accumulating on the same `head_down_action_seq`, so the
        // 20% per-bend cap still ends the bend through `apply_damage`.
        self.cancel_charged_ball(true);
        true
    }

    fn rules(&self) -> PhaseActions {
        self.config.phase_actions[usize::from(self.phase - 1)]
    }

    fn special_weights(&self) -> (f64, f64) {
        let rules = self.rules();
        let rv = rules.allow_rv
            && self.elapsed_ms >= self.next_rv
            && !(self.config.prevent_rv && self.last_action == BossAction::RvDrop);
        let bungee = rules.allow_bungee
            && self.elapsed_ms >= self.next_bungee
            && !(self.config.prevent_bungee && self.last_action == BossAction::Bungee);
        (
            if rv {
                [10., 18., 20.][usize::from(self.phase - 1)] * self.config.rates.rv_weight
            } else {
                0.
            },
            if bungee {
                12. * self.config.rates.bungee_weight
            } else {
                0.
            },
        )
    }

    pub fn tick(&mut self, elapsed: Duration, active_players: usize, rng: &mut impl Rng) {
        // Preserve fractional milliseconds across room ticks.
        let elapsed = elapsed.saturating_add(self.tick_remainder);
        let ms = elapsed.as_millis() as u64;
        self.tick_remainder = elapsed.saturating_sub(Duration::from_millis(ms));
        if ms == 0 || self.is_dead() {
            return;
        }
        self.elapsed_ms = self.elapsed_ms.saturating_add(ms);
        if self.hijack_remaining_ms > 0 {
            self.hijack_remaining_ms = self.hijack_remaining_ms.saturating_sub(ms);
            if self.hijack_remaining_ms == 0 {
                self.hijack_mutator = "-".into();
            }
        }
        if self.config.bg_spawner_enabled {
            if self.bg_cooldown_ms > ms {
                self.bg_cooldown_ms -= ms;
            } else {
                let p_idx = usize::from(self.phase.clamp(1, 3) - 1);
                let interval = self.config.bg_interval_ms[p_idx];
                let overdue = ms - self.bg_cooldown_ms;
                self.bg_wave_seq = self.bg_wave_seq.saturating_add(1 + overdue / interval);
                self.bg_cooldown_ms = interval - overdue % interval;
            }
            if self.config.surge_enabled && self.phase >= 2 {
                if self.bg_surge_cooldown_ms > ms {
                    self.bg_surge_cooldown_ms -= ms;
                } else {
                    let interval = self.config.surge_interval_ms[usize::from(self.phase - 2)];
                    let overdue = ms - self.bg_surge_cooldown_ms;
                    self.bg_surge_seq = self.bg_surge_seq.saturating_add(1 + overdue / interval);
                    self.bg_surge_cooldown_ms = interval - overdue % interval;
                }
            }
        }
        if self.action != BossAction::Idle {
            let before = self.action_remaining_ms;
            self.action_remaining_ms = before.saturating_sub(ms);
            if self.action == BossAction::HeadDown {
                let remaining = self.action_remaining_ms;
                if self.action_col == 0 {
                    if before > SPIT_MS && remaining <= SPIT_MS {
                        self.interrupt_totals.clear();
                    }
                    if before > CONTACT_MS && remaining <= CONTACT_MS {
                        self.last_ball = Some((self.action_seq, self.action_is_fire));
                        self.countered = false;
                    }
                    if before > SPIT_END_MS && remaining <= SPIT_END_MS {
                        let end = self.elapsed_ms - (ms - (before - SPIT_END_MS));
                        self.ball_end = Some(end.max(self.ball_end.unwrap_or(0)));
                    }
                }
                if remaining == 0 {
                    self.end_bend(false);
                }
                return;
            }
            if self.action_remaining_ms == 0 {
                let end = self.elapsed_ms - (ms - before);
                match self.action {
                    BossAction::RvDrop => self.next_rv = self.next_rv.max(end.saturating_add(self.rules().rv_ms)),
                    BossAction::Bungee => self.next_bungee = end.saturating_add(self.rules().bungee_ms),
                    _ => {}
                }
                self.action = BossAction::Idle;
                self.action_cooldown_ms = match self.phase {
                    1 => rng.random_range(2600..=3800),
                    2 => rng.random_range(2000..=3200),
                    _ => rng.random_range(1200..=2200),
                };
            }
            return;
        }
        self.action_remaining_ms = self.action_remaining_ms.saturating_sub(ms);
        if self.action_cooldown_ms > ms {
            self.action_cooldown_ms -= ms;
            return;
        }
        self.action_cooldown_ms = 0;
        self.start_next_action(active_players, rng);
    }

    fn start_next_action(&mut self, active_players: usize, rng: &mut impl Rng) {
        self.action_seq = self.action_seq.saturating_add(1);
        let rules = self.rules();
        let (rv, bungee) = self.special_weights();
        let (spawn, bend, stomp) = match self.phase {
            1 => (40., 35., 25.),
            2 => (28., 28., 14.),
            _ => (24., 30., 14.),
        };
        let ready = self
            .risen_at
            .is_none_or(|at| self.elapsed_ms >= at.saturating_add(rules.bend_ms));
        // Spawn and stomp always remain legal. Keep the legacy spawn fallback during recovery.
        let roll = rng.random_range(0.0..spawn + bend + stomp + bungee + rv);
        let next = if roll < spawn {
            BossAction::Spawn
        } else if roll < spawn + bend {
            if ready { BossAction::HeadDown } else { BossAction::Spawn }
        } else if roll < spawn + bend + stomp {
            BossAction::Stomp
        } else if roll < spawn + bend + stomp + bungee {
            BossAction::Bungee
        } else {
            BossAction::RvDrop
        };
        self.last_action = next;
        self.action = next;
        match next {
            BossAction::HeadDown => {
                self.interrupt_totals.clear();
                self.head_down_damage = 0;
                self.head_down_action_seq = Some(self.action_seq);
                self.action_row = rng.random_range(0..5);
                let ball = self.elapsed_ms >= self.config.initial_ball_ms
                    && self
                        .ball_end
                        .is_none_or(|at| self.elapsed_ms >= at.saturating_add(rules.ball_ms));
                self.effective_threshold = self.config.threshold(active_players, self.element_interrupt_count);
                self.action_col = if ball { 0 } else { BEND_ONLY };
                self.action_is_fire = ball
                    && match self.last_ball {
                        Some((_, fire)) if self.config.alternate => !fire,
                        _ => rng.random_bool(0.5),
                    };
                self.action_remaining_ms = if ball {
                    12000
                } else {
                    self.config.bend_only_duration_ms
                };
            }
            BossAction::Spawn => {
                self.action_row = rng.random_range(0..5);
                self.action_col = 0;
                self.action_is_fire = false;
                self.action_remaining_ms = 2200;
            }
            BossAction::Stomp => {
                self.action_row = rng.random_range(0..4);
                self.action_col = 5;
                self.action_is_fire = false;
                self.action_remaining_ms = 2600;
            }
            BossAction::Bungee => {
                // Bungee had no row or ball color. Carry count and heavy eligibility in those slots.
                self.action_row = rules.count;
                self.action_col =
                    rng.random_range(rules.min_col..=rules.min_col.max(9 - rules.count).min(rules.min_col + 2));
                self.action_is_fire = rules.heavy;
                self.action_remaining_ms = 5500;
            }
            BossAction::RvDrop => {
                self.action_row = rng.random_range(0..4);
                // Left edge of the 3x2 rectangle. Keep the original targeting band where possible.
                self.action_col = rng.random_range(self.config.rv_min_col..=self.config.rv_min_col.max(2));
                self.action_is_fire = false;
                self.action_remaining_ms = 3200;
            }
            BossAction::Idle | BossAction::Death => {}
        }
    }

    pub fn sync_line(&self, match_id: u64, seat: usize) -> String {
        let (ack, applied) = self.damage_receipts.get(&seat).copied().unwrap_or_default();
        let (_, kill_seq, kill_offset) = self.killing_hit.filter(|hit| hit.0 == seat).unwrap_or_default();
        let [p1, p2, surge2] = self.phase_ends;
        format!(
            "BOSS {match_id} 1 {} {} {} {} {} {} {} {} {} {} {} {} {} {ack} {applied} {kill_seq} {kill_offset} {p1} {p2} {surge2}",
            self.max_hp,
            self.hp,
            self.phase,
            self.action as u8,
            self.action_seq,
            self.action_row,
            self.action_col,
            u8::from(self.action_is_fire),
            self.action_remaining_ms,
            self.hijack_mutator,
            self.hijack_remaining_ms,
            self.bg_wave_seq,
            self.bg_surge_seq,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rand::{SeedableRng, rngs::StdRng};

    #[test]
    fn legacy_and_partial_actions() {
        let legacy = BossConfig::from_config(
            &GameConfig::parse(br#"{"boss_zomboss":{}}"#).unwrap(),
            Difficulty::Normal,
        );
        assert_eq!((legacy.bg_initial_delay_ms, legacy.initial_ball_ms), (20000, 45000));
        assert!(legacy.alternate);
        assert_eq!(
            legacy.phase_actions.map(|p| (p.allow_rv, p.bend_ms, p.ball_ms)),
            [(false, 26000, 55000), (true, 20000, 38000), (true, 15000, 26000)]
        );
        let cfg = GameConfig::parse(
            br#"{"boss_zomboss":{"actions":{"initialIceFireBallDelaySec":-3,
            "preventConsecutiveSameBall":false,"phases":{"1":{"allowRvThrow":true,"minBendCooldownSec":-2,
            "minIceFireBallCooldownSec":-1}}}}}"#,
        )
        .unwrap();
        let custom = BossConfig::from_config(&cfg, Difficulty::Normal);
        let p = custom.phase_actions[0];
        assert_eq!(
            (
                custom.initial_ball_ms,
                custom.alternate,
                p.allow_rv,
                p.bend_ms,
                p.ball_ms
            ),
            (0, false, true, 0, 0)
        );
    }

    #[test]
    fn phase_floors_execute_and_final_bends() {
        let mut rng = StdRng::seed_from_u64(1);
        let mut b = BossState::new(&GameConfig::empty(), Difficulty::Normal, 1);
        b.max_hp = 10001;
        for (seq, phase, hp, target) in [
            (1, 1, 8101, 8001),
            (2, 2, 2601, 2501),
            (3, 3, 2501, 501),
            (4, 3, 501, 0),
        ] {
            b.phase = phase;
            b.hp = hp;
            b.action_seq = seq;
            b.action = BossAction::HeadDown;
            b.head_down_action_seq = Some(seq);
            b.head_down_damage = 0;
            let amount = if phase < 3 { b.max_hp * 3 / 100 } else { u32::MAX };
            b.apply_damage(1, seq, amount, seq, &mut rng);
            assert_eq!(
                (b.hp, b.phase, b.head_down_damage),
                (target, (phase + 1).min(3), hp - target)
            );
            assert_eq!(
                b.action,
                if target == 0 {
                    BossAction::Death
                } else {
                    BossAction::Idle
                }
            );
            b.apply_damage(2, seq, u32::MAX, seq, &mut rng);
            assert_eq!(b.hp, target);
        }
        assert_eq!(b.bg_surge_seq, 2);
    }

    #[test]
    fn independent_bends_and_alternating_balls() {
        let mut rng = StdRng::seed_from_u64(77);
        let mut b = BossState::new(&GameConfig::empty(), Difficulty::Normal, 1);
        let mut colors = Vec::new();
        let mut plain = 0;
        for _ in 0..6000 {
            let prev = b.action_seq;
            b.tick(Duration::from_millis(100), 1, &mut rng);
            assert_ne!(b.action, BossAction::RvDrop);
            if prev == b.action_seq || b.action != BossAction::HeadDown {
                continue;
            }
            if let Some(at) = b.risen_at {
                assert!(b.elapsed_ms >= at + 26000);
            }
            if b.action_col == BEND_ONLY {
                plain += 1;
                assert!(!b.interrupt_head(1, b.action_seq, 100));
            } else {
                assert!(b.elapsed_ms >= 45000);
                if let Some(end) = b.ball_end {
                    assert!(b.elapsed_ms >= end + 55000);
                }
                assert_ne!(colors.last(), Some(&b.action_is_fire));
                colors.push(b.action_is_fire);
            }
        }
        assert!(plain > 0 && colors.len() >= 3);
    }

    #[test]
    fn rise_includes_hitstop_and_counter_restarts_ball_clock_once() {
        let mut rng = StdRng::seed_from_u64(2);
        let mut b = BossState::new(&GameConfig::empty(), Difficulty::Normal, 1);
        b.action = BossAction::HeadDown;
        b.action_seq = 1;
        b.head_down_action_seq = Some(1);
        b.action_remaining_ms = SPIT_MS;
        b.tick(Duration::from_millis(839), 1, &mut rng);
        assert_eq!(b.last_ball, None);
        b.tick(Duration::from_millis(1161), 1, &mut rng);
        assert_eq!(b.last_ball, Some((1, false)));
        assert_eq!(b.ball_end, Some(2000));
        b.apply_damage(1, 1, u32::MAX, 1, &mut rng);
        assert_eq!(b.risen_at, Some(4500));
        assert_eq!(b.hp, 144000);
        b.tick(Duration::from_millis(2400), 1, &mut rng);
        assert_eq!(b.action_remaining_ms, 100);
        assert!(b.interrupt_head(1, 1, 0));
        b.tick(Duration::from_millis(100), 1, &mut rng);
        assert!(!b.interrupt_head(2, 1, 0));
        assert_eq!(b.ball_end, Some(4400));
        assert_eq!(b.element_interrupt_count, 0);
    }

    #[test]
    fn interrupted_charge_stays_head_down_and_keeps_color_history() {
        let mut b = BossState::new(&GameConfig::empty(), Difficulty::Normal, 1);
        b.action = BossAction::HeadDown;
        b.action_seq = 2;
        b.action_remaining_ms = 9000;
        b.last_ball = Some((1, true));
        b.elapsed_ms = 60000;
        assert!(b.interrupt_head(1, 2, 195));
        assert_eq!(b.last_ball, Some((1, true)));
        assert_eq!(b.action, BossAction::HeadDown);
        assert_eq!(b.action_col, BEND_BALL_CANCELLED);
        assert_eq!(b.action_remaining_ms, 9000); // Already above the floor; never shortened.
        assert_eq!(b.risen_at, None);
        assert_eq!(b.ball_end, Some(60000));
    }

    #[test]
    fn shipped_and_legacy_difficulty_rules() {
        for bytes in [
            br#"{"boss_zomboss":{"actions":{"phases":{"1":{"allowRvThrow":false}}}}}"#.as_slice(),
            include_bytes!("../game_config.json"),
            include_bytes!("../game_config.example.json"),
        ] {
            let cfg = GameConfig::parse(bytes).unwrap();
            for (diff, rv, bungee, rw, bw, count, threshold) in [
                (Difficulty::Fast, 114000, 71400, 0.35, 0.45, 1, 143),
                (Difficulty::Normal, 87000, 56700, 0.6, 0.7, 1, 195),
                (Difficulty::Hard, 72000, 48300, 0.8, 0.85, 2, 221),
                (Difficulty::Extreme, 60000, 42000, 1., 1., 2, 260),
            ] {
                let c = BossConfig::from_config(&cfg, diff);
                assert_eq!((c.bungee_delay_ms, c.grace_ms, c.rv_min_col), (30000, 18000, 1));
                assert_eq!((c.phase_actions[1].rv_ms, c.phase_actions[1].bungee_ms), (rv, bungee));
                assert_eq!((c.rates.rv_weight, c.rates.bungee_weight), (rw, bw));
                assert_eq!(c.phase_actions.map(|p| p.count), [count, count + 1, count + 1]);
                assert_eq!(c.threshold(0, 0), threshold);
                assert_eq!(c.threshold(9, 10), threshold * 5);
            }
        }
    }

    #[test]
    fn special_action_windows_and_targets() {
        let mut rng = StdRng::seed_from_u64(4);
        let mut b = BossState::new(&GameConfig::empty(), Difficulty::Extreme, 1);
        b.elapsed_ms = 29999;
        assert_eq!(b.special_weights(), (0., 0.));
        b.elapsed_ms += 1;
        assert_eq!(b.special_weights(), (0., 12.));
        for _ in 0..200 {
            b.start_next_action(1, &mut rng);
            if b.action == BossAction::Bungee {
                break;
            }
        }
        assert_eq!(b.action, BossAction::Bungee);
        assert_eq!(b.action_row, 2);
        assert!(b.action_col >= 3 && !b.action_is_fire);
        b.tick(Duration::from_millis(5500), 1, &mut rng);
        assert_eq!(b.next_bungee, 83500);
        b.elapsed_ms = b.next_bungee;
        assert_eq!(b.special_weights().1, 0.);
        b.last_action = BossAction::HeadDown;
        b.head_down_action_seq = Some(b.action_seq);
        b.apply_damage(1, 1, u32::MAX, b.action_seq, &mut rng);
        assert_eq!(b.phase, 2);
        b.elapsed_ms += 17999;
        assert_eq!(b.special_weights(), (0., 12.));
        b.elapsed_ms += 1;
        assert_eq!(b.special_weights().0, 18.);
        for _ in 0..200 {
            b.start_next_action(1, &mut rng);
            if b.action == BossAction::RvDrop {
                break;
            }
        }
        assert_eq!(b.action, BossAction::RvDrop);
        assert!(b.action_col >= 1 && b.action_col + 2 <= 8);
        b.tick(Duration::from_millis(3200), 1, &mut rng);
        assert_eq!(b.next_rv, b.elapsed_ms + 60000);
        b.elapsed_ms = b.next_rv;
        assert_eq!(b.special_weights().0, 0.);
        b.last_action = BossAction::Spawn;
        assert_eq!(b.special_weights().0, 18.);
    }

    #[test]
    fn charge_locks_threshold_and_consumes_only_new_cumulative_reports() {
        let cfg = GameConfig::parse(br#"{"boss_zomboss":{"actions":{"phases":{"1":{"bungeeCount":1}}}}}"#).unwrap();
        let mut b = BossState::new(&cfg, Difficulty::Normal, 1);
        assert_eq!(b.rules().count, 1);
        let mut rng = StdRng::seed_from_u64(6);
        for (players, expected) in [(2, 293), (3, 488)] {
            b.elapsed_ms += 100000;
            b.interrupt_totals.insert(1, 999.);
            for _ in 0..200 {
                b.start_next_action(players, &mut rng);
                if b.action == BossAction::HeadDown {
                    break;
                }
            }
            assert_eq!((b.action, b.action_col), (BossAction::HeadDown, 0));
            assert!(b.interrupt_totals.is_empty());
            assert_eq!(b.effective_threshold, expected);
            b.tick(Duration::from_millis(100), 4, &mut rng);
            assert!(!b.interrupt_head(1, b.action_seq, expected - 1));
            assert!(!b.interrupt_head(1, b.action_seq, expected - 1));
            assert!(b.interrupt_head(2, b.action_seq, 1));
            assert!(b.interrupt_totals.is_empty());
            assert_eq!(b.ball_end, Some(b.elapsed_ms));
        }
        assert_eq!(b.element_interrupt_count, 2);
    }

    fn head_down_with_charge(remaining: u64) -> BossState {
        let mut b = BossState::new(&GameConfig::empty(), Difficulty::Normal, 1);
        b.action = BossAction::HeadDown;
        b.action_seq = 7;
        b.head_down_action_seq = Some(7);
        b.action_col = 0;
        b.action_remaining_ms = remaining;
        b.elapsed_ms = 60000;
        b
    }

    #[test]
    fn permanent_eviction_reprices_only_the_live_charge() {
        let mut b = head_down_with_charge(9000);
        b.config = BossConfig::from_config(&GameConfig::empty(), Difficulty::Extreme);
        b.effective_threshold = b.config.threshold(2, 0);
        assert_eq!(b.effective_threshold, 390);
        assert!(!b.interrupt_head(1, 7, 300));
        b.tick(Duration::from_millis(10), 1, &mut StdRng::seed_from_u64(6));
        assert_eq!(b.effective_threshold, 390);
        b.on_permanent_eviction(1);
        assert_eq!((b.effective_threshold, b.action_seq, b.action_col), (260, 7, BEND_BALL_CANCELLED));
        assert_eq!(b.element_interrupt_count, 1);
        b.on_permanent_eviction(1);
        assert_eq!(b.element_interrupt_count, 1);
    }

    #[test]
    fn charge_interrupt_cancels_ball_but_keeps_bend_and_records_cooldown() {
        let mut b = head_down_with_charge(9000);
        let mut rng = StdRng::seed_from_u64(11);
        b.apply_damage(1, 1, 1000, 7, &mut rng);
        let damage_before = b.head_down_damage;
        assert!(b.interrupt_head(1, 7, 195));
        // Ball is gone, but the head stays down with the same damage counter.
        assert_eq!(b.action, BossAction::HeadDown);
        assert_eq!(b.action_col, BEND_BALL_CANCELLED);
        assert_eq!(b.head_down_action_seq, Some(7));
        assert_eq!(b.head_down_damage, damage_before);
        assert_eq!(b.risen_at, None);
        // Cooldown/anti-consecutive data written as for a resolved ball.
        assert_eq!(b.ball_end, Some(60000));
        assert_eq!(b.element_interrupt_count, 1);
        // Same cumulative threshold: seat 2 completes nothing new; repeats are ignored.
        assert!(!b.interrupt_head(2, 7, 1));
        assert!(!b.interrupt_raw(3, 7, 500_000));
        assert_eq!(b.element_interrupt_count, 1);
        assert_eq!(b.action_col, BEND_BALL_CANCELLED);
    }

    #[test]
    fn interrupt_floors_short_remaining_and_never_shrinks_long_remaining() {
        let mut short = head_down_with_charge(4000);
        assert!(short.interrupt_head(1, 7, 195));
        assert_eq!(short.action_remaining_ms, 6000);
        assert_eq!(short.config.min_bend_remaining_ms, 6000);

        let mut long = head_down_with_charge(9000);
        assert!(long.interrupt_head(1, 7, 195));
        assert_eq!(long.action_remaining_ms, 9000);

        let cfg =
            GameConfig::parse(br#"{"boss_zomboss":{"minBendRemainingSecAfterInterrupt":5.0}}"#)
                .unwrap();
        let mut custom = BossState::new(&cfg, Difficulty::Normal, 1);
        custom.action = BossAction::HeadDown;
        custom.action_seq = 9;
        custom.action_col = 0;
        custom.action_remaining_ms = 4000; // Still inside the charge window (> SPIT_MS).
        custom.elapsed_ms = 1000;
        assert_eq!(custom.config.min_bend_remaining_ms, 5000);
        assert!(custom.interrupt_raw(1, 9, 390_000));
        assert_eq!(custom.action_remaining_ms, 5000);
        // A zero floor still cancels the ball without forcing an extension.
        let cfg0 =
            GameConfig::parse(br#"{"boss_zomboss":{"minBendRemainingSecAfterInterrupt":0.0}}"#)
                .unwrap();
        let mut zero = BossState::new(&cfg0, Difficulty::Normal, 1);
        zero.action = BossAction::HeadDown;
        zero.action_seq = 9;
        zero.action_col = 0;
        zero.action_remaining_ms = 4000;
        zero.elapsed_ms = 1000;
        assert!(zero.interrupt_raw(1, 9, 390_000));
        assert_eq!(zero.action_remaining_ms, 4000);
        assert_eq!(zero.action, BossAction::HeadDown);
        assert_eq!(zero.action_col, BEND_BALL_CANCELLED);
    }

    #[test]
    fn interrupted_bend_still_rises_at_shared_damage_cap() {
        let mut b = head_down_with_charge(6000);
        b.phase = 3; // Stay clear of the 80%/25% phase floors and their hitstop.
        let mut rng = StdRng::seed_from_u64(12);
        assert!(b.interrupt_head(1, 7, 195));
        assert_eq!(b.action, BossAction::HeadDown);

        let cap = ((u64::from(b.max_hp) * u64::from(b.config.max_damage_percent_per_bend)) / 100)
            .max(1) as u32;
        assert!(b.apply_damage(1, 1, cap - b.head_down_damage, 7, &mut rng));
        assert_eq!(b.head_down_damage, cap);
        assert_eq!(b.head_down_action_seq, None);
        assert_eq!(b.action, BossAction::Idle);
        assert_eq!(b.risen_at, Some(62000));
        assert_eq!(b.action_remaining_ms, RISE_MS);
    }

    #[test]
    fn rolled_ball_destruction_does_not_extend_bend() {
        let mut rng = StdRng::seed_from_u64(13);
        let mut b = head_down_with_charge(2660);
        b.head_down_action_seq = None;
        b.last_ball = Some((7, false));
        b.countered = false;
        let before = b.action_remaining_ms;
        assert!(b.interrupt_head(1, 7, 0));
        assert_eq!(b.action, BossAction::HeadDown);
        assert_eq!(b.action_col, 0);
        assert_eq!(b.action_remaining_ms, before);
        assert_eq!(b.risen_at, None);
        assert_eq!(b.element_interrupt_count, 0);
        // A second report for the same rolled ball is idempotent.
        assert!(!b.interrupt_head(2, 7, 0));
        // Element buildup past contact cannot restart a cancelled/charged window.
        assert!(!b.interrupt_raw(1, 7, 390_000));
        let _ = &mut rng;
    }

    #[test]
    fn charge_interrupt_and_cap_share_one_damage_budget_across_seats() {
        let mut b = head_down_with_charge(5000);
        let mut rng = StdRng::seed_from_u64(14);
        // Partial element buildup from two seats cancels the ball once.
        assert!(!b.interrupt_head(1, 7, 120));
        assert!(b.interrupt_head(2, 7, 75));
        assert_eq!(b.element_interrupt_count, 1);
        assert_eq!(b.action_remaining_ms, 6000);
        // Damage from both seats keeps accumulating to the single 20% cap.
        let cap = ((u64::from(b.max_hp) * u64::from(b.config.max_damage_percent_per_bend)) / 100)
            .max(1) as u32;
        assert!(b.apply_damage(1, 1, cap / 2, 7, &mut rng));
        assert!(b.apply_damage(2, 1, cap, 7, &mut rng));
        assert_eq!(b.head_down_damage, cap);
        assert_eq!(b.action, BossAction::Idle);
        assert!(b.apply_damage(3, 1, cap, 7, &mut rng));
        assert_eq!(b.head_down_damage, cap);
    }

    #[test]
    fn resistance_applies_once_before_pooling_fractional_seats() {
        let mut b = BossState::new(&GameConfig::empty(), Difficulty::Extreme, 2);
        b.action = BossAction::HeadDown;
        b.action_seq = 4;
        b.action_remaining_ms = 9000;
        assert!(!b.interrupt_raw(1, 4, 389000));
        assert!(!b.interrupt_raw(1, 4, 389000));
        assert_eq!(b.interrupt_totals[&1], 194.5);
        assert!(!b.interrupt_raw(2, 4, 390999));
        assert!(b.interrupt_raw(2, 4, 391000));
        assert_eq!(b.element_interrupt_count, 1);
        assert!(!b.interrupt_raw(2, 4, 391000));
    }

    #[test]
    fn ninety_five_percent_slot_resistance_does_not_change_interrupt_threshold() {
        // Only the slot multiplier moves to 0.05; the interrupt multiplier stays 0.5.
        let cfg = GameConfig::parse(
            br#"{"boss_zomboss":{"elementBuildupMultiplier":0.05,"elementInterruptBuildupMultiplier":0.5}}"#,
        )
        .unwrap();
        let parsed = BossConfig::from_config(&cfg, Difficulty::Normal);
        assert_eq!(parsed.buildup_multiplier, 0.05);
        assert_eq!(parsed.interrupt_buildup_multiplier, 0.5);

        let mut b = BossState::new(&cfg, Difficulty::Normal, 1);
        b.action = BossAction::HeadDown;
        b.action_seq = 7;
        b.head_down_action_seq = Some(7);
        b.action_col = 0;
        b.action_remaining_ms = 9000;
        b.elapsed_ms = 60000;
        // Normal/solo threshold is 195; 390000 milli * 0.5 = 195 exactly.
        // If the 0.05 slot multiplier leaked in, this would need 20x more buildup.
        assert_eq!(b.effective_threshold, 195);
        assert!(!b.interrupt_raw(1, 7, 389000)); // 194.5, below threshold
        assert!(b.interrupt_raw(2, 7, 390000)); // +195.0, reaches threshold
        assert_eq!(b.element_interrupt_count, 1);
        assert_eq!(b.action, BossAction::HeadDown);
        assert_eq!(b.action_col, BEND_BALL_CANCELLED);
        assert_eq!(b.ball_end, Some(60000));
    }

    #[test]
    fn bend_only_lasts_full_configured_duration() {
        let mut rng = StdRng::seed_from_u64(31);
        let mut b = BossState::new(&GameConfig::empty(), Difficulty::Normal, 1);
        assert_eq!(b.config.bend_only_duration_ms, 10000);
        // Before initial_ball_ms (45s), any HeadDown starts as BEND_ONLY.
        for _ in 0..200 {
            b.start_next_action(1, &mut rng);
            if b.action == BossAction::HeadDown {
                break;
            }
        }
        assert_eq!((b.action, b.action_col, b.action_remaining_ms), (BossAction::HeadDown, BEND_ONLY, 10000));
        // Passing the old 8500ms cutoff must NOT end the bend early.
        b.tick(Duration::from_millis(8500), 1, &mut rng);
        assert_eq!((b.action, b.action_remaining_ms), (BossAction::HeadDown, 1500));
        b.tick(Duration::from_millis(1499), 1, &mut rng);
        assert_eq!((b.action, b.action_remaining_ms), (BossAction::HeadDown, 1));
        b.tick(Duration::from_millis(1), 1, &mut rng);
        assert_eq!((b.action, b.action_remaining_ms), (BossAction::Idle, RISE_MS));
        assert_eq!(b.risen_at, Some(b.elapsed_ms + RISE_MS));

        // Custom bendOnlyDurationSec applies to BEND_ONLY while ball stays 12000ms.
        let cfg = GameConfig::parse(br#"{"boss_zomboss":{"bendOnlyDurationSec":12.5}}"#).unwrap();
        let mut custom = BossState::new(&cfg, Difficulty::Normal, 1);
        assert_eq!(custom.config.bend_only_duration_ms, 12500);
        for _ in 0..200 {
            custom.start_next_action(1, &mut rng);
            if custom.action == BossAction::HeadDown {
                break;
            }
        }
        assert_eq!((custom.action_col, custom.action_remaining_ms), (BEND_ONLY, 12500));
        custom.tick(Duration::from_millis(12499), 1, &mut rng);
        assert_eq!(custom.action, BossAction::HeadDown);
        custom.tick(Duration::from_millis(1), 1, &mut rng);
        assert_eq!(custom.action, BossAction::Idle);

        // 20% damage cap still ends BEND_ONLY early.
        let mut capped = BossState::new(&GameConfig::empty(), Difficulty::Normal, 1);
        capped.phase = 2;
        capped.hp = capped.max_hp * 70 / 100;
        for _ in 0..200 {
            capped.start_next_action(1, &mut rng);
            if capped.action == BossAction::HeadDown {
                break;
            }
        }
        assert_eq!(capped.action_col, BEND_ONLY);
        let cap = ((u64::from(capped.max_hp) * u64::from(capped.config.max_damage_percent_per_bend)) / 100).max(1) as u32;
        assert!(capped.apply_damage(1, 1, cap, capped.action_seq, &mut rng));
        assert_eq!(capped.action, BossAction::Idle);
    }

    #[test]
    fn phase1_and_phase2_element_interrupt_keeps_scheme_b_floor_and_shared_cap() {
        let mut rng = StdRng::seed_from_u64(32);
        for phase in [1u8, 2u8] {
            let mut b = head_down_with_charge(4000);
            b.phase = phase;
            if phase == 2 {
                b.hp = b.max_hp * 70 / 100;
            }
            assert!(b.apply_damage(1, 1, 2000, 7, &mut rng));
            assert!(b.interrupt_raw(1, 7, 390_000));
            assert_eq!(b.action, BossAction::HeadDown);
            assert_eq!(b.action_col, BEND_BALL_CANCELLED);
            assert_eq!(b.action_remaining_ms, 6000);
            assert_eq!(b.element_interrupt_count, 1);
            assert_eq!(b.head_down_action_seq, Some(7));
            assert_eq!(b.head_down_damage, 2000);
            if phase == 2 {
                let cap = ((u64::from(b.max_hp) * u64::from(b.config.max_damage_percent_per_bend)) / 100).max(1) as u32;
                assert!(b.apply_damage(1, 2, cap - 2000, 7, &mut rng));
                assert_eq!(b.head_down_damage, cap);
                assert_eq!(b.action, BossAction::Idle);
            }
        }
    }

    #[test]
    fn phase3_ignores_element_raw_interrupt_by_default_and_honors_override() {
        let mut rng = StdRng::seed_from_u64(33);
        let mut b = head_down_with_charge(4000);
        b.phase = 3;
        assert!(!b.config.allow_element_interrupt_in_phase3);
        assert!(!b.interrupt_raw(1, 7, 1_000_000));
        assert_eq!(b.action, BossAction::HeadDown);
        assert_eq!(b.action_col, 0);
        assert_eq!(b.action_remaining_ms, 4000);
        assert_eq!(b.element_interrupt_count, 0);
        assert!(b.interrupt_totals.is_empty());
        assert_eq!(b.ball_end, None);
        // Ball still spits normally after crossing SPIT_MS and CONTACT_MS.
        b.tick(Duration::from_millis(1340), 1, &mut rng);
        assert_eq!(b.last_ball, Some((7, false)));

        // Config override restores Phase 3 element charge interrupt with Scheme B floor.
        let cfg = GameConfig::parse(br#"{"boss_zomboss":{"allowElementInterruptInPhase3":true}}"#).unwrap();
        let mut allowed = BossState::new(&cfg, Difficulty::Normal, 1);
        allowed.phase = 3;
        allowed.action = BossAction::HeadDown;
        allowed.action_seq = 7;
        allowed.head_down_action_seq = Some(7);
        allowed.action_col = 0;
        allowed.action_remaining_ms = 4000;
        allowed.elapsed_ms = 60000;
        assert!(allowed.interrupt_raw(1, 7, 390_000));
        assert_eq!(allowed.action_col, BEND_BALL_CANCELLED);
        assert_eq!(allowed.action_remaining_ms, 6000);
        assert_eq!(allowed.element_interrupt_count, 1);
    }

    #[test]
    fn phase3_direct_counter_cancels_ball_without_floor_extension_or_cap_reset() {
        let mut rng = StdRng::seed_from_u64(34);
        let mut b = head_down_with_charge(4000);
        b.phase = 3;
        b.hp = b.max_hp * 25 / 100;
        assert!(b.apply_damage(1, 1, 1000, 7, &mut rng));
        // Direct counter during P3 charge cancels the ball but does NOT extend to 6000ms.
        assert!(b.interrupt_head(1, 7, 1));
        assert_eq!(b.action, BossAction::HeadDown);
        assert_eq!(b.action_col, BEND_BALL_CANCELLED);
        assert_eq!(b.action_remaining_ms, 4000);
        assert_eq!(b.element_interrupt_count, 0);
        assert_eq!(b.ball_end, Some(60000));
        assert_eq!(b.head_down_action_seq, Some(7));
        assert_eq!(b.head_down_damage, 1000);
        assert!(!b.interrupt_head(2, 7, 1));
        let cap = ((u64::from(b.max_hp) * u64::from(b.config.max_damage_percent_per_bend)) / 100).max(1) as u32;
        assert!(b.apply_damage(1, 2, cap - 1000, 7, &mut rng));
        assert_eq!(b.head_down_damage, cap);
        assert_eq!(b.action, BossAction::Idle);

        // Rolled-ball destruction (total == 0) in P3 remains unchanged and idempotent.
        let mut rolled = head_down_with_charge(2500);
        rolled.phase = 3;
        rolled.action_seq = 8;
        rolled.head_down_action_seq = None;
        rolled.last_ball = Some((8, true));
        rolled.countered = false;
        assert!(rolled.interrupt_head(1, 8, 0));
        assert_eq!(rolled.action_col, 0);
        assert_eq!(rolled.action_remaining_ms, 2500);
        assert_eq!(rolled.element_interrupt_count, 0);
        assert!(rolled.countered);
        assert!(!rolled.interrupt_head(2, 8, 0));
    }
}
