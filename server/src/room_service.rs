use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, Instant};

use crate::coop;
use crate::game_config::{GameConfig, SeatModifiers};
use crate::hex_corruption::{
    AugmentSource, HexCorruptionConfig, HexSlotState, PersonalCorruptionEntry,
};
use rand::{Rng, SeedableRng, rngs::StdRng};
use crate::room::{BreachId, ElementKill, GiftCard, GiftId, MatchStatus, Room, SeatId};
use crate::room_wire::{CombatWire, combat_command};
use crate::score_mode::MAX_SCORE_SUN_BUDGET;
use crate::stage::{
    Difficulty, GameMode, COLUMN_LIKE_YOU_SEE_EM, FULL_POOL, SNOW_SKATING, LIGHTNING_NIGHT, StageMap, MAX_DIFFICULTY, MAX_MOWER_MASK, StageConfig, YetiEvent, ZOMBIE_YETI, ZombieSpawn,
    build_configured_run_stages, generate_column_waves, generate_room_waves, kill_experience_with_armor, roll_yeti_event, stage_progress,
};
#[path = "room_service_enemy_hex.rs"]
pub(crate) mod enemy_hex;
#[path = "room_chat.rs"]
pub(crate) mod chat;

use crate::stage_mutator::{StageMutatorEntry, StageMutators, valid_id};

use results::{
    DEFEAT_REPORT_WINDOW, DEFEAT_SCENE_DISPLAY, DefeatScene, FinishReport, RUN_RESULTS_DISPLAY,
    RunResults, STAGE_CLEAR_DISPLAY,
};
use v4::RoomCommand;
#[cfg(feature = "online-server")]
#[path = "cloud_save.rs"]
pub(crate) mod cloud_save;
#[cfg(feature = "online-server")]
#[path = "speedrun.rs"]
mod speedrun;

#[cfg(test)]
#[path = "room_service_tests.rs"]
mod tests;
#[path = "room_service_results.rs"]
mod results;
#[path = "room_service_observers.rs"]
mod observers;
pub(crate) use observers::{PARTNER_VIEWER_OFFSET, PLAYER_SEATS, VIEWER_SEATS, spectate_source};
#[path = "room_service_transport.rs"]
mod transport;
#[path = "room_service_v4.rs"]
mod v4;
pub use transport::serve;

const HEARTBEAT: Duration = Duration::from_secs(10);
const PARTNER_TAKEOVER: Duration = Duration::from_secs(30);
const WAITING_RESERVATION: Duration = Duration::from_secs(30);
const MATCH_OBSERVER_RESERVATION: Duration = Duration::from_secs(120);
const MATCH_RESERVATION: Duration = Duration::from_secs(30);
const KICK_VOTE_DURATION: Duration = Duration::from_secs(30);
const KICK_VOTE_COOLDOWN: Duration = Duration::from_secs(30);
const SINGLE_OFFLINE_ABORT: Duration = Duration::from_secs(300);
const ALL_OFFLINE_ABORT: Duration = Duration::from_secs(120);
// Count only active play. Missing uploads or acknowledgements must not block
// weather and the receiving lawn's final CLEAR indefinitely.
const SNOW_HANDOFF_TIMEOUT: Duration = Duration::from_secs(15);
const LOAD_TIMEOUT: Duration = Duration::from_secs(30);
const FINISH_DISPLAY: Duration = Duration::from_secs(5);
const MAX_NAME_BYTES: usize = 192;
const MAX_PASSWORD_BYTES: usize = 128;
const MAX_RUSH_CAPSULES: usize = 16;
// Active LAN room handshake version ("52"); corresponds to online protocol VERSION = 50.
pub(crate) const ROOM_HANDSHAKE_VERSION: &str = "52";
const COLONY_RESONANCE_AUGMENT: &str = "sun-shroom-colony-resonance";
const ABSOLUTE_ZERO_AUGMENT: &str = "ice-shroom-absolute-zero";
const GLACIAL_EPOCH_AUGMENT: &str = "ice-shroom-glacial-epoch";
const PROTECT_SUNFLOWER: &str = "protect-sunflower";

pub type RoomError = &'static str;

// A bare refusal remains an ordinary error. A settlement is a complete ordered
// group of one or two credits, followed by the original admission failure.
pub(crate) fn is_coin_settlement(text: &str) -> bool {
    let Some((prefix, reason)) = text.strip_suffix('\n').and_then(|s| s.rsplit_once("\nERR ")) else {
        return false;
    };
    !reason.is_empty() && reason.bytes().all(|b| b.is_ascii_uppercase() || b == b'_' || b.is_ascii_digit())
        && (1..=2).contains(&prefix.lines().count())
        && prefix.lines().all(|line| line.starts_with("COOP_COINS_CREDIT "))
}

// Once joined, ordinary command rejections must never close the control stream.
pub(crate) fn is_live_coin_settlement(text: &str) -> bool {
    text.ends_with("\nERR COOP_HOST_KICKED\n") && is_coin_settlement(text)
}

pub struct RoomSettings {
    capacity: usize,
    difficulty: u8,
    port: Option<u16>,
    pub(crate) allow_spectate: bool,
    pub(crate) game_mode: GameMode,
    name: String,
    password: String,
}

impl RoomSettings {
    pub fn hosted(
        capacity: usize,
        difficulty: u8,
        name_hex: &str,
        password_hex: &str,
    ) -> Result<Self, RoomError> {
        Self::hosted_with_mode(capacity, difficulty, true, GameMode::Race, name_hex, password_hex)
    }

    pub fn hosted_with_spectate(
        capacity: usize,
        difficulty: u8,
        allow_spectate: bool,
        name_hex: &str,
        password_hex: &str,
    ) -> Result<Self, RoomError> {
        Self::hosted_with_mode(capacity, difficulty, allow_spectate, GameMode::Race, name_hex, password_hex)
    }

    pub fn hosted_with_mode(
        capacity: usize,
        difficulty: u8,
        allow_spectate: bool,
        game_mode: GameMode,
        name_hex: &str,
        password_hex: &str,
    ) -> Result<Self, RoomError> {
        Self::validated(capacity, difficulty, None, allow_spectate, game_mode, name_hex, password_hex)
    }

    fn validated(
        capacity: usize,
        difficulty: u8,
        port: Option<u16>,
        allow_spectate: bool,
        game_mode: GameMode,
        name: &str,
        password: &str,
    ) -> Result<Self, RoomError> {
        if !(1..=4).contains(&capacity) {
            return Err("CAPACITY");
        }
        if difficulty > MAX_DIFFICULTY {
            return Err("INVALID");
        }
        validate_hex(name, MAX_NAME_BYTES, true)?;
        validate_hex(password, MAX_PASSWORD_BYTES, true)?;
        Ok(Self {
            capacity,
            difficulty,
            port,
            allow_spectate,
            game_mode,
            name: name.into(),
            password: password.into(),
        })
    }

    fn locked(&self) -> u8 {
        u8::from(self.password != "-")
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    Waiting,
    Loading { remaining: Duration, last_tick: Instant },
    Choosing,
    Prep,
    Playing,
    Finished { until: Instant, result: char },
    Closed,
}

#[derive(Default)]
struct PlayerProgress {
    // Cumulative experience at stage entry, updated when the team wins.
    entry_experience: u32,
    earned_experience: u32,
    last_kill_sequence: u64,
}

fn parse_armor_experience(fields: &[&str]) -> Result<u32, RoomError> {
    match fields {
        [] => Ok(0),
        [value] => value.parse().map_err(|_| "INVALID"),
        _ => Err("INVALID"),
    }
}

enum KillReceipt {
    Accepted { yeti: bool },
    Skipped,
    Expected(u64),
}

impl PlayerProgress {
    fn record_kill(
        &mut self,
        sequence: u64,
        payload: Option<(u32, u32)>,
        config: &GameConfig,
        playing: bool,
        difficulty: Difficulty,
    ) -> Result<KillReceipt, RoomError> {
        if sequence == 0 {
            return Err("INVALID");
        }
        if sequence <= self.last_kill_sequence {
            return Ok(KillReceipt::Accepted { yeti: false });
        }
        if !playing {
            return Err("STARTED");
        }
        if sequence - self.last_kill_sequence != 1 {
            return Ok(KillReceipt::Expected(self.last_kill_sequence + 1));
        }
        self.last_kill_sequence = sequence;
        let Some((kind, experience)) = payload.and_then(|(kind, armor)| {
            crate::stage::configured_kill_xp(config, kind, armor).map(|experience| (kind, experience))
        }) else {
            return Ok(KillReceipt::Skipped);
        };
        self.add_kill_experience(experience, difficulty);
        Ok(KillReceipt::Accepted { yeti: kind == ZOMBIE_YETI })
    }

    fn add_kill_experience(&mut self, experience: u32, difficulty: Difficulty) {
        let max_experience = difficulty.max_experience();
        self.earned_experience = (self.earned_experience.saturating_add(experience))
            .min(max_experience.saturating_sub(self.entry_experience));
    }

    fn level_and_experience(&self, difficulty: Difficulty) -> (usize, u32) {
        let requirements = difficulty.level_requirements();
        let mut experience = self.entry_experience.saturating_add(self.earned_experience);
        for (level, required) in requirements.into_iter().enumerate() {
            if experience < required {
                return (level + 1, experience);
            }
            experience -= required;
        }
        (requirements.len() + 1, 0)
    }

    fn commit_victory(&mut self) {
        self.entry_experience += std::mem::take(&mut self.earned_experience);
    }
}

// Wire order is fixed by slot: 0..5 = plants (53, 75, 76, 77, 78, 79), 6 = Explorer (33), 7 = Puppeteer (34), 8 = Snapdragon (80), 9 = Solar Sage (81),
// 32..63 = visual-only optional map themes (32 = ancient_egypt, 33 = dark_ages). Zero means unavailable.
pub(crate) const MAX_EXTENSIONS: usize = 64;
type Extensions = Vec<u64>;

pub(crate) fn split_extensions<'a, 'b>(parts: &'a [&'b str]) -> Result<(Extensions, &'a [&'b str]), RoomError> {
    let Some((field, rest)) = parts.split_last() else { return Ok((vec![], parts)) };
    let Some(text) = field.strip_prefix("ext=") else { return Ok((vec![], parts)) };
    let mut versions = Vec::new();
    if !text.is_empty() {
        for token in text.split(',') {
            if versions.len() == MAX_EXTENSIONS || !token.bytes().all(|b| b.is_ascii_digit()) {
                return Err("INVALID");
            }
            versions.push(token.parse().map_err(|_| "INVALID")?);
        }
    }
    Ok((versions, rest))
}

fn supports_extensions(local: &[u64], required: &[u64], observer: bool) -> bool {
    required.iter().enumerate().all(|(i, &want)| {
        want == 0
            || crate::stage::is_map_theme_slot(i)
            || local.get(i) == Some(&want)
            || (observer && i == crate::stage::EXPLORER_SLOT && !crate::stage::has_explorer(local))
            || (observer && i == crate::stage::PUPPETEER_SLOT && !crate::stage::has_puppeteer(local))
            || (observer && i == crate::stage::TOMB_RAISER_SLOT && !crate::stage::has_tomb_raiser(local))
    })
}

fn allowed_seed(extensions: &[u64], seed: u8) -> bool {
    match seed {
        53 => extensions.get(0).copied().unwrap_or(0) != 0,
        75 => extensions.get(1).copied().unwrap_or(0) != 0,
        76 => extensions.get(2).copied().unwrap_or(0) != 0,
        77 => extensions.get(3).copied().unwrap_or(0) != 0,
        79 => extensions.get(5).copied().unwrap_or(0) != 0,
        78 => extensions.get(4).copied().unwrap_or(0) != 0,
        81 => extensions.get(9).copied().unwrap_or(0) != 0,
        80 => extensions.get(8).copied().unwrap_or(0) != 0,
        _ => seed <= 49,
    }
}

struct Member {
    #[cfg(feature = "online-server")]
    leaderboard_token: Option<String>,
    #[cfg(feature = "online-server")]
    show_qq_avatar: bool,
    #[cfg(feature = "online-server")]
    cloud: cloud_save::MemberBuild,
    extensions: Extensions,
    partner: Option<Box<Member>>,
    observer_origin: Option<usize>,
    // Batches use the match number in the high 32 bits. Pairing retires all earlier matches.
    last_coin_transfer: u64,
    blocked_coin_transfer: Option<u64>,
    pending_coin_credit: Option<(u64, u32)>,
    queued_coin_credit: Option<(u64, u32)>,
    queued_coin_replay: bool,
    watch_capable: bool,
    coop_capable: bool,
    coop_revision: u8,
    coop_departed: bool,
    id: u64,
    key: String,
    identity: String,
    avatar: u8,
    sunflower_trophy: u8,
    avatar_token: Option<String>,
    avatar_rev: u32,
    name: String,
    host: bool,
    connection: Option<u64>,
    last_traffic: Instant,
    disconnected_at: Option<Instant>,
    hosted_resume_until: Option<Instant>,
    kick_vote_cooldown_until: Option<Instant>,
    ready: bool,
    loaded: bool,
    picked: bool,
    prep_ready: bool,
    rush_capsules: Vec<crate::score_mode::RushCapsule>,
    last_rush_seq: u64,
    last_score_kill_seq: u64,
    last_score_hoard_seq: u64,
    seat_output_score: i64,
    pending_wallet_carryover: i32,
    pending_plant_refund_sun: i32,
    transition_ledger: Option<crate::score_mode::ScoreTransitionLedger>,
    stage_recycle_reported: Option<usize>,
    endless_max_batch: u32,
    loadout_preview: Option<String>,
    plant_preview: Option<(u8, Vec<u8>)>,
    augments: Vec<AugmentSlot>,
    earned_augments: Vec<HeldAugment>,
    enemy_hex_ready: bool,
    has_colony_resonance: bool,
    has_absolute_zero: bool,
    has_glacial_epoch: bool,
    ice_casts: BTreeMap<BreachId, IceCast>,
    charm_kill_xps: BTreeMap<BreachId, CharmKillXp>,
    claimed_level: usize,
    plant_picks: u8,
    stage_sun_budget: i32,
    draft_sun_spent: u32,
    plant_reroll_tiers: [u8; 3],
    plant_reroll_seq: u64,
    free_reroll_charges: u8,
    personal_corruptions: Vec<PersonalCorruptionEntry>,
    notice: Option<RoomError>,
    progress: Option<PlayerProgress>,
    element_credits: BTreeMap<(u64, BreachId, Option<u64>), (i8, bool)>,
    results_capable: bool,
}

#[derive(Default, PartialEq, Eq)]
struct AugmentSlot {
    tier: u8,
    source: AugmentSource,
    draft: AugmentDraft,
}

// Serde also accepts legacy two-element sequences in checkpoints.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
struct HeldAugment {
    tier: u8,
    id: String,
    #[serde(default)]
    from_transmutation: bool,
}

impl AugmentSlot {
    fn selected_effective_tier(&self) -> u8 {
        if let Some(idx) = self.draft.selected_slot
            && let Some(slot) = self.draft.slots.get(idx)
            && (1..=3).contains(&slot.effective_tier)
        {
            return slot.effective_tier;
        }
        self.tier
    }

    fn earned(&self) -> impl Iterator<Item = HeldAugment> + '_ {
        let draft = &self.draft;
        let effective_tier = self.selected_effective_tier();
        let ordinary = draft.status == 1 && draft.selected != "transmutation" && draft.rewards.is_empty();
        ordinary.then(|| (effective_tier, draft.selected.clone())).into_iter()
            .chain(draft.rewards.iter().filter(move |_| draft.status == 1).cloned())
            .map(move |(tier, id)| HeldAugment { tier, id, from_transmutation: !ordinary })
    }
}

#[derive(Default, PartialEq, Eq)]
struct AugmentDraft {
    revision: u64,
    refreshes: u64,
    status: u8,
    selected: String,
    selected_slot: Option<usize>,
    candidates: Vec<String>,
    rewards: Vec<(u8, String)>,
    slots: [HexSlotState; 3],
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct IceCast {
    damage_bonus: i32,
    flat_damage: u8,
    aftershock: bool,
    absolute_zero: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct CharmKillXp {
    target_seat: SeatId,
    kind: u32,
    stage_index: usize,
    xp_amount: u32,
    score_points: i64,
}

struct SeatStage {
    modifiers: SeatModifiers,
    waves: Vec<Vec<ZombieSpawn>>,
}

struct RunState {
    wave_seed: u64,
    #[cfg(feature = "online-server")]
    cloud: cloud_save::RunCloud,
    extensions: Extensions,
    stages: Vec<StageConfig>,
    team_pact_stats: Vec<PersonalCorruptionEntry>,
    active_enemy_hexes: Vec<&'static str>,
    enemy_hex_vote: Option<enemy_hex::EnemyHexVote>,
    enemy_hex_tier: Option<usize>,
    #[cfg_attr(not(feature = "online-server"), allow(dead_code))]
    initial_multiplayer: bool,
    weather: crate::weather::Weather,
    mutators: StageMutators,
    results: RunResults,
    stage_index: usize,
    seats: [Option<SeatStage>; 4],
    yeti_spawned: u8,
    yeti_event: Option<YetiEvent>,
    yeti_killed_this_stage: bool,
    stage_participants: usize,
    lightning_seq: u32,
    snow_ticks: u32,
    snow_columns: u16,
    // Frozen at slide time. A departure cancels edges, never splices two boards mid-slide.
    snow_routes: Vec<(SeatId, SeatId)>,
    snow_handoff_elapsed: Duration,
    snow_transfers: BTreeMap<(u32, SeatId, u8), SnowTransfer>,
    lightning_remaining: Duration,
    last_lightning_tick: Option<Instant>,
    pending_yeti_hexes: u8,
    pending_lightning_hex: Option<u8>,
    sunflower_survivors: u8,
    pending_sunflower_tier: Option<u8>,
    boss: Option<crate::boss_zomboss::BossState>,
    last_boss_tick: Option<Instant>,
    puppeteer: Option<crate::boss_puppeteer::PuppeteerState>,
    score_plans: Vec<crate::score_mode::ScoreStagePlan>,
    initial_seat_count: usize,
    team_public_score: i64,
    departed_seat_score_sum: i64,
    endless_seed: u64,
    endless_remaining_ms: u64,
    last_score_tick: Option<Instant>,
    #[cfg(feature = "online-server")]
    stats_match_id: Option<uuid::Uuid>,
    score_terminal_finalized: bool,
}

impl RunState {
    // Select the land-only score budget table without changing the published mutator.
    fn score_spawn_table(&self) -> Option<&str> {
        if self.weather.snow() && matches!(self.current_stage().map, StageMap::Pool | StageMap::Fog) {
            Some("frozen_pool")
        } else {
            self.mutators.active_mutator_id()
        }
    }

    fn current_stage(&self) -> StageConfig {
        self.stages[self.stage_index]
            .resolve_effective(self.mutators.active_mutator_id(), self.boss.is_some())
    }
}

// A detached balance owns no seat, connection, run state or admission privileges.
// Only a lobby timeout keeps enough profile data for a key-only RESUME to try JOIN.
#[derive(Clone)]
struct LobbyProfile {
    identity: String,
    name: String,
    avatar: u8,
    sunflower_trophy: u8,
}

#[derive(Default)]
struct DetachedCredits {
    credits: Vec<(u64, u32)>,
    lobby: Option<LobbyProfile>,
    // Historical terminal cause for a receipt-only RESUME, never an admission ban.
    receipt_reason: Option<RoomError>,
}

type CoinLedger = BTreeMap<String, DetachedCredits>;

fn preserve_unconfirmed_coin_credits(ledger: &mut CoinLedger, member: &mut Member) {
    if member.pending_coin_credit.is_some() || member.queued_coin_credit.is_some() {
        let debt = ledger.entry(member.key.clone()).or_default();
        for credit in [member.pending_coin_credit.take(), member.queued_coin_credit.take()].into_iter().flatten() {
            if !debt.credits.contains(&credit) {
                debt.credits.push(credit);
            }
        }
        // A member and a detached balance never own different batches concurrently.
        debug_assert!(debt.credits.len() <= 2);
        if member.hosted_resume_until.is_some() && !member.coop_departed {
            debt.lobby = Some(LobbyProfile {
                identity: member.identity.clone(),
                name: member.name.clone(),
                avatar: member.avatar,
                sunflower_trophy: member.sunflower_trophy,
            });
        }
    }
    if let Some(partner) = member.partner.as_deref_mut() {
        preserve_unconfirmed_coin_credits(ledger, partner);
    }
}

impl Member {
    fn pair_with(&mut self, mut partner: Member, match_id: u64) {
        partner.ready = false;
        self.ready = false;
        self.last_coin_transfer = (match_id << 32) | u64::from(u32::MAX);
        self.blocked_coin_transfer = None;
        self.partner = Some(Box::new(partner));
    }

    fn queue_coin_credit(&mut self, batch: u64, amount: u32) -> bool {
        // A lost terminal ACK may mean BOTH archived batches were already saved.
        // Keep the second immutable too until SYNC advances it to pending.
        if self.queued_coin_replay && self.queued_coin_credit.is_some() {
            return false;
        }
        self.queued_coin_replay = false;
        // Never change a batch that the recipient may already have saved.
        if self.pending_coin_credit.is_none() {
            self.pending_coin_credit = Some((batch, amount));
        } else {
            let queued = self.queued_coin_credit.map_or(0, |(_, value)| value);
            self.queued_coin_credit = Some((batch, (queued + amount).min(99999)));
        }
        true
    }

    fn online(&self) -> bool {
        self.connection.is_some()
    }

    fn expired(&self, now: Instant, reservation: Duration) -> bool {
        self.disconnected_at
            .is_some_and(|since| now >= since + reservation)
    }
}

#[derive(Clone, Copy)]
pub struct MemberProfile<'a> {
    pub extensions: &'a [u64],
    pub key: &'a str,
    pub identity: &'a str,
    pub avatar: &'a str,
    pub name_hex: &'a str,
    pub sunflower_trophy: u8,
}

pub enum RoomAdmission<'a> {
    Host(MemberProfile<'a>),
    Join {
        profile: MemberProfile<'a>,
        password_hex: &'a str,
    },
    Watch { profile: MemberProfile<'a>, password_hex: &'a str },
    Resume {
        extensions: &'a [u64],
        key: &'a str,
    },
}

#[cfg(feature = "online-server")]
#[derive(serde::Serialize)]
pub(crate) struct HostedListing {
    room_id: String,
    name_hex: String,
    host_name_hex: String,
    started: bool,
    capacity: usize,
    occupied: usize,
    resumed: bool,
    difficulty: u8,
    locked: bool,
    allow_spectate: bool,
    game_mode: u8,
}

pub(super) struct KickVote {
    pub(super) seq: u64,
    pub(super) target_seat: SeatId,
    pub(super) target_id: u64,
    pub(super) deadline: Instant,
    pub(super) votes: BTreeMap<u64, bool>,
}

pub struct RoomState {
    #[cfg(feature = "online-server")]
    pub(crate) speedrun: speedrun::Tracker,
    #[cfg(feature = "online-server")]
    pub(crate) cloud: cloud_save::RoomCloud,
    chat_history: std::collections::VecDeque<chat::ChatMessage>,
    chat: chat::Channel,
    pub game_config: std::sync::Arc<crate::game_config::GameConfig>,
    id: String,
    host_deadline: Instant,
    settings: RoomSettings,
    members: Vec<Option<Member>>,
    observers: [Option<Member>; observers::OBSERVER_SEATS],
    phase: Phase,
    combat: Option<Room>,
    #[cfg(feature = "online-server")]
    pub(crate) stats_tx: Option<crate::stats::Sender>,
    #[cfg(feature = "online-server")]
    stats: Option<Box<crate::stats::MatchStatsEvent>>,
    run: Option<RunState>,
    stage_mutator_registry: Vec<StageMutatorEntry>,
    lightning_night: LightningNightSettings,
    match_id: u64,
    ice_cast_receipts: BTreeMap<BreachId, IceCast>,
    charm_kill_xp_receipts: BTreeMap<BreachId, CharmKillXp>,
    augment_tiers: [u8; 6],
    used_mower_rows: u8,
    mowing_seats: [Option<SeatId>; 7],
    last_load_timeout: Option<u64>,
    swaps: Vec<(SeatId, SeatId)>,
    coop_invites: BTreeMap<u64, u64>,
    pub(crate) coop_hub: coop::Hub,
    pub(crate) coop_enabled: bool,
    kicked_identities: BTreeSet<String>,
    kicked_keys: BTreeMap<String, Option<Instant>>,
    kicked_connections: BTreeSet<u64>,
    pub(crate) spectate_disabled_connections: BTreeSet<u64>,
    pub(crate) revoked_connections: BTreeMap<u64, RoomError>,
    // The resume key owns the debt. A connection only authorizes its receipt.
    evicted_coin_credits: CoinLedger,
    coin_claims: BTreeMap<u64, String>,
    vote_kicked_keys: BTreeSet<String>,
    vote_kicked_identities: BTreeSet<String>,
    coop_host_kicked_keys: BTreeSet<String>,
    kick_vote_seq: u64,
    kick_vote: Option<KickVote>,
    all_offline_since: Option<Instant>,
    sync_cache: BTreeMap<u64, v4::SyncCacheEntry>,
}

fn generate_waves_for_seats(
    run: &mut RunState,
    config: &GameConfig,
    difficulty: Difficulty,
    game_mode: GameMode,
    active_seats: &[SeatId],
    late_steel: bool,
) {
    let mut stage_cfg = run.current_stage();
    let progress = stage_progress(&run.stages, run.stage_index);
    let stage_key = (run.stage_index + 1).to_string();
    let giant_toss_arena = run.mutators.active_mutator_id() == Some(crate::stage::GIANT_TOSS_ARENA);
    let full_pool = run.mutators.active_mutator_id() == Some(FULL_POOL);
    let column_mode = run.mutators.active_mutator_id() == Some(COLUMN_LIKE_YOU_SEE_EM);
    if full_pool {
        stage_cfg.map = StageMap::Pool;
    }
    if column_mode {
        stage_cfg.map = StageMap::Roof;
    }
    let lightning_night = run.mutators.active_mutator_id() == Some(LIGHTNING_NIGHT);
    let is_boss_stage = game_mode != GameMode::Score
        && run.stage_index + 1 == run.stages.len()
        && config.boolean(&["boss_zomboss", "enabled"], true);
    let wave_seed = run.wave_seed;
    let score_cfg = crate::score_mode::ScoreModeConfig::from_game_config(config);
    run.seats = std::array::from_fn(|_| None);
    for (distance, &seat) in active_seats.iter().rev().enumerate() {
        let modifiers = if game_mode == GameMode::Score {
            SeatModifiers {
                budget_mult: 1.0,
                elite_weight_mult: 1.0,
                bonus_sun: 0,
                seed_cd_reduction: 0.0,
            }
        } else {
            config.seat_modifiers(distance)
        };
        if game_mode == GameMode::Score {
            let seat_salt = (seat as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15);
            let waves = crate::score_mode::generate_score_stage_waves(
                run.stage_index,
                stage_cfg.map,
                stage_cfg.map_theme,
                run.score_spawn_table(),
                &run.extensions,
                wave_seed,
                seat_salt,
                &score_cfg,
                config,
            );
            run.seats[seat - 1] = Some(SeatStage { modifiers, waves });
            continue;
        }
        let mut wave_rng = StdRng::seed_from_u64(wave_seed);
        let mut waves = if is_boss_stage {
            Vec::new()
        } else if column_mode {
            generate_column_waves(&mut wave_rng, config, modifiers)
        } else if run.mutators.active_mutator_id() == Some(crate::stage::WATERWAY_TRACKS) {
            crate::stage::generate_waterway_tracks_waves(
                &stage_cfg,
                difficulty,
                progress,
                &mut wave_rng,
                config,
                modifiers,
            )
        } else {
            generate_room_waves(
                &stage_cfg,
                &stage_key,
                &run.extensions,
                difficulty,
                progress,
                giant_toss_arena,
                full_pool,
                run.weather.snow(),
                lightning_night,
                &mut wave_rng,
                config,
                modifiers,
            )
        };
        if run.active_enemy_hexes.contains(&"steel_reinforcement") && !late_steel {
            crate::stage::reinforce_stage_waves(&mut waves, &mut wave_rng);
        }
        if run.weather.snow() && matches!(stage_cfg.map, StageMap::Pool | StageMap::Fog) {
            use crate::stage::{ZOMBIE_DUCKY_TUBE, ZOMBIE_SNORKEL, ZOMBIE_DOLPHIN_RIDER, ZOMBIE_NORMAL};
            for spawn in waves.iter_mut().flatten() {
                if matches!(spawn.kind, ZOMBIE_DUCKY_TUBE | ZOMBIE_SNORKEL | ZOMBIE_DOLPHIN_RIDER) {
                    spawn.kind = ZOMBIE_NORMAL;
                }
            }
        } else if full_pool {
            crate::stage::enforce_full_pool_waves(&mut waves);
        }
        crate::stage::limit_wave_payloads(&mut waves);
        run.seats[seat - 1] = Some(SeatStage { modifiers, waves });
    }
    if late_steel {
        reinforce_vote(run);
    }
}
fn reinforce_vote(run: &mut RunState) {
    // Separate stream: preserve the post-vote order after pool enforcement and payload limiting.
    let mut rng = StdRng::seed_from_u64(run.wave_seed ^ 0x0053_5445_454c);
    for stage in run.seats.iter_mut().flatten() {
        crate::stage::reinforce_stage_waves(&mut stage.waves, &mut rng);
        crate::stage::limit_wave_payloads(&mut stage.waves);
    }
}

fn snow_interval(config: &GameConfig, difficulty: Difficulty) -> Duration {
    let (min_default, max_default) = match difficulty {
        Difficulty::Fast => (70, 75), Difficulty::Normal => (67, 72),
        Difficulty::Hard => (63, 68), Difficulty::Extreme => (60, 65),
    };
    let key = difficulty.config_key();
    let min = config.int(&["stage_mutators", SNOW_SKATING, "intervals", key, "minSeconds"], min_default, 31, 600);
    let max = config.int(&["stage_mutators", SNOW_SKATING, "intervals", key, "maxSeconds"], max_default, min, 600);
    Duration::from_secs(rand::random_range(min..=max) as u64)
}

fn snow_slide_columns(config: &GameConfig) -> u16 {
    let count = config.int(&["stage_mutators", SNOW_SKATING, "slideColumns"], 3, 3, 3) as u32;
    let mut mask = 0u16;
    while mask.count_ones() < count {
        mask |= 1 << rand::random_range(0..9);
    }
    mask
}

struct SnowTransfer {
    target: SeatId,
    stack: String,
    acknowledged: bool,
}

struct LightningNightSettings {
    max_per_run: u32,
    min_interval_ms: u32,
    max_interval_ms: u32,
    flash_ms: u32,
    local_flash_ms: u32,
    reward_tier: Option<u8>,
}

impl LightningNightSettings {
    fn from_config(config: &GameConfig) -> Self {
        let int = |key, default, min, max| config.int(&["stage_mutators", LIGHTNING_NIGHT, key], default, min, max);
        let min_interval_ms = int("minIntervalMs", 8_000, 1_000, 120_000);
        let max_interval_ms = int("maxIntervalMs", 12_000, min_interval_ms, 120_000);
        Self {
            max_per_run: int("maxPerRun", 1, 0, 1) as u32,
            min_interval_ms: min_interval_ms as u32,
            max_interval_ms: max_interval_ms as u32,
            flash_ms: int("flashMs", 3_000, 10, 10_000) as u32,
            local_flash_ms: int("localFlashMs", 500, 10, 10_000) as u32,
            reward_tier: config.boolean(&["stage_mutators", LIGHTNING_NIGHT, "rewardEnabled"], true)
                .then(|| int("rewardTier", 3, 1, 3) as u8),
        }
    }

