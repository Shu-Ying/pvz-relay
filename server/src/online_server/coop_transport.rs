use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use futures_util::{SinkExt, StreamExt};
use tokio::{
    io::{AsyncRead, AsyncWrite},
    time::{MissedTickBehavior, interval, timeout},
};
use tokio_tungstenite::{WebSocketStream, tungstenite::Message};

use super::{
    rooms::Rooms,
    spectate_budget::{GlobalBudget, ViewerBudget},
};
use crate::coop::{self, Channel, Role};
use crate::sync_v2::{CursorSubV2, SyncNackV2, is_v2_control_magic, is_v2_frame_magic};
use crate::sync_v2_cache::{CursorDispatch, SubToken, ViewerSyncCursor, ViewerTier};

fn partner_subscription(session: &coop::Session) -> CursorSubV2 {
    CursorSubV2 {
        target_seat: (session.seat() + 1) as u8,
        switch_gen: 1,
        have_epoch: 0,
        have_seq: 0,
        flags: 0,
    }
}

const CONTROL_BURST: usize = 48;
const CONTROL_WINDOW: Duration = Duration::from_millis(100);
const MESSAGES_PER_SECOND: usize = 256;
const ACCEPT_TIMEOUT: Duration = Duration::from_secs(5);
const WRITE_TIMEOUT: Duration = Duration::from_millis(1500);

struct CoopV2Guard<'a> {
    hub: Option<Arc<super::spectate::Hub>>,
    session: &'a coop::Session,
    seat: usize,
    role: Role,
    sub_token: Option<SubToken>,
}

impl Drop for CoopV2Guard<'_> {
    fn drop(&mut self) {
        if let Some(hub) = &self.hub {
            if let Some(token) = self.sub_token.take() {
                hub.unregister_coop_v2_subscriber(self.seat, token, Instant::now());
            }
            // Only clear publish state if this P1 session is still current (not superseded by a newer P1).
            if self.role == Role::P1 && self.session.is_current() {
                hub.clear_coop_publish_state(self.seat);
            }
        }
    }
}

