use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, Instant};

use crate::room::{CONEHEAD_ZOMBIE, MatchStatus, NORMAL_ZOMBIE, Room, SeatId};
use crate::room_wire::combat_command;

use v4::RoomCommand;

#[cfg(test)]
#[path = "room_service_tests.rs"]
mod tests;
#[path = "room_service_transport.rs"]
mod transport;
#[path = "room_service_v4.rs"]
mod v4;
pub use transport::serve;

const HEARTBEAT: Duration = Duration::from_secs(6);
const WAITING_RESERVATION: Duration = Duration::from_secs(15);
const MATCH_RESERVATION: Duration = Duration::from_secs(30);
const LOAD_TIMEOUT: Duration = Duration::from_secs(30);
const FINISH_DISPLAY: Duration = Duration::from_secs(5);
const MAX_NAME_BYTES: usize = 192;
const MAX_PASSWORD_BYTES: usize = 128;
const MATCH_LAWN_ROWS: u8 = 5;
const MAX_ZOMBIE_KIND: u32 = 32; // ZOMBIE_REDEYE_GARGANTUAR in ZombieType.
const LEVEL_REQUIREMENTS: [u16; 4] = [100, 150, 200, 250];
const MAX_EXPERIENCE: u16 =
    LEVEL_REQUIREMENTS[0] + LEVEL_REQUIREMENTS[1] + LEVEL_REQUIREMENTS[2] + LEVEL_REQUIREMENTS[3];

pub type RoomError = &'static str;

