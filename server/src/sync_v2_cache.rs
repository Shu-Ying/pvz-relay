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

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use crate::sync_v2::{
    CursorSubV2, MAX_BUNDLE_BYTES, MAX_WIRE_FRAME_BYTES, RelaySyncHeaderV2, ReqIframeV2,
    SyncNackV2, WireBytes, pack_sync_bundles,
};

pub const MAX_GOP_TAIL: usize = 64;
pub const REQ_IFRAME_COOLDOWN: Duration = Duration::from_millis(500);
pub const STALE_WAKE_THRESHOLD: Duration = Duration::from_millis(2_500);
pub const ROOM_SEATS: usize = 4;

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
    subscriber_count: usize,
    gop_generation: u64,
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
            subscriber_count: 0,
            gop_generation: 0,
        }
    }

    pub fn seat_index(&self) -> u8 {
        self.seat_index
    }

    pub fn epoch_id(&self) -> u16 {
        self.epoch_id
    }

    pub fn subscriber_count(&self) -> usize {
        self.subscriber_count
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

    pub fn clear_frames(&mut self) {
        self.anchor_iframe = None;
        self.delta_tail.clear();
        self.chain_broken = false;
        self.last_ingest_at = None;
        self.gop_generation = self.gop_generation.wrapping_add(1);
    }

    pub fn reset_seat(&mut self) {
        self.clear_frames();
        self.epoch_id = 0;
        self.last_req_iframe_at = None;
        self.subscriber_count = 0;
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
            self.last_ingest_at = Some(now);
            self.gop_generation = self.gop_generation.wrapping_add(1);
            return IngestResult::AcceptedIFrame;
        }

        let valid_chain = !self.chain_broken
            && self.anchor_iframe.is_some()
            && header.epoch_id == self.epoch_id
            && self.head_seq().is_some_and(|head| {
                header.base_seq == head && header.frame_seq == head.wrapping_add(1)
            })
            && self.delta_tail.len() < MAX_GOP_TAIL;

        if valid_chain {
            self.delta_tail.push_back(CachedSyncFrame { header, wire });
            self.last_ingest_at = Some(now);
            IngestResult::AcceptedPFrame
        } else {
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

    /// Register a new subscriber (Coop 2P or Spectator).
    /// ONLY the `0 -> 1` wake transition may emit a cooldown-protected `REQ_IFRAME`
    /// if the cache is empty or stale (`> 2,500 ms`). All `N >= 1` joins are strictly
    /// isolated from 1P.
    pub fn on_subscriber_added(&mut self, now: Instant) -> Option<ReqIframeV2> {
        let prev = self.subscriber_count;
        self.subscriber_count = prev.saturating_add(1);
        if prev != 0 {
            return None;
        }
        let stale = self.anchor_iframe.is_none()
            || self
                .last_ingest_at
                .is_none_or(|t| now.saturating_duration_since(t) > STALE_WAKE_THRESHOLD);
        if stale {
            let expected_epoch = self.epoch_id;
            self.clear_frames();
            return self.try_issue_req_iframe(expected_epoch, now);
        }
        None
    }

    /// Unregister a subscriber. When count drops to 0, clear the GOP ring immediately
    /// to reclaim memory and prevent flashing stale snapshots on a later re-entry.
    pub fn on_subscriber_removed(&mut self) {
        self.subscriber_count = self.subscriber_count.saturating_sub(1);
        if self.subscriber_count == 0 {
            self.clear_frames();
        }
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
            && have_seq >= anchor_seq
            && have_seq <= head_seq
        {
            let frames: Vec<WireBytes> = self
                .delta_tail
                .iter()
                .filter(|f| f.header.frame_seq > have_seq)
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
    fn frames_after(&self, after_seq: u32) -> Option<Vec<WireBytes>> {
        let anchor = self.anchor_iframe.as_ref()?;
        let anchor_seq = anchor.header.frame_seq;
        let head_seq = self.head_seq().unwrap_or(anchor_seq);
        if after_seq < anchor_seq || after_seq > head_seq {
            return None;
        }
        let mut out = Vec::new();
        for f in &self.delta_tail {
            if f.header.frame_seq > after_seq {
                out.push(f.wire.clone());
            }
        }
        Some(out)
    }

    /// Collect the full active GOP `[anchor_iframe, delta_tail...]`.
    fn full_gop_frames(&self) -> Option<(u32, Vec<WireBytes>)> {
        let anchor = self.anchor_iframe.as_ref()?;
        let head_seq = self.head_seq().unwrap_or(anchor.header.frame_seq);
        let mut out = Vec::with_capacity(1 + self.delta_tail.len());
        out.push(anchor.wire.clone());
        out.extend(self.delta_tail.iter().map(|f| f.wire.clone()));
        Some((head_seq, out))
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
        }
    }

    /// Apply a `CURSOR_SUB` or `WATCH_SEAT` switch using cached GOP state only.
    pub fn apply_cursor_sub(&mut self, sub: CursorSubV2, cache: Option<&SeatSyncCache>) {
        self.switch_gen = sub.switch_gen;
        if sub.target_seat == 0 {
            self.target_seat = None;
            self.last_epoch = 0;
            self.last_sent_seq = 0;
            self.needs_resync = true;
            return;
        }
        let seat_idx = sub.target_seat - 1;
        self.target_seat = Some(seat_idx);
        if let Some(cache) = cache
            && let (Some(anchor_seq), Some(head_seq)) = (cache.anchor_seq(), cache.head_seq())
            && sub.have_epoch != 0
            && sub.have_epoch == cache.epoch_id()
            && sub.have_seq >= anchor_seq
            && sub.have_seq <= head_seq
        {
            // HotDeltaResume: anchor already held by viewer; only send tail > have_seq.
            self.last_epoch = sub.have_epoch;
            self.last_sent_seq = sub.have_seq;
            self.needs_resync = false;
        } else {
            self.last_epoch = 0;
            self.last_sent_seq = 0;
            self.needs_resync = true;
        }
    }

    /// Apply a viewer `SYNC_NACK` purely against the server's cache (zero upstream impact).
    pub fn apply_nack(&mut self, nack: SyncNackV2, cache: &SeatSyncCache) {
        if self.target_seat != Some(nack.seat_index) {
            return;
        }
        if let (Some(anchor_seq), Some(head_seq)) = (cache.anchor_seq(), cache.head_seq())
            && nack.epoch_id != 0
            && nack.epoch_id == cache.epoch_id()
            && nack.last_good_seq >= anchor_seq
            && nack.last_good_seq <= head_seq
        {
            self.last_epoch = nack.epoch_id;
            self.last_sent_seq = nack.last_good_seq;
            self.needs_resync = false;
        } else {
            self.needs_resync = true;
        }
    }

    /// Compute the next causally valid dispatch for this viewer.
    ///
    /// - `ViewerTier::CoopPartner`: ignores spectator soft throttling (caller passes
    ///   unlimited or partner-only check).
    /// - `ViewerTier::Spectator`: respects `allow_bytes`. If budget is denied for an
    ///   intermediate P-frame, `last_sent_seq` is NOT advanced. If congestion lasts
    ///   until a new 2-second I-frame replaces the GOP (`last_sent_seq < anchor_seq`),
    ///   the cursor automatically switches to a whole-GOP jump (`FullGopCatchup`).
    pub fn next_dispatch(
        &mut self,
        cache: &SeatSyncCache,
        use_bundles: bool,
        max_bundle_bytes: usize,
        mut allow_bytes: impl FnMut(usize) -> bool,
    ) -> CursorDispatch {
        let Some(anchor_seq) = cache.anchor_seq() else {
            return CursorDispatch::Idle;
        };
        let Some(head_seq) = cache.head_seq() else {
            return CursorDispatch::Idle;
        };

        // Determine if cursor is still causally anchored inside the active GOP.
        let in_current_gop = !self.needs_resync
            && self.last_epoch == cache.epoch_id()
            && self.last_sent_seq >= anchor_seq
            && self.last_sent_seq <= head_seq;

        if !in_current_gop {
            // Whole-GOP Catchup (initial join, epoch change, or slow viewer skipped old GOP).
            let Some((target_head, frames)) = cache.full_gop_frames() else {
                return CursorDispatch::Idle;
            };
            let packets = if use_bundles && frames.len() > 1 {
                match pack_sync_bundles(&frames, max_bundle_bytes.min(MAX_BUNDLE_BYTES)) {
                    Ok(b) => b,
                    Err(_) => frames,
                }
            } else {
                frames
            };
            let total_bytes: usize = packets.iter().map(|p| p.len()).sum();
            let permitted = match self.tier {
                ViewerTier::CoopPartner => true,
                ViewerTier::Spectator => allow_bytes(total_bytes),
            };
            if !permitted {
                self.needs_resync = true;
                return CursorDispatch::BudgetDeferred;
            }
            self.last_epoch = cache.epoch_id();
            self.last_sent_seq = target_head;
            self.needs_resync = false;
            return CursorDispatch::Send {
                packets,
                bytes: total_bytes,
                is_full_gop: true,
            };
        }

        if self.last_sent_seq == head_seq {
            return CursorDispatch::Idle;
        }

        let Some(pending) = cache.frames_after(self.last_sent_seq) else {
            self.needs_resync = true;
            return CursorDispatch::Idle;
        };
        if pending.is_empty() {
            return CursorDispatch::Idle;
        }

        if pending.len() == 1 {
            let wire = pending[0].clone();
            let len = wire.len();
            let permitted = match self.tier {
                ViewerTier::CoopPartner => true,
                ViewerTier::Spectator => allow_bytes(len),
            };
            if !permitted {
                return CursorDispatch::BudgetDeferred;
            }
            self.last_sent_seq = head_seq;
            return CursorDispatch::Send {
                packets: vec![wire],
                bytes: len,
                is_full_gop: false,
            };
        }

        // Multiple pending delta frames (e.g. HotDeltaResume or burst).
        let packets = if use_bundles {
            match pack_sync_bundles(&pending, max_bundle_bytes.min(MAX_BUNDLE_BYTES)) {
                Ok(b) => b,
                Err(_) => pending,
            }
        } else {
            pending
        };
        let total_bytes: usize = packets.iter().map(|p| p.len()).sum();
        let permitted = match self.tier {
            ViewerTier::CoopPartner => true,
            ViewerTier::Spectator => allow_bytes(total_bytes),
        };
        if !permitted {
            return CursorDispatch::BudgetDeferred;
        }
        self.last_sent_seq = head_seq;
        CursorDispatch::Send {
            packets,
            bytes: total_bytes,
            is_full_gop: false,
        }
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
}
