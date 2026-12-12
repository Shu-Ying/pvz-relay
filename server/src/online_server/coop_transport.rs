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

const ACCEPT_TIMEOUT: Duration = Duration::from_secs(5);
const WRITE_TIMEOUT: Duration = Duration::from_millis(1500);

pub(super) async fn serve<S: AsyncRead + AsyncWrite + Unpin>(
    mut socket: WebSocketStream<S>,
    rooms: &Rooms,
    connection: u64,
    channel: Channel,
    pair_rate: u64,
    global: Arc<Mutex<GlobalBudget>>,
) {
    let Ok(Some(Ok(Message::Binary(bind)))) = timeout(ACCEPT_TIMEOUT, socket.next()).await else {
        return;
    };
    let Some((room, ticket)) = read_bind(&bind) else {
        return;
    };
    let Some(session) = rooms
        .coop_hub(room)
        .and_then(|hub| hub.bind(ticket, channel, Instant::now()))
    else {
        return;
    };
    let mut reply = vec![coop::VERSION];
    reply.extend(coop::CAPABILITIES.to_le_bytes());
    reply.extend(session.generation.to_le_bytes());
    if !write(&mut socket, Message::Binary(reply.into())).await {
        return;
    }
    let mut wake = interval(Duration::from_millis(8));
    wake.set_missed_tick_behavior(MissedTickBehavior::Skip);
    let mut ping = interval(Duration::from_secs(15));
    ping.set_missed_tick_behavior(MissedTickBehavior::Skip);
    let mut frame = None;
    let mut budget = (channel == Channel::Frame && session.role() == Role::P2).then(|| {
        ViewerBudget::coop(
            connection,
            0,
            coop::MAX_FRAME + 4,
            global,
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
            input = socket.next(), if channel != Channel::Control || burst < 48
                || burst_window.elapsed() >= Duration::from_millis(100) => match input {
                Some(Ok(Message::Binary(bytes))) => {
                    let now = Instant::now();
                    if now.saturating_duration_since(ingress) >= Duration::from_secs(1) {
                        ingress = now;
                        messages = 0;
                        pings = 0;
                    }
                    if now.saturating_duration_since(burst_window) >= Duration::from_millis(100) {
                        burst_window = now;
                        burst = 0;
                    }
                    messages += 1;
                    burst += 1;
                    if messages > 256 {
                        return;
                    }
                    match channel {
                        Channel::Control if !session.send_control(&bytes) => return,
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
                } else if let Some(budget) = &mut budget {
                    frame = session.poll_frame().or(frame).filter(|frame| session.frame_current(frame));
                    let now = Instant::now();
                    let mut consulted = false;
                    if let Some(data) = &frame
                        && session.try_frame_egress(data.payload.len() + 4, now, pair_rate, || {
                            consulted = true;
                            budget.try_take(data.payload.len() + 4, now)
                        })
                    {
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
