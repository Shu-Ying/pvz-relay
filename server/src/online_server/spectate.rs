use std::{
    array,
    io,
    pin::Pin,
    task::{Context, Poll},
    collections::{BTreeMap, VecDeque},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use futures_util::{Sink, SinkExt, Stream, StreamExt};
use serde::{Deserialize, Serialize};
use subtle::ConstantTimeEq;
use tokio::{
    io::{AsyncRead, AsyncWrite},
    net::tcp::OwnedWriteHalf,
    sync::{Notify, watch},
    time::{MissedTickBehavior, interval_at, sleep_until, timeout},
};
use tokio_tungstenite::{
    WebSocketStream,
    tungstenite::{Bytes, Error, Message},
};

use crate::spectate_wire::{MAX_FRAGMENT, MAX_FRAGMENTS};
use crate::room_service::{PARTNER_VIEWER_OFFSET, PLAYER_SEATS, VIEWER_SEATS, spectate_source};
use crate::sync_v2::{
    CursorSubV2, MAX_BUNDLE_BYTES, ReqIframeV2, SyncNackV2, is_v2_control_magic, is_v2_frame_magic,
};
use crate::sync_v2_cache::{
    CursorDispatch, IngestResult, RoomSyncV2Cache, SubToken, ViewerSyncCursor, ViewerTier,
    is_retrograde_switch_gen,
};

use super::spectate_budget::{Bucket, GlobalBudget, ViewerBudget, spectator_intervals};

pub(super) const FRAME_HEADER: usize = 18;
pub(super) const MAX_PAYLOAD: usize = MAX_FRAGMENT * MAX_FRAGMENTS;
pub(super) const MAX_WS_MESSAGE: usize = 64 * 1024;
const SEATS: usize = VIEWER_SEATS;
const TICKET_TTL: Duration = Duration::from_secs(10);
const BIND_TIMEOUT: Duration = Duration::from_secs(5);
const WRITE_TIMEOUT: Duration = Duration::from_millis(3000);
const IDLE_TIMEOUT: Duration = Duration::from_secs(60);
const PING_INTERVAL: Duration = Duration::from_secs(20);
const BUDGET_RETRY: Duration = Duration::from_millis(16);

#[cfg(target_os = "linux")]
fn limit_unsent(socket: &OwnedWriteHalf) {
    use std::os::fd::AsRawFd;
    static WARN: std::sync::Once = std::sync::Once::new();
    let bytes = 32768u32;
    // SAFETY: the socket and the u32 option remain live throughout setsockopt.
    let result = unsafe {
        libc::setsockopt(
            socket.as_ref().as_raw_fd(), libc::IPPROTO_TCP, libc::TCP_NOTSENT_LOWAT,
            std::ptr::from_ref(&bytes).cast(), size_of_val(&bytes) as libc::socklen_t,
        )
    };
    if result != 0 {
        let error = io::Error::last_os_error();
        WARN.call_once(|| eprintln!("WARN spectate TCP_NOTSENT_LOWAT: {error}"));
    }
}

// Only /spectate shares its write half for a readiness check before taking the
// mailbox. Never hold the mutex across an await or cancel a partially sent frame.
pub(super) enum SocketWriter {
    Plain(OwnedWriteHalf),
    Viewer(StallGuard<OwnedWriteHalf>),
}

impl SocketWriter {
    pub fn viewer(write: OwnedWriteHalf) -> Self {
        #[cfg(target_os = "linux")]
        limit_unsent(&write);
        Self::Viewer(StallGuard::new(write))
    }

    pub fn readiness(&self) -> Arc<Mutex<OwnedWriteHalf>> {
        let Self::Viewer(guard) = self else { unreachable!() };
        guard.inner.clone()
    }
}

pub(super) struct StallGuard<W> {
    inner: Arc<Mutex<W>>,
    deadline: Option<Pin<Box<tokio::time::Sleep>>>,
}

impl<W> StallGuard<W> {
    fn new(inner: W) -> Self {
        Self { inner: Arc::new(Mutex::new(inner)), deadline: None }
    }
}

impl<W: AsyncWrite + Unpin> AsyncWrite for StallGuard<W> {
    fn poll_write(mut self: Pin<&mut Self>, cx: &mut Context<'_>, data: &[u8]) -> Poll<io::Result<usize>> {
        let result = Pin::new(&mut *self.inner.lock().unwrap()).poll_write(cx, data);
        if result.is_ready() {
            self.deadline = None;
            return result;
        }
        let timer = self.deadline.get_or_insert_with(|| Box::pin(tokio::time::sleep(WRITE_TIMEOUT)));
        if timer.as_mut().poll(cx).is_ready() {
            eprintln!("pvz-relay-server spectate write_timeout");
            return Poll::Ready(Err(io::ErrorKind::TimedOut.into()));
        }
        Poll::Pending
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut *self.inner.lock().unwrap()).poll_flush(cx)
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut *self.inner.lock().unwrap()).poll_shutdown(cx)
    }
}

impl SocketWriter {
    fn writer(&mut self) -> Pin<&mut (dyn AsyncWrite + Send + Unpin)> {
        match self {
            Self::Plain(w) => Pin::new(w),
            Self::Viewer(w) => Pin::new(w),
        }
    }
}

impl AsyncWrite for SocketWriter {
    fn poll_write(mut self: Pin<&mut Self>, cx: &mut Context<'_>, data: &[u8]) -> Poll<io::Result<usize>> {
        self.writer().poll_write(cx, data)
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        self.writer().poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        self.writer().poll_shutdown(cx)
    }
}

#[derive(Clone, Copy, Default, Eq, PartialEq)]
pub(super) struct Attendance {
    pub match_id: u64,
    pub players: [Option<u64>; SEATS],
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Limits {
    pub publisher_bytes: u64,
    pub publisher_fps: u32,
    pub viewer_bytes: u64,
    pub global_bytes: u64,
}

impl Limits {
    pub fn max_frame_bytes(self) -> usize {
        [(self.publisher_bytes, 0), (self.viewer_bytes, FRAME_HEADER), (self.global_bytes, FRAME_HEADER)]
            .into_iter()
            .filter(|(rate, _)| *rate != 0)
            .map(|(rate, header)| rate.saturating_sub(header as u64))
            .fold(MAX_PAYLOAD as u64, u64::min) as usize
    }
}

pub(super) struct Service {
    hot: watch::Sender<(Limits, u16)>,
    tickets: Mutex<BTreeMap<u64, Ticket>>,
    global: Arc<Mutex<GlobalBudget>>,
}

struct Ticket {
    nonce: u128,
    expires: Instant,
    hub: Arc<Hub>,
    match_id: u64,
    seat: usize,
    connection: u64,
}

impl Service {
    #[cfg(test)]
    pub fn new(limits: Limits) -> Self {
        Self::with_budget(limits, Arc::new(Mutex::new(GlobalBudget::new(
            limits.global_bytes, limits.max_frame_bytes() + FRAME_HEADER, Instant::now(),
        ))))
    }

    pub fn with_budget(limits: Limits, global: Arc<Mutex<GlobalBudget>>) -> Self {
        let base = spectator_intervals(limits.publisher_fps)[0];
        Self { hot: watch::Sender::new((limits, base)), tickets: Mutex::default(), global }
    }

    pub fn refresh(&self, limits: Option<Limits>, hint: Option<u16>) {
        self.hot.send_if_modified(|state| {
            let next = (limits.unwrap_or(state.0), hint.unwrap_or(state.1));
            let changed = *state != next;
            *state = next;
            changed
        });
    }

    pub fn issue(
        &self,
        hub: Arc<Hub>,
        connection: u64,
        match_id: u64,
        now: Instant,
    ) -> Option<String> {
        let attendance = *hub.attendance.borrow();
        let seat = attendance
            .players
            .iter()
            .position(|id| *id == Some(connection))?;
        if match_id == 0 || attendance.match_id != match_id {
            return None;
        }
        let nonce = rand::random::<u128>();
        self.tickets.lock().unwrap().insert(
            connection,
            Ticket {
                nonce,
                expires: now + TICKET_TTL,
                hub,
                match_id,
                seat,
                connection,
            },
        );
        Some(format!("{connection:016x}{nonce:032x}"))
    }

    fn claim(&self, credential: &str, now: Instant) -> Option<Ticket> {
        if credential.len() != 48 || !credential.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return None;
        }
        let (connection, nonce) = credential.split_at(16);
        let connection = u64::from_str_radix(connection, 16).ok()?;
        let nonce = u128::from_str_radix(nonce, 16).ok()?;
        let mut tickets = self.tickets.lock().unwrap();
        let ticket = tickets.get(&connection)?;
        if !bool::from(ticket.nonce.to_le_bytes().ct_eq(&nonce.to_le_bytes()))
            || now >= ticket.expires
        {
            return None;
        }
        let ticket = tickets.remove(&connection)?;
        ticket.is_current().then_some(ticket)
    }

    pub fn sweep(&self, now: Instant) {
        self.tickets
            .lock()
            .unwrap()
            .retain(|_, ticket| ticket.expires > now);
    }
}

