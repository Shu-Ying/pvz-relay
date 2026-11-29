use std::collections::BTreeSet;
use std::fmt::Write;
use std::time::{Duration, Instant};

use crate::network::{append_deliveries, combat_command};
use crate::room::{MatchStatus, Room, SeatId};

#[path = "room_service_transport.rs"]
mod transport;
pub use transport::serve;

const HEARTBEAT: Duration = Duration::from_secs(6);
const WAITING_RESERVATION: Duration = Duration::from_secs(15);
const MATCH_RESERVATION: Duration = Duration::from_secs(30);
const LOAD_TIMEOUT: Duration = Duration::from_secs(30);
const FINISH_DISPLAY: Duration = Duration::from_secs(5);
const MAX_NAME_BYTES: usize = 192;
const MAX_PASSWORD_BYTES: usize = 128;
const MATCH_LAWN_ROWS: u8 = 5;

type RoomError = &'static str;

pub(super) struct RoomSettings {
    capacity: usize,
    difficulty: u8,
    port: u16,
    name: String,
    password: String,
}

impl RoomSettings {
    pub(super) fn parse(parts: &[&str]) -> Result<Self, RoomError> {
        let [capacity, difficulty, port, name, password] = *parts else {
            return Err("COMMAND");
        };
        let capacity = capacity
            .parse::<usize>()
            .ok()
            .filter(|capacity| (2..=4).contains(capacity))
            .ok_or("CAPACITY")?;
        let difficulty = difficulty
            .parse::<u8>()
            .ok()
            .filter(|difficulty| *difficulty <= 2)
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
            port,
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
    Loading(Instant),
    Choosing,
    Playing,
    Finished { until: Instant, result: char },
    Closed,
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

struct Member {
    id: u64,
    key: String,
    identity: String,
    avatar: u8,
    name: String,
    host: bool,
    connection: Option<u64>,
    last_traffic: Instant,
    disconnected_at: Option<Instant>,
    ready: bool,
    loaded: bool,
    picked: bool,
    notice: Option<RoomError>,
}

impl Member {
    fn online(&self) -> bool {
        self.connection.is_some()
    }

    fn expired(&self, now: Instant, reservation: Duration) -> bool {
        self.disconnected_at
            .is_some_and(|since| now >= since + reservation)
    }
}

pub(super) struct RoomState {
    id: String,
    host_secret: String,
    host_deadline: Instant,
    settings: RoomSettings,
    members: Vec<Option<Member>>,
    phase: Phase,
    combat: Option<Room>,
    match_id: u64,
    used_mower_rows: u8,
    last_load_timeout: Option<u64>,
    swaps: Vec<(SeatId, SeatId)>,
    kicked_identities: BTreeSet<String>,
    kicked_keys: BTreeSet<String>,
    kicked_connections: BTreeSet<u64>,
}

impl RoomState {
    pub(super) fn new(
        id: String,
        host_secret: String,
        settings: RoomSettings,
        now: Instant,
    ) -> Self {
        let members = std::iter::repeat_with(|| None)
            .take(settings.capacity)
            .collect();
        Self {
            id,
            host_secret,
            host_deadline: now + WAITING_RESERVATION,
            settings,
            members,
            phase: Phase::Waiting,
            combat: None,
            match_id: 0,
            used_mower_rows: 0,
            last_load_timeout: None,
            swaps: Vec::new(),
            kicked_identities: BTreeSet::new(),
            kicked_keys: BTreeSet::new(),
            kicked_connections: BTreeSet::new(),
        }
    }

    pub(super) fn discovery(&self) -> Option<String> {
        if self.phase != Phase::Waiting {
            return None;
        }
        let host = self.member(self.host_seat()?);
        Some(format!(
            "PVZ_RELAY_ROOM 4 {} {} {} {} {} {} {} {}",
            self.id,
            self.settings.port,
            self.settings.capacity,
            self.members.iter().flatten().count(),
            self.settings.difficulty,
            self.settings.locked(),
            self.settings.name,
            host.name
        ))
    }

    pub(super) fn control_port(&mut self, id: &str, now: Instant) -> Result<u16, RoomError> {
        self.tick(now);
        if self.id != id || self.phase == Phase::Closed {
            return Err("CLOSED");
        }
        Ok(self.settings.port)
    }

    pub(super) fn handshake(
        &mut self,
        connection: u64,
        local: bool,
        parts: &[&str],
        now: Instant,
    ) -> Result<(), RoomError> {
        self.tick(now);
        if self.phase == Phase::Closed {
            return Err("CLOSED");
        }
        let [
            mode @ ("HOST" | "JOIN" | "RESUME"),
            version,
            requested,
            rest @ ..,
        ] = parts
        else {
            return Err("COMMAND");
        };
        if *version != "4" {
            return Err("VERSION");
        }
        if *requested != self.id && (*mode != "JOIN" || *requested != "-") {
            return Err("NOT_FOUND");
        }
        match (*mode, rest) {
            ("HOST", [secret, key, identity, avatar, name]) => {
                if !local || *secret != self.host_secret {
                    return Err("NOT_HOST");
                }
                if let Some(seat) = self.host_seat() {
                    let member = self.member(seat);
                    if member.key != *key || member.identity != *identity {
                        return Err("HOST_BUSY");
                    }
                    self.reattach(seat, connection, now);
                    return Ok(());
                }
                self.members[0] = Some(prepare_member(
                    key, identity, avatar, name, true, connection, now,
                )?);
            }
            ("JOIN", [key, identity, avatar, name, password]) => {
                if self.kicked_identities.contains(*identity) || self.kicked_keys.contains(*key) {
                    return Err("KICKED");
                }
                if let Some(seat) = self.seat_matching(|member| {
                    !member.host && member.key == *key && member.identity == *identity
                }) {
                    self.reattach(seat, connection, now);
                    return Ok(());
                }
                if self.phase != Phase::Waiting {
                    return Err("STARTED");
                }
                if self.host_seat().is_none() {
                    return Err("NOT_FOUND");
                }
                if *password != self.settings.password {
                    return Err("PASSWORD");
                }
                if self
                    .members
                    .iter()
                    .flatten()
                    .any(|member| member.key == *key || member.identity == *identity)
                {
                    return Err("SESSION");
                }
                let vacant = self
                    .members
                    .iter_mut()
                    .find(|slot| slot.is_none())
                    .ok_or("FULL")?;
                *vacant = Some(prepare_member(
                    key, identity, avatar, name, false, connection, now,
                )?);
            }
            ("RESUME", [key]) => {
                if self.kicked_keys.contains(*key) {
                    return Err("KICKED");
                }
                let seat = self
                    .seat_matching(|member| member.key == *key)
                    .ok_or("SESSION")?;
                self.reattach(seat, connection, now);
            }
            _ => return Err("COMMAND"),
        }
        Ok(())
    }

    fn reattach(&mut self, seat: SeatId, connection: u64, now: Instant) {
        let member = self.member_mut(seat);
        member.connection = Some(connection);
        member.last_traffic = now;
        member.disconnected_at = None;
        if let Some(combat) = &mut self.combat {
            combat
                .set_match_online(seat, true)
                .expect("reserved match seat");
        }
        self.begin_pending_battle();
    }

    pub(super) fn command(
        &mut self,
        connection: u64,
        parts: &[&str],
        now: Instant,
        rebind: impl FnOnce(u16) -> Result<(), RoomError>,
    ) -> String {
        self.tick(now);
        self.try_command(connection, parts, now, rebind)
            .unwrap_or_else(error_reply)
    }

    fn try_command(
        &mut self,
        connection: u64,
        parts: &[&str],
        now: Instant,
        rebind: impl FnOnce(u16) -> Result<(), RoomError>,
    ) -> Result<String, RoomError> {
        if self.kicked_connections.contains(&connection) {
            return Err("KICKED");
        }
        if self.phase == Phase::Closed {
            return closed_reply(parts).map(str::to_owned).ok_or("CLOSED");
        }
        let Some(seat) = self.connection_seat(connection) else {
            return if parts == ["LEAVE"] {
                Ok("LEFT\n".into())
            } else {
                Err("SESSION")
            };
        };
        self.member_mut(seat).last_traffic = now;
        let host = self.member(seat).host;
        match parts {
            ["PING"] => return Ok("PONG\n".into()),
            ["SYNC"] => {
                if let Some(notice) = self.member_mut(seat).notice.take() {
                    return Err(notice);
                }
                return Ok(self.sync(seat));
            }
            ["CLOSE"] => {
                require_host(host)?;
                self.phase = Phase::Closed;
                return Ok("CLOSED\n".into());
            }
            ["LEAVE"] => {
                if host {
                    return Err("COMMAND");
                }
                self.leave(seat, now);
                return Ok("LEFT\n".into());
            }
            ["AVATAR", avatar] => {
                self.member_mut(seat).avatar = parse_avatar(avatar)?;
            }
            ["READY", ready @ ("0" | "1")] => {
                self.require_waiting()?;
                if *ready == "1" && self.swap_for(seat).is_some_and(|(from, _)| from == seat) {
                    self.clear_swap_for(seat);
                }
                self.member_mut(seat).ready = *ready == "1";
            }
            ["MOVE", target] => {
                self.require_waiting()?;
                self.require_movable(seat)?;
                let target = self.parse_seat(target)?;
                if self.members[target - 1].is_some() {
                    return Err("SEAT");
                }
                self.clear_swap_for(seat);
                self.members.swap(seat - 1, target - 1);
            }
            ["SWAP", target, member_id] => {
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
            ["SWAPREPLY", accept @ ("0" | "1"), requester_id] => {
                self.require_waiting()?;
                let (from, to) = self
                    .swap_for(seat)
                    .filter(|&(_, to)| to == seat)
                    .ok_or("SWAP")?;
                if requester_id.parse::<u64>() != Ok(self.member(from).id) {
                    return Err("SWAP");
                }
                self.clear_swap_for(seat);
                if *accept == "1" {
                    self.members.swap(from - 1, to - 1);
                }
            }
            ["SWAPCANCEL"] => {
                self.require_waiting()?;
                self.swap_for(seat)
                    .filter(|&(from, _)| from == seat)
                    .ok_or("SWAP")?;
                self.clear_swap_for(seat);
            }
            ["CONFIG", settings @ ..] => {
                self.require_waiting()?;
                require_host(host)?;
                self.configure(RoomSettings::parse(settings)?, rebind)?;
            }
            ["KICK", target, member_id] => {
                self.require_waiting()?;
                require_host(host)?;
                let target = self.parse_target(target, member_id)?;
                if seat == target {
                    return Err("SEAT");
                }
                let kicked = self.members[target - 1].take().ok_or("SEAT")?;
                self.kicked_identities.insert(kicked.identity);
                self.kicked_keys.insert(kicked.key);
                self.kicked_connections.extend(kicked.connection);
                self.clear_swap_for(target);
            }
            ["START"] => {
                self.require_waiting()?;
                require_host(host)?;
                self.start(now)?;
            }
            ["LOAD", id] => {
                if let Some(expired) = self.last_load_timeout
                    && id.parse() == Ok(expired)
                {
                    self.member_mut(seat).notice = None;
                    return Err("LOAD_TIMEOUT");
                }
                self.require_match(id)?;
                if !matches!(self.phase, Phase::Loading(_)) && !self.member(seat).loaded {
                    return Err("STARTED");
                }
                self.member_mut(seat).loaded = true;
                if matches!(self.phase, Phase::Loading(_))
                    && self.members.iter().flatten().all(|member| member.loaded)
                {
                    self.phase = Phase::Choosing;
                }
            }
            ["PICK", id] => {
                self.require_match(id)?;
                if self.phase != Phase::Choosing && !self.member(seat).picked {
                    return Err("STARTED");
                }
                self.member_mut(seat).picked = true;
                self.begin_pending_battle();
            }
            ["CANCEL", id] => {
                require_host(host)?;
                self.require_match(id)?;
                if !matches!(self.phase, Phase::Loading(_) | Phase::Choosing) {
                    return Err("STARTED");
                }
                self.return_to_waiting(false);
            }
            ["M", id, combat @ ..] => {
                self.require_match(id)?;
                if !matches!(
                    self.phase,
                    Phase::Playing
                        | Phase::Finished {
                            result: 'V' | 'D',
                            ..
                        }
                ) {
                    return Err("STARTED");
                }
                if let ["MOWERS", rows] = combat {
                    if self.members.iter().rposition(Option::is_some) != Some(seat - 1) {
                        return Err("SEAT");
                    }
                    let rows = rows
                        .parse::<u8>()
                        .ok()
                        .filter(|rows| *rows < (1 << MATCH_LAWN_ROWS))
                        .ok_or("INVALID")?;
                    self.used_mower_rows |= rows;
                    return Ok("OK\n".into());
                }
                let reconnect_hold = self.phase == Phase::Playing
                    && self.members.iter().flatten().any(|member| !member.online());
                let combat_room = self.combat.as_mut().expect("active match");
                let reply = combat_command(combat_room, seat, combat, reconnect_hold, |_| {})
                    .ok_or("COMMAND")?;
                self.update_result(now);
                return Ok(reply);
            }
            _ => return Err("COMMAND"),
        }
        Ok("OK\n".into())
    }

    fn sync(&self, seat: SeatId) -> String {
        let mut reply = String::new();
        for (index, member) in self
            .members
            .iter()
            .enumerate()
            .filter_map(|(index, slot)| slot.as_ref().map(|member| (index, member)))
        {
            writeln!(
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
        }
        let (swap_from, swap_to) = self.swap_for(seat).unwrap_or((0, 0));
        let result = self.phase.result();
        let host = self.host_seat().expect("joined host");
        let password = if seat == host {
            &self.settings.password
        } else {
            "-"
        };
        write!(
            reply,
            "ROOM {} {} {} {} {} {} {seat} {host} {swap_from} {swap_to} {} {} {password} {result}",
            self.phase.code(),
            if self.combat.is_some() {
                self.match_id
            } else {
                0
            },
            self.settings.capacity,
            self.settings.difficulty,
            self.settings.port,
            self.settings.locked(),
            self.settings.name,
            self.id,
        )
        .expect("string writer");
        if self.used_mower_rows != 0 {
            write!(reply, " {}", self.used_mower_rows).expect("string writer");
        }
        reply.push('\n');
        if let Some(combat) = &self.combat {
            if self.phase == Phase::Playing {
                append_deliveries(combat, seat, &mut reply);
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

    fn configure(
        &mut self,
        settings: RoomSettings,
        rebind: impl FnOnce(u16) -> Result<(), RoomError>,
    ) -> Result<(), RoomError> {
        if self
            .members
            .iter()
            .skip(settings.capacity)
            .any(Option::is_some)
        {
            return Err("CAPACITY");
        }
        if self.settings.port != settings.port {
            if self.members.iter().flatten().count() != 1 {
                return Err("PORT");
            }
            rebind(settings.port)?;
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
        self.settings = settings;
        Ok(())
    }

    fn start(&mut self, now: Instant) -> Result<(), RoomError> {
        if self
            .members
            .iter()
            .flatten()
            .any(|member| !member.online() || (!member.host && !member.ready))
        {
            return Err("READY");
        }
        let mut combat = Room::new(&[MATCH_LAWN_ROWS; 4][..self.members.len()]).expect("day lawns");
        for (index, member) in self.members.iter_mut().enumerate() {
            if let Some(member) = member {
                member.notice = None;
            } else {
                combat.remove_seat(index + 1).expect("known seat");
            }
        }
        self.swaps.clear();
        self.kicked_identities.clear();
        self.kicked_keys.clear();
        self.match_id += 1;
        self.combat = Some(combat);
        self.phase = Phase::Loading(now + LOAD_TIMEOUT);
        Ok(())
    }

    fn return_to_waiting(&mut self, release_offline: bool) {
        for slot in &mut self.members {
            if let Some(member) = slot {
                if release_offline && !member.host && !member.online() {
                    *slot = None;
                } else {
                    member.ready = false;
                    member.loaded = false;
                    member.picked = false;
                }
            }
        }
        self.swaps.clear();
        self.combat = None;
        self.used_mower_rows = 0;
        self.phase = Phase::Waiting;
    }

    fn begin_pending_battle(&mut self) {
        if self.phase == Phase::Choosing
            && self
                .members
                .iter()
                .flatten()
                .all(|member| member.online() && member.picked)
        {
            self.phase = Phase::Playing;
        }
    }

    fn leave(&mut self, seat: SeatId, now: Instant) {
        self.members[seat - 1] = None;
        self.clear_swap_for(seat);
        if matches!(self.phase, Phase::Loading(_) | Phase::Choosing) {
            self.return_to_waiting(false);
        } else if let Some(combat) = &mut self.combat {
            combat.remove_seat(seat).expect("known seat");
            self.update_result(now);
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

    fn finish(&mut self, now: Instant, result: char) {
        self.phase = Phase::Finished {
            until: now + FINISH_DISPLAY,
            result,
        };
    }

    pub(super) fn tick(&mut self, now: Instant) {
        if self.phase == Phase::Closed {
            return;
        }
        if self.host_seat().is_none() && now >= self.host_deadline {
            self.phase = Phase::Closed;
            return;
        }
        for seat in 1..=self.members.len() {
            if let Some(member) = &self.members[seat - 1] {
                let silence = member.last_traffic + HEARTBEAT;
                if member.online() && now >= silence {
                    self.mark_offline(seat, silence);
                }
            }
        }
        match self.phase {
            Phase::Loading(deadline) if now >= deadline => {
                self.return_to_waiting(false);
                self.last_load_timeout = Some(self.match_id);
                for member in self.members.iter_mut().flatten() {
                    member.notice = Some("LOAD_TIMEOUT");
                }
            }
            Phase::Waiting => {
                for seat in 1..=self.members.len() {
                    if let Some(member) = &self.members[seat - 1]
                        && member.expired(now, WAITING_RESERVATION)
                    {
                        if member.host {
                            self.phase = Phase::Closed;
                            return;
                        }
                        self.members[seat - 1] = None;
                    }
                }
            }
            Phase::Choosing | Phase::Playing | Phase::Finished { .. } => {
                if self
                    .members
                    .iter()
                    .flatten()
                    .any(|member| member.host && member.expired(now, MATCH_RESERVATION))
                {
                    self.phase = Phase::Closed;
                    return;
                }
                if self.release_expired_guests(now) {
                    match self.phase {
                        Phase::Choosing => self.return_to_waiting(false),
                        Phase::Playing => self.finish(now, 'A'),
                        _ => {}
                    }
                }
                if let Phase::Finished { until, .. } = self.phase
                    && now >= until
                {
                    self.return_to_waiting(true);
                }
            }
            _ => {}
        }
    }

    fn release_expired_guests(&mut self, now: Instant) -> bool {
        let mut released = false;
        let combat = self.combat.as_mut().expect("active match");
        for (index, slot) in self.members.iter_mut().enumerate() {
            if slot
                .as_ref()
                .is_some_and(|member| !member.host && member.expired(now, MATCH_RESERVATION))
            {
                *slot = None;
                combat.remove_seat(index + 1).expect("active match seat");
                released = true;
            }
        }
        released
    }

    pub(super) fn disconnect(&mut self, connection: u64, now: Instant) {
        self.kicked_connections.remove(&connection);
        if let Some(seat) = self.connection_seat(connection) {
            self.mark_offline(seat, now);
        }
    }

    fn mark_offline(&mut self, seat: SeatId, now: Instant) {
        let waiting = self.phase == Phase::Waiting;
        let member = self.member_mut(seat);
        member.connection = None;
        member.disconnected_at = Some(now);
        if waiting {
            member.ready = false;
        }
        self.clear_swap_for(seat);
        if let Some(combat) = &mut self.combat {
            combat
                .set_match_online(seat, false)
                .expect("active match seat");
        }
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
}

fn require_host(host: bool) -> Result<(), RoomError> {
    if host { Ok(()) } else { Err("NOT_HOST") }
}

fn prepare_member(
    key: &str,
    identity: &str,
    avatar: &str,
    name: &str,
    host: bool,
    connection: u64,
    now: Instant,
) -> Result<Member, RoomError> {
    if !valid_token(key) || !valid_token(identity) {
        return Err("INVALID");
    }
    let avatar = parse_avatar(avatar)?;
    validate_hex(name, MAX_NAME_BYTES, false)?;
    Ok(Member {
        id: connection,
        key: key.into(),
        identity: identity.into(),
        avatar,
        name: name.into(),
        host,
        connection: Some(connection),
        last_traffic: now,
        disconnected_at: None,
        ready: false,
        loaded: false,
        picked: false,
        notice: None,
    })
}

fn parse_avatar(avatar: &str) -> Result<u8, RoomError> {
    avatar
        .parse::<u8>()
        .ok()
        .filter(|avatar| *avatar < 5)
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

fn closed_reply(parts: &[&str]) -> Option<&'static str> {
    match *parts {
        ["CLOSE"] => Some("CLOSED\n"),
        ["LEAVE"] => Some("LEFT\n"),
        _ => None,
    }
}

fn error_reply(error: RoomError) -> String {
    format!("ERR {error}\n")
}
