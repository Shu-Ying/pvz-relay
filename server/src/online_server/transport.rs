use super::maintenance;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::{
    io::{self, Cursor},
    sync::{Arc, Mutex, OnceLock},
    time::{Duration, Instant},
};

use futures_util::{SinkExt, StreamExt};
use tokio::{
    io::{
        AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader, Chain, Join,
    },
    net::{
        TcpStream,
        tcp::{OwnedReadHalf, OwnedWriteHalf},
    },
    sync::{OwnedSemaphorePermit, Semaphore, SemaphorePermit},
    time::timeout,
};
use tokio_tungstenite::{
    WebSocketStream, accept_hdr_async_with_config,
    tungstenite::{Message, handshake::server, http::StatusCode, protocol::WebSocketConfig},
};

use crate::room_service::{MemberProfile, RoomAdmission, RoomError, RoomSettings};

use super::{
    avatar_cache::{AvatarCache, AvatarServeResult},
    cloud_save_client::valid_avatar_token,
    config::Settings,
    protocol::{Health, Reply, Request, VERSION},
    rooms::{Membership, Rooms},
    coop_transport, spectate, spectate_budget::GlobalBudget,
};

const HTTP_TIMEOUT: Duration = Duration::from_secs(5);
const HELLO_TIMEOUT: Duration = Duration::from_secs(8);
const IDLE_TIMEOUT: Duration = Duration::from_secs(90);
const WRITE_TIMEOUT: Duration = Duration::from_secs(8);
const MAX_LOGS_PER_SECOND: u32 = 20;
const HEADER_LIMIT: u64 = 8192;
const MESSAGE_LIMIT: usize = 4096;
const GAME_MAX_WRITE_BUFFER: usize = 1024 * 1024;
const DEFAULT_MAX_WRITE_BUFFER: usize = 256 * 1024;
const ROOM_COMMAND_LIMIT: usize = 1024;
const MAX_REQUESTS_PER_SECOND: u16 = 128;
const MAX_PROFILE_SYNC_BYTES: usize = 65_536;

pub(super) struct Slots {
    capacity_rooms: std::sync::atomic::AtomicUsize,
    game: Semaphore,
    spectate: Semaphore,
    coop_control: Semaphore,
    coop_frame: Semaphore,
    stats: Semaphore,
    profile_sync: Semaphore,
    avatar: Semaphore,
}

impl Slots {
    pub fn new(max_rooms: usize) -> Self {
        Self {
            capacity_rooms: std::sync::atomic::AtomicUsize::new(max_rooms),
            game: Semaphore::new(max_rooms * (crate::room_service::VIEWER_SEATS + crate::room_service::PLAYER_SEATS) + 32),
            spectate: Semaphore::new(max_rooms * crate::room_service::VIEWER_SEATS + 16),
            coop_control: Semaphore::new(max_rooms * 12 + 16),
            coop_frame: Semaphore::new(max_rooms * 8 + 16),
            stats: Semaphore::new(64),
            profile_sync: Semaphore::new(24),
            avatar: Semaphore::new(32),
        }
    }

    pub fn grow_for_rooms(&self, new_max_rooms: usize) {
        use std::sync::atomic::Ordering;
        let mut prev = self.capacity_rooms.load(Ordering::Relaxed);
        while new_max_rooms > prev {
            match self.capacity_rooms.compare_exchange_weak(
                prev,
                new_max_rooms,
                Ordering::AcqRel,
                Ordering::Relaxed,
            ) {
                Ok(_) => {
                    let delta = new_max_rooms - prev;
                    self.game.add_permits(
                        delta * (crate::room_service::VIEWER_SEATS + crate::room_service::PLAYER_SEATS),
                    );
                    self.spectate.add_permits(delta * crate::room_service::VIEWER_SEATS);
                    self.coop_control.add_permits(delta * 12);
                    self.coop_frame.add_permits(delta * 8);
                    break;
                }
                Err(actual) => prev = actual,
            }
        }
    }
}

#[derive(Clone, Copy)]
enum Route {
    Game,
    Spectate,
    CoopControl,
    CoopFrame,
}

impl Route {
    fn path(self) -> &'static str {
        match self {
            Self::Game => "/game",
            Self::Spectate => "/spectate",
            Self::CoopControl => "/coop",
            Self::CoopFrame => "/coop/frame",
        }
    }
}

type Socket =
    WebSocketStream<Join<Chain<Cursor<Vec<u8>>, BufReader<OwnedReadHalf>>, spectate::SocketWriter>>;

struct LogRateWindow {
    window_start: Instant,
    emitted: u32,
    suppressed: u64,
}

pub(super) struct LogRateLimiter {
    limit_per_sec: u32,
    state: Mutex<LogRateWindow>,
}

impl LogRateLimiter {
    pub(super) fn new(limit_per_sec: u32, start: Instant) -> Self {
        Self {
            limit_per_sec,
            state: Mutex::new(LogRateWindow {
                window_start: start,
                emitted: 0,
                suppressed: 0,
            }),
        }
    }

    pub(super) fn check_at(&self, now: Instant) -> Option<u64> {
        let mut guard = self.state.lock().unwrap();
        if now.saturating_duration_since(guard.window_start) >= Duration::from_secs(1) {
            let prev_suppressed = guard.suppressed;
            guard.window_start = now;
            guard.emitted = 1;
            guard.suppressed = 0;
            return Some(prev_suppressed);
        }
        if guard.emitted < self.limit_per_sec {
            guard.emitted += 1;
            Some(0)
        } else {
            guard.suppressed += 1;
            None
        }
    }
}

fn rate_limited_log_check(now: Instant) -> Option<u64> {
    static LOG_LIMITER: OnceLock<LogRateLimiter> = OnceLock::new();
    LOG_LIMITER
        .get_or_init(|| LogRateLimiter::new(MAX_LOGS_PER_SECOND, now))
        .check_at(now)
}

fn safe_room_id(raw: &str) -> &str {
    if !raw.is_empty()
        && raw.len() <= 64
        && raw
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        raw
    } else {
        "invalid"
    }
}

