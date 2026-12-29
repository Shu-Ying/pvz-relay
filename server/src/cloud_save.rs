use super::*;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::{collections::HashSet, fmt::Write};
use tokio::sync::mpsc::UnboundedSender;
use uuid::Uuid;

const INVALID: RoomError = "INVALID_CHECKPOINT";
#[derive(Clone, Default, Serialize, Deserialize)]
pub(super) struct Loadout {
    pub owned_seeds: Vec<i32>,
    pub transmutation_used: bool,
    pub base_seed_slots: u8,
    pub bonus_slot_index: i32,
}
#[derive(Default)]
pub(super) struct MemberBuild {
    pub uid: String,
    pub loadout: Loadout,
    pub saved_partner_index: Option<usize>,
}
#[derive(Default)]
pub(super) struct RunCloud {
    pub run_id: String,
    pub loadout_confirmed_seats: HashSet<SeatId>,
    pub stage_snapshot_emitted: bool,
    pub restored: bool,
}
impl RunCloud {
    pub fn new(enabled: bool) -> Self {
        Self {
            run_id: if enabled {
                Uuid::new_v4().to_string()
            } else {
                String::new()
            },
            ..Default::default()
        }
    }
    pub fn reset(&mut self) {
        self.restored = false;
        self.stage_snapshot_emitted = false;
        self.loadout_confirmed_seats.clear();
    }
}

#[derive(Clone, Serialize, Deserialize)]
struct SavedSeat {
    seat_index: usize,
    last_client_uid: String,
    last_nickname: String,
    last_avatar_id: u8,
    coop_partner_uid: Option<String>,
    coop_partner_nickname: Option<String>,
    entry_experience: u32,
    claimed_level: usize,
    #[serde(flatten)]
    build: Loadout,
    held_augments: Vec<HeldAugment>,
    #[serde(default)]
    personal_corruptions: Vec<crate::hex_corruption::PersonalCorruptionEntry>,
}
#[derive(Clone, Serialize, Deserialize)]
struct SavedResultRow {
    seat_index: usize,
    name: String,
    opted_in: bool,
    damage: u64,
    sun: u64,
    cards: u64,
}
#[derive(Clone, Serialize, Deserialize)]
struct SavedYetiEvent {
    wave_index: u32,
    target_seat: usize,
}

#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct RunCheckpoint {
    schema_version: u32,
    protocol_version: u32,
    run_id: String,
    config_hash: String,
    required_extensions: Vec<String>,
    capacity: usize,
    difficulty: u8,
    initial_multiplayer: bool,
    stage_index: usize,
    total_regular_stages: usize,
    used_mower_rows: u8,
    augment_tiers: [u8; 6],
    wave_seed: u64,
    yeti_spawned: u8,
    yeti_event: Option<SavedYetiEvent>,
    stage_participants: usize,
    #[serde(default)]
    weather: crate::weather::Weather,
    #[serde(flatten)]
    mutators: StageMutators,
    active_enemy_hexes: Vec<String>,
    #[serde(default)]
    team_pact_stats: Vec<crate::hex_corruption::PersonalCorruptionEntry>,
    #[serde(default)]
    team_pact_mask:u8,
    enemy_hex_tier: Option<usize>,
    enemy_hex_selected: Option<String>,
    results_rows: Vec<SavedResultRow>,
    results_enhanced: bool,
    seats: Vec<SavedSeat>,
    #[serde(default)]
    stage_map_themes: Vec<u8>,
}
#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct RunSaveSummary {
    difficulty: u8,
    difficulty_name: String,
    stage_index: usize,
    total_stages: usize,
    seat_count: usize,
    lawn_rows: u8,
    used_mower_rows: u8,
    mowers_remaining: u8,
    mowers_total: u8,
    active_mutator_id: Option<String>,
    enemy_hexes: Vec<String>,
    seats: Vec<SavedSeatSummary>,
}
#[derive(Clone, Serialize, Deserialize)]
struct SavedSeatSummary {
    seat_id: usize,
    last_nickname: String,
    coop_partner_nickname: Option<String>,
    level: usize,
    card_slot_limit: u8,
    unlocked_plant_count: usize,
    core_hexes: Vec<HeldAugment>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    personal_corruptions: Vec<crate::hex_corruption::PersonalCorruptionEntry>,
}
#[derive(Serialize)]
struct MissingExtensionInfo {
    seat_id: usize,
    player_name: String,
    is_coop_partner: bool,
    missing_slots: Vec<usize>,
}

