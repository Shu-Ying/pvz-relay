use std::{
    collections::VecDeque,
    ptr, slice,
    sync::{
        Mutex,
        atomic::{AtomicU32, Ordering},
    },
    time::Duration,
};

use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use tokio::{
    sync::{Notify, mpsc, oneshot, watch},
    time::{Instant, sleep, sleep_until, timeout},
};
use tokio_tungstenite::tungstenite::{Bytes, Message};


use super::{
    net::{
        Code, Endpoint, INVALID_RESPONSE, SPECTATE_WRITE_TIMEOUT, ServerSocket, TIMEOUT, UNAVAILABLE,
        open_websocket, read_frame_with_timeout, read_message_with_timeout, send_message_with_timeout,
        send_with_timeout,
    },
    peer::Peer,
};

const PAYLOAD_LIMIT: usize = 32_956;
const WS_MESSAGE_LIMIT: usize = 64 * 1024;
const HEADER_BYTES: usize = 18;
const MAX_V2_QUEUE: usize = 128;
const MAX_V2_UPLOAD_QUEUE: usize = 16;
const MAX_V2_CONTROL_QUEUE: usize = 16;
const MAX_V2_UPLOAD_AGE: Duration = Duration::from_millis(750);
const TICKET_TIMEOUT: Duration = Duration::from_secs(5);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(8);
const READ_IDLE_TIMEOUT: Duration = Duration::from_secs(60);
const STABLE_CONNECTION: Duration = Duration::from_secs(10);
const FIRST_RETRY: Duration = Duration::from_millis(500);
const MAX_RETRY: Duration = Duration::from_secs(8);
pub(super) const DISABLED: Code = "SPECTATE_DISABLED";

pub(super) struct TicketRequest {
    pub match_id: u64,
    pub reply: oneshot::Sender<Result<String, Code>>,
}

#[derive(Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Request<'a> {
    Bind {
        ticket: &'a str,
        protocol_version: u32,
    },
    Watch { seat: u8, generation: u32 },
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Reply {
    Bound,
    Publish {
        max_bytes_per_sec: u64,
        max_fps: u32,
        max_frame_bytes: usize,
        recommended_interval_ms: u16,
    },
    Error {
        code: String,
    },
}

#[derive(Clone, Copy, Default, Eq, PartialEq)]
struct Session {
    match_id: u64,
    revision: u64,
}

#[derive(Clone, Copy, Eq, PartialEq)]
struct Target {
    seat: u8,
    generation: u32,
    epoch: u64,
    peer_id: u64,
}

impl Default for Target {
    fn default() -> Self {
        Self {
            seat: 0,
            generation: 1,
            epoch: 0,
            peer_id: 0,
        }
    }
}

#[derive(Clone, Copy, Default, Eq, PartialEq)]
struct Desire {
    session: Session,
    target: Target,
}

#[derive(Clone, Copy, Default)]
struct Limits {
    bytes_per_sec: u64,
    fps: u32,
    frame_bytes: usize,
    hint: u16,
}

impl Limits {
    fn new(bytes_per_sec: u64, fps: u32, frame_bytes: usize, hint: u16) -> Self {
        if fps == 0 || frame_bytes == 0 {
            return Self::default();
        }
        Self {
            bytes_per_sec,
            fps,
            frame_bytes: frame_bytes.min(PAYLOAD_LIMIT),
            hint,
        }
    }

    fn interval(self, bytes: usize) -> Duration {
        const NANOS_PER_SECOND: u64 = 1_000_000_000;
        // The game samples at the negotiated FPS; this socket only paces explicit byte budgets.
        if self.bytes_per_sec == 0 {
            return Duration::ZERO;
        }
        Duration::from_nanos((bytes as u64 * NANOS_PER_SECOND).div_ceil(self.bytes_per_sec))
    }
}

#[derive(Default)]
struct UploadProbe {
    level: usize,
    good: u8,
    cooldown: Option<Instant>,
}