pub(super) async fn handle(
    socket: TcpStream,
    connection: u64,
    header_slot: OwnedSemaphorePermit,
    slots: &Slots,
    settings: &Settings,
    rooms: &Rooms,
    avatar_cache: &AvatarCache,
    spectate: Option<&spectate::Service>,
    global: Arc<Mutex<GlobalBudget>>,
) {
    if socket.set_nodelay(true).is_err() {
        return;
    }
    crate::network::enable_tcp_keepalive(&socket);
    let Ok(Ok(Some((mut ws, route, _slot, updates)))) =
        timeout(HTTP_TIMEOUT, accept(socket, settings, rooms, avatar_cache, slots, header_slot)).await
    else {
        return;
    };
    match route {
        Route::Game => {
            serve_game(&mut ws, connection, settings, rooms, spectate, updates).await;
            let _ = timeout(WRITE_TIMEOUT, ws.close(None)).await;
        }
        Route::Spectate => {
            if let Some(spectate) = spectate {
                let ready = ws.get_ref().writer().readiness();
                spectate::serve(ws, connection, spectate, settings.min_protocol(), ready).await;
            }
        }
        Route::CoopControl | Route::CoopFrame => {
            let channel = if matches!(route, Route::CoopControl) { crate::coop::Channel::Control } else { crate::coop::Channel::Frame };
            if settings.coop_pair_rate.is_some() {
                coop_transport::serve(ws, rooms, connection, channel, global).await;
            }
        }
    }
}

