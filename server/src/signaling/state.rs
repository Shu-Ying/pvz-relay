use std::collections::HashMap;
use std::fmt::Write;
use std::net::IpAddr;
use std::time::{Duration, Instant};

use ring::digest::{SHA256, digest};
use subtle::ConstantTimeEq;
use tokio::sync::mpsc;

use super::ice::IceConfig;
use super::protocol::{
    Command, JoinRequest, ListedRoom, Path, Room, ServerMessage, Version, valid_id, valid_token,
};

const ROOM_TTL: Duration = Duration::from_secs(45);
const ATTEMPT_TTL: Duration = Duration::from_secs(60);
const ATTEMPT_REUSE_DELAY: Duration = Duration::from_secs(120);
const INITIAL_JOIN_RETRY_TTL: Duration = Duration::from_secs(12);
const MAX_ROOMS: usize = 128;
const MAX_ROOMS_PER_IP: usize = 8;
const MAX_ATTEMPTS: usize = 512;
const MAX_HOST_ATTEMPTS: usize = 8;
const MAX_GUEST_ATTEMPTS: usize = 4;
const MAX_RECENT_ATTEMPTS: usize = 2048;
const MAX_RECENT_INITIAL_KEYS: usize = 16;
const MAX_RESUME_KEYS: usize = 4;
const MAX_SOCKETS_PER_IP: usize = 32;
const MAX_TURN_IPS: usize = 2048;
const TURN_ISSUE_PERIOD: Duration = Duration::from_secs(60);
const MAX_TURN_JOINS_PER_PERIOD: u16 = 16;

#[derive(Clone)]
pub(super) struct Peer {
    pub id: u64,
    pub outgoing: mpsc::Sender<ServerMessage>,
}

pub(super) struct Session {
    peer: Peer,
    ip: IpAddr,
    version: Option<Version>,
    room_id: Option<String>,
}

impl Session {
    pub fn new(peer: Peer, ip: IpAddr) -> Self {
        Self {
            peer,
            ip,
            version: None,
            room_id: None,
        }
    }

    pub fn has_hello(&self) -> bool {
        self.version.is_some()
    }

    fn hello(&mut self, version: Version) -> ServerMessage {
        if !version.supported() || self.version.as_ref().is_some_and(|old| old != &version) {
            return ServerMessage::error("VERSION", None);
        }
        self.version = Some(version);
        ServerMessage::HelloOk
    }
}

struct RoomLease {
    room: Room,
    owner_key: String,
    host: Option<Peer>,
    owner_ip: IpAddr,
    version: Version,
    expires: Instant,
    turn_budget: Option<Window>,
    resume_keys: Vec<String>,
    initial_keys: HashMap<String, Instant>,
}

impl RoomLease {
    fn live_host(&self, now: Instant) -> Option<&Peer> {
        self.host
            .as_ref()
            .filter(|host| self.expires > now && !host.outgoing.is_closed())
    }

    fn knows_key(&self, key: &str, now: Instant) -> bool {
        self.initial_keys
            .get(key)
            .is_some_and(|expires| *expires > now)
            || self
                .resume_keys
                .iter()
                .any(|accepted| bool::from(accepted.as_bytes().ct_eq(key.as_bytes())))
    }
}

fn valid_resume_keys(keys: &[String]) -> bool {
    keys.len() <= MAX_RESUME_KEYS && keys.iter().all(|key| valid_token(key, 1, 128))
}

fn room_id_for_owner(owner_key: &str) -> String {
    let digest = digest(&SHA256, owner_key.as_bytes());
    let mut id = String::with_capacity(32);
    for byte in &digest.as_ref()[..16] {
        write!(&mut id, "{byte:02x}").expect("writing to a string cannot fail");
    }
    id
}

struct AttemptPath {
    path: Path,
    offered: bool,
    answered: bool,
}

struct Attempt {
    room_id: String,
    host: Peer,
    guest: Peer,
    paths: Vec<AttemptPath>,
    expires: Instant,
}

