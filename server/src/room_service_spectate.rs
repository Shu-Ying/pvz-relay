use std::collections::VecDeque;
use std::fmt::Write as _;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::spectate_wire::{
    DOWNLOAD, DOWNLOAD_HEADER, Fragment, HEARTBEAT, MAX_DATAGRAM, MAX_FRAGMENT, MAX_FRAGMENTS,
    TOKEN_BYTES, UPLOAD, UPLOAD_FRAGMENT_OFFSET, fragment,
};
use crate::sync_v2::{
    CursorSubV2, MAX_BUNDLE_BYTES, SyncNackV2, is_v2_control_magic, is_v2_frame_magic,
    wire_bytes_from_vec,
};
use crate::sync_v2_cache::{
    CursorDispatch, IngestResult, RoomSyncV2Cache, ViewerSyncCursor, ViewerTier,
};

use super::super::{PARTNER_VIEWER_OFFSET, PLAYER_SEATS, Phase, RoomError, RoomState, VIEWER_SEATS};

const SEATS: usize = VIEWER_SEATS;
const ENDPOINT_TIMEOUT: Duration = Duration::from_secs(2);
const FRAME_LIFETIME: Duration = Duration::from_secs(3);
const INGRESS_BURST: usize = MAX_FRAGMENTS * MAX_DATAGRAM;
const INGRESS_RATE: usize = 400 * 1024;
const EGRESS_RATE: usize = 1280 * 1024;
const EGRESS_BURST: usize = 8 * MAX_DATAGRAM;
const STATS_INTERVAL: Duration = Duration::from_secs(5);
const UDP_RECEIVE_LIMIT: usize = 64;

struct Endpoint {
    control_ip: IpAddr,
    address: Option<(SocketAddr, Instant)>,
}

impl Endpoint {
    fn active(&self, now: Instant) -> bool {
        self.address
            .is_some_and(|(_, seen)| now.duration_since(seen) <= ENDPOINT_TIMEOUT)
    }

    fn send(&self, socket: Option<&UdpSocket>, packet: &[u8]) -> bool {
        socket
            .zip(self.address)
            .is_some_and(|(socket, (address, _))| {
                socket
                    .send_to(packet, address)
                    .is_ok_and(|size| size == packet.len())
            })
    }
}

struct Bandwidth {
    bytes: f64,
    burst: f64,
    last: Instant,
    rate: usize,
}

impl Bandwidth {
    fn new(now: Instant, burst: usize, rate: usize) -> Self {
        Self {
            bytes: burst as f64,
            burst: burst as f64,
            last: now,
            rate,
        }
    }

    fn available(&mut self, bytes: usize, now: Instant) -> bool {
        let earned = now.duration_since(self.last).as_secs_f64() * self.rate as f64;
        self.bytes = (self.bytes + earned).min(self.burst);
        self.last = now;
        self.bytes >= bytes as f64
    }

    fn spend(&mut self, bytes: usize) {
        self.bytes -= bytes as f64;
    }
}

#[derive(Default)]
struct Upload {
    sequence: u32,
    fragments: Vec<Vec<u8>>,
    remaining: usize,
}