    fn next_interval(&self) -> Duration {
        Duration::from_millis(u64::from(rand::random_range(self.min_interval_ms..=self.max_interval_ms)))
    }
}

impl RoomState {
    fn preview_peers(&self, seat: usize, hex_cfg: &HexCorruptionConfig) -> Vec<crate::hex_corruption::Effective> {
        self.members.iter().enumerate().filter_map(|(idx,m)|{
            let m=m.as_ref()?;
            if idx+1==seat || !m.online(){return None}
            let mut e=hex_cfg.resolve(&m.personal_corruptions);
            let space=(self.projected_opening_sun(idx+1)-hex_cfg.min_opening_sun).max(0);
            e.stats[5]=e.stats[5].max(hex_cfg.caps[5]-space);
            Some(e)
        }).collect()
    }

    fn corruption_config(&self)->HexCorruptionConfig {
        let mut cfg=HexCorruptionConfig::from_game_config(&self.game_config);
        if let Some(run)=&self.run {
            cfg.team=run.team_pact_stats.clone();
            cfg.votes=run.active_enemy_hexes.clone();
        }
        cfg
    }

    pub fn new(id: String, settings: RoomSettings, now: Instant) -> Self {
        Self::with_game_config(id, settings, now, crate::game_config::GameConfig::empty())
    }

    pub fn with_game_config(id: String, settings: RoomSettings, now: Instant, game_config: std::sync::Arc<crate::game_config::GameConfig>) -> Self {
        let members = std::iter::repeat_with(|| None)
            .take(settings.capacity)
            .collect();
        let mut room = Self {
            #[cfg(feature = "online-server")]
            cloud: Default::default(),
            chat_history: Default::default(),
            chat: Default::default(),
            id,
            lightning_night: LightningNightSettings::from_config(&game_config),
            game_config,
            host_deadline: now + WAITING_RESERVATION,
            settings,
            members,
            observers: std::array::from_fn(|_| None),
            phase: Phase::Waiting,
            combat: None,
            #[cfg(feature = "online-server")]
            stats_tx: None,
            #[cfg(feature = "online-server")]
            stats: None,
            #[cfg(feature = "online-server")]
            speedrun: Default::default(),
            run: None,
            stage_mutator_registry: vec![StageMutatorEntry {
                id: "portal".into(),
                base_weight: 100.0,
                min_stage: 1,
                max_stage: 100,
                enabled: true,
            }, StageMutatorEntry {
                id: PROTECT_SUNFLOWER.into(),
                base_weight: 100.0,
                min_stage: 1,
                max_stage: 100,
                enabled: true,
            }, StageMutatorEntry {
                id: "random_projectiles".into(),
                base_weight: 100.0,
                min_stage: 1,
                max_stage: 100,
                enabled: true,
            }, StageMutatorEntry {
                id: "vase_drop".into(),
                base_weight: 100.0,
                min_stage: 1,
                max_stage: 100,
                enabled: true,
            }, StageMutatorEntry {
                id: crate::stage::GIANT_TOSS_ARENA.into(),
                base_weight: 100.0,
                min_stage: crate::stage_mutator::GIANT_TOSS_ARENA_MIN_STAGE,
                max_stage: 11,
                enabled: true,
            }, StageMutatorEntry {
                id: crate::stage::WATERWAY_TRACKS.into(),
                base_weight: 100.0,
                min_stage: 1,
                max_stage: 100,
                enabled: true,
            }, StageMutatorEntry {
                id: FULL_POOL.into(),
                base_weight: 100.0,
                min_stage: 1,
                max_stage: 100,
                enabled: true,
            }, StageMutatorEntry {
                id: LIGHTNING_NIGHT.into(),
                base_weight: 100.0,
                min_stage: 1,
                max_stage: 100,
                enabled: true,
            }, StageMutatorEntry {
                id: "blind_box".into(),
                base_weight: 100.0,
                min_stage: 1,
                max_stage: 100,
                enabled: true,
            }, StageMutatorEntry {
                id: COLUMN_LIKE_YOU_SEE_EM.into(),
                base_weight: 100.0,
                min_stage: crate::stage_mutator::COLUMN_LIKE_YOU_SEE_EM_MIN_STAGE,
                max_stage: 100,
                enabled: true,
            }],
            match_id: 0,
            ice_cast_receipts: BTreeMap::new(),
            charm_kill_xp_receipts: BTreeMap::new(),
            augment_tiers: [0; 6],
            used_mower_rows: 0,
            mowing_seats: [None; 7],
            last_load_timeout: None,
            swaps: Vec::new(),
            coop_invites: BTreeMap::new(),
            coop_hub: coop::Hub::default(),
            coop_enabled: true,
            kicked_identities: BTreeSet::new(),
            kicked_keys: BTreeMap::new(),
            kicked_connections: BTreeSet::new(),
            spectate_disabled_connections: BTreeSet::new(),
            revoked_connections: BTreeMap::new(),
            evicted_coin_credits: BTreeMap::new(),
            coin_claims: BTreeMap::new(),
            vote_kicked_keys: BTreeSet::new(),
            vote_kicked_identities: BTreeSet::new(),
            coop_host_kicked_keys: BTreeSet::new(),
            kick_vote_seq: 0,
            kick_vote: None,
            all_offline_since: None,
            sync_cache: BTreeMap::new(),
        };
        for entry in &mut room.stage_mutator_registry {
            entry.enabled = room.game_config.boolean(&["stage_mutators", &entry.id, "enabled"], entry.enabled);
            entry.base_weight = room.game_config.float(&["stage_mutators", &entry.id, "weight"], entry.base_weight, 0.0, 1_000_000.0);
            entry.min_stage = room.game_config.int(&["stage_mutators", &entry.id, "minStage"], entry.min_stage as i32, 1, 100) as u32;
            entry.max_stage = room.game_config.int(&["stage_mutators", &entry.id, "maxStage"], entry.max_stage as i32, 1, 100) as u32;
        }
        room
    }

    pub fn set_stage_mutator_registry(
        &mut self,
        entries: Vec<StageMutatorEntry>,
    ) -> Result<(), RoomError> {
        if self.phase != Phase::Waiting {
            return Err("STATE");
        }
        let mut ids = BTreeSet::new();
        if entries.iter().any(|entry| {
            !valid_id(&entry.id)
                || !entry.base_weight.is_finite()
                || entry.base_weight <= 0.0
                || !ids.insert(&entry.id)
        }) {
            return Err("MUTATOR");
        }
        self.stage_mutator_registry = entries;
        Ok(())
    }

    /// Attach a participant after the transport has authorized the requested operation.
    pub fn admit(
        &mut self,
        connection: u64,
        admission: RoomAdmission<'_>,
        now: Instant,
    ) -> Result<(), RoomError> {
        self.tick(now);
        self.ensure_open()?;
        let (extensions, key) = match &admission {
            RoomAdmission::Host(p) | RoomAdmission::Join { profile: p, .. }
            | RoomAdmission::Watch { profile: p, .. } => (p.extensions, p.key),
            RoomAdmission::Resume { extensions, key } => (*extensions, *key),
        };
        if extensions.len() > MAX_EXTENSIONS { return Err("INVALID"); }
        let detached = self.evicted_coin_credits.get(key);
        // A key-only resume after a lobby timeout can take a NEW ordinary seat.
        // Never recreate the old host/partner role or skip a ban or a capacity check.
        let lobby = detached.and_then(|d| d.lobby.clone());
        let avatar;
        let password;
        let admission = if matches!(admission, RoomAdmission::Resume { .. })
            && self.phase == Phase::Waiting
            && let Some(ref p) = lobby
        {
            avatar = p.avatar.to_string();
            password = self.settings.password.clone();
            RoomAdmission::Join {
                profile: MemberProfile {
                    key, identity: &p.identity, name_hex: &p.name, avatar: &avatar,
                    extensions, sunflower_trophy: p.sunflower_trophy,
                },
                password_hex: &password,
            }
        } else {
            admission
        };
        let has_debt = detached.is_some();
        let result = if has_debt && self.coop_host_kicked_keys.contains(key) {
            Err("COOP_HOST_KICKED")
        } else if has_debt && matches!(admission, RoomAdmission::Resume { .. })
            && let Some(reason) = detached.and_then(|debt| debt.receipt_reason)
        {
            Err(reason)
        } else if has_debt && self.phase != Phase::Waiting {
            // Settle before checking extensions for the next run.
            Err("STARTED")
        } else {
            self.try_admission(connection, admission, extensions, now)
        };
        if let Err(error) = result {
            if has_debt {
                // This connection can only deliver a receipt. It is never a seat or a ban.
                self.coin_claims.insert(connection, key.to_owned());
                self.revoked_connections.insert(connection, error);
            }
            return Err(error);
        }
        self.sync_cache.remove(&connection);
        let member = if let Some(seat) = self.connection_seat(connection) {
            self.members[seat - 1].as_mut()
        } else if let Some(seat) = self.partner_connection_seat(connection) {
            self.members[seat - 1].as_mut().and_then(|m| m.partner.as_deref_mut())
        } else if let Some(index) = self.observer_connection(connection) {
            self.observers[index].as_mut()
        } else {
            None
        }.expect("successful admission has a member");
        member.extensions = extensions.to_vec();
        if let Some(debt) = self.evicted_coin_credits.remove(&member.key) {
            // Transfer ownership, not an acknowledgement. Every later removal re-archives
            // the unsaved suffix. Invalidate any outstanding receipt-only connections.
            self.coin_claims.retain(|_, owner| owner != &member.key);
            debug_assert!(member.pending_coin_credit.is_none() && member.queued_coin_credit.is_none());
            let mut credits = debt.credits.into_iter();
            member.pending_coin_credit = credits.next();
            member.queued_coin_credit = credits.next();
            member.queued_coin_replay = member.queued_coin_credit.is_some();
        }
        self.update_coop(now);
        Ok(())
    }

    fn try_admission(
        &mut self, connection: u64, admission: RoomAdmission<'_>, extensions: &[u64], now: Instant,
    ) -> Result<(), RoomError> {
        // WATCH may reconnect a former observer who is now a playing partner.
        let observer = match &admission {
            RoomAdmission::Watch { profile, .. } => self.partner_matching(|m| m.key == profile.key).is_none(),
            RoomAdmission::Resume { key, .. } => self.observer_matching(|m| m.key == *key).is_some(),
            RoomAdmission::Join { profile, .. } => self.observer_matching(|m| m.key == profile.key).is_some(),
            RoomAdmission::Host(_) => false,
        };
        if self.run.as_ref().is_some_and(|run| !supports_extensions(extensions, &run.extensions, observer)) {
            return Err("EXTENSIONS");
        }
        self.attach_member(connection, admission, now)
    }

    fn ensure_open(&self) -> Result<(), RoomError> {
        if self.phase == Phase::Closed {
            Err("CLOSED")
        } else {
            Ok(())
        }
    }

    fn attach_member(
        &mut self,
        connection: u64,
        admission: RoomAdmission<'_>,
        now: Instant,
    ) -> Result<(), RoomError> {
        match admission {
            RoomAdmission::Host(profile) => {
                if let Some(seat) = self.host_seat() {
                    let member = self.member(seat);
                    if member.key != profile.key || member.identity != profile.identity {
                        return Err("HOST_BUSY");
                    }
                    self.reattach(seat, connection, now);
                    return Ok(());
                }
                let host = prepare_member(profile, true, connection, now)?;
                #[cfg(feature = "online-server")]
                let index = self.cloud.preferred(&host, &self.members).unwrap_or(0);
                #[cfg(not(feature = "online-server"))]
                let index = 0;
                self.members[index] = Some(host);
            }
            RoomAdmission::Join {
                profile,
                password_hex,
            } => {
                let MemberProfile { key, identity, .. } = profile;
                if self.vote_kicked_identities.contains(identity) || self.vote_kicked_keys.contains(key) {
                    return Err("VOTE_KICKED");
                }
                if self.kicked_identities.contains(identity) || self.kicked_keys.contains_key(key) {
                    return Err("KICKED");
                }
                if let Some(seat) = self.seat_matching(|member| {
                    !member.host && member.key == key && member.identity == identity
                }) {
                    self.reattach(seat, connection, now);
                    return Ok(());
                }
                if let Some(seat) = self.partner_matching(|partner| partner.key == key && partner.identity == identity) {
                    self.reattach_partner(seat, connection, now);
                    return Ok(());
                }
                if let Some(index) = self.observer_matching(|member| member.key == key && member.identity == identity) {
                    self.reattach_observer(index, connection, now);
                    return Ok(());
                }
                if self.phase != Phase::Waiting {
                    return Err("STARTED");
                }
                if self.host_seat().is_none() {
                    return Err("NOT_FOUND");
                }
                if password_hex != self.settings.password {
                    return Err("PASSWORD");
                }
                if self
                    .members
                    .iter()
                    .flatten().chain(self.observers.iter().flatten())
                    .any(|member| member.key == key || member.identity == identity
                        || member.partner.as_ref().is_some_and(|p| p.key == key || p.identity == identity))
                {
                    return Err("SESSION");
                }
                #[cfg(feature = "online-server")]
                if self.cloud.pending_resume.is_some() {
                    let player = prepare_member(profile, false, connection, now)?;
                    if self.seat_saved_join(player) {
                        return Ok(());
                    }
                    if !self.settings.allow_spectate {
                        return Err("FULL");
                    }
                    return self.admit_observer(connection, profile, password_hex, now);
                }
                let vacant = self
                    .members
                    .iter_mut()
                    .find(|slot| slot.is_none())
                    .ok_or("FULL")?;
                *vacant = Some(prepare_member(profile, false, connection, now)?);
            }
            RoomAdmission::Watch { profile, password_hex } => self.admit_observer(connection, profile, password_hex, now)?,
            RoomAdmission::Resume { key, .. } => {
                if self.vote_kicked_keys.contains(key) {
                    return Err("VOTE_KICKED");
                }
                if self.coop_host_kicked_keys.contains(key) {
                    return Err("COOP_HOST_KICKED");
                }
                if self.kicked_keys.contains_key(key) {
                    return Err("KICKED");
                }
                if let Some(seat) = self.seat_matching(|member| member.key == key) {
                    self.reattach(seat, connection, now);
                } else if let Some(seat) = self.partner_matching(|partner| partner.key == key) {
                    self.reattach_partner(seat, connection, now);
                } else if let Some(index) = self.observer_matching(|member| member.key == key) {
                    self.reattach_observer(index, connection, now);
                } else {
                    return Err("SESSION");
                }
            }
        }
        Ok(())
    }

    fn reattach(&mut self, seat: SeatId, connection: u64, now: Instant) {
        let member = self.member_mut(seat);
        member.connection = Some(connection);
        member.coop_capable = false;
        member.last_traffic = now;
        member.disconnected_at = None;
        member.hosted_resume_until = None;
        member.kick_vote_cooldown_until = None;
        let name = member.name.clone();
        if self.kick_vote.as_ref().is_some_and(|v| v.target_seat == seat) {
            self.kick_vote = None;
            #[cfg(feature = "online-server")]
            if self.settings.port.is_none() {
                eprintln!(
                    "pvz-relay-server room kick_vote room={} target_seat={seat} outcome=cancelled",
                    self.id
                );
            }
            self.announce_system(format!("kick_vote_cancel:{seat}:{name}"));
        }
        self.all_offline_since = None;
        if let Phase::Loading { last_tick, .. } = &mut self.phase {
            *last_tick = now;
        }
        if let Some(combat) = &mut self.combat {
            combat
                .set_match_online(seat, true)
                .expect("reserved match seat");
        }
        self.begin_pending_battle(now);
        if self.settings.port.is_none() {
            if let Some(current_host) = self.host_seat() {
                if !self.member(current_host).online() && current_host != seat {
                    self.member_mut(current_host).host = false;
                    self.member_mut(seat).host = true;
                }
            } else {
                self.promote_host();
            }
        }
    }

