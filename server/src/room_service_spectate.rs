use std::fmt::Write as _;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::spectate_wire::{
    DOWNLOAD, DOWNLOAD_HEADER, Fragment, HEARTBEAT, MAX_DATAGRAM, MAX_FRAGMENTS, TOKEN_BYTES,
    UPLOAD, UPLOAD_FRAGMENT_OFFSET, fragment,
};

use super::super::{Phase, RoomError, RoomState};

const SEATS: usize = 4;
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
}

#[derive(Default)]
pub(super) struct SpectateStats {
    pub rx: usize,
    pub tx: usize,
}

pub(super) struct SpectateHub {
    socket: Option<UdpSocket>,
    match_id: u64,
    members: [Option<Participant>; SEATS],
    source_sequences: [u32; SEATS],
    egress: Bandwidth,
    egress_cursor: usize,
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
            match_id: 0,
            members: std::array::from_fn(|_| None),
            source_sequences: [0; SEATS],
            egress: Bandwidth::new(Instant::now(), EGRESS_BURST, EGRESS_RATE),
            egress_cursor: 0,
            stats: SpectateStats::default(),
            stats_since: None,
        }
    }

    fn synchronize(&mut self, state: &RoomState) {
        let active = if state.phase == Phase::Playing {
            state.match_id
        } else {
            0
        };
        if self.match_id != active {
            self.match_id = active;
            self.members.fill_with(|| None);
            self.source_sequences.fill(0);
        }
        for (index, route) in self.members.iter_mut().enumerate() {
            let valid = route.as_ref().is_some_and(|route| {
                state
                    .members
                    .get(index)
                    .and_then(Option::as_ref)
                    .is_some_and(|member| {
                        member.id == route.member && member.connection == Some(route.connection)
                    })
            });
            if !valid {
                *route = None;
            } else if let Some(viewer) = route
                && viewer.target.is_some_and(|target| {
                    state
                        .members
                        .get(target.index)
                        .and_then(Option::as_ref)
                        .is_none_or(|member| member.id != target.member)
                })
            {
                viewer.target = None;
                viewer.sending = None;
                viewer.latest = None;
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
        let seat = state.connection_seat(connection).ok_or("SESSION")?;
        state.member_mut(seat).last_traffic = now;
        self.synchronize(state);
        let ["SPECTATE", version, match_id, target, generation] = *parts else {
            return Err("COMMAND");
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
        let target = if target == "0" {
            None
        } else {
            let target = state.parse_seat(target)?;
            if target == seat {
                return Err("SEAT");
            }
            state.members[target - 1].as_ref().map(|member| Target {
                index: target - 1,
                member: member.id,
            })
        };
        let port = self
            .socket
            .as_ref()
            .and_then(|socket| socket.local_addr().ok())
            .map(|address| address.port())
            .ok_or("SPECTATE_UNAVAILABLE")?;
        if self.members[seat - 1].is_none() {
            self.members[seat - 1] = Some(Participant {
                member: state.member(seat).id,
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
            });
        }
        let member = self.members[seat - 1].as_mut().unwrap();
        if generation < member.generation
            || (generation == member.generation && member.target != target)
        {
            return Err("INVALID");
        }
        if generation != member.generation || target != member.target {
            member.sending = None;
            member.latest = None;
        }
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

    pub(super) fn poll(
        &mut self,
        state: &RoomState,
        now: Instant,
    ) -> (bool, Option<SpectateStats>) {
        self.synchronize(state);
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
            if let Some(index) = self.lan_sender(packet, address, now) {
                self.receive(index, packet, now);
            }
        }
        for _ in 0..8 {
            if !self.send_fragments(state, now) {
                break;
            }
        }
        let pending = self
            .members
            .iter()
            .flatten()
            .any(|viewer| viewer.sending.is_some() || viewer.latest.is_some());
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
        if packet.first() != Some(&UPLOAD)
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
            self.publish(index, frame, now);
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
            // Complete an in-flight snapshot while retaining only the newest queued replacement.
            if viewer.sending.is_none() {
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