impl UploadProbe {
    fn spacing(&self, limits: Limits) -> u16 {
        if limits.fps == 0 { return 0; }
        let base = (1000 / limits.fps) as u16;
        base.max(limits.hint).max([0, 50, 67, 100][self.level])
    }

    fn backoff(&mut self, now: Instant) {
        self.good = 0;
        if self.cooldown.is_none_or(|until| now >= until) {
            self.level = (self.level + 1).min(3);
            self.cooldown = Some(now + Duration::from_secs(1));
        }
    }

    fn pong(&mut self, now: Instant, rtt: Duration) {
        if rtt > Duration::from_millis(200) {
            self.backoff(now);
        } else if rtt < Duration::from_millis(120) {
            self.good += 1;
            if self.good == 5 {
                self.level = self.level.saturating_sub(1);
                self.good = 0;
            }
        } else {
            self.good = 0;
        }
    }
}

// Connection lifetime, independent of publishing/idle transitions.
#[derive(Default)]
struct PingProbe {
    serial: u64,
    pong_armed: bool,
    awaiting_echo: bool,
    pending: Option<Instant>,
}

impl PingProbe {
    fn ping(&mut self, now: Instant, active: bool) -> Bytes {
        self.serial = self.serial.wrapping_add(1);
        self.awaiting_echo = true;
        self.pending = active.then_some(now);
        self.serial.to_le_bytes().to_vec().into()
    }

    fn echo(&mut self, data: &[u8], now: Instant, pacing: &mut UploadProbe) {
        if !self.awaiting_echo || data != self.serial.to_le_bytes() {
            return;
        }
        self.awaiting_echo = false;
        self.pong_armed = true;
        if let Some(sent) = self.pending.take() {
            pacing.pong(now, now - sent);
        }
    }

    fn expire(&mut self, now: Instant, pacing: &mut UploadProbe) {
        // A late echo can still confirm support until the next ping replaces it.
        if self.pending.take().is_some() && self.pong_armed {
            pacing.backoff(now);
        }
    }

