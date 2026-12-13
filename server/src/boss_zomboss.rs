use std::collections::BTreeMap;
use std::time::Duration;

use rand::Rng;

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
    pub p2_threshold: f32,
    pub p3_threshold: f32,
    pub max_damage_percent_per_bend: u32,
    pub hijack_enabled: bool,
    pub hijack_duration_ms: u64,
    pub hijack_pool: Vec<String>,
    pub bg_spawner_enabled: bool,
    pub bg_initial_delay_ms: u64,
    pub bg_interval_ms: [u64; 3],
    pub surge_enabled: bool,
    pub surge_on_phase_change: bool,
    pub surge_interval_ms: [u64; 2],
    pub interrupt_threshold: u32,
}

impl BossConfig {
    pub fn from_config(config: &GameConfig, difficulty: Difficulty) -> Self {
        let diff_key = difficulty.config_key();
        let default_diff_mult = match difficulty {
            Difficulty::Fast => 0.75,
            Difficulty::Normal => 1.0,
            Difficulty::Hard => 1.35,
            Difficulty::Extreme => 1.8,
        };
        let mut player_scale = [1.0, 1.5, 2.0, 2.5];
        if let Some(arr) = config.value(&["boss_zomboss", "playerHealthScale"]).and_then(|v| v.as_array()) {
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
                    .filter_map(|v| v.as_str().filter(|s| crate::stage_mutator::valid_id(s)).map(str::to_string))
                    .collect()
            })
            .unwrap_or_default();
        if hijack_pool.is_empty() {
            hijack_pool = vec![
                "lightning_night".into(),
                "blind_box".into(),
                "acid_rain".into(),
            ];
        }
        let bg_p1 = (config.float(&["boss_zomboss", "backgroundSpawner", "phases", "1", "intervalSec"], 15.0, 1.0, 60.0) * 1000.0).round() as u64;
        let bg_p2 = (config.float(&["boss_zomboss", "backgroundSpawner", "phases", "2", "intervalSec"], 9.5, 1.0, 60.0) * 1000.0).round() as u64;
        let bg_p3 = (config.float(&["boss_zomboss", "backgroundSpawner", "phases", "3", "intervalSec"], 7.5, 1.0, 60.0) * 1000.0).round() as u64;
        let interval = |key: &str, default: f32| {
            let legacy = config.float(
                &["boss_zomboss", "backgroundSpawner", "surge", "periodicIntervalSecInP2P3"],
                default, 5.0, 120.0,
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
            p2_threshold: config.float(&["boss_zomboss", "phaseThresholds", "p2"], 0.65, 0.05, 0.99),
            p3_threshold: config.float(&["boss_zomboss", "phaseThresholds", "p3"], 0.30, 0.01, 0.95),
            max_damage_percent_per_bend: config.int(&["boss_zomboss", "maxDamagePercentPerBend"], 25, 1, 100) as u32,
            hijack_enabled: config.boolean(&["boss_zomboss", "mutatorHijack", "enabled"], true),
            hijack_duration_ms: (config.float(&["boss_zomboss", "mutatorHijack", "durationSec"], 20.0, 1.0, 120.0) * 1000.0).round() as u64,
            hijack_pool,
            bg_spawner_enabled: config.boolean(&["boss_zomboss", "backgroundSpawner", "enabled"], true),
            bg_initial_delay_ms: (config.value(&["boss_zomboss", "backgroundSpawner", "initialDelaySec"])
                .and_then(|value| value.as_f64()).unwrap_or(20.0).max(0.0) * 1000.0).round() as u64,
            bg_interval_ms: [bg_p1, bg_p2, bg_p3],
            surge_enabled: config.boolean(&["boss_zomboss", "backgroundSpawner", "surge", "enabled"], true),
            surge_on_phase_change: config.boolean(&["boss_zomboss", "backgroundSpawner", "surge", "triggerOnPhaseChange"], true),
            surge_interval_ms: [interval("periodicIntervalSecInP2", 42.0), interval("periodicIntervalSecInP3", 32.0)],
            interrupt_threshold: config.int(&["boss_zomboss", "iceFireBallElementInterruptThreshold"], 100, 1, 1000) as u32,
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
    pub head_down_damage: u32,
    pub head_down_action_seq: Option<u64>,
    pub hijack_mutator: String,
    pub hijack_remaining_ms: u64,
    pub bg_cooldown_ms: u64,
    pub bg_wave_seq: u64,
    pub bg_surge_cooldown_ms: u64,
    pub bg_surge_seq: u64,
    pub interrupt_totals: BTreeMap<usize, u32>,
    pub killing_hit: Option<(usize, u64, u32)>,
    // Cumulative sequence boundaries let a lagging board replay each wave in its original phase.
    pub phase_ends: [u64; 3],
    damage_receipts: BTreeMap<usize, (u64, u32)>,
}

impl BossState {
    pub fn new(config: &GameConfig, difficulty: Difficulty, active_players: usize) -> Self {
        let boss_cfg = BossConfig::from_config(config, difficulty);
        let idx = active_players.clamp(1, 4) - 1;
        let max_hp = ((boss_cfg.base_hp as f64)
            * f64::from(boss_cfg.player_scale[idx])
            * f64::from(boss_cfg.difficulty_mult))
        .round()
        .max(1000.0) as u32;
        let bg_cooldown_ms = boss_cfg.bg_initial_delay_ms;
        let bg_surge_cooldown_ms = boss_cfg.surge_interval_ms[0];
        Self {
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

    pub fn apply_damage(
        &mut self,
        seat: usize,
        seq: u64,
        amount: u32,
        action_seq: u64,
        rng: &mut impl Rng,
    ) -> bool {
        let (last_seq, _) = self.damage_receipts.get(&seat).copied().unwrap_or_default();
        if seq <= last_seq {
            return false;
        }
        self.damage_receipts.insert(seat, (seq, 0));
        if self.is_dead() || amount == 0 {
            return true;
        }
        // Acknowledge stale reports without charging them to a later bend.
        if action_seq == 0 || action_seq > self.action_seq || self.head_down_action_seq != Some(action_seq) {
            return true;
        }
        let cap = ((u64::from(self.max_hp) * u64::from(self.config.max_damage_percent_per_bend)) / 100).max(1) as u32;
        let effective = amount.min(cap.saturating_sub(self.head_down_damage)).min(self.hp);
        if effective == 0 {
            return true;
        }
        self.damage_receipts.insert(seat, (seq, effective));
        self.head_down_damage += effective;
        self.hp -= effective;
        if self.hp == 0 {
            self.killing_hit = Some((seat, seq, effective));
        } else if self.action == BossAction::HeadDown && self.head_down_damage >= cap {
            self.end_bend();
        }
        let prev_phase = self.phase;
        let ratio = self.hp as f32 / self.max_hp as f32;
        if self.phase == 1 && ratio <= self.config.p2_threshold {
            self.phase_ends[0] = self.bg_wave_seq;
            self.phase = 2;
            self.trigger_hijack(rng);
        }
        if self.phase <= 2 && ratio <= self.config.p3_threshold {
            self.phase_ends[1] = self.bg_wave_seq;
            self.phase_ends[2] = self.bg_surge_seq;
            self.phase = 3;
            self.trigger_hijack(rng);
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
        true
    }

    fn end_bend(&mut self) {
        self.action = BossAction::Idle;
        self.action_remaining_ms = 0;
        self.action_cooldown_ms = if self.phase >= 3 { 1800 } else { 2800 };
    }

    pub fn interrupt_head(&mut self, seat: usize, action_seq: u64, total: u32) -> bool {
        if self.phase < 2 || self.action != BossAction::HeadDown || self.action_seq != action_seq
            || self.action_remaining_ms <= 3500 || self.is_dead()
        {
            return false;
        }
        let contribution = self.interrupt_totals.entry(seat).or_default();
        *contribution = (*contribution).max(total.min(self.config.interrupt_threshold));
        if self.interrupt_totals.values().sum::<u32>() < self.config.interrupt_threshold {
            return false;
        }
        self.end_bend();
        true
    }

    pub fn tick(&mut self, elapsed: Duration, _active_players: usize, rng: &mut impl Rng) {
        let ms = elapsed.as_millis() as u64;
        if ms == 0 || self.is_dead() {
            return;
        }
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
            self.action_remaining_ms = self.action_remaining_ms.saturating_sub(ms);
            if self.action_remaining_ms == 0 {
                self.action = BossAction::Idle;
                self.action_cooldown_ms = match self.phase {
                    1 => rng.random_range(2600..=3800),
                    2 => rng.random_range(2000..=3200),
                    _ => rng.random_range(1200..=2200),
                };
            }
            return;
        }
        if self.action_cooldown_ms > ms {
            self.action_cooldown_ms -= ms;
            return;
        }
        self.action_cooldown_ms = 0;
        self.start_next_action(rng);
    }

    fn start_next_action(&mut self, rng: &mut impl Rng) {
        self.action_seq = self.action_seq.saturating_add(1);
        let roll: u32 = rng.random_range(0..100);
        let next = if self.phase == 1 {
            if roll < 40 {
                BossAction::Spawn
            } else if roll < 75 {
                BossAction::HeadDown
            } else {
                BossAction::Stomp
            }
        } else if self.phase == 2 {
            if roll < 28 {
                BossAction::Spawn
            } else if roll < 56 {
                BossAction::HeadDown
            } else if roll < 70 {
                BossAction::Stomp
            } else if roll < 82 {
                BossAction::Bungee
            } else {
                BossAction::RvDrop
            }
        } else if roll < 24 {
            BossAction::Spawn
        } else if roll < 54 {
            BossAction::HeadDown
        } else if roll < 68 {
            BossAction::Stomp
        } else if roll < 80 {
            BossAction::Bungee
        } else {
            BossAction::RvDrop
        };

        self.action = next;
        match next {
            BossAction::HeadDown => {
                self.interrupt_totals.clear();
                self.head_down_damage = 0;
                self.head_down_action_seq = Some(self.action_seq);
                self.action_row = rng.random_range(0..5);
                self.action_col = 0;
                self.action_is_fire = rng.random_bool(0.5);
                self.action_remaining_ms = 12000;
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
                self.action_row = 0;
                self.action_col = rng.random_range(0..3);
                self.action_is_fire = false;
                self.action_remaining_ms = 5500;
            }
            BossAction::RvDrop => {
                self.action_row = rng.random_range(0..4);
                self.action_col = rng.random_range(0..3);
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