pub(super) async fn serve<S: AsyncRead + AsyncWrite + Unpin>(
    mut socket: WebSocketStream<S>,
    rooms: &Rooms,
    connection: u64,
    channel: Channel,
    global: Arc<Mutex<GlobalBudget>>,
) {
    let Ok(Some(Ok(Message::Binary(bind)))) = timeout(ACCEPT_TIMEOUT, socket.next()).await else {
        return;
    };
    let Some((room, ticket)) = read_bind(&bind) else {
        return;
    };
    let spectate_hub = rooms.spectate_hub(room);
    let Some(session) = rooms
        .coop_hub(room)
        .and_then(|hub| hub.bind(ticket, channel, Instant::now()))
    else {
        return;
    };
    let coop_seat_idx = session.seat();
    let mut coop_sub_token: Option<SubToken> = None;
    let mut v2_cursor = (channel == Channel::Frame && session.role() == Role::P2).then(|| {
        let mut c = ViewerSyncCursor::new(ViewerTier::CoopPartner);
        if let Some(hub) = &spectate_hub {
            if let Some((token, _wake)) = hub.register_coop_v2_subscriber(coop_seat_idx, Instant::now()) {
                coop_sub_token = Some(token);
            }
            hub.apply_coop_v2_cursor_sub(partner_subscription(&session), &mut c);
        }
        c
    });
    let _v2_guard = CoopV2Guard {
        hub: spectate_hub.clone(),
        session: &session,
        seat: coop_seat_idx,
        role: if channel == Channel::Frame { session.role() } else { Role::Spectator },
        sub_token: coop_sub_token,
    };
    let mut reply = vec![coop::VERSION];
    reply.extend(coop::CAPABILITIES.to_le_bytes());
    reply.extend(session.generation.to_le_bytes());
    if !write(&mut socket, Message::Binary(reply.into())).await {
        return;
    }
    let mut advertised = 0;
    let mut p1_uses_v2 = false;
    const TICK: Duration = Duration::from_millis(8);
    let mut pacer = coop::FramePacer::default();
    let mut wake = interval(TICK);
    wake.set_missed_tick_behavior(MissedTickBehavior::Skip);
    // Both ends flush automatic Pongs. Keep idle frame sockets alive while
    // the guest watches another lawn without creating upload pacing samples.
    let mut ping = interval(Duration::from_secs(if channel == Channel::Frame { 2 } else { 15 }));
    ping.set_missed_tick_behavior(MissedTickBehavior::Skip);
    let mut frame = None;
    let mut budget = (channel == Channel::Frame && session.role() == Role::P2).then(|| {
        ViewerBudget::coop(
            connection,
            0,
            coop::MAX_FRAME + 4,
            global.clone(),
            Instant::now(),
        )
    });
    let mut ingress = Instant::now();
    let mut burst_window = ingress;
    let mut messages = 0usize;
    let mut burst = 0usize;
    let mut pings = 0usize;
    loop {
        if !session.is_current() {
            return;
        }
        tokio::select! {
            // TCP can deliver a whole backlog together after a stall. Apply backpressure
            // at the burst limit while still draining replies and processing heartbeats.
            // Gate both windows before reading. Several full bursts after a TCP
            // stall must not turn the next control message into a disconnect.
            input = socket.next(), if channel != Channel::Control
                || ((burst < CONTROL_BURST || burst_window.elapsed() >= CONTROL_WINDOW)
                    && (messages < MESSAGES_PER_SECOND || ingress.elapsed() >= Duration::from_secs(1))) => match input {
                Some(Ok(Message::Binary(bytes))) => {
                    let now = Instant::now();
                    if now.saturating_duration_since(ingress) >= Duration::from_secs(1) {
                        ingress = now;
                        messages = 0;
                        pings = 0;
                    }
                    if now.saturating_duration_since(burst_window) >= CONTROL_WINDOW {
                        burst_window = now;
                        burst = 0;
                    }
                    messages += 1;
                    burst += 1;
                    if messages > MESSAGES_PER_SECOND {
                        return;
                    }
                    match channel {
                        Channel::Control if !session.send_control(&bytes) => return,
                        Channel::Frame if session.role() == Role::P1 && is_v2_frame_magic(&bytes) => {
                            p1_uses_v2 = true;
                            if let Some(hub) = &spectate_hub
                                && let Some(req) = hub.ingest_v2_shared_demanded(coop_seat_idx, bytes, now)
                            {
                                if !write(&mut socket, Message::Binary(req.encode().to_vec().into())).await {
                                    return;
                                }
                            }
                        }
                        Channel::Frame if session.role() == Role::P2 && is_v2_control_magic(&bytes) => {
                            if let (Some(hub), Some(cursor)) = (&spectate_hub, &mut v2_cursor) {
                                if let Ok(nack) = SyncNackV2::decode(&bytes) {
                                    hub.apply_coop_v2_nack(coop_seat_idx, nack, cursor);
                                } else if let Ok(sub) = CursorSubV2::decode(&bytes)
                                    && (sub.target_seat == 0 || usize::from(sub.target_seat) == coop_seat_idx + 1)
                                {
                                    hub.apply_coop_v2_cursor_sub(sub, cursor);
                                }
                            }
                        }
                        Channel::Frame if session.role() == Role::P1 => { session.send_frame(&bytes); }
                        Channel::Frame => return,
                        _ => {}
                    }
                }
                Some(Ok(Message::Ping(_))) => {
                    let now = Instant::now();
                    if now.saturating_duration_since(ingress) >= Duration::from_secs(1) {
                        ingress = now;
                        messages = 0;
                        pings = 0;
                    }
                    pings += 1;
                    if pings > 32 {
                        return;
                    }
                    if !timeout(WRITE_TIMEOUT, socket.flush()).await.is_ok_and(|r| r.is_ok()) { return; }
                }
                Some(Ok(Message::Pong(_))) => {}
                _ => return,
            },
            _ = wake.tick() => {
                if channel == Channel::Control {
                    // Drain bounded batches so incoming requests and ping still run under load.
                    for _ in 0..8 {
                        let Some(data) = session.poll_control() else { break; };
                        if !write(&mut socket, Message::Binary(data.into())).await { return; }
                    }
                } else if session.role() == Role::P1 {
                    if p1_uses_v2 && let Some(hub) = &spectate_hub {
                        while let Some(ctrl) = hub.pop_coop_p1_v2_control(coop_seat_idx) {
                            if !write(&mut socket, Message::Binary(ctrl)).await { return; }
                        }
                    }
                    let spacing = global.lock().unwrap().spacing();
                    if advertised != spacing {
                        let mut hint = coop::PACING_PREFIX.to_vec();
                        hint.extend(spacing.to_le_bytes());
                        if !write(&mut socket, Message::Binary(hint.into())).await { return; }
                        advertised = spacing;
                    }
                } else if let Some(budget) = &mut budget {
                    let now = Instant::now();
                    if let (Some(hub), Some(cursor)) = (&spectate_hub, &mut v2_cursor)
                        && cursor.target_seat == Some(coop_seat_idx as u8)
                        && hub.has_coop_v2_pending(coop_seat_idx, cursor)
                    {
                        let (pair_rate, global_burst) = {
                            let mut state = global.lock().unwrap();
                            state.active_pair(connection, now);
                            (state.pair_rate, state.max_packet_bytes(false))
                        };
                        if !pacer.ready(now, pair_rate) {
                            budget.clear_wait();
                            continue;
                        }
                        let max_wire = (coop::MAX_FRAME + 4)
                            .min(if pair_rate > 0 { pair_rate as usize } else { usize::MAX })
                            .min(global_burst)
                            .saturating_sub(4);
                        let mut consulted = false;
                        let (dispatch, _) = hub.poll_coop_v2_bounded(
                            coop_seat_idx,
                            cursor,
                            max_wire,
                            |pkt_bytes| {
                                let wire_bytes = pkt_bytes + 4;
                                session.try_frame_egress(wire_bytes, now, pair_rate, || {
                                    consulted = true;
                                    budget.try_take(wire_bytes, now)
                                })
                            },
                        );
                        match dispatch {
                            CursorDispatch::Send { packets, bytes, .. } => {
                                let wire_bytes = bytes + 4;
                                pacer.sent(now, wire_bytes, pair_rate, TICK);
                                budget.clear_wait();
                                for pkt in packets {
                                    if !write(&mut socket, Message::Binary(pkt)).await { return; }
                                }
                            }
                            CursorDispatch::BudgetDeferred => {
                                if !consulted {
                                    budget.clear_wait();
                                }
                            }
                            CursorDispatch::Idle => {
                                budget.clear_wait();
                            }
                        }
                        continue;
                    }
                    let fresh = session.poll_frame();
                    let is_new = fresh.is_some();
                    frame = fresh.or(frame).filter(|f| session.frame_current(f));
                    let Some(data) = &frame else {
                        budget.clear_wait();
                        continue;
                    };
                    let pair_rate = {
                        let mut state = global.lock().unwrap();
                        if is_new { state.active_pair(connection, now); }
                        state.pair_rate
                    };
                    if !pacer.ready(now, pair_rate) {
                        budget.clear_wait();
                        continue;
                    }
                    let bytes = data.payload.len() + 4;
                    let mut consulted = false;
                    if session.try_frame_egress(bytes, now, pair_rate, || {
                        consulted = true;
                        budget.try_take(bytes, now)
                    }) {
                        pacer.sent(now, bytes, pair_rate, TICK);
                        let data = frame.take().unwrap();
                        if !write(&mut socket, Message::Binary(data.payload.to_vec().into())).await { return; }
                    }
                    if !consulted || frame.is_none() {
                        budget.clear_wait();
                    }
                }
            },
            _ = ping.tick() => {
                if !write(&mut socket, Message::Ping(Default::default())).await { return; }
            },
        }
    }
}

