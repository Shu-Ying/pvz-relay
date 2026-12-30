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
    CursorDispatch, IngestResult, RoomSyncV2Cache, SubToken, ViewerSyncCursor, ViewerTier,
    is_retrograde_switch_gen,
};

#[cfg(test)]
use super::super::Phase;
use super::super::{PARTNER_VIEWER_OFFSET, PLAYER_SEATS, RoomError, RoomState, VIEWER_SEATS};

const SEATS: usize = VIEWER_SEATS;
const LAN_V2_QUEUE_CAP: usize = 64;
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
    v2_sub: Option<(u8, SubToken)>,
    last_switch_gen: u8,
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
    cursor: ViewerSyncCursor,
    v2_sub: Option<(usize, SubToken)>,
    pending: VecDeque<crate::sync_v2::WireBytes>,
    download_seq: u32,
    sending: Option<(CoopDownload, usize)>,
}

enum CoopDownload {
    Legacy(crate::coop::Frame),
    Sync(crate::sync_v2::WireBytes),
}

impl CoopUdp {
    fn next_download(&mut self, cache: &RoomSyncV2Cache) -> Option<CoopDownload> {
        if let Some(frame) = self.session.poll_frame() {
            return Some(CoopDownload::Legacy(frame));
        }
        // Pull at most one bounded GOP, only when the previous group has drained.
        let seat = self.session.seat();
        if self.pending.is_empty() && self.cursor.target_seat == Some(seat as u8)
            && let CursorDispatch::Send { packets, .. } = self.cursor.next_dispatch(
                cache.seat(seat)?, false, MAX_BUNDLE_BYTES, |_| true)
        {
            self.pending.extend(packets);
        }
        self.pending.pop_front().map(CoopDownload::Sync)
    }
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