    fn observe_write(&mut self, now: Instant, elapsed: Duration, pacing: &mut UploadProbe) {
        if elapsed > Duration::from_millis(120) {
            pacing.backoff(now);
            self.pending = None;
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
struct Download {
    bytes: Bytes,
    epoch: u64,
    peer_id: u64,
}

#[derive(Default)]
struct Buffers {
    closed: bool,
    disabled: bool,
    connected: bool,
    reset_view: bool,
    spacing: u16,
    limits: Limits,
    upload: Option<Bytes>,
    download: Option<Download>,
    v2_control_upload: VecDeque<Bytes>,
    v2_upload: VecDeque<(Instant, Bytes)>,
    v2_download: VecDeque<Bytes>,
}

impl Buffers {
    fn disconnect(&mut self) {
        self.reset_view |= self.connected;
        self.connected = false;
        self.spacing = 0;
        self.limits = Limits::default();
        self.upload = None;
        self.download = None;
        self.v2_control_upload.clear();
        self.v2_upload.clear();
        self.v2_download.clear();
    }

    fn retain_v2_download_seat(&mut self, seat_1based: u8) {
        if seat_1based == 0 {
            self.v2_download.clear();
            return;
        }
        let expected = seat_1based - 1;
        self.v2_download.retain(|pkt| {
            crate::sync_v2::RelaySyncHeaderV2::parse(pkt)
                .is_ok_and(|hdr| hdr.seat_index() == expected)
        });
    }

    fn expire_v2_uploads(&mut self, now: Instant) -> bool {
        if self
            .v2_upload
            .front()
            .is_some_and(|(at, _)| now.saturating_duration_since(*at) > MAX_V2_UPLOAD_AGE)
        {
            self.v2_upload.clear();
            return true;
        }
        false
    }
}

pub(super) struct Spectate {
    // Mutations of the desired subscription and frame slots take the same lock.
    buffers: Mutex<Buffers>,
    desire: watch::Sender<Desire>,
    upload_available: Notify,
    v2_req_iframe: AtomicU32,
}

impl Default for Spectate {
    fn default() -> Self {
        Self {
            buffers: Mutex::default(),
            desire: watch::Sender::new(Desire::default()),
            upload_available: Notify::new(),
            v2_req_iframe: AtomicU32::new(0),
        }
    }
}

impl Spectate {
    fn update(&self, match_id: u64, seat: u8, generation: u32, epoch: u64, peer_id: u64) {
        let mut buffers = self.buffers.lock().unwrap();
        if buffers.closed || buffers.disabled {
            return;
        }
        let previous = *self.desire.borrow();
        let mut next = previous;
        if match_id != previous.session.match_id {
            next.session = Session {
                match_id,
                revision: previous.session.revision.wrapping_add(1),
            };
            buffers.disconnect();
        }
        next.target = if match_id == 0 {
            Target::default()
        } else {
            Target {
                seat: if generation == 0 || seat > 4 || peer_id == 0 { 0 } else { seat },
                generation: generation.max(1),
                epoch,
                peer_id,
            }
        };
        if next != previous {
            buffers.download = None;
            if next.target.seat != previous.target.seat {
                buffers.retain_v2_download_seat(next.target.seat);
            }
            self.desire.send_replace(next);
        }
    }

    pub(super) fn stop(&self) {
        let mut buffers = self.buffers.lock().unwrap();
        buffers.closed = true;
        buffers.disconnect();
    }

    fn set_connected(&self, session: Session, connected: bool) {
        let mut buffers = self.buffers.lock().unwrap();
        if !buffers.closed && self.desire.borrow().session == session {
            buffers.disconnect();
            buffers.connected = connected;
        }
    }

    fn set_limits(&self, session: Session, limits: Limits, spacing: u16) {
        let mut buffers = self.buffers.lock().unwrap();
        if buffers.connected && self.desire.borrow().session == session {
            buffers.limits = limits;
            buffers.spacing = spacing;
            if buffers
                .upload
                .as_ref()
                .is_some_and(|bytes| bytes.len() > limits.frame_bytes)
            {
                buffers.upload = None;
            }
        }
    }

    fn download(&self, session: Session, bytes: Bytes) {
        if crate::sync_v2::is_v2_frame_magic(&bytes) {
            let mut buffers = self.buffers.lock().unwrap();
            if buffers.connected && self.desire.borrow().session == session {
                if buffers.v2_download.len() >= MAX_V2_QUEUE {
                    buffers.v2_download.pop_front();
                }
                buffers.v2_download.push_back(bytes);
            }
            return;
        }
        if let Ok(req) = crate::sync_v2::ReqIframeV2::decode(&bytes) {
            let packed = (1u32 << 31)
                | (u32::from(req.seat_index & 0x03) << 16)
                | u32::from(req.expected_epoch);
            self.v2_req_iframe.store(packed, Ordering::Release);
            return;
        }
        let mut buffers = self.buffers.lock().unwrap();
        let desired = *self.desire.borrow();
        if buffers.connected && desired.session == session && matches_download(desired, &bytes) {
            buffers.download = Some(Download { bytes, epoch: desired.target.epoch, peer_id: desired.target.peer_id });
        }
    }

    async fn take_upload(
        &self,
        session: Session,
        v2_after: Instant,
        legacy_after: Instant,
    ) -> (Bytes, Duration, bool) {
        loop {
            let mut wait_until: Option<Instant> = None;
            {
                let mut buffers = self.buffers.lock().unwrap();
                if buffers.connected && self.desire.borrow().session == session {
                    if let Some(bytes) = buffers.v2_control_upload.pop_front() {
                        return (bytes, Duration::ZERO, false);
                    }
                    let now = Instant::now();
                    buffers.expire_v2_uploads(now);
                    if !buffers.v2_upload.is_empty() {
                        if now >= v2_after {
                            let (_, bytes) = buffers.v2_upload.pop_front().unwrap();
                            let interval = buffers.limits.interval(bytes.len());
                            return (bytes, interval, true);
                        }
                        wait_until = Some(v2_after);
                    } else if buffers.upload.is_some() {
                        if now >= legacy_after {
                            let bytes = buffers.upload.take().unwrap();
                            let interval = buffers.limits.interval(bytes.len());
                            return (bytes, interval, true);
                        }
                        wait_until = Some(legacy_after);
                    }
                }
            }
            if let Some(deadline) = wait_until {
                tokio::select! {
                    _ = sleep_until(deadline) => {}
                    _ = self.upload_available.notified() => {}
                }
            } else {
                self.upload_available.notified().await;
            }
        }
    }

    pub(super) async fn run(&self, address: &Endpoint, tickets: mpsc::Sender<TicketRequest>) {
        let mut desire = self.desire.subscribe();
        loop {
            let session = desire.borrow_and_update().session;
            if session.match_id == 0 {
                if desire.changed().await.is_err() {
                    return;
                }
                continue;
            }

            tokio::select! {
                biased;
                _ = desire.wait_for(|current| current.session != session) => {}
                () = self.run_match(address, &tickets, session) => {
                    let mut buffers = self.buffers.lock().unwrap();
                    buffers.disconnect();
                    buffers.disabled = true;
                    return;
                }
            }
        }
    }

    // Each retry needs a new ticket because the server consumes it on bind.
    async fn run_match(
        &self,
        address: &Endpoint,
        tickets: &mpsc::Sender<TicketRequest>,
        session: Session,
    ) {
        let mut retry = FIRST_RETRY;
        loop {
            let result = match connect(address, tickets, session.match_id).await {
                Ok(mut socket) => {
                    let established = Instant::now();
                    self.set_connected(session, true);
                    let result = self.stream(&mut socket, session).await;
                    self.set_connected(session, false);
                    if established.elapsed() >= STABLE_CONNECTION {
                        retry = FIRST_RETRY;
                    }
                    result
                }
                Err(error) => Err(error),
            };
            if result == Err(DISABLED) {
                return;
            }
            sleep(retry).await;
            retry = (retry * 2).min(MAX_RETRY);
        }
    }

    fn pop_v2_control(&self, session: Session) -> Option<Bytes> {
        let mut buffers = self.buffers.lock().unwrap();
        if buffers.connected && self.desire.borrow().session == session {
            return buffers.v2_control_upload.pop_front();
        }
        None
    }

    async fn stream(&self, socket: &mut ServerSocket, session: Session) -> Result<(), Code> {
        let mut desire = self.desire.subscribe();
        let mut watched = Target::default();
        let mut limits = Limits::default();
        let mut pacing = UploadProbe::default();
        let mut last_upload = Instant::now();
        let mut byte_deadline = last_upload;
        let mut next_ping = last_upload + Duration::from_secs(2);
        let mut probe = PingProbe::default();
        let mut read_deadline = Instant::now() + READ_IDLE_TIMEOUT;
        loop {
            // Drain priority v2 control frames (e.g. RC with hot cursor) before JSON Watch
            // so the server receives RC first and preserves hot delta resume.
            while let Some(ctrl) = self.pop_v2_control(session) {
                send_message_with_timeout(socket, Message::Binary(ctrl), SPECTATE_WRITE_TIMEOUT).await?;
            }
            let target = desire.borrow_and_update().target;
            if watched != target {
                send_with_timeout(
                    socket,
                    Request::Watch {
                        seat: target.seat,
                        generation: target.generation,
                    },
                    SPECTATE_WRITE_TIMEOUT,
                )
                .await?;
                watched = target;
            }
            let spacing = pacing.spacing(limits);
            self.set_limits(session, limits, spacing);
            let legacy_upload = byte_deadline.max(last_upload + Duration::from_millis(spacing.into()));
            let wake = probe.pending.map_or(next_ping, |sent| sent + Duration::from_millis(201));
            tokio::select! {
                _ = sleep_until(wake) => {
                    let now = Instant::now();
                    if probe.pending.is_some() {
                        probe.expire(now, &mut pacing);
                        continue;
                    }
                    let active = limits.fps != 0;
                    next_ping = now + Duration::from_millis(if active { 500 } else { 2000 });
                    send_message_with_timeout(socket, Message::Ping(probe.ping(now, active)), SPECTATE_WRITE_TIMEOUT).await?;
                }
                message = socket.next() => {
                    read_deadline = Instant::now() + READ_IDLE_TIMEOUT;
                    if let Some(Ok(Message::Pong(data))) = &message {
                        probe.echo(data, Instant::now(), &mut pacing);
                    }
                    match read_message_with_timeout(socket, message, SPECTATE_WRITE_TIMEOUT).await? {
                        Some(Message::Text(text)) => match parse_reply(&text)? {
                            Reply::Publish { max_bytes_per_sec, max_fps, max_frame_bytes, recommended_interval_ms } => {
                                let next = Limits::new(max_bytes_per_sec, max_fps, max_frame_bytes, recommended_interval_ms);
                                if (limits.fps == 0) != (next.fps == 0) {
                                    probe.pending = None;
                                    pacing = UploadProbe::default();
                                    let now = Instant::now();
                                    last_upload = now - Duration::from_secs(1);
                                    byte_deadline = now;
                                    next_ping = if next.fps == 0 { now + Duration::from_secs(2) } else { now };
                                }
                                limits = next;
                            }
                            Reply::Error { code } => return Err(side_error(&code)),
                            Reply::Bound => return Err(INVALID_RESPONSE),
                        },
                        Some(Message::Binary(bytes)) => self.download(session, bytes),
                        _ => {}
                    }
                }
                changed = desire.changed() => changed.map_err(|_| UNAVAILABLE)?,
                (frame, interval, counts_as_frame) = self.take_upload(session, byte_deadline, legacy_upload) => {
                    let sent_at = Instant::now();
                    if counts_as_frame {
                        last_upload = sent_at;
                    }
                    send_message_with_timeout(socket, Message::Binary(frame), SPECTATE_WRITE_TIMEOUT).await?;
                    let now = Instant::now();
                    if counts_as_frame {
                        byte_deadline = now + interval;
                        probe.observe_write(now, now - sent_at, &mut pacing);
                    }
                }
                _ = sleep_until(read_deadline) => return Err(TIMEOUT),
            }
        }
    }
}

fn matches_download(desired: Desire, frame: &[u8]) -> bool {
    (HEADER_BYTES + 1..=HEADER_BYTES + PAYLOAD_LIMIT).contains(&frame.len())
        && frame[0] == 1
        && frame[1..9] == desired.session.match_id.to_le_bytes()
        && desired.target.seat != 0
        && frame[9] == desired.target.seat
        && frame[10..14] == desired.target.generation.to_le_bytes()
        && frame[14..18] != [0; 4]
}

async fn connect(
    address: &Endpoint,
    tickets: &mpsc::Sender<TicketRequest>,
    match_id: u64,
) -> Result<ServerSocket, Code> {
    let ticket = timeout(TICKET_TIMEOUT, async {
        let (reply, result) = oneshot::channel();
        tickets
            .send(TicketRequest { match_id, reply })
            .await
            .map_err(|_| UNAVAILABLE)?;
        result.await.map_err(|_| UNAVAILABLE)?
    })
    .await
    .map_err(|_| TIMEOUT)??;
    timeout(CONNECT_TIMEOUT, bind(address, &ticket))
        .await
        .map_err(|_| TIMEOUT)?
}

async fn bind(address: &Endpoint, ticket: &str) -> Result<ServerSocket, Code> {
    let mut socket = open_websocket(address, "/spectate", WS_MESSAGE_LIMIT).await?;
    send_with_timeout(
        &mut socket,
        Request::Bind {
            ticket,
            protocol_version: super::net::VERSION,
        },
        SPECTATE_WRITE_TIMEOUT,
    )
    .await?;
    loop {
        let message = socket.next().await;
        if let Some(text) = read_frame_with_timeout(&mut socket, message, SPECTATE_WRITE_TIMEOUT).await? {
            return match parse_reply(&text)? {
                Reply::Bound => Ok(socket),
                Reply::Error { code } => Err(side_error(&code)),
                _ => Err(INVALID_RESPONSE),
            };
        }
    }
}

fn parse_reply(text: &str) -> Result<Reply, Code> {
    serde_json::from_str(text).map_err(|_| INVALID_RESPONSE)
}

pub(super) fn side_error(code: &str) -> Code {
    if code == DISABLED {
        DISABLED
    } else {
        UNAVAILABLE
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pvz_online_spectate_update(
    peer: *const Peer,
    match_id: u64,
    seat: u8,
    generation: u32,
    epoch: u64,
    peer_id: u64,
) {
    if let Some(peer) = unsafe { peer.as_ref() } {
        peer.spectate().update(match_id, seat, generation, epoch, peer_id);
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pvz_online_spectate_limits(
    peer: *const Peer,
    bytes: *mut u64,
    fps: *mut u32,
    frame: *mut usize,
    hint: *mut u16,
    spacing: *mut u16,
) -> bool {
    let Some(peer) = (unsafe { peer.as_ref() }) else {
        return false;
    };
    if bytes.is_null() || fps.is_null() || frame.is_null() || hint.is_null() || spacing.is_null() {
        return false;
    }
    let buffers = peer.spectate().buffers.lock().unwrap();
    unsafe {
        *bytes = buffers.limits.bytes_per_sec;
        *fps = buffers.limits.fps;
        *frame = buffers.limits.frame_bytes;
        *hint = buffers.limits.hint;
        *spacing = buffers.spacing;
    }
    buffers.connected
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pvz_online_spectate_send(
    peer: *const Peer,
    data: *const u8,
    len: usize,
) -> bool {
    let Some(peer) = (unsafe { peer.as_ref() }) else {
        return false;
    };
    if data.is_null() || len == 0 {
        return false;
    }
    let spectate = peer.spectate();
    {
        let mut buffers = spectate.buffers.lock().unwrap();
        if !buffers.connected || len > buffers.limits.frame_bytes {
            return false;
        }
        buffers.upload = Some(Bytes::copy_from_slice(unsafe {
            slice::from_raw_parts(data, len)
        }));
    }
    spectate.upload_available.notify_one();
    true
}

// Positive values contain one complete frame. Zero means no frame is queued.
// -1 indicates an invalid argument, and -2 means the server disabled spectating.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pvz_online_spectate_poll(
    peer: *const Peer,
    out: *mut u8,
    len: usize,
    epoch: *mut u64,
    peer_id: *mut u64,
) -> isize {
    let Some(peer) = (unsafe { peer.as_ref() }) else {
        return -1;
    };
    if out.is_null() || len == 0 || epoch.is_null() || peer_id.is_null() {
        return -1;
    }
    let mut buffers = peer.spectate().buffers.lock().unwrap();
    if buffers.disabled {
        return -2;
    }
    if std::mem::take(&mut buffers.reset_view) {
        return -3;
    }
    let Some(frame) = &buffers.download else {
        return 0;
    };
    if len < frame.bytes.len() {
        return -1;
    }
    unsafe {
        ptr::copy_nonoverlapping(frame.bytes.as_ptr(), out, frame.bytes.len());
        *epoch = frame.epoch;
        *peer_id = frame.peer_id;
    }
    let written = frame.bytes.len() as isize;
    buffers.download = None;
    written
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pvz_online_sync_v2_send(
    peer: *const Peer,
    data: *const u8,
    len: usize,
) -> bool {
    let Some(peer) = (unsafe { peer.as_ref() }) else {
        return false;
    };
    if data.is_null() || len == 0 || len > crate::sync_v2::MAX_WIRE_FRAME_BYTES {
        return false;
    }
    let slice = unsafe { slice::from_raw_parts(data, len) };
    if !crate::sync_v2::is_v2_wire_packet(slice) {
        return false;
    }
    let spectate = peer.spectate();
    {
        let mut buffers = spectate.buffers.lock().unwrap();
        if !buffers.connected {
            return false;
        }
        if crate::sync_v2::is_v2_control_magic(slice) {
            if let Ok(sub) = crate::sync_v2::CursorSubV2::decode(slice) {
                buffers.retain_v2_download_seat(sub.target_seat);
            }
            if buffers.v2_control_upload.len() >= MAX_V2_CONTROL_QUEUE {
                return false;
            }
            buffers.v2_control_upload.push_back(Bytes::copy_from_slice(slice));
        } else {
            let now = Instant::now();
            if buffers.expire_v2_uploads(now) || buffers.v2_upload.len() >= MAX_V2_UPLOAD_QUEUE {
                buffers.v2_upload.clear();
                return false;
            }
            buffers.v2_upload.push_back((now, Bytes::copy_from_slice(slice)));
        }
    }
    spectate.upload_available.notify_one();
    true
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pvz_online_sync_v2_poll(
    peer: *const Peer,
    out: *mut u8,
    len: usize,
) -> isize {
    let Some(peer) = (unsafe { peer.as_ref() }) else {
        return -1;
    };
    if out.is_null() || len == 0 {
        return -1;
    }
    let mut buffers = peer.spectate().buffers.lock().unwrap();
    if buffers.disabled {
        return -2;
    }
    let Some(front) = buffers.v2_download.front() else {
        return 0;
    };
    if len < front.len() {
        return -1;
    }
    let packet = buffers.v2_download.pop_front().unwrap();
    unsafe {
        ptr::copy_nonoverlapping(packet.as_ptr(), out, packet.len());
    }
    packet.len() as isize
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pvz_online_sync_v2_take_req_iframe(
    peer: *const Peer,
    seat_out: *mut u8,
    epoch_out: *mut u16,
) -> bool {
    let Some(peer) = (unsafe { peer.as_ref() }) else {
        return false;
    };
    let packed = peer.spectate().v2_req_iframe.swap(0, Ordering::AcqRel);
    if (packed & (1u32 << 31)) == 0 {
        return false;
    }
    if !seat_out.is_null() {
        unsafe { *seat_out = ((packed >> 16) & 0x03) as u8; }
    }
    if !epoch_out.is_null() {
        unsafe { *epoch_out = (packed & 0xFFFF) as u16; }
    }
    true
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pvz_online_sync_v2_subscribe(
    peer: *const Peer,
    target_seat: u8,
    switch_gen: u8,
    have_epoch: u16,
    have_seq: u32,
    flags: u16,
) -> bool {
    let encoded = crate::sync_v2::CursorSubV2 {
        target_seat,
        switch_gen,
        have_epoch,
        have_seq,
        flags,
    }
    .encode();
    unsafe { pvz_online_sync_v2_send(peer, encoded.as_ptr(), encoded.len()) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pvz_online_sync_v2_send_nack(
    peer: *const Peer,
    seat_index: u8,
    epoch_id: u16,
    last_good_seq: u32,
) -> bool {
    let encoded = crate::sync_v2::SyncNackV2 {
        seat_index,
        epoch_id,
        last_good_seq,
    }
    .encode();
    unsafe { pvz_online_sync_v2_send(peer, encoded.as_ptr(), encoded.len()) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_pongs_only_throttle_after_a_matching_echo_on_this_connection() {
        let limits = Limits::new(350000, 30, PAYLOAD_LIMIT, 0);
        let mut now = Instant::now();
        let mut probe = PingProbe::default();
        let mut pacing = UploadProbe::default();
        let ms = Duration::from_millis;
        for _ in 0..12 {
            probe.ping(now, true);
            probe.observe_write(now + ms(5), ms(5), &mut pacing);
            probe.echo(b"unrelated", now + ms(10), &mut pacing);
            probe.expire(now + ms(202), &mut pacing);
            assert!(!probe.pong_armed);
            assert_eq!(pacing.spacing(limits), 33);
            now += ms(500);
        }
        let id = probe.ping(now, true);
        probe.echo(&id, now + ms(10), &mut pacing);
        assert!(probe.pong_armed);
        probe.ping(now + ms(500), true);
        probe.echo(&id, now + ms(510), &mut pacing);
        probe.expire(now + ms(702), &mut pacing);
        assert_eq!(pacing.spacing(limits), 50);

        let mut reconnect = PingProbe::default();
        let mut fresh = UploadProbe::default();
        let id = reconnect.ping(now, true);
        reconnect.expire(now + ms(202), &mut fresh);
        assert_eq!(fresh.spacing(limits), 33);
        reconnect.observe_write(now + ms(325), ms(121), &mut fresh);
        assert_eq!(fresh.spacing(limits), 50);
        reconnect.echo(&id, now + ms(400), &mut fresh);
        assert!(reconnect.pong_armed);
    }

    #[test]
    fn upload_probe_cooldown_hysteresis_and_server_floor() {
        let mut probe = UploadProbe::default();
        let mut now = Instant::now();
        let limits = Limits::new(350000, 30, PAYLOAD_LIMIT, 0);
        assert_eq!(probe.spacing(limits), 33);
        assert_eq!(probe.spacing(Limits::new(0, 60, 100, 17)), 17);
        for expected in [50, 67, 100, 100] {
            probe.pong(now, Duration::from_millis(201));
            probe.backoff(now + Duration::from_millis(999));
            assert_eq!(probe.spacing(limits), expected);
            now += Duration::from_secs(1);
        }
        for expected in [67, 50, 33] {
            let old = probe.spacing(limits);
            for rtt in [119, 119, 119, 119, 120, 119, 119, 119, 119] {
                probe.pong(now, Duration::from_millis(rtt));
                assert_eq!(probe.spacing(limits), old);
            }
            probe.pong(now, Duration::from_millis(119));
            assert_eq!(probe.spacing(limits), expected);
        }
        assert_eq!(probe.spacing(Limits { hint: 90, ..limits }), 90);
        assert_eq!(probe.spacing(Limits::default()), 0);
    }

    fn frame(match_id: u64, seat: u8, generation: u32, sequence: u32) -> Bytes {
        let mut frame = vec![1];
        frame.extend_from_slice(&match_id.to_le_bytes());
        frame.push(seat);
        frame.extend_from_slice(&generation.to_le_bytes());
        frame.extend_from_slice(&sequence.to_le_bytes());
        frame.push(42);
        frame.into()
    }

    #[test]
    fn download_keeps_latest_frame_for_current_subscription_only() {
        let spectate = Spectate::default();
        spectate.update(8, 2, 10, 100, 200);
        let session = spectate.desire.borrow().session;
        spectate.set_connected(session, true);
        spectate.download(session, frame(8, 2, 10, 1));
        spectate.download(session, frame(8, 2, 10, 2));
        spectate.download(session, frame(9, 2, 10, 3));
        spectate.download(session, frame(8, 3, 10, 4));
        assert_eq!(
            spectate.buffers.lock().unwrap().download,
            Some(Download { bytes: frame(8, 2, 10, 2), epoch: 100, peer_id: 200 })
        );

        spectate.update(8, 3, 11, 101, 300);
        spectate.download(session, frame(8, 3, 10, 5));
        assert_eq!(spectate.buffers.lock().unwrap().download, None);

        spectate.download(session, frame(8, 3, 11, 6));
        spectate.update(8, 0, 12, 102, 0);
        spectate.download(session, frame(8, 3, 11, 7));
        assert_eq!(spectate.buffers.lock().unwrap().download, None);

        spectate.update(8, 3, 13, 103, 301);
        spectate.download(session, frame(8, 3, 11, 8));
        assert_eq!(spectate.buffers.lock().unwrap().download, None);
        spectate.download(session, frame(8, 3, 13, 9));
        assert_eq!(
            spectate.buffers.lock().unwrap().download,
            Some(Download { bytes: frame(8, 3, 13, 9), epoch: 103, peer_id: 301 })
        );

        spectate.update(0, 0, 0, 104, 0);
        spectate.update(8, 3, 14, 105, 301);
        let new_session = spectate.desire.borrow().session;
        spectate.set_connected(new_session, true);
        spectate.download(session, frame(8, 3, 14, 10));
        assert_eq!(spectate.buffers.lock().unwrap().download, None);
    }
}
