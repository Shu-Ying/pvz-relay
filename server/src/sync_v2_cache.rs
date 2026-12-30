//! Per-seat 2-second GOP ring cache (`SeatSyncCache`) and dual-tier QoS fanout
//! cursors (`ViewerSyncCursor`) shared by `online_server` and LAN room forwarding.
//!
//! Invariants enforced by this module:
//! 1. Zero payload decompression/recompression on the server: only the 24-byte
//!    uncompressed `RelaySyncHeaderV2` is inspected; frame payloads are held as
//!    reference-counted `WireBytes` (`bytes::Bytes` when online features are enabled).
//! 2. Strict upstream isolation: viewer joins (beyond `0 -> 1`), F8 seat switches,
//!    slow-viewer whole-GOP skips, and `SYNC_NACK` never send `REQ_IFRAME` to 1P.
//! 3. Causal continuity for slow spectators: intermediate P-frames are never skipped
//!    individually; if congestion spans a GOP boundary, the viewer atomically resyncs
//!    to the new `[new_anchor_iframe + new_tail]` GOP.

use std::collections::{BTreeSet, VecDeque};
use std::time::{Duration, Instant};

use crate::sync_v2::{
    CursorSubV2, HEADER_SIZE, MAX_BUNDLE_BYTES, MAX_WIRE_FRAME_BYTES, RelaySyncHeaderV2,
    ReqIframeV2, SyncNackV2, WireBytes, pack_sync_bundles,
};

pub const MAX_GOP_TAIL: usize = 64;
pub const REQ_IFRAME_COOLDOWN: Duration = Duration::from_millis(500);
pub const STALE_WAKE_THRESHOLD: Duration = Duration::from_millis(2_500);
pub const ROOM_SEATS: usize = 4;

/// Next valid non-zero 32-bit `frame_seq` (wraps `u32::MAX -> 1`, skipping `0`).
#[inline]
pub const fn next_frame_seq(seq: u32) -> u32 {
    if seq == u32::MAX { 1 } else { seq + 1 }
}

/// Signed modular distance `a - b` in the non-zero ring `1..=u32::MAX`.
/// Positive means `a` is ahead of `b`; negative means `a` is behind `b`.
#[inline]
pub const fn frame_seq_diff(a: u32, b: u32) -> i32 {
    if a == b {
        return 0;
    }
    let fwd = if a > b { a - b } else { (u32::MAX - b) + a };
    if fwd < 0x8000_0000 {
        fwd as i32
    } else {
        -((u32::MAX - fwd) as i32)
    }
}

#[inline]
pub const fn frame_seq_after(a: u32, b: u32) -> bool {
    frame_seq_diff(a, b) > 0
}

#[inline]
pub const fn frame_seq_in_range(seq: u32, lo: u32, hi: u32) -> bool {
    frame_seq_diff(seq, lo) >= 0 && frame_seq_diff(hi, seq) >= 0
}

/// Signed modular distance `a - b` in the non-zero 16-bit `epoch_id` ring `1..=u16::MAX`.
#[inline]
pub const fn epoch_id_diff(a: u16, b: u16) -> i32 {
    if a == b {
        return 0;
    }
    let fwd = if a > b { a - b } else { (u16::MAX - b) + a };
    if fwd < 0x8000 {
        fwd as i32
    } else {
        -((u16::MAX - fwd) as i32)
    }
}

/// Wrapping u8 comparison for `switch_gen` (0 = unset/legacy).
/// Returns `true` iff `incoming` is strictly older (retrograde) than `current`.
#[inline]
pub const fn is_retrograde_switch_gen(current: u8, incoming: u8) -> bool {
    if current == 0 || incoming == 0 || incoming == current {
        return false;
    }
    let backward = current.wrapping_sub(incoming);
    backward > 0 && backward < 128
}

/// Unique one-shot subscription token returned by `SeatSyncCache::subscribe`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SubToken(u64);