impl Upload {
    fn receive(
        &mut self,
        fragment: Fragment<'_>,
        ingress: &mut Bandwidth,
        now: Instant,
    ) -> Option<Vec<Vec<u8>>> {
        if fragment.sequence < self.sequence {
            return None;
        }
        if fragment.sequence > self.sequence {
            self.sequence = fragment.sequence;
            self.fragments.clear();
            self.remaining = 0;

            // Reserve the whole frame so a sender above its budget can still deliver complete frames.
            let bytes = fragment.count * MAX_DATAGRAM;
            if !ingress.available(bytes, now) {
                return None;
            }
            ingress.spend(bytes);
            self.fragments.resize_with(fragment.count, Vec::new);
            self.remaining = fragment.count;
        }
        if self.fragments.len() != fragment.count || !self.fragments[fragment.index].is_empty() {
            return None;
        }
        self.fragments[fragment.index].extend_from_slice(fragment.payload);
        self.remaining -= 1;
        (self.remaining == 0).then(|| std::mem::take(&mut self.fragments))
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Target {
    index: usize,
    member: u64,
}

struct PublishedFrame {
    source: Target,
    connection: u64,
    sequence: u32,
    created: Instant,
    fragments: Vec<Vec<u8>>,
}

impl PublishedFrame {
    fn current(&self, state: &RoomState, target: Option<Target>) -> bool {
        target == Some(self.source)
            && state
                .members
                .get(self.source.index)
                .and_then(Option::as_ref)
                .is_some_and(|member| {
                    member.id == self.source.member && member.connection == Some(self.connection)
                })
    }
}

struct Delivery {
    frame: Arc<PublishedFrame>,
    next_part: usize,
}

struct Participant {
    member: u64,
    connection: u64,
    token: [u8; TOKEN_BYTES],
    endpoint: Endpoint,
    generation: u32,
    target: Option<Target>,
    upload: Upload,
    ingress: Bandwidth,
    sending: Option<Delivery>,
    latest: Option<Arc<PublishedFrame>>,
    v2_cursor: ViewerSyncCursor,
    v2_queue: VecDeque<Arc<PublishedFrame>>,
}

#[derive(Default)]
pub(super) struct SpectateStats {
    pub rx: usize,
    pub tx: usize,
}

struct CoopUdp {
    session: crate::coop::Session,
    address: std::net::SocketAddr,
    seen: Instant,
    upload: Upload,
    ingress: Bandwidth,
    sending: Option<(crate::coop::Frame, usize)>,
}

pub(super) struct SpectateHub {
    socket: Option<UdpSocket>,
    coop: std::collections::BTreeMap<[u8; TOKEN_BYTES], CoopUdp>,
    coop_cursor: usize,
    match_id: u64,
    members: [Option<Participant>; SEATS],
    source_sequences: [u32; SEATS],
    egress: Bandwidth,
    egress_cursor: usize,
    sync_v2: RoomSyncV2Cache,
    stats: SpectateStats,
    stats_since: Option<Instant>,
}

impl SpectateHub {
    pub(super) fn new() -> Self {
        let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0))
            .ok()
            .filter(|socket| socket.set_nonblocking(true).is_ok());
        Self {
            socket,
            coop: std::collections::BTreeMap::new(),
            coop_cursor: 0,
            match_id: 0,
            members: std::array::from_fn(|_| None),
            source_sequences: [0; SEATS],
            egress: Bandwidth::new(Instant::now(), EGRESS_BURST, EGRESS_RATE),
            egress_cursor: 0,
            sync_v2: RoomSyncV2Cache::new(),
            stats: SpectateStats::default(),
            stats_since: None,
        }
    }

    fn synchronize(&mut self, state: &RoomState) {
        let active = if state.teammate_phase() {
            state.match_id
        } else {
            0
        };
        if self.match_id != active {
            self.match_id = active;
            self.members.fill_with(|| None);
            self.source_sequences.fill(0);
            self.sync_v2.reset_all();
        }
        for (index, route) in self.members.iter_mut().enumerate() {
            let valid = route.as_ref().is_some_and(|route| {
                state.viewer_member(index)
                    .is_some_and(|member| {
                        member.id == route.member && member.connection == Some(route.connection)
                    })
            });
            if !valid {
                if let Some(removed) = route.take() {
                    if let Some(old_seat) = removed.v2_cursor.target_seat
                        && let Some(c) = self.sync_v2.seat_mut(usize::from(old_seat))
                    {
                        c.on_subscriber_removed();
                    }
                    if index < PLAYER_SEATS
                        && let Some(c) = self.sync_v2.seat_mut(index)
                    {
                        c.reset_seat();
                    }
                }
            } else if let Some(viewer) = route
                && viewer.target.is_some_and(|target| {
                    state
                        .members
                        .get(target.index)
                        .and_then(Option::as_ref)
                        .is_none_or(|member| member.id != target.member)
                })
            {
                if let Some(old_seat) = viewer.v2_cursor.target_seat.take()
                    && let Some(c) = self.sync_v2.seat_mut(usize::from(old_seat))
                {
                    c.on_subscriber_removed();
                }
                viewer.target = None;
                viewer.sending = None;
                viewer.latest = None;
                viewer.v2_queue.clear();
            }
        }
    }