    fn synchronize(&mut self, state: &RoomState, now: Instant) {
        let active = if state.spectate_phase() {
            state.match_id
        } else {
            0
        };
        if self.match_id != active {
            self.match_id = active;
            for idx in 0..self.members.len() {
                if let Some(mut removed) = self.members[idx].take()
                    && let Some((old_seat, token)) = removed.v2_sub.take()
                    && let Some(c) = self.sync_v2.seat_mut(usize::from(old_seat))
                {
                    c.unsubscribe(token, now);
                }
            }
            self.source_sequences.fill(0);
            self.sync_v2.reset_publish_state_all();
            for peer in self.coop.values_mut() {
                if !peer.session.is_current() {
                    if let Some((old_seat, token)) = peer.v2_sub.take()
                        && let Some(c) = self.sync_v2.seat_mut(old_seat)
                    {
                        c.unsubscribe(token, now);
                    }
                    continue;
                }
                if peer.session.role() == crate::coop::Role::P2 {
                    let seat = peer.session.seat();
                    if peer.v2_sub.is_none()
                        && let Some(c) = self.sync_v2.seat_mut(seat)
                    {
                        let (token, _) = c.subscribe(now);
                        peer.v2_sub = Some((seat, token));
                    }
                    peer.cursor.apply_cursor_sub(
                        CursorSubV2 {
                            target_seat: (seat + 1) as u8,
                            switch_gen: peer.cursor.switch_gen.wrapping_add(1).max(1),
                            have_epoch: 0,
                            have_seq: 0,
                            flags: 0,
                        },
                        None,
                    );
                    peer.pending.clear();
                    peer.sending = None;
                }
            }
        }
        for (index, route) in self.members.iter_mut().enumerate() {
            let valid = route.as_ref().is_some_and(|route| {
                state.viewer_member(index)
                    .is_some_and(|member| {
                        member.id == route.member && member.connection == Some(route.connection)
                    })
            });
            if !valid {
                if let Some(mut removed) = route.take() {
                    if let Some((old_seat, token)) = removed.v2_sub.take()
                        && let Some(c) = self.sync_v2.seat_mut(usize::from(old_seat))
                    {
                        c.unsubscribe(token, now);
                    }
                    if index < PLAYER_SEATS
                        && let Some(c) = self.sync_v2.seat_mut(index)
                    {
                        c.clear_publish_state();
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
                if let Some((old_seat, token)) = viewer.v2_sub.take()
                    && let Some(c) = self.sync_v2.seat_mut(usize::from(old_seat))
                {
                    c.unsubscribe(token, now);
                }
                viewer.v2_cursor.target_seat = None;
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
        if let Some(reason) = state.revocation_reason(connection) {
            return Err(reason);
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
        self.synchronize(state, now);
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
        if let Some(existing) = self.members[seat - 1].as_ref() {
            if generation < existing.generation
                || (generation == existing.generation && existing.target != target)
            {
                return Err("INVALID");
            }
        }
        let existed = self.members[seat - 1].is_some();
        if !existed {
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
                v2_sub: None,
                last_switch_gen: 0,
                v2_queue: VecDeque::new(),
            });
        }
        let (prev_gen, prev_target, prev_switch_gen) = {
            let m = self.members[seat - 1].as_ref().unwrap();
            (m.generation, m.target, m.last_switch_gen)
        };
        // Idempotent 350 ms keepalive for the exact same generation and target without
        // explicit resync fields must ONLY refresh the lease — never reset the v2 cursor
        // or replay the whole GOP.
        let is_keepalive = existed
            && generation == prev_gen
            && target == prev_target
            && switch_gen == 0
            && have_epoch == 0
            && have_seq == 0;
        let stale_switch =
            switch_gen != 0 && is_retrograde_switch_gen(prev_switch_gen, switch_gen);
        if !is_keepalive && !stale_switch {
            let new_v2_seat = target.map(|t| t.index as u8);
            self.rebind_viewer_v2_sub(seat - 1, new_v2_seat, now);
            let sub = CursorSubV2 {
                target_seat: new_v2_seat.map_or(0, |idx| idx + 1),
                switch_gen,
                have_epoch,
                have_seq,
                flags: 0,
            };
            let target_cache = new_v2_seat.and_then(|idx| self.sync_v2.seat(usize::from(idx)));
            let member = self.members[seat - 1].as_mut().unwrap();
            if generation != member.generation || target != member.target {
                member.sending = None;
                member.latest = None;
                member.v2_queue.clear();
            }
            member.v2_cursor.apply_cursor_sub(sub, target_cache);
            if switch_gen != 0 {
                member.last_switch_gen = switch_gen;
            }
            member.generation = generation;
            member.target = target;
            self.enqueue_lan_v2_for_viewer(seat - 1, now);
        }
        let token = self.members[seat - 1].as_ref().unwrap().token;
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
            let mut wake_req: Option<(usize, crate::sync_v2::ReqIframeV2)> = None;
            let entry = self.coop.entry(token);
            let client = match entry {
                std::collections::btree_map::Entry::Occupied(entry) => {
                    let client = entry.into_mut();
                    if client.address == address
                        && client.session.is_current()
                        && client.session.role() == Role::P2
                        && client.v2_sub.is_none()
                    {
                        let seat = client.session.seat();
                        if let Some(cache) = self.sync_v2.seat_mut(seat) {
                            let (sub_token, req) = cache.subscribe(now);
                            client.v2_sub = Some((seat, sub_token));
                            if let Some(req) = req {
                                wake_req = Some((seat, req));
                            }
                        }
                        if client.cursor.target_seat != Some(seat as u8) {
                            client.cursor.apply_cursor_sub(
                                CursorSubV2 {
                                    target_seat: (seat + 1) as u8,
                                    switch_gen: client.cursor.switch_gen.wrapping_add(1).max(1),
                                    have_epoch: 0,
                                    have_seq: 0,
                                    flags: 0,
                                },
                                None,
                            );
                        }
                    }
                    client
                }
                std::collections::btree_map::Entry::Vacant(entry) => {
                    let Some(session) = state.coop_hub.bind(&crate::game_config::hex(&token), Channel::Frame, now) else { return };
                    if session.role() == Role::Spectator { return; }
                    let mut cursor = ViewerSyncCursor::new(ViewerTier::CoopPartner);
                    let mut v2_sub = None;
                    if session.role() == Role::P2 {
                        let seat = session.seat();
                        if let Some(cache) = self.sync_v2.seat_mut(seat) {
                            let (sub_token, req) = cache.subscribe(now);
                            v2_sub = Some((seat, sub_token));
                            if let Some(req) = req {
                                wake_req = Some((seat, req));
                            }
                        }
                        cursor.apply_cursor_sub(CursorSubV2 {
                            target_seat: (seat + 1) as u8, switch_gen: 1,
                            have_epoch: 0, have_seq: 0, flags: 0,
                        }, None);
                    }
                    entry.insert(CoopUdp {
                        cursor, v2_sub, pending: VecDeque::new(), download_seq: 0,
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
            if let Some((seat, req)) = wake_req {
                self.send_lan_v2_control(seat, &req.encode(), now);
            }
        } else if let Some(client) = self.coop.get_mut(&token)
            && packet[0] == crate::spectate_wire::COOP_UPLOAD && client.address == address && client.session.is_current()
            && let Some(fragment) = fragment(packet, UPLOAD_FRAGMENT_OFFSET)
            && let Some(parts) = client.upload.receive(fragment, &mut client.ingress, now)
        {
            let bytes = parts.concat();
            let seat = client.session.seat();
            if is_v2_frame_magic(&bytes) {
                if client.session.role() == Role::P1 {
                    self.publish_v2(seat, bytes, now);
                }
            } else if is_v2_control_magic(&bytes) {
                if client.session.role() != Role::P2 { return; }
                let Some(cache) = self.sync_v2.seat(seat) else { return };
                if let Ok(nack) = SyncNackV2::decode(&bytes) {
                    if usize::from(nack.seat_index) != seat { return; }
                    client.cursor.apply_nack(nack, cache);
                } else if let Ok(sub) = CursorSubV2::decode(&bytes) {
                    if sub.target_seat != 0 && usize::from(sub.target_seat) != seat + 1 { return; }
                    client.cursor.apply_cursor_sub(sub, Some(cache));
                } else if let Ok(req) = crate::sync_v2::ReqIframeV2::decode(&bytes) {
                    if usize::from(req.seat_index) == seat {
                        self.send_lan_v2_control(seat, &bytes, now);
                    }
                    return;
                } else { return; }
                client.pending.clear();
                client.sending = None;
            } else {
                client.session.send_frame(&bytes);
            }
        }
    }

    fn send_coop_fragments(&mut self) {
        use crate::spectate_wire::{COOP_DOWNLOAD, MAX_FRAGMENT};
        let Some(socket) = &self.socket else { return };
        let count = self.coop.len();
        if count == 0 { return; }
        for (index, (token, client)) in self.coop.iter_mut().enumerate() {
            if !client.session.is_current() { continue; }
            if index == self.coop_cursor && client.sending.is_none()
                && let Some(frame) = client.next_download(&self.sync_v2)
            {
                client.download_seq = client.download_seq.wrapping_add(1).max(1);
                client.sending = Some((frame, 0));
            }
            if matches!(&client.sending, Some((CoopDownload::Legacy(frame), _)) if !client.session.frame_current(frame)) {
                client.sending = None;
            }
            if let Some((frame, offset)) = &mut client.sending {
                let frame: &[u8] = match frame {
                    CoopDownload::Legacy(v) => &v.payload,
                    CoopDownload::Sync(v) => v,
                };
                let length = (frame.len() - *offset).min(MAX_FRAGMENT);
                let mut packet = Vec::with_capacity(UPLOAD_FRAGMENT_OFFSET + 6 + length);
                packet.push(COOP_DOWNLOAD);
                packet.extend(token);
                packet.extend(client.download_seq.to_le_bytes());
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
        self.synchronize(state, now);
        let expired_coop: Vec<[u8; TOKEN_BYTES]> = self
            .coop
            .iter()
            .filter(|(_, client)| {
                !client.session.is_current()
                    || now.duration_since(client.seen) >= Duration::from_secs(5)
            })
            .map(|(&key, _)| key)
            .collect();
        for key in expired_coop {
            if let Some(mut removed) = self.coop.remove(&key) {
                if let Some((seat, sub_token)) = removed.v2_sub.take()
                    && let Some(cache) = self.sync_v2.seat_mut(seat)
                {
                    cache.unsubscribe(sub_token, now);
                }
                if removed.session.role() == crate::coop::Role::P1 {
                    let seat = removed.session.seat();
                    if let Some(cache) = self.sync_v2.seat_mut(seat) {
                        cache.clear_publish_state();
                    }
                }
            }
        }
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
        // Refill viewers that drained queue space while catching up a GOP.
        for viewer_idx in 0..SEATS {
            let needs_refill = self.members[viewer_idx].as_ref().is_some_and(|v| {
                v.v2_queue.len() < LAN_V2_QUEUE_CAP
                    && !v.v2_cursor.needs_resync
                    && v.v2_cursor
                        .target_seat
                        .and_then(|s| self.sync_v2.seat(usize::from(s)))
                        .is_some_and(|c| v.v2_cursor.has_pending_frames(c))
            });
            if needs_refill {
                self.enqueue_lan_v2_for_viewer(viewer_idx, now);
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
        let mut newly_activated_viewer = None;
        let sender = self.members.iter_mut().enumerate().position(|(idx, slot)| {
            let Some(member) = slot else {
                return false;
            };
            let endpoint = &mut member.endpoint.address;
            if token != member.token || address.ip() != member.endpoint.control_ip {
                return false;
            }
            if kind == HEARTBEAT && packet.len() == 1 + TOKEN_BYTES {
                let was_active = endpoint
                    .is_some_and(|(_, seen)| now.duration_since(seen) <= ENDPOINT_TIMEOUT);
                if endpoint.is_none_or(|(previous, seen)| {
                    previous == address || now.duration_since(seen) > ENDPOINT_TIMEOUT
                }) {
                    *endpoint = Some((address, now));
                    if !was_active {
                        newly_activated_viewer = Some(idx);
                    }
                }
                return false;
            }
            endpoint.is_some_and(|(source, seen)| {
                source == address && now.duration_since(seen) <= ENDPOINT_TIMEOUT
            })
        });
        if let Some(idx) = newly_activated_viewer {
            self.enqueue_lan_v2_for_viewer(idx, now);
        }
        sender
    }

    fn receive(&mut self, index: usize, packet: &[u8], now: Instant) {
        if packet.first() != Some(&UPLOAD) || packet.len() > MAX_DATAGRAM {
            return;
        }
        let Some(fragment) = fragment(packet, UPLOAD_FRAGMENT_OFFSET) else {
            return;
        };
        let Some(source) = self.members.get_mut(index).and_then(Option::as_mut) else {
            return;
        };
        if packet[1..1 + TOKEN_BYTES] != source.token {
            return;
        }
        self.stats.rx += packet.len();
        if let Some(frame) = source.upload.receive(fragment, &mut source.ingress, now) {
            // Route v2 control frames (RN / RC / RI) BEFORE publisher eligibility checks so
            // pure observers and unsubscribed players can reliably NACK / resync from cache.
            if frame.first().is_some_and(|first| is_v2_control_magic(first)) {
                self.handle_lan_v2_control(index, &frame.concat(), now);
                return;
            }
            if index >= PLAYER_SEATS || !self.demanded(index, now) {
                return;
            }
            if frame.first().is_some_and(|first| is_v2_frame_magic(first)) {
                self.publish_v2(index, frame.concat(), now);
            } else {
                self.publish(index, frame, now);
            }
        }
    }

    fn send_lan_v2_control(&mut self, seat_index: usize, bytes: &[u8], now: Instant) {
        if let Some(host) = self.coop.values_mut().find(|peer|
            peer.session.role() == crate::coop::Role::P1 && peer.session.seat() == seat_index && peer.session.is_current())
        {
            // RI must reach the active publisher even without a spectator socket.
            host.pending.clear();
            host.pending.push_back(wire_bytes_from_vec(bytes.to_vec()));
        }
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

    fn rebind_viewer_v2_sub(&mut self, viewer_index: usize, new_v2_seat: Option<u8>, now: Instant) {
        let held_seat = self.members[viewer_index]
            .as_ref()
            .and_then(|m| m.v2_sub.map(|(idx, _)| idx));
        if held_seat == new_v2_seat {
            return;
        }
        if let Some((old_idx, token)) = self.members[viewer_index]
            .as_mut()
            .and_then(|m| m.v2_sub.take())
            && let Some(c) = self.sync_v2.seat_mut(usize::from(old_idx))
        {
            c.unsubscribe(token, now);
        }
        if let Some(new_idx) = new_v2_seat
            && let Some(c) = self.sync_v2.seat_mut(usize::from(new_idx))
        {
            let (token, req) = c.subscribe(now);
            if let Some(m) = self.members[viewer_index].as_mut() {
                m.v2_sub = Some((new_idx, token));
            }
            if let Some(req) = req {
                self.send_lan_v2_control(usize::from(new_idx), &req.encode(), now);
            }
        }
    }

    fn handle_lan_v2_control(&mut self, viewer_index: usize, bytes: &[u8], now: Instant) {
        if let Ok(nack) = SyncNackV2::decode(bytes) {
            let matches_target = self.members[viewer_index]
                .as_ref()
                .is_some_and(|v| v.v2_cursor.target_seat == Some(nack.seat_index));
            if matches_target
                && let Some(cache) = self.sync_v2.seat(usize::from(nack.seat_index))
                && let Some(viewer) = self.members[viewer_index].as_mut()
            {
                viewer.v2_cursor.apply_nack(nack, cache);
                viewer.v2_queue.clear();
                self.enqueue_lan_v2_for_viewer(viewer_index, now);
            }
        } else if let Ok(sub) = CursorSubV2::decode(bytes) {
            let Ok(mapped) = super::super::spectate_source(viewer_index, usize::from(sub.target_seat)) else {
                return;
            };
            let prev_switch_gen = self.members[viewer_index]
                .as_ref()
                .map_or(0, |v| v.last_switch_gen);
            if sub.switch_gen != 0 && is_retrograde_switch_gen(prev_switch_gen, sub.switch_gen) {
                return;
            }
            let normalized = CursorSubV2 {
                target_seat: mapped.map_or(0, |idx| (idx + 1) as u8),
                ..sub
            };
            let cache = mapped.and_then(|s| self.sync_v2.seat(s));
            let mut applied = false;
            if let Some(viewer) = self.members[viewer_index].as_mut() {
                if !viewer.v2_cursor.try_apply_cursor_sub(normalized, cache) {
                    return;
                }
                if sub.switch_gen != 0 {
                    viewer.last_switch_gen = sub.switch_gen;
                }
                viewer.v2_queue.clear();
                applied = true;
            }
            if applied {
                self.rebind_viewer_v2_sub(viewer_index, mapped.map(|idx| idx as u8), now);
                self.enqueue_lan_v2_for_viewer(viewer_index, now);
            }
        }
    }

    fn enqueue_lan_v2_for_viewer(&mut self, viewer_index: usize, now: Instant) {
        let Some((target, source_conn, target_idx)) = self.members[viewer_index].as_ref().and_then(|v| {
            let target_idx = usize::from(v.v2_cursor.target_seat?);
            let src = self.members.get(target_idx)?.as_ref()?;
            let t = Target {
                index: target_idx,
                member: src.member,
            };
            Some((t, src.connection, target_idx))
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
            let avail = LAN_V2_QUEUE_CAP.saturating_sub(viewer.v2_queue.len());
            if avail == 0 {
                if viewer.v2_cursor.has_pending_frames(cache) {
                    viewer.v2_cursor.needs_resync = true;
                }
                return;
            }
            // LAN UDP sends individual frames up to the remaining queue capacity;
            // cursor ONLY advances for frames actually enqueued.
            viewer.v2_cursor.next_dispatch_frames(cache, avail)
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
                    viewer.v2_queue.push_back(published);
                }
            }
        }
    }

    fn publish_v2(&mut self, index: usize, payload: Vec<u8>, now: Instant) {
        let Some(cache) = self.sync_v2.seat_mut(index) else {
            return;
        };
        match cache.ingest_if_demanded(wire_bytes_from_vec(payload), now) {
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
            IngestResult::BrokenChain { req_iframe: None }
            | IngestResult::RejectedInvalid
            | IngestResult::RejectedNoDemand => {}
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

#[test]
fn lan_coop_intro_fragmented_anchor_and_nack_share_cache() {
    use crate::coop::{Channel, Header, Kind, Phase as CoopPhase, Role};
    use crate::spectate_wire::{COOP_HEARTBEAT, COOP_UPLOAD};
    let (mut state, now) = super::super::tests::two_coop_lawns();
    state.update_coop(now);
    let mut hub = SpectateHub::new();
    let ip = IpAddr::V4(Ipv4Addr::LOCALHOST);
    let socket = UdpSocket::bind((ip, 0)).unwrap();
    socket.set_read_timeout(Some(Duration::from_secs(1))).unwrap();
    let addr = socket.local_addr().unwrap();
    hub.command(&mut state, 3, ip, &["SPECTATE", "4", "1", "0", "1"], now).unwrap();
    hub.command(&mut state, 1, ip, &["SPECTATE", "4", "1", "3", "1"], now).unwrap();
    let mut heartbeat = vec![HEARTBEAT];
    heartbeat.extend(hub.members[0].as_ref().unwrap().token);
    hub.lan_sender(&heartbeat, addr, now);
    let ticket = |actor, role, channel| state.coop_hub.issue(actor, 3, role, channel, state.match_id, now).unwrap();
    let control = state.coop_hub.bind(&ticket(3, Role::P1, Channel::Control), Channel::Control, now).unwrap();
    for (i, phase) in [CoopPhase::Loading, CoopPhase::Choosing, CoopPhase::Intro, CoopPhase::Playing].into_iter().enumerate() {
        assert!(control.send_control(&Header {
            kind: Kind::PhaseSync, phase, match_id: state.match_id, board_epoch: state.match_id,
            round_revision: i as u32 + 1, conn_gen: control.generation, cmd_seq: 0,
        }.write(&[])));
    }
    let mut bind = |actor, role| {
        let key = u128::from_str_radix(&ticket(actor, role, Channel::Frame), 16).unwrap().to_be_bytes();
        let mut beat = vec![COOP_HEARTBEAT];
        beat.extend(key);
        hub.receive_coop(&state, &beat, addr, now);
        key
    };
    let host = bind(3, Role::P1);
    let guest = bind(4, Role::P2);
    let upload = |hub: &mut SpectateHub, token: [u8; 16], seq: u32, bytes: &[u8]| {
        for (i, part) in bytes.chunks(MAX_FRAGMENT).enumerate().rev() {
            let mut packet = vec![COOP_UPLOAD];
            packet.extend(token);
            packet.extend(seq.to_le_bytes());
            packet.extend([i as u8, bytes.len().div_ceil(MAX_FRAGMENT) as u8]);
            packet.extend(part);
            hub.receive_coop(&state, &packet, addr, now);
        }
    };
    let mut intro = state.match_id.to_le_bytes().repeat(2);
    intro.extend(1u32.to_le_bytes());
    intro.push(10);
    upload(&mut hub, host, 1, &intro);
    assert_eq!(&*hub.coop[&guest].session.poll_frame().unwrap().payload, intro);
    let mut payload = crate::sync_v2::SyncFramePayloadV2::default();
    payload.coop_ext = Some(crate::sync_v2::CoopExtSection {
        hotspots: vec![(1, 0x12345678, 50, 30, 24); 96], tracks: Some([(60, 1), (120, 0)]), ..Default::default()
    });
    let wire = crate::sync_v2::encode_single_frame_raw(true, 0, 2, 1, 7, 0, 15, &payload).unwrap();
    assert_eq!(crate::sync_v2::decode_single_frame(&wire).unwrap().1, payload);
    assert!(wire.len() > MAX_FRAGMENT);
    upload(&mut hub, host, 2, &wire);
    assert_eq!(hub.members[0].as_ref().unwrap().v2_queue.front().unwrap().fragments.concat(), wire);
    let guest_client = hub.coop.get_mut(&guest).unwrap();
    assert!(matches!(guest_client.next_download(&hub.sync_v2), Some(CoopDownload::Sync(v)) if v.as_ref() == wire));
    let nack = SyncNackV2 { seat_index: 2, epoch_id: 1, last_good_seq: 0 }.encode();
    assert_eq!(nack.len(), 10);
    upload(&mut hub, guest, 1, &nack);
    assert!(hub.coop[&guest].cursor.needs_resync);
    // Exercise download fragmentation too. The I-frame base_seq is zero in both directions.
    for _ in 0..4 { hub.send_coop_fragments(); }
    let mut buf = [0; MAX_DATAGRAM];
    let mut received = Vec::new();
    for _ in 0..4 {
        let n = socket.recv(&mut buf).unwrap();
        if buf[0] != crate::spectate_wire::COOP_DOWNLOAD { continue; }
        assert_eq!(buf[1..UPLOAD_FRAGMENT_OFFSET], guest);
        let part = fragment(&buf[..n], UPLOAD_FRAGMENT_OFFSET).unwrap();
        assert_eq!(part.index, received.len() / MAX_FRAGMENT);
        assert_ne!(part.sequence, 0);
        received.extend_from_slice(part.payload);
        if received.len() == wire.len() { break; }
    }
    assert_eq!(received, wire);
    let sub = |target_seat| CursorSubV2 { target_seat, switch_gen: 2, have_epoch: 0, have_seq: 0, flags: 0 }.encode();
    upload(&mut hub, guest, 2, &sub(1));
    assert_eq!(hub.coop[&guest].cursor.target_seat, Some(2));
    upload(&mut hub, guest, 3, &sub(0));
    assert_eq!(hub.coop[&guest].cursor.target_seat, None);
    let req = crate::sync_v2::ReqIframeV2 { seat_index: 2, expected_epoch: 1 }.encode();
    upload(&mut hub, guest, 4, &req);
    assert_eq!(hub.coop[&host].pending.front().unwrap().as_ref(), req);
}

#[test]
fn lan_keepalive_idempotent_pure_observer_nack_and_queue_overflow_cursor() {
    let (mut state, now) = super::super::tests::two_coop_lawns();
    // Add a pure spectator member at seat 9 (index >= PLAYER_SEATS) watching seat 1 (index 0).
    let ip = IpAddr::V4(Ipv4Addr::LOCALHOST);
    let observer_sock = UdpSocket::bind((ip, 0)).unwrap();
    let observer_addr = observer_sock.local_addr().unwrap();
    let viewer_sock = UdpSocket::bind((ip, 0)).unwrap();
    let viewer_addr = viewer_sock.local_addr().unwrap();

    let mut hub = SpectateHub::new();
    // Seat 1 (member 1) is publisher; Seat 3 (member 3) watches seat 1; Partner viewer (member 4, index >= PLAYER_SEATS) is pure observer on seat 1.
    hub.command(&mut state, 1, ip, &["SPECTATE", "4", "1", "0", "1"], now).unwrap();
    hub.command(&mut state, 3, ip, &["SPECTATE", "4", "1", "1", "7"], now).unwrap();
    hub.command(&mut state, 4, ip, &["SPECTATE", "4", "1", "1", "3"], now).unwrap();

    let mut hb_viewer = vec![HEARTBEAT];
    hb_viewer.extend(hub.members[2].as_ref().unwrap().token);
    hub.lan_sender(&hb_viewer, viewer_addr, now);
    let mut hb_obs = vec![HEARTBEAT];
    hb_obs.extend(hub.members[PARTNER_VIEWER_OFFSET + 2].as_ref().unwrap().token);
    hub.lan_sender(&hb_obs, observer_addr, now);

    let mk_v2 = |seq: u32, base: u32| {
        crate::sync_v2::encode_single_frame_raw(
            base == 0, 0, 0, 1, seq, base, seq * 3, &crate::sync_v2::SyncFramePayloadV2::default(),
        )
        .unwrap()
    };
    hub.publish_v2(0, mk_v2(1, 0), now);
    hub.publish_v2(0, mk_v2(2, 1), now + Duration::from_millis(30));

    // Drain queues as if already sent.
    hub.members[2].as_mut().unwrap().v2_queue.clear();
    hub.members[PARTNER_VIEWER_OFFSET + 2].as_mut().unwrap().v2_queue.clear();
    assert_eq!(hub.members[2].as_ref().unwrap().v2_cursor.last_sent_seq, 2);

    // 1) 350ms same-gen keepalive SPECTATE omitting cursor MUST be idempotent (no cursor reset, no GOP replay).
    let t_keep = now + Duration::from_millis(350);
    hub.command(&mut state, 3, ip, &["SPECTATE", "4", "1", "1", "7"], t_keep).unwrap();
    assert_eq!(hub.members[2].as_ref().unwrap().v2_cursor.last_sent_seq, 2);
    assert!(hub.members[2].as_ref().unwrap().v2_queue.is_empty(), "keepalive must not replay whole GOP");

    // 2) Pure observer (index >= PLAYER_SEATS) sends RN control frame via UPLOAD packet -> reaches SeatSyncCache!
    let obs_token = hub.members[PARTNER_VIEWER_OFFSET + 2].as_ref().unwrap().token;
    let rn = SyncNackV2 { seat_index: 0, epoch_id: 1, last_good_seq: 0 }.encode();
    let mut upload_rn = vec![UPLOAD];
    upload_rn.extend(obs_token);
    upload_rn.extend(1u32.to_le_bytes());
    upload_rn.extend([0u8, 1u8]);
    upload_rn.extend(&rn);
    hub.receive(PARTNER_VIEWER_OFFSET + 2, &upload_rn, t_keep + Duration::from_millis(10));
    assert!(
        !hub.members[PARTNER_VIEWER_OFFSET + 2].as_ref().unwrap().v2_queue.is_empty(),
        "pure observer RN must reach SeatSyncCache and enqueue recovery frames"
    );

    // 3) When viewer v2_queue is already full (64 items), publishing a new P-frame MUST NOT advance cursor
    //    and MUST mark needs_resync = true instead of dropping intermediate P-frames.
    let v_queue_len = {
        let v = hub.members[2].as_mut().unwrap();
        let dummy = Arc::new(PublishedFrame {
            source: Target { index: 0, member: 1 },
            connection: 1,
            sequence: 1,
            created: t_keep,
            fragments: vec![vec![0u8; 4]],
        });
        while v.v2_queue.len() < LAN_V2_QUEUE_CAP {
            v.v2_queue.push_back(Arc::clone(&dummy));
        }
        v.v2_queue.len()
    };
    assert_eq!(v_queue_len, LAN_V2_QUEUE_CAP);
    hub.publish_v2(0, mk_v2(3, 2), t_keep + Duration::from_millis(40));
    let viewer = hub.members[2].as_ref().unwrap();
    assert_eq!(viewer.v2_cursor.last_sent_seq, 2, "full queue must NOT advance cursor past unsent frame");
    assert!(viewer.v2_cursor.needs_resync, "full queue must set needs_resync to await next anchor");
}

#[test]
fn lan_f8_udp_rc_before_tcp_spectate_rebinds_subscription_without_leak() {
    let (mut state, now) = super::super::tests::two_coop_lawns();
    // Admit a pure observer (connection 99 -> viewer index PLAYER_SEATS = 4) able to switch freely between seat 1 and seat 3.
    state
        .admit(
            99,
            crate::room_service::RoomAdmission::Watch {
                profile: crate::room_service::MemberProfile {
                    extensions: &[],
                    key: "obs-99",
                    identity: "obs-99",
                    avatar: "0",
                    name_hex: "4f",
                    sunflower_trophy: 0,
                },
                password_hex: "-",
            },
            now,
        )
        .unwrap();

    let ip = IpAddr::V4(Ipv4Addr::LOCALHOST);
    let viewer_sock = UdpSocket::bind((ip, 0)).unwrap();
    let viewer_addr = viewer_sock.local_addr().unwrap();

    let mut hub = SpectateHub::new();
    hub.command(&mut state, 1, ip, &["SPECTATE", "4", "1", "0", "1"], now).unwrap();
    hub.command(&mut state, 3, ip, &["SPECTATE", "4", "1", "0", "1"], now).unwrap();
    hub.command(&mut state, 99, ip, &["SPECTATE", "4", "1", "1", "1", "0", "0", "1"], now).unwrap();

    let viewer_idx = PLAYER_SEATS;
    let viewer_token = hub.members[viewer_idx].as_ref().unwrap().token;
    let mut hb = vec![HEARTBEAT];
    hb.extend(viewer_token);
    hub.lan_sender(&hb, viewer_addr, now);

    assert_eq!(hub.sync_v2.seat(0).unwrap().subscriber_count(), 1);
    assert_eq!(hub.sync_v2.seat(2).unwrap().subscriber_count(), 0);

    // Simulate F8 switch from seat 1 (index 0) -> seat 3 (index 2) where UDP RC arrives BEFORE TCP SPECTATE!
    let rc_to_3 = CursorSubV2 { target_seat: 3, switch_gen: 2, have_epoch: 0, have_seq: 0, flags: 0 }.encode();
    let mut upload_rc = vec![UPLOAD];
    upload_rc.extend(viewer_token);
    upload_rc.extend(1u32.to_le_bytes());
    upload_rc.extend([0u8, 1u8]);
    upload_rc.extend(&rc_to_3);
    let t1 = now + Duration::from_millis(80);
    hub.receive(viewer_idx, &upload_rc, t1);

    // Immediately after UDP RC, old seat 0 must be unsubscribed and seat 2 must be subscribed (no leak / no window).
    assert_eq!(hub.sync_v2.seat(0).unwrap().subscriber_count(), 0, "old seat 0 must not leak after UDP RC");
    assert_eq!(hub.sync_v2.seat(2).unwrap().subscriber_count(), 1, "new seat 2 must be subscribed after UDP RC");

    // Subsequent TCP SPECTATE arrives 1ms later with same switch_gen=2 -> stays idempotently bound to seat 2.
    let t2 = t1 + Duration::from_millis(1);
    hub.command(&mut state, 99, ip, &["SPECTATE", "4", "1", "3", "2", "0", "0", "2"], t2).unwrap();
    assert_eq!(hub.sync_v2.seat(0).unwrap().subscriber_count(), 0);
    assert_eq!(hub.sync_v2.seat(2).unwrap().subscriber_count(), 1);

    // Seat 3 (index 2) publishes an I-frame -> MUST be accepted (not RejectedNoDemand) and queued for viewer!
    let iframe_seat2 = crate::sync_v2::encode_single_frame_raw(
        true, 0, 2, 1, 1, 0, 100, &crate::sync_v2::SyncFramePayloadV2::default(),
    )
    .unwrap();
    hub.publish_v2(2, iframe_seat2, t2 + Duration::from_millis(5));
    assert!(hub.sync_v2.seat(2).unwrap().has_anchor(), "seat 2 I-frame must be accepted after UDP-before-TCP switch");
    assert!(!hub.members[viewer_idx].as_ref().unwrap().v2_queue.is_empty());
}

#[test]
fn lan_coop_choosing_to_playing_and_cross_stage_keeps_2p_subscription() {
    use crate::coop::{Channel, Role};
    use crate::spectate_wire::{COOP_HEARTBEAT, COOP_UPLOAD};
    let (mut state, now) = super::super::tests::two_coop_lawns();
    // Start in Choosing phase (teammate_phase() == false -> hub.match_id == 0).
    state.phase = Phase::Choosing;
    state.update_coop(now);
    let mut hub = SpectateHub::new();
    let ip = IpAddr::V4(Ipv4Addr::LOCALHOST);
    let host_sock = UdpSocket::bind((ip, 0)).unwrap();
    let guest_sock = UdpSocket::bind((ip, 0)).unwrap();
    let host_addr = host_sock.local_addr().unwrap();
    let guest_addr = guest_sock.local_addr().unwrap();

    let decode_token = |hex: &str| -> [u8; TOKEN_BYTES] {
        let mut out = [0u8; TOKEN_BYTES];
        for i in 0..TOKEN_BYTES {
            out[i] = u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).unwrap();
        }
        out
    };
    let host_tok = decode_token(&state.coop_hub.issue(3, 3, Role::P1, Channel::Frame, state.match_id, now).unwrap());
    let guest_tok = decode_token(&state.coop_hub.issue(4, 3, Role::P2, Channel::Frame, state.match_id, now).unwrap());

    let send_hb = |hub: &mut SpectateHub, state: &RoomState, tok: [u8; TOKEN_BYTES], addr, ts| {
        let mut pkt = vec![COOP_HEARTBEAT];
        pkt.extend(tok);
        hub.receive_coop(state, &pkt, addr, ts);
    };
    let send_v2 = |hub: &mut SpectateHub, state: &RoomState, tok: [u8; TOKEN_BYTES], addr, seq: u32, wire: &[u8], ts| {
        let mut pkt = vec![COOP_UPLOAD];
        pkt.extend(tok);
        pkt.extend(seq.to_le_bytes());
        pkt.extend([0u8, 1u8]);
        pkt.extend(wire);
        hub.receive_coop(state, &pkt, addr, ts);
    };

    // 1) Both P1 and P2 bind UDP /coop/frame during Choosing (spectate_phase() is active -> match_id > 0).
    hub.synchronize(&state, now);
    send_hb(&mut hub, &state, host_tok, host_addr, now);
    send_hb(&mut hub, &state, guest_tok, guest_addr, now);
    assert_eq!(hub.match_id, state.match_id);
    assert!(hub.coop[&guest_tok].v2_sub.is_some());
    assert_eq!(hub.sync_v2.seat(2).unwrap().subscriber_count(), 1);

    // 2) Choosing -> Playing: synchronize keeps match_id and P2's v2_sub intact without dropping.
    let t1 = now + Duration::from_millis(50);
    state.phase = Phase::Playing;
    hub.synchronize(&state, t1);
    assert_eq!(hub.match_id, state.match_id);
    assert!(hub.coop[&guest_tok].v2_sub.is_some(), "LAN Choosing -> Playing must keep P2 v2_sub");
    assert_eq!(hub.sync_v2.seat(2).unwrap().subscriber_count(), 1);

    let mk_v2 = |epoch: u16, seq: u32, base: u32| {
        crate::sync_v2::encode_single_frame_raw(
            base == 0, 0, 2, epoch, seq, base, seq * 3,
            &crate::sync_v2::SyncFramePayloadV2::default(),
        )
        .unwrap()
    };

    // 3) P1 uploads Stage 1 I-Frame (seq=1) and P-Frame (seq=2) -> accepted & delivered to P2.
    send_v2(&mut hub, &state, host_tok, host_addr, 1, &mk_v2(1, 1, 0), t1 + Duration::from_millis(10));
    send_v2(&mut hub, &state, host_tok, host_addr, 2, &mk_v2(1, 2, 1), t1 + Duration::from_millis(40));
    assert!(hub.sync_v2.seat(2).unwrap().has_anchor(), "Stage 1 I-frame must not be RejectedNoDemand");
    let CoopDownload::Sync(d1) = hub.coop.get_mut(&guest_tok).unwrap().next_download(&hub.sync_v2).unwrap() else {
        panic!("expected Stage 1 V2 frame 1 for LAN 2P");
    };
    assert_eq!(crate::sync_v2::RelaySyncHeaderV2::parse(&d1).unwrap().frame_seq, 1);
    let CoopDownload::Sync(d2) = hub.coop.get_mut(&guest_tok).unwrap().next_download(&hub.sync_v2).unwrap() else {
        panic!("expected Stage 1 V2 frame 2 for LAN 2P");
    };
    assert_eq!(crate::sync_v2::RelaySyncHeaderV2::parse(&d2).unwrap().frame_seq, 2);

    // 4) Cross-stage: Stage 2 starts (match_id increments & Choosing) -> publish state cleared, P2 subscription kept.
    let t2 = t1 + Duration::from_millis(100);
    state.match_id += 1;
    state.phase = Phase::Choosing;
    hub.synchronize(&state, t2);
    assert_eq!(hub.match_id, state.match_id);
    assert!(!hub.sync_v2.seat(2).unwrap().has_anchor());
    assert!(hub.coop[&guest_tok].v2_sub.is_some());
    assert_eq!(hub.sync_v2.seat(2).unwrap().subscriber_count(), 1);

    // 5) Verify Entry::Occupied defensive re-subscribe if v2_sub were ever cleared.
    if let Some((seat, tok)) = hub.coop.get_mut(&guest_tok).unwrap().v2_sub.take() {
        hub.sync_v2.seat_mut(seat).unwrap().unsubscribe(tok, t2);
    }
    assert_eq!(hub.sync_v2.seat(2).unwrap().subscriber_count(), 0);
    send_hb(&mut hub, &state, guest_tok, guest_addr, t2 + Duration::from_millis(10));
    assert!(hub.coop[&guest_tok].v2_sub.is_some(), "COOP_HEARTBEAT Occupied path must restore missing v2_sub");
    assert_eq!(hub.sync_v2.seat(2).unwrap().subscriber_count(), 1);

    // 6) Stage 2 Choosing -> Playing: P1 sends Stage 2 I-Frame reusing same (epoch=1, seq=1) -> P2 receives it immediately!
    let t3 = t2 + Duration::from_millis(50);
    state.phase = Phase::Playing;
    hub.synchronize(&state, t3);
    assert_eq!(hub.sync_v2.seat(2).unwrap().subscriber_count(), 1);
    send_v2(&mut hub, &state, host_tok, host_addr, 3, &mk_v2(1, 1, 0), t3 + Duration::from_millis(10));
    assert!(hub.sync_v2.seat(2).unwrap().has_anchor());
    let CoopDownload::Sync(d3) = hub.coop.get_mut(&guest_tok).unwrap().next_download(&hub.sync_v2).unwrap() else {
        panic!("expected Stage 2 V2 anchor for LAN 2P");
    };
    assert_eq!(crate::sync_v2::RelaySyncHeaderV2::parse(&d3).unwrap().frame_seq, 1);
}

#[test]
fn lan_observer_full_lifecycle_stays_active_and_rejects_writes() {
    use super::super::{Phase, ROOM_HANDSHAKE_VERSION};
    let (mut state, now) = super::super::tests::two_coop_lawns();
    // Add an external observer (connection 99).
    let room_id = state.id.clone();
    state
        .handshake_v4(
            99,
            false,
            "host-secret",
            &["WATCH", ROOM_HANDSHAKE_VERSION, &room_id, "obs-key-99", "obs-id-99", "0", "4f6273", "-", "0"],
            now,
        )
        .unwrap();
    let mut hub = SpectateHub::new();
    hub.socket = Some(UdpSocket::bind((IpAddr::V4(Ipv4Addr::LOCALHOST), 0)).unwrap());
    let ip = IpAddr::V4(Ipv4Addr::LOCALHOST);

    // 1) Choosing (Draft/Loadout): observer SYNC includes STAGE/ENEMY_HEX/STATE, writes rejected, SPECTATE allowed.
    state.phase = Phase::Choosing;
    let sync_choosing = state.command(99, &["SYNC"], now);
    assert!(sync_choosing.contains("WATCH_SELF 1\n"), "{sync_choosing}");
    assert!(sync_choosing.contains("STAGE "), "{sync_choosing}");
    assert!(sync_choosing.contains("STATE "), "{sync_choosing}");
    assert_eq!(state.command(99, &["PICK", "1"], now), "ERR WATCH_ROLE\n");
    assert_eq!(
        state.command(99, &["AUGMENT", "1", "1", "1", "1", "0", "1", "haste", "haste", "power", "damage"], now),
        "ERR WATCH_ROLE\n"
    );
    assert_eq!(state.command(99, &["ENEMY_HEX_VOTE", "1", "0"], now), "ERR WATCH_ROLE\n");
    let m1 = state.match_id.to_string();
    hub.command(&mut state, 1, ip, &["SPECTATE", "4", &m1, "0", "1"], now).unwrap();
    let spec_choosing = hub.command(&mut state, 99, ip, &["SPECTATE", "4", &m1, "1", "1"], now);
    assert!(spec_choosing.is_ok(), "observer SPECTATE must succeed in Choosing: {spec_choosing:?}");
    let viewer_sock = UdpSocket::bind((ip, 0)).unwrap();
    let viewer_addr = viewer_sock.local_addr().unwrap();
    let mut hb = vec![HEARTBEAT];
    hb.extend(hub.members[super::super::PLAYER_SEATS].as_ref().unwrap().token);
    hub.lan_sender(&hb, viewer_addr, now);

    // 2) Prep -> Playing -> StageClear: match_id unchanged -> observer subscription stays intact with zero reconnect!
    let t1 = now + Duration::from_millis(20);
    state.phase = Phase::Prep;
    hub.synchronize(&state, t1);
    assert!(hub.members[super::super::PLAYER_SEATS].is_some(), "observer must stay subscribed in Prep");
    assert_eq!(state.command(99, &["PREP_READY", "1"], t1), "ERR WATCH_ROLE\n");

    let t2 = t1 + Duration::from_millis(20);
    state.phase = Phase::Playing;
    hub.synchronize(&state, t2);
    assert!(hub.members[super::super::PLAYER_SEATS].is_some(), "observer must stay subscribed in Playing");
    let iframe = crate::sync_v2::encode_single_frame_raw(
        true, 0, 0, 1, 1, 0, 10, &crate::sync_v2::SyncFramePayloadV2::default(),
    )
    .unwrap();
    hub.publish_v2(0, iframe, t2 + Duration::from_millis(5));
    assert!(hub.sync_v2.seat(0).unwrap().has_anchor());
    assert!(!hub.members[super::super::PLAYER_SEATS].as_ref().unwrap().v2_queue.is_empty());

    let t3 = t2 + Duration::from_millis(20);
    state.phase = Phase::Finished {
        until: t3 + Duration::from_secs(5),
        result: 'V',
    };
    hub.synchronize(&state, t3);
    assert!(hub.members[super::super::PLAYER_SEATS].is_some(), "observer must stay subscribed in StageClear");

    // 3) Stage 2 Choosing -> Playing: new match_id, observer immediately re-subscribes and receives Stage 2 frames.
    let t4 = t3 + Duration::from_millis(20);
    state.match_id += 1;
    state.phase = Phase::Choosing;
    hub.synchronize(&state, t4);
    assert_eq!(hub.match_id, state.match_id);
    let m2 = state.match_id.to_string();
    hub.command(&mut state, 1, ip, &["SPECTATE", "4", &m2, "0", "2"], t4).unwrap();
    let spec_s2 = hub.command(&mut state, 99, ip, &["SPECTATE", "4", &m2, "1", "2"], t4);
    assert!(spec_s2.is_ok(), "observer SPECTATE must succeed on Stage 2 Choosing: {spec_s2:?}");
    let mut hb2 = vec![HEARTBEAT];
    hb2.extend(hub.members[super::super::PLAYER_SEATS].as_ref().unwrap().token);
    hub.lan_sender(&hb2, viewer_addr, t4);
    state.phase = Phase::Playing;
    hub.synchronize(&state, t4 + Duration::from_millis(20));
    let iframe2 = crate::sync_v2::encode_single_frame_raw(
        true, 0, 0, 1, 1, 0, 10, &crate::sync_v2::SyncFramePayloadV2::default(),
    )
    .unwrap();
    hub.publish_v2(0, iframe2, t4 + Duration::from_millis(25));
    assert!(!hub.members[super::super::PLAYER_SEATS].as_ref().unwrap().v2_queue.is_empty());
}

#[test]
fn lan_observer_waiting_room_to_loading_choosing_playing_wakes_p1_and_delivers_v2() {
    use super::super::{Phase, ROOM_HANDSHAKE_VERSION};
    let (mut state, now) = super::super::tests::two_coop_lawns();
    // Reset to Waiting, admit observer directly in Waiting room, then walk Loading -> Choosing -> Playing.
    state.phase = Phase::Waiting;
    let room_id = state.id.clone();
    state
        .handshake_v4(
            99,
            false,
            "host-secret",
            &["WATCH", ROOM_HANDSHAKE_VERSION, &room_id, "obs-wait-99", "obs-wait-id", "0", "4f6273", "-", "0"],
            now,
        )
        .unwrap();
    let sync_wait = state.command(99, &["SYNC"], now);
    assert!(sync_wait.contains("WATCH_SELF 1\n"), "{sync_wait}");
    assert!(sync_wait.contains("ROOM W "), "{sync_wait}");

    let mut hub = SpectateHub::new();
    hub.socket = Some(UdpSocket::bind((IpAddr::V4(Ipv4Addr::LOCALHOST), 0)).unwrap());
    let ip = IpAddr::V4(Ipv4Addr::LOCALHOST);
    let m1 = state.match_id.to_string();

    // 1) Loading (L): observer SYNC has STAGE + HELD_AUGMENTS + STATE; SPECTATE succeeds and wakes seat 1 demand!
    let t1 = now + Duration::from_millis(20);
    state.phase = Phase::Loading {
        remaining: Duration::from_secs(5),
        last_tick: t1,
    };
    let sync_load = state.command(99, &["SYNC"], t1);
    assert!(sync_load.contains("ROOM L "), "{sync_load}");
    assert!(sync_load.contains("STAGE "), "{sync_load}");
    assert!(sync_load.contains("HELD_AUGMENTS "), "{sync_load}");
    assert!(sync_load.contains("STATE 0 0 R 0 "), "{sync_load}");
    hub.command(&mut state, 1, ip, &["SPECTATE", "4", &m1, "0", "1"], t1).unwrap();
    hub.command(&mut state, 99, ip, &["SPECTATE", "4", &m1, "1", "1"], t1).unwrap();
    let viewer_sock = UdpSocket::bind((ip, 0)).unwrap();
    let viewer_addr = viewer_sock.local_addr().unwrap();
    let mut hb = vec![HEARTBEAT];
    hb.extend(hub.members[super::super::PLAYER_SEATS].as_ref().unwrap().token);
    hub.lan_sender(&hb, viewer_addr, t1);
    // Seat 1 re-queries SPECTATE in Loading -> MUST see demand=1 immediately!
    let p1_reply_load = hub.command(&mut state, 1, ip, &["SPECTATE", "4", &m1, "0", "1"], t1).unwrap();
    assert!(p1_reply_load.contains(" 1 ") && p1_reply_load.ends_with(" lan\n"), "p1_reply_load={p1_reply_load}");

    // 2) Choosing (C): observer sees plant draft & loadout; P1 still has demand=1; subscription persists without reset.
    let t2 = t1 + Duration::from_millis(20);
    state.phase = Phase::Choosing;
    if let Some(host_member) = state.members[0].as_mut() {
        host_member.picked = false;
        host_member.loadout_preview = None;
    }
    hub.synchronize(&state, t2);
    assert_eq!(state.command(1, &["PLANT_PREVIEW", &m1, "1", "0", "1", "2"], t2), "OK\n");
    let sync_draft = state.command(99, &["SYNC"], t2);
    assert!(sync_draft.contains("PLANT_PREVIEW "), "{sync_draft}");
    assert_eq!(state.command(1, &["LOADOUT_PREVIEW", &m1, "8", "0,1,2", "0,49,1,49"], t2), "OK\n");
    let sync_choose = state.command(99, &["SYNC"], t2);
    assert!(sync_choose.contains("LOADOUT 8 0,1,2 0,49,1,49"), "{sync_choose}");
    let p1_reply_choose = hub.command(&mut state, 1, ip, &["SPECTATE", "4", &m1, "0", "1"], t2).unwrap();
    assert!(p1_reply_choose.contains(" 1 ") && p1_reply_choose.ends_with(" lan\n"), "p1_reply_choose={p1_reply_choose}");
    assert_eq!(hub.sync_v2.seat(0).unwrap().subscriber_count(), 1);

    // 3) Playing (P): P1 sends V2 I-frame + P-frame -> NOT RejectedNoDemand, queued immediately for observer!
    let t3 = t2 + Duration::from_millis(20);
    state.phase = Phase::Playing;
    hub.synchronize(&state, t3);
    assert_eq!(hub.sync_v2.seat(0).unwrap().subscriber_count(), 1);
    let mk_v2 = |seq: u32, base: u32| {
        crate::sync_v2::encode_single_frame_raw(
            base == 0, 0, 0, 1, seq, base, seq * 3, &crate::sync_v2::SyncFramePayloadV2::default(),
        )
        .unwrap()
    };
    hub.publish_v2(0, mk_v2(1, 0), t3 + Duration::from_millis(5));
    hub.publish_v2(0, mk_v2(2, 1), t3 + Duration::from_millis(35));
    assert!(hub.sync_v2.seat(0).unwrap().has_anchor());
    assert_eq!(hub.members[super::super::PLAYER_SEATS].as_ref().unwrap().v2_queue.len(), 2);
}

#[test]
fn lan_intro_to_sync_v2_monotonic_handoff_delivers_first_iframe_immediately() {
    use super::super::{Phase, ROOM_HANDSHAKE_VERSION};
    let (mut state, now) = super::super::tests::two_coop_lawns();
    let room_id = state.id.clone();
    state
        .handshake_v4(
            99,
            false,
            "host-secret",
            &["WATCH", ROOM_HANDSHAKE_VERSION, &room_id, "obs-handoff-99", "obs-handoff-id", "0", "4f6273", "-", "0"],
            now,
        )
        .unwrap();
    state.phase = Phase::Choosing;

    let mut hub = SpectateHub::new();
    hub.socket = Some(UdpSocket::bind((IpAddr::V4(Ipv4Addr::LOCALHOST), 0)).unwrap());
    let ip = IpAddr::V4(Ipv4Addr::LOCALHOST);
    let p1_sock = UdpSocket::bind((ip, 0)).unwrap();
    let p1_addr = p1_sock.local_addr().unwrap();
    let obs_sock = UdpSocket::bind((ip, 0)).unwrap();
    obs_sock.set_read_timeout(Some(Duration::from_secs(1))).unwrap();
    let obs_addr = obs_sock.local_addr().unwrap();

    let m1 = state.match_id.to_string();
    hub.command(&mut state, 1, ip, &["SPECTATE", "4", &m1, "0", "1"], now).unwrap();
    hub.command(&mut state, 99, ip, &["SPECTATE", "4", &m1, "1", "1"], now).unwrap();
    let p1_token = hub.members[0].as_ref().unwrap().token;
    let obs_token = hub.members[super::super::PLAYER_SEATS].as_ref().unwrap().token;

    let mut hb_p1 = vec![HEARTBEAT];
    hb_p1.extend(p1_token);
    hub.lan_sender(&hb_p1, p1_addr, now);
    let mut hb_obs = vec![HEARTBEAT];
    hb_obs.extend(obs_token);
    hub.lan_sender(&hb_obs, obs_addr, now);
    assert!(hub.demanded(0, now));

    let send_upload = |hub: &mut SpectateHub, token: [u8; 16], addr: SocketAddr, seq: u32, payload: &[u8], at: Instant| {
        let parts = payload.len().div_ceil(MAX_FRAGMENT).max(1);
        for (idx, chunk) in payload.chunks(MAX_FRAGMENT).enumerate() {
            let mut pkt = Vec::with_capacity(UPLOAD_FRAGMENT_OFFSET + 6 + chunk.len());
            pkt.push(UPLOAD);
            pkt.extend(token);
            pkt.extend(seq.to_le_bytes());
            pkt.push(idx as u8);
            pkt.push(parts as u8);
            pkt.extend(chunk);
            if let Some(sender) = hub.lan_sender(&pkt, addr, at) {
                hub.receive(sender, &pkt, at);
            }
        }
    };

    // 1) Choosing: upload 10 CoopIntro v10 frames (seq = 1..=10).
    let mut intro = b"CF".to_vec();
    intro.extend_from_slice(&[1, 2, 3, 4, 5, 6]);
    for seq in 1..=10u32 {
        send_upload(&mut hub, p1_token, p1_addr, seq, &intro, now + Duration::from_millis(u64::from(seq) * 10));
    }
    assert_eq!(hub.members[0].as_ref().unwrap().upload.sequence, 10);

    // Drain any queued CoopIntro delivery before switching to Playing.
    let t1 = now + Duration::from_millis(120);
    state.phase = Phase::Playing;
    hub.synchronize(&state, t1);
    if let Some(obs) = hub.members[super::super::PLAYER_SEATS].as_mut() {
        obs.sending = None;
        obs.latest = None;
    }

    // 2) Retrograde seq = 1 RS I-frame must still be rejected by Upload::receive anti-reorder guard.
    let rs_iframe = crate::sync_v2::encode_single_frame_raw(
        true, 0, 0, 1, 1, 0, 10, &crate::sync_v2::SyncFramePayloadV2::default(),
    )
    .unwrap();
    send_upload(&mut hub, p1_token, p1_addr, 1, &rs_iframe, t1 + Duration::from_millis(5));
    assert!(!hub.sync_v2.seat(0).unwrap().has_anchor());

    // 3) Monotonic seq = 11 RS I-frame is ingested immediately and delivered on first send_fragments().
    let t2 = t1 + Duration::from_millis(10);
    send_upload(&mut hub, p1_token, p1_addr, 11, &rs_iframe, t2);
    assert!(hub.sync_v2.seat(0).unwrap().has_anchor());
    assert!(hub.send_fragments(&state, t2));
    let mut rx = [0u8; MAX_DATAGRAM];
    let n = obs_sock.recv(&mut rx).unwrap();
    assert_eq!(rx[0], DOWNLOAD);
    assert_eq!(rx[1], 1);
    assert_eq!(&rx[DOWNLOAD_HEADER..DOWNLOAD_HEADER + 2], b"RS");
    assert_eq!(&rx[DOWNLOAD_HEADER..n], rs_iframe.as_slice());

    // 4) LAN RESUME on a new connection issues a brand-new token and resets Upload::sequence to 0.
    let t3 = t2 + Duration::from_millis(20);
    state.disconnect(1, t3);
    state
        .handshake_v4(
            101,
            false,
            "host-secret",
            &["RESUME", ROOM_HANDSHAKE_VERSION, &room_id, "host-key"],
            t3,
        )
        .unwrap();
    hub.command(&mut state, 101, ip, &["SPECTATE", "4", &m1, "0", "1"], t3).unwrap();
    let resumed = hub.members[0].as_ref().unwrap();
    let new_token = resumed.token;
    assert_ne!(new_token, p1_token);
    assert_eq!(resumed.upload.sequence, 0);
    let mut hb_new = vec![HEARTBEAT];
    hb_new.extend(new_token);
    hub.lan_sender(&hb_new, p1_addr, t3);
    let rs_iframe_resumed = crate::sync_v2::encode_single_frame_raw(
        true, 0, 0, 2, 1, 0, 20, &crate::sync_v2::SyncFramePayloadV2::default(),
    )
    .unwrap();
    send_upload(&mut hub, new_token, p1_addr, 1, &rs_iframe_resumed, t3 + Duration::from_millis(5));
    assert_eq!(hub.members[0].as_ref().unwrap().upload.sequence, 1);
    assert_eq!(hub.sync_v2.seat(0).unwrap().epoch_id(), 2);
}

#[test]
fn lan_observer_phase_switch_choosing_to_playing_keeps_demand_and_token() {
    use super::super::{Phase, ROOM_HANDSHAKE_VERSION};
    let (mut state, now) = super::super::tests::two_coop_lawns();
    let room_id = state.id.clone();
    state
        .handshake_v4(
            99,
            false,
            "host-secret",
            &["WATCH", ROOM_HANDSHAKE_VERSION, &room_id, "obs-keep-99", "obs-keep-id", "0", "4f6273", "-", "0"],
            now,
        )
        .unwrap();
    state.phase = Phase::Loading {
        remaining: Duration::from_secs(5),
        last_tick: now,
    };

    let mut hub = SpectateHub::new();
    hub.socket = Some(UdpSocket::bind((IpAddr::V4(Ipv4Addr::LOCALHOST), 0)).unwrap());
    let ip = IpAddr::V4(Ipv4Addr::LOCALHOST);
    let obs_sock = UdpSocket::bind((ip, 0)).unwrap();
    let obs_addr = obs_sock.local_addr().unwrap();
    let m1 = state.match_id.to_string();

    hub.command(&mut state, 1, ip, &["SPECTATE", "4", &m1, "0", "1"], now).unwrap();
    hub.command(&mut state, 99, ip, &["SPECTATE", "4", &m1, "1", "1"], now).unwrap();
    let p1_token_load = hub.members[0].as_ref().unwrap().token;
    let obs_token_load = hub.members[super::super::PLAYER_SEATS].as_ref().unwrap().token;
    let mut hb = vec![HEARTBEAT];
    hb.extend(obs_token_load);
    hub.lan_sender(&hb, obs_addr, now);
    assert!(hub.demanded(0, now));
    assert_eq!(hub.sync_v2.seat(0).unwrap().subscriber_count(), 1);

    let t1 = now + Duration::from_millis(50);
    state.phase = Phase::Choosing;
    hub.synchronize(&state, t1);
    assert_eq!(hub.members[0].as_ref().unwrap().token, p1_token_load);
    assert_eq!(hub.members[super::super::PLAYER_SEATS].as_ref().unwrap().token, obs_token_load);
    assert!(hub.demanded(0, t1));
    assert_eq!(hub.sync_v2.seat(0).unwrap().subscriber_count(), 1);

    let t2 = t1 + Duration::from_millis(50);
    state.phase = Phase::Playing;
    hub.synchronize(&state, t2);
    assert_eq!(hub.members[0].as_ref().unwrap().token, p1_token_load);
    assert_eq!(hub.members[super::super::PLAYER_SEATS].as_ref().unwrap().token, obs_token_load);
    assert!(hub.demanded(0, t2));
    assert_eq!(hub.sync_v2.seat(0).unwrap().subscriber_count(), 1);
}

#[test]
fn lan_cold_tcp_spectate_paused_seat_enqueues_gop_and_cross_seat_nack_is_ignored() {
    use super::super::{Phase, ROOM_HANDSHAKE_VERSION};
    let (mut state, now) = super::super::tests::two_coop_lawns();
    let room_id = state.id.clone();
    state
        .handshake_v4(
            99,
            false,
            "host-secret",
            &["WATCH", ROOM_HANDSHAKE_VERSION, &room_id, "obs-cold-99", "obs-cold-id", "0", "4f6273", "-", "0"],
            now,
        )
        .unwrap();
    state.phase = Phase::Playing;

    let mut hub = SpectateHub::new();
    hub.socket = Some(UdpSocket::bind((IpAddr::V4(Ipv4Addr::LOCALHOST), 0)).unwrap());
    let ip = IpAddr::V4(Ipv4Addr::LOCALHOST);
    let obs_sock = UdpSocket::bind((ip, 0)).unwrap();
    let obs_addr = obs_sock.local_addr().unwrap();
    let m1 = state.match_id.to_string();
    let obs_idx = super::super::PLAYER_SEATS;

    // Register publishers for seats 1 (idx 0) & 3 (idx 2) and seed both GOP caches.
    hub.command(&mut state, 1, ip, &["SPECTATE", "4", &m1, "0", "1"], now).unwrap();
    hub.command(&mut state, 3, ip, &["SPECTATE", "4", &m1, "0", "1"], now).unwrap();
    let seat1_iframe = crate::sync_v2::encode_single_frame_raw(
        true, 0, 0, 1, 1, 0, 10, &crate::sync_v2::SyncFramePayloadV2::default(),
    )
    .unwrap();
    let seat3_iframe = crate::sync_v2::encode_single_frame_raw(
        true, 0, 2, 1, 1, 0, 10, &crate::sync_v2::SyncFramePayloadV2::default(),
    )
    .unwrap();
    let seat3_pframe = crate::sync_v2::encode_single_frame_raw(
        false, 0, 2, 1, 2, 1, 20, &crate::sync_v2::SyncFramePayloadV2::default(),
    )
    .unwrap();
    hub.sync_v2.seat_mut(0).unwrap().ingest(wire_bytes_from_vec(seat1_iframe), now);
    hub.sync_v2.seat_mut(2).unwrap().ingest(wire_bytes_from_vec(seat3_iframe), now);
    hub.sync_v2.seat_mut(2).unwrap().ingest(wire_bytes_from_vec(seat3_pframe), now);

    // Observer cold-switches via TCP SPECTATE to paused seat 1 BEFORE sending UDP heartbeat,
    // then activates endpoint via UDP heartbeat -> full GOP must be enqueued immediately!
    hub.command(&mut state, 99, ip, &["SPECTATE", "4", &m1, "1", "1"], now).unwrap();
    let obs_token = hub.members[obs_idx].as_ref().unwrap().token;
    let mut hb = vec![HEARTBEAT];
    hb.extend(obs_token);
    hub.lan_sender(&hb, obs_addr, now);
    assert!(
        !hub.members[obs_idx].as_ref().unwrap().v2_queue.is_empty(),
        "first UDP heartbeat after cold TCP SPECTATE must enqueue paused seat GOP"
    );

    // Drain queue, then cold-switch via TCP SPECTATE to already-paused seat 3 while endpoint is active.
    hub.members[obs_idx].as_mut().unwrap().v2_queue.clear();
    let t1 = now + Duration::from_millis(50);
    hub.command(&mut state, 99, ip, &["SPECTATE", "4", &m1, "3", "2"], t1).unwrap();
    let q_len_after_switch = hub.members[obs_idx].as_ref().unwrap().v2_queue.len();
    assert_eq!(q_len_after_switch, 2, "cold TCP SPECTATE to paused seat 3 must immediately enqueue full GOP");

    // Stale cross-seat NACK for seat 0 while watching seat 3 (idx 2) must NOT wipe v2_queue!
    let stale_nack = SyncNackV2 { seat_index: 0, epoch_id: 1, last_good_seq: 0 }.encode();
    hub.handle_lan_v2_control(obs_idx, &stale_nack, t1 + Duration::from_millis(5));
    assert_eq!(
        hub.members[obs_idx].as_ref().unwrap().v2_queue.len(),
        q_len_after_switch,
        "stale cross-seat NACK must not clear current seat's v2_queue"
    );

    // UDP CursorSub unsubscribe (target_seat = 0) must stop enqueue_lan_v2_for_viewer even if legacy target is stale.
    let unsub = CursorSubV2 { target_seat: 0, switch_gen: 3, have_epoch: 0, have_seq: 0, flags: 0 }.encode();
    hub.handle_lan_v2_control(obs_idx, &unsub, t1 + Duration::from_millis(10));
    assert!(hub.members[obs_idx].as_ref().unwrap().v2_cursor.target_seat.is_none());
    assert!(hub.members[obs_idx].as_ref().unwrap().v2_queue.is_empty());
    hub.enqueue_lan_v2_for_viewer(obs_idx, t1 + Duration::from_millis(15));
    assert!(
        hub.members[obs_idx].as_ref().unwrap().v2_queue.is_empty(),
        "unsubscribed v2_cursor must never enqueue from stale legacy target"
    );
}