async fn accept<'a>(
    socket: TcpStream,
    settings: &Settings,
    rooms: &Rooms,
    avatar_cache: &AvatarCache,
    slots: &'a Slots,
    header_slot: OwnedSemaphorePermit,
) -> io::Result<Option<(Socket, Route, SemaphorePermit<'a>, bool)>> {
    let ip = socket.peer_addr()?.ip();
    let (read, mut write) = socket.into_split();
    let mut reader = BufReader::new(read);
    let mut headers = Vec::new();
    let mut limited = (&mut reader).take(HEADER_LIMIT + 1);
    loop {
        let start = headers.len();
        if limited.read_until(b'\n', &mut headers).await? == 0
            || headers.len() as u64 > HEADER_LIMIT
        {
            return Ok(None);
        }
        if &headers[start..] == b"\r\n" {
            break;
        }
    }

    let request_line = headers
        .split_inclusive(|&byte| byte == b'\n')
        .next()
        .unwrap_or_default();
    if request_line.split(|&b| b == b' ').nth(1).is_some_and(|p| p.starts_with(b"/api/stats/")) {
        let head_only = request_line.starts_with(b"HEAD ");
        let stats_slot = slots.stats.try_acquire().ok();
        // Stats requests have a separate bounded queue. Release the handshake
        // permit before waiting on any query.
        drop(header_slot);
        let (status, body) = if stats_slot.is_some() {
            match super::stats_http::handle(rooms, ip, &headers).await {
                Ok(body) => ("200 OK", body),
                Err(status) => (status, std::sync::Arc::from(format!(r#"{{"error":"{status}"}}"#))),
            }
        } else {
            (
                "503 Service Unavailable",
                std::sync::Arc::from(r#"{"error":"503 Service Unavailable"}"#),
            )
        };
        let allow = if status == "405 Method Not Allowed" {
            "Allow: GET\r\n"
        } else {
            ""
        };
        let response = format!(
            "HTTP/1.1 {status}\r\n{allow}Content-Type: application/json; charset=utf-8\r\nCache-Control: no-store\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            body.len()
        );
        write.write_all(response.as_bytes()).await?;
        if !head_only {
            write.write_all(body.as_bytes()).await?;
        }
        write.shutdown().await?;
        return Ok(None);
    }
    if request_line.split(|&b| b == b' ').nth(1) == Some(b"/profile/sync") {
        let sync_slot = slots.profile_sync.try_acquire().ok();
        drop(header_slot);
        serve_profile_sync(
            request_line,
            &headers,
            &mut reader,
            &mut write,
            sync_slot.is_some(),
            settings,
            rooms,
        )
        .await?;
        write.shutdown().await?;
        return Ok(None);
    }
    if let Some(target) = std::str::from_utf8(request_line).ok().and_then(|line| {
        let mut fields = line.split_ascii_whitespace();
        let (method, target, version) = (fields.next()?, fields.next()?, fields.next()?);
        (method == "GET" && matches!(version, "HTTP/1.0" | "HTTP/1.1")
            && fields.next().is_none() && target.split('?').next() == Some("/config"))
            .then_some(target)
    }) {
        serve_config(&mut write, target, &headers, rooms).await?;
        return Ok(None);
    }
    if request_line.split(|&b| b == b' ').nth(1).is_some_and(|p| p.starts_with(b"/avatar/")) {
        drop(header_slot);
        serve_avatar(
            ip,
            request_line,
            &headers,
            &mut write,
            slots,
            settings,
            rooms,
            avatar_cache,
        )
        .await?;
        write.shutdown().await?;
        return Ok(None);
    }
    if request_line.split(|&b| b == b' ').nth(1).is_some_and(|p| p.starts_with(b"/admin/")) {
        let (status, body) = match maintenance::admin(ip, &headers, &mut reader, rooms, avatar_cache).await {
            Ok(body) => ("200 OK", body),
            Err(status) => (status, maintenance::error(status)),
        };
        let hash = maintenance::sha256(&body);
        let response = format!("HTTP/1.1 {status}\r\nX-Pvz-Sha256: {hash}\r\nContent-Type: application/json\r\nCache-Control: no-store\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
        write.write_all(response.as_bytes()).await?;
        write.write_all(&body).await?;
        write.shutdown().await?;
        return Ok(None);
    }
    drop(header_slot);
    match request_line {
        b"GET /health HTTP/1.1\r\n"
        | b"GET /health HTTP/1.0\r\n"
        | b"HEAD /health HTTP/1.1\r\n"
        | b"HEAD /health HTTP/1.0\r\n" => {
            let body = serde_json::to_vec(&Health {
                cloud_save_enabled: rooms.cloud.is_some(),
                speedrun_leaderboard_enabled: settings.speedrun.is_some(),
                profile_sync_enabled: settings.profile_sync_enabled && rooms.cloud.is_some(),
                qq_avatar_enabled: settings.qq_avatar_enabled && rooms.cloud.is_some(),
                status: "ok",
                protocol_version: VERSION,
                release_version: maintenance::release_version(),
                online_clients: rooms.online.load(Ordering::Relaxed),
                active_rooms: rooms.active_count(),
                pending_update: maintenance::pending(),
                requires_password: settings.requires_password(),
                spectate_enabled: settings.spectate.is_some(),
                coop_enabled: settings.coop_pair_rate.is_some(),
                coop_version: crate::coop::VERSION,
                coop_capabilities: crate::coop::CAPABILITIES,
            })?;
            let header = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nCache-Control: no-store\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            write.write_all(header.as_bytes()).await?;
            if request_line.starts_with(b"GET ") {
                write.write_all(&body).await?;
            }
            write.shutdown().await?;
            return Ok(None);
        }
        b"GET /version.json HTTP/1.1\r\n"
        | b"GET /version.json HTTP/1.0\r\n"
        | b"HEAD /version.json HTTP/1.1\r\n"
        | b"HEAD /version.json HTTP/1.0\r\n" => {
            match settings.read_version_manifest() {
                Ok(manifest) => {
                    let body = serde_json::to_vec(&manifest)?;
                    let hash = maintenance::sha256(&body);
                    let common = format!("ETag: \"{hash}\"\r\nCache-Control: no-cache\r\nConnection: close\r\n");
                    if matches_etag(&headers, &hash) {
                        write.write_all(format!("HTTP/1.1 304 Not Modified\r\n{common}\r\n").as_bytes()).await?;
                    } else {
                        let header = format!("HTTP/1.1 200 OK\r\n{common}Content-Type: application/json\r\nContent-Length: {}\r\n\r\n", body.len());
                        write.write_all(header.as_bytes()).await?;
                        if request_line.starts_with(b"GET ") {
                            write.write_all(&body).await?;
                        }
                    }
                }
                Err(error) if error.kind() == io::ErrorKind::NotFound => {
                    write
                        .write_all(
                            b"HTTP/1.1 404 Not Found\r\nCache-Control: no-store\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                        )
                        .await?;
                }
                Err(_) => {
                    write
                        .write_all(
                            b"HTTP/1.1 500 Internal Server Error\r\nCache-Control: no-store\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                        )
                        .await?;
                }
            }
            write.shutdown().await?;
            return Ok(None);
        }
        _ => {}
    }

    let path = std::str::from_utf8(request_line)
        .ok()
        .and_then(|line| line.split_ascii_whitespace().nth(1));
    let (route, slots, limit) = match path {
        Some("/game") => (Route::Game, &slots.game, MESSAGE_LIMIT),
        Some("/spectate") if settings.spectate.is_some() => {
            (Route::Spectate, &slots.spectate, spectate::MAX_WS_MESSAGE)
        }
        Some("/coop") if settings.coop_pair_rate.is_some() => (Route::CoopControl, &slots.coop_control, crate::coop::MAX_CONTROL),
        Some("/coop/frame") if settings.coop_pair_rate.is_some() => (Route::CoopFrame, &slots.coop_frame, spectate::MAX_WS_MESSAGE),
        _ => {
            write
                .write_all(
                    b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                )
                .await?;
            return Ok(None);
        }
    };
    let Ok(slot) = slots.try_acquire() else {
        write.write_all(b"HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").await?;
        return Ok(None);
    };

    let write = if matches!(route, Route::Spectate) {
        spectate::SocketWriter::viewer(write)
    } else {
        spectate::SocketWriter::Plain(write)
    };
    let stream = tokio::io::join(Cursor::new(headers).chain(reader), write);
    let max_write_buffer = if matches!(route, Route::Game) {
        GAME_MAX_WRITE_BUFFER
    } else {
        DEFAULT_MAX_WRITE_BUFFER
    };
    let config = WebSocketConfig::default()
        .read_buffer_size(4096)
        .write_buffer_size(0)
        .max_write_buffer_size(max_write_buffer)
        .max_message_size(Some(limit))
        .max_frame_size(Some(limit));
    let mut updates = false;
    #[expect(
        clippy::result_large_err,
        reason = "Tungstenite's handshake callback requires an unboxed HTTP error response"
    )]
    let ws = accept_hdr_async_with_config(
        stream,
        |request: &server::Request, response| {
            if request.uri().path() == route.path() && request.uri().query().is_none() {
                updates = request.headers().get("x-pvz-status").is_some_and(|v| v == "1");
                return Ok(response);
            }
            let mut error = server::ErrorResponse::new(None);
            *error.status_mut() = StatusCode::NOT_FOUND;
            Err(error)
        },
        Some(config),
    )
    .await
    .map_err(io::Error::other)?;
    Ok(Some((ws, route, slot, updates)))
}

struct OnlineGuard<'a>(&'a AtomicUsize);
impl Drop for OnlineGuard<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Relaxed);
    }
}

// Opted-in sockets only. Control frames never enter the request/reply FIFO.
fn status_frame(rooms: &Rooms) -> Option<Message> {
    let online = rooms.online.load(Ordering::Relaxed);
    let payload = if let Some(p) = maintenance::pending() {
        let step = p.step();
        format!("PVZ {} {} {} {} {}", online, rooms.active_count(), p.remaining_sec, p.target_version, step)
    } else {
        format!("PVZ {} {} 0 - 0", online, rooms.active_count())
    };
    (payload.len() <= 125).then(|| Message::Pong(payload.into_bytes().into()))
}

async fn serve_game<S: AsyncRead + AsyncWrite + Unpin>(
    ws: &mut WebSocketStream<S>,
    connection: u64,
    settings: &Settings,
    rooms: &Rooms,
    spectate: Option<&spectate::Service>,
    updates: bool,
) {
    let hello = match timeout(HELLO_TIMEOUT, ws.next()).await {
        Ok(Some(Ok(Message::Text(hello)))) => hello,
        Err(_) => {
            eprintln!("pvz-relay-server game disconnect room=- role=none reason=hello_timeout");
            return;
        }
        Ok(Some(Err(_))) => {
            eprintln!("pvz-relay-server game disconnect room=- role=none reason=ws_error");
            return;
        }
        _ => return,
    };
    let min_protocol = settings.min_protocol();
    let mut hello_uid = None;
    let reply = match serde_json::from_str::<Request>(&hello) {
        Ok(Request::Hello {
            client_uid: Some(ref id),
            ..
        }) if !crate::room_service::cloud_save::valid_uid(id) => Reply::Error { code: "INVALID" },
        Ok(Request::Hello {
            protocol_version, ..
        }) if protocol_version < min_protocol => Reply::Error {
            code: "VERSION_OUTDATED",
        },
        Ok(Request::Hello {
            protocol_version, ..
        }) if protocol_version != VERSION => Reply::Error { code: "VERSION" },
        Ok(Request::Hello {
            server_password,
            client_uid,
            ..
        }) if settings.permits(server_password.as_deref()) => {
            hello_uid = client_uid;
            Reply::Hello {
                protocol_version: VERSION,
                join_resume_token: true,
            }
        }
        Ok(Request::Hello { .. }) => Reply::Error {
            code: "SERVER_PASSWORD",
        },
        _ => Reply::Error {
            code: "HELLO_REQUIRED",
        },
    };
    let authenticated = matches!(reply, Reply::Hello { .. });
    if write_reply(ws, reply).await.is_err() {
        eprintln!("pvz-relay-server game disconnect room=- role=none reason=write_timeout");
        return;
    }
    if !authenticated {
        return;
    }

    rooms.online.fetch_add(1, Ordering::Relaxed);
    let _online = OnlineGuard(&rooms.online);
    let mut events = rooms.maintenance_event.subscribe();
    let mut tick = tokio::time::interval(Duration::from_secs(5));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut idle = tokio::time::Instant::now() + IDLE_TIMEOUT;
    let mut membership: Option<Membership> = None;
    let mut last_room_id = String::from("-");
    let mut last_role: &'static str = "none";
    let mut period_start = Instant::now();
    let mut requests = 0;
    let disconnect_reason: &'static str = loop {
        let frame = tokio::select! {
            biased;
            revocation = wait_for_revocation(&mut membership) => {
                if let Some(rev) = revocation {
                    if !rev.coin_credits.is_empty() {
                        let mut text = String::new();
                        for (batch, amount) in rev.coin_credits {
                            let _ = std::fmt::Write::write_fmt(
                                &mut text,
                                format_args!("COOP_COINS_CREDIT {batch} {amount}\n"),
                            );
                        }
                        let _ = std::fmt::Write::write_fmt(
                            &mut text,
                            format_args!("ERR {}\n", rev.code),
                        );
                        if write_reply(ws, Reply::Command { text }).await.is_ok() {
                            wait_coin_receipt(ws, &membership).await;
                        }
                    } else {
                        let _ = write_reply(ws, Reply::Error { code: rev.code }).await;
                    }
                }
                break "revoked";
            }
            _ = events.changed(), if updates => {
                tick.reset_immediately();
                continue;
            }
            _ = tick.tick(), if updates => {
                if let Some(msg) = status_frame(rooms)
                    && !timeout(WRITE_TIMEOUT, ws.send(msg)).await.is_ok_and(|r| r.is_ok()) {
                    break "write_timeout";
                }
                continue;
            }
            frame = tokio::time::timeout_at(idle, ws.next()) => frame,
        };
        let frame = match frame {
            Ok(Some(Ok(frame))) => frame,
            Err(_) => break "idle_timeout",
            Ok(None) => break "client_eof",
            Ok(Some(Err(_))) => break "ws_error",
        };
        idle = tokio::time::Instant::now() + IDLE_TIMEOUT;
        let now = Instant::now();
        if now.duration_since(period_start) >= Duration::from_secs(1) {
            period_start = now;
            requests = 0;
        }
        requests += 1;
        if requests > MAX_REQUESTS_PER_SECOND {
            let _ = write_reply(ws, Reply::Error { code: "RATE_LIMIT" }).await;
            break "rate_limit";
        }
        let is_settlement = if membership.is_none() {
            crate::room_service::is_coin_settlement
        } else {
            crate::room_service::is_live_coin_settlement
        };
        let mut reject_ctx: Option<(&'static str, String)> = None;
        let reply = match frame {
            Message::Text(text) => match serde_json::from_str::<Request>(&text) {
                Ok(mut request) => {
                    drop(text);
                    reject_ctx = match &request {
                        Request::Join { room_id, .. } => {
                            Some(("join", safe_room_id(room_id).to_owned()))
                        }
                        Request::Resume { room_id, .. } => {
                            Some(("resume", safe_room_id(room_id).to_owned()))
                        }
                        _ => None,
                    };
                    match &mut request {
                        Request::Create { client_uid, .. }
                        | Request::Join { client_uid, .. }
                        | Request::Resume { client_uid, .. } if client_uid.is_none() => {
                            *client_uid = hello_uid.clone();
                        }
                        _ => {}
                    }
                    dispatch(settings, rooms, &mut membership, connection, request, now, spectate).await
                }
                Err(_) => Err("INVALID"),
            },
            Message::Ping(_) => {
                if !timeout(WRITE_TIMEOUT, ws.flush())
                    .await
                    .is_ok_and(|result| result.is_ok())
                {
                    break "write_timeout";
                }
                continue;
            }
            Message::Pong(_) => continue,
            Message::Close(_) => break "client_eof",
            _ => Err("INVALID"),
        };
        if let Some(member) = membership.as_ref() {
            let (id, role) = member.log_info();
            last_room_id = id;
            last_role = role;
        }
        if let Some((op, room_id)) = reject_ctx {
            let rejected_err = match &reply {
                Err(code) => Some(*code),
                Ok(Reply::Command { text }) if is_settlement(text) => text
                    .strip_suffix('\n')
                    .and_then(|s| s.rsplit_once("\nERR "))
                    .map(|(_, code)| code),
                _ => None,
            };
            if let Some(err_code) = rejected_err
                && let Some(suppressed) = rate_limited_log_check(now)
            {
                if suppressed > 0 {
                    eprintln!(
                        "pvz-relay-server game reject op={op} room={room_id} err={err_code} suppressed={suppressed}"
                    );
                } else {
                    eprintln!(
                        "pvz-relay-server game reject op={op} room={room_id} err={err_code}"
                    );
                }
            }
        }
        if updates && matches!(&reply, Ok(Reply::Joined { .. })) {
            tick.reset_immediately();
        }
        let settling = matches!(&reply, Ok(Reply::Command { text })
            if is_settlement(text));
        if write_reply(ws, reply.unwrap_or_else(|code| Reply::Error { code }))
            .await
            .is_err()
        {
            break "write_timeout";
        }
        if settling {
            wait_coin_receipt(ws, &membership).await;
            break "revoked";
        }
    };
    if disconnect_reason == "rate_limit" {
        if let Some(suppressed) = rate_limited_log_check(Instant::now()) {
            if suppressed > 0 {
                eprintln!(
                    "pvz-relay-server game disconnect room={last_room_id} role={last_role} reason=rate_limit suppressed={suppressed}"
                );
            } else {
                eprintln!(
                    "pvz-relay-server game disconnect room={last_room_id} role={last_role} reason=rate_limit"
                );
            }
        }
    } else if disconnect_reason != "client_eof" || last_room_id != "-" {
        eprintln!(
            "pvz-relay-server game disconnect room={last_room_id} role={last_role} reason={disconnect_reason}"
        );
    }
}

// A revoked socket may only finish the durable receipt. Ignore stale pipelined
// commands, bound the drain, and retain the ledger if the socket disappears.
async fn wait_coin_receipt<S: AsyncRead + AsyncWrite + Unpin>(
    ws: &mut WebSocketStream<S>, membership: &Option<Membership>,
) {
    let Some(member) = membership else { return };
    let _ = timeout(WRITE_TIMEOUT, async {
        for _ in 0..128 {
            let Some(Ok(frame)) = ws.next().await else { break };
            if let Message::Text(text) = frame
                && let Ok(Request::Command { line, .. }) = serde_json::from_str(&text)
                && member.acknowledge_coins(&line)
            {
                break;
            }
        }
    }).await;
}

async fn wait_for_revocation(membership: &mut Option<Membership>) -> Option<super::rooms::Revocation> {
    match membership {
        Some(member) => (&mut member.revoked).await.ok().flatten(),
        None => std::future::pending().await,
    }
}

async fn resolve_identity(
    settings: &Settings, rooms: &Rooms, want: bool, key: Option<String>,
) -> super::cloud_save_client::Identity {
    let Some(key) = key.filter(|k| !k.trim().is_empty()) else { return Default::default() };
    let (token, avatar) = tokio::join!(
        async { settings.speedrun.as_ref()?.bind_speedrun(&key).await },
        async {
            if !want || !settings.qq_avatar_enabled { return None; }
            rooms.cloud.as_ref()?.bind_avatar(&key).await
        }
    );
    drop(key);
    super::cloud_save_client::Identity { token, avatar, want }
}

async fn dispatch(
    settings: &Settings,
    rooms: &Rooms,
    membership: &mut Option<Membership>,
    connection: u64,
    request: Request,
    now: Instant,
    spectate: Option<&spectate::Service>,
) -> Result<Reply, RoomError> {
    let (room_id, token, member) = match request {
        Request::Create {
            client_uid: Some(ref id),
            ..
        }
        | Request::Join {
            client_uid: Some(ref id),
            ..
        }
        | Request::Resume {
            client_uid: Some(ref id),
            ..
        } if !crate::room_service::cloud_save::valid_uid(id) => return Err("INVALID"),
        Request::CloudSaveAuth { save_key } => {
            return Ok(rooms
                .cloud
                .as_ref()
                .ok_or("CLOUD_SAVE_DISABLED")?
                .auth(save_key)
                .await);
        }
        Request::Hello { .. } => return Err("HELLO_ALREADY_ACCEPTED"),
        Request::List => {
            return Ok(Reply::Rooms {
                rooms: rooms.list(),
            });
        }
        Request::Command {
            line,
            use_qq_avatar,
            avatar_save_key,
        } => {
            let member = membership.as_ref().ok_or("SESSION")?;
            if line.len() > ROOM_COMMAND_LIMIT || line.chars().any(char::is_control) {
                return Err("INVALID");
            }
            let parts: Vec<_> = line.split_ascii_whitespace().collect();
            let text = if let ["AVATAR", avatar] = parts.as_slice() {
                let qq_avatar =
                    resolve_identity(settings, rooms, use_qq_avatar, avatar_save_key).await;
                member.command_avatar(avatar, qq_avatar, now)
            } else {
                drop(avatar_save_key);
                member.command(&parts, now)
            };
            if text == "LEFT\n" {
                *membership = None;
            }
            return Ok(Reply::Command { text });
        }
        Request::SpectateTicket { match_id } => {
            let member = membership.as_ref().ok_or("SESSION")?;
            let service = spectate.ok_or("SPECTATE_DISABLED")?;
            let ticket = service
                .issue(member.spectate_hub(), connection, match_id, now)
                .ok_or("MATCH")?;
            return Ok(Reply::SpectateTicket { ticket });
        }
        Request::CoopTicket { match_id, seat, role, channel, version, capabilities } => {
            if version != crate::coop::VERSION || capabilities & crate::coop::CAPABILITIES == 0 {
                return Err("COOP_VERSION");
            }
            let member = membership.as_ref().ok_or("SESSION")?;
            let role = crate::coop::Role::parse(&role).ok_or("INVALID")?;
            let channel = crate::coop::Channel::parse(&channel).ok_or("INVALID")?;
            let ticket = member.coop_ticket(seat, role, channel, match_id, now)?;
            return Ok(Reply::CoopTicket { ticket });
        }
        _ if membership.is_some() => return Err("ALREADY_IN_ROOM"),
        Request::Create { .. } if maintenance::pending().is_some_and(|p| p.draining) =>
            return Err("MAINTENANCE_DRAINING"),
        Request::Create {
            client_uid,
            cloud_save_key,
            cloud_save_slot,
            resume_code,
            capacity,
            difficulty,
            allow_spectate,
            game_mode,
            name_hex,
            room_password_hex,
            identity,
            avatar,
            player_name_hex,
            sunflower_trophy,
            extensions,
            use_qq_avatar,
            avatar_save_key,
        } => {
            let game_mode = crate::stage::GameMode::from_u8(game_mode).ok_or("INVALID")?;
            let room_settings = RoomSettings::hosted_with_mode(
                capacity,
                difficulty,
                allow_spectate,
                game_mode,
                &name_hex,
                room_password_hex.as_deref().unwrap_or("-"),
            )?;
            let token = format!("{:032x}", rand::random::<u128>());
            let profile = MemberProfile {
                extensions: &extensions,
                key: &token,
                identity: &identity,
                avatar: &avatar.to_string(),
                name_hex: &player_name_hex,
                sunflower_trophy,
            };
            let mut creation =
                if cloud_save_key.is_some() || cloud_save_slot.is_some() || resume_code.is_some() {
                    if game_mode == crate::stage::GameMode::Score {
                        return Err("CLOUD_SAVE_DISABLED");
                    }
                    let client = rooms.cloud.as_ref().ok_or("CLOUD_SAVE_DISABLED")?;
                    rooms.check_capacity()?;
                    crate::room_service::validate_online_host(profile)?;
                    let config = rooms.config.latest();
                    let mut options = client
                        .prepare(cloud_save_key, cloud_save_slot, resume_code, &config)
                        .await?;
                    options.config = Some(config);
                    options
                } else {
                    Default::default()
                };
            creation.uid = client_uid;
            creation.identity =
                resolve_identity(settings, rooms, use_qq_avatar, avatar_save_key).await;
            let (id, member) =
                rooms.create_online(connection, room_settings, profile, Instant::now(), creation)?;
            (id, token, member)
        }
        Request::Join {
            client_uid,
            room_id,
            watch,
            resume_token,
            room_password_hex,
            identity,
            avatar,
            player_name_hex,
            sunflower_trophy,
            extensions,
            use_qq_avatar,
            avatar_save_key,
        } => {
            let token = match resume_token {
                Some(token)
                    if token.len() == 32 && token.bytes().all(|byte| byte.is_ascii_hexdigit()) =>
                {
                    token
                }
                Some(_) => return Err("INVALID"),
                None => format!("{:032x}", rand::random::<u128>()),
            };
            let qq_avatar =
                resolve_identity(settings, rooms, use_qq_avatar, avatar_save_key).await;
            let profile = MemberProfile {
                extensions: &extensions,
                key: &token,
                identity: &identity,
                avatar: &avatar.to_string(),
                name_hex: &player_name_hex,
                sunflower_trophy,
            };
            let password_hex = room_password_hex.as_deref().unwrap_or("-");
            let admission = if watch {
                RoomAdmission::Watch {
                    profile,
                    password_hex,
                }
            } else {
                RoomAdmission::Join {
                    profile,
                    password_hex,
                }
            };
            let member =
                rooms.attach_online(&room_id, connection, admission, Instant::now(), client_uid, qq_avatar)?;
            (room_id, token, member)
        }
        Request::Resume {
            client_uid,
            extensions,
            room_id,
            resume_token,
        } => {
            let member = rooms.attach_online(
                &room_id,
                connection,
                RoomAdmission::Resume {
                    key: &resume_token,
                    extensions: &extensions,
                },
                now,
                client_uid,
                Default::default(),
            )?;
            (room_id, resume_token, member)
        }
    };
    if let Some(text) = member.settlement_reply() {
        *membership = Some(member);
        return Ok(Reply::Command { text });
    }
    let config_hash = member.config_hash();
    *membership = Some(member);
    Ok(Reply::Joined {
        room_id,
        resume_token: token,
        config_hash,
    })
}

async fn write_reply<S: AsyncRead + AsyncWrite + Unpin>(
    ws: &mut WebSocketStream<S>,
    reply: Reply,
) -> io::Result<()> {
    timeout(
        WRITE_TIMEOUT,
        ws.send(Message::Text(serde_json::to_string(&reply)?.into())),
    )
    .await?
    .map_err(io::Error::other)
}


fn matches_etag(headers: &[u8], current: &str) -> bool {
    std::str::from_utf8(headers).unwrap_or_default().lines().skip(1)
        .filter_map(|line| line.split_once(':'))
        .filter(|(name, _)| name.eq_ignore_ascii_case("If-None-Match"))
        .flat_map(|(_, value)| value.split(','))
        .any(|tag| {
            let tag = tag.trim();
            let tag = tag.strip_prefix("W/").unwrap_or(tag);
            tag == "*" || tag == current || tag.strip_prefix('"').and_then(|s| s.strip_suffix('"')) == Some(current)
        })
}

async fn serve_config(
    write: &mut OwnedWriteHalf,
    target: &str,
    headers: &[u8],
    rooms: &Rooms,
) -> io::Result<()> {
    let mut hash = None;
    let mut room = None;
    if let Some((_, query)) = target.split_once('?') {
        for (name, value) in query.split('&').filter_map(|part| part.split_once('=')) {
            match name {
                "hash" => hash = Some(value),
                "room" => room = Some(value),
                _ => {}
            }
        }
    }
    let snapshot = match room {
        Some(id) => rooms.game_config(id),
        None => Some(rooms.config.latest()),
    };
    let Some(snapshot) = snapshot else {
        return write.write_all(b"HTTP/1.1 404 Not Found\r\nCache-Control: no-store\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").await;
    };
    let current = snapshot.hash();
    let etag_matches = matches_etag(headers, current);
    let common = format!("ETag: \"{current}\"\r\nX-Config-Hash: {current}\r\nCache-Control: no-cache\r\nConnection: close\r\n");
    if etag_matches || hash == Some(current) {
        return write.write_all(format!("HTTP/1.1 304 Not Modified\r\n{common}\r\n").as_bytes()).await;
    }
    let body = super::game_config::gzip(snapshot.bytes())?;
    let response = format!(
        "HTTP/1.1 200 OK\r\n{common}Content-Type: application/json\r\nContent-Encoding: gzip\r\nContent-Length: {}\r\n\r\n",
        body.len(),
    );
    write.write_all(response.as_bytes()).await?;
    write.write_all(&body).await
}

fn http_status_line(code: u16) -> Option<&'static str> {
    match code {
        200 => Some("200 OK"),
        400 => Some("400 Bad Request"),
        401 => Some("401 Unauthorized"),
        403 => Some("403 Forbidden"),
        405 => Some("405 Method Not Allowed"),
        413 => Some("413 Payload Too Large"),
        429 => Some("429 Too Many Requests"),
        502 => Some("502 Bad Gateway"),
        503 => Some("503 Service Unavailable"),
        504 => Some("504 Gateway Timeout"),
        _ => None,
    }
}