#[derive(Serialize)]
pub(crate) struct FailedSnapshotPayload {
    pub snapshot_seq: u64,
    pub summary: RunSaveSummary,
    pub checkpoint: RunCheckpoint,
}
pub(crate) struct CloudSaveFinalizeEvent {
    pub save_code: String,
    pub write_token: String,
    pub reason: &'static str,
}
pub(crate) enum Job {
    Put {
        code: String,
        token: String,
        payload: Box<FailedSnapshotPayload>,
    },
    Delete(CloudSaveFinalizeEvent),
}
pub(crate) struct RoomCloudSaveBinding {
    pub save_code: String,
    pub slot_index: u8,
    pub write_token: String,
    pub next_snapshot_seq: u64,
    pub last_failed_snapshot: Option<Box<FailedSnapshotPayload>>,
    pub retry_available: bool,
    pub finalized: bool,
    pub latest: u64,
}
#[derive(Default)]
pub(crate) struct RoomCloud {
    pub binding: Option<RoomCloudSaveBinding>,
    pub pending_resume: Option<RunCheckpoint>,
    pub resume_code: Option<String>,
    pub tx: Option<UnboundedSender<Job>>,
    pub status: Option<String>,
    pub joining_uid: String,
}
impl RoomCloud {
    pub(super) fn preferred(&self, m: &Member, members: &[Option<Member>]) -> Option<usize> {
        let cp = self.pending_resume.as_ref()?;
        let free = cp.seats.iter().filter(|s| members[s.seat_index].is_none());
        free.clone()
            .find(|s| !self.joining_uid.is_empty() && s.last_client_uid == self.joining_uid)
            .or_else(|| free.clone().find(|s| s.last_nickname == nickname(m)))
            .or_else(|| free.min_by_key(|s| s.seat_index))
            .map(|s| s.seat_index)
    }
    pub(super) fn detach_on_eviction(&mut self) -> bool {
        let had_cloud = self.binding.is_some() || self.pending_resume.is_some() || self.resume_code.is_some();
        self.binding = None;
        self.pending_resume = None;
        self.resume_code = None;
        self.status = None;
        had_cloud
    }
    pub(super) fn finalize(&mut self, reason: &'static str) {
        let Some(b) = self.binding.as_mut() else {
            return;
        };
        if b.finalized || b.write_token.is_empty() {
            return;
        }
        b.finalized = true;
        b.retry_available = false;
        b.last_failed_snapshot = None;
        let event = CloudSaveFinalizeEvent {
            save_code: b.save_code.clone(),
            write_token: std::mem::take(&mut b.write_token),
            reason,
        };
        if let Some(tx) = &self.tx {
            let _ = tx.send(Job::Delete(event));
        }
    }
    fn enqueue(&mut self, payload: Box<FailedSnapshotPayload>) {
        let b = self.binding.as_mut().unwrap();
        b.latest = payload.snapshot_seq;
        b.retry_available = false;
        b.last_failed_snapshot = None;
        self.status = None;
        if let Some(tx) = &self.tx {
            if tx.send(Job::Put {
                code: b.save_code.clone(),
                token: b.write_token.clone(),
                payload,
            }).is_err() {
                eprintln!("[cloud] PUT queue closed");
            }
        } else {
            eprintln!("[cloud] PUT worker missing");
        }
    }
}
fn nickname(m: &Member) -> String {
    let bytes = m
        .name
        .as_bytes()
        .as_chunks::<2>()
        .0
        .iter()
        .filter_map(|p| u8::from_str_radix(std::str::from_utf8(p).ok()?, 16).ok())
        .collect::<Vec<_>>();
    String::from_utf8_lossy(&bytes).into_owned()
}
pub(super) fn held(m: &Member) -> Vec<HeldAugment> {
    m.earned_augments
        .iter()
        .cloned()
        .chain(m.augments.iter().flat_map(AugmentSlot::earned))
        .collect()
}
fn enemy(id: &str) -> Result<&'static str, RoomError> {
    enemy_hex::LEGACY_POOLS
        .iter()
        .flat_map(|p| p.iter().copied())
        .find(|v| *v == id)
        .ok_or(INVALID)
}
impl Loadout {
    fn valid(
        &self,
        extensions: &[u64],
        level: usize,
        aug: &[HeldAugment],
        mode: Option<&str>,
    ) -> bool {
        let base = (5 + level).min(10) as u8;
        // Relay variants keep the normal chooser (including vase_drop and column mode).
        let pocket = aug
            .iter()
            .any(|h| h.tier == 3 && h.id == "bottomless-pocket");
        let usable = mode.is_none_or(valid_id);
        self.base_seed_slots == base
            && self.bonus_slot_index
                == if usable && pocket {
                    i32::from(base)
                } else {
                    -1
                }
            && !self.owned_seeds.is_empty()
            && self.owned_seeds.len() <= 56
            && self.owned_seeds.iter().collect::<HashSet<_>>().len() == self.owned_seeds.len()
            && self
                .owned_seeds
                .iter()
                .all(|&v| u8::try_from(v).is_ok_and(|v| allowed_seed(extensions, v)))
    }
}
impl RunCheckpoint {
    pub(super) fn has_seat(&self, index: usize) -> bool {
        self.seats.iter().any(|s| s.seat_index == index)
    }
    fn extensions(&self) -> Result<Vec<u64>, RoomError> {
        self.required_extensions
            .iter()
            .map(|v| {
                v.parse::<u64>()
                    .ok()
                    .filter(|n| n.to_string() == *v)
                    .ok_or(INVALID)
            })
            .collect()
    }
    pub(crate) fn validate(&self, config: &GameConfig) -> Result<(), RoomError> {
        let d = Difficulty::from_u8(self.difficulty).ok_or(INVALID)?;
        let stages = build_configured_run_stages(d, config);
        if self.schema_version != 1
            || self.protocol_version != 30
            || !valid_uid(&self.run_id)
            || self.config_hash != config.hash()
            || !(1..=4).contains(&self.capacity)
            || self.stage_index == 0
            || self.stage_index >= stages.len()
            || self.total_regular_stages != stages.len()
            || self.used_mower_rows > MAX_MOWER_MASK
            || self.required_extensions.len() > MAX_EXTENSIONS
            || self.yeti_spawned > crate::stage::YETI_MAX_PER_RUN
            || self.seats.is_empty()
            || self.seats.len() != self.stage_participants
            || self.augment_tiers.iter().any(|t| !(1..=3).contains(t))
            || self.augment_tiers[5] != 3
            // A scheduled ballot can be skipped when fewer than two choices survive.
            || self.enemy_hex_tier.is_some_and(|tier| {
                Some(tier) != enemy_hex::tier_at(d, &stages, self.stage_index)
            })
            || self.enemy_hex_selected.is_some() != self.enemy_hex_tier.is_some()
            || self.team_pact_stats.len()>256 || self.team_pact_mask>63
            || self.team_pact_stats.iter().any(|e| !crate::hex_corruption::is_valid_corruption_entry(&e.id,e.tier))
            || self.active_enemy_hexes.len() > 20
            || self.active_enemy_hexes.iter().collect::<HashSet<_>>().len()
                != self.active_enemy_hexes.len()
            || self
                .mutators
                .remaining_weights
                .values()
                .any(|w| !w.is_finite() || *w < 0.)
            || self
                .mutators
                .active_mutator_id()
                .is_some_and(|id| !valid_id(id) || self.mutators.remaining_weights.contains_key(id))
            || self.mutators.mutator_miss_streak > 100
            || self.mutators.miss_bonus_percent != 25
            || (!self.stage_map_themes.is_empty()
                && (self.stage_map_themes.len() != stages.len()
                    || self.stage_map_themes.iter().any(|&t| t > 2)))
            || serde_json::to_vec(self).map_err(|_| INVALID)?.len() > 65536
        {
            return Err(INVALID);
        }
        for id in &self.active_enemy_hexes {
            enemy(id)?;
        }
        if let Some(id) = &self.enemy_hex_selected
            && (self.active_enemy_hexes.last() != Some(id)
                || !enemy_hex::LEGACY_POOLS[self.enemy_hex_tier.unwrap() - 1].contains(&id.as_str()))
        {
            return Err(INVALID);
        }
        let ext = self.extensions()?;
        let mut indices = HashSet::new();
        for s in &self.seats {
            let level = PlayerProgress {
                entry_experience: s.entry_experience,
                ..Default::default()
            }
            .level_and_experience(d)
            .0;
            if s.seat_index >= self.capacity
                || !indices.insert(s.seat_index)
                || s.claimed_level != level
                || s.entry_experience > d.max_experience()
                || !s.build.valid(
                    &ext,
                    level,
                    &s.held_augments,
                    self.mutators.active_mutator_id(),
                )
                || s.held_augments.len() > 256
                || s.held_augments
                    .iter()
                    .any(|h| !(1..=3).contains(&h.tier) || !valid_id(&h.id))
                || s.personal_corruptions.len() > 256
                || s.personal_corruptions
                    .iter()
                    .any(|c| !crate::hex_corruption::is_valid_corruption_entry(&c.id, c.tier))
                || s.last_avatar_id >= 5
                || s.last_nickname.len() > MAX_NAME_BYTES
                || s.coop_partner_nickname
                    .as_ref()
                    .is_some_and(|n| n.len() > MAX_NAME_BYTES)
                || (!s.last_client_uid.is_empty() && !valid_uid(&s.last_client_uid))
                || s.coop_partner_uid.as_deref().is_some_and(|v| !valid_uid(v))
            {
                return Err(INVALID);
            }
        }
        let mut rows = HashSet::new();
        for r in &self.results_rows {
            if r.seat_index >= 4
                || !rows.insert(r.seat_index)
                || validate_hex(&r.name, MAX_NAME_BYTES, false).is_err()
            {
                return Err(INVALID);
            }
        }
        if !indices.is_subset(&rows)
            || self.yeti_event.as_ref().is_some_and(|e| {
                self.yeti_spawned == 0
                    || e.wave_index == 0
                    || e.wave_index > stages[self.stage_index].total_waves()
                    || e.target_seat == 0
                    || !indices.contains(&(e.target_seat - 1))
            })
        {
            return Err(INVALID);
        }
        Ok(())
    }
    fn summary(&self, config: &GameConfig) -> RunSaveSummary {
        let d = Difficulty::from_u8(self.difficulty).unwrap();
        let stage = build_configured_run_stages(d, config)[self.stage_index];
        let rows = if self.stage_index + 1 == self.total_regular_stages
            && config.boolean(&["boss_zomboss", "enabled"], true)
        {
            5
        } else {
            match self.mutators.active_mutator_id() {
                Some(FULL_POOL) => 6,
                Some(COLUMN_LIKE_YOU_SEE_EM) => 5,
                _ => stage.map.rows(),
            }
        };
        let left = (0..rows)
            .filter(|&r| {
                self.used_mower_rows & (1 << crate::stage::row_to_mower_slot(r, rows == 6).unwrap())
                    == 0
            })
            .count() as u8;
        RunSaveSummary {
            difficulty: self.difficulty,
            difficulty_name: d.config_key().into(),
            stage_index: self.stage_index + 1,
            total_stages: self.total_regular_stages,
            seat_count: self.seats.len(),
            lawn_rows: rows,
            used_mower_rows: self.used_mower_rows,
            mowers_remaining: left,
            mowers_total: rows,
            active_mutator_id: self.mutators.active_mutator_id.clone(),
            enemy_hexes: self.active_enemy_hexes.clone(),
            seats: self
                .seats
                .iter()
                .map(|s| {
                    let mut core_hexes = s.held_augments.clone();
                    core_hexes.sort_by_key(|v| std::cmp::Reverse(v.tier));
                    SavedSeatSummary {
                        seat_id: s.seat_index + 1,
                        last_nickname: s.last_nickname.clone(),
                        coop_partner_nickname: s.coop_partner_nickname.clone(),
                        level: s.claimed_level,
                        card_slot_limit: s.build.base_seed_slots
                            + u8::from(s.build.bonus_slot_index >= 0),
                        unlocked_plant_count: s.build.owned_seeds.len(),
                        core_hexes,
                        personal_corruptions: s.personal_corruptions.clone(),
                    }
                })
                .collect(),
        }
    }
}
pub(crate) fn valid_uid(id: &str) -> bool {
    id.len() == 36
        && Uuid::parse_str(id)
            .is_ok_and(|u| u.get_version_num() == 4 && u.get_variant() == uuid::Variant::RFC4122)
}