    fn try_command(
        &mut self,
        connection: u64,
        command: RoomCommand<'_>,
        now: Instant,
    ) -> Result<String, RoomError> {
        if let Some(reason) = self.revocation_reason(connection) {
            return Err(reason);
        }
        if self.phase == Phase::Closed {
            return command.closed_reply().map(str::to_owned).ok_or("CLOSED");
        }
        let Some(seat) = self.connection_seat(connection) else {
            return if matches!(command, RoomCommand::Leave) {
                Ok("LEFT\n".into())
            } else {
                Err("SESSION")
            };
        };
        self.member_mut(seat).last_traffic = now;
        let member = self.member(seat);
        if member.partner.is_some() && !member.coop_capable
            && !matches!(command, RoomCommand::Ping | RoomCommand::Close | RoomCommand::Leave)
        {
            return Err("VERSION");
        }
        let host = member.host;
        let extensions = self.run.as_ref().map_or(&[][..], |run| run.extensions.as_slice());
        match command {
            #[cfg(feature = "online-server")]
            RoomCommand::LoadoutReady {
                run_id,
                stage_index,
                owned_seeds,
                transmutation_used,
                base_seed_slots,
                bonus_slot_index,
            } => {
                let run = self.run.as_ref();
                eprintln!(
                    "[cloud] LOADOUT_READY seat={seat} stage={stage_index} expected={:?} run_match={} choosing={} bound={} seeds={} used={transmutation_used} base={base_seed_slots} bonus={bonus_slot_index}",
                    run.map(|r| r.stage_index), run.is_some_and(|r| r.cloud.run_id == run_id),
                    self.phase == Phase::Choosing, self.cloud.binding.is_some(), owned_seeds.len()
                );
                let result = self.confirm_loadout(
                    seat,
                    run_id,
                    stage_index,
                    cloud_save::Loadout {
                        owned_seeds,
                        transmutation_used,
                        base_seed_slots,
                        bonus_slot_index,
                    },
                );
                eprintln!("[cloud] LOADOUT_READY seat={seat} stage={stage_index} result={result:?}");
                result?;
            }
            #[cfg(feature = "online-server")]
            RoomCommand::CloudSaveRetry => self.retry_cloud(host)?,
            RoomCommand::Ping => return Ok("PONG\n".into()),
            RoomCommand::Sync(results, defeat_scene) => {
                if let Some(notice) = self.member_mut(seat).notice.take() {
                    return Err(notice);
                }
                if results {
                    self.enable_results_for(seat);
                }
                return Ok(self.sync(seat, connection, results, defeat_scene, now));
            }
            RoomCommand::AckElementCredit(match_id, from, sequence, child) => {
                let match_id = match_id.parse().map_err(|_| "INVALID")?;
                let id = BreachId {
                    seat: from.parse().map_err(|_| "INVALID")?,
                    sequence: sequence.parse().map_err(|_| "INVALID")?,
                };
                let child = child.map(str::parse).transpose().map_err(|_| "INVALID")?;
                self.member_mut(seat).element_credits.remove(&(match_id, id, child));
            }
            RoomCommand::Close => {
                if self.settings.port.is_none() {
                    return Err("COMMAND");
                }
                require_host(host)?;
                self.phase = Phase::Closed;
                return Ok("CLOSED\n".into());
            }
            RoomCommand::Leave => {
                if host && self.settings.port.is_some() {
                    return Err("COMMAND");
                }
                self.leave(seat, now);
                if host {
                    self.promote_host();
                }
                return Ok("LEFT\n".into());
            }
            RoomCommand::Avatar(avatar) => {
                self.member_mut(seat).avatar = parse_avatar(avatar)?;
            }
            RoomCommand::Ready(ready) => {
                self.require_waiting()?;
                if ready && self.swap_for(seat).is_some_and(|(from, _)| from == seat) {
                    self.clear_swap_for(seat);
                }
                self.member_mut(seat).ready = ready;
            }
            RoomCommand::Move(target) => {
                self.require_waiting()?;
                self.require_movable(seat)?;
                let target = self.parse_seat(target)?;
                if !self.valid_saved_seat(target - 1) || self.members[target - 1].is_some() {
                    return Err("SEAT");
                }
                self.clear_swap_for(seat);
                self.members.swap(seat - 1, target - 1);
            }
            RoomCommand::Swap(target, member_id) => {
                self.require_waiting()?;
                self.require_movable(seat)?;
                let target = self.parse_target(target, member_id)?;
                if seat == target
                    || !self.members[target - 1]
                        .as_ref()
                        .is_some_and(Member::online)
                {
                    return Err("SEAT");
                }
                let request = (seat, target);
                if !self.swaps.contains(&request) {
                    if self.swap_for(seat).is_some() || self.swap_for(target).is_some() {
                        return Err("SWAP");
                    }
                    self.swaps.push(request);
                }
            }
            RoomCommand::SwapReply(accept, requester_id) => {
                self.require_waiting()?;
                let (from, to) = self
                    .swap_for(seat)
                    .filter(|&(_, to)| to == seat)
                    .ok_or("SWAP")?;
                if requester_id.parse::<u64>() != Ok(self.member(from).id) {
                    return Err("SWAP");
                }
                self.clear_swap_for(seat);
                if accept {
                    self.members.swap(from - 1, to - 1);
                }
            }
            RoomCommand::SwapCancel => {
                self.require_waiting()?;
                self.swap_for(seat)
                    .filter(|&(from, _)| from == seat)
                    .ok_or("SWAP")?;
                self.clear_swap_for(seat);
            }
            RoomCommand::Configure(settings) => {
                self.require_waiting()?;
                require_host(host)?;
                self.configure(if self.settings.port.is_some() {
                    RoomSettings::parse_with_default_mode(settings, self.settings.game_mode)?
                } else {
                    RoomSettings::parse_hosted_with_default_mode(settings, self.settings.game_mode)?
                })?;
            }
            RoomCommand::Kick(target, member_id) => {
                self.require_waiting()?;
                require_host(host)?;
                let target = self.parse_target(target, member_id)?;
                if seat == target {
                    return Err("SEAT");
                }
                let mut kicked = self.members[target - 1].take().ok_or("SEAT")?;
                preserve_unconfirmed_coin_credits(&mut self.evicted_coin_credits, &mut kicked);
                let partner = kicked.partner.take().map(|member| *member);
                let expires = self.settings.port.is_none().then(|| now + MATCH_RESERVATION);
                for member in std::iter::once(kicked).chain(partner) {
                    self.kicked_identities.insert(member.identity);
                    self.kicked_keys.insert(member.key, expires);
                    self.kicked_connections.extend(member.connection);
                }
                self.clear_swap_for(target);
            }
            RoomCommand::KickVoteCast(seq, choice) => {
                let seq = seq.parse::<u64>().map_err(|_| "INVALID")?;
                let approve = match choice {
                    "yes" => true,
                    "no" => false,
                    _ => return Err("INVALID"),
                };
                if let Some(vote) = &mut self.kick_vote
                    && vote.seq == seq
                {
                    if seat == vote.target_seat {
                        return Err("INVALID");
                    }
                    let voter_id = self.member(seat).id;
                    if let Some(vote) = &mut self.kick_vote {
                        vote.votes.insert(voter_id, approve);
                    }
                    self.settle_kick_vote(now);
                    self.tick_kick_vote(now);
                }
            }
            RoomCommand::Start => {
                self.require_waiting()?;
                require_host(host)?;
                #[cfg(feature = "online-server")]
                if self.cloud.pending_resume.is_some() {
                    self.start_resumed_run(now)?;
                    return Ok("OK\n".into());
                }
                self.start(now)?;
            }
            RoomCommand::Load(id) => {
                if let Some(expired) = self.last_load_timeout
                    && id.parse() == Ok(expired)
                {
                    self.member_mut(seat).notice = None;
                    return Err("LOAD_TIMEOUT");
                }
                self.require_match(id)?;
                if !matches!(self.phase, Phase::Loading { .. }) && !self.member(seat).loaded {
                    return Err("STARTED");
                }
                self.member_mut(seat).loaded = true;
                if matches!(self.phase, Phase::Loading { .. })
                    && self.members.iter().flatten().all(|member| member.loaded)
                {
                    self.phase = Phase::Choosing;
                }
            }
            RoomCommand::Pick(id) => {
                self.require_match(id)?;
                if self.phase != Phase::Choosing && !self.member(seat).picked {
                    return Err("STARTED");
                }
                if self.enemy_hex_blocks_pick() || self.member(seat).augments.iter().any(|slot| slot.draft.status == 0) {
                    return Err("READY");
                }
                self.member_mut(seat).picked = true;
                self.begin_pending_battle(now);
            }
            RoomCommand::Unpick(id) => {
                self.require_match(id)?;
                if self.phase != Phase::Choosing {
                    return Err("STARTED");
                }
                self.member_mut(seat).picked = false;
            }
            RoomCommand::PrepReady(id) => {
                self.require_match(id)?;
                if self.settings.game_mode != GameMode::Score || self.phase != Phase::Prep {
                    return Err("STARTED");
                }
                self.member_mut(seat).prep_ready = true;
                self.begin_pending_battle(now);
            }
            RoomCommand::PrepUnready(id) => {
                self.require_match(id)?;
                if self.settings.game_mode != GameMode::Score || self.phase != Phase::Prep {
                    return Err("STARTED");
                }
                self.member_mut(seat).prep_ready = false;
            }
            RoomCommand::PlantPreview(id, round, seeds) => {
                self.require_match(id)?;
                if self.phase != Phase::Choosing {
                    return Err("STARTED");
                }
                let sage_enabled = allowed_seed(extensions, 81) && self.game_config.int(&["solar_sage", "draft_weight"], 100, 0, 10000) > 0;
                let snapdragon_enabled = allowed_seed(extensions, 80) && self.game_config.int(&["snapdragon", "draft_weight"], 100, 0, 10000) > 0;
                let reed_enabled = allowed_seed(extensions, 79) && self.game_config.int(&["lightning_reed", "draft_weight"], 100, 0, 10000) > 0;
                let bonk_enabled = allowed_seed(extensions, 78) && self.game_config.int(&["bonkchoy", "draft_weight"], 100, 0, 10000) > 0;
                let rock_enabled = extensions.get(3).copied().unwrap_or(0) != 0 && self.game_config.int(&["primal_peashooter", "draft_weight"], 100, 0, 10000) > 0;
                let primal_enabled = extensions.get(2).copied().unwrap_or(0) != 0 && self.game_config.int(&["primal_sunflower", "draft_weight"], 100, 0, 10000) > 0;
                let iceberg_enabled = extensions.get(1).copied().unwrap_or(0) != 0 && self.game_config.int(&["iceberg_lettuce", "draft_weight"], 100, 0, 10000) > 0;
                let bloom_enabled = extensions.get(0).copied().unwrap_or(0) != 0 && self.game_config.int(&["bloomerang", "draft_weight"], 100, 0, 10000) > 0;
                let is_score = self.settings.game_mode == GameMode::Score;
                let member = self.member_mut(seat);
                let round = round.parse::<u8>().map_err(|_| "INVALID")?;
                if round == 0 && seeds.is_empty() {
                    member.plant_preview = None;
                } else {
                    if member.picked || member.loadout_preview.is_some()
                        || round == 0 || round > member.plant_picks || !(1..=3).contains(&seeds.len())
                    {
                        return Err("INVALID");
                    }
                    let mut preview = Vec::with_capacity(seeds.len());
                    for seed in seeds {
                        let seed = seed.parse::<u8>().map_err(|_| "INVALID")?;
                        if (is_score && crate::score_mode::BANNED_SUN_PLANTS.contains(&i32::from(seed)))
                            || !(seed <= 48 || (seed == 53 && bloom_enabled) || (seed == 75 && iceberg_enabled) || (seed == 76 && primal_enabled) || (seed == 77 && rock_enabled) || (seed == 78 && bonk_enabled) || (seed == 79 && reed_enabled) || (seed == 80 && snapdragon_enabled) || (seed == 81 && sage_enabled)) || preview.contains(&seed)
                        {
                            return Err("INVALID");
                        }
                        preview.push(seed);
                    }
                    member.plant_preview = Some((round, preview));
                }
            }
            RoomCommand::LoadoutPreview(id, slots, pool, picked) => {
                self.require_match(id)?;
                if self.phase != Phase::Choosing {
                    return Err("STARTED");
                }
                let preview = v4::validate_loadout_preview(slots, pool, picked).ok_or("INVALID")?;
                let is_score = self.settings.game_mode == GameMode::Score;
                if pool.split(',').filter_map(|s| s.parse::<u8>().ok()).any(|s| {
                    !allowed_seed(extensions, s)
                        || (is_score && crate::score_mode::BANNED_SUN_PLANTS.contains(&i32::from(s)))
                }) {
                    return Err("INVALID");
                }
                let member = self.member_mut(seat);
                member.plant_preview = None;
                member.loadout_preview = Some(preview);
            }
            RoomCommand::TestHex(id, flags) => {
                self.require_match(id)?;
                if !matches!(self.phase, Phase::Choosing | Phase::Playing)
                    || self.settings.port.is_none()
                    || self.settings.name != "4865782054657374" // Wire encoding of "Hex Test".
                {
                    return Err("INVALID");
                }
                let flags = flags
                    .parse::<u8>()
                    .ok()
                    .filter(|flags| *flags <= 7)
                    .ok_or("INVALID")?;
                let choosing = self.phase == Phase::Choosing;
                let member = self.member_mut(seat);
                if choosing && member.picked
                    && (member.has_colony_resonance != (flags & 1 != 0)
                        || member.has_absolute_zero != (flags & 2 != 0)
                        || member.has_glacial_epoch != (flags & 4 != 0))
                {
                    return Err("INVALID");
                }
                member.has_colony_resonance = flags & 1 != 0;
                member.has_absolute_zero = flags & 2 != 0;
                member.has_glacial_epoch = flags & 4 != 0;
            }
            RoomCommand::Augment(id, fields) => {
                self.require_match(id)?;
                if self.phase != Phase::Choosing {
                    return Err("STARTED");
                }
                self.update_augment(seat, fields, now)?;
            }
            RoomCommand::AugmentReroll(id, fields) => {
                self.require_match(id)?;
                if self.phase != Phase::Choosing {
                    return Err("STARTED");
                }
                return self.reroll_augment_slot(seat, fields);
            }
            RoomCommand::PlantReroll(id, seq, round, slot_idx) => {
                self.require_match(id)?;
                if self.phase != Phase::Choosing {
                    return Err("STARTED");
                }
                return self.reroll_plant_slot(seat, seq, round, slot_idx);
            }
            RoomCommand::EnemyHexReady(id) => {
                self.require_match(id)?;
                self.enemy_hex_ready(seat, now)?;
            }
            RoomCommand::EnemyHexVoteCast(id, hex) => {
                self.require_match(id)?;
                if self.phase != Phase::Choosing {
                    return Err("STARTED");
                }
                self.cast_enemy_hex(seat, hex, now)?;
            }
            RoomCommand::Waves(id) => {
                self.require_match(id)?;
                return Ok(self.waves_reply(seat));
            }
            RoomCommand::Cancel(id) => {
                require_host(host)?;
                self.require_match(id)?;
                if !matches!(self.phase, Phase::Loading { .. } | Phase::Choosing) {
                    return Err("STARTED");
                }
                self.return_to_waiting(false, now);
            }
            RoomCommand::Match(id, combat) => {
                #[cfg(feature = "online-server")]
                if let ["STAGE_PLANT_STATS", stage, entries @ ..] = combat {
                    self.require_match(id)?;
                    return self.record_plants(seat, stage, entries);
                }
                let explorer_enabled = crate::stage::has_explorer(extensions);
                let tomb_raiser_enabled = crate::stage::has_tomb_raiser(extensions);
                if matches!(combat, ["CLEAR", ..]) && self.run.as_ref()
                    .and_then(|run| run.boss.as_ref()).is_some_and(|boss| !boss.is_dead())
                {
                    return Err("INVALID");
                }
                if matches!(combat, ["CLEAR", ..])
                    && self
                        .run
                        .as_ref()
                        .and_then(|run| run.puppeteer.as_ref())
                        .is_some_and(|puppeteer| puppeteer.blocks_clear(seat))
                {
                    return Ok("RETRY\n".into());
                }
                if let Some(reply) = self.handle_results_command(seat, id, combat, now) {
                    return Ok(reply);
                }
                self.require_match(id)?;
                let score = self.settings.game_mode == GameMode::Score;
                let prep = score && self.phase == Phase::Prep;
                let prep_gift = prep && matches!(combat.first(), Some(&("GIFT" | "GIFTCARD" | "GIFTCARDHEX" | "CARDREADY" | "ACKS" | "ACKR")));
                if !prep_gift && !matches!(
                    self.phase,
                    Phase::Playing
                        | Phase::Finished {
                            result: 'V' | 'D',
                            ..
                        }
                ) {
                    return Err("STARTED");
                }
                if let ["SNOWSTACK", event, column, stack] = combat {
                    let event: u32 = event.parse().map_err(|_| "INVALID")?;
                    let column: u8 = column.parse().map_err(|_| "INVALID")?;
                    // Forward the original plant record and its appended combat progress unchanged.
                    if column >= 9 || stack.is_empty() || stack.len() > 900 ||
                        !stack.bytes().all(|c| c.is_ascii_digit() || matches!(c, b'-' | b',' | b';'))
                    {
                        return Err("INVALID");
                    }
                    let run = self.run.as_mut().ok_or("STARTED")?;
                    let key = (event, seat, column);
                    if let Some(previous) = run.snow_transfers.get(&key) {
                        return if previous.stack == *stack { Ok("OK\n".into()) } else { Err("INVALID") };
                    }
                    if self.phase != Phase::Playing || run.mutators.active_mutator_id() != Some(SNOW_SKATING) ||
                        event == 0 || event != run.lightning_seq || run.snow_ticks != 0 ||
                        run.snow_columns & (1 << column) == 0
                    {
                        return Err("INVALID");
                    }
                    let Some(&(_, target)) = run.snow_routes.iter().find(|&&(source, _)| source == seat) else {
                        // An in-flight packet may arrive after the destination left.
                        return Ok("OK\n".into());
                    };
                    run.snow_transfers.insert(key, SnowTransfer {
                        target, stack: stack.to_string(), acknowledged: false,
                    });
                    return Ok("OK\n".into());
                }
                if let ["ACKSNOW", event, source, column] = combat {
                    let key = (event.parse().map_err(|_| "INVALID")?, source.parse().map_err(|_| "INVALID")?,
                        column.parse().map_err(|_| "INVALID")?);
                    if let Some(transfer) = self.run.as_mut().and_then(|run| run.snow_transfers.get_mut(&key)) {
                        if transfer.target != seat {
                            return Err("SEAT");
                        }
                        transfer.acknowledged = true;
                    }
                    return Ok("OK\n".into());
                }
                if let ["MOWERS", rows] = combat {
                    if self.members.iter().rposition(Option::is_some) != Some(seat - 1) {
                        return Err("SEAT");
                    }
                    let rows = rows
                        .parse::<u8>()
                        .ok()
                        .filter(|rows| *rows <= MAX_MOWER_MASK)
                        .ok_or("INVALID")?;
                    if self.phase == Phase::Playing {
                        let started = rows & !self.used_mower_rows;
                        for (slot, owner) in self.mowing_seats.iter_mut().enumerate() {
                            if started & (1 << slot) != 0 {
                                *owner = Some(seat);
                            }
                        }
                    }
                    self.used_mower_rows |= rows;
                    #[cfg(feature = "online-server")]
                    if let Some(stats) = &mut self.stats {
                        stats.mowers = Some(self.used_mower_rows.count_ones());
                    }
                    return Ok("OK\n".into());
                }
                if let ["MOWER_EXIT", rows] = combat {
                    let rows = rows
                        .parse::<u8>()
                        .ok()
                        .filter(|rows| *rows <= MAX_MOWER_MASK)
                        .ok_or("INVALID")?;
                    if self.phase == Phase::Playing {
                        self.advance_mowers(seat, rows);
                    }
                    return Ok("OK\n".into());
                }
                if let ["KILL", sequence, kind, bonus @ ..] = combat {
                    let sequence = sequence.parse().map_err(|_| "INVALID")?;
                    let config = self.game_config.clone();
                    let payload = kind.parse::<u32>().ok().zip(parse_armor_experience(bonus).ok())
                        .filter(|(kind, _)| *kind != crate::stage::ZOMBIE_BOSS &&
                            (*kind != crate::stage::ZOMBIE_EXPLORER || explorer_enabled) &&
                            (*kind != crate::stage::ZOMBIE_TOMB_RAISER || tomb_raiser_enabled));
                    let playing = self.phase == Phase::Playing;
                    let difficulty = Difficulty::from_u8(self.settings.difficulty).unwrap_or(Difficulty::Fast);
                    let progress = self
                        .member_mut(seat)
                        .progress
                        .as_mut()
                        .expect("active match");
                    let killed_yeti = match progress.record_kill(sequence, payload, &config, playing, difficulty)? {
                        KillReceipt::Accepted { yeti } => yeti,
                        KillReceipt::Skipped => return Ok(format!("KILLSKIPPED {sequence}\n")),
                        KillReceipt::Expected(next) => return Ok(format!("KILLRESYNC {sequence} {next}\n")),
                    };
                    if killed_yeti
                        && let Some(run) = &mut self.run
                        && run.yeti_event.is_some()
                    {
                        if !run.yeti_killed_this_stage && self.settings.game_mode == GameMode::Score {
                            let score_cfg = crate::score_mode::ScoreModeConfig::from_game_config(&self.game_config);
                            run.team_public_score = run.team_public_score.saturating_add(score_cfg.yeti_kill_score);
                        }
                        run.yeti_killed_this_stage = true;
                    }
                    return Ok(format!("KILLED {sequence}\n"));
                }
                if let ["RUSH_WAVE", sequence, wave, progress_bp] = combat {
                    if self.settings.game_mode != GameMode::Score {
                        return Err("COMMAND");
                    }
                    let sequence: u64 = sequence.parse().map_err(|_| "INVALID")?;
                    let wave: u32 = wave.parse().map_err(|_| "INVALID")?;
                    let progress_bp: u16 = progress_bp.parse().map_err(|_| "INVALID")?;
                    if sequence == 0 || wave == 0 || progress_bp == 0 || progress_bp > 10_000 {
                        return Err("INVALID");
                    }
                    let all_online = self.members.iter().flatten().all(Member::online);
                    let paused = !all_online || self.combat.as_ref().is_none_or(Room::is_paused);
                    if self.phase != Phase::Playing || paused {
                        return Ok(format!("REJECT {sequence}\n"));
                    }
                    let score_cfg = crate::score_mode::ScoreModeConfig::from_game_config(&self.game_config);
                    let has_rush_horn = self.member_holds_augment(seat, crate::score_mode::HEX_SCORE_RUSH_HORN);
                    let mult_bp = crate::score_mode::rush_multiplier_bp(progress_bp, has_rush_horn, &score_cfg);
                    let rush_bonus_sun = score_cfg.rush_bonus_sun
                        + if has_rush_horn { score_cfg.rush_horn_bonus_sun } else { 0 };
                    let member_last = self.member(seat).last_rush_seq;
                    let (stage_index, map, map_theme, mutator, seed, has_exp, has_tr) = {
                        let run = self.run.as_ref().ok_or("STARTED")?;
                        if run.stage_index >= 3 {
                            return Ok(format!("REJECT {sequence}\n"));
                        }
                        let st = run.current_stage();
                        (
                            run.stage_index,
                            st.map,
                            st.map_theme,
                            run.score_spawn_table().map(str::to_owned),
                            run.wave_seed ^ ((seat as u64).wrapping_mul(0x517c_c1b7_2722_0a95)),
                            crate::stage::has_explorer(&run.extensions),
                            crate::stage::has_tomb_raiser(&run.extensions),
                        )
                    };
                    let temp_spawns = crate::score_mode::generate_rush_temp_zombies_with_ext(
                        seed,
                        sequence,
                        wave,
                        stage_index,
                        map,
                        map_theme,
                        mutator.as_deref(),
                        has_exp,
                        has_tr,
                        &score_cfg,
                        &self.game_config,
                    );
                    if sequence > member_last {
                        if sequence != member_last + 1 {
                            return Ok(format!("REJECT {sequence}\n"));
                        }
                        if self.member(seat).rush_capsules.len() >= MAX_RUSH_CAPSULES {
                            return Ok(format!("REJECT {sequence}\n"));
                        }
                        let member = self.member_mut(seat);
                        member.last_rush_seq = sequence;
                        member.rush_capsules.push(crate::score_mode::RushCapsule {
                            mult_bp,
                            remaining_ms: score_cfg.rush_capsule_duration_ms,
                        });
                    }
                    let mut csv = String::new();
                    for (i, z) in temp_spawns.iter().enumerate() {
                        if i > 0 {
                            csv.push(',');
                        }
                        if z.armor != crate::stage::NO_SPAWN_ARMOR {
                            let _ = std::fmt::Write::write_fmt(
                                &mut csv,
                                format_args!(
                                    "{}:{}:{}:{}",
                                    z.kind,
                                    z.armor.helm_type.unwrap_or(0),
                                    z.armor.extra_helm_type.unwrap_or(0),
                                    z.armor.shield_type.unwrap_or(0),
                                ),
                            );
                        } else {
                            let _ = std::fmt::Write::write_fmt(&mut csv, format_args!("{}", z.kind));
                        }
                    }
                    if csv.is_empty() {
                        csv.push('-');
                    }
                    return Ok(format!(
                        "RUSHED {sequence} {rush_bonus_sun} {mult_bp} {} {csv}\n",
                        score_cfg.rush_capsule_duration_ms
                    ));
                }
                if let ["SCORE_KILL", sequence, value_bp] = combat {
                    if self.settings.game_mode != GameMode::Score {
                        return Err("COMMAND");
                    }
                    let sequence: u64 = sequence.parse().map_err(|_| "INVALID")?;
                    let value_bp: u32 = value_bp.parse().map_err(|_| "INVALID")?;
                    if sequence == 0 || value_bp == 0 || value_bp > 1_500 || value_bp % 50 != 0 {
                        return Err("INVALID");
                    }
                    if sequence <= self.member(seat).last_score_kill_seq {
                        return Ok(format!("SCORED_KILL {sequence}\n"));
                    }
                    if self.phase != Phase::Playing || sequence != self.member(seat).last_score_kill_seq + 1 {
                        return Ok(format!("REJECT {sequence}\n"));
                    }
                    let score_cfg = crate::score_mode::ScoreModeConfig::from_game_config(&self.game_config);
                    let member = self.member_mut(seat);
                    member.last_score_kill_seq = sequence;
                    let mult_bp = crate::score_mode::total_multiplier_bp(&member.rush_capsules);
                    let pts = crate::score_mode::kill_score_for_bp(
                        i64::from(value_bp),
                        mult_bp,
                        score_cfg.base_score_per_value,
                    );
                    member.seat_output_score = member.seat_output_score.saturating_add(pts);
                    return Ok(format!("SCORED_KILL {sequence}\n"));
                }
                if let ["SCORE_HOARD", sequence, hundreds] = combat {
                    if self.settings.game_mode != GameMode::Score {
                        return Err("COMMAND");
                    }
                    let sequence: u64 = sequence.parse().map_err(|_| "INVALID")?;
                    let hundreds: u32 = hundreds.parse().map_err(|_| "INVALID")?;
                    if sequence == 0 || hundreds == 0 || hundreds > 1_000 {
                        return Err("INVALID");
                    }
                    if sequence <= self.member(seat).last_score_hoard_seq {
                        return Ok(format!("SCORED_HOARD {sequence}\n"));
                    }
                    if self.phase != Phase::Playing || sequence != self.member(seat).last_score_hoard_seq + 1 {
                        return Ok(format!("REJECT {sequence}\n"));
                    }
                    let score_cfg = crate::score_mode::ScoreModeConfig::from_game_config(&self.game_config);
                    let member = self.member_mut(seat);
                    member.last_score_hoard_seq = sequence;
                    let mult_bp = crate::score_mode::total_multiplier_bp(&member.rush_capsules);
                    let base = i64::from(hundreds).saturating_mul(score_cfg.hoarding_score_per_100_coins);
                    let pts = crate::score_mode::apply_multiplier(base, mult_bp);
                    member.seat_output_score = member.seat_output_score.saturating_add(pts);
                    return Ok(format!("SCORED_HOARD {sequence}\n"));
                }
                if let ["ENDLESS_BATCH", batch_seq] = combat {
                    if self.settings.game_mode != GameMode::Score {
                        return Err("COMMAND");
                    }
                    let batch_seq: u32 = batch_seq.parse().map_err(|_| "INVALID")?;
                    if self.phase == Phase::Playing && self.run.as_ref().is_some_and(|r| r.stage_index == 3) {
                        let member = self.member_mut(seat);
                        member.endless_max_batch = member.endless_max_batch.max(batch_seq);
                    }
                    return Ok("OK\n".into());
                }
                if let ["RECYCLE", stage_idx, plant_refund_sun, remaining_sun] = combat {
                    if self.settings.game_mode != GameMode::Score {
                        return Err("COMMAND");
                    }
                    let stage_idx: usize = stage_idx.parse().map_err(|_| "INVALID")?;
                    let plant_refund_sun: i32 = plant_refund_sun.parse().map_err(|_| "INVALID")?;
                    let remaining_sun: i32 = remaining_sun.parse().map_err(|_| "INVALID")?;
                    if !(0..=MAX_SCORE_SUN_BUDGET).contains(&plant_refund_sun)
                        || !(0..=MAX_SCORE_SUN_BUDGET).contains(&remaining_sun)
                    {
                        return Err("INVALID");
                    }
                    let current_stage = self.run.as_ref().map_or(0, |r| r.stage_index + 1);
                    if stage_idx != current_stage {
                        return Ok("OK\n".into());
                    }
                    let score_cfg = crate::score_mode::ScoreModeConfig::from_game_config(&self.game_config);
                    let hex_cfg = self.corruption_config();
                    let is_p4_victory = stage_idx == crate::score_mode::SCORE_STAGE_COUNT
                        && matches!(self.phase, Phase::Finished { result: 'V', .. });
                    let has_silver_recycle = self.member_holds_augment(seat, crate::score_mode::HEX_SCORE_ROOT_RECYCLE_SILVER);
                    let has_gold_recycle = self.member_holds_augment(seat, crate::score_mode::HEX_SCORE_ROOT_RECYCLE_GOLD);
                    let has_sun_compound = self.member_holds_augment(seat, crate::score_mode::HEX_SCORE_SUN_COMPOUND);
                    let recycle_pct = score_cfg.default_plant_refund_percent
                        + if has_silver_recycle { score_cfg.root_recycle_silver_pct } else { 0 }
                        + if has_gold_recycle { score_cfg.root_recycle_gold_pct } else { 0 };
                    let validated_refund = if recycle_pct > 0 { plant_refund_sun } else { 0 };
                    let reserve_sun = self.member_score_reserve_sun(seat, &hex_cfg);
                    let member = self.member_mut(seat);
                    if member.stage_recycle_reported != Some(stage_idx) {
                        member.stage_recycle_reported = Some(stage_idx);
                        member.pending_wallet_carryover = remaining_sun;
                        member.pending_plant_refund_sun = validated_refund;
                        if !is_p4_victory && stage_idx < crate::score_mode::SCORE_STAGE_COUNT {
                            let shortage_pen = hex_cfg.supply_shortage_penalty(&member.personal_corruptions);
                            member.transition_ledger = Some(crate::score_mode::compute_transition_ledger(
                                remaining_sun,
                                has_sun_compound,
                                validated_refund,
                                shortage_pen,
                                reserve_sun,
                                &score_cfg,
                            ));
                        }
                        if is_p4_victory {
                            let sun_score = i64::from(remaining_sun)
                                .saturating_mul(score_cfg.remaining_sun_score_per_sun);
                            let plant_score = i64::from(plant_refund_sun)
                                .saturating_mul(score_cfg.surviving_plant_score_per_sun);
                            member.seat_output_score = member
                                .seat_output_score
                                .saturating_add(sun_score.saturating_add(plant_score));
                        }
                    }
                    #[cfg(feature = "online-server")]
                    if is_p4_victory {
                        self.refresh_score_submission_totals();
                    }
                    return Ok("OK\n".into());
                }
                if let [action @ ("BURNKILL" | "POISONKILL" | "PYROKILL"), request, from, sequence, tail @ ..] = combat {
                    let request: u64 = request.parse().map_err(|_| "INVALID")?;
                    let parent = BreachId {
                        seat: from.parse().map_err(|_| "INVALID")?,
                        sequence: sequence.parse().map_err(|_| "INVALID")?,
                    };
                    let (child, pyro_reaction, source, owner, experience, star, response) = match (*action, tail) {
                        (action @ ("BURNKILL" | "PYROKILL"), [source, owner, experience @ ("0" | "1"), star @ ("0" | "1")]) => {
                            let response = if action == "PYROKILL" { "PYROKILLED" } else { "BURNKILLED" };
                            (None, None, source, owner, experience, star, response)
                        }
                        ("PYROKILL", [source, owner, experience @ ("0" | "1"), star @ ("0" | "1"), reaction, target, kind, bonus]) => {
                            let target = target.parse().map_err(|_| "INVALID")?;
                            let kind = kind.parse().map_err(|_| "INVALID")?;
                            let bonus = bonus.parse().map_err(|_| "INVALID")?;
                            let reaction = reaction.parse().map_err(|_| "INVALID")?;
                            (Some((target, kind, bonus)), Some(reaction), source, owner, experience, star, "PYROKILLED")
                        }
                        ("POISONKILL", [child, kind, source, owner, experience @ ("0" | "1"), star @ ("0" | "1"), bonus @ ..]) => {
                            let child = child.parse().map_err(|_| "INVALID")?;
                            let kind = kind.parse().map_err(|_| "INVALID")?;
                            (Some((child, kind, parse_armor_experience(bonus)?)), None, source, owner, experience, star, "POISONKILLED")
                        }
                        _ => return Err("COMMAND"),
                    };
                    let source = source.parse().map_err(|_| "INVALID")?;
                    let owner = owner.parse().map_err(|_| "INVALID")?;
                    let report = ElementKill { parent, child, pyro: *action == "PYROKILL", pyro_reaction, source, owner, experience: *experience == "1", star: *star == "1" };
                    let Ok((kind, amount, experience, star, partner_effect)) = self.combat.as_mut().expect("active match")
                        .record_remote_element_kill(seat, report) else {
                            return Ok(format!("REJECT {request}\n"));
                        };
                    let playing = self.phase == Phase::Playing;
                    let difficulty = Difficulty::from_u8(self.settings.difficulty).unwrap_or(Difficulty::Fast);
                    let credit = (self.match_id, parent, child.map(|(child, _, _)| child));
                    let mut killed_yeti = false;
                    if let Some(member) = self.members.get_mut(owner - 1).and_then(Option::as_mut) {
                        if star {
                            member.element_credits.insert(credit, (source, partner_effect));
                        }
                        if playing && experience
                            && let Some(progress) = &mut member.progress
                        {
                            progress.add_kill_experience(amount, difficulty);
                            killed_yeti = kind == ZOMBIE_YETI;
                        }
                    }
                    if killed_yeti && let Some(run) = &mut self.run && run.yeti_event.is_some() {
                        if !run.yeti_killed_this_stage && self.settings.game_mode == GameMode::Score {
                            let score_cfg = crate::score_mode::ScoreModeConfig::from_game_config(&self.game_config);
                            run.team_public_score = run.team_public_score.saturating_add(score_cfg.yeti_kill_score);
                        }
                        run.yeti_killed_this_stage = true;
                    }
                    return Ok(format!("{response} {request}\n"));
                }
                if let ["ICECAST", sequence, bonus, flat, aftershock @ ("0" | "1")] = combat {
                    let sequence = sequence.parse().map_err(|_| "INVALID")?;
                    let id = BreachId { seat, sequence };
                    let sender = self.member(seat);
                    let Some(damage_bonus) = bonus
                        .parse::<i32>()
                        .ok()
                        .filter(|bonus| (0..=10_000).contains(bonus))
                    else {
                        return Ok(format!("REJECT {sequence}\n"));
                    };
                    let Some(flat_damage) = flat
                        .parse::<u8>()
                        .ok()
                        .filter(|flat| matches!(flat, 0 | 40))
                    else {
                        return Ok(format!("REJECT {sequence}\n"));
                    };
                    let cast = IceCast {
                        damage_bonus,
                        flat_damage,
                        aftershock: *aftershock == "1",
                        absolute_zero: sender.has_absolute_zero,
                    };
                    let accepted = if let Some(previous) = self.ice_cast_receipts.get(&id) {
                        *previous == cast
                    } else if self.phase == Phase::Playing && sender.has_glacial_epoch && sequence != 0 {
                        self.ice_cast_receipts.insert(id, cast);
                        for member in self.members.iter_mut().enumerate().filter_map(|(index, member)| {
                            (index + 1 != seat).then_some(member.as_mut()).flatten()
                        }) {
                            member.ice_casts.insert(id, cast);
                        }
                        true
                    } else {
                        false
                    };
                    return Ok(if accepted {
                        format!("ICECASTED {sequence}\n")
                    } else {
                        format!("REJECT {sequence}\n")
                    });
                }
                if let ["ACKICE", from, sequence] = combat {
                    let id = BreachId {
                        seat: from.parse().map_err(|_| "INVALID")?,
                        sequence: sequence.parse().map_err(|_| "INVALID")?,
                    };
                    self.member_mut(seat).ice_casts.remove(&id);
                    return Ok("OK\n".into());
                }
                if let ["CHARMKILLXP", sequence, target_seat, stage_index, kind, armor_xp, rest @ ..] = combat
                    && rest.len() <= 1
                {
                    let sequence: u64 = sequence.parse().map_err(|_| "INVALID")?;
                    let target_seat: SeatId = target_seat.parse().map_err(|_| "INVALID")?;
                    let stage_index: usize = stage_index.parse().map_err(|_| "INVALID")?;
                    let kind = kind.parse().map_err(|_| "INVALID")?;
                    let armor_xp = armor_xp.parse().map_err(|_| "INVALID")?;
                    let value_bp: u32 = match rest {
                        [sv] => sv.parse().map_err(|_| "INVALID")?,
                        _ => 0,
                    };
                    if (kind == crate::stage::ZOMBIE_EXPLORER && !explorer_enabled)
                        || (kind == crate::stage::ZOMBIE_TOMB_RAISER && !tomb_raiser_enabled)
                    {
                        return Err("INVALID");
                    }
                    let xp_amount = crate::stage::configured_kill_xp(&self.game_config, kind, armor_xp).ok_or("INVALID")?;
                    if sequence == 0
                        || target_seat == 0
                        || target_seat > self.settings.capacity
                        || target_seat == seat
                        || stage_index == 0
                        || xp_amount == 0
                        || value_bp > 1_500
                        || value_bp % 50 != 0
                    {
                        return Err("INVALID");
                    }
                    let id = BreachId { seat, sequence };
                    let score_points = if self.settings.game_mode == GameMode::Score && value_bp > 0 {
                        let score_cfg = crate::score_mode::ScoreModeConfig::from_game_config(&self.game_config);
                        let target_mult_bp = self
                            .members
                            .get(target_seat - 1)
                            .and_then(Option::as_ref)
                            .map_or(100, |m| crate::score_mode::total_multiplier_bp(&m.rush_capsules));
                        crate::score_mode::charm_assist_score_for_bp(
                            i64::from(value_bp),
                            target_mult_bp,
                            score_cfg.base_score_per_value,
                            score_cfg.charm_assist_score_multiplier_pct,
                        )
                    } else {
                        0
                    };
                    let payload = CharmKillXp {
                        target_seat,
                        kind,
                        stage_index,
                        xp_amount,
                        score_points,
                    };
                    if let Some(previous) = self.charm_kill_xp_receipts.get(&id) {
                        return Ok(if previous.target_seat == payload.target_seat
                            && previous.kind == payload.kind
                            && previous.stage_index == payload.stage_index
                            && previous.xp_amount == payload.xp_amount
                        {
                            format!("CHARMKILLXPED {sequence}\n")
                        } else {
                            format!("REJECT {sequence}\n")
                        });
                    }
                    let current_stage = self.run.as_ref().map_or(1, |run| run.stage_index + 1);
                    if self.phase != Phase::Playing || stage_index != current_stage {
                        return Ok(format!("REJECT {sequence}\n"));
                    }
                    self.charm_kill_xp_receipts.insert(id, payload);
                    if kind == ZOMBIE_YETI && let Some(run) = &mut self.run && run.yeti_event.is_some() {
                        if !run.yeti_killed_this_stage && self.settings.game_mode == GameMode::Score {
                            let score_cfg = crate::score_mode::ScoreModeConfig::from_game_config(&self.game_config);
                            run.team_public_score = run.team_public_score.saturating_add(score_cfg.yeti_kill_score);
                        }
                        run.yeti_killed_this_stage = true;
                    }
                    let difficulty = Difficulty::from_u8(self.settings.difficulty).unwrap_or(Difficulty::Fast);
                    if let Some(member) = self.members.get_mut(target_seat - 1).and_then(Option::as_mut)
                    {
                        if let Some(progress) = &mut member.progress {
                            progress.add_kill_experience(xp_amount, difficulty);
                        }
                        if score_points > 0 {
                            member.seat_output_score = member.seat_output_score.saturating_add(score_points);
                        }
                        member.charm_kill_xps.insert(id, payload);
                    }
                    return Ok(format!("CHARMKILLXPED {sequence}\n"));
                }
                if let ["ACKCKX", from, sequence] = combat {
                    let id = BreachId {
                        seat: from.parse().map_err(|_| "INVALID")?,
                        sequence: sequence.parse().map_err(|_| "INVALID")?,
                    };
                    self.member_mut(seat).charm_kill_xps.remove(&id);
                    return Ok("OK\n".into());
                }
                if let ["COLONYSUN", sequence] = combat {
                    let sequence = sequence.parse().map_err(|_| "INVALID")?;
                    let accepted = self.member(seat).has_colony_resonance
                        && self.combat.as_mut().expect("active match")
                            .share_colony_sun(GiftId { seat, sequence }).is_ok();
                    return Ok(if accepted {
                        format!("GIFTED {sequence}\n")
                    } else {
                        format!("REJECT {sequence}\n")
                    });
                }
                if let ["PUPPETEER_END", stage, generation, boss_hp, puppet_hp] = combat {
                    let stage: usize = stage.parse().map_err(|_| "INVALID")?;
                    let generation: u64 = generation.parse().map_err(|_| "INVALID")?;
                    let boss_hp: u32 = boss_hp.parse().map_err(|_| "INVALID")?;
                    let puppet_hp: u32 = puppet_hp.parse().map_err(|_| "INVALID")?;
                    let eligible_seats: Vec<SeatId> = self
                        .members
                        .iter()
                        .enumerate()
                        .filter_map(|(i, slot)| {
                            let s = i + 1;
                            (slot.is_some()
                                && !self.combat.as_ref().is_some_and(|c| c.is_seat_cleared(s)))
                            .then_some(s)
                        })
                        .collect();
                    let run = self.run.as_mut().ok_or("INVALID")?;
                    if stage != run.stage_index {
                        return Err("INVALID");
                    }
                    let puppeteer = run.puppeteer.as_mut().ok_or("INVALID")?;
                    if self.phase != Phase::Playing {
                        if generation == 0
                            || boss_hp > puppeteer.max_boss_hp
                            || puppet_hp > puppeteer.max_puppet_hp
                        {
                            return Err("INVALID");
                        }
                        return Ok("OK\n".into());
                    }
                    puppeteer.handle_end(seat, generation, boss_hp, puppet_hp, &eligible_seats)?;
                    return Ok("OK\n".into());
                }
                let reconnect_hold = self.phase == Phase::Playing
                    && self.members.iter().flatten().any(|member| !member.online());
                let extensions = self.run.as_ref().map_or(&[][..], |run| run.extensions.as_slice());
                let combat_room = self.combat.as_mut().expect("active match");
                let reply = match combat {
                    ["GIFT", sequence, to] if score => {
                        let id = GiftId { seat, sequence: sequence.parse().map_err(|_| "INVALID")? };
                        let to = to.parse().map_err(|_| "INVALID")?;
                        let result = if combat_room.gift_sun_phase(id, to, now, prep).is_ok() { "GIFTED" } else { "REJECT" };
                        format!("{result} {}\n", id.sequence)
                    }
                    ["CARDREADY", "HEX"] => {
                        combat_room.allow_card_hex(seat).map_err(|_| "SEAT")?;
                        "OK\n".into()
                    }
                    ["CARDREADY"] => {
                        combat_room.allow_card_gifts(seat).map_err(|_| "SEAT")?;
                        "OK\n".into()
                    }
                    ["GIFTCARDHEX", sequence, to, seed, imitater, cost, stars, imitater_stars, slot_damage, chosen, rebate] => {
                        let id = GiftId { seat, sequence: sequence.parse().map_err(|_| "INVALID")? };
                        let card = GiftCard {
                            seed: seed.parse().map_err(|_| "INVALID")?,
                            imitater: imitater.parse().map_err(|_| "INVALID")?,
                            cost: cost.parse().map_err(|_| "INVALID")?,
                            stars: Some(stars.parse().map_err(|_| "INVALID")?),
                            imitater_stars: if *imitater_stars == "-" { None } else { Some(imitater_stars.parse().map_err(|_| "INVALID")?) },
                            slot_damage: slot_damage.parse().map_err(|_| "INVALID")?,
                            chosen: Some(chosen.parse().map_err(|_| "INVALID")?),
                            rebate: rebate.parse().map_err(|_| "INVALID")?,
                        };
                        let response = if card.target().is_some_and(|target| allowed_seed(extensions, target)) && combat_room.gift_card_phase(id, to.parse().map_err(|_| "INVALID")?, card, prep.then_some(now), score).is_ok() { "GIFTED" } else { "REJECT" };
                        format!("{response} {}\n", id.sequence)
                    }
                    ["GIFTCARD", sequence, to, seed, imitater, cost]
                    | ["GIFTCARD", sequence, to, seed, imitater, cost, _]
                    | ["GIFTCARD", sequence, to, seed, imitater, cost, _, _] => {
                        let sequence = sequence.parse().map_err(|_| "INVALID")?;
                        let to = to.parse().map_err(|_| "INVALID")?;
                        let stars = if combat.len() >= 7 {
                            Some(combat[6].parse().map_err(|_| "INVALID")?)
                        } else {
                            None
                        };
                        let imitater_stars = if combat.len() == 8 {
                            Some(combat[7].parse().map_err(|_| "INVALID")?)
                        } else {
                            None
                        };
                        let card = GiftCard {
                            seed: seed.parse().map_err(|_| "INVALID")?,
                            imitater: imitater.parse().map_err(|_| "INVALID")?,
                            cost: cost.parse().map_err(|_| "INVALID")?,
                            stars,
                            imitater_stars,
                            slot_damage: 0,
                            chosen: None,
                            rebate: 0,
                        };
                        let id = GiftId { seat, sequence };
                        if card.target().is_some_and(|target| allowed_seed(extensions, target)) && combat_room.gift_card_phase(id, to, card, prep.then_some(now), score).is_ok() {
                            format!("GIFTED {sequence}\n")
                        } else {
                            format!("REJECT {sequence}\n")
                        }
                    }
                    ["BOSS_DMG", seq, amount, action_seq] => {
                        let seq: u64 = seq.parse().map_err(|_| "INVALID")?;
                        let amount: u32 = amount.parse().map_err(|_| "INVALID")?;
                        let action_seq: u64 = action_seq.parse().map_err(|_| "INVALID")?;
                        if self.phase == Phase::Playing {
                            let mut rng = rand::rng();
                            let is_race = self.settings.game_mode == GameMode::Race;
                            let mut boss_killed = false;
                            if let Some(run) = self.run.as_mut()
                                && let Some(boss) = run.boss.as_mut()
                            {
                                let alive = !boss.is_dead();
                                if let Some(effective) =
                                    boss.apply_damage_effective(seat, seq, amount, action_seq, &mut rng)
                                    && is_race
                                    && effective > 0
                                {
                                    run.results.record_boss_damage(seat, u64::from(effective));
                                }
                                boss_killed = alive && boss.is_dead();
                            }
                            if boss_killed {
                                let difficulty = Difficulty::from_u8(self.settings.difficulty).unwrap_or(Difficulty::Fast);
                                let xp = kill_experience_with_armor(crate::stage::ZOMBIE_BOSS, 0).unwrap_or(0);
                                if let Some(progress) = self.member_mut(seat).progress.as_mut() {
                                    progress.add_kill_experience(xp, difficulty);
                                }
                            }
                        }
                        "OK\n".into()
                    }
                    [kind @ ("BOSS_INT" | "BOSS_RAW"), action_seq, total] => {
                        let total: u32 = total.parse().map_err(|_| "INVALID")?;
                        let action_seq: u64 = action_seq.parse().map_err(|_| "INVALID")?;
                        if self.phase == Phase::Playing {
                            if let Some(boss) = self.run.as_mut().and_then(|run| run.boss.as_mut()) {
                                if *kind == "BOSS_RAW" {
                                    boss.interrupt_raw(seat, action_seq, total);
                                } else {
                                    boss.interrupt_head(seat, action_seq, total);
                                }
                            }
                        }
                        "OK\n".into()
                    }
                    _ => combat_command(combat_room, seat, combat, reconnect_hold, now, CombatWire::Room, |_| {})
                        .ok_or("COMMAND")?,
                };
                self.update_result(now);
                return Ok(reply);
            }
            RoomCommand::Unknown => return Err("COMMAND"),
        }
        Ok("OK\n".into())
    }