#[derive(Clone)]
pub struct CachedSyncFrame {
    pub header: RelaySyncHeaderV2,
    pub wire: WireBytes,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IngestResult {
    AcceptedIFrame,
    AcceptedPFrame,
    RejectedInvalid,
    RejectedNoDemand,
    BrokenChain { req_iframe: Option<ReqIframeV2> },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ViewerTier {
    CoopPartner,
    Spectator,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResumePlan {
    Empty,
    HotDeltaResume(Vec<WireBytes>),
    FullGopCatchup(Vec<WireBytes>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CursorDispatch {
    Idle,
    BudgetDeferred,
    Send {
        packets: Vec<WireBytes>,
        bytes: usize,
        is_full_gop: bool,
    },
}

pub struct SeatSyncCache {
    seat_index: u8,
    epoch_id: u16,
    anchor_iframe: Option<CachedSyncFrame>,
    delta_tail: VecDeque<CachedSyncFrame>,
    chain_broken: bool,
    last_req_iframe_at: Option<Instant>,
    last_ingest_at: Option<Instant>,
    idle_since: Option<Instant>,
    awaiting_natural_anchor_until: Option<Instant>,
    subscribers: BTreeSet<u64>,
    anon_subscribers: usize,
    next_sub_id: u64,
    gop_generation: u64,
    publish_generation: u64,
}

impl SeatSyncCache {
    pub fn new(seat_index: u8) -> Self {
        Self {
            seat_index,
            epoch_id: 0,
            anchor_iframe: None,
            delta_tail: VecDeque::with_capacity(MAX_GOP_TAIL),
            chain_broken: false,
            last_req_iframe_at: None,
            last_ingest_at: None,
            idle_since: None,
            awaiting_natural_anchor_until: None,
            subscribers: BTreeSet::new(),
            anon_subscribers: 0,
            next_sub_id: 1,
            gop_generation: 0,
            publish_generation: 0,
        }
    }

    pub fn seat_index(&self) -> u8 {
        self.seat_index
    }

    pub fn epoch_id(&self) -> u16 {
        self.epoch_id
    }

    pub fn subscriber_count(&self) -> usize {
        self.subscribers.len().saturating_add(self.anon_subscribers)
    }

    pub fn has_subscribers(&self) -> bool {
        self.subscriber_count() > 0
    }

    pub fn idle_since(&self) -> Option<Instant> {
        self.idle_since
    }

    pub fn gop_generation(&self) -> u64 {
        self.gop_generation
    }

    pub fn publish_generation(&self) -> u64 {
        self.publish_generation
    }

    pub fn anchor_seq(&self) -> Option<u32> {
        self.anchor_iframe.as_ref().map(|f| f.header.frame_seq)
    }

    pub fn head_seq(&self) -> Option<u32> {
        self.delta_tail
            .back()
            .or(self.anchor_iframe.as_ref())
            .map(|f| f.header.frame_seq)
    }

    pub fn delta_len(&self) -> usize {
        self.delta_tail.len()
    }

    pub fn is_chain_broken(&self) -> bool {
        self.chain_broken
    }

    pub fn has_anchor(&self) -> bool {
        self.anchor_iframe.is_some()
    }

    pub fn cached_wire_bytes(&self) -> usize {
        let anchor_b = self.anchor_iframe.as_ref().map_or(0, |f| f.wire.len());
        let tail_b: usize = self.delta_tail.iter().map(|f| f.wire.len()).sum();
        anchor_b + tail_b
    }

    /// Reclaim GOP frame payloads without erasing stream liveness (`last_ingest_at`),
    /// idle timestamp (`idle_since`), broken-chain state, or active subscriptions.
    pub fn clear_frames(&mut self) {
        self.anchor_iframe = None;
        self.delta_tail.clear();
        self.gop_generation = self.gop_generation.wrapping_add(1);
    }

    /// Clear publisher-owned stream state at publisher disconnect or match/stage
    /// boundaries WITHOUT clearing live 2P or spectator subscription references.
    pub fn clear_publish_state(&mut self) {
        self.clear_frames();
        self.chain_broken = false;
        self.last_ingest_at = None;
        self.idle_since = None;
        self.awaiting_natural_anchor_until = None;
        self.epoch_id = 0;
        self.last_req_iframe_at = None;
        self.publish_generation = self.publish_generation.wrapping_add(1);
    }

    /// Full seat reset (match boundary / room teardown): clears both publish state
    /// and all subscription references.
    pub fn reset_seat(&mut self) {
        self.clear_publish_state();
        self.subscribers.clear();
        self.anon_subscribers = 0;
    }

    /// Ingest a V2 wire frame only when at least one subscriber (viewer or Coop 2P)
    /// currently demands this seat. Rejects late/in-flight `RS` packets at zero demand.
    pub fn ingest_if_demanded(&mut self, wire: WireBytes, now: Instant) -> IngestResult {
        if !self.has_subscribers() {
            return IngestResult::RejectedNoDemand;
        }
        self.ingest(wire, now)
    }

    /// Ingest a single V2 wire frame from 1P without decompressing its payload.
    pub fn ingest(&mut self, wire: WireBytes, now: Instant) -> IngestResult {
        if wire.len() > MAX_WIRE_FRAME_BYTES {
            return IngestResult::RejectedInvalid;
        }
        let Ok(header) = RelaySyncHeaderV2::parse(&wire) else {
            return IngestResult::RejectedInvalid;
        };
        if header.is_bundle() || header.seat_index() != self.seat_index {
            return IngestResult::RejectedInvalid;
        }
        if header.is_iframe() {
            if header.base_seq != 0 {
                return IngestResult::RejectedInvalid;
            }
            self.epoch_id = header.epoch_id;
            self.anchor_iframe = Some(CachedSyncFrame { header, wire });
            self.delta_tail.clear();
            self.chain_broken = false;
            self.awaiting_natural_anchor_until = None;
            self.last_ingest_at = Some(now);
            self.gop_generation = self.gop_generation.wrapping_add(1);
            return IngestResult::AcceptedIFrame;
        }

        let valid_chain = !self.chain_broken
            && self.anchor_iframe.is_some()
            && header.epoch_id == self.epoch_id
            && self.head_seq().is_some_and(|head| {
                header.base_seq == head && header.frame_seq == next_frame_seq(head)
            })
            && self.delta_tail.len() < MAX_GOP_TAIL;

        if valid_chain {
            self.delta_tail.push_back(CachedSyncFrame { header, wire });
            self.last_ingest_at = Some(now);
            IngestResult::AcceptedPFrame
        } else {
            if self.anchor_iframe.is_none()
                && let Some(until) = self.awaiting_natural_anchor_until
            {
                if now < until {
                    return IngestResult::BrokenChain { req_iframe: None };
                }
                self.awaiting_natural_anchor_until = None;
            }
            self.chain_broken = true;
            let expected_epoch = if self.epoch_id != 0 {
                self.epoch_id
            } else {
                header.epoch_id
            };
            let req_iframe = self.try_issue_req_iframe(expected_epoch, now);
            IngestResult::BrokenChain { req_iframe }
        }
    }

    fn try_issue_req_iframe(&mut self, expected_epoch: u16, now: Instant) -> Option<ReqIframeV2> {
        let allowed = self
            .last_req_iframe_at
            .is_none_or(|prev| now.saturating_duration_since(prev) >= REQ_IFRAME_COOLDOWN);
        if !allowed {
            return None;
        }
        self.last_req_iframe_at = Some(now);
        Some(ReqIframeV2 {
            seat_index: self.seat_index,
            expected_epoch,
        })
    }

    fn handle_zero_to_one_wake(&mut self, now: Instant) -> Option<ReqIframeV2> {
        let was_short_idle = self
            .idle_since
            .take()
            .is_some_and(|idle_at| now.saturating_duration_since(idle_at) < STALE_WAKE_THRESHOLD);
        let recent_ingest = self
            .last_ingest_at
            .is_some_and(|ingest_at| now.saturating_duration_since(ingest_at) < STALE_WAKE_THRESHOLD);
        if !self.chain_broken && recent_ingest && (self.anchor_iframe.is_some() || was_short_idle) {
            if self.anchor_iframe.is_none() {
                self.awaiting_natural_anchor_until = Some(now + STALE_WAKE_THRESHOLD);
            }
            return None;
        }
        self.awaiting_natural_anchor_until = None;
        let expected_epoch = self.epoch_id;
        self.clear_frames();
        self.try_issue_req_iframe(expected_epoch, now)
    }

    /// Register a subscriber with a unique idempotent one-shot `SubToken`.
    pub fn subscribe(&mut self, now: Instant) -> (SubToken, Option<ReqIframeV2>) {
        let prev = self.subscriber_count();
        let id = self.next_sub_id;
        self.next_sub_id = self.next_sub_id.wrapping_add(1).max(1);
        self.subscribers.insert(id);
        let wake = if prev == 0 {
            self.handle_zero_to_one_wake(now)
        } else {
            None
        };
        (SubToken(id), wake)
    }

    /// Release a previously issued `SubToken`. Idempotent: releasing an already-released
    /// token is a safe no-op returning `false`.
    pub fn unsubscribe(&mut self, token: SubToken, now: Instant) -> bool {
        if !self.subscribers.remove(&token.0) {
            return false;
        }
        if !self.has_subscribers() {
            self.idle_since = Some(now);
            self.awaiting_natural_anchor_until = None;
            self.clear_frames();
        }
        true
    }

    /// Register an anonymous subscriber (Coop 2P or Spectator).
    /// ONLY the `0 -> 1` wake transition may emit a cooldown-protected `REQ_IFRAME`
    /// if the stream is unestablished, broken, or genuinely idle (`>= 2,500 ms`).
    /// Short leave/re-entry (`< 2,500 ms`) and all `N >= 1` joins are strictly
    /// isolated from 1P.
    pub fn on_subscriber_added(&mut self, now: Instant) -> Option<ReqIframeV2> {
        let prev = self.subscriber_count();
        self.anon_subscribers = self.anon_subscribers.saturating_add(1);
        if prev != 0 {
            return None;
        }
        self.handle_zero_to_one_wake(now)
    }

    /// Unregister an anonymous subscriber at an explicit timestamp.
    pub fn on_subscriber_removed_at(&mut self, now: Instant) {
        if self.anon_subscribers == 0 {
            return;
        }
        self.anon_subscribers -= 1;
        if !self.has_subscribers() {
            self.idle_since = Some(now);
            self.awaiting_natural_anchor_until = None;
            self.clear_frames();
        }
    }

    /// Unregister an anonymous subscriber. When count drops to 0, record `idle_since`
    /// and reclaim GOP frame memory while keeping stream liveness for short re-entry.
    pub fn on_subscriber_removed(&mut self) {
        self.on_subscriber_removed_at(Instant::now());
    }

    /// Compute resume frames for `(have_epoch, have_seq)` without ever disturbing 1P.
    pub fn plan_resume(&self, have_epoch: u16, have_seq: u32) -> ResumePlan {
        let Some(anchor) = &self.anchor_iframe else {
            return ResumePlan::Empty;
        };
        let anchor_seq = anchor.header.frame_seq;
        let head_seq = self.head_seq().unwrap_or(anchor_seq);
        if have_epoch != 0
            && have_epoch == self.epoch_id
            && frame_seq_in_range(have_seq, anchor_seq, head_seq)
        {
            let frames: Vec<WireBytes> = self
                .delta_tail
                .iter()
                .filter(|f| frame_seq_after(f.header.frame_seq, have_seq))
                .map(|f| f.wire.clone())
                .collect();
            return ResumePlan::HotDeltaResume(frames);
        }
        let mut frames = Vec::with_capacity(1 + self.delta_tail.len());
        frames.push(anchor.wire.clone());
        frames.extend(self.delta_tail.iter().map(|f| f.wire.clone()));
        ResumePlan::FullGopCatchup(frames)
    }

    /// Collect all cached frames strictly after `after_seq` inside the current GOP.
    fn cached_frames_after(&self, after_seq: u32) -> Option<Vec<&CachedSyncFrame>> {
        let anchor = self.anchor_iframe.as_ref()?;
        let anchor_seq = anchor.header.frame_seq;
        let head_seq = self.head_seq().unwrap_or(anchor_seq);
        if !frame_seq_in_range(after_seq, anchor_seq, head_seq) {
            return None;
        }
        let mut out = Vec::new();
        for f in &self.delta_tail {
            if frame_seq_after(f.header.frame_seq, after_seq) {
                out.push(f);
            }
        }
        Some(out)
    }

    /// Collect the full active GOP `[anchor_iframe, delta_tail...]`.
    fn cached_full_gop_frames(&self) -> Option<Vec<&CachedSyncFrame>> {
        let anchor = self.anchor_iframe.as_ref()?;
        let mut out = Vec::with_capacity(1 + self.delta_tail.len());
        out.push(anchor);
        out.extend(self.delta_tail.iter());
        Some(out)
    }
}

#[derive(Debug, Clone)]
pub struct ViewerSyncCursor {
    pub tier: ViewerTier,
    pub target_seat: Option<u8>,
    pub switch_gen: u8,
    pub last_epoch: u16,
    pub last_sent_seq: u32,
    pub needs_resync: bool,
    last_publish_generation: u64,
    skipped_oversized_gop: Option<u64>,
}

impl ViewerSyncCursor {
    pub fn new(tier: ViewerTier) -> Self {
        Self {
            tier,
            target_seat: None,
            switch_gen: 0,
            last_epoch: 0,
            last_sent_seq: 0,
            needs_resync: true,
            last_publish_generation: 0,
            skipped_oversized_gop: None,
        }
    }

    /// Apply a `CURSOR_SUB` or `WATCH_SEAT` switch using cached GOP state only.
    /// Rejects strictly retrograde `switch_gen` values (returning `false`).
    pub fn try_apply_cursor_sub(&mut self, sub: CursorSubV2, cache: Option<&SeatSyncCache>) -> bool {
        if is_retrograde_switch_gen(self.switch_gen, sub.switch_gen) {
            return false;
        }
        if sub.switch_gen != 0 {
            self.switch_gen = sub.switch_gen;
        }
        self.skipped_oversized_gop = None;
        if sub.target_seat == 0 {
            self.target_seat = None;
            self.last_epoch = 0;
            self.last_sent_seq = 0;
            self.needs_resync = true;
            return true;
        }
        let seat_idx = sub.target_seat - 1;
        self.target_seat = Some(seat_idx);
        if let Some(cache) = cache
            && let (Some(anchor_seq), Some(head_seq)) = (cache.anchor_seq(), cache.head_seq())
            && sub.have_epoch != 0
            && sub.have_epoch == cache.epoch_id()
            && frame_seq_in_range(sub.have_seq, anchor_seq, head_seq)
        {
            // HotDeltaResume: anchor already held by viewer; only send tail > have_seq.
            self.last_epoch = sub.have_epoch;
            self.last_sent_seq = sub.have_seq;
            self.last_publish_generation = cache.publish_generation();
            self.needs_resync = false;
        } else {
            self.last_epoch = 0;
            self.last_sent_seq = 0;
            self.needs_resync = true;
        }
        true
    }

    /// Apply a `CURSOR_SUB` or `WATCH_SEAT` switch using cached GOP state only.
    pub fn apply_cursor_sub(&mut self, sub: CursorSubV2, cache: Option<&SeatSyncCache>) {
        let _ = self.try_apply_cursor_sub(sub, cache);
    }

    /// Apply a viewer `SYNC_NACK` purely against the server's cache (zero upstream impact).
    pub fn apply_nack(&mut self, nack: SyncNackV2, cache: &SeatSyncCache) {
        if self.target_seat != Some(nack.seat_index) {
            return;
        }
        self.skipped_oversized_gop = None;
        if let (Some(anchor_seq), Some(head_seq)) = (cache.anchor_seq(), cache.head_seq())
            && nack.epoch_id != 0
            && nack.epoch_id == cache.epoch_id()
            && frame_seq_in_range(nack.last_good_seq, anchor_seq, head_seq)
        {
            self.last_epoch = nack.epoch_id;
            self.last_sent_seq = nack.last_good_seq;
            self.last_publish_generation = cache.publish_generation();
            self.needs_resync = false;
        } else {
            self.needs_resync = true;
        }
    }

    pub fn is_in_current_gop(&self, cache: &SeatSyncCache) -> bool {
        let (Some(anchor_seq), Some(head_seq)) = (cache.anchor_seq(), cache.head_seq()) else {
            return false;
        };
        !self.needs_resync
            && self.last_publish_generation == cache.publish_generation()
            && self.last_epoch == cache.epoch_id()
            && frame_seq_in_range(self.last_sent_seq, anchor_seq, head_seq)
    }

    pub fn has_pending_frames(&self, cache: &SeatSyncCache) -> bool {
        let Some(head_seq) = cache.head_seq() else {
            return false;
        };
        if self.skipped_oversized_gop == Some(cache.gop_generation()) {
            return false;
        }
        !self.is_in_current_gop(cache) || self.last_sent_seq != head_seq
    }

    /// Dispatch up to `max_frames` individual frames in strict causal order (for LAN UDP queues).
    /// Advances `last_sent_seq` ONLY to the last frame actually returned.
    pub fn next_dispatch_frames(&mut self, cache: &SeatSyncCache, max_frames: usize) -> CursorDispatch {
        if self.target_seat != Some(cache.seat_index) {
            return CursorDispatch::Idle;
        }
        let Some(head_seq) = cache.head_seq() else {
            return CursorDispatch::Idle;
        };
        let in_current_gop = self.is_in_current_gop(cache);
        if in_current_gop && self.last_sent_seq == head_seq {
            return CursorDispatch::Idle;
        }
        if max_frames == 0 {
            self.needs_resync = true;
            return CursorDispatch::BudgetDeferred;
        }
        let frames = if !in_current_gop {
            let Some(gop) = cache.cached_full_gop_frames() else {
                return CursorDispatch::Idle;
            };
            gop
        } else {
            let Some(pending) = cache.cached_frames_after(self.last_sent_seq) else {
                self.needs_resync = true;
                return CursorDispatch::Idle;
            };
            if pending.is_empty() {
                return CursorDispatch::Idle;
            }
            pending
        };
        let take = frames.len().min(max_frames);
        let slice = &frames[..take];
        let packets: Vec<WireBytes> = slice.iter().map(|f| f.wire.clone()).collect();
        let total_bytes: usize = packets.iter().map(|p| p.len()).sum();
        self.last_epoch = cache.epoch_id();
        self.last_sent_seq = slice[take - 1].header.frame_seq;
        self.last_publish_generation = cache.publish_generation();
        self.needs_resync = false;
        self.skipped_oversized_gop = None;
        CursorDispatch::Send {
            packets,
            bytes: total_bytes,
            is_full_gop: !in_current_gop,
        }
    }

    /// Compute the next causally valid bounded dispatch, enforcing `allow_bytes` for
    /// BOTH `CoopPartner` and `Spectator` and capping each emitted packet to
    /// `max_packet_bytes` so GOP catchup never exceeds single-frame token-bucket burst.
    ///
    /// Returns `(dispatch, has_more_in_gop)`.
    pub fn next_dispatch_enforced(
        &mut self,
        cache: &SeatSyncCache,
        use_bundles: bool,
        max_bundle_bytes: usize,
        max_packet_bytes: usize,
        allow_bytes: impl FnMut(usize) -> bool,
    ) -> (CursorDispatch, bool) {
        self.next_dispatch_core(cache, use_bundles, max_bundle_bytes, max_packet_bytes, true, allow_bytes)
    }

    /// Compute the next causally valid dispatch for this viewer.
    ///
    /// - `ViewerTier::CoopPartner`: bypasses spectator soft throttling when called via
    ///   this helper (online `/coop/frame` uses `next_dispatch_enforced` to enforce
    ///   per-pair and global hard egress limits while still exempting spectator soft limits).
    /// - `ViewerTier::Spectator`: respects `allow_bytes` per bounded packet. If budget is
    ///   denied, `last_sent_seq` is NOT advanced. If congestion lasts until a new 2-second
    ///   I-frame replaces the GOP, the cursor atomically jumps to the new anchor I-frame.
    pub fn next_dispatch(
        &mut self,
        cache: &SeatSyncCache,
        use_bundles: bool,
        max_bundle_bytes: usize,
        allow_bytes: impl FnMut(usize) -> bool,
    ) -> CursorDispatch {
        let cap = if use_bundles {
            max_bundle_bytes.min(MAX_BUNDLE_BYTES)
        } else {
            usize::MAX
        };
        let (dispatch, _) = self.next_dispatch_core(
            cache,
            use_bundles,
            max_bundle_bytes,
            cap,
            false,
            allow_bytes,
        );
        dispatch
    }

    fn next_dispatch_core(
        &mut self,
        cache: &SeatSyncCache,
        use_bundles: bool,
        max_bundle_bytes: usize,
        max_packet_bytes: usize,
        enforce_for_coop: bool,
        allow_bytes: impl FnMut(usize) -> bool,
    ) -> (CursorDispatch, bool) {
        let Some(head_seq) = cache.head_seq() else {
            return (CursorDispatch::Idle, false);
        };
        if self.skipped_oversized_gop == Some(cache.gop_generation()) {
            return (CursorDispatch::Idle, false);
        }

        let in_current_gop = self.is_in_current_gop(cache);
        if in_current_gop && self.last_sent_seq == head_seq {
            return (CursorDispatch::Idle, false);
        }

        let frames = if !in_current_gop {
            let Some(gop) = cache.cached_full_gop_frames() else {
                return (CursorDispatch::Idle, false);
            };
            gop
        } else {
            let Some(pending) = cache.cached_frames_after(self.last_sent_seq) else {
                self.needs_resync = true;
                return (CursorDispatch::Idle, false);
            };
            if pending.is_empty() {
                return (CursorDispatch::Idle, false);
            }
            pending
        };

        if max_packet_bytes < usize::MAX && frames[0].wire.len() > max_packet_bytes {
            // Single frame exceeds hard bucket capacity; wait for next anchor instead of spinning.
            self.skipped_oversized_gop = Some(cache.gop_generation());
            self.needs_resync = true;
            return (CursorDispatch::Idle, false);
        }

        let (packets, consumed, total_bytes) = if !use_bundles {
            if max_packet_bytes < usize::MAX {
                let wire = frames[0].wire.clone();
                let len = wire.len();
                (vec![wire], 1usize, len)
            } else {
                let packets: Vec<WireBytes> = frames.iter().map(|f| f.wire.clone()).collect();
                let total: usize = packets.iter().map(|p| p.len()).sum();
                (packets, frames.len(), total)
            }
        } else {
            let bundle_limit = max_bundle_bytes.min(MAX_BUNDLE_BYTES).min(max_packet_bytes);
            if frames.len() == 1 || bundle_limit < HEADER_SIZE + 2 + frames[0].wire.len() {
                let wire = frames[0].wire.clone();
                let len = wire.len();
                (vec![wire], 1usize, len)
            } else {
                let mut end = 0usize;
                let mut size = HEADER_SIZE;
                while end < frames.len() {
                    let entry_len = 2 + frames[end].wire.len();
                    if end > 0 && size + entry_len > bundle_limit {
                        break;
                    }
                    size += entry_len;
                    end += 1;
                    if end >= usize::from(u16::MAX) {
                        break;
                    }
                }
                if end == 1 {
                    let wire = frames[0].wire.clone();
                    let len = wire.len();
                    (vec![wire], 1usize, len)
                } else {
                    let raw_wires: Vec<WireBytes> =
                        frames[..end].iter().map(|f| f.wire.clone()).collect();
                    let packed = match pack_sync_bundles(&raw_wires, bundle_limit) {
                        Ok(b) => b,
                        Err(_) => {
                            let wire = frames[0].wire.clone();
                            let len = wire.len();
                            return self.finish_dispatch(
                                cache,
                                in_current_gop,
                                vec![wire],
                                len,
                                frames[0].header.frame_seq,
                                frames.len() > 1,
                                enforce_for_coop,
                                allow_bytes,
                            );
                        }
                    };
                    let total: usize = packed.iter().map(|p| p.len()).sum();
                    (packed, end, total)
                }
            }
        };

        let last_seq = frames[consumed - 1].header.frame_seq;
        let has_more = consumed < frames.len();
        self.finish_dispatch(
            cache,
            in_current_gop,
            packets,
            total_bytes,
            last_seq,
            has_more,
            enforce_for_coop,
            allow_bytes,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn finish_dispatch(
        &mut self,
        cache: &SeatSyncCache,
        in_current_gop: bool,
        packets: Vec<WireBytes>,
        total_bytes: usize,
        last_seq: u32,
        has_more: bool,
        enforce_for_coop: bool,
        mut allow_bytes: impl FnMut(usize) -> bool,
    ) -> (CursorDispatch, bool) {
        let permitted = match self.tier {
            ViewerTier::CoopPartner if !enforce_for_coop => true,
            ViewerTier::CoopPartner | ViewerTier::Spectator => allow_bytes(total_bytes),
        };
        if !permitted {
            if !in_current_gop {
                self.needs_resync = true;
            }
            return (CursorDispatch::BudgetDeferred, true);
        }
        self.last_epoch = cache.epoch_id();
        self.last_sent_seq = last_seq;
        self.last_publish_generation = cache.publish_generation();
        self.needs_resync = false;
        self.skipped_oversized_gop = None;
        (
            CursorDispatch::Send {
                packets,
                bytes: total_bytes,
                is_full_gop: !in_current_gop,
            },
            has_more,
        )
    }
}

/// Room-wide collection of 4 per-seat GOP caches (shared across Coop 2P and Spectators).
pub struct RoomSyncV2Cache {
    seats: [SeatSyncCache; ROOM_SEATS],
}

impl Default for RoomSyncV2Cache {
    fn default() -> Self {
        Self::new()
    }
}

impl RoomSyncV2Cache {
    pub fn new() -> Self {
        Self {
            seats: std::array::from_fn(|idx| SeatSyncCache::new(idx as u8)),
        }
    }

    pub fn seat(&self, seat_idx: usize) -> Option<&SeatSyncCache> {
        self.seats.get(seat_idx)
    }

    pub fn seat_mut(&mut self, seat_idx: usize) -> Option<&mut SeatSyncCache> {
        self.seats.get_mut(seat_idx)
    }

    /// Clear publisher-owned cache state across all seats while preserving live
    /// subscriber tokens (e.g. persistent Coop 2P `/coop/frame` subscriptions).
    pub fn reset_publish_state_all(&mut self) {
        for seat in &mut self.seats {
            seat.clear_publish_state();
        }
    }

    /// Full room teardown reset: clears publish state and all subscriber tokens.
    pub fn reset_all(&mut self) {
        for seat in &mut self.seats {
            seat.reset_seat();
        }
    }

    pub fn total_cached_bytes(&self) -> usize {
        self.seats.iter().map(SeatSyncCache::cached_wire_bytes).sum()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sync_v2::{
        CODEC_RAW, HEADER_SIZE, RelaySyncHeaderV2, SEC_ENV_HUD, unpack_sync_bundle,
        wire_bytes_from_vec,
    };

    fn make_frame(
        seat: u8,
        epoch: u16,
        seq: u32,
        base: u32,
        iframe: bool,
        payload_len: usize,
    ) -> WireBytes {
        let hdr = RelaySyncHeaderV2::new_single(
            iframe,
            false,
            CODEC_RAW,
            0,
            seat,
            payload_len as u16,
            epoch,
            if payload_len > 0 { SEC_ENV_HUD } else { 0 },
            seq,
            base,
            seq * 3,
        );
        let mut buf = Vec::with_capacity(HEADER_SIZE + payload_len);
        hdr.write_bytes(&mut buf);
        buf.resize(HEADER_SIZE + payload_len, 0x5A);
        wire_bytes_from_vec(buf)
    }

    #[test]
    fn gop_rotation_and_midgame_join_full_gop_catchup() {
        let t0 = Instant::now();
        let mut cache = SeatSyncCache::new(0);
        assert_eq!(cache.ingest(make_frame(0, 1, 1, 0, true, 3000), t0), IngestResult::AcceptedIFrame);
        for seq in 2..=10 {
            assert_eq!(
                cache.ingest(make_frame(0, 1, seq, seq - 1, false, 400), t0 + Duration::from_millis(seq as u64 * 33)),
                IngestResult::AcceptedPFrame
            );
        }
        assert_eq!(cache.anchor_seq(), Some(1));
        assert_eq!(cache.head_seq(), Some(10));

        // Mid-game spectator joins -> receives FullGopCatchup packed in SyncBundle (seqs 1..=10).
        let mut cursor = ViewerSyncCursor::new(ViewerTier::Spectator);
        cursor.apply_cursor_sub(
            CursorSubV2 { target_seat: 1, switch_gen: 1, have_epoch: 0, have_seq: 0, flags: 0 },
            Some(&cache),
        );
        let dispatch = cursor.next_dispatch(&cache, true, MAX_BUNDLE_BYTES, |_| true);
        let CursorDispatch::Send { packets, is_full_gop, .. } = dispatch else {
            panic!("expected FullGopCatchup Send");
        };
        assert!(is_full_gop);
        assert_eq!(packets.len(), 1);
        let subs = unpack_sync_bundle(&packets[0]).unwrap();
        assert_eq!(subs.len(), 10);
        for (idx, sub) in subs.iter().enumerate() {
            let h = RelaySyncHeaderV2::parse(sub).unwrap();
            let expected_seq = (idx + 1) as u32;
            assert_eq!(h.frame_seq, expected_seq);
            assert_eq!(h.base_seq, if expected_seq == 1 { 0 } else { expected_seq - 1 });
        }
        assert_eq!(cursor.last_sent_seq, 10);
        assert_eq!(cursor.next_dispatch(&cache, true, MAX_BUNDLE_BYTES, |_| true), CursorDispatch::Idle);
    }

    #[test]
    fn f8_switch_hot_delta_resume_and_cross_gop_fallback() {
        let t0 = Instant::now();
        let mut cache = SeatSyncCache::new(1);
        assert_eq!(cache.ingest(make_frame(1, 3, 50, 0, true, 3000), t0), IngestResult::AcceptedIFrame);
        for seq in 51..=60 {
            assert_eq!(cache.ingest(make_frame(1, 3, seq, seq - 1, false, 350), t0), IngestResult::AcceptedPFrame);
        }

        // Viewer switches back to seat 2 carrying (epoch=3, have_seq=56) -> HotDeltaResume (57..=60, 0 I-Frames).
        let mut cursor = ViewerSyncCursor::new(ViewerTier::Spectator);
        cursor.apply_cursor_sub(
            CursorSubV2 { target_seat: 2, switch_gen: 2, have_epoch: 3, have_seq: 56, flags: 0 },
            Some(&cache),
        );
        let CursorDispatch::Send { packets, is_full_gop, .. } =
            cursor.next_dispatch(&cache, true, MAX_BUNDLE_BYTES, |_| true)
        else {
            panic!("expected HotDeltaResume");
        };
        assert!(!is_full_gop);
        let subs = unpack_sync_bundle(&packets[0]).unwrap();
        let seqs: Vec<u32> = subs.iter().map(|s| RelaySyncHeaderV2::parse(s).unwrap().frame_seq).collect();
        assert_eq!(seqs, vec![57, 58, 59, 60]);
        assert!(!RelaySyncHeaderV2::parse(subs[0]).unwrap().is_iframe());

        // New GOP arrives (anchor=61) -> old cursor (have_seq=56 < 61) falls back to FullGopCatchup!
        assert_eq!(cache.ingest(make_frame(1, 3, 61, 0, true, 3000), t0 + Duration::from_secs(2)), IngestResult::AcceptedIFrame);
        assert_eq!(cache.ingest(make_frame(1, 3, 62, 61, false, 350), t0 + Duration::from_secs(2)), IngestResult::AcceptedPFrame);
        let mut old_viewer = ViewerSyncCursor::new(ViewerTier::Spectator);
        old_viewer.apply_cursor_sub(
            CursorSubV2 { target_seat: 2, switch_gen: 3, have_epoch: 3, have_seq: 56, flags: 0 },
            Some(&cache),
        );
        let CursorDispatch::Send { packets, is_full_gop, .. } =
            old_viewer.next_dispatch(&cache, true, MAX_BUNDLE_BYTES, |_| true)
        else {
            panic!("expected fallback FullGopCatchup");
        };
        assert!(is_full_gop);
        let subs = unpack_sync_bundle(&packets[0]).unwrap();
        assert_eq!(subs.len(), 2);
        assert!(RelaySyncHeaderV2::parse(subs[0]).unwrap().is_iframe());
        assert_eq!(RelaySyncHeaderV2::parse(subs[0]).unwrap().frame_seq, 61);
    }

    #[test]
    fn upstream_gap_drops_orphan_pframes_cooldown_req_iframe_and_recovers() {
        let t0 = Instant::now();
        let mut cache = SeatSyncCache::new(0);
        assert_eq!(cache.ingest(make_frame(0, 1, 1, 0, true, 1000), t0), IngestResult::AcceptedIFrame);
        assert_eq!(cache.ingest(make_frame(0, 1, 2, 1, false, 300), t0), IngestResult::AcceptedPFrame);

        // Missing seq=3 -> seq=4 arrives with base=3 != head(2) -> BrokenChain + REQ_IFRAME
        let res1 = cache.ingest(make_frame(0, 1, 4, 3, false, 300), t0 + Duration::from_millis(100));
        assert_eq!(res1, IngestResult::BrokenChain { req_iframe: Some(ReqIframeV2 { seat_index: 0, expected_epoch: 1 }) });
        assert!(cache.is_chain_broken());
        assert_eq!(cache.head_seq(), Some(2));

        // 200ms later (< 500ms cooldown): another orphan P-Frame rejected with NO duplicate REQ_IFRAME.
        let res2 = cache.ingest(make_frame(0, 1, 5, 4, false, 300), t0 + Duration::from_millis(300));
        assert_eq!(res2, IngestResult::BrokenChain { req_iframe: None });

        // 600ms later (>= 500ms cooldown): emits another REQ_IFRAME.
        let res3 = cache.ingest(make_frame(0, 1, 6, 5, false, 300), t0 + Duration::from_millis(700));
        assert_eq!(res3, IngestResult::BrokenChain { req_iframe: Some(ReqIframeV2 { seat_index: 0, expected_epoch: 1 }) });

        // New I-Frame arrives -> recovers chain immediately.
        assert_eq!(cache.ingest(make_frame(0, 1, 7, 0, true, 1000), t0 + Duration::from_millis(750)), IngestResult::AcceptedIFrame);
        assert!(!cache.is_chain_broken());
        assert_eq!(cache.ingest(make_frame(0, 1, 8, 7, false, 300), t0 + Duration::from_millis(783)), IngestResult::AcceptedPFrame);
        assert_eq!(cache.head_seq(), Some(8));
    }

    #[test]
    fn upstream_isolation_50_viewers_churn_switch_and_nack_emit_zero_req_iframe() {
        let t0 = Instant::now();
        let mut cache = SeatSyncCache::new(0);
        // Active stream with 1 baseline subscriber already watching (e.g. Coop 2P).
        assert_eq!(cache.ingest(make_frame(0, 5, 1, 0, true, 2000), t0), IngestResult::AcceptedIFrame);
        assert_eq!(cache.on_subscriber_added(t0), None);
        for seq in 2..=20 {
            assert_eq!(cache.ingest(make_frame(0, 5, seq, seq - 1, false, 300), t0), IngestResult::AcceptedPFrame);
        }

        // 50 spectators join, spam F8 switches, spam SYNC_NACKs, and leave -> strictly 0 REQ_IFRAME to 1P!
        let mut req_count = 0usize;
        for i in 0..50u32 {
            let now = t0 + Duration::from_millis(i as u64 * 10);
            if cache.on_subscriber_added(now).is_some() {
                req_count += 1;
            }
            let mut cursor = ViewerSyncCursor::new(ViewerTier::Spectator);
            cursor.apply_cursor_sub(
                CursorSubV2 { target_seat: 1, switch_gen: (i as u8).wrapping_add(1), have_epoch: 5, have_seq: i % 15, flags: 0 },
                Some(&cache),
            );
            let _ = cursor.next_dispatch(&cache, true, MAX_BUNDLE_BYTES, |_| true);
            cursor.apply_nack(SyncNackV2 { seat_index: 0, epoch_id: 5, last_good_seq: 1 }, &cache);
            let _ = cursor.next_dispatch(&cache, true, MAX_BUNDLE_BYTES, |_| true);
            cache.on_subscriber_removed();
        }
        assert_eq!(req_count, 0, "viewer churn/switch/NACK must never trigger REQ_IFRAME");
        assert_eq!(cache.subscriber_count(), 1);
    }

    #[test]
    fn slow_spectator_whole_gop_skip_preserves_strict_causal_continuity() {
        let t0 = Instant::now();
        let mut cache = SeatSyncCache::new(0);
        let mut slow = ViewerSyncCursor::new(ViewerTier::Spectator);
        let mut coop = ViewerSyncCursor::new(ViewerTier::CoopPartner);
        slow.apply_cursor_sub(CursorSubV2 { target_seat: 1, switch_gen: 1, have_epoch: 0, have_seq: 0, flags: 0 }, None);
        coop.apply_cursor_sub(CursorSubV2 { target_seat: 1, switch_gen: 1, have_epoch: 0, have_seq: 0, flags: 0 }, None);

        let mut slow_received: Vec<RelaySyncHeaderV2> = Vec::new();
        let mut coop_received: Vec<RelaySyncHeaderV2> = Vec::new();
        let mut slow_budget: isize = 0;

        // Feed 3 GOPs * 40 frames = 120 frames.
        for gop in 0..3u32 {
            for offset in 0..40u32 {
                let seq = gop * 40 + offset + 1;
                let iframe = offset == 0;
                let base = if iframe { 0 } else { seq - 1 };
                let size = if iframe { 3000 } else { 400 };
                let now = t0 + Duration::from_millis(seq as u64 * 50);
                let res = cache.ingest(make_frame(0, 1, seq, base, iframe, size), now);
                assert!(matches!(res, IngestResult::AcceptedIFrame | IngestResult::AcceptedPFrame));

                // Coop 2P receives every frame with zero spectator soft throttling.
                if let CursorDispatch::Send { packets, .. } = coop.next_dispatch(&cache, true, MAX_BUNDLE_BYTES, |_| false) {
                    for p in packets {
                        for sub in unpack_sync_bundle(&p).unwrap() {
                            coop_received.push(RelaySyncHeaderV2::parse(sub).unwrap());
                        }
                    }
                }

                // Slow spectator gets a tiny trickle budget (only enough for ~1 GOP catchup + a few frames).
                slow_budget = (slow_budget + 250).min(25_000);
                if let CursorDispatch::Send { packets, .. } = slow.next_dispatch(&cache, true, MAX_BUNDLE_BYTES, |need| {
                    if slow_budget >= need as isize {
                        slow_budget -= need as isize;
                        true
                    } else {
                        false
                    }
                }) {
                    for p in packets {
                        for sub in unpack_sync_bundle(&p).unwrap() {
                            slow_received.push(RelaySyncHeaderV2::parse(sub).unwrap());
                        }
                    }
                }
            }
        }

        // Coop 2P got all 120 frames uninterrupted.
        assert_eq!(coop_received.len(), 120);
        // Slow spectator got fewer frames (skipped congested GOPs), and EVERY pair is causally valid!
        assert!(!slow_received.is_empty() && slow_received.len() < 120);
        assert!(slow_received[0].is_iframe(), "first frame must be an I-Frame");
        for win in slow_received.windows(2) {
            let prev = win[0];
            let curr = win[1];
            let valid = curr.is_iframe() || (curr.epoch_id == prev.epoch_id && curr.base_seq == prev.frame_seq);
            assert!(valid, "causal break detected: prev={prev:?} curr={curr:?}");
        }
    }

    #[test]
    fn zero_to_one_to_zero_wake_clears_stale_cache_and_reclaims_memory() {
        let t0 = Instant::now();
        let mut cache = SeatSyncCache::new(2);
        assert_eq!(cache.ingest(make_frame(2, 1, 1, 0, true, 4096), t0), IngestResult::AcceptedIFrame);
        assert_eq!(cache.ingest(make_frame(2, 1, 2, 1, false, 512), t0), IngestResult::AcceptedPFrame);
        assert!(cache.cached_wire_bytes() > 4500);

        // 0 -> 1 after >2500ms stale -> clears stale cache and emits 1 REQ_IFRAME.
        let wake = cache.on_subscriber_added(t0 + Duration::from_secs(4));
        assert_eq!(wake, Some(ReqIframeV2 { seat_index: 2, expected_epoch: 1 }));
        assert_eq!(cache.cached_wire_bytes(), 0);
        assert!(!cache.has_anchor());

        // 1P responds with fresh I-Frame.
        assert_eq!(cache.ingest(make_frame(2, 1, 10, 0, true, 4096), t0 + Duration::from_secs(4)), IngestResult::AcceptedIFrame);
        assert!(cache.cached_wire_bytes() > 4000);

        // 1 -> 2 -> 1 -> 0: leaving to 0 clears cache immediately.
        assert_eq!(cache.on_subscriber_added(t0 + Duration::from_secs(4)), None);
        cache.on_subscriber_removed();
        assert!(cache.has_anchor());
        cache.on_subscriber_removed();
        assert!(!cache.has_anchor());
        assert_eq!(cache.cached_wire_bytes(), 0);
    }

    #[test]
    fn benchmark_200_seats_memory_and_1_to_30_zero_copy_fanout() {
        let t0 = Instant::now();
        let mut rooms: Vec<RoomSyncV2Cache> = (0..50).map(|_| RoomSyncV2Cache::new()).collect();
        // 50 rooms * 4 seats = 200 active P4-load SeatSyncCaches:
        // 1 I-Frame (~4.8 KiB) + 59 P-Frames (~600 B each) = ~40 KiB per seat.
        for room in &mut rooms {
            for s in 0..ROOM_SEATS {
                let seat = room.seat_mut(s).unwrap();
                seat.ingest(make_frame(s as u8, 1, 1, 0, true, 4800), t0);
                for seq in 2..=60 {
                    seat.ingest(make_frame(s as u8, 1, seq, seq - 1, false, 600), t0);
                }
            }
        }
        let total_wire_bytes: usize = rooms.iter().map(RoomSyncV2Cache::total_cached_bytes).sum();
        let per_seat_kib = (total_wire_bytes as f64) / 200.0 / 1024.0;
        let total_mib = (total_wire_bytes as f64) / (1024.0 * 1024.0);

        // 1-to-30 zero-copy fanout micro-benchmark over 1,000 P-frames (30,000 dispatches).
        let mut bench_seat = SeatSyncCache::new(0);
        bench_seat.ingest(make_frame(0, 1, 1, 0, true, 4800), t0);
        let mut viewers: Vec<ViewerSyncCursor> = (0..30)
            .map(|i| {
                let mut c = ViewerSyncCursor::new(if i == 0 {
                    ViewerTier::CoopPartner
                } else {
                    ViewerTier::Spectator
                });
                c.apply_cursor_sub(
                    CursorSubV2 { target_seat: 1, switch_gen: 1, have_epoch: 1, have_seq: 1, flags: 0 },
                    Some(&bench_seat),
                );
                c
            })
            .collect();

        let start = Instant::now();
        let mut dispatched = 0usize;
        let mut seq = 1u32;
        for step in 0..1000u32 {
            seq += 1;
            let iframe = step % 60 == 59;
            let base = if iframe { 0 } else { seq - 1 };
            bench_seat.ingest(make_frame(0, 1, seq, base, iframe, if iframe { 4800 } else { 600 }), t0);
            for v in &mut viewers {
                if let CursorDispatch::Send { packets, .. } = v.next_dispatch(&bench_seat, true, MAX_BUNDLE_BYTES, |_| true) {
                    dispatched += packets.len();
                }
            }
        }
        let elapsed_us = start.elapsed().as_micros();
        let per_frame_us = (elapsed_us as f64) / 1000.0;
        println!(
            "BENCH_5A_CACHE seats=200 total_wire_bytes={} ({:.2} MiB) per_seat={:.2} KiB | fanout_1x30_1000frames_us={} ({:.2} us/frame) dispatched={}",
            total_wire_bytes, total_mib, per_seat_kib, elapsed_us, per_frame_us, dispatched
        );
        assert_eq!(dispatched, 30_000);
        assert!(total_mib < 12.0, "200 seats GOP cache should stay well below 12 MiB: {total_mib:.2}");
    }

    #[test]
    fn verify_cpp_p4_wire_dump_ingestion() {
        let Ok(path) = std::env::var("PVZ_SYNC_V2_WIRE_DUMP") else {
            return;
        };
        let bytes = std::fs::read(&path).expect("read C++ P4 wire dump");
        let mut off = 0usize;
        let mut cache = SeatSyncCache::new(0);
        let t0 = Instant::now();
        let mut total = 0usize;
        let mut iframes = 0usize;
        let mut pframes = 0usize;
        let mut rejected = 0usize;
        let mut max_gop_bytes = 0usize;

        while off + 4 <= bytes.len() {
            let len = u32::from_le_bytes(bytes[off..off + 4].try_into().unwrap()) as usize;
            off += 4;
            assert!(off + len <= bytes.len(), "truncated frame at frame {total}");
            let frame = &bytes[off..off + len];
            off += len;

            // 1) Zero-decompression 24B header parse (matches production server red line!)
            let hdr = RelaySyncHeaderV2::parse(frame)
                .unwrap_or_else(|e| panic!("Rust RelaySyncHeaderV2::parse failed on C++ P4 frame #{total}: {e:?}"));
            assert!(hdr.raw_payload_len > 0 && (hdr.raw_payload_len as usize) <= 32_768);
            let now = t0 + Duration::from_millis((total as u64) * 50);
            let res = cache.ingest(wire_bytes_from_vec(frame.to_vec()), now);
            match res {
                IngestResult::AcceptedIFrame => iframes += 1,
                IngestResult::AcceptedPFrame => pframes += 1,
                _ => rejected += 1,
            }
            max_gop_bytes = max_gop_bytes.max(cache.cached_wire_bytes());

            // On mid-GOP frame #25, verify both FullGopCatchup (SyncBundle) and HotDeltaResume work cleanly on real P4 bytes
            if total == 24 {
                let mut late = ViewerSyncCursor::new(ViewerTier::Spectator);
                late.apply_cursor_sub(
                    CursorSubV2 { target_seat: 1, switch_gen: 1, have_epoch: 0, have_seq: 0, flags: 0 },
                    Some(&cache),
                );
                let CursorDispatch::Send { packets, is_full_gop, .. } =
                    late.next_dispatch(&cache, true, MAX_BUNDLE_BYTES, |_| true)
                else {
                    panic!("expected FullGopCatchup on real C++ P4 GOP");
                };
                assert!(is_full_gop);
                let mut unpacked = 0usize;
                for pkt in &packets {
                    let subs = unpack_sync_bundle(pkt).expect("unpack real P4 SyncBundle");
                    unpacked += subs.len();
                }
                assert_eq!(unpacked, 25);

                let mut hot = ViewerSyncCursor::new(ViewerTier::Spectator);
                hot.apply_cursor_sub(
                    CursorSubV2 { target_seat: 1, switch_gen: 2, have_epoch: hdr.epoch_id, have_seq: 20, flags: 0 },
                    Some(&cache),
                );
                let CursorDispatch::Send { packets: hpkts, is_full_gop: his_full, .. } =
                    hot.next_dispatch(&cache, true, MAX_BUNDLE_BYTES, |_| true)
                else {
                    panic!("expected HotDeltaResume on real C++ P4 GOP");
                };
                assert!(!his_full);
                let hsubs = unpack_sync_bundle(&hpkts[0]).expect("unpack real P4 HotDeltaResume");
                assert_eq!(hsubs.len(), 5);
            }
            total += 1;
        }
        assert_eq!(off, bytes.len());
        assert_eq!(rejected, 0, "SeatSyncCache rejected {rejected} real C++ P4 frames");
        assert!(!cache.is_chain_broken());
        println!(
            "VERIFY_5B_RUST_INGEST frames={total} iframes={iframes} pframes={pframes} rejected={rejected} peak_gop_bytes={max_gop_bytes} ({:.2} KiB)",
            (max_gop_bytes as f64) / 1024.0
        );
    }

    #[test]
    fn short_idle_reentry_emits_no_ri_and_long_idle_wakes_with_ri() {
        let t0 = Instant::now();
        let mut cache = SeatSyncCache::new(0);
        let (tok1, wake1) = cache.subscribe(t0);
        assert!(wake1.is_some(), "initial 0->1 on empty seat should request I-frame");
        assert_eq!(cache.ingest_if_demanded(make_frame(0, 1, 1, 0, true, 100), t0 + Duration::from_millis(50)), IngestResult::AcceptedIFrame);
        assert_eq!(cache.ingest_if_demanded(make_frame(0, 1, 2, 1, false, 103), t0 + Duration::from_millis(100)), IngestResult::AcceptedPFrame);

        // Last subscriber leaves at t0 + 150ms, then returns 1.0s later (< 2.5s STALE_WAKE_THRESHOLD, > 500ms RI cooldown).
        let t_leave = t0 + Duration::from_millis(150);
        assert!(cache.unsubscribe(tok1, t_leave));
        assert_eq!(cache.subscriber_count(), 0);
        assert!(!cache.has_anchor());

        let t_short = t_leave + Duration::from_millis(1_000);
        let (tok2, wake_short) = cache.subscribe(t_short);
        assert!(wake_short.is_none(), "short idle (< 2.5s) must NOT trigger upstream RI");

        // Leave again and stay idle >= 2.5s -> must emit RI on 0->1 wake.
        let t_leave2 = t_short + Duration::from_millis(50);
        assert!(cache.unsubscribe(tok2, t_leave2));
        let t_long = t_leave2 + Duration::from_millis(2_600);
        let (_tok3, wake_long) = cache.subscribe(t_long);
        let ri = wake_long.expect("long idle (>= 2.5s) must emit upstream RI");
        assert_eq!(ri.seat_index, 0);
        assert_eq!(ri.expected_epoch, 1);
    }

    #[test]
    fn short_idle_reentry_suppresses_ri_on_orphan_pframes_until_timeout_or_natural_anchor() {
        let t0 = Instant::now();
        let mut cache = SeatSyncCache::new(0);
        let (tok1, wake1) = cache.subscribe(t0);
        assert!(wake1.is_some());
        assert_eq!(cache.ingest_if_demanded(make_frame(0, 1, 1, 0, true, 64), t0 + Duration::from_millis(50)), IngestResult::AcceptedIFrame);
        assert_eq!(cache.ingest_if_demanded(make_frame(0, 1, 2, 1, false, 32), t0 + Duration::from_millis(100)), IngestResult::AcceptedPFrame);

        // Last subscriber leaves at t0 + 150ms, returns 1.0s later (< 2.5s short idle, > 500ms RI cooldown).
        let t_leave = t0 + Duration::from_millis(150);
        assert!(cache.unsubscribe(tok1, t_leave));
        let t_reenter = t_leave + Duration::from_millis(1_000);
        let (tok2, wake_short) = cache.subscribe(t_reenter);
        assert!(wake_short.is_none());

        // Subsequent natural P-frames arriving 50ms and 100ms after short re-entry must emit ZERO RI!
        assert_eq!(
            cache.ingest_if_demanded(make_frame(0, 1, 3, 2, false, 32), t_reenter + Duration::from_millis(50)),
            IngestResult::BrokenChain { req_iframe: None }
        );
        assert_eq!(
            cache.ingest_if_demanded(make_frame(0, 1, 4, 3, false, 32), t_reenter + Duration::from_millis(100)),
            IngestResult::BrokenChain { req_iframe: None }
        );

        // Natural 2s GOP anchor arrives -> accepted and subsequent P-frames resume cleanly.
        assert_eq!(
            cache.ingest_if_demanded(make_frame(0, 1, 5, 0, true, 64), t_reenter + Duration::from_millis(200)),
            IngestResult::AcceptedIFrame
        );
        assert_eq!(
            cache.ingest_if_demanded(make_frame(0, 1, 6, 5, false, 32), t_reenter + Duration::from_millis(250)),
            IngestResult::AcceptedPFrame
        );

        // If another short re-entry occurs and NO natural I-frame arrives for >= 2.5s, self-healing RI fires.
        let t_leave2 = t_reenter + Duration::from_millis(300);
        assert!(cache.unsubscribe(tok2, t_leave2));
        let t_reenter2 = t_leave2 + Duration::from_millis(600);
        let (_tok3, wake_short2) = cache.subscribe(t_reenter2);
        assert!(wake_short2.is_none());
        assert_eq!(
            cache.ingest_if_demanded(make_frame(0, 1, 7, 6, false, 32), t_reenter2 + Duration::from_millis(50)),
            IngestResult::BrokenChain { req_iframe: None }
        );
        let res_timeout = cache.ingest_if_demanded(
            make_frame(0, 1, 8, 7, false, 32),
            t_reenter2 + STALE_WAKE_THRESHOLD + Duration::from_millis(10),
        );
        assert!(
            matches!(res_timeout, IngestResult::BrokenChain { req_iframe: Some(_) }),
            "must self-heal with RI if no natural I-frame arrives within STALE_WAKE_THRESHOLD"
        );
    }

    #[test]
    fn spectator_catchup_exceeding_single_frame_bucket_recovers_sequentially() {
        let t0 = Instant::now();
        let mut cache = SeatSyncCache::new(0);
        let (_tok, _) = cache.subscribe(t0);

        // Build a 12-frame GOP whose total size (~3.6 KiB) far exceeds a 600B single-frame token bucket.
        let mut big_payload = crate::sync_v2::SyncFramePayloadV2::default();
        big_payload.coop_ext = Some(crate::sync_v2::CoopExtSection {
            hotspots: vec![(1, 0x11223344, 10, 20, 30); 12],
            ..Default::default()
        });
        let mk_sized = |seq: u32, base: u32| -> WireBytes {
            wire_bytes_from_vec(
                crate::sync_v2::encode_single_frame_raw(base == 0, 0, 0, 1, seq, base, seq * 3, &big_payload).unwrap(),
            )
        };
        let anchor_wire = mk_sized(1, 0);
        let single_len = anchor_wire.len();
        assert!(single_len > 150 && single_len < 500, "unexpected frame len {single_len}");
        assert_eq!(cache.ingest_if_demanded(anchor_wire, t0), IngestResult::AcceptedIFrame);
        for seq in 2..=12u32 {
            assert_eq!(
                cache.ingest_if_demanded(mk_sized(seq, seq - 1), t0 + Duration::from_millis(u64::from(seq) * 30)),
                IngestResult::AcceptedPFrame
            );
        }
        assert!(cache.cached_wire_bytes() > 1_500);

        // Token bucket capacity = single_len + 120 (smaller than full GOP, large enough for 1-2 frames at a time).
        let bucket_cap = single_len + 120;
        let mut viewer = ViewerSyncCursor::new(ViewerTier::Spectator);
        viewer.apply_cursor_sub(
            CursorSubV2 { target_seat: 1, switch_gen: 1, have_epoch: 0, have_seq: 0, flags: 0 },
            Some(&cache),
        );

        let mut received_seqs = Vec::new();
        let mut steps = 0usize;
        while received_seqs.len() < 12 {
            steps += 1;
            assert!(steps <= 30, "must converge without spinning forever");
            let mut tokens = bucket_cap;
            let (dispatch, has_more) = viewer.next_dispatch_enforced(&cache, true, MAX_BUNDLE_BYTES, bucket_cap, |bytes| {
                if bytes <= tokens {
                    tokens -= bytes;
                    true
                } else {
                    false
                }
            });
            match dispatch {
                CursorDispatch::Send { packets, .. } => {
                    assert_eq!(packets.len(), 1);
                    assert!(packets[0].len() <= bucket_cap);
                    for sub in crate::sync_v2::unpack_sync_bundle(&packets[0]).unwrap() {
                        let hdr = RelaySyncHeaderV2::parse(sub).unwrap();
                        received_seqs.push(hdr.frame_seq);
                    }
                    if received_seqs.len() < 12 {
                        assert!(has_more);
                    }
                }
                other => panic!("expected sequential progress, got {other:?}"),
            }
        }
        assert_eq!(received_seqs, (1..=12u32).collect::<Vec<_>>());
        assert_eq!(viewer.last_sent_seq, 12);
        assert!(!viewer.needs_resync);

        // Oversized single frame (> hard cap) marks skipped_oversized_gop without infinite spin,
        // and automatically recovers on the next smaller I-frame anchor.
        let mut tiny_viewer = ViewerSyncCursor::new(ViewerTier::Spectator);
        tiny_viewer.apply_cursor_sub(
            CursorSubV2 { target_seat: 1, switch_gen: 2, have_epoch: 0, have_seq: 0, flags: 0 },
            Some(&cache),
        );
        let (d_over, more_over) = tiny_viewer.next_dispatch_enforced(&cache, false, 64, 64, |_| true);
        assert!(matches!(d_over, CursorDispatch::Idle));
        assert!(!more_over);
        assert_eq!(tiny_viewer.skipped_oversized_gop, Some(cache.gop_generation()));

        // New small I-frame arrives -> tiny_viewer recovers cleanly.
        let small_anchor = make_frame(0, 1, 13, 0, true, 16);
        assert!(small_anchor.len() <= 64);
        assert_eq!(cache.ingest_if_demanded(small_anchor, t0 + Duration::from_secs(2)), IngestResult::AcceptedIFrame);
        let (d_rec, _) = tiny_viewer.next_dispatch_enforced(&cache, false, 64, 64, |_| true);
        assert!(matches!(d_rec, CursorDispatch::Send { is_full_gop: true, .. }));
        assert_eq!(tiny_viewer.last_sent_seq, 13);
        assert_eq!(tiny_viewer.skipped_oversized_gop, None);
    }

    #[test]
    fn frame_seq_wraparound_and_epoch_priority_consistency() {
        assert_eq!(next_frame_seq(0), 1);
        assert_eq!(next_frame_seq(41), 42);
        assert_eq!(next_frame_seq(u32::MAX), 1);
        assert_eq!(frame_seq_diff(1, u32::MAX), 1);
        assert_eq!(frame_seq_diff(2, u32::MAX), 2);
        assert_eq!(frame_seq_diff(u32::MAX, 1), -1);
        assert!(frame_seq_after(1, u32::MAX));
        assert!(!frame_seq_after(u32::MAX, 1));
        assert!(frame_seq_in_range(u32::MAX, u32::MAX - 1, 2));
        assert!(frame_seq_in_range(1, u32::MAX - 1, 2));
        assert!(!frame_seq_in_range(3, u32::MAX - 1, 2));
        assert_eq!(epoch_id_diff(1, u16::MAX), 1);
        assert_eq!(epoch_id_diff(u16::MAX, 1), -1);

        // Cache + cursor seamlessly bridge u32::MAX -> 1 within an epoch, then cleanly cut over to epoch_id 1.
        let make_wrap_frame = |epoch: u16, seq: u32, base: u32, iframe: bool| -> WireBytes {
            let hdr = RelaySyncHeaderV2::new_single(
                iframe, false, CODEC_RAW, 0, 0, 16, epoch, SEC_ENV_HUD, seq, base, seq.wrapping_mul(3),
            );
            let mut buf = Vec::with_capacity(HEADER_SIZE + 16);
            hdr.write_bytes(&mut buf);
            buf.resize(HEADER_SIZE + 16, 0x5A);
            wire_bytes_from_vec(buf)
        };
        let t0 = Instant::now();
        let mut cache = SeatSyncCache::new(0);
        let (_tok, _) = cache.subscribe(t0);
        assert_eq!(cache.ingest_if_demanded(make_wrap_frame(u16::MAX, u32::MAX - 1, 0, true), t0), IngestResult::AcceptedIFrame);
        assert_eq!(cache.ingest_if_demanded(make_wrap_frame(u16::MAX, u32::MAX, u32::MAX - 1, false), t0 + Duration::from_millis(30)), IngestResult::AcceptedPFrame);
        assert_eq!(cache.ingest_if_demanded(make_wrap_frame(u16::MAX, 1, u32::MAX, false), t0 + Duration::from_millis(60)), IngestResult::AcceptedPFrame);
        assert!(!cache.is_chain_broken());

        let mut viewer = ViewerSyncCursor::new(ViewerTier::Spectator);
        viewer.apply_cursor_sub(
            CursorSubV2 { target_seat: 1, switch_gen: 1, have_epoch: u16::MAX, have_seq: u32::MAX - 1, flags: 0 },
            Some(&cache),
        );
        let (dispatch, _) = viewer.next_dispatch_enforced(&cache, false, MAX_BUNDLE_BYTES, MAX_BUNDLE_BYTES, |_| true);
        let CursorDispatch::Send { packets, is_full_gop, .. } = dispatch else { panic!("expected hot delta across wrap"); };
        assert!(!is_full_gop);
        assert_eq!(RelaySyncHeaderV2::parse(&packets[0]).unwrap().frame_seq, u32::MAX);
        let (dispatch2, _) = viewer.next_dispatch_enforced(&cache, false, MAX_BUNDLE_BYTES, MAX_BUNDLE_BYTES, |_| true);
        let CursorDispatch::Send { packets: p2, .. } = dispatch2 else { panic!("expected seq=1 after u32::MAX"); };
        assert_eq!(RelaySyncHeaderV2::parse(&p2[0]).unwrap().frame_seq, 1);

        // Proactive encoder epoch rollover (0xFFFF -> 1, frame_seq = 1, I-frame) supersedes old epoch.
        assert_eq!(cache.ingest_if_demanded(make_wrap_frame(1, 1, 0, true), t0 + Duration::from_millis(90)), IngestResult::AcceptedIFrame);
        let (dispatch3, _) = viewer.next_dispatch_enforced(&cache, false, MAX_BUNDLE_BYTES, MAX_BUNDLE_BYTES, |_| true);
        let CursorDispatch::Send { packets: p3, is_full_gop: fg3, .. } = dispatch3 else { panic!("expected new epoch anchor"); };
        assert!(fg3);
        let hdr3 = RelaySyncHeaderV2::parse(&p3[0]).unwrap();
        assert_eq!((hdr3.epoch_id, hdr3.frame_seq), (1, 1));
    }
}