fn read_bind(bytes: &[u8]) -> Option<(&str, &str)> {
    if bytes.len() != 69
        || bytes[0] != coop::VERSION
        || u32::from_le_bytes(bytes[1..5].try_into().ok()?) & coop::CAPABILITIES == 0
    {
        return None;
    }
    let room = std::str::from_utf8(&bytes[5..37]).ok()?;
    let ticket = std::str::from_utf8(&bytes[37..]).ok()?;
    (room
        .bytes()
        .chain(ticket.bytes())
        .all(|byte| byte.is_ascii_hexdigit()))
    .then_some((room, ticket))
}

async fn write<S: AsyncRead + AsyncWrite + Unpin>(
    socket: &mut WebSocketStream<S>,
    frame: Message,
) -> bool {
    timeout(WRITE_TIMEOUT, socket.send(frame))
        .await
        .is_ok_and(|result| result.is_ok())
}

#[test]
fn coop_nonfirst_seats_publish_and_subscribe() {
    let now = Instant::now();
    for seat in 2..=4 {
        let hub = coop::Hub::default();
        let mut seats = [coop::Seat::default(); 4];
        seats[seat - 1] = coop::Seat { primary: Some(1), partner: Some(2), partner_id: Some(2) };
        hub.update(7, seats, now);
        let bind = |actor, role| {
            let ticket = hub.issue(actor, seat, role, Channel::Frame, 7, now).unwrap();
            hub.bind(&ticket, Channel::Frame, now).unwrap()
        };
        let host = bind(1, Role::P1);
        let guest = bind(2, Role::P2);
        let shared = super::spectate::Hub::new();
        let wire = crate::sync_v2::encode_single_frame_raw(true, 0, (seat - 1) as u8, 1, 1, 0, 3, &Default::default()).unwrap();
        shared.ingest_v2_shared(host.seat(), wire.clone().into(), now);
        let mut cursor = ViewerSyncCursor::new(ViewerTier::CoopPartner);
        shared.apply_coop_v2_cursor_sub(partner_subscription(&guest), &mut cursor);
        assert_eq!(cursor.target_seat, Some((seat - 1) as u8));
        assert!(matches!(shared.poll_coop_v2(0, &mut cursor), CursorDispatch::Idle));
        assert!(matches!(shared.poll_coop_v2(guest.seat(), &mut cursor),
            CursorDispatch::Send { packets, .. } if packets[0].as_ref() == wire));
    }
}