    fn valid_saved_seat(&self, _index: usize) -> bool {
        #[cfg(feature = "online-server")]
        if let Some(cp) = &self.cloud.pending_resume {
            return cp.has_seat(_index);
        }
        true
    }
    pub(crate) fn effective_coop_enabled(&self) -> bool {
        self.coop_enabled && self.settings.game_mode != GameMode::Score
    }

    fn member_holds_augment(&self, seat: SeatId, id: &str) -> bool {
        let member = self.member(seat);
        member.earned_augments.iter().any(|h| h.id == id)
            || member.augments.iter().flat_map(|s| s.earned()).any(|h| h.id == id)
    }

    fn member_score_reserve_sun(&self, seat: SeatId, hex_cfg: &HexCorruptionConfig) -> i32 {
        let member = self.member(seat);
        member
            .earned_augments
            .iter()
            .cloned()
            .chain(member.augments.iter().flat_map(|s| s.earned()))
            .filter(|h| h.id == "reserve")
            .fold(0i32, |acc, h| {
                acc.saturating_add(hex_cfg.reserve_score_stage_sun(&self.game_config, h.tier))
            })
    }

    fn base_stage_opening_sun(&self, seat: SeatId) -> i32 {
        if self.settings.game_mode == GameMode::Score {
            let score_cfg = crate::score_mode::ScoreModeConfig::from_game_config(&self.game_config);
            let is_first = self.run.as_ref().is_none_or(|r| r.stage_index == 0);
            return if is_first {
                score_cfg.opening_sun
            } else {
                self.member(seat).pending_wallet_carryover
            };
        }
        let Some(run) = &self.run else {
            return self.game_config.int(&["openingSun", "base"], 50, 0, 1000);
        };
        let seat_stage = run.seats[seat - 1].as_ref().expect("occupied stage seat");
        let stage_sun = (run.mutators.active_mutator_id() == Some(crate::stage::GIANT_TOSS_ARENA)).then(|| {
            self.game_config.int(&["stage_mutators", crate::stage::GIANT_TOSS_ARENA, "startingSun"], 1000, 0, 1000)
        });
        let column_bonus = if run.mutators.active_mutator_id() == Some(crate::stage::COLUMN_LIKE_YOU_SEE_EM) {
            self.game_config.int(
                &["stage_mutators", crate::stage::COLUMN_LIKE_YOU_SEE_EM, "startingSunBonus"],
                800,
                0,
                5000,
            )
        } else {
            0
        };
        let opening_base = stage_sun.unwrap_or_else(|| self.game_config.int(&["openingSun", "base"], 50, 0, 1000));
        opening_base + seat_stage.modifiers.bonus_sun + column_bonus
    }