impl RoomState {
    pub(crate) fn from_checkpoint(
        id: String,
        mut settings: RoomSettings,
        now: Instant,
        config: std::sync::Arc<GameConfig>,
        cp: RunCheckpoint,
        code: String,
    ) -> Result<Self, RoomError> {
        cp.validate(&config)?;
        settings.capacity = cp.capacity;
        settings.difficulty = cp.difficulty;
        let mut room = Self::with_game_config(id, settings, now, config);
        let known = |key: &str| crate::weather::retired(key) || room.stage_mutator_registry.iter().any(|e| e.id == key);
        if cp.mutators.remaining_weights.keys().any(|key| !known(key))
            || cp
                .mutators
                .active_mutator_id()
                .is_some_and(|key| !known(key))
        {
            return Err(INVALID);
        }
        room.cloud.pending_resume = Some(cp);
        room.cloud.resume_code = Some(code);
        Ok(room)
    }
    pub(crate) fn admit_online(
        &mut self,
        connection: u64,
        admission: RoomAdmission<'_>,
        uid: Option<String>,
        now: Instant,
    ) -> Result<(), RoomError> {
        self.cloud.joining_uid = uid.unwrap_or_default();
        let result = self.admit(connection, admission, now);
        let uid = std::mem::take(&mut self.cloud.joining_uid);
        result?;
        let primary = self.connection_seat(connection);
        let observer = self.observer_connection(connection);
        let partner = self.partner_connection_seat(connection);
        let member = if let Some(seat) = primary {
            self.member_mut(seat)
        } else if let Some(index) = observer {
            self.observers[index].as_mut().unwrap()
        } else {
            self.member_mut(partner.ok_or("SESSION")?)
                .partner
                .as_deref_mut()
                .unwrap()
        };
        if !uid.is_empty() {
            member.cloud.uid = uid;
        }
        Ok(())
    }
    // A partner arriving first may temporarily play on their own saved lawn.
    // Match explicit identities before falling back to names on another device.
    pub(super) fn seat_saved_join(&mut self, mut player: Member) -> bool {
        let cp = self.cloud.pending_resume.as_ref().unwrap();
        let uid = self.cloud.joining_uid.as_str();
        let name = nickname(&player);
        let primary_uid = cp.seats.iter().find(|s| !uid.is_empty() && s.last_client_uid == uid);
        let partner_uid = cp.seats.iter().find(|s| s.coop_partner_uid.as_deref() == Some(uid));
        let primary = primary_uid.or_else(|| {
            cp.seats.iter().find(|s| {
                partner_uid.is_none() && s.last_nickname == name
                    && self.members[s.seat_index].as_ref().is_none_or(|m| {
                        m.cloud.saved_partner_index == Some(s.seat_index)
                    })
            })
        });
        let secondary = partner_uid.or_else(|| {
            cp.seats.iter().find(|s| {
                !name.is_empty() && s.coop_partner_nickname.as_ref() == Some(&name)
            })
        });
        if self.effective_coop_enabled() {
            if let Some(s) = primary {
                let i = s.seat_index;
                if self.members[i].as_ref().is_some_and(|m| {
                    m.cloud.saved_partner_index == Some(i) && !m.host && m.partner.is_none()
                }) {
                    let guest = self.members[i].take().unwrap();
                    player.pair_with(guest, self.match_id);
                    self.members[i] = Some(player);
                    self.clear_swap_for(i + 1);
                    self.coop_invites.clear();
                    return true;
                }
            } else if let Some(s) = secondary {
                let i = s.seat_index;
                // Also survive promotion when a paired 1P leaves during rollback.
                player.cloud.saved_partner_index = Some(i);
                match &mut self.members[i] {
                    None => {
                        self.members[i] = Some(player);
                    }
                    Some(m) if m.partner.is_none() && m.cloud.saved_partner_index != Some(i) => {
                        m.pair_with(player, self.match_id);
                        self.clear_swap_for(i + 1);
                        self.coop_invites.clear();
                    }
                    _ => return false,
                }
                return true;
            }
        }
        if let Some(index) = self.cloud.preferred(&player, &self.members) {
            self.members[index] = Some(player);
            return true;
        }
        false
    }
    fn missing(&self, required: &[u64]) -> Vec<MissingExtensionInfo> {
        let mut list = Vec::new();
        for seat in self.occupied_seats() {
            let m = self.member(seat);
            for (i, player) in std::iter::once(m)
                .chain(m.partner.as_deref().filter(|p| !p.coop_departed))
                .enumerate()
            {
                let missing_slots: Vec<_> = required
                    .iter()
                    .enumerate()
                    .filter_map(|(slot, &hash)| {
                        (hash != 0
                            && !crate::stage::is_map_theme_slot(slot)
                            && player.extensions.get(slot) != Some(&hash))
                        .then_some(slot)
                    })
                    .collect();
                if !missing_slots.is_empty() {
                    list.push(MissingExtensionInfo {
                        seat_id: seat,
                        player_name: nickname(player),
                        is_coop_partner: i == 1,
                        missing_slots,
                    });
                }
            }
        }
        list
    }
    pub(super) fn missing_details(&self) -> String {
        let Some(cp) = &self.cloud.pending_resume else {
            return String::new();
        };
        json!({"missing_extensions":self.missing(&cp.extensions().unwrap())}).to_string()
    }
    pub(super) fn append_cloud(
        &self,
        out: &mut String,
        seat: SeatId,
        viewer: &Member,
        observer: bool,
    ) {
        let cloud = &self.cloud;
        if self.phase == Phase::Waiting && let Some(cp) = &cloud.pending_resume {
            let mut summary = cp.summary(&self.game_config);
            for s in &mut summary.seats {
                s.personal_corruptions.clear();
            }
            let recommended = cp
                .seats
                .iter()
                .find(|s| s.coop_partner_uid.as_ref() == Some(&viewer.cloud.uid))
                .map(|s| s.seat_index + 1);
            let data = json!({
                "is_resumed_room": true,
                "resume_save_code": cloud.resume_code,
                "resume_stage_index": summary.stage_index,
                "resume_total_stages": summary.total_stages,
                "resume_mowers_remaining": summary.mowers_remaining,
                "resume_mowers_total": summary.mowers_total,
                "save_seat_preview": summary.seats,
                "missing_extensions": self.missing(&cp.extensions().unwrap()),
                "recommended_coop_seat": recommended
            });
            let _ = writeln!(out, "ROOM_STATE {data}");
        }
        if let Some(b) = &cloud.binding {
            let _ = writeln!(
                out,
                "CLOUD_SAVE_SLOT {} {} {}",
                b.slot_index,
                b.save_code,
                u8::from(b.retry_available)
            );
        }
        if let Some(status) = &cloud.status {
            let _ = writeln!(out, "{status}");
        }
        if let Some(run) = &self.run
            && !run.cloud.run_id.is_empty()
        {
            let _ = writeln!(out, "CLOUD_RUN {} {}", run.cloud.run_id, run.stage_index);
            if run.cloud.restored
                && !observer
                && matches!(self.phase, Phase::Loading { .. } | Phase::Choosing)
            {
                let m = self.member(seat);
                let mut data = serde_json::to_value(&m.cloud.loadout).unwrap();
                data["held_augments"] = json!(m.earned_augments);
                data["skip_stage_rewards"] = json!(true);
                let _ = writeln!(out, "RESTORE_BUILD {seat} {data}");
            }
        }
    }
    pub(super) fn confirm_loadout(
        &mut self,
        seat: SeatId,
        id: &str,
        index: usize,
        loadout: Loadout,
    ) -> Result<(), RoomError> {
        if self.settings.port.is_some() {
            return Err("COMMAND");
        }
        let run = self.run.as_ref().ok_or("MATCH")?;
        if id.is_empty() || run.cloud.run_id != id || run.stage_index != index {
            return Err("MATCH");
        }
        // A retransmission may race the last PICK. Never replace a confirmed build.
        if run.cloud.loadout_confirmed_seats.contains(&seat) {
            return Ok(());
        }
        if self.phase != Phase::Choosing {
            return Err("MATCH");
        }
        if run.cloud.stage_snapshot_emitted {
            return Ok(());
        }
        let member = self.member(seat);
        if member.augments.iter().any(|a| a.draft.status == 0) {
            eprintln!("[cloud] LOADOUT_READY rejected seat={seat} stage={index}: draft pending");
            return Err("READY");
        }
        if !loadout.valid(
            &run.extensions,
            member.claimed_level,
            &held(member),
            run.mutators.active_mutator_id(),
        ) {
            eprintln!(
                "[cloud] LOADOUT_READY rejected seat={seat} stage={index}: invalid seeds or slots, level={} expected_base={}",
                member.claimed_level, (5 + member.claimed_level).min(10)
            );
            return Err("INVALID");
        }
        self.member_mut(seat).cloud.loadout = loadout;
        self.run
            .as_mut()
            .unwrap()
            .cloud
            .loadout_confirmed_seats
            .insert(seat);
        self.try_build_stage_checkpoint();
        Ok(())
    }
    pub(super) fn try_build_stage_checkpoint(&mut self) {
        let Some(b) = &self.cloud.binding else {
            if self.run.as_ref().is_some_and(|r| !r.cloud.run_id.is_empty()) {
                eprintln!("[cloud] checkpoint skipped: no cloud binding");
            }
            return;
        };
        let Some(run) = &self.run else {
            eprintln!("[cloud] checkpoint skipped: no active run");
            return;
        };
        let stage = run.stage_index;
        let blocked = if b.finalized {
            Some("finalized")
        } else if b.write_token.is_empty() {
            Some("no write permission")
        } else if stage == 0 {
            Some("first stage")
        } else if run.cloud.stage_snapshot_emitted {
            Some("already emitted")
        } else if self.phase != Phase::Choosing {
            Some("not choosing")
        } else if self.enemy_hex_blocks_pick() {
            Some("enemy vote pending")
        } else {
            None
        };
        if let Some(reason) = blocked {
            eprintln!("[cloud] checkpoint stage={stage} skipped: {reason}");
            return;
        }
        for seat in self.occupied_seats() {
            if !run.cloud.loadout_confirmed_seats.contains(&seat) {
                eprintln!("[cloud] checkpoint stage={stage} waiting for seat={seat}");
                return;
            }
            if self.member(seat).augments.iter().any(|a| a.draft.status == 0) {
                eprintln!("[cloud] checkpoint stage={stage} draft pending seat={seat}");
                return;
            }
        }
        let seq = b.next_snapshot_seq.max(b.latest.saturating_add(1));
        let cp = self.checkpoint();
        if let Err(error) = cp.validate(&self.game_config) {
            eprintln!("[cloud] checkpoint stage={stage} invalid: {error}");
            self.cloud.status = Some(format!(
                "CLOUD_SAVE_STATUS failed {} INVALID_CHECKPOINT",
                b.save_code
            ));
            return;
        }
        eprintln!("[cloud] checkpoint stage={stage} enqueue seq={seq}");
        self.run.as_mut().unwrap().cloud.stage_snapshot_emitted = true;
        self.cloud.enqueue(Box::new(FailedSnapshotPayload {
            snapshot_seq: seq,
            summary: cp.summary(&self.game_config),
            checkpoint: cp,
        }));
    }
    pub(super) fn retry_cloud(&mut self, host: bool) -> Result<(), RoomError> {
        if self.settings.port.is_some() {
            return Err("COMMAND");
        }
        require_host(host)?;
        let b = self.cloud.binding.as_mut().ok_or("CLOUD_SAVE_DISABLED")?;
        if self.phase != Phase::Choosing
            || b.finalized
            || !b.retry_available
            || b.write_token.is_empty()
        {
            return Err("RETRY_UNAVAILABLE");
        }
        let payload = b.last_failed_snapshot.take().ok_or("RETRY_UNAVAILABLE")?;
        self.cloud.enqueue(payload);
        Ok(())
    }
    fn checkpoint(&self) -> RunCheckpoint {
        let r = self.run.as_ref().unwrap();
        let seats = self
            .occupied_seats()
            .map(|seat| {
                let m = self.member(seat);
                let p = m.partner.as_deref().filter(|p| !p.coop_departed);
                SavedSeat {
                    seat_index: seat - 1,
                    last_client_uid: m.cloud.uid.clone(),
                    last_nickname: nickname(m),
                    last_avatar_id: m.avatar,
                    coop_partner_uid: p.map(|p| p.cloud.uid.clone()).filter(|u| !u.is_empty()),
                    coop_partner_nickname: p.map(nickname),
                    entry_experience: m.progress.as_ref().unwrap().entry_experience,
                    claimed_level: m.claimed_level,
                    build: m.cloud.loadout.clone(),
                    held_augments: held(m),
                    personal_corruptions: m.personal_corruptions.clone(),
                }
            })
            .collect();
        RunCheckpoint {
            schema_version: 1,
            protocol_version: 30,
            run_id: r.cloud.run_id.clone(),
            config_hash: self.game_config.hash().into(),
            required_extensions: r.extensions.iter().map(ToString::to_string).collect(),
            capacity: self.settings.capacity,
            difficulty: self.settings.difficulty,
            initial_multiplayer: r.initial_multiplayer,
            stage_index: r.stage_index,
            total_regular_stages: r.stages.len(),
            used_mower_rows: self.used_mower_rows,
            augment_tiers: self.augment_tiers,
            wave_seed: r.wave_seed,
            yeti_spawned: r.yeti_spawned,
            yeti_event: r.yeti_event.map(|e| SavedYetiEvent {
                wave_index: e.wave_index,
                target_seat: e.target_seat,
            }),
            stage_participants: r.stage_participants,
            weather: r.weather,
            mutators: r.mutators.clone(),
            team_pact_stats:r.team_pact_stats.iter().filter(|e|crate::hex_corruption::prismatic_bit(&e.id).is_none()).cloned().collect(),
            team_pact_mask:r.team_pact_stats.iter().filter_map(|e|crate::hex_corruption::prismatic_bit(&e.id)).fold(0,|m,b|m|(1<<b)),
            active_enemy_hexes: r.active_enemy_hexes.iter().map(|s| s.to_string()).collect(),
            enemy_hex_tier: r.enemy_hex_tier,
            enemy_hex_selected: r
                .enemy_hex_vote
                .as_ref()
                .and_then(|v| v.selected.map(|i| v.candidates[i].to_string())),
            results_rows: r
                .results
                .rows
                .iter()
                .map(|(&seat, v)| SavedResultRow {
                    seat_index: seat - 1,
                    name: v.name.clone(),
                    opted_in: v.opted_in,
                    damage: v.damage,
                    sun: v.sun,
                    cards: v.cards,
                })
                .collect(),
            results_enhanced: r
                .results
                .enhanced
                .unwrap_or_else(|| r.results.rows.values().all(|r| r.opted_in)),
            seats,
            stage_map_themes: r.stages.iter().map(|s| s.map_theme as u8).collect(),
        }
    }
    pub(super) fn start_resumed_run(&mut self, now: Instant) -> Result<(), RoomError> {
        let cp = self.cloud.pending_resume.as_ref().ok_or(INVALID)?;
        let ext = cp.extensions()?;
        if !self.missing(&ext).is_empty() {
            return Err("EXTENSIONS_MISSING");
        }
        for s in &cp.seats {
            let m = self.members[s.seat_index].as_ref().ok_or("READY")?;
            if !m.online() || (!m.host && !m.ready) {
                return Err("READY");
            }
            if let Some(p) = m.partner.as_deref().filter(|p| !p.coop_departed)
                && (!m.coop_capable
                    || m.coop_revision != 2
                    || !p.coop_capable
                    || p.coop_revision != 2
                    || !p.online())
            {
                return Err("COOP_VERSION");
            }
        }
        let d = Difficulty::from_u8(cp.difficulty).ok_or(INVALID)?;
        let mut stages = build_configured_run_stages(d, &self.game_config);
        for (stage, &raw_theme) in stages.iter_mut().zip(&cp.stage_map_themes) {
            let theme = crate::stage::MapTheme::from_u8(raw_theme);
            if theme.base_map().is_none_or(|base| base == stage.map) {
                stage.map_theme = theme;
            }
        }
        let mut run = self.fresh_run(stages, d, ext);
        run.cloud.run_id = cp.run_id.clone();
        run.cloud.restored = true;
        run.cloud.stage_snapshot_emitted = true;
        run.stage_index = cp.stage_index;
        run.initial_multiplayer = cp.initial_multiplayer;
        run.stage_participants = cp.stage_participants;
        run.wave_seed = cp.wave_seed;
        run.yeti_spawned = cp.yeti_spawned;
        run.yeti_event = cp.yeti_event.as_ref().map(|v| YetiEvent {
            wave_index: v.wave_index,
            target_seat: v.target_seat,
        });
        run.mutators = cp.mutators.clone();
        run.mutators.remaining_weights.retain(|id,_| !crate::weather::retired(id));
        use crate::weather::Weather;
        run.weather = match run.mutators.active_mutator_id() {
            Some("acid_rain") => Weather::AcidRain,
            Some(SNOW_SKATING) => Weather::HeavySnow,
            _ => cp.weather,
        };
        if run.mutators.active_mutator_id().is_some_and(crate::weather::retired) {
            run.mutators.active_mutator_id = None;
        }
        if !run.weather.allowed(run.current_stage().map_theme, run.mutators.active_mutator_id()==Some(LIGHTNING_NIGHT)) {
            run.weather=Weather::Clear;
        }
        run.team_pact_stats=cp.team_pact_stats.clone();
        for (bit,id) in crate::hex_corruption::PRISMATIC_AFFIXES.iter().enumerate(){
            if cp.team_pact_mask&(1<<bit)!=0 {run.team_pact_stats.push(crate::hex_corruption::PersonalCorruptionEntry{id:id.to_string(),tier:3});}
        }
        run.active_enemy_hexes = cp
            .active_enemy_hexes
            .iter()
            .map(|s| enemy(s))
            .collect::<Result<_, _>>()?;
        run.enemy_hex_tier = cp.enemy_hex_tier;
        if let (Some(tier), Some(id)) = (cp.enemy_hex_tier, &cp.enemy_hex_selected) {
            let selected = enemy(id)?;
            // Only the selected ID survives. Restored ballots are never offered or published.
            run.enemy_hex_vote = Some(enemy_hex::EnemyHexVote {
                tier,
                candidates: [selected; 2],
                votes: Default::default(),
                deadline: now,
                selected: Some(0),
            });
        }
        let is_score = self.settings.game_mode == GameMode::Score;
        run.results.enhanced = Some(cp.results_enhanced);
        for v in &cp.results_rows {
            run.results.rows.insert(
                v.seat_index + 1,
                results::ResultRow {
                    name: v.name.clone(),
                    opted_in: v.opted_in,
                    damage: if is_score { v.damage } else { 0 },
                    sun: v.sun,
                    cards: v.cards,
                    ..Default::default()
                },
            );
        }
        run.results.prepare_stage();
        let seats: Vec<_> = self.occupied_seats().collect();
        generate_waves_for_seats(
            &mut run,
            &self.game_config,
            d,
            GameMode::Race,
            &seats,
            cp.enemy_hex_selected.as_deref() == Some("steel_reinforcement"),
        );
        if cp.stage_index + 1 == cp.total_regular_stages
            && self.game_config.boolean(&["boss_zomboss", "enabled"], true)
        {
            run.boss = Some(crate::boss_zomboss::BossState::new(
                &self.game_config,
                d,
                seats.len(),
            ));
        } else {
            let puppeteer_cfg = self.game_config.boss_puppeteer();
            let full_pool = run.mutators.active_mutator_id() == Some(FULL_POOL);
            if !full_pool && puppeteer_cfg.enabled && !seats.is_empty() {
                run.puppeteer = Some(crate::boss_puppeteer::PuppeteerState::new(
                    seats[0],
                    &puppeteer_cfg,
                ));
            }
        }
        run.lightning_remaining = if run.mutators.active_mutator_id() == Some(SNOW_SKATING) {
            snow_interval(&self.game_config, d)
        } else {
            self.lightning_night.next_interval()
        };
        let rows = run.current_stage().map.rows();
        let mut combat = Room::with_game_config(&vec![rows; cp.capacity], self.game_config.clone(), &run.extensions)
            .map_err(|_| INVALID)?;
        for (i, m) in self.members.iter().enumerate() {
            if m.is_none() {
                combat.remove_seat(i + 1).map_err(|_| INVALID)?;
            }
        }
        // Keep the original checkpoint through Loading and Choosing for rollback.
        let saved_seats = cp.seats.clone();
        self.augment_tiers = cp.augment_tiers;
        self.used_mower_rows = cp.used_mower_rows;
        // The room may host a fresh ranked run after this restored one ends.
        self.speedrun.active = None;
        for s in saved_seats {
            let m = self.member_mut(s.seat_index + 1);
            m.progress = Some(PlayerProgress {
                entry_experience: s.entry_experience,
                ..Default::default()
            });
            m.claimed_level = s.claimed_level;
            m.earned_augments = s.held_augments;
            m.personal_corruptions = s.personal_corruptions;
            m.augments.clear();
            m.plant_picks = 0;
            m.cloud.loadout = s.build;
            m.loaded = false;
            m.picked = false;
            m.enemy_hex_ready = true;
            m.notice = None;
            let has = |t, id: &str| m.earned_augments.iter().any(|h| h.tier == t && h.id == id);
            m.has_colony_resonance = has(2, COLONY_RESONANCE_AUGMENT);
            m.has_absolute_zero = has(2, ABSOLUTE_ZERO_AUGMENT);
            m.has_glacial_epoch = has(3, GLACIAL_EPOCH_AUGMENT);
        }
        self.swaps.clear();
        self.coop_invites.clear();
        self.mowing_seats.fill(None);
        self.ice_cast_receipts.clear();
        self.charm_kill_xp_receipts.clear();
        self.stats = None;
        self.run = Some(run);
        self.combat = Some(combat);
        self.match_id += 1;
        self.phase = Phase::Loading {
            remaining: LOAD_TIMEOUT,
            last_tick: now,
        };
        Ok(())
    }
}

#[cfg(test)]
#[path = "cloud_save_tests.rs"]
pub(crate) mod tests;