impl Ticket {
    fn is_current(&self) -> bool {
        let attendance = self.hub.attendance.borrow();
        self.match_id == attendance.match_id
            && attendance.players[self.seat] == Some(self.connection)
    }
}

pub(super) struct Hub {
    attendance: watch::Sender<Attendance>,
    room: Mutex<Room>,
}

struct Room {
    participants: [Option<Participant>; SEATS],
    coop_p1_control: [VecDeque<Bytes>; PLAYER_SEATS],
    next_sequence: u32,
    sync_v2: RoomSyncV2Cache,
}

struct Participant {
    id: u64,
    connection: u64,
    match_id: u64,
    target: Option<(usize, u32)>,
    demand: watch::Sender<bool>,
    mailbox: Arc<Mailbox>,
    v2_cursor: ViewerSyncCursor,
    v2_sub: Option<(u8, SubToken)>,
    last_switch_gen: u8,
    v2_control: VecDeque<Bytes>,
    v2_publisher: bool,
}

#[derive(Default)]
struct Mailbox {
    latest: Mutex<Option<Delivery>>,
    revision: std::sync::atomic::AtomicU64,
    changed: Notify,
}

impl Mailbox {
    fn reserve(&self, maximum: usize, allow: impl FnOnce(usize) -> bool) -> (Option<Delivery>, bool) {
        use std::sync::atomic::Ordering::Relaxed;
        let (pending, revision) = {
            let mut slot = self.latest.lock().unwrap();
            (slot.take(), self.revision.load(Relaxed))
        };
        let Some(frame) = pending else { return (None, false); };
        // A smaller hot frame limit must not cause infinite retries of an old oversized frame.
        if frame.frame.payload.len() > maximum { return (None, false); }
        if allow(FRAME_HEADER + frame.frame.payload.len()) {
            return (Some(frame), false);
        }
        let mut slot = self.latest.lock().unwrap();
        if slot.is_none() && revision == self.revision.load(Relaxed) {
            *slot = Some(frame);
        }
        (None, slot.is_some())
    }
}

struct Frame {
    match_id: u64,
    source: u8,
    sequence: u32,
    payload: Bytes,
}

struct Delivery {
    frame: Arc<Frame>,
    generation: u32,
}

struct Session {
    ticket: Ticket,
    id: u64,
    demand: watch::Receiver<bool>,
    mailbox: Arc<Mailbox>,
}

impl Hub {
    pub fn new() -> Self {
        Self {
            attendance: watch::Sender::new(Attendance::default()),
            room: Mutex::new(Room {
                participants: array::from_fn(|_| None),
                coop_p1_control: array::from_fn(|_| VecDeque::new()),
                next_sequence: 0,
                sync_v2: RoomSyncV2Cache::new(),
            }),
        }
    }

    pub fn set_attendance(&self, attendance: Attendance) {
        let mut match_changed = false;
        let mut prev_players = [None; VIEWER_SEATS];
        self.attendance.send_if_modified(|previous| {
            if *previous == attendance {
                return false;
            }
            match_changed = previous.match_id != attendance.match_id || attendance.match_id == 0;
            prev_players = previous.players;
            *previous = attendance;
            true
        });
        if match_changed {
            let now = Instant::now();
            let mut room = self.room.lock().unwrap();
            for seat in 0..room.participants.len() {
                let keep = attendance.match_id != 0
                    && room.participants[seat]
                        .as_ref()
                        .is_some_and(|p| p.matches(seat, attendance));
                if !keep {
                    room.detach_participant_sub(seat, now);
                    if let Some(participant) = room.participants[seat].as_mut() {
                        participant.v2_control.clear();
                        participant.v2_publisher = false;
                    }
                } else if let Some(participant) = room.participants[seat].as_mut() {
                    participant.v2_cursor.needs_resync = true;
                    participant.v2_cursor.last_epoch = 0;
                    participant.v2_cursor.last_sent_seq = 0;
                    participant.v2_control.clear();
                }
            }
            room.sync_v2.reset_publish_state_all();
            for ctrl in &mut room.coop_p1_control {
                ctrl.clear();
            }
            room.refresh_demand(attendance);
        } else if prev_players != attendance.players {
            let now = Instant::now();
            let mut room = self.room.lock().unwrap();
            let mut cleared_publishers = [false; PLAYER_SEATS];
            for idx in 0..room.participants.len() {
                if prev_players[idx] == attendance.players[idx] {
                    continue;
                }
                if prev_players[idx].is_some() {
                    room.detach_participant_sub(idx, now);
                    if let Some(participant) = room.participants[idx].as_mut()
                        && !participant.matches(idx, attendance)
                    {
                        participant.v2_control.clear();
                        participant.v2_publisher = false;
                    }
                }
                if idx < PLAYER_SEATS
                    && prev_players[idx].is_some()
                    && attendance.players[idx].is_none()
                {
                    if let Some(cache) = room.sync_v2.seat_mut(idx) {
                        cache.clear_publish_state();
                    }
                    room.coop_p1_control[idx].clear();
                    cleared_publishers[idx] = true;
                }
            }
            if cleared_publishers.iter().any(|&c| c) {
                for viewer_idx in 0..room.participants.len() {
                    let targeting_cleared = room.participants[viewer_idx]
                        .as_ref()
                        .and_then(|v| v.v2_cursor.target_seat)
                        .is_some_and(|target| {
                            usize::from(target) < PLAYER_SEATS
                                && cleared_publishers[usize::from(target)]
                        });
                    if targeting_cleared {
                        if let Some(viewer) = room.participants[viewer_idx].as_mut() {
                            viewer.v2_cursor.needs_resync = true;
                            viewer.v2_cursor.last_epoch = 0;
                            viewer.v2_cursor.last_sent_seq = 0;
                            viewer.mailbox.changed.notify_one();
                        }
                    }
                }
            }
            room.refresh_demand(attendance);
        }
    }

    #[cfg(test)]
    pub fn ingest_v2_shared(&self, seat: usize, payload: Bytes, now: Instant) -> Option<ReqIframeV2> {
        self.ingest_v2_shared_inner(seat, payload, now, false)
    }

    pub fn ingest_v2_shared_demanded(&self, seat: usize, payload: Bytes, now: Instant) -> Option<ReqIframeV2> {
        self.ingest_v2_shared_inner(seat, payload, now, true)
    }

    fn ingest_v2_shared_inner(
        &self,
        seat: usize,
        payload: Bytes,
        now: Instant,
        require_demand: bool,
    ) -> Option<ReqIframeV2> {
        let mut room = self.room.lock().unwrap();
        let attendance = *self.attendance.borrow();
        let Some(cache) = room.sync_v2.seat_mut(seat) else {
            return None;
        };
        let result = if require_demand {
            cache.ingest_if_demanded(payload, now)
        } else {
            cache.ingest(payload, now)
        };
        match result {
            IngestResult::AcceptedIFrame | IngestResult::AcceptedPFrame => {
                if matches!(result, IngestResult::AcceptedIFrame)
                    && let Some(ctrl) = room.coop_p1_control.get_mut(seat)
                {
                    ctrl.clear();
                }
                for (idx, viewer) in room.participants.iter().enumerate() {
                    if let Some(viewer) = viewer
                        && viewer.matches(idx, attendance)
                        && viewer.v2_cursor.target_seat == Some(seat as u8)
                    {
                        viewer.mailbox.changed.notify_one();
                    }
                }
                None
            }
            IngestResult::BrokenChain { req_iframe } => req_iframe,
            IngestResult::RejectedInvalid | IngestResult::RejectedNoDemand => None,
        }
    }

    pub fn register_coop_v2_subscriber(&self, seat: usize, now: Instant) -> Option<(SubToken, Option<ReqIframeV2>)> {
        let mut room = self.room.lock().unwrap();
        let (token, req) = room.sync_v2.seat_mut(seat)?.subscribe(now);
        if let Some(req) = req {
            room.enqueue_req_iframe(seat, req, true);
        }
        Some((token, req))
    }

    pub fn unregister_coop_v2_subscriber(&self, seat: usize, token: SubToken, now: Instant) {
        let mut room = self.room.lock().unwrap();
        if let Some(c) = room.sync_v2.seat_mut(seat) {
            c.unsubscribe(token, now);
        }
    }

    pub fn clear_coop_publish_state(&self, seat: usize) {
        let mut room = self.room.lock().unwrap();
        if seat < PLAYER_SEATS
            && !room.participants[seat].as_ref().is_some_and(|p| p.v2_publisher)
            && let Some(c) = room.sync_v2.seat_mut(seat)
        {
            c.clear_publish_state();
        }
    }

    pub fn pop_coop_p1_v2_control(&self, seat: usize) -> Option<Bytes> {
        let mut room = self.room.lock().unwrap();
        room.coop_p1_control.get_mut(seat)?.pop_front()
    }