    fn race_reserve_opening_sun(&self, member: &Member) -> i32 {
        let cap = self.game_config.int(&["openingSun", "hexCap"], 175, 0, 2000);
        let sum = member
            .earned_augments
            .iter()
            .cloned()
            .chain(member.augments.iter().flat_map(|slot| slot.earned()))
            .filter(|h| h.id == "reserve")
            .fold(0i32, |acc, h| {
                let (default_val, key) = match h.tier {
                    1 => (25, "1"),
                    2 => (50, "2"),
                    3 => (100, "3"),
                    _ => return acc,
                };
                acc.saturating_add(self.game_config.int(
                    &["perks", "reserve", "qualityPercents", key],
                    default_val,
                    0,
                    2000,
                ))
            });
        sum.min(cap)
    }

    pub(super) fn projected_opening_sun(&self, seat: SeatId) -> i32 {
        let hex_cfg = self.corruption_config();
        let member = self.member(seat);
        match self.settings.game_mode {
            GameMode::Score => member.stage_sun_budget,
            GameMode::Race => {
                let base = self.base_stage_opening_sun(seat);
                let reserve = self.race_reserve_opening_sun(member);
                hex_cfg.clamp_opening_sun(base + reserve, &member.personal_corruptions)
            }
        }
    }

    fn configure(&mut self, settings: RoomSettings) -> Result<(), RoomError> {
        if self.settings.game_mode != settings.game_mode {
            return Err("INVALID");
        }
        if self.settings.game_mode == GameMode::Score && self.settings.difficulty != settings.difficulty {
            return Err("INVALID");
        }
        #[cfg(feature = "online-server")]
        if self.cloud.pending_resume.is_some()
            && (settings.capacity != self.settings.capacity
                || settings.difficulty != self.settings.difficulty)
        {
            return Err("SAVE_LOCKED");
        }
        if self
            .members
            .iter()
            .skip(settings.capacity)
            .any(Option::is_some)
        {
            return Err("CAPACITY");
        }
        if self.settings.port != settings.port {
            return Err("INVALID");
        }
        if self.settings.difficulty != settings.difficulty {
            for member in self
                .members
                .iter_mut()
                .flatten()
                .filter(|member| !member.host)
            {
                member.ready = false;
            }
        }
        self.members.resize_with(settings.capacity, || None);
        let disabling_spectate = self.settings.allow_spectate && !settings.allow_spectate;
        if self.settings.password != settings.password {
            // A password change requires an explicit authenticated JOIN, even for a former player.
            for debt in self.evicted_coin_credits.values_mut() {
                debt.lobby = None;
            }
        }
        self.settings = settings;
        if disabling_spectate {
            self.evict_all_observers();
        }
        Ok(())
    }

    fn shared_extensions(&self) -> Extensions {
        let mut players = self.members.iter().flatten().flat_map(|m| {
            std::iter::once(m).chain(m.partner.as_deref().filter(|p| !p.coop_departed))
        });
        let Some(first) = players.next() else { return vec![] };
        let mut common = first.extensions.clone();
        for player in players {
            common.truncate(player.extensions.len());
            for (version, &other) in common.iter_mut().zip(&player.extensions) {
                if *version != other { *version = 0; }
            }
        }
        common
    }

    fn start(&mut self, now: Instant) -> Result<(), RoomError> {
        if self.members.iter().flatten().any(|member| {
            member.partner.as_ref().is_some_and(|partner| {
                partner.online()
                    && (!member.coop_capable || !partner.coop_capable || member.coop_revision != 2 ||
                        member.coop_revision != partner.coop_revision)
            })
        }) {
            return Err("COOP_VERSION");
        }
        if self
            .members
            .iter()
            .flatten()
            .any(|member| !member.online() || (!member.host && !member.ready))
        {
            return Err("READY");
        }
        let mut rng = rand::rng();
        let difficulty = Difficulty::from_u8(self.settings.difficulty).unwrap_or(Difficulty::Fast);
        // A fresh run must never inherit the destination of a resumed run.
        #[cfg(feature = "online-server")]
        if self.cloud.resume_code.is_some() {
            self.cloud = Default::default();
        }
        let shared_ext = self.shared_extensions();
        let opening_seed: u64 = rand::random();
        let (stages, score_plans) = if self.settings.game_mode == GameMode::Score {
            // Reproduce the four plans from the opening wave seed without consuming wave RNG.
            let mut terrain_rng = StdRng::seed_from_u64(opening_seed ^ 0x5445_5252_4149_4e53);
            let score_cfg = crate::score_mode::ScoreModeConfig::from_game_config(&self.game_config);
            let snow_allow_fog = self.game_config.boolean(&["stage_mutators", SNOW_SKATING, "allowFog"], false);
            let mut plans = crate::score_mode::build_score_stage_plans(
                &self.stage_mutator_registry,
                snow_allow_fog,
                &score_cfg,
                &mut terrain_rng,
            );
            crate::score_mode::assign_score_stage_themes(&mut plans, &self.game_config, &shared_ext, opening_seed);
            let cfgs = crate::score_mode::build_score_stage_configs(&plans);
            (cfgs, plans)
        } else {
            let mut cfgs = build_configured_run_stages(difficulty, &self.game_config);
            crate::stage::assign_stage_map_themes(&mut cfgs, difficulty, &self.game_config, &shared_ext, opening_seed);
            (cfgs, Vec::new())
        };
        self.swaps.clear();
        self.kicked_identities.clear();
        if self.settings.port.is_some() {
            self.kicked_keys.clear();
        }
        self.vote_kicked_keys.clear();
        self.vote_kicked_identities.clear();
        self.coop_host_kicked_keys.clear();
        self.kick_vote = None;
        self.all_offline_since = None;
        self.used_mower_rows = 0;
        self.augment_tiers = std::array::from_fn(|index| {
            if index == 5 {
                3 // Lv.6 fixed Prismatic Hex
            } else {
                roll_augment_tier(&mut rng, &self.game_config)
            }
        });
        for member in self.members.iter_mut().flatten() {
            member.notice = None;
            member.progress = Some(PlayerProgress::default());
            member.claimed_level = 1;
            member.stage_sun_budget = 0;
            member.draft_sun_spent = 0;
            member.plant_reroll_tiers = [0; 3];
            member.plant_reroll_seq = 0;
            member.free_reroll_charges = 0;
            member.personal_corruptions.clear();
            member.prep_ready = false;
            member.rush_capsules.clear();
            member.last_rush_seq = 0;
            member.last_score_kill_seq = 0;
            member.last_score_hoard_seq = 0;
            member.seat_output_score = 0;
            member.pending_wallet_carryover = 0;
            member.pending_plant_refund_sun = 0;
            member.transition_ledger = None;
            member.stage_recycle_reported = None;
            member.endless_max_batch = 0;
        }
        #[cfg(feature = "online-server")]
        if self.stats_tx.is_some() {
            let coop = self.members.iter().flatten().filter(|m| m.partner.as_ref().is_some_and(|p| !p.coop_departed)).count();
            let mut stats_event = crate::stats::MatchStatsEvent::new(
                now, self.game_config.hash(), self.settings.difficulty, coop,
                std::array::from_fn(|i| self.members.get(i).is_some_and(Option::is_some)),
            );
            stats_event.is_score_mode = self.settings.game_mode == GameMode::Score;
            self.stats = Some(Box::new(stats_event));
        }
        #[cfg(feature = "online-server")]
        self.start_speedrun(now);
        let mut fresh = self.fresh_run(stages, difficulty, shared_ext);
        fresh.score_plans = score_plans;
        #[cfg(feature = "online-server")]
        {
            fresh.stats_match_id = self.stats.as_ref().map(|s| s.id);
        }
        self.run = Some(fresh);
        self.prepare_stage(now, true, opening_seed);
        Ok(())
    }

    fn fresh_run(
        &self,
        stages: Vec<StageConfig>,
        difficulty: Difficulty,
        extensions: Extensions,
    ) -> RunState {
        RunState {
            wave_seed: 0,
            #[cfg(feature = "online-server")]
            cloud: cloud_save::RunCloud::new(
                self.cloud
                    .binding
                    .as_ref()
                    .is_some_and(|b| !b.finalized && !b.write_token.is_empty()),
            ),
            extensions,
            stages,
            team_pact_stats: vec![],
            active_enemy_hexes: Vec::new(),
            enemy_hex_vote: None,
            enemy_hex_tier: None,
            initial_multiplayer: self.members.iter().flatten().count() > 1,
            weather: Default::default(),
            mutators: StageMutators::new(&self.stage_mutator_registry, difficulty),
            results: RunResults::new(self.members.iter().enumerate().filter_map(|(index, member)| {
                member.as_ref().map(|member| (index + 1, member.name.clone(), member.results_capable))
            })),
            stage_index: 0,
            seats: std::array::from_fn(|_| None),
            yeti_spawned: 0,
            yeti_event: None,
            yeti_killed_this_stage: false,
            stage_participants: 0,
            lightning_seq: 0,
            snow_ticks: 0,
            snow_columns: 0,
            snow_routes: Vec::new(),
            snow_handoff_elapsed: Duration::ZERO,
            snow_transfers: BTreeMap::new(),
            lightning_remaining: Duration::ZERO,
            last_lightning_tick: None,
            pending_yeti_hexes: 0,
            pending_lightning_hex: None,
            sunflower_survivors: 0,
            pending_sunflower_tier: None,
            boss: None,
            last_boss_tick: None,
            puppeteer: None,
            score_plans: Vec::new(),
            initial_seat_count: self.members.iter().flatten().count().max(1),
            team_public_score: 0,
            departed_seat_score_sum: 0,
            endless_seed: 0,
            endless_remaining_ms: 0,
            last_score_tick: None,
            #[cfg(feature = "online-server")]
            stats_match_id: None,
            score_terminal_finalized: false,
        }
    }

    fn occupied_seats(&self) -> impl DoubleEndedIterator<Item = SeatId> + '_ {
        self.members.iter().enumerate().filter_map(|(index, slot)| slot.as_ref().map(|_| index + 1))
    }

    fn seat_modifiers(&self, seat: SeatId) -> SeatModifiers {
        if self.settings.game_mode == GameMode::Score {
            return SeatModifiers {
                budget_mult: 1.0,
                elite_weight_mult: 1.0,
                bonus_sun: 0,
                seed_cd_reduction: 0.0,
            };
        }
        if let Some(run) = &self.run {
            return run.seats[seat - 1].as_ref().expect("occupied stage seat").modifiers;
        }
        let distance = self.occupied_seats().rev().position(|other| other == seat).expect("occupied room seat");
        self.game_config.seat_modifiers(distance)
    }

    fn prepare_stage(&mut self, now: Instant, is_first_stage: bool, wave_seed: u64) {
        let mut rng = rand::rng();
        let difficulty = Difficulty::from_u8(self.settings.difficulty).unwrap_or(Difficulty::Fast);
        let active_seats: Vec<_> = self.occupied_seats().collect();
        let stage_participants = active_seats.len().max(1);
        let (stage_cfg, yeti_event, pending_yeti, pending_lightning, pending_sunflower) = {
            let run = self.run.as_mut().expect("active run");
            run.results.prepare_stage();
            let mut stage_cfg = run.stages[run.stage_index];
            let score_cfg = crate::score_mode::ScoreModeConfig::from_game_config(&self.game_config);
            if self.settings.game_mode == GameMode::Score {
                run.mutators.active_mutator_id = run
                    .score_plans
                    .get(run.stage_index)
                    .and_then(|p| p.mutator_id.clone());
                run.endless_seed = if run.stage_index == 3 { wave_seed } else { 0 };
                run.endless_remaining_ms = if run.stage_index == 3 {
                    score_cfg.endless_duration_ms
                } else {
                    0
                };
                run.last_score_tick = None;
            } else {
                run.mutators.prepare_stage(
                    &self.stage_mutator_registry,
                    (run.stage_index + 1) as u32,
                    run.stages.len() as u32,
                    stage_cfg.map,
                    self.lightning_night.max_per_run,
                    self.game_config.boolean(&["stage_mutators", SNOW_SKATING, "allowFog"], false),
                    &mut rng,
                );
            }
            let giant_toss_arena = run.mutators.active_mutator_id() == Some(crate::stage::GIANT_TOSS_ARENA);
            let full_pool = run.mutators.active_mutator_id() == Some(FULL_POOL);
            let column_mode = run.mutators.active_mutator_id() == Some(COLUMN_LIKE_YOU_SEE_EM);
            if full_pool {
                stage_cfg.map = StageMap::Pool;
            }
            if column_mode {
                stage_cfg.map = StageMap::Roof;
            }
            let is_boss_stage = self.settings.game_mode != GameMode::Score
                && run.stage_index + 1 == run.stages.len()
                && self.game_config.boolean(&["boss_zomboss", "enabled"], true);
            run.weather = crate::weather::Weather::roll(&self.game_config, run.current_stage().map_theme,
                run.mutators.active_mutator_id() == Some(LIGHTNING_NIGHT), &mut rng);
            run.wave_seed = wave_seed;
            #[cfg(feature = "online-server")]
            run.cloud.reset();
            generate_waves_for_seats(run, &self.game_config, difficulty, self.settings.game_mode, &active_seats, false);
            run.enemy_hex_tier = if self.settings.game_mode == GameMode::Score {
                None
            } else {
                enemy_hex::tier_at(difficulty, &run.stages, run.stage_index)
            };
            run.enemy_hex_vote = None;
            if is_boss_stage {
                stage_cfg.map = StageMap::Roof;
                run.yeti_event = None;
                run.boss = Some(crate::boss_zomboss::BossState::new(
                    &self.game_config,
                    difficulty,
                    stage_participants,
                ));
                run.last_boss_tick = None;
            } else {
                run.boss = None;
                run.last_boss_tick = None;
            }
            let puppeteer_cfg = self.game_config.boss_puppeteer();
            let puppeteer_eligible = self.settings.game_mode == GameMode::Race
                && !is_boss_stage
                && !full_pool
                && puppeteer_cfg.enabled
                && !active_seats.is_empty();
            run.puppeteer = if puppeteer_eligible {
                Some(crate::boss_puppeteer::PuppeteerState::new(
                    active_seats[0],
                    &puppeteer_cfg,
                ))
            } else {
                None
            };
            let yeti_event = if self.settings.game_mode == GameMode::Score {
                if run.stage_index < 3
                    && run.yeti_spawned < score_cfg.yeti_max_per_run
                    && !full_pool
                    && !active_seats.is_empty()
                    && rng.random_bool(0.65)
                {
                    let wave_count = score_cfg.stage_wave_counts[run.stage_index].max(2);
                    let target_seat = active_seats[rng.random_range(0..active_seats.len())];
                    let wave_index = rng.random_range(2..=wave_count);
                    Some(YetiEvent { wave_index, target_seat })
                } else {
                    None
                }
            } else if is_boss_stage || giant_toss_arena || full_pool || column_mode {
                None
            } else {
                roll_yeti_event(
                    &stage_cfg,
                    run.stage_index,
                    run.stages.len(),
                    run.yeti_spawned,
                    &active_seats,
                    &mut rng,
                )
            };
            if yeti_event.is_some() {
                run.yeti_spawned += 1;
            }
            run.yeti_event = yeti_event;
            run.yeti_killed_this_stage = false;
            run.stage_participants = stage_participants;
            run.sunflower_survivors = 0;
            run.lightning_seq = 0;
            run.snow_ticks = 0;
            run.snow_columns = 0;
            run.snow_routes.clear();
            run.snow_handoff_elapsed = Duration::ZERO;
            run.snow_transfers.clear();
            run.lightning_remaining = if run.mutators.active_mutator_id() == Some(SNOW_SKATING) {
                snow_interval(&self.game_config, difficulty)
            } else { self.lightning_night.next_interval() };
            run.last_lightning_tick = None;
            let pending_yeti = std::mem::take(&mut run.pending_yeti_hexes);
            let pending_lightning = std::mem::take(&mut run.pending_lightning_hex);
            let pending_sunflower = run.pending_sunflower_tier.take();
            (stage_cfg, yeti_event, pending_yeti, pending_lightning, pending_sunflower)
        };
        let _ = yeti_event;
        #[cfg(feature = "online-server")]
        if let (Some(stats), Some(run)) = (&mut self.stats, &self.run) {
            let current = run.current_stage();
            let level = crate::stage::effective_map_meta(
                &current,
                run.mutators.active_mutator_id(),
                run.boss.is_some(),
            )
            .id;
            stats.stage(now, level);
        }
        let rows = stage_cfg.map.rows();
        let layout = vec![rows; self.members.len()];
        let extensions = &self.run.as_ref().expect("stage requires an active run").extensions;
        let mut combat = Room::with_game_config(&layout, self.game_config.clone(), extensions).expect("valid stage rows");
        let stage_index = self.run.as_ref().expect("active run").stage_index;
        let score_cfg = crate::score_mode::ScoreModeConfig::from_game_config(&self.game_config);
        let stage_clear_tiers: Vec<u8> = if self.settings.game_mode == GameMode::Score {
            let count = score_cfg.stage_hex_picks[stage_index.min(3)] as usize;
            (0..count)
                .map(|_| roll_augment_tier(&mut rng, &self.game_config))
                .collect()
        } else if is_first_stage {
            Vec::new()
        } else {
            (0..difficulty.stage_clear_augment_picks())
                .map(|_| roll_augment_tier(&mut rng, &self.game_config))
                .collect()
        };
        let yeti_tiers: Vec<u8> = (0..pending_yeti)
            .map(|_| roll_augment_tier(&mut rng, &self.game_config))
            .collect();
        let mut hex_cfg = self.corruption_config();
        let corruption_enabled = hex_cfg.is_enabled(self.settings.game_mode, stage_index);
        let active_global_hexes: Vec<&str> = self
            .run
            .as_ref()
            .map(|r| r.active_enemy_hexes.clone())
            .unwrap_or_default();
        let game_mode = self.settings.game_mode;
        let base_opening_suns: Vec<i32> = (1..=self.members.len())
            .map(|seat| {
                if self.members[seat - 1].is_some() {
                    self.base_stage_opening_sun(seat)
                } else {
                    0
                }
            })
            .collect();
        let peers: Vec<_> = (1..=self.members.len()).map(|seat| self.preview_peers(seat, &hex_cfg)).collect();
        let game_config = self.game_config.clone();
        for (index, slot) in self.members.iter_mut().enumerate() {
            if let Some(member) = slot {
                member.blocked_coin_transfer = None;
                if let Some(mut partner) = member.partner.take_if(|p| p.coop_departed) {
                    preserve_unconfirmed_coin_credits(&mut self.evicted_coin_credits, &mut partner);
                }
                member.loaded = false;
                member.picked = false;
                member.prep_ready = false;
                member.rush_capsules.clear();
                member.last_rush_seq = 0;
                member.last_score_kill_seq = 0;
                member.last_score_hoard_seq = 0;
                member.stage_recycle_reported = None;
                member.endless_max_batch = 0;
                member.loadout_preview = None;
                member.plant_preview = None;
                member.notice = None;
                member.draft_sun_spent = 0;
                member.plant_reroll_seq = 0;
                // NOTE: plant_reroll_tiers is intentionally NOT reset here so Score Mode
                // inherits plant refresh tiers across rounds and stages (P1->P4).
                let progress = member.progress.as_mut().expect("active progress");
                progress.last_kill_sequence = 0;
                let (level, _) = progress.level_and_experience(difficulty);
                if is_first_stage {
                    member.earned_augments.clear();
                    member.personal_corruptions.clear();
                } else {
                    for slot in &member.augments {
                        member.earned_augments.extend(slot.earned());
                    }
                }
                member.augments.clear();
                member.enemy_hex_ready = false;
                member.ice_casts.clear();
                member.charm_kill_xps.clear();
                member.plant_picks = if game_mode == GameMode::Score {
                    score_cfg.stage_plant_picks[stage_index.min(3)]
                } else {
                    difficulty.stage_plant_picks(
                        is_first_stage,
                        level.saturating_sub(member.claimed_level) as u8,
                    )
                };
                let base_sun = base_opening_suns[index];
                let carried_reserve_sun = if game_mode == GameMode::Score {
                    member
                        .earned_augments
                        .iter()
                        .filter(|h| h.id == "reserve")
                        .fold(0i32, |acc, h| {
                            acc.saturating_add(hex_cfg.reserve_score_stage_sun(&game_config, h.tier))
                        })
                } else {
                    let cap = game_config.int(&["openingSun", "hexCap"], 175, 0, 2000);
                    member
                        .earned_augments
                        .iter()
                        .filter(|h| h.id == "reserve")
                        .fold(0i32, |acc, h| {
                            let (def, key) = match h.tier {
                                1 => (25, "1"),
                                2 => (50, "2"),
                                3 => (100, "3"),
                                _ => return acc,
                            };
                            acc.saturating_add(game_config.int(
                                &["perks", "reserve", "qualityPercents", key],
                                def,
                                0,
                                2000,
                            ))
                        })
                        .min(cap)
                };
                if game_mode == GameMode::Score {
                    if is_first_stage {
                        member.stage_sun_budget = score_cfg.opening_sun.saturating_add(carried_reserve_sun)
                            .min(MAX_SCORE_SUN_BUDGET);
                        member.free_reroll_charges = 0;
                    } else {
                        let has_sun_compound = member
                            .earned_augments
                            .iter()
                            .any(|h| h.id == crate::score_mode::HEX_SCORE_SUN_COMPOUND);
                        let shortage_pen = hex_cfg.supply_shortage_penalty(&member.personal_corruptions);
                        let ledger = crate::score_mode::compute_transition_ledger(
                            member.pending_wallet_carryover,
                            has_sun_compound,
                            member.pending_plant_refund_sun,
                            shortage_pen,
                            carried_reserve_sun,
                            &score_cfg,
                        );
                        member.stage_sun_budget = ledger.total_next_sun;
                        let has_frugal = member
                            .earned_augments
                            .iter()
                            .any(|h| h.id == crate::score_mode::HEX_SCORE_FRUGAL_REROLL);
                        member.free_reroll_charges = if has_frugal {
                            score_cfg.frugal_reroll_charges_per_stage
                        } else {
                            0
                        };
                    }
                    member.pending_wallet_carryover = 0;
                    member.pending_plant_refund_sun = 0;
                    member.transition_ledger = None;
                } else {
                    member.stage_sun_budget = hex_cfg.clamp_opening_sun(base_sun, &member.personal_corruptions);
                    member.free_reroll_charges = 0;
                }
                let projected_sun = if game_mode == GameMode::Score {
                    member.stage_sun_budget
                } else {
                    hex_cfg.clamp_opening_sun(base_sun.saturating_add(carried_reserve_sun), &member.personal_corruptions)
                };
                hex_cfg.current = hex_cfg.resolve(&member.personal_corruptions);
                hex_cfg.peers.clone_from(&peers[index]);
                let held_mask = hex_cfg.current.mask;
                let mut push_slot = |tier: u8, source: AugmentSource, rng: &mut rand::rngs::ThreadRng| {
                    let slots = hex_cfg.roll_initial_slots(
                        tier,
                        corruption_enabled,
                        game_mode,
                        projected_sun,
                        held_mask,
                        &active_global_hexes,
                        rng,
                    );
                    member.augments.push(AugmentSlot {
                        tier,
                        source,
                        draft: AugmentDraft {
                            slots,
                            ..AugmentDraft::default()
                        },
                    });
                };
                if game_mode == GameMode::Score {
                    if is_first_stage {
                        member.has_colony_resonance = false;
                        member.has_absolute_zero = false;
                        member.has_glacial_epoch = false;
                        member.claimed_level = 1;
                    }
                    for &tier in &stage_clear_tiers {
                        push_slot(tier, AugmentSource::StageClear, &mut rng);
                    }
                    for &tier in &yeti_tiers {
                        push_slot(tier, AugmentSource::Yeti, &mut rng);
                    }
                } else if is_first_stage {
                    member.has_colony_resonance = false;
                    member.has_absolute_zero = false;
                    member.has_glacial_epoch = false;
                    member.claimed_level = 1;
                    push_slot(self.augment_tiers[0], AugmentSource::StageClear, &mut rng);
                } else {
                    for &tier in &stage_clear_tiers {
                        push_slot(tier, AugmentSource::StageClear, &mut rng);
                    }
                    for lvl in (member.claimed_level + 1)..=level {
                        let tier = self
                            .augment_tiers
                            .get(lvl - 1)
                            .copied()
                            .unwrap_or_else(|| roll_augment_tier(&mut rng, &self.game_config));
                        push_slot(tier, AugmentSource::LevelUp, &mut rng);
                    }
                    member.claimed_level = level;
                    for &tier in &yeti_tiers {
                        push_slot(tier, AugmentSource::Yeti, &mut rng);
                    }
                    if let Some(tier) = pending_lightning {
                        push_slot(tier, AugmentSource::Lightning, &mut rng);
                    }
                    if let Some(tier) = pending_sunflower {
                        push_slot(tier, AugmentSource::Sunflower, &mut rng);
                    }
                }
            } else {
                combat.remove_seat(index + 1).expect("known seat");
            }
        }
        self.match_id += 1;
        self.ice_cast_receipts.clear();
        self.charm_kill_xp_receipts.clear();
        self.mowing_seats.fill(None);
        self.combat = Some(combat);
        self.kick_vote = None;
        self.phase = Phase::Loading {
            remaining: LOAD_TIMEOUT,
            last_tick: now,
        };
    }

