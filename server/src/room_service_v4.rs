use std::{fmt::Write as _, time::Instant};

use crate::{
    hex_corruption::{HexCorruptionConfig, PersonalCorruptionEntry},
    room::SeatId,
    room_wire::{CombatWire, append_deliveries},
    stage::{Difficulty, GameMode, MAX_DIFFICULTY},
};

use super::{
    AugmentDraft, MAX_NAME_BYTES, MAX_PASSWORD_BYTES, MemberProfile, Phase, RoomAdmission, RoomError,
    RoomSettings, RoomState, validate_hex,
};

#[derive(Default)]
pub(super) struct SyncCacheEntry {
    rev: u64,
    discrete_key: Option<String>,
}

#[derive(Default)]
struct SyncClocks {
    boss: Option<(u64, u64)>,
    endless_ms: Option<u64>,
    rush_ms: Vec<u64>,
    snow_ticks: Option<u64>,
    finish_ms: Option<u64>,
    vote_ms: Option<u64>,
    kick_vote_ms: Option<u64>,
}

fn parse_sync_known_rev(parts: &[&str]) -> Option<u64> {
    match parts {
        ["SYNC", rev] | ["SYNC", "RESULTS", rev] | ["SYNC", "RESULTS", "ANIM", rev] => {
            rev.parse::<u64>().ok()
        }
        _ => None,
    }
}

fn is_oneshot_sync_line(line: &str) -> bool {
    line.starts_with("ZOMBIE ")
        || line.starts_with("SUN ")
        || line.starts_with("CARD ")
        || line.starts_with("CARDHEX ")
        || line.starts_with("REFUND ")
        || line.starts_with("BURN_CREDIT ")
        || line.starts_with("POISON_CREDIT ")
        || line.starts_with("CHARMKILLXP ")
        || line.starts_with("ICEFIELDS ")
        || line.starts_with("SNOWSENT ")
        || line.starts_with("SNOWSTACK ")
        || line.starts_with("COOP_COINS_CREDIT ")
        || line.starts_with("CHAT_MSG ")
}

fn normalize_sync_reply(reply: &str) -> (bool, String, SyncClocks) {
    let mut discrete = String::with_capacity(reply.len());
    let mut clocks = SyncClocks::default();
    for line in reply.lines() {
        if is_oneshot_sync_line(line) {
            return (true, String::new(), clocks);
        }
        if line.starts_with("BOSS ") {
            let tokens: Vec<&str> = line.split_ascii_whitespace().collect();
            if tokens.len() == 23 {
                if let (Ok(act_ms), Ok(hij_ms)) = (tokens[11].parse::<u64>(), tokens[13].parse::<u64>()) {
                    if act_ms > 0 || hij_ms > 0 {
                        clocks.boss = Some((act_ms, hij_ms));
                    }
                    for (idx, tok) in tokens.iter().enumerate() {
                        if idx > 0 {
                            discrete.push(' ');
                        }
                        if idx == 11 && act_ms > 0 {
                            discrete.push('*');
                        } else if idx == 13 && hij_ms > 0 {
                            discrete.push('*');
                        } else {
                            discrete.push_str(tok);
                        }
                    }
                    discrete.push('\n');
                    continue;
                }
            }
        } else if line.starts_with("ENDLESS ") {
            let tokens: Vec<&str> = line.split_ascii_whitespace().collect();
            if tokens.len() == 4 {
                if let Ok(rem_ms) = tokens[3].parse::<u64>() {
                    if rem_ms > 0 {
                        clocks.endless_ms = Some(rem_ms);
                        let _ = writeln!(discrete, "{} {} {} *", tokens[0], tokens[1], tokens[2]);
                        continue;
                    }
                }
            }
        } else if line.starts_with("RUSH_STATE ") {
            let tokens: Vec<&str> = line.split_ascii_whitespace().collect();
            if tokens.len() >= 4 {
                if let Ok(count) = tokens[3].parse::<usize>() {
                    if count > 0 && tokens.len() == 4 + count {
                        let mut parsed = Vec::with_capacity(count);
                        let mut line_buf = format!("{} {} {} {}", tokens[0], tokens[1], tokens[2], tokens[3]);
                        let mut ok = true;
                        for tok in &tokens[4..] {
                            if let Some((mult, rem)) = tok.split_once(':')
                                && let Ok(rem_ms) = rem.parse::<u64>()
                            {
                                parsed.push(rem_ms);
                                let _ = write!(line_buf, " {mult}:*");
                            } else {
                                ok = false;
                                break;
                            }
                        }
                        if ok {
                            clocks.rush_ms = parsed;
                            discrete.push_str(&line_buf);
                            discrete.push('\n');
                            continue;
                        }
                    }
                }
            }
        } else if line.starts_with("STAGE ") {
            let tokens: Vec<&str> = line.split_ascii_whitespace().collect();
            if tokens.len() >= 22 {
                if let Ok(snow_ticks) = tokens[20].parse::<u64>() {
                    if snow_ticks > 0 {
                        clocks.snow_ticks = Some(snow_ticks);
                        for (idx, tok) in tokens.iter().enumerate() {
                            if idx > 0 {
                                discrete.push(' ');
                            }
                            if idx == 20 {
                                discrete.push('*');
                            } else {
                                discrete.push_str(tok);
                            }
                        }
                        discrete.push('\n');
                        continue;
                    }
                }
            }
        } else if line.starts_with("RESULTS ") {
            let tokens: Vec<&str> = line.split_ascii_whitespace().collect();
            if tokens.len() == 3 {
                if let Ok(rem_ms) = tokens[2].parse::<u64>() {
                    if rem_ms > 0 {
                        clocks.finish_ms = Some(rem_ms);
                        let _ = writeln!(discrete, "{} {} *", tokens[0], tokens[1]);
                        continue;
                    }
                }
            }
        } else if line.starts_with("ENEMY_HEX_VOTE_START ") {
            let tokens: Vec<&str> = line.split_ascii_whitespace().collect();
            if tokens.len() >= 8 {
                if let Ok(rem_ms) = tokens[7].parse::<u64>() {
                    if rem_ms > 0 {
                        clocks.vote_ms = Some(rem_ms);
                        for (idx, tok) in tokens.iter().enumerate() {
                            if idx > 0 {
                                discrete.push(' ');
                            }
                            if idx == 7 {
                                discrete.push('*');
                            } else {
                                discrete.push_str(tok);
                            }
                        }
                        discrete.push('\n');
                        continue;
                    }
                }
            }
        } else if line.starts_with("KICK_VOTE ") {
            let tokens: Vec<&str> = line.split_ascii_whitespace().collect();
            if tokens.len() >= 10 {
                if let Ok(rem_ms) = tokens[4].parse::<u64>() {
                    clocks.kick_vote_ms = Some(rem_ms);
                    for (idx, tok) in tokens.iter().enumerate() {
                        if idx > 0 {
                            discrete.push(' ');
                        }
                        if idx == 4 {
                            discrete.push('*');
                        } else {
                            discrete.push_str(tok);
                        }
                    }
                    discrete.push('\n');
                    continue;
                }
            }
        }
        discrete.push_str(line);
        discrete.push('\n');
    }
    (false, discrete, clocks)
}

fn format_sync_ok(rev: u64, clocks: &SyncClocks) -> String {
    let mut out = format!("SYNC_OK {rev}");
    if let Some((act_ms, hij_ms)) = clocks.boss {
        let _ = write!(out, " B {act_ms} {hij_ms}");
    }
    if let Some(rem_ms) = clocks.endless_ms {
        let _ = write!(out, " E {rem_ms}");
    }
    if !clocks.rush_ms.is_empty() {
        out.push_str(" R ");
        for (i, rem_ms) in clocks.rush_ms.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            let _ = write!(out, "{rem_ms}");
        }
    }
    if let Some(snow_ticks) = clocks.snow_ticks {
        let _ = write!(out, " S {snow_ticks}");
    }
    if let Some(rem_ms) = clocks.finish_ms {
        let _ = write!(out, " F {rem_ms}");
    }
    if let Some(rem_ms) = clocks.vote_ms {
        let _ = write!(out, " V {rem_ms}");
    }
    if let Some(rem_ms) = clocks.kick_vote_ms {
        let _ = write!(out, " K {rem_ms}");
    }
    out.push('\n');
    out
}

fn inject_sync_rev(reply: String, rev: u64) -> String {
    let tag = format!("SYNC_REV {rev}\n");
    let mut insert_at = None;
    let mut offset = 0usize;
    for line in reply.split_inclusive('\n') {
        if line.starts_with("STATE ") || line == "OK\n" {
            insert_at = Some(offset);
        }
        offset += line.len();
    }
    if let Some(pos) = insert_at {
        let mut out = String::with_capacity(reply.len() + tag.len());
        out.push_str(&reply[..pos]);
        out.push_str(&tag);
        out.push_str(&reply[pos..]);
        out
    } else {
        let mut out = String::with_capacity(reply.len() + tag.len());
        out.push_str(&tag);
        out.push_str(&reply);
        out
    }
}