    #[cfg(test)]
    pub fn seat_subscriber_count(&self, seat: usize) -> usize {
        self.room
            .lock()
            .unwrap()
            .sync_v2
            .seat(seat)
            .map_or(0, crate::sync_v2_cache::SeatSyncCache::subscriber_count)
    }

    #[cfg(test)]
    pub fn seat_has_anchor(&self, seat: usize) -> bool {
        self.room
            .lock()
            .unwrap()
            .sync_v2
            .seat(seat)
            .is_some_and(crate::sync_v2_cache::SeatSyncCache::has_anchor)
    }

    pub fn apply_coop_v2_nack(&self, seat: usize, nack: SyncNackV2, cursor: &mut ViewerSyncCursor) {
        let room = self.room.lock().unwrap();
        if let Some(cache) = room.sync_v2.seat(seat) {
            cursor.apply_nack(nack, cache);
        }
    }

    pub fn apply_coop_v2_cursor_sub(&self, sub: CursorSubV2, cursor: &mut ViewerSyncCursor) {
        let room = self.room.lock().unwrap();
        let cache = (sub.target_seat >= 1)
            .then(|| room.sync_v2.seat((sub.target_seat - 1) as usize))
            .flatten();
        cursor.apply_cursor_sub(sub, cache);
    }

    pub fn has_coop_v2_pending(&self, seat: usize, cursor: &ViewerSyncCursor) -> bool {
        let room = self.room.lock().unwrap();
        room.sync_v2
            .seat(seat)
            .is_some_and(|cache| cursor.has_pending_frames(cache))
    }

    #[cfg(test)]
    pub fn poll_coop_v2(&self, seat: usize, cursor: &mut ViewerSyncCursor) -> CursorDispatch {
        let room = self.room.lock().unwrap();
        let Some(cache) = room.sync_v2.seat(seat) else {
            return CursorDispatch::Idle;
        };
        cursor.next_dispatch(cache, true, MAX_BUNDLE_BYTES, |_| true)
    }

    pub fn poll_coop_v2_bounded(
        &self,
        seat: usize,
        cursor: &mut ViewerSyncCursor,
        max_packet_bytes: usize,
        allow_bytes: impl FnMut(usize) -> bool,
    ) -> (CursorDispatch, bool) {
        let room = self.room.lock().unwrap();
        let Some(cache) = room.sync_v2.seat(seat) else {
            return (CursorDispatch::Idle, false);
        };
        cursor.next_dispatch_enforced(cache, true, MAX_BUNDLE_BYTES, max_packet_bytes, allow_bytes)
    }

    fn bind(ticket: Ticket, id: u64) -> Option<Session> {
        let (sender, demand) = watch::channel(false);
        let mailbox = Arc::new(Mailbox::default());
        {
            let mut room = ticket.hub.room.lock().unwrap();
            if !ticket.is_current() {
                return None;
            }
            // Atomically release any active subscription owned by the replaced participant
            // before overwriting the slot so old Session::drop cannot leak subscriber counts.
            room.detach_participant_sub(ticket.seat, Instant::now());
            let tier = if ticket.seat >= PARTNER_VIEWER_OFFSET {
                ViewerTier::CoopPartner
            } else {
                ViewerTier::Spectator
            };
            room.participants[ticket.seat] = Some(Participant {
                id,
                connection: ticket.connection,
                match_id: ticket.match_id,
                target: None,
                demand: sender,
                mailbox: Arc::clone(&mailbox),
                v2_cursor: ViewerSyncCursor::new(tier),
                v2_sub: None,
                last_switch_gen: 0,
                v2_control: VecDeque::new(),
                v2_publisher: false,
            });
            room.refresh_demand(*ticket.hub.attendance.borrow());
        }
        Some(Session {
            ticket,
            id,
            demand,
            mailbox,
        })
    }
}

impl Room {
    fn detach_participant_sub(&mut self, seat: usize, now: Instant) {
        if let Some(member) = self.participants[seat].as_mut()
            && let Some((old_idx, token)) = member.v2_sub.take()
            && let Some(cache) = self.sync_v2.seat_mut(usize::from(old_idx))
        {
            cache.unsubscribe(token, now);
        }
    }

    fn enqueue_req_iframe(&mut self, seat: usize, req: ReqIframeV2, force_spectate_slot: bool) {
        if seat >= PLAYER_SEATS {
            return;
        }
        let encoded = Bytes::from(req.encode().to_vec());
        if let Some(pub_slot) = self.participants[seat].as_mut()
            && (force_spectate_slot || pub_slot.v2_publisher)
        {
            if pub_slot.v2_control.len() >= 4 {
                pub_slot.v2_control.pop_front();
            }
            pub_slot.v2_control.push_back(encoded.clone());
            pub_slot.mailbox.changed.notify_one();
        }
        let coop_ctrl = &mut self.coop_p1_control[seat];
        if coop_ctrl.len() >= 4 {
            coop_ctrl.pop_front();
        }
        coop_ctrl.push_back(encoded);
    }

    fn refresh_demand(&self, attendance: Attendance) {
        for (seat, source) in self.participants.iter().enumerate() {
            let Some(source) = source else { continue };
            let demand = source.matches(seat, attendance)
                && self.participants.iter().enumerate().any(|(index, viewer)| {
                    viewer.as_ref().is_some_and(|viewer| {
                        viewer.matches(index, attendance)
                            && viewer.target.is_some_and(|(target, _)| target == seat)
                    })
                });
            source.demand.send_if_modified(|value| {
                if *value == demand {
                    return false;
                }
                *value = demand;
                true
            });
        }
    }
}

impl Participant {
    fn matches(&self, seat: usize, attendance: Attendance) -> bool {
        self.match_id == attendance.match_id && attendance.players[seat] == Some(self.connection)
    }
}

impl Session {
    #[cfg(test)]
    fn watch(&self, seat: u8, generation: u32) -> bool {
        self.watch_with_cursor(seat, generation, 0, 0, 0, Instant::now())
    }

    fn watch_with_cursor_inner(
        &self,
        seat: u8,
        generation: u32,
        have_epoch: u16,
        have_seq: u32,
        switch_gen: u8,
        now: Instant,
    ) -> WatchOutcome {
        let Ok(source) = spectate_source(self.ticket.seat, usize::from(seat)) else {
            return WatchOutcome::Invalid;
        };
        if source.is_some() && generation == 0 {
            return WatchOutcome::Invalid;
        }
        let target = source.map(|index| (index, generation));
        let mut room = self.ticket.hub.room.lock().unwrap();
        let (prev_v2_seat, prev_switch_gen) = match room.participants[self.ticket.seat]
            .as_ref()
            .filter(|viewer| viewer.id == self.id)
        {
            Some(viewer) => (viewer.v2_cursor.target_seat, viewer.last_switch_gen),
            None => return WatchOutcome::Invalid,
        };
        if switch_gen != 0 && is_retrograde_switch_gen(prev_switch_gen, switch_gen) {
            return WatchOutcome::IgnoredStale;
        }
        let new_v2_seat = source.map(|index| index as u8);
        if prev_v2_seat != new_v2_seat {
            room.detach_participant_sub(self.ticket.seat, now);
            if let Some(new_idx) = new_v2_seat
                && let Some(cache) = room.sync_v2.seat_mut(usize::from(new_idx))
            {
                let (token, req) = cache.subscribe(now);
                if let Some(viewer) = room.participants[self.ticket.seat].as_mut() {
                    viewer.v2_sub = Some((new_idx, token));
                }
                if let Some(req) = req {
                    let force = switch_gen != 0 || have_epoch != 0 || have_seq != 0;
                    room.enqueue_req_iframe(usize::from(new_idx), req, force);
                }
            }
        }
        // If a legacy JSON Watch (switch_gen=0, have_epoch=0, have_seq=0) arrives for
        // the same seat already configured by a v2 CursorSub, preserve the hot v2 cursor.
        let preserve_v2_cursor = prev_v2_seat == new_v2_seat
            && prev_v2_seat.is_some()
            && switch_gen == 0
            && have_epoch == 0
            && have_seq == 0
            && prev_switch_gen != 0;
        if !preserve_v2_cursor {
            let sub = CursorSubV2 {
                target_seat: new_v2_seat.map_or(0, |idx| idx + 1),
                switch_gen,
                have_epoch,
                have_seq,
                flags: 0,
            };
            let target_cache = new_v2_seat.and_then(|idx| room.sync_v2.seat(usize::from(idx)));
            let mut next_cursor = room.participants[self.ticket.seat].as_ref().unwrap().v2_cursor.clone();
            next_cursor.apply_cursor_sub(sub, target_cache);
            let viewer = room.participants[self.ticket.seat].as_mut().unwrap();
            viewer.v2_cursor = next_cursor;
        }
        let viewer = room.participants[self.ticket.seat].as_mut().unwrap();
        if switch_gen != 0 {
            viewer.last_switch_gen = switch_gen;
        }
        if viewer.target != target {
            viewer.target = target;
            let mut latest = viewer.mailbox.latest.lock().unwrap();
            viewer.mailbox.revision.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            *latest = None;
            drop(latest);
        }
        viewer.mailbox.changed.notify_one();
        room.refresh_demand(*self.ticket.hub.attendance.borrow());
        WatchOutcome::Applied
    }