    pub(super) fn command(
        &mut self,
        state: &mut RoomState,
        connection: u64,
        control_ip: IpAddr,
        parts: &[&str],
        now: Instant,
    ) -> Result<String, RoomError> {
        state.tick(now);
        if state.kicked_connections.contains(&connection) {
            return Err("KICKED");
        }
        let (seat, member_id) = if let Some(seat) = state.connection_seat(connection) {
            let member = state.member_mut(seat);
            member.last_traffic = now;
            (seat, member.id)
        } else if let Some(index) = state.observer_connection(connection) {
            let member = state.observers[index].as_mut().unwrap();
            if state.run.as_ref().is_some_and(|run| !super::super::supports_extensions(&member.extensions, &run.extensions, true)) {
                return Err("EXTENSIONS");
            }
            member.last_traffic = now;
            (PLAYER_SEATS + index + 1, member.id)
        } else if let Some(primary) = state.partner_connection_seat(connection) {
            let partner = state.member_mut(primary).partner.as_deref_mut().unwrap();
            partner.last_traffic = now;
            (PARTNER_VIEWER_OFFSET + primary, partner.id)
        } else {
            return Err("SESSION");
        };
        self.synchronize(state);
        let (version, match_id, target, generation, have_epoch, have_seq, switch_gen) = match *parts {
            ["SPECTATE", v, m, t, g] => (v, m, t, g, 0u16, 0u32, 0u8),
            ["SPECTATE", v, m, t, g, ep, sq, sg] => (
                v,
                m,
                t,
                g,
                ep.parse::<u16>().map_err(|_| "INVALID")?,
                sq.parse::<u32>().map_err(|_| "INVALID")?,
                sg.parse::<u8>().map_err(|_| "INVALID")?,
            ),
            _ => return Err("COMMAND"),
        };
        if version != "4" {
            return Err("VERSION");
        }
        if self.match_id == 0 || match_id.parse::<u64>() != Ok(self.match_id) {
            return Err("MATCH");
        }
        let generation = generation
            .parse::<u32>()
            .ok()
            .filter(|&value| value != 0)
            .ok_or("INVALID")?;
        let requested = target.parse::<usize>().map_err(|_| "SEAT")?;
        if state.phase == Phase::Prep && seat > super::super::PLAYER_SEATS {
            return Err("SEAT");
        }
        let source = super::super::spectate_source(seat - 1, requested)?;
        let target = source.and_then(|index| {
            let member = state.members.get(index)?.as_ref()?;
            Some(Target { index, member: member.id })
        });
        let port = self
            .socket
            .as_ref()
            .and_then(|socket| socket.local_addr().ok())
            .map(|address| address.port())
            .ok_or("SPECTATE_UNAVAILABLE")?;
        if self.members[seat - 1].is_none() {
            let tier = if seat - 1 >= PARTNER_VIEWER_OFFSET {
                ViewerTier::CoopPartner
            } else {
                ViewerTier::Spectator
            };
            self.members[seat - 1] = Some(Participant {
                member: member_id,
                connection,
                token: rand::random(),
                endpoint: Endpoint {
                    control_ip,
                    address: None,
                },
                generation,
                target,
                upload: Upload::default(),
                ingress: Bandwidth::new(now, INGRESS_BURST, INGRESS_RATE),
                sending: None,
                latest: None,
                v2_cursor: ViewerSyncCursor::new(tier),
                v2_queue: VecDeque::new(),
            });
        }
        let prev_v2_seat = self.members[seat - 1].as_ref().unwrap().v2_cursor.target_seat;
        let new_v2_seat = target.map(|t| t.index as u8);
        if prev_v2_seat != new_v2_seat {
            if let Some(old_idx) = prev_v2_seat
                && let Some(c) = self.sync_v2.seat_mut(usize::from(old_idx))
            {
                c.on_subscriber_removed();
            }
            if let Some(new_idx) = new_v2_seat
                && let Some(req) = self.sync_v2.seat_mut(usize::from(new_idx)).and_then(|c| c.on_subscriber_added(now))
            {
                self.send_lan_v2_control(usize::from(new_idx), &req.encode(), now);
            }
        }
        let sub = CursorSubV2 {
            target_seat: new_v2_seat.map_or(0, |idx| idx + 1),
            switch_gen,
            have_epoch,
            have_seq,
            flags: 0,
        };
        let target_cache = new_v2_seat.and_then(|idx| self.sync_v2.seat(usize::from(idx)));
        let member = self.members[seat - 1].as_mut().unwrap();
        if generation < member.generation
            || (generation == member.generation && member.target != target)
        {
            return Err("INVALID");
        }
        if generation != member.generation || target != member.target {
            member.sending = None;
            member.latest = None;
            member.v2_queue.clear();
        }
        member.v2_cursor.apply_cursor_sub(sub, target_cache);
        member.generation = generation;
        member.target = target;
        let token = member.token;
        let demanded = u8::from(self.demanded(seat - 1, now));
        let mut reply = String::from("SPECTATE ");
        for byte in token {
            write!(reply, "{byte:02x}").unwrap();
        }
        writeln!(reply, " {demanded} {port} lan").unwrap();
        Ok(reply)
    }