    fn has_next_stage(&self) -> bool {
        self.run
            .as_ref()
            .is_some_and(|run| run.stage_index + 1 < run.stages.len())
    }

    fn advance_to_next_stage(&mut self, now: Instant) {
        if let Some(run) = &mut self.run {
            run.stage_index += 1;
        }
        self.prepare_stage(now, false, rand::random());
    }

    #[cfg(feature = "online-server")]
    pub(crate) fn end_stats(&mut self, now: Instant, reason: &'static str) {
        if let (Some(mut event), Some(tx)) = (self.stats.take(), &self.stats_tx) {
            event.finish(now, reason, self.combat.as_ref());
            if tx.try_send(event).is_err() {
                crate::stats::report_drop();
            }
        }
    }

    fn return_to_waiting(&mut self, release_offline: bool, now: Instant) {
        #[cfg(feature = "online-server")]
        self.end_stats(now, "abandon");
        for slot in &mut self.members {
            if let Some(member) = slot {
                if release_offline && !member.host && !member.online() {
                    preserve_unconfirmed_coin_credits(&mut self.evicted_coin_credits, member);
                    *slot = None;
                } else {
                    member.blocked_coin_transfer = None;
                    if let Some(mut partner) = member.partner.take_if(|p| p.coop_departed) {
                        preserve_unconfirmed_coin_credits(&mut self.evicted_coin_credits, &mut partner);
                    }
                    // A disconnect during the run (including results) has no lobby deadline.
                    if self.settings.port.is_none() {
                        if let Some(player) = member.partner.as_deref_mut() {
                            player.hosted_resume_until = (!player.online()).then_some(now + WAITING_RESERVATION);
                        }
                        member.hosted_resume_until = (!member.online()).then_some(now + WAITING_RESERVATION);
                    }
                    member.ready = false;
                    member.loaded = false;
                    member.picked = false;
                    member.prep_ready = false;
                    member.kick_vote_cooldown_until = None;
                    member.rush_capsules.clear();
                    member.last_rush_seq = 0;
                    member.last_score_kill_seq = 0;
                    member.last_score_hoard_seq = 0;
                    member.seat_output_score = 0;
                    member.pending_wallet_carryover = 0;
                    member.pending_plant_refund_sun = 0;
                    member.transition_ledger = None;
                    member.stage_recycle_reported = None;
                    member.endless_max_batch = 0;
                    member.augments.clear();
                    member.earned_augments.clear();
                    member.has_colony_resonance = false;
                    member.has_absolute_zero = false;
                    member.has_glacial_epoch = false;
                    member.ice_casts.clear();
                member.charm_kill_xps.clear();
                    member.claimed_level = 1;
                    member.plant_picks = 0;
                    member.stage_sun_budget = 0;
                    member.draft_sun_spent = 0;
                    member.plant_reroll_tiers = [0; 3];
                    member.plant_reroll_seq = 0;
                    member.free_reroll_charges = 0;
                    member.personal_corruptions.clear();
                    member.progress = None;
                }
            }
        }
        self.swaps.clear();
        self.combat = None;
        self.ice_cast_receipts.clear();
        self.charm_kill_xp_receipts.clear();
        #[cfg(feature = "online-server")]
        { self.speedrun.active = None; }
        self.run = None;
        self.augment_tiers = [0; 6];
        self.used_mower_rows = 0;
        self.mowing_seats.fill(None);
        self.kick_vote = None;
        self.all_offline_since = None;
        self.vote_kicked_keys.clear();
        self.vote_kicked_identities.clear();
        self.coop_host_kicked_keys.clear();
        self.phase = Phase::Waiting;
        if self.settings.port.is_none() {
            self.promote_host();
        }
    }

    fn begin_pending_battle(&mut self, now: Instant) {
        if self.phase == Phase::Choosing
            && self
                .members
                .iter()
                .flatten()
                .all(|member| member.online() && member.picked)
        {
            if self.settings.game_mode == GameMode::Score {
                #[cfg(feature = "online-server")]
                if self.cloud.binding.is_none()
                    && self.cloud.pending_resume.is_none()
                    && let Some(run) = &mut self.run
                {
                    run.cloud.run_id.clear();
                    run.cloud.restored = false;
                }
                for member in self.members.iter_mut().flatten() {
                    member.prep_ready = false;
                }
                self.phase = Phase::Prep;
                return;
            }
            if let Some(run) = &mut self.run {
                #[cfg(feature = "online-server")]
                if self.cloud.binding.is_none() && self.cloud.pending_resume.is_none() {
                    run.cloud.run_id.clear();
                    run.cloud.restored = false;
                }
                run.stage_participants = self.members.iter().flatten().count().max(1);
                run.last_lightning_tick = Some(now);
                if let Some(puppeteer) = &mut run.puppeteer {
                    puppeteer.activate();
                }
            }
            self.phase = Phase::Playing;
            #[cfg(feature = "online-server")]
            {
                self.cloud.pending_resume = None;
                if let Some(run) = &mut self.speedrun.active { run.begin_combat(now); }
            }
        } else if self.phase == Phase::Prep
            && self
                .members
                .iter()
                .flatten()
                .all(|member| member.online() && member.prep_ready)
        {
            if let Some(run) = &mut self.run {
                run.stage_participants = self.members.iter().flatten().count().max(1);
                // Prep time must never shorten the first combat interval.
                if run.mutators.active_mutator_id() == Some(LIGHTNING_NIGHT) {
                    run.lightning_remaining = self.lightning_night.next_interval();
                }
                run.last_lightning_tick = Some(now);
                run.last_score_tick = Some(now);
            }
            self.phase = Phase::Playing;
            #[cfg(feature = "online-server")]
            if let Some(run) = &mut self.speedrun.active { run.begin_combat(now); }
        }
    }

    fn leave(&mut self, seat: SeatId, now: Instant) {
        // Removing the last board can satisfy all_lawns_cleared vacuously.
        #[cfg(feature = "online-server")]
        if self.members.iter().flatten().count() == 1 || self.member(seat).partner.is_some()
            || matches!(self.phase, Phase::Loading { .. } | Phase::Choosing | Phase::Prep)
        {
            let expired = self.member(seat).hosted_resume_until.is_some_and(|t| now >= t);
            self.end_stats(now, if expired { "disconnect" } else { "abandon" });
        }
        if self.combat.is_some() && self.member(seat).partner.is_some() {
            // End the run and release the Board, keeping the partner's login in this room.
            self.return_to_waiting(false, now);
        }
        // When all lawns already reported CLEAR, leaving can legitimately
        // complete a pending snow handoff. Never replace a missing CLEAR.
        let needs_clear = self.phase == Phase::Playing
            && self.combat.as_ref().is_some_and(|room| !room.all_lawns_cleared());
        self.remove_member(seat, now);
        if self.phase == Phase::Playing
            && (self.members.iter().all(Option::is_none)
                || (needs_clear && self.combat.as_ref().is_some_and(Room::all_lawns_cleared)))
        {
            // Removing a board can vacuously clear the last wave. This is not a played victory.
            self.finish(now, 'A');
            return;
        }
        if matches!(self.phase, Phase::Loading { .. } | Phase::Choosing | Phase::Prep) {
            self.return_to_waiting(false, now);
        } else if self.combat.is_some() {
            self.update_result(now);
            self.update_defeat_report(now);
        }
    }

    fn remove_member(&mut self, seat: SeatId, now: Instant) {
        let mut member = self.members[seat - 1].take();
        // Only removing a primary lawn disqualifies a live run. Keep a completed
        // victory frozen even if somebody leaves the results screen early.
        #[cfg(feature = "online-server")]
        if member.is_some()
            && (matches!(self.phase, Phase::Loading { .. } | Phase::Choosing | Phase::Prep | Phase::Playing)
                || (matches!(self.phase, Phase::Finished { result: 'V', .. }) && self.has_next_stage()))
        {
            self.speedrun.active = None;
        }
        if let Some(run) = &mut self.run {
            run.snow_routes.retain(|&(source, target)| source != seat && target != seat);
            run.snow_transfers.retain(|&(_, source, _), transfer| source != seat && transfer.target != seat);
        }
        self.handoff_puppeteer_on_seat_removed(seat);
        // A promoted partner moves with its own credits. Only the removed owner is archived.
        if self.phase == Phase::Waiting && let Some(mut partner) = member.as_mut().and_then(|m| m.partner.take()) {
            if !partner.online() {
                partner.disconnected_at = Some(now);
                if self.settings.port.is_none() {
                    partner.hosted_resume_until.get_or_insert(now + WAITING_RESERVATION);
                }
            }
            partner.observer_origin = None;
            self.members[seat - 1] = Some(*partner);
        }
        if let Some(mut removed) = member {
            preserve_unconfirmed_coin_credits(&mut self.evicted_coin_credits, &mut removed);
        }
        self.advance_mowers(seat, MAX_MOWER_MASK);
        self.clear_swap_for(seat);
        if !matches!(self.phase, Phase::Loading { .. } | Phase::Choosing | Phase::Prep)
            && let Some(combat) = &mut self.combat
        {
            combat.remove_seat(seat).expect("known seat");
            if self.run.as_ref().is_some_and(|run| run.snow_routes.is_empty()) {
                combat.set_snow_handoff_pending(false);
            }
        }
    }

    fn handoff_puppeteer_on_seat_removed(&mut self, removed_seat: SeatId) {
        let eligible_remaining: Vec<SeatId> = self
            .members
            .iter()
            .enumerate()
            .filter_map(|(i, slot)| {
                let s = i + 1;
                let cleared = self.phase == Phase::Playing
                    && self.combat.as_ref().is_some_and(|c| c.is_seat_cleared(s));
                (slot.is_some() && !cleared).then_some(s)
            })
            .collect();
        if let Some(puppeteer) = self.run.as_mut().and_then(|run| run.puppeteer.as_mut()) {
            puppeteer.on_seat_removed(removed_seat, &eligible_remaining);
        }
    }

    fn advance_mowers(&mut self, seat: SeatId, rows: u8) {
        let previous = self.members[..seat - 1]
            .iter()
            .rposition(Option::is_some)
            .map(|index| index + 1);
        for (slot, owner) in self.mowing_seats.iter_mut().enumerate() {
            if rows & (1 << slot) != 0 && *owner == Some(seat) {
                *owner = previous;
            }
        }
    }

    fn update_result(&mut self, now: Instant) {
        if self.phase == Phase::Playing {
            let result = match self.combat.as_ref().expect("active match").status() {
                MatchStatus::Running => return,
                MatchStatus::Victory => 'V',
                MatchStatus::Defeat => 'D',
            };
            self.finish(now, result);
        }
    }

    fn promote_host(&mut self) {
        if self.host_seat().is_none()
            && let Some(seat) = self
                .seat_matching(Member::online)
                .or_else(|| self.seat_matching(|_| true))
        {
            self.member_mut(seat).host = true;
        }
    }

    fn finish(&mut self, now: Instant, result: char) {
        let is_score = self.settings.game_mode == GameMode::Score;
        let score_cfg = crate::score_mode::ScoreModeConfig::from_game_config(&self.game_config);
        if is_score {
            for member in self.members.iter_mut().flatten() {
                member.rush_capsules.clear();
            }
            if result == 'V'
                && let Some(run) = &mut self.run
            {
                let bonus = score_cfg.stage_clear_bonus[run.stage_index.min(3)];
                run.team_public_score = run.team_public_score.saturating_add(bonus);
                if run.stage_index + 1 >= run.stages.len() {
                    let remaining_mowers = i64::from(7u32.saturating_sub(self.used_mower_rows.count_ones()));
                    run.team_public_score = run
                        .team_public_score
                        .saturating_add(remaining_mowers.saturating_mul(score_cfg.mower_bonus_per_slot));
                }
            }
        }
        let combat = self.combat.as_mut().expect("active match");
        combat.close_pending_gifts();
        self.run.as_mut().expect("active run").results.count_confirmed_support(combat);
        if result == 'V' {
            let active_mask = self.members.iter().enumerate().fold(0u8, |mask, (index, member)| {
                mask | if member.is_some() { 1 << index } else { 0 }
            });
            for member in self.members.iter_mut().flatten() {
                member
                    .progress
                    .as_mut()
                    .expect("active match")
                    .commit_victory();
            }
            if let Some(run) = &mut self.run {
                if run.yeti_killed_this_stage {
                    run.pending_yeti_hexes = run.pending_yeti_hexes.saturating_add(1);
                }
                if !is_score && run.mutators.active_mutator_id() == Some(LIGHTNING_NIGHT) {
                    run.pending_lightning_hex = self.lightning_night.reward_tier;
                }
                if !is_score && run.mutators.active_mutator_id() == Some(PROTECT_SUNFLOWER) {
                    let survivors = (run.sunflower_survivors & active_mask).count_ones() as usize;
                    let losses = run.stage_participants.saturating_sub(survivors);
                    let tier = 3usize.saturating_sub(losses) as u8;
                    run.pending_sunflower_tier = (tier > 0).then_some(tier);
                }
            }
        }
        let scene = if result == 'D' {
            self.combat.as_ref().and_then(Room::defeat_zombie).map(|(seat, kind, row)| DefeatScene {
                seat, kind, row, until: now + DEFEAT_SCENE_DISPLAY,
            })
        } else {
            None
        };
        let has_scene = scene.is_some();
        let results = &mut self.run.as_mut().expect("active run").results;
        let negotiated = results.use_enhanced_finish();
        results.defeat_scene = scene;
        let clear_display = if is_score {
            Duration::from_millis(score_cfg.stage_clear_transition_ms)
        } else {
            STAGE_CLEAR_DISPLAY
        };
        let (display, report) = match (negotiated || has_scene, result) {
            (true, 'V') if self.has_next_stage() => (clear_display, Some(FinishReport::StageClear)),
            (true, 'V') => (RUN_RESULTS_DISPLAY, Some(FinishReport::Terminal)),
            (true, 'D') => {
                let seats = self.result_capable_online_seats();
                if has_scene {
                    (DEFEAT_SCENE_DISPLAY + RUN_RESULTS_DISPLAY, Some(FinishReport::DefeatPending {
                        damage_until: now + DEFEAT_REPORT_WINDOW, seats,
                    }))
                } else if seats == 0 {
                    (RUN_RESULTS_DISPLAY, Some(FinishReport::Terminal))
                } else {
                    let until = now + DEFEAT_REPORT_WINDOW;
                    (DEFEAT_REPORT_WINDOW + RUN_RESULTS_DISPLAY, Some(FinishReport::DefeatPending { damage_until: until, seats }))
                }
            }
            _ => (FINISH_DISPLAY, None),
        };
        self.run.as_mut().expect("active run").results.finish = report;
        self.kick_vote = None;
        self.all_offline_since = None;
        self.phase = Phase::Finished {
            until: now + display,
            result,
        };
        let defer_score_defeat = is_score
            && result == 'D'
            && matches!(report, Some(FinishReport::DefeatPending { .. }));
        if !defer_score_defeat {
            if is_score && result == 'D'
                && let Some(run) = &mut self.run
            {
                run.score_terminal_finalized = true;
            }
            #[cfg(feature = "online-server")]
            self.finish_speedrun_stage(now, result);
            #[cfg(feature = "online-server")]
            if !self.is_empty() && (result == 'D' || (result == 'V' && !self.has_next_stage())) {
                self.cloud
                    .finalize(if result == 'D' { "defeat" } else { "victory" });
            }
            #[cfg(feature = "online-server")]
            if result == 'V' && self.has_next_stage() {
                if let Some(stats) = &mut self.stats {
                    stats.end_stage(now, "win", self.combat.as_ref());
                }
            } else {
                self.end_stats(now, match result {
                    'V' => "win",
                    'D' => "lose",
                    'A' => "disconnect",
                    _ => "error",
                });
            }
        }
    }

    fn tick_score_mode(&mut self, now: Instant) {
        if self.settings.game_mode != GameMode::Score || self.phase != Phase::Playing {
            return;
        }
        let all_online = self.members.iter().flatten().all(Member::online);
        let paused = !all_online || self.combat.as_ref().is_none_or(Room::is_paused);
        let prev = self.run.as_mut().and_then(|run| run.last_score_tick.replace(now));
        if paused {
            return;
        }
        let Some(prev) = prev else {
            return;
        };
        let elapsed_ms = now.saturating_duration_since(prev).as_millis() as u64;
        if elapsed_ms == 0 {
            return;
        }
        for member in self.members.iter_mut().flatten() {
            crate::score_mode::tick_capsules(&mut member.rush_capsules, elapsed_ms);
        }
        let endless_finished = if let Some(run) = &mut self.run
            && run.stage_index == 3
        {
            run.endless_remaining_ms = run.endless_remaining_ms.saturating_sub(elapsed_ms);
            run.endless_remaining_ms == 0
        } else {
            false
        };
        if endless_finished {
            self.finish(now, 'V');
        }
    }

    pub(super) fn append_score_sync_lines(&self, seat: Option<SeatId>, reply: &mut String) {
        use std::fmt::Write as _;
        let Some(run) = &self.run else {
            return;
        };
        if self.phase == Phase::Prep {
            let mut ready_count = 0usize;
            let mut total_count = 0usize;
            let mut ready_mask = 0u8;
            for (idx, slot) in self.members.iter().enumerate() {
                if let Some(m) = slot {
                    total_count += 1;
                    if m.prep_ready {
                        ready_count += 1;
                        ready_mask |= 1 << idx;
                    }
                }
            }
            let self_ready = seat
                .and_then(|s| self.members.get(s - 1).and_then(Option::as_ref))
                .is_some_and(|m| m.prep_ready);
            let _ = writeln!(
                reply,
                "PREP {} {} {} {} {}",
                self.match_id,
                ready_count,
                total_count,
                u8::from(self_ready),
                ready_mask
            );
        }
        if run.stage_index == 3 {
            let _ = writeln!(
                reply,
                "ENDLESS {} {} {}",
                self.match_id, run.endless_seed, run.endless_remaining_ms
            );
        }
        if let Some(s) = seat
            && self.phase == Phase::Playing
            && let Some(member) = self.members.get(s - 1).and_then(Option::as_ref)
        {
            let visible_caps =
                &member.rush_capsules[..member.rush_capsules.len().min(MAX_RUSH_CAPSULES)];
            let total_bp = crate::score_mode::total_multiplier_bp(visible_caps);
            let _ = write!(
                reply,
                "RUSH_STATE {} {} {}",
                self.match_id,
                total_bp,
                visible_caps.len()
            );
            for c in visible_caps {
                let _ = write!(reply, " {}:{}", c.mult_bp, c.remaining_ms);
            }
            reply.push('\n');
        }
        let mut seat_scores: Vec<i64> = self
            .members
            .iter()
            .flatten()
            .map(|m| m.seat_output_score)
            .collect();
        if run.departed_seat_score_sum > 0 {
            seat_scores.push(run.departed_seat_score_sum);
        }
        let raw_total = run
            .team_public_score
            .saturating_add(seat_scores.iter().copied().fold(0i64, i64::saturating_add));
        let normalized = crate::score_mode::normalized_rank_score(
            run.team_public_score,
            &seat_scores,
            run.initial_seat_count,
        );
        let _ = write!(
            reply,
            "SCORE {} {} {} {}",
            self.match_id, run.team_public_score, normalized, raw_total
        );
        for slot in &self.members {
            let score = slot.as_ref().map_or(0, |m| m.seat_output_score);
            let _ = write!(reply, " {score}");
        }
        reply.push('\n');
        if (matches!(run.results.finish, Some(FinishReport::StageClear))
            || (matches!(self.phase, Phase::Finished { result: 'V', .. }) && self.has_next_stage()))
            && let Some(next_plan) = run.score_plans.get(run.stage_index + 1)
        {
            let _ = writeln!(
                reply,
                "NEXT_STAGE {} {} {}",
                self.match_id,
                next_plan.map as u8,
                next_plan.mutator_id.as_deref().unwrap_or("-")
            );
            if let Some(s) = seat
                && let Some(member) = self.members.get(s - 1).and_then(Option::as_ref)
                && let Some(ledger) = member.transition_ledger
            {
                let _ = writeln!(
                    reply,
                    "SCORE_LEDGER {} {} {} {} {} {} {}",
                    self.match_id,
                    ledger.wallet_carryover,
                    ledger.interest_sun,
                    ledger.plant_refund_sun,
                    ledger.transition_supply_sun,
                    ledger.reserve_sun,
                    ledger.total_next_sun
                );
            }
        }
    }

    fn tick_stage_weather(&mut self, now: Instant) {
        if self.phase != Phase::Playing {
            return;
        }
        let all_online = self.members.iter().flatten().all(Member::online);
        let paused = !all_online || self.combat.as_ref().is_none_or(Room::is_paused);
        let Some(run) = &mut self.run else {
            return;
        };
        let snow = run.mutators.active_mutator_id() == Some(SNOW_SKATING);
        let hijack_lightning = run.boss.as_ref().is_some_and(|boss| {
            boss.hijack_remaining_ms > 0 && boss.hijack_mutator == LIGHTNING_NIGHT
        });
        if !snow && !hijack_lightning && run.mutators.active_mutator_id() != Some(LIGHTNING_NIGHT) {
            run.last_lightning_tick = None;
            return;
        }
        let prev = run.last_lightning_tick.replace(now);
        if hijack_lightning && prev.is_none() && !snow && run.mutators.active_mutator_id() != Some(LIGHTNING_NIGHT) {
            run.lightning_remaining = self.lightning_night.next_interval();
        }
        if paused {
            return;
        }
        let Some(prev) = prev else {
            return;
        };
        let elapsed = now.saturating_duration_since(prev);
        if snow && run.snow_ticks == 0 && run.lightning_seq > 0 {
            let event = run.lightning_seq;
            let columns = run.snow_columns;
            let transfers = &run.snow_transfers;
            // A completed edge is closed in the next STAGE snapshot, even if a
            // client missed SNOWSENT or restored its local reservation on reconnect.
            run.snow_routes.retain(|&(source, target)| (0..9u8).any(|column| {
                columns & (1 << column) != 0 &&
                    transfers.get(&(event, source, column))
                        .is_none_or(|transfer| !transfer.acknowledged || transfer.target != target)
            }));
            if !run.snow_routes.is_empty() {
                run.snow_handoff_elapsed = run.snow_handoff_elapsed.saturating_add(elapsed);
                if run.snow_handoff_elapsed < SNOW_HANDOFF_TIMEOUT {
                    return;
                }
                // Cancel outstanding edges just like a departure. An upload arriving
                // after cancellation cannot be redirected or applied a second time.
                run.snow_routes.clear();
            }
            run.snow_transfers.retain(|&(sequence, _, _), transfer| sequence == event && transfer.acknowledged);
            if let Some(combat) = self.combat.as_mut() {
                combat.set_snow_handoff_pending(false);
                if combat.status() == MatchStatus::Victory {
                    self.update_result(now);
                    return;
                }
            }
        }
        if elapsed >= run.lightning_remaining {
            if snow {
                if run.snow_ticks == 0 {
                    let duration = self.game_config.int(&["stage_mutators", SNOW_SKATING, "durationSeconds"], 5, 1, 30);
                    run.snow_ticks = duration as u32 * 100;
                    run.lightning_seq = run.lightning_seq.saturating_add(1);
                    run.lightning_remaining = Duration::from_secs(duration as u64);
                } else {
                    run.snow_ticks = 0;
                    run.snow_columns = snow_slide_columns(&self.game_config);
                    run.snow_handoff_elapsed = Duration::ZERO;
                    let seats: Vec<_> = self.members.iter().enumerate()
                        .filter_map(|(i, member)| member.is_some().then_some(i + 1)).collect();
                    run.snow_routes = seats.windows(2).map(|pair| (pair[0], pair[1])).collect();
                    if let Some(combat) = self.combat.as_mut() {
                        combat.set_snow_handoff_pending(!run.snow_routes.is_empty());
                    }
                    let difficulty = Difficulty::from_u8(self.settings.difficulty).unwrap_or(Difficulty::Fast);
                    run.lightning_remaining = snow_interval(&self.game_config, difficulty)
                        .saturating_sub(Duration::from_secs(self.game_config.int(&["stage_mutators", SNOW_SKATING, "durationSeconds"], 5, 1, 30) as u64));
                }
            } else {
                run.lightning_seq = run.lightning_seq.saturating_add(1);
                run.lightning_remaining = self.lightning_night.next_interval();
            }
        } else {
            run.lightning_remaining -= elapsed;
        }
    }