async fn write_json_response(
    write: &mut OwnedWriteHalf,
    status: &str,
    extra_headers: &str,
    body: &[u8],
) -> io::Result<()> {
    let head = format!(
        "HTTP/1.1 {status}\r\n{extra_headers}Content-Type: application/json; charset=utf-8\r\nCache-Control: no-store\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    write.write_all(head.as_bytes()).await?;
    write.write_all(body).await
}

async fn serve_profile_sync(
    request_line: &[u8],
    headers: &[u8],
    reader: &mut BufReader<OwnedReadHalf>,
    write: &mut OwnedWriteHalf,
    has_slot: bool,
    settings: &Settings,
    rooms: &Rooms,
) -> io::Result<()> {
    let valid_method = matches!(
        request_line,
        b"POST /profile/sync HTTP/1.1\r\n" | b"POST /profile/sync HTTP/1.0\r\n"
    );
    if !valid_method {
        return write_json_response(
            write,
            "405 Method Not Allowed",
            "Allow: POST\r\n",
            br#"{"error":"method_not_allowed"}"#,
        )
        .await;
    }
    if !has_slot {
        return write_json_response(
            write,
            "503 Service Unavailable",
            "",
            br#"{"error":"service_busy"}"#,
        )
        .await;
    }
    let Some(cloud) = rooms
        .cloud
        .as_ref()
        .filter(|_| settings.profile_sync_enabled)
    else {
        return write_json_response(
            write,
            "503 Service Unavailable",
            "",
            br#"{"error":"profile_sync_disabled"}"#,
        )
        .await;
    };

    let Ok(header_text) = std::str::from_utf8(headers) else {
        return write_json_response(
            write,
            "400 Bad Request",
            "",
            br#"{"error":"invalid_payload"}"#,
        )
        .await;
    };
    let mut content_length: Option<usize> = None;
    let mut server_password: Option<&str> = None;
    let mut bad_headers = false;
    for line in header_text.lines().skip(1) {
        let Some((name, value)) = line.split_once(':') else {
            continue;
        };
        let value = value.trim();
        if name.eq_ignore_ascii_case("Content-Length") {
            if content_length.is_some() {
                bad_headers = true;
                break;
            }
            match value.parse::<usize>() {
                Ok(n) if value.bytes().all(|b| b.is_ascii_digit()) => content_length = Some(n),
                _ => {
                    bad_headers = true;
                    break;
                }
            }
        } else if name.eq_ignore_ascii_case("Transfer-Encoding") {
            bad_headers = true;
            break;
        } else if name.eq_ignore_ascii_case("X-Pvz-Server-Password") {
            server_password = Some(value);
        }
    }
    if !settings.permits(server_password) {
        return write_json_response(
            write,
            "401 Unauthorized",
            "",
            br#"{"error":"server_password"}"#,
        )
        .await;
    }
    let Some(len) = content_length.filter(|_| !bad_headers) else {
        return write_json_response(
            write,
            "400 Bad Request",
            "",
            br#"{"error":"invalid_payload"}"#,
        )
        .await;
    };
    if len == 0 {
        return write_json_response(
            write,
            "400 Bad Request",
            "",
            br#"{"error":"invalid_payload"}"#,
        )
        .await;
    }
    if len > MAX_PROFILE_SYNC_BYTES {
        return write_json_response(
            write,
            "413 Payload Too Large",
            "",
            br#"{"error":"payload_too_large"}"#,
        )
        .await;
    }

    let mut body = vec![0u8; len];
    if reader.read_exact(&mut body).await.is_err() {
        return write_json_response(
            write,
            "400 Bad Request",
            "",
            br#"{"error":"invalid_payload"}"#,
        )
        .await;
    }
    let valid_json = serde_json::from_slice::<serde_json::Value>(&body)
        .ok()
        .is_some_and(|v| {
            let Some(obj) = v.as_object() else {
                return false;
            };
            let key_ok = obj
                .get("save_key")
                .and_then(|v| v.as_str())
                .is_some_and(|s| !s.trim().is_empty() && s.len() <= 256 && !s.chars().any(char::is_control));
            let uid_ok = obj
                .get("client_uid")
                .and_then(|v| v.as_str())
                .is_some_and(|s| !s.trim().is_empty() && s.len() <= 64 && !s.chars().any(char::is_control));
            let ver_ok = obj
                .get("schema_version")
                .and_then(|v| v.as_i64())
                == Some(1);
            let prof_ok = obj.get("profile").is_some_and(|v| v.is_object());
            key_ok && uid_ok && ver_ok && prof_ok
        });
    if !valid_json {
        return write_json_response(
            write,
            "400 Bad Request",
            "",
            br#"{"error":"invalid_payload"}"#,
        )
        .await;
    }

    match cloud.sync_profile(&body).await {
        Ok(resp) => {
            if let Some(status) = http_status_line(resp.status) {
                let extra = resp
                    .retry_after
                    .as_deref()
                    .filter(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_graphic() || b == b' '))
                    .map(|s| format!("Retry-After: {s}\r\n"))
                    .unwrap_or_default();
                let resp_body = if resp.body.is_empty() {
                    b"{}".as_slice()
                } else {
                    resp.body.as_slice()
                };
                write_json_response(write, status, &extra, resp_body).await
            } else {
                write_json_response(
                    write,
                    "502 Bad Gateway",
                    "",
                    br#"{"error":"upstream_unavailable"}"#,
                )
                .await
            }
        }
        Err(super::cloud_save_client::ProfileSyncUpstreamError::Timeout) => {
            write_json_response(
                write,
                "504 Gateway Timeout",
                "",
                br#"{"error":"upstream_timeout"}"#,
            )
            .await
        }
        Err(super::cloud_save_client::ProfileSyncUpstreamError::Unavailable) => {
            write_json_response(
                write,
                "502 Bad Gateway",
                "",
                br#"{"error":"upstream_unavailable"}"#,
            )
            .await
        }
    }
}