    fn watch_with_cursor(&self, seat: u8, generation: u32, have_epoch: u16, have_seq: u32, switch_gen: u8, now: Instant) -> bool {
        !matches!(
            self.watch_with_cursor_inner(seat, generation, have_epoch, have_seq, switch_gen, now),
            WatchOutcome::Invalid
        )
    }

    fn handle_v2_cursor_sub(&self, sub: CursorSubV2, now: Instant) -> bool {
        let generation = {
            let room = self.ticket.hub.room.lock().unwrap();
            room.participants[self.ticket.seat]
                .as_ref()
                .filter(|v| v.id == self.id)
                .and_then(|v| v.target.map(|(_, g)| g))
                .unwrap_or(1)
        };
        matches!(
            self.watch_with_cursor_inner(
                sub.target_seat,
                generation,
                sub.have_epoch,
                sub.have_seq,
                sub.switch_gen,
                now,
            ),
            WatchOutcome::Applied
        )
    }

    fn handle_v2_nack(&self, nack: SyncNackV2) {
        let mut room = self.ticket.hub.room.lock().unwrap();
        let Some(mut cursor) = room.participants[self.ticket.seat]
            .as_ref()
            .filter(|v| v.id == self.id)
            .map(|v| v.v2_cursor.clone())
        else {
            return;
        };
        if let Some(cache) = room.sync_v2.seat(usize::from(nack.seat_index)) {
            cursor.apply_nack(nack, cache);
        }
        if let Some(viewer) = room.participants[self.ticket.seat].as_mut() {
            viewer.v2_cursor = cursor;
            viewer.mailbox.changed.notify_one();
        }
    }

    fn publish_v2(&self, payload: Bytes, now: Instant) {
        let source = self.ticket.seat;
        if source >= PLAYER_SEATS {
            return;
        }
        let mut room = self.ticket.hub.room.lock().unwrap();
        let attendance = *self.ticket.hub.attendance.borrow();
        if !room.participants[source]
            .as_ref()
            .is_some_and(|member| member.id == self.id && member.matches(source, attendance))
        {
            return;
        }
        if let Some(publisher) = room.participants[source].as_mut() {
            publisher.v2_publisher = true;
        }
        let Some(cache) = room.sync_v2.seat_mut(source) else {
            return;
        };
        match cache.ingest_if_demanded(payload, now) {
            IngestResult::AcceptedIFrame | IngestResult::AcceptedPFrame => {
                for (seat, viewer) in room.participants.iter().enumerate() {
                    if let Some(viewer) = viewer
                        && viewer.matches(seat, attendance)
                        && viewer.v2_cursor.target_seat == Some(source as u8)
                    {
                        viewer.mailbox.changed.notify_one();
                    }
                }
            }
            IngestResult::BrokenChain { req_iframe: Some(req) } => {
                if let Some(publisher) = room.participants[source].as_mut() {
                    publisher.v2_control.push_back(Bytes::from(req.encode().to_vec()));
                    publisher.mailbox.changed.notify_one();
                }
            }
            IngestResult::BrokenChain { req_iframe: None }
            | IngestResult::RejectedInvalid
            | IngestResult::RejectedNoDemand => {}
        }
    }

    fn pop_v2_control(&self) -> Option<Bytes> {
        let mut room = self.ticket.hub.room.lock().unwrap();
        room.participants[self.ticket.seat]
            .as_mut()
            .filter(|m| m.id == self.id)
            .and_then(|m| m.v2_control.pop_front())
    }

    #[cfg(test)]
    fn poll_v2(&self, allow_bytes: impl FnMut(usize) -> bool) -> CursorDispatch {
        self.poll_v2_bounded(MAX_BUNDLE_BYTES, allow_bytes).0
    }

    fn poll_v2_bounded(
        &self,
        max_packet_bytes: usize,
        allow_bytes: impl FnMut(usize) -> bool,
    ) -> (CursorDispatch, bool) {
        let mut room = self.ticket.hub.room.lock().unwrap();
        let Some(mut cursor) = room.participants[self.ticket.seat]
            .as_ref()
            .filter(|v| v.id == self.id)
            .map(|v| v.v2_cursor.clone())
        else {
            return (CursorDispatch::Idle, false);
        };
        let Some(target_idx) = cursor.target_seat else {
            return (CursorDispatch::Idle, false);
        };
        let Some(cache) = room.sync_v2.seat(usize::from(target_idx)) else {
            return (CursorDispatch::Idle, false);
        };
        let (dispatch, has_more) = cursor.next_dispatch_enforced(
            cache,
            true,
            MAX_BUNDLE_BYTES,
            max_packet_bytes,
            allow_bytes,
        );
        if let Some(viewer) = room.participants[self.ticket.seat].as_mut() {
            viewer.v2_cursor = cursor;
        }
        (dispatch, has_more)
    }

    fn publish(&self, payload: Bytes) {
        let mut room = self.ticket.hub.room.lock().unwrap();
        let attendance = *self.ticket.hub.attendance.borrow();
        let source = self.ticket.seat;
        if source >= PLAYER_SEATS {
            return;
        }
        if !room.participants[source].as_ref().is_some_and(|member| {
            member.id == self.id && member.matches(source, attendance) && *member.demand.borrow()
        }) {
            return;
        }
        room.next_sequence = room.next_sequence.wrapping_add(1).max(1);
        let frame = Arc::new(Frame {
            match_id: self.ticket.match_id,
            source: (source + 1) as u8,
            sequence: room.next_sequence,
            payload,
        });
        for (seat, viewer) in room.participants.iter().enumerate() {
            let Some(viewer) = viewer
                .as_ref()
                .filter(|viewer| viewer.matches(seat, attendance))
            else {
                continue;
            };
            if let Some((target, generation)) = viewer.target
                && target == source
            {
                *viewer.mailbox.latest.lock().unwrap() = Some(Delivery {
                    frame: Arc::clone(&frame),
                    generation,
                });
                viewer.mailbox.changed.notify_one();
            }
        }
    }