    fn tick_boss(&mut self, now: Instant) {
        if self.phase != Phase::Playing {
            return;
        }
        let all_online = self.members.iter().flatten().all(Member::online);
        let paused = !all_online || self.combat.as_ref().is_none_or(Room::is_paused);
        let Some(run) = &mut self.run else {
            return;
        };
        let Some(boss) = &mut run.boss else {
            return;
        };
        let prev = run.last_boss_tick.replace(now);
        if paused {
            return;
        }
        let Some(prev) = prev else {
            return;
        };
        let elapsed = now.saturating_duration_since(prev);
        let mut rng = rand::rng();
        boss.tick(elapsed, run.stage_participants, &mut rng);
    }

    #[cfg(feature = "online-server")]
    pub(super) fn phase_label(&self) -> &'static str {
        match self.phase {
            Phase::Waiting => "waiting",
            Phase::Loading { .. } => "loading",
            Phase::Choosing => "choosing",
            Phase::Prep => "prep",
            Phase::Playing => "playing",
            Phase::Finished { .. } => "finished",
            Phase::Closed => "closed",
        }
    }

    #[cfg(feature = "online-server")]
    pub(crate) fn room_id(&self) -> &str {
        &self.id
    }

    #[cfg(feature = "online-server")]
    pub(crate) fn connection_role(&self, connection: u64) -> &'static str {
        if self.connection_seat(connection).is_some() {
            "player"
        } else if self.partner_connection_seat(connection).is_some() {
            "partner"
        } else if self.observer_connection(connection).is_some() {
            "observer"
        } else {
            "none"
        }
    }

    pub fn tick(&mut self, now: Instant) {
        self.tick_room(now);
        self.update_coop(now);
    }

    fn tick_room(&mut self, now: Instant) {
        if self.phase == Phase::Closed {
            return;
        }
        if self.settings.port.is_some() && self.host_seat().is_none() && now >= self.host_deadline {
            self.phase = Phase::Closed;
            return;
        }
        self.tick_observers(now);
        #[cfg(feature = "online-server")]
        let phase_label = self.phase_label();
        for seat in 1..=self.members.len() {
            if let Some(member) = &self.members[seat - 1] {
                let silence = member.last_traffic + HEARTBEAT;
                if member.online() && now >= silence {
                    self.mark_offline(seat, silence);
                    #[cfg(feature = "online-server")]
                    if self.settings.port.is_none() {
                        eprintln!(
                            "pvz-relay-server room offline room={} seat={seat} role=player phase={phase_label} reason=heartbeat_timeout",
                            self.id
                        );
                    }
                }
            }
        }
        for (idx, slot) in self.members.iter_mut().enumerate() {
            let Some(partner) = slot.as_mut().and_then(|member| member.partner.as_deref_mut()) else {
                continue;
            };
            let silence = partner.last_traffic + HEARTBEAT;
            if partner.online() && now >= silence {
                partner.connection = None;
                partner.disconnected_at = Some(silence);
                if self.phase == Phase::Waiting && self.settings.port.is_none() {
                    partner.hosted_resume_until = Some(silence + WAITING_RESERVATION);
                }
                #[cfg(feature = "online-server")]
                if self.settings.port.is_none() {
                    let seat = idx + 1;
                    eprintln!(
                        "pvz-relay-server room offline room={} seat={seat} role=partner phase={phase_label} reason=heartbeat_timeout",
                        self.id
                    );
                }
                #[cfg(not(feature = "online-server"))]
                let _ = idx;
            }
        }
        self.tick_enemy_hex(now);
        self.tick_stage_weather(now);
        self.tick_boss(now);
        self.tick_score_mode(now);
        self.update_defeat_report(now);
        if self.settings.port.is_none() {
            self.tick_hosted(now);
            return;
        }
        match self.phase {
            Phase::Waiting => {
                for seat in 1..=self.members.len() {
                    if let Some(member) = &self.members[seat - 1]
                        && member.expired(now, WAITING_RESERVATION)
                    {
                        if member.host {
                            self.phase = Phase::Closed;
                            return;
                        }
                        self.remove_member(seat, now);
                    }
                }
            }
            Phase::Loading { .. } | Phase::Choosing | Phase::Prep | Phase::Playing => {
                self.tick_active_match_offline(now);
            }
            Phase::Finished { until, result } => {
                if self
                    .members
                    .iter()
                    .flatten()
                    .any(|member| member.host && member.expired(now, MATCH_RESERVATION))
                {
                    self.phase = Phase::Closed;
                    return;
                }
                if now >= until {
                    if result == 'V' && self.has_next_stage() {
                        self.advance_to_next_stage(now);
                    } else {
                        self.return_to_waiting(true, now);
                    }
                }
            }
            Phase::Closed => {}
        }
    }

    fn tick_hosted(&mut self, now: Instant) {
        self.kicked_keys.retain(|_, expires| expires.is_none_or(|until| now < until));
        if self.phase == Phase::Waiting {
            for (idx, slot) in self.members.iter_mut().enumerate() {
                let Some(member) = slot.as_mut() else {
                    continue;
                };
                if let Some(mut partner) = member.partner.take_if(|p| {
                    p.hosted_resume_until.is_some_and(|deadline| now >= deadline)
                }) {
                    #[cfg(feature = "online-server")]
                    {
                        let seat = idx + 1;
                        eprintln!(
                            "pvz-relay-server room evict room={} seat={seat} role=partner phase=waiting reason=waiting_timeout",
                            self.id
                        );
                    }
                    #[cfg(not(feature = "online-server"))]
                    let _ = idx;
                    preserve_unconfirmed_coin_credits(&mut self.evicted_coin_credits, &mut partner);
                }
            }
            if let Some(host) = self.host_seat()
                && self
                    .member(host)
                    .hosted_resume_until
                    .is_some_and(|deadline| now >= deadline)
            {
                #[cfg(feature = "online-server")]
                eprintln!(
                    "pvz-relay-server room evict room={} seat={host} role=player phase=waiting reason=waiting_timeout",
                    self.id
                );
                self.leave(host, now);
            }
            for seat in 1..=self.members.len() {
                if self.members[seat - 1].as_ref().is_some_and(|member| {
                    member
                        .hosted_resume_until
                        .is_some_and(|deadline| now >= deadline)
                }) {
                    #[cfg(feature = "online-server")]
                    eprintln!(
                        "pvz-relay-server room evict room={} seat={seat} role=player phase=waiting reason=waiting_timeout",
                        self.id
                    );
                    self.leave(seat, now);
                }
            }
            self.promote_host();
            return;
        }
        match self.phase {
            Phase::Loading { .. } | Phase::Choosing | Phase::Prep | Phase::Playing => {
                self.tick_active_match_offline(now);
            }
            Phase::Finished { until, result } if now >= until => {
                if result == 'V' && self.has_next_stage() {
                    self.advance_to_next_stage(now);
                } else {
                    self.return_to_waiting(false, now);
                }
            }
            _ => {}
        }
    }

    fn tick_loading(&mut self, now: Instant) {
        let all_online = self.members.iter().flatten().all(Member::online);
        if let Phase::Loading { remaining, last_tick } = &mut self.phase {
            let elapsed = now.saturating_duration_since(*last_tick);
            *last_tick = now;
            if all_online {
                *remaining = remaining.saturating_sub(elapsed);
                if remaining.is_zero() {
                    self.expire_loading(now);
                }
            }
        }
    }

    fn tick_active_match_offline(&mut self, now: Instant) {
        if self.settings.port.is_some()
            && self
                .members
                .iter()
                .flatten()
                .any(|member| member.host && member.expired(now, MATCH_RESERVATION))
        {
            self.kick_vote = None;
            self.phase = Phase::Closed;
            return;
        }
        let occupied = self.members.iter().flatten().count();
        let online = self.members.iter().flatten().filter(|m| m.online()).count();
        if occupied == 0 {
            self.kick_vote = None;
            self.phase = Phase::Closed;
            return;
        }
        // Admission ticks before reattach. Even when the last voter just left,
        // an expired individual reservation must end the match before RESUME.
        let expired_seats: Vec<_> = self.members.iter().enumerate()
            .filter_map(|(i, slot)| slot.as_ref()
                .filter(|m| m.expired(now, SINGLE_OFFLINE_ABORT)).map(|_| i + 1))
            .collect();
        if online == 0 {
            self.kick_vote = None;
            if let Phase::Loading { last_tick, .. } = &mut self.phase {
                *last_tick = now;
            }
            let since = *self.all_offline_since.get_or_insert(now);
            if !expired_seats.is_empty() || now >= since + ALL_OFFLINE_ABORT {
                self.all_offline_since = None;
                #[cfg(feature = "online-server")]
                if self.settings.port.is_none() {
                    let phase_label = self.phase_label();
                    if !expired_seats.is_empty() {
                        for &seat in &expired_seats {
                            eprintln!(
                                "pvz-relay-server room evict room={} seat={seat} role=player phase={phase_label} reason=single_offline_abort",
                                self.id
                            );
                        }
                    } else {
                        eprintln!(
                            "pvz-relay-server room evict room={} seat=0 role=all phase={phase_label} reason=all_offline_abort",
                            self.id
                        );
                    }
                }
                #[cfg(feature = "online-server")]
                self.end_stats(now, "disconnect");
                if self.settings.port.is_some() {
                    self.phase = Phase::Closed;
                } else {
                    self.return_to_waiting(false, now);
                    for seat in 1..=self.members.len() {
                        if self.members[seat - 1].as_ref().is_some_and(|m| !m.online()) {
                            self.remove_member(seat, now);
                        }
                    }
                    self.promote_host();
                }
            }
            return;
        }
        self.all_offline_since = None;

        if !expired_seats.is_empty() {
            self.kick_vote = None;
            #[cfg(feature = "online-server")]
            if self.settings.port.is_none() {
                let phase_label = self.phase_label();
                for &seat in &expired_seats {
                    eprintln!(
                        "pvz-relay-server room evict room={} seat={seat} role=player phase={phase_label} reason=single_offline_abort",
                        self.id
                    );
                }
            }
            #[cfg(feature = "online-server")]
            self.end_stats(now, "disconnect");
            if self.phase == Phase::Playing
                && expired_seats
                    .iter()
                    .all(|&seat| self.member(seat).partner.is_none())
            {
                for seat in expired_seats {
                    self.remove_member(seat, now);
                }
                self.promote_host();
                self.finish(now, 'A');
            } else {
                self.return_to_waiting(false, now);
                for seat in expired_seats {
                    if self.members[seat - 1].as_ref().is_some_and(|m| !m.online()) {
                        self.remove_member(seat, now);
                    }
                }
                self.promote_host();
            }
            return;
        }

        self.tick_loading(now);
        if !matches!(self.phase, Phase::Loading { .. } | Phase::Choosing | Phase::Prep | Phase::Playing) {
            return;
        }
        self.tick_kick_vote(now);
    }

    pub(super) fn eligible_kick_voters(&self, target_seat: SeatId) -> Vec<u64> {
        self.members
            .iter()
            .enumerate()
            .filter_map(|(idx, slot)| {
                let seat = idx + 1;
                slot.as_ref()
                    .filter(|m| seat != target_seat && m.online())
                    .map(|m| m.id)
            })
            .collect()
    }

    fn settle_kick_vote(&mut self, now: Instant) -> bool {
        let Some(vote) = self.kick_vote.as_ref() else {
            return false;
        };
        let target_seat = vote.target_seat;
        let target_id = vote.target_id;
        let deadline = vote.deadline;
        let target_still_offline = self
            .members
            .get(target_seat - 1)
            .and_then(Option::as_ref)
            .is_some_and(|m| m.id == target_id && !m.online());
        if !target_still_offline {
            self.kick_vote = None;
            #[cfg(feature = "online-server")]
            if self.settings.port.is_none() {
                eprintln!(
                    "pvz-relay-server room kick_vote room={} target_seat={target_seat} outcome=cancelled",
                    self.id
                );
            }
            return true;
        }
        let voters = self.eligible_kick_voters(target_seat);
        if voters.is_empty() {
            self.kick_vote = None;
            #[cfg(feature = "online-server")]
            if self.settings.port.is_none() {
                eprintln!(
                    "pvz-relay-server room kick_vote room={} target_seat={target_seat} outcome=cancelled",
                    self.id
                );
            }
            return true;
        }
        if let Some(vote) = &mut self.kick_vote {
            vote.votes.retain(|id, _| voters.contains(id));
        }
        let total = voters.len();
        let needed = total / 2 + 1;
        let (yes, no) = self
            .kick_vote
            .as_ref()
            .map(|v| {
                let y = v.votes.values().filter(|&&b| b).count();
                let n = v.votes.values().filter(|&&b| !b).count();
                (y, n)
            })
            .unwrap_or((0, 0));
        let undecided = total.saturating_sub(yes + no);
        if yes >= needed {
            self.kick_vote = None;
            #[cfg(feature = "online-server")]
            if self.settings.port.is_none() {
                eprintln!(
                    "pvz-relay-server room kick_vote room={} target_seat={target_seat} outcome=passed",
                    self.id
                );
            }
            self.evict_offline_seat(target_seat, now);
            return true;
        }
        if yes + undecided < needed || now >= deadline {
            let name = self.member(target_seat).name.clone();
            self.member_mut(target_seat).kick_vote_cooldown_until = Some(now + KICK_VOTE_COOLDOWN);
            self.kick_vote = None;
            #[cfg(feature = "online-server")]
            if self.settings.port.is_none() {
                eprintln!(
                    "pvz-relay-server room kick_vote room={} target_seat={target_seat} outcome=failed",
                    self.id
                );
            }
            self.announce_system(format!("kick_vote_fail:{target_seat}:{name}"));
            return true;
        }
        false
    }

    fn tick_kick_vote(&mut self, now: Instant) {
        if self.kick_vote.is_some() && !self.settle_kick_vote(now) {
            return;
        }
        if self.kick_vote.is_some()
            || !matches!(
                self.phase,
                Phase::Loading { .. } | Phase::Choosing | Phase::Prep | Phase::Playing
            )
        {
            return;
        }
        let lan = self.settings.port.is_some();
        let candidate = self
            .members
            .iter()
            .enumerate()
            .filter_map(|(idx, slot)| {
                let seat = idx + 1;
                let m = slot.as_ref()?;
                if m.online() || (lan && m.host) {
                    return None;
                }
                let since = m.disconnected_at?;
                if now < since + MATCH_RESERVATION {
                    return None;
                }
                if m.kick_vote_cooldown_until.is_some_and(|until| now < until) {
                    return None;
                }
                if self.eligible_kick_voters(seat).is_empty() {
                    return None;
                }
                Some((since, seat, m.id))
            })
            .min_by_key(|&(since, seat, _)| (since, seat));
        let Some((_, target_seat, target_id)) = candidate else {
            return;
        };
        self.kick_vote_seq = self.kick_vote_seq.saturating_add(1).max(1);
        self.kick_vote = Some(KickVote {
            seq: self.kick_vote_seq,
            target_seat,
            target_id,
            deadline: now + KICK_VOTE_DURATION,
            votes: BTreeMap::new(),
        });
    }

    fn evict_offline_seat(&mut self, seat: SeatId, now: Instant) {
        let Some(mut evicted) = self.members[seat - 1].take() else {
            return;
        };
        let evicted_name = evicted.name.clone();
        let evicted_score = evicted.seat_output_score;
        let was_host = evicted.host;

        self.vote_kicked_keys.insert(evicted.key.clone());
        self.vote_kicked_identities.insert(evicted.identity.clone());
        if let Some(conn) = evicted.connection {
            self.revoked_connections.insert(conn, "VOTE_KICKED");
            self.chat.detach(conn);
            self.sync_cache.remove(&conn);
        }
        self.coop_invites
            .retain(|from, to| *from != evicted.id && *to != evicted.id);

        if let Some(mut partner) = evicted.partner.take() {
            let partner_id = partner.id;
            self.coop_invites
                .retain(|from, to| *from != partner_id && *to != partner_id);
            if !partner.coop_departed && partner.online() && self.settings.allow_spectate
                && let Some(free_idx) = self.observers.iter().position(Option::is_none)
            {
                partner.watch_capable = true;
                partner.ready = false;
                partner.observer_origin = None;
                if let Some(conn) = partner.connection {
                    self.sync_cache.remove(&conn);
                }
                let partner_name = partner.name.clone();
                self.observers[free_idx] = Some(*partner);
                self.announce_system(format!("coop_migrated_watch:{seat}:{partner_name}"));
            } else if !partner.coop_departed || partner.pending_coin_credit.is_some() || partner.queued_coin_credit.is_some() {
                self.coop_host_kicked_keys.insert(partner.key.clone());
                preserve_unconfirmed_coin_credits(&mut self.evicted_coin_credits, &mut partner);
                if let Some(debt) = self.evicted_coin_credits.get_mut(&partner.key) {
                    debt.receipt_reason = Some("COOP_HOST_KICKED");
                }
                if let Some(conn) = partner.connection {
                    if self.evicted_coin_credits.contains_key(&partner.key) {
                        self.coin_claims.insert(conn, partner.key);
                    }
                    self.revoked_connections.insert(conn, "COOP_HOST_KICKED");
                    self.chat.detach(conn);
                    self.sync_cache.remove(&conn);
                }
            }
        }

        preserve_unconfirmed_coin_credits(&mut self.evicted_coin_credits, &mut evicted);

        #[cfg(feature = "online-server")]
        {
            if self.cloud.detach_on_eviction() {
                let keep_restored_id = self.run.as_ref().is_some_and(|r| r.cloud.restored)
                    && matches!(self.phase, Phase::Loading { .. } | Phase::Choosing);
                if !keep_restored_id
                    && let Some(run) = &mut self.run
                {
                    run.cloud.run_id.clear();
                }
                self.announce_system("cloud_detached".into());
            }
            self.speedrun.active = None;
        }

        let remaining_seats: Vec<SeatId> = self
            .members
            .iter()
            .enumerate()
            .filter_map(|(i, slot)| slot.is_some().then_some(i + 1))
            .collect();
        if let Some(run) = &mut self.run {
            run.departed_seat_score_sum = run.departed_seat_score_sum.saturating_add(evicted_score);
            run.stage_participants = remaining_seats.len().max(1);
            if let Some(boss) = &mut run.boss {
                boss.on_permanent_eviction(run.stage_participants);
            }
            run.snow_routes
                .retain(|&(source, target)| source != seat && target != seat);
            run.snow_transfers
                .retain(|&(_, source, _), transfer| source != seat && transfer.target != seat);
            if run.yeti_event.is_some_and(|e| e.target_seat == seat) {
                if matches!(self.phase, Phase::Loading { .. } | Phase::Choosing) {
                    if let Some(&new_seat) = remaining_seats.first() {
                        if let Some(e) = &mut run.yeti_event {
                            e.target_seat = new_seat;
                        }
                    } else {
                        run.yeti_event = None;
                    }
                } else {
                    run.yeti_event = None;
                }
            }
        }
        self.handoff_puppeteer_on_seat_removed(seat);

        self.advance_mowers(seat, MAX_MOWER_MASK);
        self.clear_swap_for(seat);
        if let Some(combat) = &mut self.combat {
            combat.remove_seat(seat).expect("known seat");
            if self.run.as_ref().is_some_and(|run| run.snow_routes.is_empty()) {
                combat.set_snow_handoff_pending(false);
            }
        }
        if was_host && self.settings.port.is_none() {
            self.promote_host();
        }
        self.update_coop(now);
        self.announce_system(format!("kick_vote_pass:{seat}:{evicted_name}"));

        match self.phase {
            Phase::Loading { .. } => {
                if self.members.iter().flatten().all(|m| m.loaded) {
                    self.phase = Phase::Choosing;
                }
            }
            Phase::Choosing => {
                self.tick_enemy_hex(now);
                self.begin_pending_battle(now);
            }
            Phase::Prep => {
                self.begin_pending_battle(now);
            }
            Phase::Playing => {
                self.update_result(now);
                self.update_defeat_report(now);
            }
            _ => {}
        }
    }

    pub(crate) fn revocation_reason(&self, connection: u64) -> Option<RoomError> {
        if let Some(&reason) = self.revoked_connections.get(&connection) {
            return Some(reason);
        }
        if self.spectate_disabled_connections.contains(&connection) {
            return Some("SPECTATE_DISABLED");
        }
        if self.kicked_connections.contains(&connection) {
            return Some("KICKED");
        }
        None
    }

    pub(crate) fn evicted_coin_credits(&self, connection: u64) -> &[(u64, u32)] {
        self.coin_claims.get(&connection)
            .and_then(|key| self.evicted_coin_credits.get(key))
            .map_or(&[], |debt| debt.credits.as_slice())
    }

    // Only the last receipt covers the entire ordered transaction. An older
    // in-flight SAVED from a normal SYNC must not discard the queued credit.
    pub(crate) fn acknowledge_evicted_coins(&mut self, connection: u64, line: &str) -> bool {
        let Some(batch) = line.trim_end().strip_prefix("COOP_COINS_SAVED ")
            .and_then(|s| s.parse::<u64>().ok()) else { return false };
        if self.evicted_coin_credits(connection).last().map(|c| c.0) != Some(batch) {
            return false;
        }
        let key = &self.coin_claims[&connection];
        self.evicted_coin_credits.remove(key);
        true
    }

    fn expire_loading(&mut self, now: Instant) {
        #[cfg(feature = "online-server")]
        self.end_stats(now, "error");
        self.return_to_waiting(false, now);
        self.last_load_timeout = Some(self.match_id);
        for member in self.members.iter_mut().flatten() {
            member.notice = Some("LOAD_TIMEOUT");
        }
    }

    #[cfg(feature = "online-server")]
    pub(crate) fn is_attached(&self, connection: u64) -> bool {
        self.connection_seat(connection).is_some() || self.partner_connection_seat(connection).is_some()
            || self.observer_connection(connection).is_some()
    }

    #[cfg(feature = "online-server")]
    pub(crate) fn is_empty(&self) -> bool {
        self.members.iter().all(Option::is_none)
    }

    fn teammate_phase(&self) -> bool {
        self.phase == Phase::Playing || (self.settings.game_mode == GameMode::Score && self.phase == Phase::Prep)
    }

    pub(crate) fn spectate_phase(&self) -> bool {
        self.combat.is_some() && !matches!(self.phase, Phase::Waiting | Phase::Closed)
    }

    #[cfg(feature = "online-server")]
    pub(crate) fn spectate_attendance(&self) -> Option<(u64, [Option<u64>; VIEWER_SEATS])> {
        self.spectate_phase().then(|| {
            let players = std::array::from_fn(|index| {
                self.viewer_member(index)
                    .filter(|m| self.run.as_ref().is_none_or(|r| supports_extensions(&m.extensions, &r.extensions, (PLAYER_SEATS..PARTNER_VIEWER_OFFSET).contains(&index))))
                    .and_then(|member| member.connection)
            });
            (self.match_id, players)
        })
    }

    #[cfg(feature = "online-server")]
    pub(crate) fn listing(&self) -> Option<HostedListing> {
        if self.phase == Phase::Closed {
            return None;
        }
        let host = self.member(self.host_seat()?);
        Some(HostedListing {
            room_id: self.id.clone(),
            name_hex: self.settings.name.clone(),
            host_name_hex: host.name.clone(),
            started: self.phase != Phase::Waiting,
            capacity: self.settings.capacity,
            occupied: self.members.iter().flatten().count(),
            resumed: self.cloud.pending_resume.is_some(),
            difficulty: self.settings.difficulty,
            locked: self.settings.locked() != 0,
            allow_spectate: self.settings.allow_spectate,
            game_mode: self.settings.game_mode.as_u8(),
        })
    }

    pub fn disconnect(&mut self, connection: u64, now: Instant) {
        self.chat.detach(connection);
        self.sync_cache.remove(&connection);
        self.kicked_connections.remove(&connection);
        self.spectate_disabled_connections.remove(&connection);
        self.revoked_connections.remove(&connection);
        self.coin_claims.remove(&connection);
        if let Some(seat) = self.connection_seat(connection) {
            self.mark_offline(seat, now);
            self.update_defeat_report(now);
        } else if let Some(seat) = self.partner_connection_seat(connection) {
            let deadline = (self.phase == Phase::Waiting && self.settings.port.is_none())
                .then_some(now + WAITING_RESERVATION);
            let partner = self.member_mut(seat).partner.as_deref_mut().expect("partner connection");
            partner.hosted_resume_until = deadline;
            partner.connection = None;
            partner.disconnected_at = Some(now);
            self.tick_enemy_hex(now);
        } else if let Some(index) = self.observer_connection(connection) {
            self.mark_observer_offline(index, now);
        }
        self.update_coop(now);
    }

    fn mark_offline(&mut self, seat: SeatId, now: Instant) {
        let waiting = self.phase == Phase::Waiting;
        let hosted_resume_until = (waiting && self.settings.port.is_none())
            .then_some(now + WAITING_RESERVATION);
        let member = self.member_mut(seat);
        member.connection = None;
        member.disconnected_at = Some(now);
        member.hosted_resume_until = hosted_resume_until;
        if waiting {
            member.ready = false;
        }
        self.clear_swap_for(seat);
        if let Some(combat) = &mut self.combat {
            combat
                .set_match_online(seat, false)
                .expect("active match seat");
        }
        if matches!(
            self.phase,
            Phase::Loading { .. } | Phase::Choosing | Phase::Prep | Phase::Playing
        ) && self.members.iter().flatten().all(|m| !m.online())
        {
            self.all_offline_since.get_or_insert(now);
        }
    }

    fn partner_matching(&self, predicate: impl Fn(&Member) -> bool) -> Option<SeatId> {
        self.members.iter().position(|slot| {
            slot.as_ref().and_then(|member| member.partner.as_deref())
                .is_some_and(|partner| !partner.coop_departed && predicate(partner))
        }).map(|index| index + 1)
    }

    fn partner_connection_seat(&self, connection: u64) -> Option<SeatId> {
        self.partner_matching(|p| p.connection == Some(connection))
    }

    fn reattach_partner(&mut self, seat: SeatId, connection: u64, now: Instant) {
        let partner = self.member_mut(seat).partner.as_deref_mut().expect("reserved partner");
        partner.connection = Some(connection);
        partner.coop_capable = false;
        partner.last_traffic = now;
        partner.disconnected_at = None;
        partner.hosted_resume_until = None;
    }

    fn update_coop(&mut self, now: Instant) {
        let active = self.phase != Phase::Closed && self.combat.is_some();
        let match_id = if active { self.match_id } else { 0 };
        let seats = std::array::from_fn(|index| {
            self.members.get(index).and_then(Option::as_ref).map_or_else(coop::Seat::default, |member| coop::Seat {
                primary: member.connection,
                partner: member.partner.as_ref().filter(|p| p.coop_capable).and_then(|partner| partner.connection),
                partner_id: member.partner.as_ref().map(|partner| partner.id),
            })
        });
        self.coop_hub.update(match_id, seats, now);
        if self.phase == Phase::Waiting {
            let members = &self.members;
            let observers = &self.observers;
            let available = |id| members.iter().chain(observers).flatten().any(|m| m.id == id && m.online() && m.partner.is_none());
            self.coop_invites.retain(|from, to| available(*from) && available(*to));
        } else {
            self.coop_invites.clear();
        }
    }

    pub(crate) fn coop_ticket(
        &mut self, actor: u64, seat: usize, role: coop::Role, channel: coop::Channel, match_id: u64, now: Instant,
    ) -> Result<String, RoomError> {
        self.tick(now);
        if !self.effective_coop_enabled() {
            return Err("COOP_DISABLED");
        }
        self.coop_hub.issue(actor, seat, role, channel, match_id, now).ok_or("COOP_TICKET")
    }

    fn coop_command(
        &mut self, connection: u64, parts: &[&str], now: Instant,
    ) -> Result<String, RoomError> {
        if !self.effective_coop_enabled() {
            return Err("COOP_DISABLED");
        }
        // Optional HUD capabilities are negotiated after the baseline revision.
        if parts == ["COOP_CAP", "1", "2", "1"] {
            let member = if let Some(seat) = self.partner_connection_seat(connection) {
                self.member(seat).partner.as_deref().ok_or("COOP_PAIR")?
            } else {
                self.member(self.connection_seat(connection).ok_or("SESSION")?)
            };
            if !member.coop_capable || member.coop_revision != 2 {
                return Err("COOP_VERSION");
            }
            return Ok("COOP_CAPABLE 1 2 1\n".into());
        }
        if parts == ["COOP_COINS_DRAIN"] {
            // Return this player's own credit only. A departing primary must also
            // keep the seat alive until the partner has saved both credit slots.
            let (viewer, partner_pending) = if let Some(seat) = self.partner_connection_seat(connection) {
                (self.member(seat).partner.as_deref().ok_or("COOP_PAIR")?, false)
            } else {
                let primary = self.member(self.connection_seat(connection).ok_or("SESSION")?);
                (primary, primary.partner.as_ref().is_some_and(|p| !p.coop_departed && p.pending_coin_credit.is_some()))
            };
            return Ok(if let Some((batch, amount)) = viewer.pending_coin_credit {
                format!("COOP_COINS_CREDIT {batch} {amount}\n")
            } else if partner_pending {
                "COOP_COINS_PENDING\n".into()
            } else {
                "COOP_COINS_DRAINED\n".into()
            });
        }
        if let Some(seat) = self.partner_connection_seat(connection) {
            match parts {
                ["COOP_CAP", "1", revision @ ("1" | "2")] => {
                    let version = if *revision == "2" { 2 } else { 1 };
                    // A saved pair can form before either socket sends COOP_CAP.
                    let primary_revision = self.member(seat).coop_revision;
                    if primary_revision != 0 && primary_revision != version {
                        return Err("COOP_VERSION");
                    }
                    let partner = self.member_mut(seat).partner.as_mut().unwrap();
                    partner.coop_capable = true;
                    partner.coop_revision = version;
                    return Ok(format!("COOP_CAPABLE 1 {version}\n"));
                }
                ["COOP_LEAVE"] => {
                    self.require_waiting()?;
                    self.split_coop_seat(seat)?;
                }
                ["SYNC"]
                | ["SYNC", "RESULTS"]
                | ["SYNC", "RESULTS", "ANIM"] => {
                    if !self.member(seat).partner.as_ref().unwrap().coop_capable {
                        return Err("VERSION");
                    }
                    return Ok(self.sync(seat, connection, false, false, now));
                }
                ["SYNC", rev]
                | ["SYNC", "RESULTS", rev]
                | ["SYNC", "RESULTS", "ANIM", rev]
                    if rev.parse::<u64>().is_ok() =>
                {
                    if !self.member(seat).partner.as_ref().unwrap().coop_capable {
                        return Err("VERSION");
                    }
                    return Ok(self.sync(seat, connection, false, false, now));
                }
                ["PING"] => return Ok("PONG\n".into()),
                ["LEAVE"] => {
                    if self.combat.is_some() {
                        let partner = self.member_mut(seat).partner.as_mut().unwrap();
                        partner.connection = None;
                        partner.coop_departed = true;
                        partner.disconnected_at = Some(now);
                    } else {
                        let mut partner = self.member_mut(seat).partner.take().expect("attached partner");
                        preserve_unconfirmed_coin_credits(&mut self.evicted_coin_credits, &mut partner);
                    }
                    self.tick_enemy_hex(now);
                    return Ok("LEFT\n".into());
                }
                ["AVATAR", avatar] => self.member_mut(seat).partner.as_mut().unwrap().avatar = parse_avatar(avatar)?,
                ["ENEMY_HEX_VOTE_CAST", id, hex] => {
                    self.require_match(id)?;
                    if !self.member(seat).partner.as_ref().is_some_and(|partner| partner.coop_capable) {
                        return Err("COOP_ROLE");
                    }
                    self.cast_enemy_hex_for_player(seat, hex, now, true)?;
                }
                ["COOP_TICKET", channel, role, target, match_id] => {
                    return self.coop_ticket_reply(connection, channel, role, target, match_id, now);
                }
                _ => return Err("COOP_ROLE"),
            }
            return Ok("OK\n".into());
        }
        let seat = self.connection_seat(connection).ok_or("SESSION")?;
        if let ["COOP_CAP", "1", revision @ ("1" | "2")] = parts {
            let version = if *revision == "2" { 2 } else { 1 };
            let member = self.member_mut(seat);
            if member.partner.as_ref().is_some_and(|partner| partner.coop_revision != 0 && partner.coop_revision != version) {
                return Err("COOP_VERSION");
            }
            member.coop_capable = true;
            member.coop_revision = version;
            return Ok(format!("COOP_CAPABLE 1 {version}\n"));
        }
        if !self.member(seat).coop_capable {
            return Err("COOP_VERSION");
        }
        if let ["COOP_TICKET", channel, role, target, match_id] = parts {
            return self.coop_ticket_reply(connection, channel, role, target, match_id, now);
        }
        if let ["COOP_COINS", target, batch, amount, mode @ ..] = parts {
            let shared = match mode {
                [] => false,
                ["SHARED"] => true,
                _ => return Err("INVALID"),
            };
            let target = target.parse::<u64>().map_err(|_| "INVALID")?;
            let batch = batch.parse::<u64>().map_err(|_| "INVALID")?;
            let amount = amount.parse::<u32>().map_err(|_| "INVALID")?;
            if !(1..=99999).contains(&amount) || batch as u32 == 0 || batch >> 32 == 0 || batch >> 32 > self.match_id {
                return Err("INVALID");
            }
            let primary = self.member_mut(seat);
            let partner = primary.partner.as_mut().filter(|p| p.id == target).ok_or("COOP_PAIR")?;
            // Shared silver already pays P1 locally. Only exclusive pickups can fall back to P1.
            if batch > primary.last_coin_transfer {
                // A receipt can free the replay slot between pipelined transfers.
                // Never advance the watermark past a refused batch.
                if primary.blocked_coin_transfer.is_some_and(|blocked| batch > blocked) {
                    return Ok("COOP_COINS_PENDING\n".into());
                }
                let accepted = if !partner.coop_departed {
                    partner.queue_coin_credit(batch, amount)
                } else {
                    shared || primary.queue_coin_credit(batch, amount)
                };
                if !accepted {
                    // Higher transfers were rejected above, so this is the earliest blocker.
                    primary.blocked_coin_transfer = Some(batch);
                    return Ok("COOP_COINS_PENDING\n".into());
                }
                primary.last_coin_transfer = batch;
                if primary.blocked_coin_transfer == Some(batch) {
                    primary.blocked_coin_transfer = None;
                }
            }
            return Ok(format!("COOP_COINS_ACCEPTED {batch}\n"));
        }
        self.require_waiting()?;
        match parts {
            ["COOP_INVITE", target, id] => {
                let target = self.parse_target(target, id)?;
                let member = self.member(seat);
                let guest = self.member(target);
                if seat == target || member.partner.is_some() || guest.partner.is_some() || !guest.online() || !guest.coop_capable {
                    return Err("COOP_PAIR");
                }
                if member.coop_revision != 2 || member.coop_revision != guest.coop_revision {
                    return Err("COOP_VERSION");
                }
                if self.coop_invites.iter().any(|(from, to)| [*from, *to].contains(&member.id) || [*from, *to].contains(&guest.id)) {
                    return Err("COOP_INVITE");
                }
                self.coop_invites.insert(member.id, guest.id);
            }
            ["COOP_REPLY", answer @ ("0" | "1"), inviter] => {
                let inviter = inviter.parse::<u64>().map_err(|_| "COOP_INVITE")?;
                if self.coop_invites.get(&inviter) != Some(&self.member(seat).id) {
                    return Err("COOP_INVITE");
                }
                if let Some(index) = self.observer_matching(|member| member.id == inviter && member.online()) {
                    return self.reply_to_observer(seat, index, *answer == "1");
                }
                let from = self.seat_matching(|member| member.id == inviter && member.online()).ok_or("COOP_INVITE")?;
                if *answer == "1" {
                    let (primary, guest) = if self.member(seat).host { (seat, from) } else { (from, seat) };
                    if self.member(primary).partner.is_some() || self.member(guest).partner.is_some() || self.member(guest).host {
                        return Err("COOP_PAIR");
                    }
                    if !self.member(primary).coop_capable || !self.member(guest).coop_capable || self.member(primary).coop_revision != 2 ||
                        self.member(primary).coop_revision != self.member(guest).coop_revision {
                        return Err("COOP_VERSION");
                    }
                    let partner = self.members[guest - 1].take().ok_or("COOP_PAIR")?;
                    let match_id = self.match_id;
                    self.member_mut(primary).pair_with(partner, match_id);
                    self.clear_swap_for(primary);
                    self.clear_swap_for(guest);
                }
                self.coop_invites.remove(&inviter);
            }
            ["COOP_CANCEL"] => { let inviter = self.member(seat).id; self.coop_invites.remove(&inviter); }
            ["COOP_LEAVE"] => self.split_coop_seat(seat)?,
            _ => return Err("COMMAND"),
        }
        Ok("OK\n".into())
    }

    fn split_coop_seat(&mut self, seat: SeatId) -> Result<(), RoomError> {
        if self.member(seat).partner.is_none() {
            return Err("COOP_PAIR");
        }
        if let Some(index) = self.member(seat).partner.as_ref().and_then(|partner| partner.observer_origin) {
            return self.split_to_observer(seat, index);
        }
        let vacant = self
            .members
            .iter()
            .enumerate()
            .position(|(i, m)| m.is_none() && self.valid_saved_seat(i))
            .ok_or("FULL")?;
        let member = self.member_mut(seat);
        member.ready = false;
        let mut partner = member.partner.take().expect("checked partner");
        partner.ready = false;
        if self.settings.port.is_none() {
            partner.hosted_resume_until = partner.disconnected_at.map(|at| at + WAITING_RESERVATION);
        }
        self.members[vacant] = Some(*partner);
        Ok(())
    }

    fn coop_ticket_reply(&mut self, connection: u64, channel: &str, role: &str, seat: &str, match_id: &str, now: Instant) -> Result<String, RoomError> {
        let lane = coop::Channel::parse(channel).ok_or("INVALID")?;
        let role = coop::Role::parse(role).ok_or("INVALID")?;
        let seat = self.parse_seat(seat)?;
        let match_id = match_id.parse().map_err(|_| "INVALID")?;
        let token = self.coop_ticket(connection, seat, role, lane, match_id, now)?;
        Ok(format!("COOP_TICKET {channel} {seat} {match_id} {token}\n"))
    }

    fn parse_seat(&self, seat: &str) -> Result<SeatId, RoomError> {
        seat.parse::<usize>()
            .ok()
            .filter(|seat| (1..=self.members.len()).contains(seat))
            .ok_or("SEAT")
    }

    fn parse_target(&self, seat: &str, member_id: &str) -> Result<SeatId, RoomError> {
        let seat = self.parse_seat(seat)?;
        let id = member_id.parse::<u64>().map_err(|_| "SEAT")?;
        if self.members[seat - 1]
            .as_ref()
            .is_none_or(|member| member.id != id)
        {
            return Err("SEAT");
        }
        Ok(seat)
    }

    fn connection_seat(&self, connection: u64) -> Option<SeatId> {
        self.seat_matching(|member| member.connection == Some(connection))
    }

    fn host_seat(&self) -> Option<SeatId> {
        self.seat_matching(|member| member.host)
    }

    fn seat_matching(&self, predicate: impl Fn(&Member) -> bool) -> Option<SeatId> {
        self.members
            .iter()
            .position(|slot| slot.as_ref().is_some_and(&predicate))
            .map(|index| index + 1)
    }

    fn member(&self, seat: SeatId) -> &Member {
        self.members[seat - 1].as_ref().expect("occupied seat")
    }

    fn member_mut(&mut self, seat: SeatId) -> &mut Member {
        self.members[seat - 1].as_mut().expect("occupied seat")
    }

    fn swap_for(&self, seat: SeatId) -> Option<(SeatId, SeatId)> {
        self.swaps
            .iter()
            .copied()
            .find(|&(from, to)| seat == from || seat == to)
    }

    fn clear_swap_for(&mut self, seat: SeatId) {
        self.swaps.retain(|&(from, to)| seat != from && seat != to);
    }

    fn require_waiting(&self) -> Result<(), RoomError> {
        if self.phase == Phase::Waiting {
            Ok(())
        } else {
            Err("STARTED")
        }
    }

    fn require_movable(&self, seat: SeatId) -> Result<(), RoomError> {
        let member = self.member(seat);
        if member.host || !member.ready {
            Ok(())
        } else {
            Err("READY")
        }
    }

    fn require_match(&self, id: &str) -> Result<(), RoomError> {
        if self.combat.is_some() && id.parse() == Ok(self.match_id) {
            Ok(())
        } else {
            Err("MATCH")
        }
    }

    #[cfg(feature = "online-server")]
    pub(crate) fn set_connection_qq_avatar(
        &mut self,
        connection: u64,
        qq_avatar: Option<(String, u32)>,
    ) {
        let (token, rev) = match qq_avatar {
            Some((t, r)) if r >= 1 => (Some(t), r),
            _ => (None, 0),
        };
        for member in self.members.iter_mut().flatten() {
            if member.connection == Some(connection) {
                member.avatar_token = token;
                member.avatar_rev = rev;
                return;
            }
            if let Some(partner) = member.partner.as_mut()
                && partner.connection == Some(connection)
            {
                partner.avatar_token = token;
                partner.avatar_rev = rev;
                return;
            }
        }
        for observer in self.observers.iter_mut().flatten() {
            if observer.connection == Some(connection) {
                observer.avatar_token = token;
                observer.avatar_rev = rev;
                return;
            }
        }
    }

    #[cfg(feature = "online-server")]
    pub(crate) fn set_avatar_with_qq(
        &mut self,
        connection: u64,
        avatar: &str,
        qq_avatar: Option<(String, u32)>,
        now: Instant,
    ) -> String {
        let reply = self.command(connection, &["AVATAR", avatar], now);
        if reply == "OK\n" {
            self.set_connection_qq_avatar(connection, qq_avatar);
        }
        reply
    }

    #[cfg(feature = "online-server")]
    pub(crate) fn clear_avatar_token(&mut self, token: &str) -> usize {
        let mut cleared = 0;
        for member in self.members.iter_mut().flatten() {
            if member.avatar_token.as_deref() == Some(token) {
                member.avatar_token = None;
                member.avatar_rev = 0;
                cleared += 1;
            }
            if let Some(partner) = member.partner.as_mut()
                && partner.avatar_token.as_deref() == Some(token)
            {
                partner.avatar_token = None;
                partner.avatar_rev = 0;
                cleared += 1;
            }
        }
        for observer in self.observers.iter_mut().flatten() {
            if observer.avatar_token.as_deref() == Some(token) {
                observer.avatar_token = None;
                observer.avatar_rev = 0;
                cleared += 1;
            }
        }
        cleared
    }
}