#[test]
fn coop_v2_enforces_pair_and_global_hard_limits_exempts_soft_limit_and_keeps_causality() {
    let t0 = Instant::now();
    let settings = super::config::Settings::parse(
        br#"{"spectate_max_bytes_per_sec":60000,"spectate_soft_bytes_per_sec":10000,"coop_pair_bytes_per_sec":33000,"spectate_global_bytes_per_sec":1200000}"#,
    )
    .unwrap();
    let global = Arc::new(Mutex::new(GlobalBudget::new(1_200_000, 40_000, t0)));
    global.lock().unwrap().configure(&settings, t0);

    // Drain spectator soft bucket (burst = 32_960), then advance 30ms so global hard refills (~36 KiB)
    // while spectator soft only refills ~300 B -> spectator 20 KiB frame is blocked by soft limit.
    let mut spec_budget = ViewerBudget::new(1, 60_000, 40_000, Arc::clone(&global), t0);
    assert!(spec_budget.try_take(32_960, t0));
    let t_run = t0 + Duration::from_millis(30);
    assert!(!spec_budget.try_take(20_000, t_run), "spectator soft bucket should still throttle 20 KiB frame");

    // Set up coop seat 1 (index 0) and register 2P subscription on shared Hub.
    let coop_hub = coop::Hub::default();
    let mut seats = [coop::Seat::default(); 4];
    seats[0] = coop::Seat { primary: Some(1), partner: Some(2), partner_id: Some(2) };
    coop_hub.update(7, seats, t_run);
    let ticket = coop_hub.issue(2, 1, Role::P2, Channel::Frame, 7, t_run).unwrap();
    let guest = coop_hub.bind(&ticket, Channel::Frame, t_run).unwrap();

    let shared = super::spectate::Hub::new();
    let (_tok, _) = shared.register_coop_v2_subscriber(0, t_run).unwrap();
    let mut cursor = ViewerSyncCursor::new(ViewerTier::CoopPartner);
    shared.apply_coop_v2_cursor_sub(partner_subscription(&guest), &mut cursor);

    // Push 3 causal ~20 KiB frames so frame 1 fits pair_rate (33 KiB), frame 2 exhausts pair_rate.
    for (seq, base) in [(1u32, 0u32), (2, 1), (3, 2)] {
        let hdr = crate::sync_v2::RelaySyncHeaderV2::new_single(
            base == 0, false, crate::sync_v2::CODEC_RAW, 0, 0, 20_000, 1,
            crate::sync_v2::SEC_ENV_HUD, seq, base, seq * 3,
        );
        let mut wire = Vec::with_capacity(crate::sync_v2::HEADER_SIZE + 20_000);
        hdr.write_bytes(&mut wire);
        wire.resize(crate::sync_v2::HEADER_SIZE + 20_000, 0x5A);
        shared.ingest_v2_shared_demanded(0, wire.into(), t_run);
    }

    let mut coop_budget = ViewerBudget::coop(2, 0, 40_000, Arc::clone(&global), t_run);
    let pair_rate = global.lock().unwrap().pair_rate;
    assert_eq!(pair_rate, 33_000);

    // 1) Frame 1 (I-frame) succeeds even though spectator soft bucket throttles spectators (exempts soft limit!).
    let (d1, more1) = shared.poll_coop_v2_bounded(0, &mut cursor, 32_956, |pkt_bytes| {
        let wire_bytes = pkt_bytes + 4;
        guest.try_frame_egress(wire_bytes, t_run, pair_rate, || coop_budget.try_take(wire_bytes, t_run))
    });
    let CursorDispatch::Send { packets: p1, .. } = d1 else { panic!("expected coop frame 1 despite soft limit"); };
    assert!(more1);
    assert_eq!(crate::sync_v2::RelaySyncHeaderV2::parse(&p1[0]).unwrap().frame_seq, 1);

    // 2) Frame 2 immediately at t_run is deferred by pair_rate hard cap (33 KiB), cursor does NOT skip frame 2.
    let (d2_blocked, _) = shared.poll_coop_v2_bounded(0, &mut cursor, 32_956, |pkt_bytes| {
        let wire_bytes = pkt_bytes + 4;
        guest.try_frame_egress(wire_bytes, t_run, pair_rate, || coop_budget.try_take(wire_bytes, t_run))
    });
    assert!(matches!(d2_blocked, CursorDispatch::BudgetDeferred));
    assert_eq!(cursor.last_sent_seq, 1, "must NOT skip intermediate P-frame 2 when pair limit hits");

    // 3) Advance 1s to refill per-pair bucket, but exhaust global hard budget first -> must defer too!
    let t1 = t_run + Duration::from_secs(1);
    let mut drain_other = ViewerBudget::coop(3, 0, 40_000, Arc::clone(&global), t1);
    assert!(drain_other.try_take(35_000, t1));
    let (d2_global_blocked, _) = shared.poll_coop_v2_bounded(0, &mut cursor, 32_956, |pkt_bytes| {
        let wire_bytes = pkt_bytes + 4;
        guest.try_frame_egress(wire_bytes, t1, pair_rate, || coop_budget.try_take(wire_bytes, t1))
    });
    assert!(matches!(d2_global_blocked, CursorDispatch::BudgetDeferred));
    assert_eq!(cursor.last_sent_seq, 1, "must NOT skip intermediate P-frame 2 when global limit hits");

    // 4) Advance to t2 (+1s) -> frame 2 and then (at t3) frame 3 arrive in strict causal order.
    let t2 = t1 + Duration::from_secs(1);
    let (d2, _) = shared.poll_coop_v2_bounded(0, &mut cursor, 32_956, |pkt_bytes| {
        let wire_bytes = pkt_bytes + 4;
        guest.try_frame_egress(wire_bytes, t2, pair_rate, || coop_budget.try_take(wire_bytes, t2))
    });
    let CursorDispatch::Send { packets: p2, .. } = d2 else { panic!("expected causal frame 2 after refill"); };
    assert_eq!(crate::sync_v2::RelaySyncHeaderV2::parse(&p2[0]).unwrap().frame_seq, 2);

    let t3 = t2 + Duration::from_secs(1);
    let (d3, _) = shared.poll_coop_v2_bounded(0, &mut cursor, 32_956, |pkt_bytes| {
        let wire_bytes = pkt_bytes + 4;
        guest.try_frame_egress(wire_bytes, t3, pair_rate, || coop_budget.try_take(wire_bytes, t3))
    });
    let CursorDispatch::Send { packets: p3, .. } = d3 else { panic!("expected causal frame 3 after refill"); };
    assert_eq!(crate::sync_v2::RelaySyncHeaderV2::parse(&p3[0]).unwrap().frame_seq, 3);
    assert_eq!(cursor.last_sent_seq, 3);
}