pub(super) fn validate_loadout_preview(slots: &str, pool: &str, picked: &str) -> Option<String> {
    fn seed_list(text: &str, limit: usize) -> Option<Vec<u8>> {
        if text == "-" {
            return Some(Vec::new());
        }
        let seeds: Vec<u8> = text.split(',').map(str::parse).collect::<Result<_, _>>().ok()?;
        (seeds.len() <= limit && seeds.iter().all(|seed| matches!(*seed, 0..=49 | 53 | 75..=81))).then_some(seeds)
    }
    let capacity: usize = slots.parse().ok()?;
    if !(1..=11).contains(&capacity) || pool.len() > 168 || picked.len() > capacity * 6 - 1 {
        return None;
    }
    let plants = seed_list(pool, 57)?;
    let cards = seed_list(picked, capacity * 2)?;
    let mut owned = [false; 82];
    for plant in plants {
        if plant == 49 { return None; }
        let flag = owned.get_mut(plant as usize)?;
        if std::mem::replace(flag, true) {
            return None;
        }
    }
    let mut selected = [false; 82];
    if cards.len() % 2 != 0 {
        return None;
    }
    for pair in cards.chunks_exact(2) {
        let (seed, imitater) = (pair[0] as usize, pair[1]);
        if !*owned.get(seed)? || std::mem::replace(&mut selected[seed], true)
            || (seed == 48 && (!crate::room::is_imitater_target(imitater) || !owned[imitater as usize])) || (seed != 48 && imitater != 49)
        {
            return None;
        }
    }
    Some(format!("{capacity} {pool} {picked}"))
}

fn append_waves(reply: &mut String, waves: &[Vec<crate::stage::ZombieSpawn>]) {
    for (index, wave) in waves.iter().enumerate() {
        write!(reply, "WAVE {} ", index + 1).expect("string writer");
        if wave.is_empty() {
            reply.push('-');
        }
        for (index, zombie) in wave.iter().enumerate() {
            if index > 0 {
                reply.push(',');
            }
            write!(reply, "{}", zombie.kind).expect("string writer");
            let armor = zombie.armor;
            if armor != crate::stage::SpawnArmor::default() {
                write!(reply, ":{}:{}:{}", armor.helm_type.unwrap_or(0),
                    armor.extra_helm_type.unwrap_or(0), armor.shield_type.unwrap_or(0))
                    .expect("string writer");
            }
        }
        reply.push('\n');
    }
}