fn require_host(host: bool) -> Result<(), RoomError> {
    if host { Ok(()) } else { Err("NOT_HOST") }
}

#[cfg(feature = "online-server")]
pub(crate) fn validate_online_host(profile: MemberProfile<'_>) -> Result<(), RoomError> {
    if !valid_token(profile.identity) || profile.sunflower_trophy > 2 {
        return Err("INVALID");
    }
    parse_avatar(profile.avatar)?;
    validate_hex(profile.name_hex, MAX_NAME_BYTES, false)
}

fn prepare_member(
    profile: MemberProfile<'_>,
    host: bool,
    connection: u64,
    now: Instant,
) -> Result<Member, RoomError> {
    let MemberProfile {
        extensions,
        key,
        identity,
        avatar,
        name_hex,
        sunflower_trophy,
    } = profile;
    if !valid_token(key) || !valid_token(identity) || sunflower_trophy > 2 {
        return Err("INVALID");
    }
    let avatar = parse_avatar(avatar)?;
    validate_hex(name_hex, MAX_NAME_BYTES, false)?;
    Ok(Member {
        #[cfg(feature = "online-server")]
        cloud: Default::default(),
        extensions: extensions.to_vec(),
        partner: None,
        observer_origin: None,
        last_coin_transfer: 0,
        blocked_coin_transfer: None,
        pending_coin_credit: None,
        queued_coin_credit: None,
        queued_coin_replay: false,
        watch_capable: false,
        coop_capable: false,
        coop_revision: 0,
        coop_departed: false,
        id: connection,
        key: key.into(),
        identity: identity.into(),
        avatar,
        sunflower_trophy,
        #[cfg(feature = "online-server")]
        leaderboard_token: None,
        #[cfg(feature = "online-server")]
        show_qq_avatar: false,
        avatar_token: None,
        avatar_rev: 0,
        name: name_hex.into(),
        host,
        connection: Some(connection),
        last_traffic: now,
        disconnected_at: None,
        hosted_resume_until: None,
        kick_vote_cooldown_until: None,
        ready: false,
        loaded: false,
        picked: false,
        prep_ready: false,
        rush_capsules: Vec::new(),
        last_rush_seq: 0,
        last_score_kill_seq: 0,
        last_score_hoard_seq: 0,
        seat_output_score: 0,
        pending_wallet_carryover: 0,
        pending_plant_refund_sun: 0,
        transition_ledger: None,
        stage_recycle_reported: None,
        endless_max_batch: 0,
        loadout_preview: None,
        plant_preview: None,
        augments: Vec::new(),
        earned_augments: Vec::new(),
        enemy_hex_ready: false,
        has_colony_resonance: false,
        has_absolute_zero: false,
        has_glacial_epoch: false,
        ice_casts: BTreeMap::new(),
        charm_kill_xps: BTreeMap::new(),
        claimed_level: 1,
        plant_picks: 0,
        stage_sun_budget: 0,
        draft_sun_spent: 0,
        plant_reroll_tiers: [0; 3],
        plant_reroll_seq: 0,
        free_reroll_charges: 0,
        personal_corruptions: Vec::new(),
        notice: None,
        progress: None,
        element_credits: BTreeMap::new(),
        results_capable: false,
    })
}

fn roll_augment_tier(rng: &mut impl rand::Rng, config: &GameConfig) -> u8 {
    let defaults = [("silver", 30), ("gold", 50), ("prismatic", 20)];
    let weights = defaults.map(|(tier, weight)| config.int(&["augment_tier_weights", tier], weight, 0, 100));
    let [silver, gold, prismatic] = if weights == [0; 3] {
        defaults.map(|(_, weight)| weight)
    } else {
        weights
    };
    match rng.random_range(0..(silver + gold + prismatic)) {
        roll if roll < silver => 1,
        roll if roll < silver + gold => 2,
        _ => 3,
    }
}

fn parse_avatar(avatar: &str) -> Result<u8, RoomError> {
    avatar
        .parse::<u8>()
        .ok()
        .filter(|avatar| *avatar < 5)
        .ok_or("INVALID")
}

pub(super) fn parse_sunflower_trophy(trophy: &str) -> Result<u8, RoomError> {
    trophy
        .parse::<u8>()
        .ok()
        .filter(|&value| value <= 2)
        .ok_or("INVALID")
}

fn valid_token(token: &str) -> bool {
    !token.is_empty()
        && token != "-"
        && token.len() <= 128
        && token
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
}

fn validate_hex(token: &str, max_bytes: usize, allow_empty: bool) -> Result<(), RoomError> {
    if token == "-" && allow_empty {
        return Ok(());
    }
    let (pairs, remainder) = token.as_bytes().as_chunks::<2>();
    if pairs.is_empty() || pairs.len() > max_bytes || !remainder.is_empty() {
        return Err("INVALID");
    }
    let mut decoded = Vec::with_capacity(pairs.len());
    for [high, low] in pairs {
        decoded.push((hex_nibble(*high)? << 4) | hex_nibble(*low)?);
    }
    let decoded = std::str::from_utf8(&decoded).map_err(|_| "INVALID")?;
    if decoded.chars().any(char::is_control) {
        Err("INVALID")
    } else {
        Ok(())
    }
}

fn hex_nibble(byte: u8) -> Result<u8, RoomError> {
    match byte {
        b'0'..=b'9' => Ok(byte - b'0'),
        b'a'..=b'f' => Ok(byte - b'a' + 10),
        _ => Err("INVALID"),
    }
}
