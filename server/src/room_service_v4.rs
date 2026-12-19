use std::{fmt::Write as _, time::Instant};

use crate::{room::SeatId, room_wire::{CombatWire, append_deliveries}, stage::{Difficulty, MAX_DIFFICULTY}};

use super::{
    AugmentDraft, MAX_NAME_BYTES, MAX_PASSWORD_BYTES, MemberProfile, Phase, RoomAdmission, RoomError,
    RoomSettings, RoomState, validate_hex,
};

pub(super) fn validate_loadout_preview(slots: &str, pool: &str, picked: &str) -> Option<String> {
    fn seed_list(text: &str, limit: usize) -> Option<Vec<u8>> {
        if text == "-" {
            return Some(Vec::new());
        }
        let seeds: Vec<u8> = text.split(',').map(str::parse).collect::<Result<_, _>>().ok()?;
        (seeds.len() <= limit && seeds.iter().all(|seed| matches!(*seed, 0..=49 | 53 | 75..=79))).then_some(seeds)
    }
    let capacity: usize = slots.parse().ok()?;
    if !(1..=11).contains(&capacity) || pool.len() > 165 || picked.len() > capacity * 6 - 1 {
        return None;
    }
    let plants = seed_list(pool, 55)?;
    let cards = seed_list(picked, capacity * 2)?;
    let mut owned = [false; 80];
    for plant in plants {
        if plant == 49 { return None; }
        let flag = owned.get_mut(plant as usize)?;
        if std::mem::replace(flag, true) {
            return None;
        }
    }
    let mut selected = [false; 80];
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
    Start,
    Load(&'a str),
    Pick(&'a str),
    Unpick(&'a str),
    PlantPreview(&'a str, &'a str, &'a [&'a str]),
    LoadoutPreview(&'a str, &'a str, &'a str, &'a str),
    TestHex(&'a str, &'a str),
    Augment(&'a str, &'a [&'a str]),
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
            ["SYNC", "RESULTS"] => Self::Sync(true, false),
            ["SYNC", "RESULTS", "ANIM"] => Self::Sync(true, true),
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
            ["START"] => Self::Start,
            ["LOAD", id] => Self::Load(id),
            ["PICK", id] => Self::Pick(id),
            ["UNPICK", id] => Self::Unpick(id),
            ["PLANT_PREVIEW", id, round, seeds @ ..] => Self::PlantPreview(id, round, seeds),
            ["LOADOUT_PREVIEW", id, slots, pool, picked] => Self::LoadoutPreview(id, slots, pool, picked),
            ["TESTHEX", id, flags] => Self::TestHex(id, flags),
            ["AUGMENT", id, fields @ ..] => Self::Augment(id, fields),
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

fn append_augment_drafts(reply: &mut String, match_id: u64, member: &super::Member) {
    for (idx, slot) in member.augments.iter().enumerate() {
        let draft = &slot.draft;
        write!(reply, "AUGMENT {} {} {} {} {} {} {} {} {}", match_id, member.id,
            idx + 1, slot.tier, u8::from(member.picked), draft.revision, draft.refreshes,
            draft.status, if draft.selected.is_empty() { "-" } else { &draft.selected })
            .expect("string writer");
        for id in &draft.candidates {
            write!(reply, " {id}").expect("string writer");
        }
        for (quality, id) in &draft.rewards {
            write!(reply, " {quality}:{id}").expect("string writer");
        }
        reply.push('\n');
    }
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
            ("HOST", [secret, key, identity, avatar, name_hex]) => {
                if !local || *secret != host_secret {
                    return Err("NOT_HOST");
                }
                RoomAdmission::Host(MemberProfile {
                    extensions: &extensions,
                    key,
                    identity,
                    avatar,
                    name_hex,
                })
            }
            ("JOIN", [key, identity, avatar, name_hex, password_hex]) => RoomAdmission::Join {
                profile: MemberProfile {
                    extensions: &extensions,
                    key,
                    identity,
                    avatar,
                    name_hex,
                },
                password_hex,
            },
            ("WATCH", [key, identity, avatar, name_hex, password_hex]) => RoomAdmission::Watch {
                profile: MemberProfile { extensions: &extensions, key, identity, avatar, name_hex },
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
            "PVZ_RELAY_ROOM 4 {} {} {} {} {} {} {} {} {} {}",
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
        ))
    }

    pub(super) fn control_port(&mut self, id: &str, now: Instant) -> Result<u16, RoomError> {
        self.tick(now);
        if self.id != id || self.phase == Phase::Closed {
            return Err("CLOSED");
        }
        self.settings.port.ok_or("CLOSED")
    }

    /// Apply a V4 command from an attached connection and encode the reply.
    pub fn command(&mut self, connection: u64, parts: &[&str], now: Instant) -> String {
        self.tick(now);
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
        let mut reply = reply.unwrap_or_else(error_reply);
        if parts.first() == Some(&"SYNC") && !reply.starts_with("ERR ") && self.chat_identity(connection).is_some() {
            self.append_chat(connection, &mut reply);
        }
        reply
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
        let member = self.member(seat);
        let unique_reserve = config.boolean(&["perks", "reserve", "uniquePerQuality"], true);
        let held_augments = || member.earned_augments.iter().cloned()
            .chain(member.augments.iter().enumerate()
                .filter(|(index, _)| index + 1 != round)
                .flat_map(|(_, slot)| slot.earned()));
        let has_bottomless_pocket = held_augments().any(|h| h.id == "bottomless-pocket");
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
                && config.boolean(&["perks", id, "enabled"], true)
                && config.int(&["perks", id, "weight"], 1, 0, 10_000) > 0
        };
        let valid_quality = |id: &str, quality: u8| {
            match id {
                "bottomless-pocket" => quality == 3,
                "double_magazine" => i32::from(quality) == config.int(&["perks", id, "quality"], 2, 1, 3),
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
        let valid_rewards = if status == 1 && *selected == "transmutation" {
            match slot.tier {
                1 => matches!(rewards.as_slice(), [] | [(2, _)]),
                2 => matches!(rewards.as_slice(), [] | [(3, _)]),
                3 => rewards.len() <= 2,
                _ => false,
            }
        } else {
            rewards.is_empty()
        };
        if tier.parse::<u8>() != Ok(slot.tier)
            || revision == 0
            || candidates.len() > 3
            || !valid_rewards
            || candidates.iter().enumerate().any(|(index, id)| {
                !valid_id(id) || !valid_quality(id, slot.tier) || candidates[..index].contains(id)
            })
            || match status {
                0 | 2 => candidates.is_empty() || *selected != "-",
                1 => !candidates.contains(selected),
                3 => !candidates.is_empty() || *selected != "-",
                _ => true,
            }
        {
            return Err("INVALID");
        }
        let update = AugmentDraft {
            revision, refreshes, status, selected: (*selected).into(),
            candidates: candidates.iter().map(|id| (*id).to_owned()).collect(),
            rewards,
        };
        let old = &mut slot.draft;
        if update.revision < old.revision || update == *old {
            return Ok(());
        }
        let repeats_reserve = |id: &str, quality: u8| {
            unique_reserve && id == "reserve" && reserve_qualities & (1 << quality) != 0
        };
        if update.candidates.iter().any(|id| repeats_reserve(id, slot.tier))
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
        let tier = slot.tier;
        if status == 1 {
            let granted = std::iter::once((tier, *selected))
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
        } else {
            *old = update;
        }
        #[cfg(feature = "online-server")]
        let outputs = self.member(seat).augments[round - 1].draft.rewards.clone();
        #[cfg(feature = "online-server")]
        if let Some(stats) = &mut self.stats {
            stats.offer(_now, seat - 1, round, candidates, (status == 1).then_some(*selected), tier);
            for (quality, id) in &outputs {
                stats.output(tier, *quality, id);
            }
        }
        Ok(())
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
        let coop = self.coop_enabled && (is_partner || viewer.coop_capable);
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
                write!(reply, "COOP_SEAT {} 1 {} {} {} {} {}", index + 1, partner.id,
                    u8::from(partner.online() && offline_since.is_none()), u8::from(takeover), partner.avatar, partner.name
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
                    writeln!(reply, "COOP_SEAT {} 1 0 0 0 0 - - 0", index + 1).expect("string writer");
                } else {
                    writeln!(reply, "COOP_SEAT {} 1 0 0 0 0 -", index + 1).expect("string writer");
                }
            }
        }
        let (swap_from, swap_to) = if observer.is_some() { (0, 0) } else { self.swap_for(seat).unwrap_or((0, 0)) };
        let result = self.phase.result();
        let host = self.host_seat().expect("joined host");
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
            #[cfg(feature = "online-server")]
            self.append_cloud(&mut reply, seat, viewer, true);
            self.append_finish(true, now, &mut reply);
            reply.push_str("OK\n");
            return reply;
        }
        if let Some(progress) = &self.member(seat).progress {
            let difficulty = Difficulty::from_u8(self.settings.difficulty).unwrap_or(Difficulty::Fast);
            let (level, experience) = progress.level_and_experience(difficulty);
            write!(reply, " {} {level} {experience}", self.used_mower_rows).expect("string writer");
            let gift_seats = self.combat.as_ref()
                .filter(|_| self.phase == Phase::Playing)
                .map_or(0, crate::room::Room::card_gift_seats);
            write!(reply, " {gift_seats}").expect("string writer");
            if !is_partner {
                reply.push_str(" RESULTS ANIM");
                if self.phase == Phase::Playing {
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
                let opening_sun = opening_base + seat_bonus + column_bonus;
                writeln!(reply, "OPENING_SUN {} {opening_sun}", self.match_id).expect("string writer");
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
                "STAGE {} {} {} {} {} {} {} {} {} {} {} {} {} {} {} {} {} {} {} {} {}{route}",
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
                run.snow_columns,
            )
            .expect("string writer");
            if !is_partner && matches!(self.phase, Phase::Loading(_) | Phase::Choosing) {
                append_waves(&mut reply, &seat_stage.waves);
            }
            if let Some(boss) = &run.boss {
                writeln!(reply, "{}", boss.sync_line(self.match_id, seat)).expect("string writer");
            }
        }
        self.append_enemy_hexes(seat, is_partner, now, &mut reply);
        if is_partner {
            if matches!(self.phase, Phase::Choosing | Phase::Playing) {
                append_held_augments(&mut reply, self.match_id, self.member(seat));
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
            }
        }
        if self.phase == Phase::Playing {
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
                writeln!(reply, "CHARMKILLXP {} {} {} {}", id.seat, id.sequence, xp.stage_index, xp.xp_amount)
                    .expect("string writer");
            }
        }
        if results {
            self.append_results(seat, defeat_scene, now, &mut reply);
        }
        if let Some(combat) = &mut self.combat {
            if self.phase == Phase::Playing {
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
}

impl RoomSettings {
    pub fn parse(parts: &[&str]) -> Result<Self, RoomError> {
        let (capacity, difficulty, port, allow_spectate, name, password) = match *parts {
            [capacity, difficulty, port, allow_spectate @ ("0" | "1"), name, password] => {
                (capacity, difficulty, port, allow_spectate == "1", name, password)
            }
            [capacity, difficulty, port, name, password] => {
                (capacity, difficulty, port, true, name, password)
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
            name: name.into(),
            password: password.into(),
        })
    }

    pub(super) fn parse_hosted(parts: &[&str]) -> Result<Self, RoomError> {
        let (capacity, difficulty, allow_spectate, name, password) = match *parts {
            [capacity, difficulty, allow_spectate @ ("0" | "1"), name, password] => {
                (capacity, difficulty, allow_spectate == "1", name, password)
            }
            [capacity, difficulty, name, password] => {
                (capacity, difficulty, true, name, password)
            }
            _ => return Err("COMMAND"),
        };
        let capacity = capacity
            .parse()
            .ok()
            .filter(|n| (1..=4).contains(n))
            .ok_or("CAPACITY")?;
        let difficulty = difficulty.parse().map_err(|_| "INVALID")?;
        Self::hosted_with_spectate(capacity, difficulty, allow_spectate, name, password)
    }
}

impl Phase {
    fn code(self) -> char {
        match self {
            Self::Waiting => 'W',
            Self::Loading(_) => 'L',
            Self::Choosing => 'C',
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