#[test]
fn superseded_p1_coop_guard_drop_preserves_new_p1_anchor() {
    let t0 = Instant::now();
    let coop_hub = coop::Hub::default();
    let mut seats = [coop::Seat::default(); 4];
    seats[0] = coop::Seat { primary: Some(1), partner: Some(2), partner_id: Some(2) };
    coop_hub.update(7, seats, t0);

    let shared = Arc::new(super::spectate::Hub::new());
    let (p2_tok, _) = shared.register_coop_v2_subscriber(0, t0).unwrap();

    // P1 binds old connection G1, then reconnects with new connection G2 superseding G1.
    let t_g1 = coop_hub.issue(1, 1, Role::P1, Channel::Frame, 7, t0).unwrap();
    let g1 = coop_hub.bind(&t_g1, Channel::Frame, t0).unwrap();
    let guard_g1 = CoopV2Guard {
        hub: Some(Arc::clone(&shared)),
        session: &g1,
        seat: 0,
        role: Role::P1,
        sub_token: None,
    };

    let t_g2 = coop_hub.issue(1, 1, Role::P1, Channel::Frame, 7, t0 + Duration::from_millis(10)).unwrap();
    let g2 = coop_hub.bind(&t_g2, Channel::Frame, t0 + Duration::from_millis(10)).unwrap();
    assert!(!g1.is_current() && g2.is_current());
    let guard_g2 = CoopV2Guard {
        hub: Some(Arc::clone(&shared)),
        session: &g2,
        seat: 0,
        role: Role::P1,
        sub_token: None,
    };

    // G2 writes a fresh I-frame anchor into shared SeatSyncCache.
    let iframe = crate::sync_v2::encode_single_frame_raw(
        true, 0, 0, 1, 1, 0, 100, &crate::sync_v2::SyncFramePayloadV2::default(),
    )
    .unwrap();
    shared.ingest_v2_shared_demanded(0, iframe.into(), t0 + Duration::from_millis(20));
    assert!(shared.seat_has_anchor(0));

    // Old G1 exits and drops its CoopV2Guard -> MUST NOT wipe G2's freshly cached anchor!
    drop(guard_g1);
    assert!(shared.seat_has_anchor(0), "superseded P1 guard drop must preserve active P1 anchor");

    // Genuine disconnect of current G2 clears publish state while preserving live 2P subscription.
    drop(guard_g2);
    assert!(!shared.seat_has_anchor(0), "active P1 disconnect must clear publish state");
    assert_eq!(shared.seat_subscriber_count(0), 1);
    shared.unregister_coop_v2_subscriber(0, p2_tok, t0 + Duration::from_millis(30));
}

