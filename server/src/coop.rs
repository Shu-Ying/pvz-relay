use std::{
    collections::{BTreeMap, VecDeque},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

pub const VERSION: u8 = 1;
pub const CAPABILITIES: u32 = 1;
pub const HEADER: usize = 40;
pub const MAX_CONTROL: usize = 4096;
pub const MAX_FRAME: usize =
    crate::spectate_wire::MAX_FRAGMENT * crate::spectate_wire::MAX_FRAGMENTS;
// Outside the 20-byte gameplay frame envelope. Old uploaders discard short replies.
pub const PACING_PREFIX: &[u8; 3] = b"CP\x01";
pub(crate) const QUEUE_LIMIT: usize = 64;
const TICKET_LIFETIME: Duration = Duration::from_secs(10);

#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Phase {
    Loading = 1,
    Choosing,
    Draft,
    Intro,
    Playing,
    Settling,
    Transition,
}

impl Phase {
    fn read(value: u8) -> Option<Self> {
        [
            Self::Loading,
            Self::Choosing,
            Self::Draft,
            Self::Intro,
            Self::Playing,
            Self::Settling,
            Self::Transition,
        ]
        .into_iter()
        .find(|phase| *phase as u8 == value)
    }

    fn follows(self, previous: Self) -> bool {
        self == previous
            || matches!(
                (previous, self),
                (Self::Loading, Self::Choosing)
                    | (Self::Choosing, Self::Draft | Self::Intro)
                    | (Self::Draft, Self::Choosing | Self::Intro)
                    | (Self::Intro, Self::Playing)
                    | (Self::Playing, Self::Settling)
                    | (Self::Settling, Self::Transition)
            )
    }
}

#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    PhaseSync = 1,
    PauseSync,
    PartnerStarTableSync,
    InputCmd,
    InputAck,
    DualHudState,
    CursorSync,
    ResyncRequest,
    ResyncSnapshot,
}