    fn demanded(&self, index: usize, now: Instant) -> bool {
        self.members[index].as_ref().is_some_and(|source| {
            let target = Target {
                index,
                member: source.member,
            };
            self.members
                .iter()
                .flatten()
                .any(|viewer| viewer.target == Some(target) && viewer.endpoint.active(now))
        })
    }

    pub(super) fn port(&self) -> Option<u16> {
        Some(self.socket.as_ref()?.local_addr().ok()?.port())
    }

    fn receive_coop(&mut self, state: &RoomState, packet: &[u8], address: std::net::SocketAddr, now: Instant) {
        use crate::{coop::{Channel, Role}, spectate_wire::{COOP_HEARTBEAT, COOP_READY}};
        let Some(token) = packet.get(1..UPLOAD_FRAGMENT_OFFSET).and_then(|bytes| <[u8; TOKEN_BYTES]>::try_from(bytes).ok()) else {
            return;
        };
        if packet[0] == COOP_HEARTBEAT && packet.len() == UPLOAD_FRAGMENT_OFFSET {
            let entry = self.coop.entry(token);
            let client = match entry {
                std::collections::btree_map::Entry::Occupied(entry) => entry.into_mut(),
                std::collections::btree_map::Entry::Vacant(entry) => {
                    let Some(session) = state.coop_hub.bind(&crate::game_config::hex(&token), Channel::Frame, now) else { return };
                    if session.role() == Role::Spectator { return; }
                    entry.insert(CoopUdp {
                        session, address, seen: now, upload: Upload::default(),
                        ingress: Bandwidth::new(now, INGRESS_BURST, INGRESS_RATE), sending: None,
                    })
                }
            };
            if client.address == address && client.session.is_current() {
                client.seen = now;
                let mut reply = [COOP_READY; UPLOAD_FRAGMENT_OFFSET];
                reply[1..].copy_from_slice(&token);
                if let Some(socket) = &self.socket {
                    let _ = socket.send_to(&reply, address);
                }
            }
        } else if let Some(client) = self.coop.get_mut(&token)
            && client.address == address && client.session.role() == Role::P1 && client.session.is_current()
            && let Some(fragment) = fragment(packet, UPLOAD_FRAGMENT_OFFSET)
            && let Some(parts) = client.upload.receive(fragment, &mut client.ingress, now)
        {
            client.session.send_frame(&parts.concat());
        }
    }