    async fn wait_revoked(&self) {
        let mut changes = self.ticket.hub.attendance.subscribe();
        while self.ticket.is_current() && changes.changed().await.is_ok() {}
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let mut room = self.ticket.hub.room.lock().unwrap();
        let matches_self = room.participants[self.ticket.seat]
            .as_ref()
            .is_some_and(|member| member.id == self.id);
        if matches_self {
            let now = Instant::now();
            room.detach_participant_sub(self.ticket.seat, now);
            room.participants[self.ticket.seat] = None;
            if self.ticket.seat < PLAYER_SEATS
                && let Some(cache) = room.sync_v2.seat_mut(self.ticket.seat)
            {
                // Preserve live independent 2P and spectator subscriptions when the publisher drops.
                cache.clear_publish_state();
            }
            room.refresh_demand(*self.ticket.hub.attendance.borrow());
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum WatchOutcome {
    Applied,
    IgnoredStale,
    Invalid,
}

impl Delivery {
    fn into_message(self) -> Message {
        // generation is private to this viewer. Tungstenite needs one contiguous
        // message, so copy shared Bytes directly into the final send buffer once.
        let mut bytes = Vec::with_capacity(FRAME_HEADER + self.frame.payload.len());
        bytes.push(1);
        bytes.extend_from_slice(&self.frame.match_id.to_le_bytes());
        bytes.push(self.frame.source);
        bytes.extend_from_slice(&self.generation.to_le_bytes());
        bytes.extend_from_slice(&self.frame.sequence.to_le_bytes());
        bytes.extend_from_slice(&self.frame.payload);
        Message::Binary(bytes.into())
    }
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
enum Request {
    Bind {
        ticket: String,
        #[serde(default)]
        protocol_version: Option<u32>,
    },
    Watch {
        seat: u8,
        generation: u32,
        #[serde(default)]
        have_epoch: u16,
        #[serde(default)]
        have_seq: u32,
        #[serde(default)]
        switch_gen: u8,
    },
}

#[derive(Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Reply {
    Bound,
    Error {
        code: &'static str,
    },
    Publish {
        max_bytes_per_sec: u64,
        max_fps: u32,
        max_frame_bytes: usize,
        recommended_interval_ms: u16,
    },
}

impl Reply {
    fn message(&self) -> Message {
        Message::Text(
            serde_json::to_string(self)
                .expect("serializable spectate message")
                .into(),
        )
    }
}

pub(super) async fn serve<S: AsyncRead + AsyncWrite + Unpin>(
    mut ws: WebSocketStream<S>,
    id: u64,
    service: &Service,
    min_protocol: u32,
    ready: Arc<Mutex<OwnedWriteHalf>>,
) {
    let Ok(Some(Ok(Message::Text(text)))) = timeout(BIND_TIMEOUT, ws.next()).await else {
        return;
    };
    if text.len() > 512 {
        return;
    }
    let session = match serde_json::from_str(&text) {
        Ok(Request::Bind {
            protocol_version, ..
        }) if min_protocol > 0 && protocol_version.is_none_or(|version| version < min_protocol) => {
            let _ = write(
                &mut ws,
                Reply::Error {
                    code: "VERSION_OUTDATED",
                }
                .message(),
            )
            .await;
            return;
        }
        Ok(Request::Bind { ticket, .. }) => service
            .claim(&ticket, Instant::now())
            .and_then(|ticket| Hub::bind(ticket, id)),
        _ => None,
    };
    let Some(session) = session else {
        let _ = write(
            &mut ws,
            Reply::Error {
                code: "SPECTATE_TICKET",
            }
            .message(),
        )
        .await;
        return;
    };
    if !write(&mut ws, Reply::Bound.message()).await {
        return;
    }
    let (writer, reader) = ws.split();
    let pong_ready = Notify::new();
    tokio::select! {
        _ = session.wait_revoked() => {},
        _ = read_side(reader, &session, service, &pong_ready) => {},
        _ = write_side(writer, &session, service, &pong_ready, || {
            std::future::poll_fn(|cx| ready.lock().unwrap().as_ref().poll_write_ready(cx))
        }) => {},
    }
}

async fn read_side(
    mut reader: impl Stream<Item = Result<Message, Error>> + Unpin,
    session: &Session,
    service: &Service,
    pong_ready: &Notify,
) {
    let mut limits = service.hot.borrow().0;
    let mut budget = Bucket::new(
        limits.publisher_bytes,
        limits.max_frame_bytes(),
        Instant::now(),
    );
    // Allow one frame of scheduling jitter without lowering the sustained limit.
    let mut frames = Bucket::new(u64::from(limits.publisher_fps), 2, Instant::now());
    let mut window = Instant::now();
    let mut total_count = 0usize;
    let mut control_count = 0usize;
    while let Ok(Some(Ok(frame))) = timeout(IDLE_TIMEOUT, reader.next()).await {
        let now = Instant::now();
        let next = service.hot.borrow().0;
        if limits != next {
            limits = next;
            budget = Bucket::new(limits.publisher_bytes, limits.max_frame_bytes(), now);
            frames = Bucket::new(u64::from(limits.publisher_fps), 2, now);
        }
        if now.saturating_duration_since(window) >= Duration::from_secs(1) {
            window = now;
            total_count = 0;
            control_count = 0;
        }
        total_count += 1;
        if total_count > 512 {
            return;
        }
        match frame {
            Message::Binary(payload) => {
                if is_v2_frame_magic(&payload) {
                    if payload.len() <= crate::sync_v2::MAX_WIRE_FRAME_BYTES
                        && budget.allows(payload.len(), now)
                        && frames.allows(1, now)
                    {
                        budget.take(payload.len());
                        frames.take(1);
                        session.publish_v2(payload, now);
                    }
                } else if is_v2_control_magic(&payload) {
                    control_count += 1;
                    if control_count > 64 {
                        return;
                    }
                    if let Ok(sub) = CursorSubV2::decode(&payload) {
                        let _ = session.handle_v2_cursor_sub(sub, now);
                    } else if let Ok(nack) = SyncNackV2::decode(&payload) {
                        session.handle_v2_nack(nack);
                    }
                } else if !payload.is_empty()
                    && payload.len() <= limits.max_frame_bytes()
                    && *session.demand.borrow()
                    && budget.allows(payload.len(), now)
                    && frames.allows(1, now)
                {
                    budget.take(payload.len());
                    frames.take(1);
                    session.publish(payload);
                }
            }
            Message::Text(text) if text.len() <= 512 => {
                control_count += 1;
                if control_count > 64 {
                    return;
                }
                let Ok(Request::Watch { seat, generation, have_epoch, have_seq, switch_gen }) = serde_json::from_str(&text) else {
                    return;
                };
                if !session.watch_with_cursor(seat, generation, have_epoch, have_seq, switch_gen, now) {
                    return;
                }
            }
            Message::Ping(_) => {
                control_count += 1;
                if control_count > 64 {
                    return;
                }
                // Tungstenite puts the matching Pong(payload) in its single
                // replaceable additional_send slot before yielding the Ping.
                // Notify coalesces too. Sending a second Pong here would duplicate
                // the echo when the next read already flushed the automatic one.
                pong_ready.notify_one();
            }
            Message::Pong(_) => {}
            _ => return,
        }
    }
}

async fn write_side<F: Future<Output = io::Result<()>> + Send>(
    mut writer: impl Sink<Message, Error = Error> + Unpin,
    session: &Session,
    service: &Service,
    pong_ready: &Notify,
    writable: impl Fn() -> F + Send,
) {
    let mut hot = service.hot.subscribe();
    let mut limits = hot.borrow().0;
    let mut demand = session.demand.clone();
    let mut budget = ViewerBudget::new(
        session.id,
        limits.viewer_bytes,
        limits.max_frame_bytes() + FRAME_HEADER,
        Arc::clone(&service.global),
        Instant::now(),
    );
    let mut ping = interval_at(tokio::time::Instant::now() + PING_INTERVAL, PING_INTERVAL);
    ping.set_missed_tick_behavior(MissedTickBehavior::Skip);
    let mut retry = None;
    loop {
        let (next, hint) = *hot.borrow_and_update();
        if limits != next {
            limits = next;
            budget.reconfigure(limits.viewer_bytes, limits.max_frame_bytes() + FRAME_HEADER);
        }
        let publishing = *demand.borrow_and_update();
        let notice = Reply::Publish {
            recommended_interval_ms: hint,
            max_bytes_per_sec: if publishing {
                limits.publisher_bytes
            } else {
                0
            },
            max_fps: if publishing { limits.publisher_fps } else { 0 },
            max_frame_bytes: if publishing {
                limits.max_frame_bytes()
            } else {
                0
            },
        };
        if !write(&mut writer, notice.message()).await {
            return;
        }
        loop {
            tokio::select! {
                biased;
                _ = pong_ready.notified() => {
                    if writer.flush().await.is_err() { return; }
                    continue;
                }
                changed = hot.changed() => {
                    if changed.is_err() { return; }
                    if *demand.borrow() || limits != hot.borrow().0 { break; }
                    continue;
                }
                changed = demand.changed() => {
                    if changed.is_err() { return; }
                    break;
                }
                _ = ping.tick() => {
                    if !write(&mut writer, Message::Ping(Bytes::new())).await { return; }
                    continue;
                }
                _ = session.mailbox.changed.notified(), if retry.is_none() => {},
                _ = retry_at(retry) => {},
            }
            // Only race readiness, never a frame send. Keep the original
            // deadline and mailbox reservation order across control wakeups.
            let ready = timeout(WRITE_TIMEOUT, writable());
            tokio::pin!(ready);
            loop {
                tokio::select! {
                    biased;
                    _ = pong_ready.notified() => {
                        if writer.flush().await.is_err() { return; }
                    }
                    result = &mut ready => match result {
                        Ok(Ok(())) => break,
                        Ok(Err(_)) => return,
                        Err(_) => {
                            eprintln!("pvz-relay-server spectate write_timeout");
                            return;
                        }
                    }
                }
            }
            while let Some(ctrl) = session.pop_v2_control() {
                if !write(&mut writer, Message::Binary(ctrl)).await { return; }
            }
            let local_burst = if limits.viewer_bytes != 0 {
                limits.max_frame_bytes() + FRAME_HEADER
            } else {
                MAX_BUNDLE_BYTES
            };
            let global_burst = service.global.lock().unwrap().max_packet_bytes(true);
            let max_wire = local_burst.min(global_burst).min(MAX_BUNDLE_BYTES);
            let (v2_dispatch, has_more) =
                session.poll_v2_bounded(max_wire, |bytes| budget.try_take(bytes, Instant::now()));
            match v2_dispatch {
                CursorDispatch::Send { packets, bytes, .. } => {
                    retry = has_more.then(tokio::time::Instant::now);
                    budget.clear_wait();
                    for pkt in packets {
                        if !write(&mut writer, Message::Binary(pkt)).await { return; }
                    }
                    let mut global = service.global.lock().unwrap();
                    global.delivered(bytes, Instant::now());
                    continue;
                }
                CursorDispatch::BudgetDeferred => {
                    retry = Some(tokio::time::Instant::now() + BUDGET_RETRY);
                    continue;
                }
                CursorDispatch::Idle => {}
            }
            let (delivery, blocked) = session.mailbox.reserve(limits.max_frame_bytes(), |bytes| {
                budget.try_take(bytes, Instant::now())
            });
            retry = blocked.then(|| tokio::time::Instant::now() + BUDGET_RETRY);
            if !blocked { budget.clear_wait(); }
            if let Some(delivery) = delivery {
                let bytes = FRAME_HEADER + delivery.frame.payload.len();
                if !write(&mut writer, delivery.into_message()).await { return; }
                let mut global = service.global.lock().unwrap();
                global.delivered(bytes, Instant::now());
            }
        }
    }
}

async fn retry_at(deadline: Option<tokio::time::Instant>) {
    if let Some(deadline) = deadline {
        sleep_until(deadline).await;
    } else {
        std::future::pending::<()>().await;
    }
}

async fn write(writer: &mut (impl Sink<Message, Error = Error> + Unpin), message: Message) -> bool {
    writer.send(message).await.is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn limits() -> Limits {
        Limits {
            publisher_bytes: 128 * 1024,
            publisher_fps: 30,
            viewer_bytes: 128 * 1024,
            global_bytes: 1024 * 1024,
        }
    }

    #[test]
    fn mailbox_reservation_releases_lock_and_never_restores_over_newer_data() {
        let mailbox = Mailbox::default();
        let put = |sequence| {
            *mailbox.latest.lock().unwrap() = Some(Delivery {
                generation: 2,
                frame: Arc::new(Frame { match_id: 7, source: 1, sequence, payload: Bytes::from_static(b"x") }),
            });
        };
        put(1);
        let (_, blocked) = mailbox.reserve(MAX_PAYLOAD, |_| {
            assert!(mailbox.latest.try_lock().is_ok());
            put(2);
            false
        });
        assert!(blocked);
        assert_eq!(mailbox.reserve(MAX_PAYLOAD, |_| true).0.unwrap().frame.sequence, 2);
    }

    #[test]
    fn hot_limits_reach_existing_subscription() {
        let service = Service::new(limits());
        let mut rx = service.hot.subscribe();
        let dir = std::env::temp_dir().join(format!("pvz-spectate-hot-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let path = dir.join("pvz-relay-server.json");
        let read = || super::super::Settings::parse(&std::fs::read(&path).unwrap()).unwrap();
        std::fs::write(&path, br#"{"spectate_enabled":true,"spectate_publish_max_fps":60}"#).unwrap();
        service.refresh(read().spectate, None);
        assert_eq!(rx.borrow_and_update().0.publisher_fps, 60);
        std::fs::write(&path, br#"{"spectate_enabled":true,"spectate_publish_max_fps":45}"#).unwrap();
        service.refresh(read().spectate, Some(22));
        std::fs::remove_file(path).unwrap();
        std::fs::remove_dir(dir).unwrap();
        assert!(rx.has_changed().unwrap());
        let (limits, hint) = *rx.borrow_and_update();
        assert_eq!((limits.publisher_fps, hint), (45, 22));
    }

    #[test]
    fn single_upload_replaces_the_pending_frame_for_each_viewer() {
        let service = Service::new(limits());
        let hub = Arc::new(Hub::new());
        hub.set_attendance(Attendance {
            match_id: 7,
            players: [Some(1), Some(2), None, None, Some(3), None, None, Some(4), None, None],
        });
        let now = Instant::now();
        let attach = |game, side| {
            let token = service.issue(Arc::clone(&hub), game, 7, now).unwrap();
            Hub::bind(service.claim(&token, now).unwrap(), side).unwrap()
        };
        let publisher = attach(1, 11);
        let first = attach(2, 12);
        let second = attach(3, 13);
        let partner = attach(4, 14);
        assert!(partner.watch(2, 1)); // own seat cancels
        assert!(!*first.demand.borrow());
        assert!(!partner.watch(5, 1)); // observer
        assert!(partner.watch(7, 2)); // seat one's partner maps to seat one
        assert!(first.watch(1, 4));
        assert!(second.watch(1, 9));
        assert!(*publisher.demand.borrow());

        publisher.publish(Bytes::from_static(b"old"));
        publisher.publish(Bytes::from_static(b"new"));
        let (_, blocked) = first.mailbox.reserve(MAX_PAYLOAD, |_| {
            assert!(first.mailbox.latest.try_lock().is_ok());
            false
        });
        assert!(blocked);
        let first_frame = first.mailbox.latest.lock().unwrap().take().unwrap();
        let second_frame = second.mailbox.latest.lock().unwrap().take().unwrap();
        assert_eq!((first_frame.generation, second_frame.generation), (4, 9));
        assert!(Arc::ptr_eq(&first_frame.frame, &second_frame.frame));
        assert_eq!(&first_frame.frame.payload[..], b"new");
        let partner_frame = partner.mailbox.latest.lock().unwrap().take().unwrap();
        assert_eq!(partner_frame.generation, 2);
        assert!(Arc::ptr_eq(&first_frame.frame, &partner_frame.frame));
        assert!(first.watch(0, 4));
        drop(second);
        assert!(*publisher.demand.borrow());
        assert!(partner.watch(8, 3)); // own partner slot also cancels
        assert!(!*publisher.demand.borrow());
        drop(partner);
        assert!(!*publisher.demand.borrow());
    }

    #[test]
    fn tickets_are_single_use_and_revoked_with_the_game_connection() {
        let service = Service::new(limits());
        let hub = Arc::new(Hub::new());
        hub.set_attendance(Attendance {
            match_id: 7,
            players: [Some(1), None, None, None, None, None, None, None, None, None],
        });
        let now = Instant::now();
        assert!(service.issue(Arc::clone(&hub), 2, 7, now).is_none());
        assert!(service.issue(Arc::clone(&hub), 1, 8, now).is_none());
        let token = service.issue(Arc::clone(&hub), 1, 7, now).unwrap();
        assert!(service.claim(&token, now).is_some());
        assert!(service.claim(&token, now).is_none());

        let expired = service.issue(Arc::clone(&hub), 1, 7, now).unwrap();
        assert!(service.claim(&expired, now + TICKET_TTL).is_none());
        let replaced = service.issue(Arc::clone(&hub), 1, 7, now).unwrap();
        hub.set_attendance(Attendance {
            match_id: 7,
            players: [Some(3), None, None, None, None, None, None, None, None, None],
        });
        assert!(service.claim(&replaced, now).is_none());
    }

    #[tokio::test]
    async fn demand_sleeps_and_wakes_on_first_and_last_subscription() {
        let service = Service::new(limits());
        let hub = Arc::new(Hub::new());
        let mut attendance = Attendance { match_id: 7, ..Default::default() };
        attendance.players[..3].copy_from_slice(&[Some(1), Some(2), Some(3)]);
        hub.set_attendance(attendance);
        let attach = |id| {
            let now = Instant::now();
            let ticket = service.issue(hub.clone(), id, 7, now).unwrap();
            Hub::bind(service.claim(&ticket, now).unwrap(), id).unwrap()
        };
        let source = attach(1);
        let viewer = attach(2);
        let other = attach(3);
        let mut demand = source.demand.clone();
        assert!(!*demand.borrow_and_update());
        for generation in 1..=2 {
            assert!(viewer.watch(1, generation));
            assert!(demand.has_changed().unwrap() && *demand.borrow_and_update());
            assert!(other.watch(1, generation));
            assert!(viewer.watch(0, generation));
            assert!(!demand.has_changed().unwrap());
            assert!(other.watch(0, generation));
            assert!(demand.has_changed().unwrap() && !*demand.borrow_and_update());
        }
    }

    #[tokio::test]
    async fn slow_viewer_keeps_only_latest_until_writable() {
        use tokio_tungstenite::tungstenite::protocol::Role;
        let service = Service::new(limits());
        let hub = Arc::new(Hub::new());
        let mut attendance = Attendance { match_id: 7, ..Default::default() };
        attendance.players[..2].copy_from_slice(&[Some(1), Some(2)]);
        hub.set_attendance(attendance);
        let attach = |id| {
            let now = Instant::now();
            let ticket = service.issue(hub.clone(), id, 7, now).unwrap();
            Hub::bind(service.claim(&ticket, now).unwrap(), id).unwrap()
        };
        let source = attach(1);
        let viewer = attach(2);
        assert!(viewer.watch(1, 1));
        let (a, b) = tokio::io::duplex(512);
        let (writer, mut incoming) = WebSocketStream::from_raw_socket(a, Role::Server, None).await.split();
        let mut reader = WebSocketStream::from_raw_socket(b, Role::Client, None).await;
        let pong_ready = Notify::new();
        let waiting = Notify::new();
        let ready = Notify::new();
        let send = write_side(writer, &viewer, &service, &pong_ready, || async {
            waiting.notify_one();
            ready.notified().await;
            Ok(())
        });
        let receive = async {
            assert!(reader.next().await.unwrap().unwrap().is_text());
            source.publish(Bytes::from_static(b"old"));
            waiting.notified().await;
            let payload = Bytes::from_static(b"probe");
            reader.send(Message::Ping(payload.clone())).await.unwrap();
            assert_eq!(incoming.next().await.unwrap().unwrap(), Message::Ping(payload.clone()));
            // Do not poll incoming again. Only the writer can flush the auto-Pong.
            pong_ready.notify_one();
            let echo = timeout(Duration::from_millis(80), reader.next()).await.unwrap();
            assert_eq!(echo.unwrap().unwrap(), Message::Pong(payload));
            tokio::time::sleep(Duration::from_millis(400)).await;
            source.publish(Bytes::from_static(b"latest"));
            ready.notify_one();
            let frame = reader.next().await.unwrap().unwrap().into_data();
            assert_eq!(&frame[FRAME_HEADER..], b"latest");
        };
        tokio::select! {
            _ = send => panic!("premature disconnect"),
            result = timeout(WRITE_TIMEOUT, receive) => result.unwrap(),
        }
    }

    #[tokio::test]
    async fn partial_progress_keeps_one_websocket_frame_intact_past_three_seconds() {
        use tokio::io::AsyncReadExt;
        use tokio_tungstenite::tungstenite::protocol::Role;
        let (a, mut b) = tokio::io::duplex(16);
        let mut ws = WebSocketStream::from_raw_socket(
            tokio::io::join(tokio::io::empty(), StallGuard::new(a)), Role::Server, None,
        ).await;
        let receive = async {
            let mut wire = [0u8; 48];
            for (i, chunk) in wire.chunks_mut(16).enumerate() {
                if i < 2 { tokio::time::sleep(Duration::from_millis(1650)).await; }
                b.read_exact(chunk).await.unwrap();
            }
            // One final, unmasked server binary frame, length 46.
            assert_eq!(&wire[..2], &[0x82, 46]);
            assert_eq!(&wire[2..], &[7; 46]);
        };
        timeout(Duration::from_secs(6), async {
            let (sent, ()) = tokio::join!(write(&mut ws, Message::Binary(vec![7; 46].into())), receive);
            assert!(sent);
        }).await.unwrap();
    }

    #[tokio::test]
    async fn a_blocked_viewer_write_exits_at_the_frame_deadline() {
        assert_eq!(WRITE_TIMEOUT, Duration::from_millis(3000));
        let start = tokio::time::Instant::now();
        let (server, _slow_reader) = tokio::io::duplex(16);
        let mut ws = WebSocketStream::from_raw_socket(
            tokio::io::join(tokio::io::empty(), StallGuard::new(server)),
            tokio_tungstenite::tungstenite::protocol::Role::Server,
            None,
        )
        .await;
        assert!(
            !timeout(
                WRITE_TIMEOUT + Duration::from_secs(1),
                write(&mut ws, Message::Binary(vec![0; 1024].into()))
            )
            .await
            .unwrap()
        );
        assert!(start.elapsed() >= WRITE_TIMEOUT);
    }

    #[test]
    fn dual_track_v37_and_sync_v2_coexist_with_zero_interference() {
        let now = Instant::now();
        let service = Service::new(limits());
        let hub = Arc::new(Hub::new());
        let mut players = [None; SEATS];
        players[0] = Some(10); // seat 1 (1P)
        players[1] = Some(20); // seat 2 (spectator)
        players[PARTNER_VIEWER_OFFSET] = Some(30); // seat 1 coop 2P
        hub.set_attendance(Attendance { match_id: 7, players });

        let t1 = service.issue(Arc::clone(&hub), 10, 7, now).unwrap();
        let t2 = service.issue(Arc::clone(&hub), 20, 7, now).unwrap();
        let t3 = service.issue(Arc::clone(&hub), 30, 7, now).unwrap();
        let s1 = Hub::bind(service.claim(&t1, now).unwrap(), 10).unwrap();
        let s2 = Hub::bind(service.claim(&t2, now).unwrap(), 20).unwrap();
        let s3 = Hub::bind(service.claim(&t3, now).unwrap(), 30).unwrap();

        // Viewer watches seat 1 (0 -> 1 triggers 1 REQ_IFRAME to 1P since cache empty).
        assert!(s2.watch_with_cursor(1, 1, 0, 0, 1, now));
        let wake_ctrl = s1.pop_v2_control().expect("0->1 wake REQ_IFRAME");
        assert_eq!(crate::sync_v2::ReqIframeV2::decode(&wake_ctrl).unwrap().seat_index, 0);

        // Legacy v37 frame (starts with 0x25) still routes through mailbox untouched.
        let v37_payload = Bytes::from_static(&[0x25, 1, 2, 3, 4]);
        s1.publish(v37_payload.clone());
        let (legacy_delivery, _) = s2.mailbox.reserve(MAX_PAYLOAD, |_| true);
        assert_eq!(legacy_delivery.unwrap().frame.payload, v37_payload);

        // RelaySync v2 I-Frame ("RS") routes through SeatSyncCache to both spectator & Coop 2P!
        let iframe = crate::sync_v2::encode_single_frame_raw(
            true, 0, 0, 1, 1, 0, 100, &crate::sync_v2::SyncFramePayloadV2::default(),
        )
        .unwrap();
        s1.publish_v2(Bytes::from(iframe.clone()), now);
        assert!(matches!(
            s2.poll_v2(|_| true),
            CursorDispatch::Send { ref packets, is_full_gop: true, .. } if packets[0].as_ref() == iframe.as_slice()
        ));

        // Coop 2P subscribes via shared Hub and receives same cached Bytes with zero soft-throttle.
        let mut coop_cursor = ViewerSyncCursor::new(ViewerTier::CoopPartner);
        hub.apply_coop_v2_cursor_sub(
            CursorSubV2 { target_seat: 1, switch_gen: 1, have_epoch: 0, have_seq: 0, flags: 0 },
            &mut coop_cursor,
        );
        assert!(matches!(
            hub.poll_coop_v2(0, &mut coop_cursor),
            CursorDispatch::Send { ref packets, is_full_gop: true, .. } if packets[0].as_ref() == iframe.as_slice()
        ));
        // Secondary subscriber & NACK produce zero REQ_IFRAME to 1P!
        s2.handle_v2_nack(SyncNackV2 { seat_index: 0, epoch_id: 1, last_good_seq: 0 });
        assert!(s1.pop_v2_control().is_none());
        drop(s3);
    }

    #[test]
    fn session_rejects_retrograde_switch_gen() {
        let now = Instant::now();
        let service = Service::new(limits());
        let hub = Arc::new(Hub::new());
        let mut players = [None; SEATS];
        players[0] = Some(10);
        players[1] = Some(20);
        players[2] = Some(30);
        hub.set_attendance(Attendance { match_id: 9, players });

        let attach = |id| {
            let ticket = service.issue(Arc::clone(&hub), id, 9, now).unwrap();
            Hub::bind(service.claim(&ticket, now).unwrap(), id).unwrap()
        };
        let _s1 = attach(10);
        let _s2 = attach(20);
        let viewer = attach(30);

        // Subscribe to seat 1 with switch_gen = 5.
        assert!(viewer.handle_v2_cursor_sub(
            CursorSubV2 { target_seat: 1, switch_gen: 5, have_epoch: 0, have_seq: 0, flags: 0 },
            now,
        ));
        assert_eq!(hub.seat_subscriber_count(0), 1);
        assert_eq!(hub.seat_subscriber_count(1), 0);

        // Retrograde switch_gen = 4 targeting seat 2 must be rejected and leave seat 1 subscribed.
        assert!(!viewer.handle_v2_cursor_sub(
            CursorSubV2 { target_seat: 2, switch_gen: 4, have_epoch: 0, have_seq: 0, flags: 0 },
            now,
        ));
        assert_eq!(hub.seat_subscriber_count(0), 1);
        assert_eq!(hub.seat_subscriber_count(1), 0);

        // JSON Watch with retrograde switch_gen is silently ignored without dropping the session.
        assert!(viewer.watch_with_cursor(2, 2, 0, 0, 3, now));
        assert_eq!(hub.seat_subscriber_count(0), 1);
        assert_eq!(hub.seat_subscriber_count(1), 0);

        // Wrap-around forward switch_gen: 5 -> 130 -> 255 -> 1 accepted, then 255 rejected.
        assert!(viewer.handle_v2_cursor_sub(
            CursorSubV2 { target_seat: 2, switch_gen: 130, have_epoch: 0, have_seq: 0, flags: 0 },
            now,
        ));
        assert_eq!(hub.seat_subscriber_count(1), 1);
        assert!(viewer.handle_v2_cursor_sub(
            CursorSubV2 { target_seat: 2, switch_gen: 255, have_epoch: 0, have_seq: 0, flags: 0 },
            now,
        ));
        assert_eq!(hub.seat_subscriber_count(1), 1);
        assert!(viewer.handle_v2_cursor_sub(
            CursorSubV2 { target_seat: 1, switch_gen: 1, have_epoch: 0, have_seq: 0, flags: 0 },
            now,
        ));
        assert_eq!(hub.seat_subscriber_count(0), 1);
        assert!(!viewer.handle_v2_cursor_sub(
            CursorSubV2 { target_seat: 2, switch_gen: 255, have_epoch: 0, have_seq: 0, flags: 0 },
            now,
        ));
        assert_eq!(hub.seat_subscriber_count(0), 1);
    }

    #[test]
    fn coop_2p_registration_enqueues_wake_ri_to_p1() {
        let now = Instant::now();
        let hub = Hub::new();
        let (tok, wake) = hub
            .register_coop_v2_subscriber(0, now)
            .expect("register coop 2P subscriber");
        let req = wake.expect("0->1 coop 2P registration must emit wake RI");
        assert_eq!(req.seat_index, 0);
        let queued = hub
            .pop_coop_p1_v2_control(0)
            .expect("wake RI must be enqueued for P1 coop channel");
        assert_eq!(crate::sync_v2::ReqIframeV2::decode(&queued).unwrap(), req);
        assert!(hub.pop_coop_p1_v2_control(0).is_none());
        hub.unregister_coop_v2_subscriber(0, tok, now + Duration::from_millis(10));
        assert_eq!(hub.seat_subscriber_count(0), 0);
    }

    #[test]
    fn rebind_unsubscribes_old_session_publisher_drop_preserves_2p_and_zero_demand_rejects_rs() {
        let now = Instant::now();
        let service = Service::new(limits());
        let hub = Arc::new(Hub::new());
        let mut players = [None; SEATS];
        players[0] = Some(10);
        players[1] = Some(20);
        hub.set_attendance(Attendance { match_id: 11, players });

        let bind_session = |member_id, conn_id| {
            let ticket = service.issue(Arc::clone(&hub), member_id, 11, now).unwrap();
            Hub::bind(service.claim(&ticket, now).unwrap(), conn_id).unwrap()
        };

        let pub_session = bind_session(10, 100);
        let viewer_old = bind_session(20, 200);
        assert!(viewer_old.watch_with_cursor(1, 1, 0, 0, 1, now));
        assert_eq!(hub.seat_subscriber_count(0), 1);

        // Same-seat rebind BEFORE old viewer drops must atomically detach old subscription.
        let viewer_new = bind_session(20, 201);
        assert_eq!(hub.seat_subscriber_count(0), 0);
        assert!(viewer_new.watch_with_cursor(1, 2, 0, 0, 2, now));
        assert_eq!(hub.seat_subscriber_count(0), 1);
        drop(viewer_old);
        assert_eq!(hub.seat_subscriber_count(0), 1, "dropping replaced session must not corrupt new subscription");
        drop(viewer_new);
        assert_eq!(hub.seat_subscriber_count(0), 0);

        // Independent 2P registration survives publisher Session::drop while publish state is cleared.
        let (coop_tok, _) = hub.register_coop_v2_subscriber(0, now).unwrap();
        assert_eq!(hub.seat_subscriber_count(0), 1);
        let iframe = crate::sync_v2::encode_single_frame_raw(
            true, 0, 0, 1, 1, 0, 100, &crate::sync_v2::SyncFramePayloadV2::default(),
        )
        .unwrap();
        pub_session.publish_v2(Bytes::from(iframe.clone()), now);
        assert!(hub.seat_has_anchor(0));

        drop(pub_session);
        assert!(!hub.seat_has_anchor(0), "publisher drop must clear cached anchor");
        assert_eq!(hub.seat_subscriber_count(0), 1, "publisher drop must preserve live independent 2P subscription");

        // Unregister 2P -> zero demand rejects in-flight RS packets from re-filling the cache.
        hub.unregister_coop_v2_subscriber(0, coop_tok, now + Duration::from_millis(20));
        assert_eq!(hub.seat_subscriber_count(0), 0);
        let pub_session2 = bind_session(10, 101);
        pub_session2.publish_v2(Bytes::from(iframe.clone()), now + Duration::from_millis(30));
        assert!(!hub.seat_has_anchor(0), "zero-demand publish_v2 must reject late RS");
        hub.ingest_v2_shared_demanded(0, Bytes::from(iframe), now + Duration::from_millis(40));
        assert!(!hub.seat_has_anchor(0), "zero-demand ingest_v2_shared_demanded must reject late RS");
    }

    #[test]
    fn rc_before_json_watch_preserves_hot_delta_resume_cursor() {
        let now = Instant::now();
        let service = Service::new(limits());
        let hub = Arc::new(Hub::new());
        let mut players = [None; SEATS];
        players[0] = Some(10);
        players[1] = Some(20);
        players[2] = Some(30);
        hub.set_attendance(Attendance { match_id: 12, players });

        let bind_session = |member_id, conn_id| {
            let ticket = service.issue(Arc::clone(&hub), member_id, 12, now).unwrap();
            Hub::bind(service.claim(&ticket, now).unwrap(), conn_id).unwrap()
        };
        let p2 = bind_session(20, 200);
        let viewer = bind_session(30, 300);

        // Seed seat 2 (index 1) cache with anchor seq=1 and P-frames seq=2..=4 while subscribed.
        let (tok, _) = hub.register_coop_v2_subscriber(1, now).unwrap();
        for (seq, base) in [(1u32, 0u32), (2, 1), (3, 2), (4, 3)] {
            let wire = crate::sync_v2::encode_single_frame_raw(
                base == 0, 0, 1, 1, seq, base, seq * 3, &crate::sync_v2::SyncFramePayloadV2::default(),
            )
            .unwrap();
            p2.publish_v2(Bytes::from(wire), now + Duration::from_millis(u64::from(seq) * 30));
        }

        // Viewer commits debounced F8 switch: binary RC (with hot cursor seq=2) FIRST, then legacy JSON Watch SECOND.
        assert!(viewer.handle_v2_cursor_sub(
            CursorSubV2 { target_seat: 2, switch_gen: 2, have_epoch: 1, have_seq: 2, flags: 0 },
            now + Duration::from_millis(200),
        ));
        assert!(viewer.watch_with_cursor(2, 2, 0, 0, 0, now + Duration::from_millis(201)));

        // Must preserve hot-delta resume (is_full_gop == false, delivering only seq=3..=4, NOT full GOP seq=1..=4).
        let CursorDispatch::Send { packets, is_full_gop, .. } = viewer.poll_v2(|_| true) else {
            panic!("expected hot delta resume dispatch");
        };
        assert!(!is_full_gop, "JSON Watch after RC must preserve hot delta cursor without FullGopCatchup");
        let subs = crate::sync_v2::unpack_sync_bundle(&packets[0]).unwrap();
        let seqs: Vec<u32> = subs
            .iter()
            .map(|s| crate::sync_v2::RelaySyncHeaderV2::parse(s).unwrap().frame_seq)
            .collect();
        assert_eq!(seqs, vec![3, 4]);
        hub.unregister_coop_v2_subscriber(1, tok, now + Duration::from_millis(210));
    }

    #[test]
    fn transient_publisher_reconnect_preserves_v2_sub_and_resumes_viewer() {
        let now = Instant::now();
        let service = Service::new(limits());
        let hub = Arc::new(Hub::new());
        let mut players = [None; SEATS];
        players[0] = Some(10); // seat 1 (publisher)
        players[1] = Some(20); // seat 2 (viewer)
        hub.set_attendance(Attendance { match_id: 21, players });

        let bind_session = |member_id, conn_id, at| {
            let ticket = service.issue(Arc::clone(&hub), member_id, 21, at).unwrap();
            Hub::bind(service.claim(&ticket, at).unwrap(), conn_id).unwrap()
        };
        let pub1 = bind_session(10, 100, now);
        let viewer = bind_session(20, 200, now);
        assert!(viewer.watch_with_cursor(1, 1, 0, 0, 1, now));
        assert_eq!(hub.seat_subscriber_count(0), 1);

        let iframe1 = crate::sync_v2::encode_single_frame_raw(
            true, 0, 0, 1, 1, 0, 10, &crate::sync_v2::SyncFramePayloadV2::default(),
        )
        .unwrap();
        pub1.publish_v2(Bytes::from(iframe1.clone()), now);
        assert!(matches!(viewer.poll_v2(|_| true), CursorDispatch::Send { .. }));

        // Publisher transiently drops out of attendance, then reconnects with a new connection id.
        let mut offline_players = players;
        offline_players[0] = None;
        hub.set_attendance(Attendance { match_id: 21, players: offline_players });
        drop(pub1);
        assert!(!hub.seat_has_anchor(0));
        assert_eq!(
            hub.seat_subscriber_count(0),
            1,
            "viewer v2_sub must survive transient publisher disconnect"
        );

        let t_rejoin = now + Duration::from_millis(500);
        let mut rejoin_players = players;
        rejoin_players[0] = Some(11);
        hub.set_attendance(Attendance { match_id: 21, players: rejoin_players });
        let pub2 = bind_session(11, 101, t_rejoin);
        let iframe2 = crate::sync_v2::encode_single_frame_raw(
            true, 0, 0, 2, 1, 0, 20, &crate::sync_v2::SyncFramePayloadV2::default(),
        )
        .unwrap();
        pub2.publish_v2(Bytes::from(iframe2.clone()), t_rejoin);
        assert!(hub.seat_has_anchor(0));
        assert!(matches!(
            viewer.poll_v2(|_| true),
            CursorDispatch::Send { ref packets, is_full_gop: true, .. }
                if packets[0].as_ref() == iframe2.as_slice()
        ));

        // Viewer disconnect still cleans up subscription with zero leak.
        drop(viewer);
        assert_eq!(hub.seat_subscriber_count(0), 0);
    }
}