impl Kind {
    fn read(value: u8) -> Option<Self> {
        [
            Self::PhaseSync,
            Self::PauseSync,
            Self::PartnerStarTableSync,
            Self::InputCmd,
            Self::InputAck,
            Self::DualHudState,
            Self::CursorSync,
            Self::ResyncRequest,
            Self::ResyncSnapshot,
        ]
        .into_iter()
        .find(|kind| *kind as u8 == value)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Header {
    pub kind: Kind,
    pub phase: Phase,
    pub match_id: u64,
    pub board_epoch: u64,
    pub round_revision: u32,
    pub conn_gen: u64,
    pub cmd_seq: u64,
}

impl Header {
    pub fn read(data: &[u8]) -> Option<Self> {
        if !(HEADER..=MAX_CONTROL).contains(&data.len()) || data[0] != VERSION || data[3] != 0 {
            return None;
        }
        Some(Self {
            kind: Kind::read(data[1])?,
            phase: Phase::read(data[2])?,
            match_id: u64::from_le_bytes(data[4..12].try_into().ok()?),
            board_epoch: u64::from_le_bytes(data[12..20].try_into().ok()?),
            round_revision: u32::from_le_bytes(data[20..24].try_into().ok()?),
            conn_gen: u64::from_le_bytes(data[24..32].try_into().ok()?),
            cmd_seq: u64::from_le_bytes(data[32..40].try_into().ok()?),
        })
    }

    pub fn write(self, payload: &[u8]) -> Vec<u8> {
        let mut data = Vec::with_capacity(HEADER + payload.len());
        data.extend([VERSION, self.kind as u8, self.phase as u8, 0]);
        data.extend(self.match_id.to_le_bytes());
        data.extend(self.board_epoch.to_le_bytes());
        data.extend(self.round_revision.to_le_bytes());
        data.extend(self.conn_gen.to_le_bytes());
        data.extend(self.cmd_seq.to_le_bytes());
        data.extend(payload);
        data
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Channel {
    Control,
    Frame,
}

impl Channel {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "C" => Some(Self::Control),
            "F" => Some(Self::Frame),
            _ => None,
        }
    }
}

// ResyncRequest carries these values on the wire (RelayCoop::Role reserves 0 for Solo).
#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Role {
    P1 = 1,
    P2,
    Spectator,
}

impl Role {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "P1" => Some(Self::P1),
            "P2" => Some(Self::P2),
            "S" => Some(Self::Spectator),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Seat {
    pub primary: Option<u64>,
    pub partner: Option<u64>,
    pub partner_id: Option<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Endpoint {
    seat: usize,
    actor: u64,
    role: Role,
    channel: Channel,
}

struct Ticket {
    endpoint: Endpoint,
    until: Instant,
}

pub struct Frame {
    publisher_generation: u64,
    pub payload: Arc<[u8]>,
}

// Spread a pair's byte allowance across the second. The session's rolling
// window still enforces the hard cap across reconnects, independently of this timer.
#[cfg(feature = "online-server")]
#[derive(Default)]
pub struct FramePacer {
    due: Option<Instant>,
    rate: u64,
}

#[cfg(feature = "online-server")]
impl FramePacer {
    pub fn ready(&self, now: Instant, rate: u64) -> bool {
        rate != self.rate || self.due.is_none_or(|due| now >= due)
    }

    pub fn sent(&mut self, now: Instant, bytes: usize, rate: u64, tick: Duration) {
        let start = self.due.filter(|&due| self.rate == rate && now.saturating_duration_since(due) <= tick)
            .unwrap_or(now);
        self.rate = rate;
        self.due = (rate != 0).then(|| {
            start + Duration::from_nanos((bytes as u64 * 1_000_000_000).div_ceil(rate))
        });
    }
}

struct Connection {
    generation: u64,
    control: VecDeque<Vec<u8>>,
    frame: Option<Frame>,
    last_frame: u32,
}

impl Connection {
    fn discard_partner_input(&mut self) {
        self.control
            .retain(|packet| packet[1] == Kind::PhaseSync as u8);
    }
}

#[derive(Default)]
struct State {
    match_id: u64,
    seats: [Seat; 4],
    next_generation: u64,
    tickets: BTreeMap<String, Ticket>,
    connections: BTreeMap<Endpoint, Connection>,
    phases: [Option<Header>; 4],
    versions: [u64; 4],
    receipts: [VecDeque<(u64, [u8; 9])>; 4],
    partner_offline: [Option<Instant>; 4],
    frame_egress: [VecDeque<(Instant, usize)>; 4],
}

#[derive(Clone, Default)]
pub struct Hub(Arc<Mutex<State>>);

pub struct Session {
    hub: Hub,
    endpoint: Endpoint,
    pub generation: u64,
}

// A stalled reader needs the newest cursor and HUD, but every distinct action in order.
// False means safely absorbed (a retry or a disposable update with no space).
// Never merge the private and spectator HUDs.
pub(crate) fn prepare_control(queue: &mut VecDeque<Vec<u8>>, packet: &[u8]) -> bool {
    let Some(next) = Header::read(packet) else { return true };
    match next.kind {
        Kind::CursorSync | Kind::DualHudState => {
            queue.retain(|old| {
                !Header::read(old).is_some_and(|h| {
                    h.kind == next.kind && h.match_id == next.match_id
                        && h.board_epoch == next.board_epoch && h.conn_gen == next.conn_gen
                        && h.round_revision == next.round_revision && h.phase == next.phase
                        && (h.kind == Kind::CursorSync || h.cmd_seq == next.cmd_seq)
                })
            });
        }
        Kind::InputCmd | Kind::InputAck => {
            if queue.iter().any(|old| old.as_slice() == packet) {
                return false;
            }
        }
        _ => {}
    }
    if queue.len() >= QUEUE_LIMIT {
        // Keep distinct commands and receipts in FIFO order. A cursor must not
        // displace a HUD. Both are periodically refreshed by their publishers.
        let oldest = |kind| {
            queue.iter().position(|old| {
                Header::read(old).is_some_and(|header| header.kind == kind)
            })
        };
        let mut victim = oldest(Kind::CursorSync);
        if victim.is_none() && next.kind != Kind::CursorSync {
            victim = oldest(Kind::DualHudState);
        }
        if let Some(index) = victim {
            queue.remove(index);
        } else if matches!(next.kind, Kind::CursorSync | Kind::DualHudState) {
            return false;
        }
    }
    true
}

impl State {
    fn permits(&self, endpoint: Endpoint) -> bool {
        if self.match_id == 0 {
            return false;
        }
        let Some(seat) = self.seats.get(endpoint.seat) else {
            return false;
        };
        if seat.partner_id.is_none() || seat.primary.is_none() {
            return false;
        }
        match endpoint.role {
            Role::P1 => seat.primary == Some(endpoint.actor),
            Role::P2 => seat.partner == Some(endpoint.actor),
            Role::Spectator => {
                self.seats
                    .iter()
                    .any(|seat| seat.primary == Some(endpoint.actor))
                    && seat.primary != Some(endpoint.actor)
            }
        }
    }

    fn send_control(&mut self, to: Endpoint, packet: &[u8]) -> bool {
        let Some(peer) = self.connections.get_mut(&to) else {
            return false;
        };
        if !prepare_control(&mut peer.control, packet) {
            return true;
        }
        if peer.control.len() >= QUEUE_LIMIT {
            self.connections.remove(&to);
            if to.role == Role::P2 {
                self.partner_offline[to.seat].get_or_insert_with(Instant::now);
            }
            return false;
        }
        peer.control.push_back(packet.to_vec());
        true
    }

    fn primary_control(&self, seat: usize) -> Option<Endpoint> {
        Some(Endpoint {
            seat,
            actor: self.seats[seat].primary?,
            role: Role::P1,
            channel: Channel::Control,
        })
    }
}

impl Hub {
    pub fn update(&self, match_id: u64, seats: [Seat; 4], now: Instant) {
        let mut state = self.0.lock().unwrap();
        let previous = state.seats;
        let new_match = state.match_id != match_id;
        for (index, seat) in seats.iter().enumerate() {
            if seat.partner_id != previous[index].partner_id {
                state.partner_offline[index] = seat.partner_id.map(|_| now);
            } else if new_match && seat.partner_id.is_some() {
                state.partner_offline[index].get_or_insert(now);
            }
        }
        if new_match {
            state.match_id = match_id;
            state.phases.fill(None);
            state.versions.fill(0);
            state.receipts.iter_mut().for_each(VecDeque::clear);
            state.frame_egress.iter_mut().for_each(VecDeque::clear);
            state.tickets.clear();
            state.connections.clear();
        }
        state.seats = seats;
        let old_connections: Vec<_> = state
            .connections
            .keys()
            .copied()
            .filter(|e| !state.permits(*e))
            .collect();
        for endpoint in old_connections {
            state.connections.remove(&endpoint);
            if endpoint.role == Role::P2 && endpoint.channel == Channel::Control {
                state.partner_offline[endpoint.seat].get_or_insert(now);
                if let Some(primary) = state.primary_control(endpoint.seat)
                    && let Some(peer) = state.connections.get_mut(&primary)
                {
                    peer.discard_partner_input();
                }
            }
        }
        let revoked_tickets: Vec<_> = state
            .tickets
            .iter()
            .filter(|(_, t)| now >= t.until || !state.permits(t.endpoint))
            .map(|(token, _)| token.clone())
            .collect();
        for token in revoked_tickets {
            state.tickets.remove(&token);
        }
        for (seat, old) in previous.iter().enumerate() {
            if old.partner != seats[seat].partner || old.primary != seats[seat].primary {
                for (endpoint, connection) in &mut state.connections {
                    if endpoint.seat == seat {
                        connection.discard_partner_input();
                        connection.frame = None;
                    }
                }
            }
        }
    }

    pub fn partner_offline_since(&self, seat: usize) -> Option<Instant> {
        self.0.lock().unwrap().partner_offline[seat - 1]
    }

    pub fn issue(
        &self,
        actor: u64,
        seat: usize,
        role: Role,
        channel: Channel,
        match_id: u64,
        now: Instant,
    ) -> Option<String> {
        let mut state = self.0.lock().unwrap();
        let endpoint = Endpoint {
            seat: seat.checked_sub(1)?,
            actor,
            role,
            channel,
        };
        if match_id != state.match_id
            || !state.permits(endpoint)
            || (role == Role::Spectator && channel == Channel::Frame)
        {
            return None;
        }
        state
            .tickets
            .retain(|_, ticket| now < ticket.until && ticket.endpoint != endpoint);
        let token = format!("{:032x}", rand::random::<u128>());
        state.tickets.insert(
            token.clone(),
            Ticket {
                endpoint,
                until: now + TICKET_LIFETIME,
            },
        );
        Some(token)
    }

    pub fn bind(&self, token: &str, channel: Channel, now: Instant) -> Option<Session> {
        let mut state = self.0.lock().unwrap();
        let ticket = state.tickets.remove(token)?;
        let endpoint = ticket.endpoint;
        if now >= ticket.until || channel != endpoint.channel || !state.permits(endpoint) {
            return None;
        }
        state.next_generation = state.next_generation.checked_add(1)?;
        let generation = state.next_generation;
        let mut control = VecDeque::new();
        if channel == Channel::Control {
            let header = state.phases[endpoint.seat].unwrap_or(Header {
                kind: Kind::PhaseSync,
                phase: Phase::Loading,
                match_id: state.match_id,
                board_epoch: state.match_id,
                round_revision: 0,
                conn_gen: 0,
                cmd_seq: 0,
            });
            control.push_back(header.write(&[]));
        }
        state.connections.insert(
            endpoint,
            Connection {
                generation,
                control,
                frame: None,
                last_frame: 0,
            },
        );
        if channel == Channel::Control && endpoint.role == Role::P2 {
            state.partner_offline[endpoint.seat] = None;
        }
        if endpoint.role == Role::P1 {
            for (recipient, peer) in &mut state.connections {
                if recipient.seat == endpoint.seat
                    && recipient.channel == channel
                    && recipient.role != Role::P1
                {
                    peer.discard_partner_input();
                    peer.frame = None;
                }
            }
        }
        if channel == Channel::Control
            && let Some(primary) = state.primary_control(endpoint.seat)
        {
            let phase = state.phases[endpoint.seat].unwrap_or(Header {
                kind: Kind::PhaseSync,
                phase: Phase::Loading,
                match_id: state.match_id,
                board_epoch: state.match_id,
                round_revision: 0,
                conn_gen: 0,
                cmd_seq: 0,
            });
            if endpoint.role != Role::P1 {
                if endpoint.role == Role::P2
                    && let Some(peer) = state.connections.get_mut(&primary)
                {
                    peer.discard_partner_input();
                }
                state.send_control(
                    primary,
                    &Header {
                        kind: Kind::ResyncRequest,
                        conn_gen: generation,
                        cmd_seq: 0,
                        ..phase
                    }
                    .write(&[endpoint.role as u8]),
                );
            } else {
                let partner = state.seats[endpoint.seat].partner.map(|actor| Endpoint {
                    actor,
                    role: Role::P2,
                    ..primary
                });
                if let Some(partner) = partner
                    && let Some(partner_generation) =
                        state.connections.get(&partner).map(|peer| peer.generation)
                {
                    state.send_control(
                        primary,
                        &Header {
                            kind: Kind::ResyncRequest,
                            conn_gen: partner_generation,
                            cmd_seq: 0,
                            ..phase
                        }
                        .write(&[Role::P2 as u8]),
                    );
                }
            }
        }
        Some(Session {
            hub: self.clone(),
            endpoint,
            generation,
        })
    }
}

impl Session {
    pub fn role(&self) -> Role {
        self.endpoint.role
    }

    /// Zero-based cache index. Hub::issue already converted the room seat.
    pub fn seat(&self) -> usize {
        self.endpoint.seat
    }

    pub fn is_current(&self) -> bool {
        self.hub
            .0
            .lock()
            .unwrap()
            .connections
            .get(&self.endpoint)
            .is_some_and(|peer| peer.generation == self.generation)
    }

    pub fn poll_control(&self) -> Option<Vec<u8>> {
        let mut state = self.hub.0.lock().unwrap();
        let peer = state.connections.get_mut(&self.endpoint)?;
        (peer.generation == self.generation)
            .then(|| peer.control.pop_front())
            .flatten()
    }

    pub fn poll_frame(&self) -> Option<Frame> {
        let mut state = self.hub.0.lock().unwrap();
        let peer = state.connections.get_mut(&self.endpoint)?;
        (peer.generation == self.generation)
            .then(|| peer.frame.take())
            .flatten()
    }

    pub fn frame_current(&self, frame: &Frame) -> bool {
        let state = self.hub.0.lock().unwrap();
        let Some(actor) = state.seats[self.endpoint.seat].primary else {
            return false;
        };
        let source = Endpoint {
            seat: self.endpoint.seat,
            actor,
            role: Role::P1,
            channel: Channel::Frame,
        };
        state
            .connections
            .get(&source)
            .is_some_and(|sender| sender.generation == frame.publisher_generation)
            && state
                .connections
                .get(&self.endpoint)
                .is_some_and(|guest| guest.generation == self.generation)
    }

    #[cfg(feature = "online-server")]
    pub fn try_frame_egress(
        &self,
        bytes: usize,
        now: Instant,
        rate: u64,
        global: impl FnOnce() -> bool,
    ) -> bool {
        if self.endpoint.role != Role::P2 || self.endpoint.channel != Channel::Frame {
            return false;
        }
        let mut state = self.hub.0.lock().unwrap();
        if !state
            .connections
            .get(&self.endpoint)
            .is_some_and(|p| p.generation == self.generation)
        {
            return false;
        }
        if rate == 0 {
            return global();
        }
        let window = &mut state.frame_egress[self.endpoint.seat];
        while window
            .front()
            .is_some_and(|(sent, _)| now.saturating_duration_since(*sent) >= Duration::from_secs(1))
        {
            window.pop_front();
        }
        let used = window.iter().map(|(_, size)| *size as u64).sum::<u64>();
        if (bytes as u64) > rate.saturating_sub(used) || !global() {
            return false;
        }
        window.push_back((now, bytes));
        true
    }

    pub fn send_control(&self, data: &[u8]) -> bool {
        let Some(header) = Header::read(data) else {
            return false;
        };
        let endpoint = self.endpoint;
        let mut state = self.hub.0.lock().unwrap();
        if endpoint.channel != Channel::Control
            || header.conn_gen != self.generation
            || !state
                .connections
                .get(&endpoint)
                .is_some_and(|p| p.generation == self.generation)
        {
            return false;
        }
        let phase = state.phases[endpoint.seat];
        match endpoint.role {
            Role::P1 => {
                if header.match_id != state.match_id || header.board_epoch != state.match_id {
                    return false;
                }
                if header.kind == Kind::PhaseSync {
                    if data.len() != HEADER
                        || phase.is_some_and(|p| {
                            !header.phase.follows(p.phase)
                                || header.round_revision < p.round_revision
                        })
                        || (phase.is_none() && header.phase != Phase::Loading)
                    {
                        return false;
                    }
                    state.phases[endpoint.seat] = Some(header);
                } else if !matches!(
                    header.kind,
                    Kind::PauseSync
                        | Kind::InputAck
                        | Kind::DualHudState
                        | Kind::CursorSync
                        | Kind::ResyncSnapshot
                ) || !phase.is_some_and(|p| {
                    p.phase == header.phase && p.round_revision == header.round_revision
                }) {
                    return false;
                }
                if header.kind == Kind::InputAck {
                    let Ok(payload) = <[u8; 9]>::try_from(&data[HEADER..]) else {
                        return false;
                    };
                    if header.cmd_seq == 0 || payload[0] > 13 {
                        return false;
                    }
                    let version = u64::from_le_bytes(payload[1..].try_into().unwrap());
                    state.versions[endpoint.seat] = state.versions[endpoint.seat].max(version);
                    // A stale-board rejection may reuse a sequence from another epoch.
                    if payload[0] != 1 {
                        let receipts = &mut state.receipts[endpoint.seat];
                        if !receipts
                            .iter()
                            .any(|(sequence, _)| *sequence == header.cmd_seq)
                        {
                            if receipts.len() == 128 {
                                receipts.pop_front();
                            }
                            receipts.push_back((header.cmd_seq, payload));
                        }
                    }
                }
                let stats_snapshot = header.kind == Kind::ResyncSnapshot && data.len() > HEADER + 11;
                if stats_snapshot {
                    let payload = &data[HEADER..];
                    let count = u16::from_le_bytes([payload[9], payload[10]]) as usize;
                    if payload[0] != 1 || !(1..=64).contains(&count) || payload.len() != 11 + count * 10 {
                        return false;
                    }
                } else if matches!(header.kind, Kind::PauseSync | Kind::ResyncSnapshot) {
                    if data.len() != HEADER + 11 {
                        return false;
                    }
                    let version = u64::from_le_bytes(data[HEADER..HEADER + 8].try_into().unwrap());
                    state.versions[endpoint.seat] = state.versions[endpoint.seat].max(version);
                }
                let recipients: Vec<_> = state
                    .connections
                    .keys()
                    .copied()
                    .filter(|receiver| {
                        receiver.channel == Channel::Control
                            && receiver.seat == endpoint.seat
                            && receiver.role != Role::P1
                            && ((!stats_snapshot && header.kind != Kind::InputAck) || receiver.role == Role::P2)
                            && (header.kind != Kind::DualHudState
                                || match header.cmd_seq {
                                    0 => true,
                                    1 => receiver.role == Role::P2,
                                    2 => receiver.role == Role::Spectator,
                                    _ => false,
                                })
                    })
                    .collect();
                for receiver in recipients {
                    state.send_control(receiver, data);
                }
                true
            }
            Role::P2 => {
                if header.cmd_seq == 0
                    || !matches!(
                        header.kind,
                        Kind::PartnerStarTableSync
                            | Kind::InputCmd
                            | Kind::CursorSync
                            | Kind::ResyncRequest
                    )
                {
                    return false;
                }
                if let Some(current) = phase {
                    let stale_board =
                        header.match_id != state.match_id || header.board_epoch != state.match_id;
                    let replay =
                        state.receipts[endpoint.seat]
                            .iter()
                            .find_map(|(sequence, payload)| {
                                (*sequence == header.cmd_seq).then_some(*payload)
                            });
                    if stale_board || replay.is_some() {
                        let mut stale = [0; 9];
                        stale[0] = 1; // StaleBoard
                        stale[1..].copy_from_slice(&state.versions[endpoint.seat].to_le_bytes());
                        let reply = Header {
                            kind: Kind::InputAck,
                            cmd_seq: header.cmd_seq,
                            ..current
                        }
                        .write(if stale_board {
                            &stale
                        } else {
                            replay.as_ref().unwrap()
                        });
                        state.send_control(endpoint, &reply);
                        return true;
                    }
                }
                // The Host rechecks the command against the current Board and game phase.
                if let Some(primary) = state.primary_control(endpoint.seat) {
                    state.send_control(primary, data);
                }
                // If P1 is reconnecting, P2 retries the same sequence on resync.
                true
            }
            Role::Spectator => false,
        }
    }

    pub fn send_frame(&self, data: &[u8]) -> bool {
        // frame prefix: match (u64), boardEpoch (u64), sequence (u32)
        if self.endpoint.channel != Channel::Frame
            || self.endpoint.role != Role::P1
            || !(21..=MAX_FRAME).contains(&data.len())
        {
            return false;
        }
        let mut state = self.hub.0.lock().unwrap();
        if data[..8] != state.match_id.to_le_bytes()
            || data[8..16] != state.match_id.to_le_bytes()
            || !state.phases[self.endpoint.seat].is_some_and(|phase| {
                matches!(
                    phase.phase,
                    Phase::Choosing | Phase::Draft | Phase::Intro | Phase::Playing |
                        Phase::Settling | Phase::Transition
                )
            })
        {
            return false;
        }
        let sequence = u32::from_le_bytes(data[16..20].try_into().unwrap());
        let Some(sender) = state.connections.get_mut(&self.endpoint) else {
            return false;
        };
        if sender.generation != self.generation || sequence <= sender.last_frame {
            return false;
        }
        sender.last_frame = sequence;
        let frame = Arc::<[u8]>::from(data);
        for (target, receiver) in &mut state.connections {
            if target.channel == Channel::Frame
                && target.seat == self.endpoint.seat
                && target.role == Role::P2
            {
                receiver.frame = Some(Frame {
                    publisher_generation: self.generation,
                    payload: Arc::clone(&frame),
                });
            }
        }
        true
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let mut state = self.hub.0.lock().unwrap();
        if state
            .connections
            .get(&self.endpoint)
            .is_some_and(|peer| peer.generation == self.generation)
        {
            state.connections.remove(&self.endpoint);
            if self.endpoint.channel == Channel::Control && self.endpoint.role == Role::P2 {
                state.partner_offline[self.endpoint.seat].get_or_insert_with(Instant::now);
                if let Some(primary) = state.primary_control(self.endpoint.seat)
                    && let Some(peer) = state.connections.get_mut(&primary)
                {
                    peer.discard_partner_input();
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn roster(p2: u64) -> [Seat; 4] {
        [
            Seat {
                primary: Some(1),
                partner: Some(p2),
                partner_id: Some(10),
            },
            Seat::default(),
            Seat::default(),
            Seat::default(),
        ]
    }

    fn connect(
        hub: &Hub,
        actor: u64,
        role: Role,
        lane: Channel,
        match_id: u64,
        now: Instant,
    ) -> Session {
        let token = hub.issue(actor, 1, role, lane, match_id, now).unwrap();
        let lane = hub.bind(&token, lane, now).unwrap();
        assert!(hub.bind(&token, lane.endpoint.channel, now).is_none());
        lane
    }

    fn header(session: &Session, match_id: u64, kind: Kind, seq: u64) -> Header {
        Header {
            kind,
            phase: Phase::Loading,
            match_id,
            board_epoch: match_id,
            round_revision: 1,
            conn_gen: session.generation,
            cmd_seq: seq,
        }
    }

    #[test]
    fn rebinding_revokes_generation_and_retries_receive_cached_result() {
        let hub = Hub::default();
        let now = Instant::now();
        hub.update(7, roster(2), now);
        assert!(
            hub.issue(2, 1, Role::P1, Channel::Control, 7, now)
                .is_none()
        );
        let host = connect(&hub, 1, Role::P1, Channel::Control, 7, now);
        assert!(host.poll_control().is_some());
        assert!(host.send_control(&header(&host, 7, Kind::PhaseSync, 0).write(&[])));
        let guest = connect(&hub, 2, Role::P2, Channel::Control, 7, now);
        assert!(host.poll_control().is_some()); // New partner generation.
        assert!(guest.poll_control().is_some()); // Current phase.
        let cmd = header(&guest, 7, Kind::InputCmd, 41);
        assert!(guest.send_control(&cmd.write(&[0])));
        assert_eq!(Header::read(&host.poll_control().unwrap()), Some(cmd));
        let mut result = vec![0];
        result.extend(3_u64.to_le_bytes());
        assert!(host.send_control(&header(&host, 7, Kind::InputAck, 41).write(&result)));

        let rebound = connect(&hub, 2, Role::P2, Channel::Control, 7, now);
        assert!(!guest.is_current());
        assert!(!guest.send_control(&cmd.write(&[0])));
        assert!(guest.poll_control().is_none());
        assert_eq!(
            Header::read(&host.poll_control().unwrap())
                .unwrap()
                .conn_gen,
            rebound.generation
        );
        assert!(rebound.poll_control().is_some());
        assert!(
            rebound.send_control(
                &Header {
                    conn_gen: rebound.generation,
                    ..cmd
                }
                .write(&[0])
            )
        );
        let reply = rebound.poll_control().unwrap();
        assert_eq!(Header::read(&reply).unwrap().cmd_seq, 41);
        assert_eq!(&reply[HEADER..], result);
        assert!(host.poll_control().is_none());
    }

    #[test]
    fn partner_binding_preserves_the_hosts_unread_phase_handshake() {
        let hub = Hub::default();
        let now = Instant::now();
        hub.update(7, roster(2), now);
        let host = connect(&hub, 1, Role::P1, Channel::Control, 7, now);
        let guest = connect(&hub, 2, Role::P2, Channel::Control, 7, now);
        let hello = host.poll_control().unwrap();
        let phase = Header::read(&hello).unwrap();
        assert_eq!(phase.kind, Kind::PhaseSync);
        assert_eq!(phase.round_revision, 0);
        let resync = host.poll_control().unwrap();
        let notice = Header::read(&resync).unwrap();
        assert_eq!(notice.kind, Kind::ResyncRequest);
        assert_eq!(notice.conn_gen, guest.generation);
        assert_eq!(&resync[HEADER..], &[2]);

        let rebound = connect(&hub, 1, Role::P1, Channel::Control, 7, now);
        rebound.poll_control().unwrap();
        let notice = rebound.poll_control().unwrap();
        assert_eq!(&notice[HEADER..], &[2]);
        assert_eq!(Header::read(&notice).unwrap().conn_gen, guest.generation);
    }

    #[test]
    fn slow_host_keeps_ordered_actions_and_latest_cursor() {
        let hub = Hub::default();
        let now = Instant::now();
        hub.update(7, roster(2), now);
        let host = connect(&hub, 1, Role::P1, Channel::Control, 7, now);
        let guest = connect(&hub, 2, Role::P2, Channel::Control, 7, now);
        host.poll_control().unwrap();
        host.poll_control().unwrap();
        let plant = header(&guest, 7, Kind::InputCmd, 1).write(&[6]);
        let pickup = header(&guest, 7, Kind::InputCmd, 2).write(&[3]);
        assert!(guest.send_control(&plant));
        assert!(guest.send_control(&pickup));
        for seq in 3..200 {
            assert!(guest.send_control(&header(&guest, 7, Kind::CursorSync, seq).write(&[0])));
            assert!(guest.send_control(&plant));
        }
        assert!(host.is_current());
        assert_eq!(host.poll_control().unwrap(), plant);
        assert_eq!(host.poll_control().unwrap(), pickup);
        assert_eq!(Header::read(&host.poll_control().unwrap()).unwrap().cmd_seq, 199);
        assert!(host.poll_control().is_none());
    }

    #[test]
    fn saturated_control_sheds_snapshots_without_removing_host() {
        let hub = Hub::default();
        let now = Instant::now();
        hub.update(7, roster(2), now);
        let host = connect(&hub, 1, Role::P1, Channel::Control, 7, now);
        let guest = connect(&hub, 2, Role::P2, Channel::Control, 7, now);
        host.poll_control().unwrap();
        host.poll_control().unwrap();
        let cursor = header(&guest, 7, Kind::CursorSync, 100).write(&[0]);
        assert!(guest.send_control(&cursor));
        for seq in 1..=QUEUE_LIMIT as u64 {
            assert!(guest.send_control(&header(&guest, 7, Kind::InputCmd, seq).write(&[3])));
        }
        assert!(guest.send_control(&cursor));
        assert!(host.is_current());
        for seq in 1..=QUEUE_LIMIT as u64 {
            assert_eq!(Header::read(&host.poll_control().unwrap()).unwrap().cmd_seq, seq);
        }
        assert!(host.poll_control().is_none());

        let hud = header(&host, 7, Kind::DualHudState, 1).write(&[0]);
        let ack = header(&host, 7, Kind::InputAck, 1).write(&[0; 9]);
        let mut queue = VecDeque::from(vec![ack.clone(); QUEUE_LIMIT]);
        assert!(!prepare_control(&mut queue, &hud));
        queue[0] = hud;
        assert!(!prepare_control(&mut queue, &cursor));
        let next = header(&host, 7, Kind::InputAck, 2).write(&[0; 9]);
        assert!(prepare_control(&mut queue, &next));
        assert_eq!(queue.len(), QUEUE_LIMIT - 1);
        assert!(queue.iter().all(|item| item == &ack));
    }

    #[test]
    fn gameplay_rejection_is_replayed_without_forwarding_the_command_twice() {
        let hub = Hub::default();
        let now = Instant::now();
        hub.update(7, roster(2), now);
        let host = connect(&hub, 1, Role::P1, Channel::Control, 7, now);
        host.poll_control().unwrap();
        assert!(host.send_control(&header(&host, 7, Kind::PhaseSync, 0).write(&[])));
        let guest = connect(&hub, 2, Role::P2, Channel::Control, 7, now);
        host.poll_control().unwrap();
        guest.poll_control().unwrap();

        let cmd = header(&guest, 7, Kind::InputCmd, 41).write(&[8, 1, 0, 0, 0, 0, 255]);
        assert!(guest.send_control(&cmd));
        assert_eq!(host.poll_control().unwrap(), cmd);
        let mut rejected = [0; 9];
        rejected[0] = 12; // CardAlreadyChosen
        rejected[1..].copy_from_slice(&6_u64.to_le_bytes());
        assert!(host.send_control(&header(&host, 7, Kind::InputAck, 41).write(&rejected)));
        assert_eq!(&guest.poll_control().unwrap()[HEADER..], rejected);
        assert!(guest.send_control(&cmd));
        assert_eq!(&guest.poll_control().unwrap()[HEADER..], rejected);
        assert!(host.poll_control().is_none());
    }

    #[test]
    fn personal_stats_snapshot_is_length_checked_and_only_sent_to_the_partner() {
        let hub = Hub::default();
        let now = Instant::now();
        let mut seats = roster(2);
        seats[1].primary = Some(3);
        hub.update(7, seats, now);
        let host = connect(&hub, 1, Role::P1, Channel::Control, 7, now);
        host.poll_control().unwrap();
        assert!(host.send_control(&header(&host, 7, Kind::PhaseSync, 0).write(&[])));
        let guest = connect(&hub, 2, Role::P2, Channel::Control, 7, now);
        let watcher = connect(&hub, 3, Role::Spectator, Channel::Control, 7, now);
        host.poll_control().unwrap();
        host.poll_control().unwrap();
        guest.poll_control().unwrap();
        watcher.poll_control().unwrap();
        let snapshot = header(&host, 7, Kind::ResyncSnapshot, 0);
        let mut stats = vec![1];
        stats.extend(5_u64.to_le_bytes());
        stats.extend(1_u16.to_le_bytes());
        stats.extend([0, 9]);
        stats.extend(42_u64.to_le_bytes());
        assert!(!host.send_control(&snapshot.write(&stats[..stats.len() - 1])));
        assert!(guest.poll_control().is_none());
        assert!(host.send_control(&snapshot.write(&stats)));
        assert_eq!(&guest.poll_control().unwrap()[HEADER..], stats);
        assert!(watcher.poll_control().is_none());
    }

    #[test]
    fn partner_reconnect_deadline_is_not_extended_by_new_stage() {
        let hub = Hub::default();
        let now = Instant::now();
        hub.update(1, roster(2), now);
        assert_eq!(hub.partner_offline_since(1), Some(now));
        let later = now + Duration::from_secs(35);
        hub.update(2, roster(2), later);
        assert_eq!(hub.partner_offline_since(1), Some(now));
        let _partner = connect(&hub, 2, Role::P2, Channel::Control, 2, later);
        assert_eq!(hub.partner_offline_since(1), None);
    }

    #[test]
    fn previous_board_is_rejected_after_stage_change() {
        let hub = Hub::default();
        let now = Instant::now();
        hub.update(7, roster(2), now);
        let old = connect(&hub, 2, Role::P2, Channel::Control, 7, now);
        hub.update(8, roster(2), now);
        assert!(!old.is_current());
        let host = connect(&hub, 1, Role::P1, Channel::Control, 8, now);
        host.poll_control();
        assert!(host.send_control(&header(&host, 8, Kind::PhaseSync, 0).write(&[])));
        let guest = connect(&hub, 2, Role::P2, Channel::Control, 8, now);
        host.poll_control();
        guest.poll_control();
        assert!(
            guest.send_control(
                &Header {
                    board_epoch: 7,
                    ..header(&guest, 8, Kind::InputCmd, 1)
                }
                .write(&[0])
            )
        );
        let reply = guest.poll_control().unwrap();
        assert_eq!(Header::read(&reply).unwrap().board_epoch, 8);
        assert_eq!(reply[HEADER], 1); // StaleBoard
        assert!(host.poll_control().is_none());
    }

    #[cfg(feature = "online-server")]
    #[test]
    fn large_frames_are_spread_across_the_budget_window() {
        let mut pacer = FramePacer::default();
        let start = Instant::now();
        let tick = Duration::from_millis(8);
        let mut sent = 0;
        for i in 0..125 {
            let now = start + tick * i;
            if pacer.ready(now, 500_000) {
                pacer.sent(now, 10_000, 500_000, tick);
                sent += 1;
            }
        }
        assert_eq!(sent, 50);
        assert!(pacer.ready(start + Duration::from_millis(995), 0));
    }

    #[cfg(feature = "online-server")]
    #[test]
    fn pair_rate_survives_frame_rebind() {
        let hub = Hub::default();
        let now = Instant::now();
        hub.update(1, roster(2), now);
        let first = connect(&hub, 2, Role::P2, Channel::Frame, 1, now);
        let rate = 96 * 1024;
        for _ in 0..60 {
            assert!(first.try_frame_egress(MAX_FRAME + 4, now, 0, || true));
        }
        assert!(!first.try_frame_egress(1, now, 0, || false));
        for offset in [0, 16, 32] {
            assert!(first.try_frame_egress(
                32 * 1024,
                now + Duration::from_millis(offset),
                rate,
                || true
            ));
        }
        let next = connect(
            &hub,
            2,
            Role::P2,
            Channel::Frame,
            1,
            now + Duration::from_millis(100),
        );
        assert!(!next.try_frame_egress(1, now + Duration::from_millis(120), rate, || true));
        assert!(next.try_frame_egress(32 * 1024, now + Duration::from_secs(1), rate, || true));
    }
}