    fn send_coop_fragments(&mut self) {
        use crate::spectate_wire::{COOP_DOWNLOAD, MAX_FRAGMENT};
        let Some(socket) = &self.socket else { return };
        let count = self.coop.len();
        if count == 0 { return; }
        for (index, (token, client)) in self.coop.iter_mut().enumerate() {
            if index == self.coop_cursor && client.sending.is_none() {
                client.sending = client.session.poll_frame().map(|frame| (frame, 0));
            }
            if client.sending.as_ref().is_some_and(|(frame, _)| !client.session.frame_current(frame)) {
                client.sending = None;
            }
            if let Some((frame, offset)) = &mut client.sending {
                let frame = &frame.payload;
                let length = (frame.len() - *offset).min(MAX_FRAGMENT);
                let mut packet = Vec::with_capacity(UPLOAD_FRAGMENT_OFFSET + 6 + length);
                packet.push(COOP_DOWNLOAD);
                packet.extend(token);
                packet.extend(&frame[16..20]);
                packet.extend([(*offset / MAX_FRAGMENT) as u8, frame.len().div_ceil(MAX_FRAGMENT) as u8]);
                packet.extend(&frame[*offset..*offset + length]);
                *offset += length;
                if socket.send_to(&packet, client.address).is_err() || *offset == frame.len() {
                    client.sending = None;
                }
            }
        }
        self.coop_cursor = (self.coop_cursor + 1) % count;
    }

    pub(super) fn poll(
        &mut self,
        state: &RoomState,
        now: Instant,
    ) -> (bool, Option<SpectateStats>) {
        self.synchronize(state);
        self.coop.retain(|_, client| client.session.is_current() && now.duration_since(client.seen) < Duration::from_secs(5));
        if self.coop_cursor >= self.coop.len() { self.coop_cursor = 0; }
        let mut datagram = [0; MAX_DATAGRAM + 1];
        for _ in 0..UDP_RECEIVE_LIMIT {
            let Some((size, address)) = self
                .socket
                .as_ref()
                .and_then(|socket| socket.recv_from(&mut datagram).ok())
            else {
                break;
            };
            let packet = &datagram[..size];
            if size <= MAX_DATAGRAM && matches!(packet.first(), Some(&crate::spectate_wire::COOP_HEARTBEAT | &crate::spectate_wire::COOP_UPLOAD)) {
                self.receive_coop(state, packet, address, now);
            } else if let Some(index) = self.lan_sender(packet, address, now) {
                self.receive(index, packet, now);
            }
        }
        for _ in 0..8 {
            if !self.send_fragments(state, now) {
                break;
            }
        }
        self.send_coop_fragments();
        let pending = !self.coop.is_empty() || self
            .members
            .iter()
            .flatten()
            .any(|viewer| viewer.sending.is_some() || viewer.latest.is_some() || !viewer.v2_queue.is_empty());
        let active = self
            .members
            .iter()
            .flatten()
            .any(|viewer| viewer.target.is_some() && viewer.endpoint.active(now));
        if !active {
            self.stats_since = None;
            self.stats = SpectateStats::default();
            return (pending, None);
        }
        let since = self.stats_since.get_or_insert(now);
        let report = (now.duration_since(*since) >= STATS_INTERVAL).then(|| {
            *since = now;
            std::mem::take(&mut self.stats)
        });
        (pending, report)
    }

    fn lan_sender(&mut self, packet: &[u8], address: SocketAddr, now: Instant) -> Option<usize> {
        let kind = *packet.first()?;
        let token = packet.get(1..1 + TOKEN_BYTES)?;
        if packet.len() > MAX_DATAGRAM || !matches!(kind, HEARTBEAT | UPLOAD) {
            return None;
        }
        self.members.iter_mut().position(|slot| {
            let Some(member) = slot else {
                return false;
            };
            let endpoint = &mut member.endpoint.address;
            if token != member.token || address.ip() != member.endpoint.control_ip {
                return false;
            }
            if kind == HEARTBEAT && packet.len() == 1 + TOKEN_BYTES {
                if endpoint.is_none_or(|(previous, seen)| {
                    previous == address || now.duration_since(seen) > ENDPOINT_TIMEOUT
                }) {
                    *endpoint = Some((address, now));
                }
                return false;
            }
            endpoint.is_some_and(|(source, seen)| {
                source == address && now.duration_since(seen) <= ENDPOINT_TIMEOUT
            })
        })
    }