async fn write_empty_response(
    write: &mut OwnedWriteHalf,
    status: &str,
    extra_headers: &str,
) -> io::Result<()> {
    let header = format!(
        "HTTP/1.1 {status}\r\n{extra_headers}Content-Length: 0\r\nConnection: close\r\n\r\n"
    );
    write.write_all(header.as_bytes()).await
}

#[expect(clippy::too_many_arguments)]
async fn serve_avatar(
    ip: std::net::IpAddr,
    request_line: &[u8],
    headers: &[u8],
    write: &mut OwnedWriteHalf,
    slots: &Slots,
    settings: &Settings,
    rooms: &Rooms,
    avatar_cache: &AvatarCache,
) -> io::Result<()> {
    let Some(line) = std::str::from_utf8(request_line).ok() else {
        return write_empty_response(write, "400 Bad Request", "Cache-Control: no-store\r\n").await;
    };
    let mut parts = line.split_ascii_whitespace();
    let (Some(method), Some(target), Some(version), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return write_empty_response(write, "400 Bad Request", "Cache-Control: no-store\r\n").await;
    };
    if !matches!(version, "HTTP/1.0" | "HTTP/1.1") {
        return write_empty_response(write, "400 Bad Request", "Cache-Control: no-store\r\n").await;
    }
    if method != "GET" {
        return write_empty_response(
            write,
            "405 Method Not Allowed",
            "Allow: GET\r\nCache-Control: no-store\r\n",
        )
        .await;
    }
    if !settings.qq_avatar_enabled {
        return write_empty_response(write, "404 Not Found", "Cache-Control: no-store\r\n").await;
    }
    let Some(client) = rooms.cloud.as_ref() else {
        return write_empty_response(write, "404 Not Found", "Cache-Control: no-store\r\n").await;
    };
    let Ok(_slot) = slots.avatar.try_acquire() else {
        return write_empty_response(
            write,
            "503 Service Unavailable",
            "Cache-Control: no-store\r\n",
        )
        .await;
    };
    if !avatar_cache.allow_ip(ip) {
        return write_empty_response(
            write,
            "429 Too Many Requests",
            "Cache-Control: no-store\r\n",
        )
        .await;
    }
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    let Some(token) = path.strip_prefix("/avatar/") else {
        return write_empty_response(write, "400 Bad Request", "Cache-Control: no-store\r\n").await;
    };
    if !valid_avatar_token(token) {
        return write_empty_response(write, "400 Bad Request", "Cache-Control: no-store\r\n").await;
    }
    if !query.is_empty() {
        let valid_query = query
            .strip_prefix("rev=")
            .is_some_and(|v| !v.is_empty() && v.parse::<u32>().is_ok());
        if !valid_query {
            return write_empty_response(write, "400 Bad Request", "Cache-Control: no-store\r\n")
                .await;
        }
    }
    let if_none_match = std::str::from_utf8(headers)
        .ok()
        .and_then(|text| {
            text.lines()
                .skip(1)
                .filter_map(|l| l.split_once(':'))
                .find(|(k, _)| k.eq_ignore_ascii_case("If-None-Match"))
                .map(|(_, v)| v.trim().to_owned())
        });
    match avatar_cache
        .get_or_fetch(client, token, if_none_match.as_deref())
        .await
    {
        AvatarServeResult::Ok { bytes, etag } => {
            let etag_hdr = etag
                .filter(|v| !v.is_empty() && !v.chars().any(char::is_control))
                .map(|v| format!("ETag: {v}\r\n"))
                .unwrap_or_default();
            let header = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: image/png\r\n{etag_hdr}Cache-Control: public, max-age=3600\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                bytes.len()
            );
            write.write_all(header.as_bytes()).await?;
            write.write_all(&bytes).await
        }
        AvatarServeResult::NotModified { etag } => {
            let etag_hdr = etag
                .filter(|v| !v.is_empty() && !v.chars().any(char::is_control))
                .map(|v| format!("ETag: {v}\r\n"))
                .unwrap_or_default();
            write_empty_response(
                write,
                "304 Not Modified",
                &format!("{etag_hdr}Cache-Control: public, max-age=3600\r\n"),
            )
            .await
        }
        AvatarServeResult::Forbidden => {
            write_empty_response(write, "403 Forbidden", "Cache-Control: no-store\r\n").await
        }
        AvatarServeResult::NotFound => {
            write_empty_response(write, "404 Not Found", "Cache-Control: no-store\r\n").await
        }
        AvatarServeResult::BadGateway => {
            write_empty_response(write, "502 Bad Gateway", "Cache-Control: no-store\r\n").await
        }
    }
}

#[cfg(test)]
mod rate_limiter_tests {
    use super::LogRateLimiter;
    use std::time::{Duration, Instant};

    #[test]
    fn log_rate_limiter_caps_burst_and_reports_suppressed() {
        let t0 = Instant::now();
        let limiter = LogRateLimiter::new(20, t0);
        for _ in 0..20 {
            assert_eq!(limiter.check_at(t0), Some(0));
        }
        for _ in 0..30 {
            assert_eq!(limiter.check_at(t0), None);
        }
        assert_eq!(limiter.check_at(t0 + Duration::from_secs(1)), Some(30));
        assert_eq!(limiter.check_at(t0 + Duration::from_secs(1)), Some(0));
    }
}
