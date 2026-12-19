use std::{ptr, slice, sync::Mutex, time::Duration};

use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use tokio::{
    sync::{Notify, mpsc, oneshot, watch},
    time::{Instant, sleep, sleep_until, timeout},
};
use tokio_tungstenite::tungstenite::{Bytes, Message};


use super::{
    net::{
        Code, Endpoint, INVALID_RESPONSE, ServerSocket, TIMEOUT, UNAVAILABLE, open_websocket, read_frame,
        read_message, send, send_message,
    },
    peer::Peer,
};

const PAYLOAD_LIMIT: usize = 32_956;
const HEADER_BYTES: usize = 18;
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
    limits: Limits,
    upload: Option<Bytes>,
    download: Option<Download>,
}

impl Buffers {
    fn disconnect(&mut self) {
        self.connected = false;
        self.limits = Limits::default();
        self.upload = None;
        self.download = None;
    }
}

pub(super) struct Spectate {
    // Mutations of the desired subscription and frame slots take the same lock.
    buffers: Mutex<Buffers>,
    desire: watch::Sender<Desire>,
    upload_available: Notify,
}

impl Default for Spectate {
    fn default() -> Self {
        Self {
            buffers: Mutex::default(),
            desire: watch::Sender::new(Desire::default()),
            upload_available: Notify::new(),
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

    fn set_limits(&self, session: Session, limits: Limits) {
        let mut buffers = self.buffers.lock().unwrap();
        if buffers.connected && self.desire.borrow().session == session {
            buffers.limits = limits;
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
        let mut buffers = self.buffers.lock().unwrap();
        let desired = *self.desire.borrow();
        if buffers.connected && desired.session == session && matches_download(desired, &bytes) {
            buffers.download = Some(Download { bytes, epoch: desired.target.epoch, peer_id: desired.target.peer_id });
        }
    }

    async fn take_upload(&self, session: Session, after: Instant) -> (Bytes, Duration) {
        sleep_until(after).await;
        loop {
            {
                let mut buffers = self.buffers.lock().unwrap();
                if buffers.connected
                    && self.desire.borrow().session == session
                    && let Some(bytes) = buffers.upload.take()
                {
                    let interval = buffers.limits.interval(bytes.len());
                    return (bytes, interval);
                }
            }
            self.upload_available.notified().await;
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

    async fn stream(&self, socket: &mut ServerSocket, session: Session) -> Result<(), Code> {
        let mut desire = self.desire.subscribe();
        let mut watched = Target::default();
        let mut next_upload = Instant::now();
        let mut read_deadline = Instant::now() + READ_IDLE_TIMEOUT;
        loop {
            let target = desire.borrow_and_update().target;
            if watched != target {
                send(
                    socket,
                    Request::Watch {
                        seat: target.seat,
                        generation: target.generation,
                    },
                )
                .await?;
                watched = target;
            }
            tokio::select! {
                message = socket.next() => {
                    read_deadline = Instant::now() + READ_IDLE_TIMEOUT;
                    match read_message(socket, message).await? {
                        Some(Message::Text(text)) => match parse_reply(&text)? {
                            Reply::Publish { max_bytes_per_sec, max_fps, max_frame_bytes, recommended_interval_ms } => {
                                self.set_limits(session, Limits::new(max_bytes_per_sec, max_fps, max_frame_bytes, recommended_interval_ms));
                            }
                            Reply::Error { code } => return Err(side_error(&code)),
                            Reply::Bound => return Err(INVALID_RESPONSE),
                        },
                        Some(Message::Binary(bytes)) => self.download(session, bytes),
                        _ => {}
                    }
                }
                changed = desire.changed() => changed.map_err(|_| UNAVAILABLE)?,
                (frame, interval) = self.take_upload(session, next_upload) => {
                    send_message(socket, Message::Binary(frame)).await?;
                    next_upload = Instant::now() + interval;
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
    let mut socket = open_websocket(address, "/spectate", HEADER_BYTES + PAYLOAD_LIMIT).await?;
    send(
        &mut socket,
        Request::Bind {
            ticket,
            protocol_version: super::net::VERSION,
        },
    )
    .await?;
    loop {
        let message = socket.next().await;
        if let Some(text) = read_frame(&mut socket, message).await? {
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
) -> bool {
    let Some(peer) = (unsafe { peer.as_ref() }) else {
        return false;
    };
    if bytes.is_null() || fps.is_null() || frame.is_null() || hint.is_null() {
        return false;
    }
    let buffers = peer.spectate().buffers.lock().unwrap();
    unsafe {
        *bytes = buffers.limits.bytes_per_sec;
        *fps = buffers.limits.fps;
        *frame = buffers.limits.frame_bytes;
        *hint = buffers.limits.hint;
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

#[cfg(test)]
mod tests {
    use super::*;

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