    fn receive(&mut self, index: usize, packet: &[u8], now: Instant) {
        if index >= PLAYER_SEATS || packet.first() != Some(&UPLOAD)
            || packet.len() > MAX_DATAGRAM
            || !self.demanded(index, now)
        {
            return;
        }
        let Some(fragment) = fragment(packet, UPLOAD_FRAGMENT_OFFSET) else {
            return;
        };
        let source = self.members[index].as_mut().unwrap();
        if packet[1..1 + TOKEN_BYTES] != source.token {
            return;
        }
        self.stats.rx += packet.len();
        if let Some(frame) = source.upload.receive(fragment, &mut source.ingress, now) {
            if frame.first().is_some_and(|first| is_v2_frame_magic(first)) {
                self.publish_v2(index, frame.concat(), now);
            } else if frame.first().is_some_and(|first| is_v2_control_magic(first)) {
                self.handle_lan_v2_control(index, &frame.concat(), now);
            } else {
                self.publish(index, frame, now);
            }
        }
    }

    fn send_lan_v2_control(&mut self, seat_index: usize, bytes: &[u8], now: Instant) {
        let Some(target) = self.members.get(seat_index).and_then(Option::as_ref) else {
            return;
        };
        if !target.endpoint.active(now) || DOWNLOAD_HEADER + bytes.len() > MAX_DATAGRAM {
            return;
        }
        let mut packet = [0u8; MAX_DATAGRAM];
        packet[0] = DOWNLOAD;
        packet[1] = (seat_index + 1) as u8;
        packet[2..6].copy_from_slice(&target.generation.to_le_bytes());
        packet[6..10].copy_from_slice(&1u32.to_le_bytes());
        packet[10] = 0;
        packet[11] = 1;
        packet[DOWNLOAD_HEADER..DOWNLOAD_HEADER + bytes.len()].copy_from_slice(bytes);
        let _ = target
            .endpoint
            .send(self.socket.as_ref(), &packet[..DOWNLOAD_HEADER + bytes.len()]);
    }

    fn handle_lan_v2_control(&mut self, viewer_index: usize, bytes: &[u8], now: Instant) {
        if let Ok(nack) = SyncNackV2::decode(bytes) {
            if let Some(cache) = self.sync_v2.seat(usize::from(nack.seat_index))
                && let Some(viewer) = self.members[viewer_index].as_mut()
            {
                viewer.v2_cursor.apply_nack(nack, cache);
                self.enqueue_lan_v2_for_viewer(viewer_index, now);
            }
        } else if let Ok(sub) = CursorSubV2::decode(bytes) {
            let new_seat = (sub.target_seat >= 1).then_some(sub.target_seat - 1);
            let cache = new_seat.and_then(|s| self.sync_v2.seat(usize::from(s)));
            if let Some(viewer) = self.members[viewer_index].as_mut() {
                viewer.v2_cursor.apply_cursor_sub(sub, cache);
                viewer.v2_queue.clear();
            }
            self.enqueue_lan_v2_for_viewer(viewer_index, now);
        }
    }