#[test]
fn coop_v2_choosing_to_playing_and_cross_stage_keeps_2p_subscription_and_wakes_broken_chain() {
    let t0 = Instant::now();
    let shared = Arc::new(super::spectate::Hub::new());
    let coop_hub = coop::Hub::default();
    let mut seats = [coop::Seat::default(); 4];
    seats[0] = coop::Seat { primary: Some(1), partner: Some(2), partner_id: Some(2) };
    coop_hub.update(1, seats, t0);
    let ticket = coop_hub.issue(2, 1, Role::P2, Channel::Frame, 1, t0).unwrap();
    let guest = coop_hub.bind(&ticket, Channel::Frame, t0).unwrap();

    // 1) 2P connects /coop/frame during Choosing (attendance.match_id == 0).
    let (p2_tok, _) = shared.register_coop_v2_subscriber(0, t0).unwrap();
    let mut cursor = ViewerSyncCursor::new(ViewerTier::CoopPartner);
    shared.apply_coop_v2_cursor_sub(partner_subscription(&guest), &mut cursor);
    assert_eq!(shared.seat_subscriber_count(0), 1);

    // 2) Choosing -> Playing (match_id 0 -> 1): set_attendance MUST keep 2P's live subscription.
    let mut att1 = super::spectate::Attendance::default();
    att1.match_id = 1;
    att1.players[0] = Some(1);
    shared.set_attendance(att1);
    assert_eq!(shared.seat_subscriber_count(0), 1, "Choosing -> Playing must preserve live 2P subscription");

    let mk_frame = |epoch: u16, seq: u32, base: u32| {
        crate::sync_v2::encode_single_frame_raw(
            base == 0, 0, 0, epoch, seq, base, seq * 3,
            &crate::sync_v2::SyncFramePayloadV2::default(),
        )
        .unwrap()
    };

    // 3) P1 sends Stage 1 I-Frame (seq=1) and P-Frame (seq=2) -> accepted (not RejectedNoDemand) & delivered.
    let t1 = t0 + Duration::from_millis(20);
    assert!(shared.ingest_v2_shared_demanded(0, mk_frame(1, 1, 0).into(), t1).is_none());
    assert!(shared.seat_has_anchor(0), "Stage 1 I-frame must be accepted after set_attendance");
    assert!(shared.ingest_v2_shared_demanded(0, mk_frame(1, 2, 1).into(), t1 + Duration::from_millis(30)).is_none());
    let (d1, _) = shared.poll_coop_v2_bounded(0, &mut cursor, 48 * 1024, |_| true);
    let CursorDispatch::Send { packets: p1, .. } = d1 else {
        panic!("expected Stage 1 frames for 2P");
    };
    let subs1 = crate::sync_v2::unpack_sync_bundle(&p1[0]).unwrap();
    let seqs1: Vec<u32> = subs1.iter().map(|s| crate::sync_v2::RelaySyncHeaderV2::parse(s).unwrap().frame_seq).collect();
    assert_eq!(seqs1, vec![1, 2]);

    // 4) Cross-stage: Stage Clear -> Choosing (match_id 1 -> 0) clears old frames but keeps 2P subscription.
    shared.set_attendance(super::spectate::Attendance::default());
    assert!(!shared.seat_has_anchor(0), "match_id=0 transition must clear old stage frames");
    assert_eq!(shared.seat_subscriber_count(0), 1, "cross-stage Choosing must keep 2P subscription");

    // 5) Stage 2 Choosing -> Playing (match_id 0 -> 2).
    let mut att2 = super::spectate::Attendance::default();
    att2.match_id = 2;
    att2.players[0] = Some(1);
    shared.set_attendance(att2);
    assert_eq!(shared.seat_subscriber_count(0), 1);

    // 6) If P1 sends a P-frame first without an anchor, BrokenChain MUST immediately emit ReqIframeV2 (no 2s GOP wait).
    let t2 = t1 + Duration::from_millis(100);
    let req = shared.ingest_v2_shared_demanded(0, mk_frame(1, 2, 1).into(), t2);
    assert_eq!(
        req,
        Some(crate::sync_v2::ReqIframeV2 { seat_index: 0, expected_epoch: 1 }),
        "P-frame without anchor on Stage 2 must trigger immediate ReqIframeV2"
    );

    // 7) P1 sends Stage 2 I-Frame reusing same (epoch=1, seq=1) -> accepted & dispatched to 2P's existing cursor!
    let t3 = t2 + Duration::from_millis(20);
    assert!(shared.ingest_v2_shared_demanded(0, mk_frame(1, 1, 0).into(), t3).is_none());
    assert!(shared.seat_has_anchor(0));
    let (d2, _) = shared.poll_coop_v2_bounded(0, &mut cursor, 48 * 1024, |_| true);
    let CursorDispatch::Send { packets: p2, is_full_gop, .. } = d2 else {
        panic!("expected Stage 2 anchor frame for 2P even with same epoch/seq");
    };
    assert!(is_full_gop);
    assert_eq!(crate::sync_v2::RelaySyncHeaderV2::parse(&p2[0]).unwrap().frame_seq, 1);

    // 8) Clean unregister drops subscriber count back to zero.
    shared.unregister_coop_v2_subscriber(0, p2_tok, t3 + Duration::from_millis(10));
    assert_eq!(shared.seat_subscriber_count(0), 0);
}