impl Attempt {
    fn cancel(&self, id: &str, sender: Option<u64>) {
        for peer in [&self.host, &self.guest] {
            if sender != Some(peer.id) {
                let _ = peer.outgoing.try_send(ServerMessage::Cancel {
                    attempt_id: id.to_owned(),
                });
            }
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct Window {
    deadline: Instant,
    uses: u16,
}

impl Window {
    pub fn new(now: Instant, period: Duration) -> Self {
        Self {
            deadline: now + period,
            uses: 0,
        }
    }

    pub fn permits(self, now: Instant, limit: u16) -> bool {
        self.deadline <= now || self.uses < limit
    }

    pub fn record(&mut self, now: Instant, period: Duration) {
        if self.deadline <= now {
            *self = Self::new(now, period);
        }
        self.uses += 1;
    }
}

pub(super) struct Broker {
    ice: IceConfig,
    rooms: HashMap<String, RoomLease>,
    attempts: HashMap<String, Attempt>,
    used_attempts: HashMap<String, Instant>,
    connected_by_ip: HashMap<IpAddr, usize>,
    turn_by_ip: HashMap<IpAddr, Window>,
}

impl Broker {
    pub fn new(ice: IceConfig) -> Self {
        Self {
            ice,
            rooms: HashMap::new(),
            attempts: HashMap::new(),
            used_attempts: HashMap::new(),
            connected_by_ip: HashMap::new(),
            turn_by_ip: HashMap::new(),
        }
    }

    pub fn connect(&mut self, ip: IpAddr) -> bool {
        let count = self.connected_by_ip.entry(ip).or_default();
        if *count >= MAX_SOCKETS_PER_IP {
            return false;
        }
        *count += 1;
        true
    }

    pub fn disconnect(&mut self, session: &Session) {
        if let Some(count) = self.connected_by_ip.get_mut(&session.ip) {
            *count -= 1;
            if *count == 0 {
                self.connected_by_ip.remove(&session.ip);
            }
        }
        if let Some(room) = session
            .room_id
            .as_ref()
            .and_then(|id| self.rooms.get_mut(id))
            && room
                .host
                .as_ref()
                .is_some_and(|host| host.id == session.peer.id)
        {
            room.host = None;
        }
        let id = session.peer.id;
        self.cancel_attempts(
            |attempt| attempt.host.id == id || attempt.guest.id == id,
            Some(id),
        );
    }

    pub fn sweep(&mut self, now: Instant) {
        self.rooms.retain(|_, room| room.expires > now);
        self.attempts.retain(|id, attempt| {
            let active = attempt.expires > now && self.rooms.contains_key(&attempt.room_id);
            if !active {
                attempt.cancel(id, None);
            }
            active
        });
        self.used_attempts.retain(|_, expires| *expires > now);
        self.turn_by_ip.retain(|_, budget| budget.deadline > now);
    }

    pub fn dispatch(
        &mut self,
        session: &mut Session,
        command: Command,
        now: Instant,
    ) -> Option<ServerMessage> {
        let command = match command {
            Command::Hello(version) => return Some(session.hello(version)),
            command => command,
        };
        if !session.has_hello() {
            return Some(ServerMessage::error("UNAUTHORIZED", None));
        }

        match command {
            Command::Register {
                room,
                owner_key,
                resume_keys,
            } => Some(
                match self.register(session, room, owner_key, resume_keys, now) {
                    Ok(room_id) => ServerMessage::Registered { room_id },
                    Err(code) => ServerMessage::error(code, None),
                },
            ),
            Command::Heartbeat {
                room_id,
                room,
                resume_keys,
            } => self.update_room(session, room_id, Some((room, resume_keys)), now),
            Command::CloseRoom { room_id } => self.update_room(session, room_id, None, now),
            Command::ListRooms => Some(self.list(session, now)),
            Command::Join(request) => {
                let attempt_id = request.attempt_id.clone();
                Some(
                    self.join(session, request, now)
                        .unwrap_or_else(|code| ServerMessage::error(code, Some(attempt_id))),
                )
            }
            Command::Offer {
                attempt_id,
                path,
                sdp,
            } => self.forward(
                session,
                ServerMessage::Offer {
                    attempt_id,
                    path,
                    sdp,
                },
                now,
            ),
            Command::Answer {
                attempt_id,
                path,
                sdp,
            } => self.forward(
                session,
                ServerMessage::Answer {
                    attempt_id,
                    path,
                    sdp,
                },
                now,
            ),
            Command::Candidate {
                attempt_id,
                path,
                candidate,
            } => self.forward(
                session,
                ServerMessage::Candidate {
                    attempt_id,
                    path,
                    candidate,
                },
                now,
            ),
            Command::Cancel { attempt_id } => self.cancel(session, attempt_id),
            Command::Hello(_) => unreachable!(),
        }
    }

    fn register(
        &mut self,
        session: &mut Session,
        room: Room,
        owner_key: String,
        resume_keys: Vec<String>,
        now: Instant,
    ) -> Result<String, &'static str> {
        if !room.valid() || !valid_token(&owner_key, 16, 128) || !valid_resume_keys(&resume_keys) {
            return Err("INVALID");
        }
        if room.room_id != room_id_for_owner(&owner_key) {
            return Err("UNAUTHORIZED");
        }
        let id = room.room_id.clone();
        if session
            .room_id
            .as_ref()
            .is_some_and(|registered| registered != &id)
        {
            return Err("BUSY");
        }
        if self
            .rooms
            .get(&id)
            .is_some_and(|lease| lease.expires <= now)
        {
            self.remove_room(&id);
        }
        let version = session.version.as_ref().ok_or("UNAUTHORIZED")?;
        let old_lease = self.rooms.get(&id);
        if let Some(existing) = old_lease {
            if !bool::from(existing.owner_key.as_bytes().ct_eq(owner_key.as_bytes())) {
                return Err("UNAUTHORIZED");
            }
            if &existing.version != version {
                return Err("VERSION");
            }
        } else if self.rooms.len() >= MAX_ROOMS {
            return Err("BUSY");
        }
        if self
            .rooms
            .iter()
            .filter(|(other_id, lease)| {
                *other_id != &id && lease.owner_ip == session.ip && lease.expires > now
            })
            .count()
            >= MAX_ROOMS_PER_IP
        {
            return Err("RATE_LIMIT");
        }
        let old_host_id = old_lease
            .and_then(|lease| lease.host.as_ref())
            .map(|host| host.id);
        let turn_budget = old_lease.and_then(|lease| lease.turn_budget);
        let initial_keys = self
            .rooms
            .get_mut(&id)
            .map(|lease| std::mem::take(&mut lease.initial_keys))
            .unwrap_or_default();
        self.rooms.insert(
            id.clone(),
            RoomLease {
                room,
                owner_key,
                host: Some(session.peer.clone()),
                owner_ip: session.ip,
                version: version.clone(),
                expires: now + ROOM_TTL,
                turn_budget,
                resume_keys,
                initial_keys,
            },
        );
        session.room_id = Some(id.clone());
        if let Some(old_host_id) = old_host_id.filter(|old| *old != session.peer.id) {
            self.cancel_attempts(|attempt| attempt.room_id == id, Some(old_host_id));
        }
        Ok(id)
    }

    fn update_room(
        &mut self,
        session: &mut Session,
        room_id: String,
        update: Option<(Room, Vec<String>)>,
        now: Instant,
    ) -> Option<ServerMessage> {
        let Some(lease) = self
            .rooms
            .get_mut(&room_id)
            .filter(|lease| lease.expires > now)
        else {
            return Some(ServerMessage::error("NOT_FOUND", None));
        };
        if lease
            .host
            .as_ref()
            .is_none_or(|host| host.id != session.peer.id)
        {
            return Some(ServerMessage::error("UNAUTHORIZED", None));
        }
        if let Some((room, resume_keys)) = update {
            if room.room_id != room_id || !room.valid() || !valid_resume_keys(&resume_keys) {
                return Some(ServerMessage::error("INVALID", None));
            }
            lease.room = room;
            lease.expires = now + ROOM_TTL;
            lease.resume_keys = resume_keys;
        } else {
            self.remove_room(&room_id);
            session.room_id = None;
        }
        None
    }

    fn list(&self, session: &Session, now: Instant) -> ServerMessage {
        let mut rooms: Vec<_> = self
            .rooms
            .values()
            .filter(|lease| {
                lease.room.joinable
                    && lease.live_host(now).is_some()
                    && session.version.as_ref() == Some(&lease.version)
            })
            .map(|lease| ListedRoom {
                room: lease.room.clone(),
                version: lease.version.clone(),
            })
            .collect();
        rooms.sort_unstable_by(|left, right| left.room.room_id.cmp(&right.room.room_id));
        ServerMessage::Rooms { rooms }
    }

    fn join(
        &mut self,
        session: &Session,
        request: JoinRequest,
        now: Instant,
    ) -> Result<ServerMessage, &'static str> {
        let JoinRequest {
            room_id,
            attempt_id,
            resume,
            peer_key,
            paths,
        } = request;
        if !valid_id(&room_id)
            || !valid_id(&attempt_id)
            || !valid_token(&peer_key, 1, 128)
            || !(1..=2).contains(&paths.len())
            || (paths.len() == 2 && paths[0] == paths[1])
        {
            return Err("INVALID");
        }
        if self.attempts.len() >= MAX_ATTEMPTS
            || self.used_attempts.len() >= MAX_RECENT_ATTEMPTS
            || self.used_attempts.contains_key(&attempt_id)
        {
            return Err("BUSY");
        }
        let lease = self
            .rooms
            .get(&room_id)
            .filter(|lease| lease.expires > now)
            .ok_or("NOT_FOUND")?;
        if session.version.as_ref() != Some(&lease.version) {
            return Err("VERSION");
        }
        let host = lease.live_host(now).ok_or("OFFLINE")?.clone();
        if host.id == session.peer.id {
            return Err("INVALID");
        }
        let known_key = lease.knows_key(&peer_key, now);
        if !known_key {
            if resume {
                return Err("UNAUTHORIZED");
            }
            if lease.room.occupied >= lease.room.capacity {
                return Err("FULL");
            }
            if !lease.room.joinable {
                return Err("STARTED");
            }
            if lease
                .initial_keys
                .values()
                .filter(|expires| **expires > now)
                .count()
                >= MAX_RECENT_INITIAL_KEYS
            {
                return Err("BUSY");
            }
        }
        if self
            .attempts
            .values()
            .filter(|attempt| attempt.host.id == host.id)
            .count()
            >= MAX_HOST_ATTEMPTS
            || self
                .attempts
                .values()
                .filter(|attempt| attempt.guest.id == session.peer.id)
                .count()
                >= MAX_GUEST_ATTEMPTS
        {
            return Err("BUSY");
        }

        let outgoing = host.outgoing.clone();
        let permit = outgoing.try_reserve().map_err(|_| "BUSY")?;
        let issue_turn =
            self.ice.issues_turn(&paths) && self.can_issue_turn(session.ip, lease, now);
        let (host_ice, guest_ice) = self.ice.for_join(&paths, issue_turn).map_err(|_| "BUSY")?;
        if issue_turn {
            self.record_turn_issue(session.ip, &room_id, now);
        }
        if !known_key && let Some(lease) = self.rooms.get_mut(&room_id) {
            lease.initial_keys.retain(|_, expires| *expires > now);
            lease
                .initial_keys
                .insert(peer_key.clone(), now + INITIAL_JOIN_RETRY_TTL);
        }
        self.used_attempts
            .insert(attempt_id.clone(), now + ATTEMPT_REUSE_DELAY);
        self.attempts.insert(
            attempt_id.clone(),
            Attempt {
                room_id: room_id.clone(),
                host,
                guest: session.peer.clone(),
                paths: paths
                    .iter()
                    .map(|path| AttemptPath {
                        path: *path,
                        offered: false,
                        answered: false,
                    })
                    .collect(),
                expires: now + ATTEMPT_TTL,
            },
        );
        permit.send(ServerMessage::JoinRequested {
            room_id: room_id.clone(),
            attempt_id: attempt_id.clone(),
            resume,
            peer_key,
            paths: paths.clone(),
            ice_servers: host_ice,
        });
        Ok(ServerMessage::JoinReady {
            room_id,
            attempt_id,
            paths,
            ice_servers: guest_ice,
        })
    }

    fn can_issue_turn(&self, ip: IpAddr, room: &RoomLease, now: Instant) -> bool {
        room.turn_budget
            .is_none_or(|budget| budget.permits(now, MAX_TURN_JOINS_PER_PERIOD))
            && self
                .turn_by_ip
                .get(&ip)
                .map_or(self.turn_by_ip.len() < MAX_TURN_IPS, |budget| {
                    budget.permits(now, MAX_TURN_JOINS_PER_PERIOD)
                })
    }

    fn record_turn_issue(&mut self, ip: IpAddr, room_id: &str, now: Instant) {
        self.turn_by_ip
            .entry(ip)
            .or_insert_with(|| Window::new(now, TURN_ISSUE_PERIOD))
            .record(now, TURN_ISSUE_PERIOD);
        if let Some(lease) = self.rooms.get_mut(room_id) {
            lease
                .turn_budget
                .get_or_insert_with(|| Window::new(now, TURN_ISSUE_PERIOD))
                .record(now, TURN_ISSUE_PERIOD);
        }
    }

    fn forward(
        &mut self,
        session: &Session,
        message: ServerMessage,
        now: Instant,
    ) -> Option<ServerMessage> {
        let (id, path, direction) = match &message {
            ServerMessage::Offer {
                attempt_id,
                path,
                sdp,
            } if !sdp.is_empty() && sdp.len() <= 48 * 1024 => (attempt_id, path, Signal::Offer),
            ServerMessage::Answer {
                attempt_id,
                path,
                sdp,
            } if !sdp.is_empty() && sdp.len() <= 48 * 1024 => (attempt_id, path, Signal::Answer),
            ServerMessage::Candidate {
                attempt_id,
                path,
                candidate,
            } if candidate.is_null()
                || (candidate.is_object() && candidate.to_string().len() <= 4096) =>
            {
                (attempt_id, path, Signal::Candidate)
            }
            ServerMessage::Offer { attempt_id, .. }
            | ServerMessage::Answer { attempt_id, .. }
            | ServerMessage::Candidate { attempt_id, .. } => {
                return Some(ServerMessage::error("INVALID", Some(attempt_id.clone())));
            }
            _ => unreachable!(),
        };
        let error = |code| ServerMessage::error(code, Some(id.clone()));
        let Some(attempt) = self.attempts.get_mut(id).filter(|attempt| {
            attempt.expires > now
                && self
                    .rooms
                    .get(&attempt.room_id)
                    .is_some_and(|lease| lease.expires > now)
        }) else {
            return Some(error("NOT_FOUND"));
        };
        let sender_is_guest = attempt.guest.id == session.peer.id;
        let sender_is_host = attempt.host.id == session.peer.id;
        if !(sender_is_guest || sender_is_host)
            || (direction == Signal::Offer && !sender_is_guest)
            || (direction == Signal::Answer && !sender_is_host)
        {
            return Some(error("UNAUTHORIZED"));
        }
        let Some(path_state) = attempt.paths.iter_mut().find(|active| &active.path == path) else {
            return Some(error("INVALID"));
        };
        if (direction == Signal::Offer && path_state.offered)
            || (direction == Signal::Answer && (!path_state.offered || path_state.answered))
        {
            return Some(error("INVALID"));
        }
        let recipient = if sender_is_guest {
            &attempt.host
        } else {
            &attempt.guest
        };
        let Ok(permit) = recipient.outgoing.try_reserve() else {
            return Some(error("BUSY"));
        };
        permit.send(message);
        path_state.offered |= direction == Signal::Offer;
        path_state.answered |= direction == Signal::Answer;
        None
    }

    fn cancel(&mut self, session: &Session, id: String) -> Option<ServerMessage> {
        let Some(attempt) = self.attempts.get(&id) else {
            return None;
        };
        if attempt.host.id != session.peer.id && attempt.guest.id != session.peer.id {
            return Some(ServerMessage::error("UNAUTHORIZED", Some(id)));
        }
        if let Some(attempt) = self.attempts.remove(&id) {
            attempt.cancel(&id, Some(session.peer.id));
        }
        None
    }

    fn cancel_attempts(&mut self, matches: impl Fn(&Attempt) -> bool, sender: Option<u64>) {
        self.attempts.retain(|id, attempt| {
            let cancel = matches(attempt);
            if cancel {
                attempt.cancel(id, sender);
            }
            !cancel
        });
    }

    fn remove_room(&mut self, id: &str) {
        self.rooms.remove(id);
        self.cancel_attempts(|attempt| attempt.room_id == id, None);
    }
}

#[derive(PartialEq)]
enum Signal {
    Offer,
    Answer,
    Candidate,
}