    fn enqueue_lan_v2_for_viewer(&mut self, viewer_index: usize, now: Instant) {
        let Some((target, source_conn, target_idx)) = self.members[viewer_index].as_ref().and_then(|v| {
            let t = v.target?;
            let src = self.members.get(t.index)?.as_ref()?;
            Some((t, src.connection, t.index))
        }) else {
            return;
        };
        let Some(cache) = self.sync_v2.seat(target_idx) else {
            return;
        };
        let dispatch = {
            let viewer = self.members[viewer_index].as_mut().unwrap();
            if !viewer.endpoint.active(now) {
                return;
            }
            // LAN UDP sends individual frames (use_bundles = false) via existing fragmentation.
            viewer.v2_cursor.next_dispatch(cache, false, MAX_BUNDLE_BYTES, |_| true)
        };
        if let CursorDispatch::Send { packets, .. } = dispatch {
            for pkt in packets {
                self.source_sequences[target_idx] = self.source_sequences[target_idx].saturating_add(1);
                let seq = self.source_sequences[target_idx];
                let fragments: Vec<Vec<u8>> = pkt.chunks(MAX_FRAGMENT).map(|c| c.to_vec()).collect();
                let published = Arc::new(PublishedFrame {
                    source: target,
                    connection: source_conn,
                    sequence: seq,
                    created: now,
                    fragments,
                });
                if let Some(viewer) = self.members[viewer_index].as_mut() {
                    if viewer.v2_queue.len() < 64 {
                        viewer.v2_queue.push_back(published);
                    }
                }
            }
        }
    }

    fn publish_v2(&mut self, index: usize, payload: Vec<u8>, now: Instant) {
        let Some(cache) = self.sync_v2.seat_mut(index) else {
            return;
        };
        match cache.ingest(wire_bytes_from_vec(payload), now) {
            IngestResult::AcceptedIFrame | IngestResult::AcceptedPFrame => {
                for viewer_idx in 0..SEATS {
                    if self.members[viewer_idx]
                        .as_ref()
                        .is_some_and(|v| v.v2_cursor.target_seat == Some(index as u8))
                    {
                        self.enqueue_lan_v2_for_viewer(viewer_idx, now);
                    }
                }
            }
            IngestResult::BrokenChain { req_iframe: Some(req) } => {
                self.send_lan_v2_control(index, &req.encode(), now);
            }
            IngestResult::BrokenChain { req_iframe: None } | IngestResult::RejectedInvalid => {}
        }
    }

    fn publish(&mut self, index: usize, fragments: Vec<Vec<u8>>, now: Instant) {
        let source = self.members[index].as_ref().unwrap();
        let target = Target {
            index,
            member: source.member,
        };
        self.source_sequences[index] = self.source_sequences[index].saturating_add(1);
        let frame = Arc::new(PublishedFrame {
            source: target,
            connection: source.connection,
            sequence: self.source_sequences[index],
            created: now,
            fragments,
        });
        for viewer in self.members.iter_mut().flatten() {
            if viewer.target == Some(target) && viewer.endpoint.active(now) {
                if viewer.sending.is_none() && viewer.latest.is_none() {
                    viewer.sending = Some(Delivery {
                        frame: frame.clone(),
                        next_part: 0,
                    });
                } else {
                    viewer.latest = Some(frame.clone());
                }
            }
        }
    }