pub(super) enum RoomCommand<'a> {
    #[cfg(feature = "online-server")]
    LoadoutReady {
        run_id: &'a str,
        stage_index: usize,
        owned_seeds: Vec<i32>,
        transmutation_used: bool,
        base_seed_slots: u8,
        bonus_slot_index: i32,
    },
    #[cfg(feature = "online-server")]
    CloudSaveRetry,
    Ping,
    Sync(bool, bool),
    AckElementCredit(&'a str, &'a str, &'a str, Option<&'a str>),
    Close,
    Leave,
    Avatar(&'a str),
    Ready(bool),
    Move(&'a str),
    Swap(&'a str, &'a str),
    SwapReply(bool, &'a str),
    SwapCancel,
    Configure(&'a [&'a str]),
    Kick(&'a str, &'a str),
    KickVoteCast(&'a str, &'a str),
    Start,
    Load(&'a str),
    Pick(&'a str),
    Unpick(&'a str),
    PrepReady(&'a str),
    PrepUnready(&'a str),
    PlantPreview(&'a str, &'a str, &'a [&'a str]),
    LoadoutPreview(&'a str, &'a str, &'a str, &'a str),
    TestHex(&'a str, &'a str),
    Augment(&'a str, &'a [&'a str]),
    AugmentReroll(&'a str, &'a [&'a str]),
    PlantReroll(&'a str, &'a str, &'a str, &'a str),
    EnemyHexReady(&'a str),
    EnemyHexVoteCast(&'a str, &'a str),
    Waves(&'a str),
    Cancel(&'a str),
    Match(&'a str, &'a [&'a str]),
    Unknown,
}

impl<'a> RoomCommand<'a> {
    fn parse(parts: &'a [&'a str]) -> Self {
        match parts {
            #[cfg(feature = "online-server")]
            [
                "LOADOUT_READY",
                id,
                index,
                seeds,
                used @ ("0" | "1"),
                base,
                bonus,
            ] if seeds.len() <= 200 => {
                match (
                    index.parse(),
                    seeds
                        .split(',')
                        .map(str::parse)
                        .collect::<Result<Vec<_>, _>>(),
                    base.parse(),
                    bonus.parse(),
                ) {
                    (
                        Ok(stage_index),
                        Ok(owned_seeds),
                        Ok(base_seed_slots),
                        Ok(bonus_slot_index),
                    ) => Self::LoadoutReady {
                        run_id: id,
                        stage_index,
                        owned_seeds,
                        transmutation_used: *used == "1",
                        base_seed_slots,
                        bonus_slot_index,
                    },
                    _ => Self::Unknown,
                }
            }
            #[cfg(feature = "online-server")]
            ["CLOUD_SAVE_RETRY"] => Self::CloudSaveRetry,
            ["PING"] => Self::Ping,
            ["SYNC"] => Self::Sync(false, false),
            ["SYNC", rev] if rev.parse::<u64>().is_ok() => Self::Sync(false, false),
            ["SYNC", "RESULTS"] => Self::Sync(true, false),
            ["SYNC", "RESULTS", rev] if rev.parse::<u64>().is_ok() => Self::Sync(true, false),
            ["SYNC", "RESULTS", "ANIM"] => Self::Sync(true, true),
            ["SYNC", "RESULTS", "ANIM", rev] if rev.parse::<u64>().is_ok() => Self::Sync(true, true),
            ["ACKBC", match_id, from, sequence] => Self::AckElementCredit(match_id, from, sequence, None),
            ["ACKPC", match_id, from, sequence, child] => Self::AckElementCredit(match_id, from, sequence, Some(child)),
            ["CLOSE"] => Self::Close,
            ["LEAVE"] => Self::Leave,
            ["AVATAR", avatar] => Self::Avatar(avatar),
            ["READY", ready @ ("0" | "1")] => Self::Ready(*ready == "1"),
            ["MOVE", target] => Self::Move(target),
            ["SWAP", target, member_id] => Self::Swap(target, member_id),
            ["SWAPREPLY", accept @ ("0" | "1"), requester_id] => {
                Self::SwapReply(*accept == "1", requester_id)
            }
            ["SWAPCANCEL"] => Self::SwapCancel,
            ["CONFIG", settings @ ..] => Self::Configure(settings),
            ["KICK", target, member_id] => Self::Kick(target, member_id),
            ["KICK_VOTE_CAST", seq, choice] => Self::KickVoteCast(seq, choice),
            ["START"] => Self::Start,
            ["LOAD", id] => Self::Load(id),
            ["PICK", id] => Self::Pick(id),
            ["UNPICK", id] => Self::Unpick(id),
            ["PREP_READY", id] => Self::PrepReady(id),
            ["PREP_UNREADY", id] => Self::PrepUnready(id),
            ["PLANT_PREVIEW", id, round, seeds @ ..] => Self::PlantPreview(id, round, seeds),
            ["LOADOUT_PREVIEW", id, slots, pool, picked] => Self::LoadoutPreview(id, slots, pool, picked),
            ["TESTHEX", id, flags] => Self::TestHex(id, flags),
            ["AUGMENT", id, fields @ ..] => Self::Augment(id, fields),
            ["AUGMENT_REROLL", id, fields @ ..] => Self::AugmentReroll(id, fields),
            ["PLANT_REROLL", id, seq, round, slot_idx] => Self::PlantReroll(id, seq, round, slot_idx),
            ["ENEMY_HEX_READY", id] => Self::EnemyHexReady(id),
            ["ENEMY_HEX_VOTE_CAST", id, hex] => Self::EnemyHexVoteCast(id, hex),
            ["WAVES", id] => Self::Waves(id),
            ["CANCEL", id] => Self::Cancel(id),
            ["M", id, combat @ ..] => Self::Match(id, combat),
            _ => Self::Unknown,
        }
    }

    pub(super) fn closed_reply(&self) -> Option<&'static str> {
        match self {
            Self::Close => Some("CLOSED\n"),
            Self::Leave => Some("LEFT\n"),
            _ => None,
        }
    }
}

fn append_held_augments(reply: &mut String, match_id: u64, member: &super::Member) {
    write!(reply, "HELD_AUGMENTS {match_id} {}", member.id).expect("string writer");
    for h in member.earned_augments.iter().cloned()
        .chain(member.augments.iter().flat_map(|slot| slot.earned()))
    {
        write!(reply, " {}:{}:{}", h.tier, u8::from(h.from_transmutation), h.id).expect("string writer");
    }
    reply.push('\n');
}

fn append_augment_slot_line(
    reply: &mut String,
    match_id: u64,
    member: &super::Member,
    idx: usize,
    slot: &super::AugmentSlot,
) {
    let draft = &slot.draft;
    write!(
        reply,
        "AUGMENT {} {} {} {} {} {} {} {} {}",
        match_id,
        member.id,
        idx + 1,
        slot.tier,
        u8::from(member.picked),
        draft.revision,
        draft.refreshes,
        draft.status,
        if draft.selected.is_empty() { "-" } else { &draft.selected }
    )
    .expect("string writer");
    for id in &draft.candidates {
        write!(reply, " {id}").expect("string writer");
    }
    for (quality, id) in &draft.rewards {
        write!(reply, " {quality}:{id}").expect("string writer");
    }
    write!(reply, " SLOTS {}", slot.source.as_u8()).expect("string writer");
    for slot_state in &draft.slots {
        crate::room_wire::append_draft_slot(reply, slot_state);
    }
    reply.push('\n');
}

fn append_augment_drafts(reply: &mut String, match_id: u64, member: &super::Member) {
    for (idx, slot) in member.augments.iter().enumerate() {
        append_augment_slot_line(reply, match_id, member, idx, slot);
    }
}

fn append_stage_sun(reply: &mut String, match_id: u64, member: &super::Member) {
    writeln!(
        reply,
        "STAGE_SUN {} {} {} {} {} {}",
        match_id,
        member.stage_sun_budget,
        member.plant_reroll_tiers[0],
        member.plant_reroll_tiers[1],
        member.plant_reroll_tiers[2],
        member.free_reroll_charges,
    )
    .expect("string writer");
}

fn perk_selectable(config: &crate::game_config::GameConfig, id: &str) -> bool {
    if id == "family-lobber-meteor-rain" {
        let ms = config.meteor_shower();
        return ms.enabled && ms.weight > 0;
    }
    config.boolean(&["perks", id, "enabled"], true)
        && config.int(&["perks", id, "weight"], 1, 0, 10_000) > 0
}

fn append_personal_corruptions(
    reply: &mut String,
    match_id: u64,
    member: &super::Member,
    hex_cfg: &HexCorruptionConfig,
) {
    let snap = hex_cfg.aggregate_snapshot(&member.personal_corruptions);
    let sun_pen = hex_cfg.opening_sun_penalty(&member.personal_corruptions);
    let supply_shortage = hex_cfg.supply_shortage_penalty(&member.personal_corruptions);
    write!(
        reply,
        "PERSONAL_CORRUPTIONS {} {} {} {} {} {} {} {} {} {} {} {}",
        match_id,
        member.id,
        snap.hp_bonus_pct,
        snap.armor_bonus_pct,
        snap.speed_bonus_pct,
        snap.bite_bonus_pct,
        snap.elem_resist_pct,
        snap.prismatic_mask,
        sun_pen,
        supply_shortage,
        snap.global_dr_bp,
        snap.explosive_resist_bp,
    )
    .expect("string writer");
    let mut emitted_prismatic_mask: u8 = 0;
    for entry in member.personal_corruptions.iter().chain(&hex_cfg.team) {
        if let Some(bit) = crate::hex_corruption::prismatic_bit(&entry.id) {
            let flag = 1u8 << bit;
            if emitted_prismatic_mask & flag != 0 {
                continue;
            }
            emitted_prismatic_mask |= flag;
        }
        write!(reply, " {}:{}", entry.tier, entry.id).expect("string writer");
    }
    reply.push('\n');
}

impl RoomState {
    pub(super) fn handshake_v4(
        &mut self,
        connection: u64,
        local: bool,
        host_secret: &str,
        parts: &[&str],
        now: Instant,
    ) -> Result<(), RoomError> {
        self.tick(now);
        self.ensure_open()?;
        let [
            mode @ ("HOST" | "JOIN" | "WATCH" | "RESUME"),
            version,
            requested,
            rest @ ..,
        ] = parts
        else {
            return Err("COMMAND");
        };
        if *version != super::ROOM_HANDSHAKE_VERSION {
            return Err("VERSION");
        }
        if *requested != self.id && (!matches!(*mode, "JOIN" | "WATCH") || *requested != "-") {
            return Err("NOT_FOUND");
        }
        let (extensions, rest) = super::split_extensions(rest)?;
        let admission = match (*mode, rest) {
            ("HOST", [secret, key, identity, avatar, name_hex, sunflower_trophy]) => {
                if !local || *secret != host_secret {
                    return Err("NOT_HOST");
                }
                let sunflower_trophy = super::parse_sunflower_trophy(sunflower_trophy)?;
                RoomAdmission::Host(MemberProfile {
                    extensions: &extensions,
                    key,
                    identity,
                    avatar,
                    name_hex,
                    sunflower_trophy,
                })
            }
            ("JOIN", [key, identity, avatar, name_hex, password_hex, sunflower_trophy]) => RoomAdmission::Join {
                profile: MemberProfile {
                    extensions: &extensions,
                    key,
                    identity,
                    avatar,
                    name_hex,
                    sunflower_trophy: super::parse_sunflower_trophy(sunflower_trophy)?,
                },
                password_hex,
            },
            ("WATCH", [key, identity, avatar, name_hex, password_hex, sunflower_trophy]) => RoomAdmission::Watch {
                profile: MemberProfile {
                    extensions: &extensions,
                    key,
                    identity,
                    avatar,
                    name_hex,
                    sunflower_trophy: super::parse_sunflower_trophy(sunflower_trophy)?,
                },
                password_hex,
            },
            ("RESUME", [key]) => RoomAdmission::Resume { key, extensions: &extensions },
            _ => return Err("COMMAND"),
        };
        self.admit(connection, admission, now)
    }

    pub(super) fn discovery(&self) -> Option<String> {
        if self.phase == Phase::Closed {
            return None;
        }
        let host = self.member(self.host_seat()?);
        Some(format!(
            "PVZ_RELAY_ROOM 4 {} {} {} {} {} {} {} {} {} {} {}",
            self.id,
            self.settings.port?,
            self.settings.capacity,
            self.members.iter().flatten().count(),
            self.settings.difficulty,
            self.settings.locked(),
            self.settings.name,
            host.name,
            u8::from(self.phase != Phase::Waiting),
            u8::from(self.settings.allow_spectate),
            self.settings.game_mode.as_u8(),
        ))
    }

    pub(super) fn control_port(&mut self, id: &str, now: Instant) -> Result<u16, RoomError> {
        self.tick(now);
        if self.id != id || self.phase == Phase::Closed {
            return Err("CLOSED");
        }
        self.settings.port.ok_or("CLOSED")
    }

    pub(crate) fn revocation_reply(&self, connection: u64) -> Option<String> {
        let reason = self.revocation_reason(connection)?;
        let mut out = String::new();
        for (batch, amount) in self.evicted_coin_credits(connection) {
            let _ = writeln!(out, "COOP_COINS_CREDIT {batch} {amount}");
        }
        out.push_str(&error_reply(reason));
        Some(out)
    }

    /// Apply a V4 command from an attached connection and encode the reply.
    pub fn command(&mut self, connection: u64, parts: &[&str], now: Instant) -> String {
        self.tick(now);
        if let Some(reply) = self.revocation_reply(connection) {
            return reply;
        }
        let side = self.partner_connection_seat(connection);
        if let Some(seat) = side {
            self.member_mut(seat).partner.as_mut().unwrap().last_traffic = now;
        }
        let reply = if self.phase != Phase::Closed && parts.first() == Some(&"CHAT") {
            self.chat_command(connection, parts, now)
        } else if self.phase != Phase::Closed && let ["COOP_COINS_SAVED", batch] = parts {
            let viewer = if let Some(seat) = side {
                self.member_mut(seat).partner.as_deref_mut()
            } else if let Some(index) = self.observer_connection(connection) {
                self.observers[index].as_mut()
            } else if let Some(seat) = self.connection_seat(connection) {
                Some(self.member_mut(seat))
            } else {
                None
            };
            match (viewer, batch.parse::<u64>()) {
                (Some(member), Ok(batch)) => {
                    if member.pending_coin_credit.is_some_and(|(id, _)| id == batch) {
                        member.pending_coin_credit = member.queued_coin_credit.take();
                    }
                    Ok("OK\n".into())
                }
                _ => Err("INVALID"),
            }
        } else if self.phase != Phase::Closed && parts == ["WATCH_CAP"] {
            self.mark_watch_capable(connection)
        } else if self.phase != Phase::Closed && let ["WATCH_MOVE", index] = parts {
            self.move_to_observer(connection, index)
        } else if self.phase != Phase::Closed && let Some(index) = self.observer_connection(connection) {
            self.observer_command(index, connection, parts, now)
        } else if self.phase != Phase::Closed
            && (side.is_some() || parts.first().is_some_and(|command| command.starts_with("COOP_")))
        {
            self.coop_command(connection, parts, now)
        } else {
            self.try_command(connection, RoomCommand::parse(parts), now)
        };
        self.update_coop(now);
        #[cfg(feature = "online-server")]
        if matches!(reply, Err("EXTENSIONS_MISSING")) {
            return format!("ERR EXTENSIONS_MISSING {}\n", self.missing_details());
        }
        // Settlement requests stay pending until the sender sees a numbered receipt.
        if matches!(reply, Err("INVALID" | "COMMAND"))
            && let ["M", _, "CHARMKILLXP" | "BURNKILL" | "POISONKILL" | "PYROKILL", raw, ..] = parts
            && let Ok(seq @ 1..) = raw.parse::<u64>()
        {
            return format!("REJECT {seq}\n");
        }
        let mut reply = reply.unwrap_or_else(error_reply);
        if reply == "LEFT\n" || reply == "CLOSED\n" {
            self.sync_cache.remove(&connection);
        }
        if parts.first() == Some(&"SYNC") && !reply.starts_with("ERR ") {
            if self.chat_identity(connection).is_some() {
                self.append_chat(connection, &mut reply);
            }
            let known_rev = parse_sync_known_rev(parts).unwrap_or(0);
            reply = self.finalize_sync_reply(connection, known_rev, reply);
        }
        reply
    }

    fn finalize_sync_reply(&mut self, connection: u64, known_rev: u64, full_reply: String) -> String {
        let (has_oneshot, discrete_key, clocks) = normalize_sync_reply(&full_reply);
        let entry = self.sync_cache.entry(connection).or_default();
        if has_oneshot {
            entry.rev = entry.rev.saturating_add(1).max(1);
            entry.discrete_key = None;
            return inject_sync_rev(full_reply, entry.rev);
        }
        if known_rev != 0
            && known_rev == entry.rev
            && entry.discrete_key.as_deref() == Some(discrete_key.as_str())
        {
            return format_sync_ok(entry.rev, &clocks);
        }
        entry.rev = entry.rev.saturating_add(1).max(1);
        entry.discrete_key = Some(discrete_key);
        inject_sync_rev(full_reply, entry.rev)
    }

    pub(super) fn update_augment(&mut self, seat: SeatId, fields: &[&str], _now: Instant) -> Result<(), RoomError> {
        let [round, tier, revision, refreshes, status, selected, options @ ..] = fields else {
            return Err("INVALID");
        };
        let round = round.parse::<usize>().map_err(|_| "INVALID")?;
        let revision = revision.parse::<u64>().map_err(|_| "INVALID")?;
        let refreshes = refreshes.parse::<u64>().map_err(|_| "INVALID")?;
        let status = status.parse::<u8>().map_err(|_| "INVALID")?;
        let config = self.game_config.clone();
        let hex_cfg = HexCorruptionConfig::from_game_config(&config);
        let score_cfg = crate::score_mode::ScoreModeConfig::from_game_config(&config);
        let game_mode = self.settings.game_mode;
        let stage_index = self.run.as_ref().map_or(0, |r| r.stage_index);
        let member = self.member(seat);
        let unique_reserve = config.boolean(&["perks", "reserve", "uniquePerQuality"], true);
        let held_augments = || member.earned_augments.iter().cloned()
            .chain(member.augments.iter().enumerate()
                .filter(|(index, _)| index + 1 != round)
                .flat_map(|(_, slot)| slot.earned()));
        let has_bottomless_pocket = held_augments().any(|h| h.id == "bottomless-pocket");
        let held_score_exclusives: Vec<String> = held_augments()
            .filter(|h| crate::score_mode::is_score_exclusive_hex(&h.id))
            .map(|h| h.id)
            .collect();
        let reserve_qualities = held_augments()
            .filter(|h| h.id == "reserve")
            .fold(0u8, |mask, h| mask | (1 << h.tier));
        let Some(slot) = round
            .checked_sub(1)
            .and_then(|idx| self.member_mut(seat).augments.get_mut(idx))
        else {
            return Err("INVALID");
        };
        let valid_id = |id: &str| {
            !id.is_empty()
                && id.len() <= 64
                && id != "-"
                && id.bytes().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, b'-' | b'_'))
                && !(game_mode == GameMode::Score && crate::score_mode::is_banned_hex(id))
                && (!crate::score_mode::is_score_exclusive_hex(id)
                    || (game_mode == GameMode::Score
                        && crate::score_mode::is_score_exclusive_hex_allowed(&config, id, stage_index)
                        && !held_score_exclusives.iter().any(|held| held == id)))
                && perk_selectable(&config, id)
        };
        let valid_quality = |id: &str, quality: u8| {
            match id {
                "cattail-magic" => quality == 2,
                "bottomless-pocket" | "bonk-master" => quality == 3,
                "flower-discount" => quality == 2 || quality == 3,
                "double_magazine" => i32::from(quality) == config.int(&["perks", id, "quality"], 2, 1, 3),
                crate::score_mode::HEX_SCORE_ROOT_RECYCLE_SILVER
                | crate::score_mode::HEX_SCORE_FRUGAL_REROLL => quality == 1,
                crate::score_mode::HEX_SCORE_ROOT_RECYCLE_GOLD
                | crate::score_mode::HEX_SCORE_SUN_COMPOUND
                | crate::score_mode::HEX_SCORE_RUSH_HORN => quality == 2,
                _ => true,
            }
        };
        let (candidates, encoded_rewards) =
            options.split_at(options.iter().position(|option| option.contains(':')).unwrap_or(options.len()));
        let mut rewards: Vec<(u8, String)> = Vec::new();
        for encoded in encoded_rewards {
            let (quality, id) = encoded.split_once(':').ok_or("INVALID")?;
            let quality = quality.parse::<u8>().map_err(|_| "INVALID")?;
            if !valid_id(id) || !valid_quality(id, quality) || id == "transmutation" || !(1..=3).contains(&quality)
                || rewards.len() >= 2 || rewards.iter().any(|(_, previous)| previous.as_str() == id)
            {
                return Err("INVALID");
            }
            rewards.push((quality, id.to_owned()));
        }
        let selected_slot = if status == 1 {
            candidates.iter().position(|id| id == selected)
        } else {
            None
        };
        let slot_tier_for = |idx: usize| -> u8 {
            match slot.draft.slots.get(idx) {
                Some(s) if s.promotion_steps > 0 && (1..=3).contains(&s.effective_tier) => s.effective_tier,
                _ => slot.tier,
            }
        };
        let effective_selected_tier = selected_slot.map_or(slot.tier, slot_tier_for);
        let valid_rewards = if status == 1 && *selected == "transmutation" {
            match effective_selected_tier {
                1 => matches!(rewards.as_slice(), [] | [(2, _)]),
                2 => matches!(rewards.as_slice(), [] | [(3, _)]),
                3 => rewards.len() <= 2,
                _ => false,
            }
        } else {
            rewards.is_empty()
        };
        let parsed_tier = tier.parse::<u8>();
        let tier_matches = parsed_tier == Ok(slot.tier)
            || (status == 1 && parsed_tier == Ok(effective_selected_tier));
        if !tier_matches
            || revision == 0
            || candidates.len() > 3
            || !valid_rewards
            || candidates.iter().enumerate().any(|(index, id)| {
                !valid_id(id) || !valid_quality(id, slot_tier_for(index)) || candidates[..index].contains(id)
            })
            || match status {
                0 | 2 => candidates.is_empty() || *selected != "-",
                1 => selected_slot.is_none(),
                3 => !candidates.is_empty() || *selected != "-",
                _ => true,
            }
        {
            return Err("INVALID");
        }
        let existing_slots = slot.draft.slots.clone();
        let update = AugmentDraft {
            revision,
            refreshes,
            status,
            selected: (*selected).into(),
            selected_slot,
            candidates: candidates.iter().map(|id| (*id).to_owned()).collect(),
            rewards,
            slots: existing_slots,
        };
        let old = &mut slot.draft;
        if update.revision < old.revision || update == *old {
            return Ok(());
        }
        let repeats_reserve = |id: &str, quality: u8| {
            unique_reserve && id == "reserve" && reserve_qualities & (1 << quality) != 0
        };
        if update.candidates.iter().enumerate().any(|(idx, id)| {
                let t = match update.slots.get(idx) {
                    Some(s) if s.promotion_steps > 0 && (1..=3).contains(&s.effective_tier) => s.effective_tier,
                    _ => slot.tier,
                };
                repeats_reserve(id, t)
            })
            || update.rewards.iter().any(|(quality, id)| repeats_reserve(id, *quality))
            || has_bottomless_pocket && (update.candidates.iter().any(|id| id == "bottomless-pocket")
                || update.rewards.iter().any(|(_, id)| id == "bottomless-pocket"))
            || old.status != 0
            || old.revision.checked_add(1) != Some(revision)
        {
            return Err("INVALID");
        }
        let valid = if old.revision == 0 {
            refreshes == 0 && matches!(status, 0 | 3)
        } else if status == 0 {
            old.refreshes.checked_add(1) == Some(refreshes)
                && old.candidates.len() == update.candidates.len()
                && old.candidates.iter().zip(&update.candidates).filter(|(a, b)| a != b).count() == 1
        } else {
            status != 3 && refreshes == old.refreshes && update.candidates == old.candidates
        };
        if !valid {
            return Err("INVALID");
        }
        let pact = selected_slot.is_some_and(|i| update.slots[i].frame_state == crate::hex_corruption::HexSlotFrameState::PactLocked);
        let chosen_pollution = if status == 1 {
            selected_slot.and_then(|idx| {
                let s = &update.slots[idx];
                s.pollution_id.as_ref().map(|pid| PersonalCorruptionEntry {
                    id: pid.clone(),
                    tier: effective_selected_tier,
                })
            })
        } else {
            None
        };
        let score_reserve_sun = if status == 1 && game_mode == GameMode::Score {
            let direct = (*selected == "reserve" && update.rewards.is_empty())
                .then(|| hex_cfg.reserve_score_stage_sun(&config, effective_selected_tier))
                .unwrap_or(0);
            let from_transmute: i32 = update
                .rewards
                .iter()
                .filter(|(_, id)| id == "reserve")
                .map(|(q, _)| hex_cfg.reserve_score_stage_sun(&config, *q))
                .sum();
            direct.saturating_add(from_transmute)
        } else {
            0
        };
        let granted_frugal_reroll = status == 1
            && game_mode == GameMode::Score
            && ((*selected == crate::score_mode::HEX_SCORE_FRUGAL_REROLL && update.rewards.is_empty())
                || update
                    .rewards
                    .iter()
                    .any(|(_, id)| id == crate::score_mode::HEX_SCORE_FRUGAL_REROLL));
        if status == 1 {
            let granted = std::iter::once((effective_selected_tier, *selected))
                .chain(update.rewards.iter().map(|(quality, id)| (*quality, id.as_str())));
            let mut colony = false;
            let mut absolute = false;
            let mut glacial = false;
            for grant in granted {
                match grant {
                    (2, super::COLONY_RESONANCE_AUGMENT) => colony = true,
                    (2, super::ABSOLUTE_ZERO_AUGMENT) => absolute = true,
                    (3, super::GLACIAL_EPOCH_AUGMENT) => glacial = true,
                    _ => {}
                }
            }
            *old = update;
            let member = self.member_mut(seat);
            member.has_colony_resonance |= colony;
            member.has_absolute_zero |= absolute;
            member.has_glacial_epoch |= glacial;
            if score_reserve_sun > 0 {
                member.stage_sun_budget = member.stage_sun_budget.saturating_add(score_reserve_sun)
                    .min(crate::score_mode::MAX_SCORE_SUN_BUDGET);
            }
            if granted_frugal_reroll {
                member.free_reroll_charges = score_cfg.frugal_reroll_charges_per_stage;
            }
            if let Some(entry) = chosen_pollution {
                let hex_cfg_live = self.corruption_config();
                let effect = hex_cfg_live.effect(&entry.id, entry.tier);
                if pact {
                    let sender = (self.member(seat).id, self.member(seat).name.clone());
                    let current_len = self.run.as_ref().ok_or("STARTED")?.team_pact_stats.len();
                    let redundant = current_len >= 256
                        || match effect {
                            Some(crate::hex_corruption::Effect::MechanismTrait(_)) => self
                                .run
                                .as_ref()
                                .ok_or("STARTED")?
                                .team_pact_stats
                                .iter()
                                .any(|e| e.id == entry.id),
                            Some(crate::hex_corruption::Effect::StatModifier(stat_idx, _)) => self
                                .members
                                .iter()
                                .flatten()
                                .all(|m| {
                                    hex_cfg_live.resolve(&m.personal_corruptions).stats[stat_idx]
                                        >= hex_cfg_live.caps[stat_idx]
                                }),
                            None => false,
                        };
                    if !redundant {
                        self.run.as_mut().ok_or("STARTED")?.team_pact_stats.push(entry.clone());
                        self.announce_pact(sender, &entry);
                    }
                } else {
                    let redundant = self.member(seat).personal_corruptions.len() >= 256
                        || match effect {
                            Some(crate::hex_corruption::Effect::MechanismTrait(_)) => {
                                self.member(seat)
                                    .personal_corruptions
                                    .iter()
                                    .any(|e| e.id == entry.id)
                                    || hex_cfg_live.team.iter().any(|e| e.id == entry.id)
                            }
                            Some(crate::hex_corruption::Effect::StatModifier(stat_idx, _)) => {
                                hex_cfg_live
                                    .resolve(&self.member(seat).personal_corruptions)
                                    .stats[stat_idx]
                                    >= hex_cfg_live.caps[stat_idx]
                            }
                            None => false,
                        };
                    if !redundant {
                        self.member_mut(seat).personal_corruptions.push(entry);
                    }
                }
            }
        } else {
            *old = update;
        }
        #[cfg(feature = "online-server")]
        let outputs = self.member(seat).augments[round - 1].draft.rewards.clone();
        #[cfg(feature = "online-server")]
        if let Some(stats) = &mut self.stats {
            stats.offer(_now, seat - 1, round, candidates, (status == 1).then_some(*selected), effective_selected_tier);
            for (quality, id) in &outputs {
                stats.output(effective_selected_tier, *quality, id);
            }
        }
        Ok(())
    }

    pub(super) fn reroll_augment_slot(&mut self, seat: SeatId, fields: &[&str]) -> Result<String, RoomError> {
        let [round, revision, slot_idx, cand_t1, cand_t2, cand_t3] = fields else {
            return Err("INVALID");
        };
        let round = round.parse::<usize>().map_err(|_| "INVALID")?;
        let revision = revision.parse::<u64>().map_err(|_| "INVALID")?;
        let slot_idx = slot_idx.parse::<usize>().map_err(|_| "INVALID")?;
        if slot_idx >= 3 {
            return Err("INVALID");
        }
        let config = self.game_config.clone();
        let mut hex_cfg = self.corruption_config();
        hex_cfg.current=hex_cfg.resolve(&self.member(seat).personal_corruptions);
        hex_cfg.peers = self.preview_peers(seat, &hex_cfg);
        let game_mode = self.settings.game_mode;
        let stage_index = self.run.as_ref().ok_or("STARTED")?.stage_index;
        let corruption_enabled = hex_cfg.is_enabled(game_mode, stage_index);
        let active_global_hexes: Vec<&str> = self
            .run
            .as_ref()
            .map(|r| r.active_enemy_hexes.clone())
            .unwrap_or_default();
        let projected_sun = self.projected_opening_sun(seat);
        let unique_reserve = config.boolean(&["perks", "reserve", "uniquePerQuality"], true);
        let member = self.member(seat);
        let held_augments = || member.earned_augments.iter().cloned()
            .chain(member.augments.iter().enumerate()
                .filter(|(index, _)| index + 1 != round)
                .flat_map(|(_, slot)| slot.earned()));
        let has_bottomless_pocket = held_augments().any(|h| h.id == "bottomless-pocket");
        let held_score_exclusives: Vec<String> = held_augments()
            .filter(|h| crate::score_mode::is_score_exclusive_hex(&h.id))
            .map(|h| h.id)
            .collect();
        let reserve_qualities = held_augments()
            .filter(|h| h.id == "reserve")
            .fold(0u8, |mask, h| mask | (1 << h.tier));
        let held_prismatic_mask = hex_cfg.aggregate_snapshot(&member.personal_corruptions).prismatic_mask;
        let Some(slot) = round.checked_sub(1).and_then(|idx| member.augments.get(idx)) else {
            return Err("INVALID");
        };
        if revision <= slot.draft.revision {
            let mut reply = String::new();
            append_augment_slot_line(&mut reply, self.match_id, member, round - 1, slot);
            append_stage_sun(&mut reply, self.match_id, member);
            reply.push_str("OK\n");
            return Ok(reply);
        }
        if slot.draft.status != 0
            || slot.draft.revision == 0
            || slot.draft.revision.checked_add(1) != Some(revision)
            || slot_idx >= slot.draft.candidates.len()
        {
            return Err("INVALID");
        }
        let valid_id = |id: &str| {
            !id.is_empty()
                && id.len() <= 64
                && id != "-"
                && id.bytes().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, b'-' | b'_'))
                && !(game_mode == GameMode::Score && crate::score_mode::is_banned_hex(id))
                && (!crate::score_mode::is_score_exclusive_hex(id)
                    || (game_mode == GameMode::Score
                        && crate::score_mode::is_score_exclusive_hex_allowed(&config, id, stage_index)
                        && !held_score_exclusives.iter().any(|held| held == id)))
                && perk_selectable(&config, id)
        };
        let valid_quality = |id: &str, quality: u8| match id {
            "cattail-magic" => quality == 2,
            "bottomless-pocket" | "bonk-master" => quality == 3,
            "flower-discount" => quality == 2 || quality == 3,
            "double_magazine" => i32::from(quality) == config.int(&["perks", id, "quality"], 2, 1, 3),
            crate::score_mode::HEX_SCORE_ROOT_RECYCLE_SILVER
            | crate::score_mode::HEX_SCORE_FRUGAL_REROLL => quality == 1,
            crate::score_mode::HEX_SCORE_ROOT_RECYCLE_GOLD
            | crate::score_mode::HEX_SCORE_SUN_COMPOUND
            | crate::score_mode::HEX_SCORE_RUSH_HORN => quality == 2,
            _ => true,
        };
        let repeats_reserve = |id: &str, quality: u8| {
            unique_reserve && id == "reserve" && reserve_qualities & (1 << quality) != 0
        };
        let raw_cands = [*cand_t1, *cand_t2, *cand_t3];
        let mut parsed_cands: [Option<&str>; 3] = [None; 3];
        for (idx, raw) in raw_cands.iter().enumerate() {
            if *raw == "-" {
                continue;
            }
            let tier = (idx + 1) as u8;
            if !valid_id(raw)
                || !valid_quality(raw, tier)
                || slot.draft.candidates.iter().any(|existing| existing == raw)
                || repeats_reserve(raw, tier)
                || (has_bottomless_pocket && *raw == "bottomless-pocket")
            {
                return Err("INVALID");
            }
            parsed_cands[idx] = Some(*raw);
        }
        let available = [parsed_cands[0].is_some(), parsed_cands[1].is_some(), parsed_cands[2].is_some()];
        if !available.iter().any(|&ok| ok) {
            return Err("INVALID");
        }
        let use_free = game_mode == GameMode::Score && member.free_reroll_charges > 0;
        let current_reroll_tier = slot.draft.slots[slot_idx].reroll_tier;
        let sun_cost = if use_free {
            0
        } else {
            hex_cfg.refresh_sun_cost(game_mode, current_reroll_tier)
        };
        if game_mode == GameMode::Score && member.stage_sun_budget < sun_cost {
            return Err("SUN");
        }
        let mut new_slot_state = slot.draft.slots[slot_idx].clone();
        let mut rng = rand::rng();
        let (chosen_tier, just_purified, just_promoted) = hex_cfg.step_slot_refresh(
            &mut new_slot_state,
            corruption_enabled,
            game_mode,
            projected_sun,
            held_prismatic_mask,
            &active_global_hexes,
            available,
            !use_free,
            &mut rng,
        )?;
        let chosen_cand = parsed_cands[usize::from(chosen_tier - 1)].ok_or("INVALID")?.to_owned();
        let member = self.member_mut(seat);
        if use_free {
            member.free_reroll_charges = member.free_reroll_charges.saturating_sub(1);
        } else if game_mode == GameMode::Score && sun_cost > 0 {
            member.stage_sun_budget -= sun_cost;
            member.draft_sun_spent = member.draft_sun_spent.saturating_add(sun_cost as u32);
        }
        let slot = &mut member.augments[round - 1];
        slot.draft.candidates[slot_idx] = chosen_cand;
        slot.draft.slots[slot_idx] = new_slot_state;
        slot.draft.revision = revision;
        slot.draft.refreshes = slot.draft.refreshes.saturating_add(1);
        let mut reply = String::new();
        append_augment_slot_line(&mut reply, self.match_id, self.member(seat), round - 1, &self.member(seat).augments[round - 1]);
        append_stage_sun(&mut reply, self.match_id, self.member(seat));
        writeln!(
            reply,
            "AUGMENT_REROLL_FX {} {} {} {}",
            round,
            slot_idx,
            u8::from(just_purified),
            u8::from(just_promoted),
        )
        .expect("string writer");
        reply.push_str("OK\n");
        Ok(reply)
    }

    pub(super) fn reroll_plant_slot(
        &mut self,
        seat: SeatId,
        seq: &str,
        round: &str,
        slot_idx: &str,
    ) -> Result<String, RoomError> {
        let seq = seq.parse::<u64>().map_err(|_| "INVALID")?;
        let round = round.parse::<u8>().map_err(|_| "INVALID")?;
        let slot_idx = slot_idx.parse::<usize>().map_err(|_| "INVALID")?;
        if slot_idx >= 3 || seq == 0 {
            return Err("INVALID");
        }
        let hex_cfg = self.corruption_config();
        let game_mode = self.settings.game_mode;
        let member = self.member(seat);
        if seq <= member.plant_reroll_seq {
            let mut reply = String::new();
            append_stage_sun(&mut reply, self.match_id, member);
            reply.push_str("OK\n");
            return Ok(reply);
        }
        if member.picked
            || member.loadout_preview.is_some()
            || round == 0
            || round > member.plant_picks
            || member.plant_reroll_seq.checked_add(1) != Some(seq)
        {
            return Err("INVALID");
        }
        let use_free = game_mode == GameMode::Score && member.free_reroll_charges > 0;
        let sun_cost = if use_free {
            0
        } else {
            hex_cfg.refresh_sun_cost(game_mode, member.plant_reroll_tiers[slot_idx])
        };
        if game_mode == GameMode::Score && member.stage_sun_budget < sun_cost {
            return Err("SUN");
        }
        let member = self.member_mut(seat);
        if use_free {
            member.free_reroll_charges = member.free_reroll_charges.saturating_sub(1);
        } else {
            if game_mode == GameMode::Score && sun_cost > 0 {
                member.stage_sun_budget -= sun_cost;
                member.draft_sun_spent = member.draft_sun_spent.saturating_add(sun_cost as u32);
            }
            member.plant_reroll_tiers[slot_idx] = member.plant_reroll_tiers[slot_idx].saturating_add(1);
        }
        member.plant_reroll_seq = seq;
        let mut reply = String::new();
        append_stage_sun(&mut reply, self.match_id, self.member(seat));
        reply.push_str("OK\n");
        Ok(reply)
    }

    pub(super) fn waves_reply(&self, seat: SeatId) -> String {
        let mut reply = String::new();
        if let Some(stage) = self.run.as_ref().and_then(|run| run.seats[seat - 1].as_ref()) {
            append_waves(&mut reply, &stage.waves);
        }
        reply.push_str("OK\n");
        reply
    }

    pub(super) fn sync(&mut self, seat: SeatId, connection: u64, results: bool, defeat_scene: bool, now: Instant) -> String {
        let mut reply = String::new();
        let is_partner = self.partner_connection_seat(connection) == Some(seat);
        let observer_index = self.observer_connection(connection);
        let observer = observer_index.and_then(|index| self.observers[index].as_ref());
        let viewer = observer.unwrap_or_else(|| {
            let primary = self.member(seat);
            if is_partner { primary.partner.as_deref().expect("attached partner") } else { primary }
        });
        if let Some(run) = &self.run {
            if !super::supports_extensions(&viewer.extensions, &run.extensions, observer.is_some()) {
                return error_reply("EXTENSIONS");
            }
            reply.push_str("EXTENSIONS");
            for fingerprint in &run.extensions {
                write!(reply, " {fingerprint}").expect("string writer");
            }
            reply.push('\n');
        }
        if let Some(index) = observer_index {
            writeln!(reply, "WATCH_SELF {}", index + 1).expect("string writer");
        }
        if let Some((batch, amount)) = viewer.pending_coin_credit {
            writeln!(reply, "COOP_COINS_CREDIT {batch} {amount}").expect("string writer");
        }
        if viewer.watch_capable {
            self.append_watch_seats(&mut reply);
        }
        let coop = self.effective_coop_enabled() && (is_partner || viewer.coop_capable);
        if coop {
            let member = self.member(seat);
            let role = if is_partner { 2 } else if observer.is_none() && member.partner.is_some() { 1 } else { 0 };
            let outgoing = self.coop_invites.get(&viewer.id).copied().unwrap_or(0);
            let incoming = self.coop_invites.iter().find_map(|(&from, &to)| (to == viewer.id).then_some(from)).unwrap_or(0);
            writeln!(reply, "COOP_SELF {role} {outgoing} {incoming}").expect("string writer");
        }
        for (index, member) in self
            .members
            .iter()
            .enumerate()
            .filter_map(|(index, slot)| slot.as_ref().map(|member| (index, member)))
        {
            write!(
                reply,
                "MEMBER {} {} {} {} {} {}",
                index + 1,
                member.id,
                u8::from(member.online()),
                u8::from(member.ready),
                member.avatar,
                member.name
            )
            .expect("string writer");
            if self.phase == Phase::Choosing && let Some(preview) = &member.loadout_preview {
                write!(reply, " LOADOUT {preview} {}", u8::from(member.picked)).expect("string writer");
            }
            write!(reply, " TROPHY {}", member.sunflower_trophy).expect("string writer");
            let modifiers = self.seat_modifiers(index + 1);
            write!(
                reply, " SEAT_MODIFIERS {} {} {} {}",
                modifiers.budget_mult, modifiers.elite_weight_mult, modifiers.bonus_sun, modifiers.seed_cd_reduction,
            ).expect("string writer");
            if self.settings.port.is_none() {
                writeln!(
                    reply,
                    " {} {}",
                    member.avatar_token.as_deref().unwrap_or("-"),
                    member.avatar_rev
                )
                .expect("string writer");
            } else {
                reply.push('\n');
            }
            if coop && let Some(partner) = &member.partner {
                let link_offline = self.combat.as_ref().and_then(|_| self.coop_hub.partner_offline_since(index + 1));
                let offline_since = partner.disconnected_at.into_iter().chain(link_offline).min();
                let takeover = offline_since.is_some_and(|at| now >= at + super::PARTNER_TAKEOVER);
                write!(reply, "COOP_SEAT {} 1 {} {} {} {} {} TROPHY {}", index + 1, partner.id,
                    u8::from(partner.online() && offline_since.is_none()), u8::from(takeover), partner.avatar, partner.name,
                    if partner.coop_departed { 0 } else { partner.sunflower_trophy }
                ).expect("string writer");
                if self.settings.port.is_none() {
                    writeln!(
                        reply,
                        " {} {}",
                        partner.avatar_token.as_deref().unwrap_or("-"),
                        partner.avatar_rev
                    )
                    .expect("string writer");
                } else {
                    reply.push('\n');
                }
            } else if coop && member.coop_capable {
                if self.settings.port.is_none() {
                    writeln!(reply, "COOP_SEAT {} 1 0 0 0 0 - TROPHY 0 - 0", index + 1).expect("string writer");
                } else {
                    writeln!(reply, "COOP_SEAT {} 1 0 0 0 0 - TROPHY 0", index + 1).expect("string writer");
                }
            }
        }
        let (swap_from, swap_to) = if observer.is_some() { (0, 0) } else { self.swap_for(seat).unwrap_or((0, 0)) };
        let result = self.phase.result();
        let Some(host) = self.host_seat() else {
            return error_reply("CLOSED");
        };
        let password = if seat == host && !is_partner && observer.is_none() {
            &self.settings.password
        } else {
            "-"
        };
        write!(
            reply,
            "ROOM {} {} {} {}",
            self.phase.code(),
            if self.combat.is_some() {
                self.match_id
            } else {
                0
            },
            self.settings.capacity,
            self.settings.difficulty,
        )
        .expect("string writer");
        if let Some(port) = self.settings.port {
            write!(reply, " {port}").expect("string writer");
        }
        write!(
            reply,
            " {} {} {host} {swap_from} {swap_to} {} {} {password} {result}",
            self.settings.locked(),
            if observer.is_some() { 0 } else { seat },
            self.settings.name,
            self.id,
        )
        .expect("string writer");
        if observer.is_some() {
            reply.push('\n');
            writeln!(reply, "ALLOW_SPECTATE {}", u8::from(self.settings.allow_spectate)).expect("string writer");
            writeln!(reply, "GAME_MODE {}", self.settings.game_mode.as_u8()).expect("string writer");
            self.append_kick_vote(None, false, now, &mut reply);
            if let Some(run) = &self.run {
                let stage = run.current_stage();
                let (yeti_wave, yeti_seat) = run
                    .yeti_event
                    .map_or((0, 0), |event| (event.wave_index, event.target_seat));
                let ref_seat = self
                    .members
                    .get(seat.saturating_sub(1))
                    .and_then(Option::as_ref)
                    .or_else(|| self.members.iter().flatten().next());
                let wave_count = run
                    .seats
                    .get(seat.saturating_sub(1))
                    .and_then(Option::as_ref)
                    .or_else(|| run.seats.iter().flatten().next())
                    .map_or(0, |seat_stage| seat_stage.waves.len());
                let plant_picks = ref_seat.map_or(0, |m| m.plant_picks);
                let augment_rounds = ref_seat.map_or(0, |m| m.augments.len());
                writeln!(
                    reply,
                    "STAGE {} {} {} {} {} {} {} {} {} {} {} {} {} {} {} {} {} {} {} {} {} {}",
                    self.match_id,
                    run.stage_index + 1,
                    run.stages.len(),
                    stage.map as u8,
                    stage.map.rows(),
                    u8::from(run.mutators.active_mutator_id() == Some(super::LIGHTNING_NIGHT)),
                    run.stage_participants,
                    wave_count,
                    yeti_wave,
                    yeti_seat,
                    run.lightning_seq,
                    plant_picks,
                    augment_rounds,
                    run.mutators.active_mutator_id().unwrap_or("-"),
                    crate::stage::stage_progress(&run.stages, run.stage_index),
                    self.lightning_night.min_interval_ms,
                    self.lightning_night.max_interval_ms,
                    self.lightning_night.flash_ms,
                    self.lightning_night.local_flash_ms,
                    if run.snow_ticks != 0 { run.lightning_remaining.as_millis().div_ceil(10) } else { 0 },
                    if run.mutators.active_mutator_id() == Some(super::SNOW_SKATING) { run.snow_columns } else { run.weather as _ },
                    stage.map_theme as u8,
                )
                .expect("string writer");
                if let Some(boss) = &run.boss {
                    writeln!(reply, "{}", boss.sync_line(self.match_id, seat)).expect("string writer");
                }
                if let Some(puppeteer) = &run.puppeteer {
                    writeln!(reply, "{}", puppeteer.sync_line(self.match_id, run.stage_index))
                        .expect("string writer");
                }
            }
            if self.settings.game_mode == GameMode::Score {
                self.append_score_sync_lines(None, &mut reply);
            }
            self.append_enemy_hexes(seat, false, now, &mut reply);
            let hex_cfg = self.corruption_config();
            if self.phase == Phase::Choosing {
                for member in self.members.iter().flatten() {
                    if let Some((round, seeds)) = &member.plant_preview {
                        write!(reply, "PLANT_PREVIEW {} {} {} {}", self.match_id, member.id, round, member.plant_picks)
                            .expect("string writer");
                        for seed in seeds {
                            write!(reply, " {seed}").expect("string writer");
                        }
                        reply.push('\n');
                    }
                    append_held_augments(&mut reply, self.match_id, member);
                    append_augment_drafts(&mut reply, self.match_id, member);
                    append_personal_corruptions(&mut reply, self.match_id, member, &hex_cfg);
                }
            } else if matches!(self.phase, Phase::Loading { .. } | Phase::Prep | Phase::Playing) {
                for member in self.members.iter().flatten() {
                    append_held_augments(&mut reply, self.match_id, member);
                    append_personal_corruptions(&mut reply, self.match_id, member, &hex_cfg);
                }
            }
            #[cfg(feature = "online-server")]
            self.append_cloud(&mut reply, seat, viewer, true);
            self.append_finish(true, now, &mut reply);
            if let Some(combat) = &self.combat {
                let roster: String = self
                    .members
                    .iter()
                    .map(|slot| match slot {
                        Some(member) if member.online() => '1',
                        Some(_) => '0',
                        None => '-',
                    })
                    .collect();
                let connected = !roster.contains('0');
                let ready = connected && matches!(self.phase, Phase::Playing | Phase::Finished { .. });
                let paused = self.phase == Phase::Playing && (!connected || combat.is_paused());
                writeln!(reply, "STATE {} {} {result} 0 {roster}", u8::from(ready), u8::from(paused))
                    .expect("string writer");
            }
            reply.push_str("OK\n");
            return reply;
        }
        if let Some(progress) = &self.member(seat).progress {
            let difficulty = Difficulty::from_u8(self.settings.difficulty).unwrap_or(Difficulty::Fast);
            let (level, experience) = progress.level_and_experience(difficulty);
            write!(reply, " {} {level} {experience}", self.used_mower_rows).expect("string writer");
            let gift_seats = self.combat.as_ref()
                .filter(|_| self.teammate_phase())
                .map_or(0, crate::room::Room::card_gift_seats);
            write!(reply, " {gift_seats}").expect("string writer");
            if !is_partner {
                reply.push_str(" RESULTS ANIM");
                if self.teammate_phase() {
                    let mower_rows = self.mowing_seats.iter().enumerate().fold(0u8, |rows, (slot, owner)| {
                        if *owner == Some(seat) { rows | (1 << slot) } else { rows }
                    });
                    let hex_seats = self.combat.as_ref().map_or(0, crate::room::Room::card_hex_seats);
                    write!(reply, " MOWER {mower_rows} CARDHEX {hex_seats}").expect("string writer");
                    if self.run.as_ref().is_some_and(|run| run.boss.is_some()) {
                        reply.push_str(" BOSS_RAW");
                    }
                }
            }
        } else if self.used_mower_rows != 0 {
            write!(reply, " {}", self.used_mower_rows).expect("string writer");
        }
        reply.push('\n');
        writeln!(reply, "ALLOW_SPECTATE {}", u8::from(self.settings.allow_spectate)).expect("string writer");
        writeln!(reply, "GAME_MODE {}", self.settings.game_mode.as_u8()).expect("string writer");
        self.append_kick_vote(Some(seat), is_partner, now, &mut reply);
        // ROOM replaces client RoomInfo, so cloud fields must follow it.
        #[cfg(feature = "online-server")]
        self.append_cloud(&mut reply, seat, viewer, false);
        if !is_partner {
            for (&(match_id, id, child), &(source, partner_effect)) in self.member(seat).element_credits.iter().take(32) {
                let operator = if partner_effect { " 2" } else { "" };
                if let Some(child) = child {
                    writeln!(reply, "POISON_CREDIT {match_id} {} {} {child} {source}{operator}", id.seat, id.sequence)
                        .expect("string writer");
                } else {
                    writeln!(reply, "BURN_CREDIT {match_id} {} {} {source}{operator}", id.seat, id.sequence)
                        .expect("string writer");
                }
            }
        }
        if let Some(run) = &self.run {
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
            let seat_bonus = seat_stage.modifiers.bonus_sun;
            if coop {
                let coop_base = stage_sun.map_or_else(
                    || if column_bonus > 0 { (opening_base + column_bonus) / 2 } else { opening_base },
                    |sun| sun / 2,
                );
                writeln!(reply, "COOP_SUN {} {coop_base} {seat_bonus}", self.match_id).expect("string writer");
            }
            if !is_partner {
                let opening_sun = if self.settings.game_mode == GameMode::Score {
                    self.member(seat).stage_sun_budget
                } else {
                    opening_base + seat_bonus + column_bonus
                };
                writeln!(reply, "OPENING_SUN {} {opening_sun}", self.match_id).expect("string writer");
            }
            if matches!(self.phase, Phase::Loading { .. } | Phase::Choosing | Phase::Prep) {
                append_stage_sun(&mut reply, self.match_id, self.member(seat));
            }
            let stage = run.current_stage();
            let (yeti_wave, yeti_seat) = run
                .yeti_event
                .map_or((0, 0), |event| (event.wave_index, event.target_seat));
            let plant_picks = self.member(seat).plant_picks;
            let augment_rounds = self.member(seat).augments.len();
            let route = if run.mutators.active_mutator_id() == Some(super::SNOW_SKATING)
                && run.snow_ticks == 0 && run.lightning_seq != 0
            {
                let upstream = run.snow_routes.iter().find(|&&(_, to)| to == seat).map_or(0, |p| p.0);
                let downstream = run.snow_routes.iter().find(|&&(from, _)| from == seat).map_or(0, |p| p.1);
                format!(" SNOWROUTE {upstream} {downstream}")
            } else {
                String::new()
            };
            writeln!(
                reply,
                "STAGE {} {} {} {} {} {} {} {} {} {} {} {} {} {} {} {} {} {} {} {} {} {}{route}",
                self.match_id,
                run.stage_index + 1,
                run.stages.len(),
                stage.map as u8,
                stage.map.rows(),
                u8::from(run.mutators.active_mutator_id() == Some(super::LIGHTNING_NIGHT)),
                run.stage_participants,
                seat_stage.waves.len(),
                yeti_wave,
                yeti_seat,
                run.lightning_seq,
                plant_picks,
                augment_rounds,
                run.mutators.active_mutator_id().unwrap_or("-"),
                crate::stage::stage_progress(&run.stages, run.stage_index),
                self.lightning_night.min_interval_ms,
                self.lightning_night.max_interval_ms,
                self.lightning_night.flash_ms,
                self.lightning_night.local_flash_ms,
                if run.snow_ticks != 0 { run.lightning_remaining.as_millis().div_ceil(10) } else { 0 },
                if run.mutators.active_mutator_id() == Some(super::SNOW_SKATING) { run.snow_columns } else { run.weather as _ },
                stage.map_theme as u8,
            )
            .expect("string writer");
            if !is_partner && matches!(self.phase, Phase::Loading { .. } | Phase::Choosing | Phase::Prep) {
                append_waves(&mut reply, &seat_stage.waves);
            }
            if self.settings.game_mode == GameMode::Score {
                self.append_score_sync_lines(Some(seat), &mut reply);
            }
            if let Some(boss) = &run.boss {
                writeln!(reply, "{}", boss.sync_line(self.match_id, seat)).expect("string writer");
            }
            if let Some(puppeteer) = &run.puppeteer {
                writeln!(reply, "{}", puppeteer.sync_line(self.match_id, run.stage_index))
                    .expect("string writer");
            }
        }
        self.append_enemy_hexes(seat, is_partner, now, &mut reply);
        let hex_cfg = self.corruption_config();
        if matches!(self.phase, Phase::Loading { .. } | Phase::Prep) {
            append_personal_corruptions(&mut reply, self.match_id, self.member(seat), &hex_cfg);
        }
        if is_partner {
            if matches!(self.phase, Phase::Choosing | Phase::Playing) {
                append_held_augments(&mut reply, self.match_id, self.member(seat));
                append_personal_corruptions(&mut reply, self.match_id, self.member(seat), &hex_cfg);
            }
            if self.phase == Phase::Choosing {
                append_augment_drafts(&mut reply, self.match_id, self.member(seat));
            }
            self.append_finish(true, now, &mut reply);
            reply.push_str("OK\n");
            return reply;
        }
        if self.phase == Phase::Choosing {
            for member in self.members.iter().flatten() {
                if let Some((round, seeds)) = &member.plant_preview {
                    write!(reply, "PLANT_PREVIEW {} {} {} {}", self.match_id, member.id, round, member.plant_picks)
                        .expect("string writer");
                    for seed in seeds {
                        write!(reply, " {seed}").expect("string writer");
                    }
                    reply.push('\n');
                }
                append_held_augments(&mut reply, self.match_id, member);
                append_augment_drafts(&mut reply, self.match_id, member);
                append_personal_corruptions(&mut reply, self.match_id, member, &hex_cfg);
            }
        }
        if self.phase == Phase::Playing {
            for member in self.members.iter().flatten() {
                append_personal_corruptions(&mut reply, self.match_id, member, &hex_cfg);
            }
            if self.run.as_ref().is_some_and(|run| run.mutators.active_mutator_id() == Some(super::SNOW_SKATING)) {
                for member in self.members.iter().flatten() {
                    append_held_augments(&mut reply, self.match_id, member);
                }
            }
            if let Some(run) = &self.run {
                for (&(event, source, column), transfer) in run.snow_transfers.iter().rev() {
                    if source == seat {
                        writeln!(reply, "SNOWSENT {event} {column}").expect("string writer");
                    }
                    if transfer.target == seat && !transfer.acknowledged {
                        writeln!(reply, "SNOWSTACK {event} {source} {column} {}", transfer.stack).expect("string writer");
                    }
                }
            }
            for (id, cast) in self.member(seat).ice_casts.iter().take(32) {
                writeln!(reply, "ICEFIELDS {} {} {} {} {} {}", id.seat, id.sequence, cast.damage_bonus,
                    cast.flat_damage, u8::from(cast.aftershock), u8::from(cast.absolute_zero)).expect("string writer");
            }
            for (id, xp) in self.member(seat).charm_kill_xps.iter().take(32) {
                if xp.score_points > 0 {
                    writeln!(reply, "CHARMKILLXP {} {} {} {} {}", id.seat, id.sequence, xp.stage_index, xp.xp_amount, xp.score_points)
                        .expect("string writer");
                } else {
                    writeln!(reply, "CHARMKILLXP {} {} {} {}", id.seat, id.sequence, xp.stage_index, xp.xp_amount)
                        .expect("string writer");
                }
            }
        }
        if results {
            self.append_results(seat, defeat_scene, now, &mut reply);
        }
        if let Some(combat) = &mut self.combat {
            if matches!(self.phase, Phase::Playing | Phase::Prep) {
                append_deliveries(combat, seat, &mut reply, CombatWire::Room);
            }
            let roster: String = self
                .members
                .iter()
                .map(|slot| match slot {
                    Some(member) if member.online() => '1',
                    Some(_) => '0',
                    None => '-',
                })
                .collect();
            let connected = !roster.contains('0');
            let ready = connected && matches!(self.phase, Phase::Playing | Phase::Finished { .. });
            let paused = self.phase == Phase::Playing && (!connected || combat.is_paused());
            writeln!(
                reply,
                "STATE {} {} {result} {} {roster}",
                u8::from(ready),
                u8::from(paused),
                combat.board_revision(seat).expect("active match seat")
            )
            .expect("string writer");
        } else {
            reply.push_str("STATE 0 0 R 0 -\n");
        }
        reply
    }

    fn append_kick_vote(
        &self,
        viewer_seat: Option<SeatId>,
        is_partner: bool,
        now: Instant,
        reply: &mut String,
    ) {
        let Some(vote) = &self.kick_vote else {
            return;
        };
        let voters = self.eligible_kick_voters(vote.target_seat);
        if voters.is_empty() {
            return;
        }
        let total = voters.len();
        let needed = total / 2 + 1;
        let yes = vote
            .votes
            .iter()
            .filter(|(id, choice)| **choice && voters.contains(id))
            .count();
        let no = vote
            .votes
            .iter()
            .filter(|(id, choice)| !**choice && voters.contains(id))
            .count();
        let rem_ms = (vote.deadline.saturating_duration_since(now).as_millis() as u64).min(30_000);
        let my_vote: i8 = match viewer_seat {
            Some(s) if !is_partner && s != vote.target_seat => {
                let my_id = self.member(s).id;
                match vote.votes.get(&my_id) {
                    Some(true) => 1,
                    Some(false) => 0,
                    None => -1,
                }
            }
            _ => -2,
        };
        write!(
            reply,
            "KICK_VOTE {} {} {} {} {} {} {} {} {}",
            vote.seq,
            vote.target_seat,
            vote.target_id,
            rem_ms,
            yes,
            no,
            needed,
            total,
            my_vote
        )
        .expect("string writer");
        for (idx, slot) in self.members.iter().enumerate() {
            if let Some(member) = slot
                && voters.contains(&member.id)
                && let Some(&choice) = vote.votes.get(&member.id)
            {
                write!(reply, " {}:{}", idx + 1, u8::from(choice)).expect("string writer");
            }
        }
        reply.push('\n');
    }
}

impl RoomSettings {
    pub fn parse(parts: &[&str]) -> Result<Self, RoomError> {
        Self::parse_with_default_mode(parts, GameMode::Race)
    }

    pub(super) fn parse_with_default_mode(parts: &[&str], default_mode: GameMode) -> Result<Self, RoomError> {
        let (capacity, difficulty, port, allow_spectate, name, password, game_mode) = match *parts {
            [capacity, difficulty, port, allow_spectate @ ("0" | "1"), name, password, mode @ ("0" | "1")] => {
                let parsed_mode = if mode == "1" { GameMode::Score } else { GameMode::Race };
                (capacity, difficulty, port, allow_spectate == "1", name, password, parsed_mode)
            }
            [capacity, difficulty, port, allow_spectate @ ("0" | "1"), name, password] => {
                (capacity, difficulty, port, allow_spectate == "1", name, password, default_mode)
            }
            [capacity, difficulty, port, name, password] => {
                (capacity, difficulty, port, true, name, password, default_mode)
            }
            _ => return Err("COMMAND"),
        };
        let capacity = capacity
            .parse::<usize>()
            .ok()
            .filter(|capacity| (1..=4).contains(capacity))
            .ok_or("CAPACITY")?;
        let difficulty = difficulty
            .parse::<u8>()
            .ok()
            .filter(|difficulty| *difficulty <= MAX_DIFFICULTY)
            .ok_or("INVALID")?;
        let port = port
            .parse::<u16>()
            .ok()
            .filter(|port| *port != 0)
            .ok_or("PORT")?;
        validate_hex(name, MAX_NAME_BYTES, true)?;
        validate_hex(password, MAX_PASSWORD_BYTES, true)?;
        Ok(Self {
            capacity,
            difficulty,
            port: Some(port),
            allow_spectate,
            game_mode,
            name: name.into(),
            password: password.into(),
        })
    }

    pub(super) fn parse_hosted_with_default_mode(parts: &[&str], default_mode: GameMode) -> Result<Self, RoomError> {
        let (capacity, difficulty, allow_spectate, name, password, game_mode) = match *parts {
            [capacity, difficulty, allow_spectate @ ("0" | "1"), name, password, mode @ ("0" | "1")] => {
                let parsed_mode = if mode == "1" { GameMode::Score } else { GameMode::Race };
                (capacity, difficulty, allow_spectate == "1", name, password, parsed_mode)
            }
            [capacity, difficulty, allow_spectate @ ("0" | "1"), name, password] => {
                (capacity, difficulty, allow_spectate == "1", name, password, default_mode)
            }
            [capacity, difficulty, name, password] => {
                (capacity, difficulty, true, name, password, default_mode)
            }
            _ => return Err("COMMAND"),
        };
        let capacity = capacity
            .parse()
            .ok()
            .filter(|n| (1..=4).contains(n))
            .ok_or("CAPACITY")?;
        let difficulty = difficulty.parse().map_err(|_| "INVALID")?;
        Self::hosted_with_mode(capacity, difficulty, allow_spectate, game_mode, name, password)
    }
}

impl Phase {
    fn code(self) -> char {
        match self {
            Self::Waiting => 'W',
            Self::Loading { .. } => 'L',
            Self::Choosing => 'C',
            Self::Prep => 'R',
            Self::Playing => 'P',
            Self::Finished { .. } => 'F',
            Self::Closed => 'X',
        }
    }

    fn result(self) -> char {
        match self {
            Self::Finished { result, .. } => result,
            _ => 'R',
        }
    }
}

pub(super) fn closed_reply(parts: &[&str]) -> Option<&'static str> {
    RoomCommand::parse(parts).closed_reply()
}

pub(super) fn error_reply(error: RoomError) -> String {
    format!("ERR {error}\n")
}