pub struct RoomSettings {
    capacity: usize,
    difficulty: u8,
    port: Option<u16>,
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
        Self::validated(capacity, difficulty, None, name_hex, password_hex)
    }

    fn validated(
        capacity: usize,
        difficulty: u8,
        port: Option<u16>,
        name: &str,
        password: &str,
    ) -> Result<Self, RoomError> {
        if !(2..=4).contains(&capacity) {
            return Err("CAPACITY");
        }
        if difficulty > 2 {
            return Err("INVALID");
        }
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

#[derive(Default)]
struct PlayerProgress {
    // Cumulative experience at stage entry, updated when the team wins.
    entry_experience: u16,
    earned_experience: u16,
    last_kill_sequence: u64,
}

impl PlayerProgress {
    fn record_kill(&mut self, sequence: u64, kind: u32, playing: bool) -> Result<(), RoomError> {
        let experience = match kind {
            NORMAL_ZOMBIE => 10,
            CONEHEAD_ZOMBIE => 20,
            0..=MAX_ZOMBIE_KIND => 30,
            _ => return Err("INVALID"),
        };
        if sequence == 0 {
            return Err("INVALID");
        }
        if sequence <= self.last_kill_sequence {
            return Ok(());
        }
        if !playing {
            return Err("STARTED");
        }
        if sequence - self.last_kill_sequence != 1 {
            return Err("INVALID");
        }
        self.last_kill_sequence = sequence;
        self.earned_experience =
            (self.earned_experience + experience).min(MAX_EXPERIENCE - self.entry_experience);
        Ok(())
    }

    fn level_and_experience(&self) -> (usize, u16) {
        let mut experience = self.entry_experience + self.earned_experience;
        for (level, required) in LEVEL_REQUIREMENTS.into_iter().enumerate() {
            if experience < required {
                return (level + 1, experience);
            }
            experience -= required;
        }
        (LEVEL_REQUIREMENTS.len() + 1, 0)
    }

    fn commit_victory(&mut self) {
        self.entry_experience += std::mem::take(&mut self.earned_experience);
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
    hosted_resume_until: Option<Instant>,
    ready: bool,
    loaded: bool,
    picked: bool,
    augment: AugmentDraft,
    notice: Option<RoomError>,
    progress: Option<PlayerProgress>,
}

#[derive(Default, PartialEq, Eq)]
struct AugmentDraft {
    revision: u64,
    refreshes: u64,
    status: u8,
    selected: String,
    candidates: Vec<String>,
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

#[derive(Clone, Copy)]
pub struct MemberProfile<'a> {
    pub key: &'a str,
    pub identity: &'a str,
    pub avatar: &'a str,
    pub name_hex: &'a str,
}

pub enum RoomAdmission<'a> {
    Host(MemberProfile<'a>),
    Join {
        profile: MemberProfile<'a>,
        password_hex: &'a str,
    },
    Resume {
        key: &'a str,
    },
}

#[cfg(feature = "online-server")]
#[derive(serde::Serialize)]
pub(crate) struct HostedListing {
    room_id: String,
    name_hex: String,
    host_name_hex: String,
    capacity: usize,
    occupied: usize,
    difficulty: u8,
    locked: bool,
}

pub struct RoomState {
    id: String,
    host_deadline: Instant,
    settings: RoomSettings,
    members: Vec<Option<Member>>,
    phase: Phase,
    combat: Option<Room>,
    match_id: u64,
    augment_tiers: [u8; 5],
    used_mower_rows: u8,
    last_load_timeout: Option<u64>,
    swaps: Vec<(SeatId, SeatId)>,
    kicked_identities: BTreeSet<String>,
    kicked_keys: BTreeMap<String, Option<Instant>>,
    kicked_connections: BTreeSet<u64>,
}

impl RoomState {
    pub fn new(id: String, settings: RoomSettings, now: Instant) -> Self {
        let members = std::iter::repeat_with(|| None)
            .take(settings.capacity)
            .collect();
        Self {
            id,
            host_deadline: now + WAITING_RESERVATION,
            settings,
            members,
            phase: Phase::Waiting,
            combat: None,
            match_id: 0,
            augment_tiers: [0; 5],
            used_mower_rows: 0,
            last_load_timeout: None,
            swaps: Vec::new(),
            kicked_identities: BTreeSet::new(),
            kicked_keys: BTreeMap::new(),
            kicked_connections: BTreeSet::new(),
        }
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
                self.members[0] = Some(prepare_member(profile, true, connection, now)?);
            }
            RoomAdmission::Join {
                profile,
                password_hex,
            } => {
                let MemberProfile { key, identity, .. } = profile;
                if self.kicked_identities.contains(identity) || self.kicked_keys.contains_key(key) {
                    return Err("KICKED");
                }
                if let Some(seat) = self.seat_matching(|member| {
                    !member.host && member.key == key && member.identity == identity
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
                if password_hex != self.settings.password {
                    return Err("PASSWORD");
                }
                if self
                    .members
                    .iter()
                    .flatten()
                    .any(|member| member.key == key || member.identity == identity)
                {
                    return Err("SESSION");
                }
                let vacant = self
                    .members
                    .iter_mut()
                    .find(|slot| slot.is_none())
                    .ok_or("FULL")?;
                *vacant = Some(prepare_member(profile, false, connection, now)?);
            }
            RoomAdmission::Resume { key } => {
                if self.kicked_keys.contains_key(key) {
                    return Err("KICKED");
                }
                let seat = self
                    .seat_matching(|member| member.key == key)
                    .ok_or("SESSION")?;
                self.reattach(seat, connection, now);
            }
        }
        Ok(())
    }

    fn reattach(&mut self, seat: SeatId, connection: u64, now: Instant) {
        let member = self.member_mut(seat);
        member.connection = Some(connection);
        member.last_traffic = now;
        member.disconnected_at = None;
        member.hosted_resume_until = None;
        if let Some(combat) = &mut self.combat {
            combat
                .set_match_online(seat, true)
                .expect("reserved match seat");
        }
        self.begin_pending_battle();
        if self.settings.port.is_none() {
            self.promote_host();
        }
    }

    fn try_command(
        &mut self,
        connection: u64,
        command: RoomCommand<'_>,
        now: Instant,
    ) -> Result<String, RoomError> {
        if self.kicked_connections.contains(&connection) {
            return Err("KICKED");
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
        let host = self.member(seat).host;
        match command {
            RoomCommand::Ping => return Ok("PONG\n".into()),
            RoomCommand::Sync => {
                if let Some(notice) = self.member_mut(seat).notice.take() {
                    return Err(notice);
                }
                return Ok(self.sync(seat));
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
                if self.members[target - 1].is_some() {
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
                    RoomSettings::parse(settings)?
                } else {
                    RoomSettings::parse_hosted(settings)?
                })?;
            }
            RoomCommand::Kick(target, member_id) => {
                self.require_waiting()?;
                require_host(host)?;
                let target = self.parse_target(target, member_id)?;
                if seat == target {
                    return Err("SEAT");
                }
                let kicked = self.members[target - 1].take().ok_or("SEAT")?;
                self.kicked_identities.insert(kicked.identity);
                let expires = self.settings.port.is_none().then(|| now + MATCH_RESERVATION);
                self.kicked_keys.insert(kicked.key, expires);
                self.kicked_connections.extend(kicked.connection);
                self.clear_swap_for(target);
            }
            RoomCommand::Start => {
                self.require_waiting()?;
                require_host(host)?;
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
            RoomCommand::Pick(id) => {
                self.require_match(id)?;
                if self.phase != Phase::Choosing && !self.member(seat).picked {
                    return Err("STARTED");
                }
                if self.member(seat).augment.status == 0 {
                    return Err("READY");
                }
                self.member_mut(seat).picked = true;
                self.begin_pending_battle();
            }
            RoomCommand::Augment(id, fields) => {
                self.require_match(id)?;
                if self.phase != Phase::Choosing {
                    return Err("STARTED");
                }
                self.update_augment(seat, fields)?;
            }
            RoomCommand::Cancel(id) => {
                require_host(host)?;
                self.require_match(id)?;
                if !matches!(self.phase, Phase::Loading(_) | Phase::Choosing) {
                    return Err("STARTED");
                }
                self.return_to_waiting(false);
            }
            RoomCommand::Match(id, combat) => {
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
                if let ["KILL", sequence, kind] = combat {
                    let sequence = sequence.parse().map_err(|_| "INVALID")?;
                    let kind = kind.parse().map_err(|_| "INVALID")?;
                    let playing = self.phase == Phase::Playing;
                    let progress = self
                        .member_mut(seat)
                        .progress
                        .as_mut()
                        .expect("active match");
                    progress.record_kill(sequence, kind, playing)?;
                    return Ok(format!("KILLED {sequence}\n"));
                }
                let reconnect_hold = self.phase == Phase::Playing
                    && self.members.iter().flatten().any(|member| !member.online());
                let combat_room = self.combat.as_mut().expect("active match");
                let reply = combat_command(combat_room, seat, combat, reconnect_hold, |_| {})
                    .ok_or("COMMAND")?;
                self.update_result(now);
                return Ok(reply);
            }
            RoomCommand::Unknown => return Err("COMMAND"),
        }
        Ok("OK\n".into())
    }

    fn configure(&mut self, settings: RoomSettings) -> Result<(), RoomError> {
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
                member.progress = Some(PlayerProgress::default());
            } else {
                combat.remove_seat(index + 1).expect("known seat");
            }
        }
        self.swaps.clear();
        self.kicked_identities.clear();
        if self.settings.port.is_some() {
            self.kicked_keys.clear();
        }
        self.match_id += 1;
        self.augment_tiers = std::array::from_fn(|_| match rand::random_range(0..100) {
            0..30 => 1,
            30..80 => 2,
            _ => 3,
        });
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
                    member.augment = AugmentDraft::default();
                    member.progress = None;
                }
            }
        }
        self.swaps.clear();
        self.combat = None;
        self.augment_tiers = [0; 5];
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
        self.remove_member(seat);
        if matches!(self.phase, Phase::Loading(_) | Phase::Choosing) {
            self.return_to_waiting(false);
        } else if self.combat.is_some() {
            self.update_result(now);
        }
    }

    fn remove_member(&mut self, seat: SeatId) {
        self.members[seat - 1] = None;
        self.clear_swap_for(seat);
        if !matches!(self.phase, Phase::Loading(_) | Phase::Choosing)
            && let Some(combat) = &mut self.combat
        {
            combat.remove_seat(seat).expect("known seat");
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
            && let Some(seat) = self.seat_matching(Member::online)
        {
            self.member_mut(seat).host = true;
        }
    }

    fn finish(&mut self, now: Instant, result: char) {
        self.combat
            .as_mut()
            .expect("active match")
            .close_pending_gifts();
        if result == 'V' {
            for member in self.members.iter_mut().flatten() {
                member
                    .progress
                    .as_mut()
                    .expect("active match")
                    .commit_victory();
            }
        }
        self.phase = Phase::Finished {
            until: now + FINISH_DISPLAY,
            result,
        };
    }

    pub fn tick(&mut self, now: Instant) {
        if self.phase == Phase::Closed {
            return;
        }
        if self.settings.port.is_some() && self.host_seat().is_none() && now >= self.host_deadline {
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
        if self.settings.port.is_none() {
            self.tick_hosted(now);
            return;
        }
        match self.phase {
            Phase::Loading(deadline) if now >= deadline => self.expire_loading(),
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

    fn tick_hosted(&mut self, now: Instant) {
        self.kicked_keys.retain(|_, expires| expires.is_none_or(|until| now < until));
        if let Some(host) = self.host_seat()
            && self
                .member(host)
                .hosted_resume_until
                .is_some_and(|deadline| now >= deadline)
        {
            self.leave(host, now);
        }
        for seat in 1..=self.members.len() {
            if self.members[seat - 1].as_ref().is_some_and(|member| {
                member
                    .hosted_resume_until
                    .is_some_and(|deadline| now >= deadline)
            }) {
                if self.phase == Phase::Playing {
                    self.remove_member(seat);
                    self.finish(now, 'A');
                } else {
                    self.leave(seat, now);
                }
            }
        }
        self.promote_host();
        match self.phase {
            Phase::Loading(deadline) if now >= deadline => self.expire_loading(),
            Phase::Finished { until, .. } if now >= until => self.return_to_waiting(false),
            _ => {}
        }
    }

    fn expire_loading(&mut self) {
        self.return_to_waiting(false);
        self.last_load_timeout = Some(self.match_id);
        for member in self.members.iter_mut().flatten() {
            member.notice = Some("LOAD_TIMEOUT");
        }
    }

    #[cfg(feature = "online-server")]
    pub(crate) fn is_attached(&self, connection: u64) -> bool {
        self.connection_seat(connection).is_some()
    }

    #[cfg(feature = "online-server")]
    pub(crate) fn is_empty(&self) -> bool {
        self.members.iter().all(Option::is_none)
    }

    #[cfg(feature = "online-server")]
    pub(crate) fn spectate_attendance(&self) -> Option<(u64, [Option<u64>; 4])> {
        (self.phase == Phase::Playing).then(|| {
            let players = std::array::from_fn(|index| {
                self.members
                    .get(index)
                    .and_then(Option::as_ref)
                    .and_then(|member| member.connection)
            });
            (self.match_id, players)
        })
    }

    #[cfg(feature = "online-server")]
    pub(crate) fn listing(&self) -> Option<HostedListing> {
        if self.phase != Phase::Waiting {
            return None;
        }
        let host = self.member(self.host_seat()?);
        if !host.online() {
            return None;
        }
        Some(HostedListing {
            room_id: self.id.clone(),
            name_hex: self.settings.name.clone(),
            host_name_hex: host.name.clone(),
            capacity: self.settings.capacity,
            occupied: self.members.iter().flatten().count(),
            difficulty: self.settings.difficulty,
            locked: self.settings.locked() != 0,
        })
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

    pub fn disconnect(&mut self, connection: u64, now: Instant) {
        self.kicked_connections.remove(&connection);
        if let Some(seat) = self.connection_seat(connection) {
            self.mark_offline(seat, now);
        }
    }

    fn mark_offline(&mut self, seat: SeatId, now: Instant) {
        let waiting = self.phase == Phase::Waiting;
        let hosted_resume_until = self.settings.port.is_none().then(|| {
            now + if waiting {
                WAITING_RESERVATION
            } else {
                MATCH_RESERVATION
            }
        });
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
    profile: MemberProfile<'_>,
    host: bool,
    connection: u64,
    now: Instant,
) -> Result<Member, RoomError> {
    let MemberProfile {
        key,
        identity,
        avatar,
        name_hex,
    } = profile;
    if !valid_token(key) || !valid_token(identity) {
        return Err("INVALID");
    }
    let avatar = parse_avatar(avatar)?;
    validate_hex(name_hex, MAX_NAME_BYTES, false)?;
    Ok(Member {
        id: connection,
        key: key.into(),
        identity: identity.into(),
        avatar,
        name: name_hex.into(),
        host,
        connection: Some(connection),
        last_traffic: now,
        disconnected_at: None,
        hosted_resume_until: None,
        ready: false,
        loaded: false,
        picked: false,
        augment: AugmentDraft::default(),
        notice: None,
        progress: None,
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