    fn send_fragments(&mut self, state: &RoomState, now: Instant) -> bool {
        let mut progressed = false;
        let first_viewer = self.egress_cursor;
        for offset in 0..SEATS {
            let viewer_index = (first_viewer + offset) % SEATS;
            let Some(viewer) = self.members[viewer_index].as_mut() else {
                continue;
            };
            if !viewer.endpoint.active(now) {
                viewer.sending = None;
                viewer.latest = None;
                continue;
            }
            if viewer.sending.as_ref().is_some_and(|sending| {
                !sending.frame.current(state, viewer.target)
                    || now.duration_since(sending.frame.created) > FRAME_LIFETIME
            }) {
                viewer.sending = None;
            }
            // Complete an in-flight snapshot while retaining causal V2 queue or newest legacy snapshot.
            if viewer.sending.is_none() {
                if let Some(next_v2) = viewer.v2_queue.pop_front().filter(|frame| {
                    frame.current(state, viewer.target)
                        && now.duration_since(frame.created) <= FRAME_LIFETIME
                }) {
                    viewer.sending = Some(Delivery {
                        frame: next_v2,
                        next_part: 0,
                    });
                } else {
                    viewer.sending = viewer
                        .latest
                        .take()
                        .filter(|frame| {
                            frame.current(state, viewer.target)
                                && now.duration_since(frame.created) <= FRAME_LIFETIME
                        })
                        .map(|frame| Delivery {
                            frame,
                            next_part: 0,
                        });
                }
            }
            let Some(sending) = viewer.sending.as_mut() else {
                continue;
            };
            let frame = &sending.frame;
            let payload = &frame.fragments[sending.next_part];
            let length = DOWNLOAD_HEADER + payload.len();
            if !self.egress.available(length, now) {
                continue;
            }
            let mut packet = [0; MAX_DATAGRAM];
            packet[0] = DOWNLOAD;
            packet[1] = (frame.source.index + 1) as u8;
            packet[2..6].copy_from_slice(&viewer.generation.to_le_bytes());
            packet[6..10].copy_from_slice(&frame.sequence.to_le_bytes());
            packet[10] = sending.next_part as u8;
            packet[11] = frame.fragments.len() as u8;
            packet[DOWNLOAD_HEADER..length].copy_from_slice(payload);
            let sent = viewer
                .endpoint
                .send(self.socket.as_ref(), &packet[..length]);
            self.egress.spend(length);
            progressed = true;
            if sent {
                self.stats.tx += length;
            }
            self.egress_cursor = (viewer_index + 1) % SEATS;
            sending.next_part += 1;
            if !sent || sending.next_part == frame.fragments.len() {
                viewer.sending = None;
            }
        }
        progressed
    }
}

#[test]
fn prep_primary_watch_requests_uploads() {
    let (mut state, now) = super::super::tests::two_coop_lawns();
    state.settings.game_mode = crate::room_service::GameMode::Score;
    state.phase = Phase::Prep;
    let mut hub = SpectateHub::new();
    let ip = IpAddr::V4(Ipv4Addr::LOCALHOST);
    let socket = UdpSocket::bind((ip, 0)).unwrap();
    hub.command(&mut state, 3, ip, &["SPECTATE", "4", "1", "0", "1"], now).unwrap();
    hub.command(&mut state, 1, ip, &["SPECTATE", "4", "1", "3", "1"], now).unwrap();
    let mut heartbeat = vec![HEARTBEAT];
    heartbeat.extend(hub.members[0].as_ref().unwrap().token);
    hub.lan_sender(&heartbeat, socket.local_addr().unwrap(), now);
    assert!(hub.demanded(2, now));
}

#[test]
fn partner_udp_watch_uses_other_primary_and_cancels_on_own_seat() {
    let (mut state, now) = super::super::tests::two_coop_lawns();
    let mut hub = SpectateHub::new();
    let ip = IpAddr::V4(Ipv4Addr::LOCALHOST);
    let socket = UdpSocket::bind((ip, 0)).unwrap();
    socket.set_read_timeout(Some(Duration::from_secs(1))).unwrap();
    hub.command(&mut state, 3, ip, &["SPECTATE", "4", "1", "0", "1"], now).unwrap();
    hub.command(&mut state, 2, ip, &["SPECTATE", "4", "1", "9", "1"], now).unwrap();
    let mut heartbeat = vec![HEARTBEAT];
    heartbeat.extend(hub.members[PARTNER_VIEWER_OFFSET].as_ref().unwrap().token);
    hub.lan_sender(&heartbeat, socket.local_addr().unwrap(), now);
    assert!(hub.demanded(2, now));
    assert!(!hub.demanded(0, now));
    hub.publish(2, vec![b"other lawn".to_vec()], now);
    assert!(hub.send_fragments(&state, now));
    let mut packet = [0; MAX_DATAGRAM];
    let received = socket.recv(&mut packet).unwrap();
    assert_eq!(packet[..2], [DOWNLOAD, 3]);
    assert_eq!(&packet[DOWNLOAD_HEADER..received], b"other lawn");
    hub.command(&mut state, 2, ip, &["SPECTATE", "4", "1", "1", "2"], now).unwrap();
    assert!(!hub.demanded(2, now));
    assert!(hub.members[PARTNER_VIEWER_OFFSET].as_ref().unwrap().target.is_none());
}
