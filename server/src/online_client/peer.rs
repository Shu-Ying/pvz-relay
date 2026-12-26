use std::{
    collections::VecDeque,
    ffi::c_char,
    future::pending,
    path::PathBuf, ptr, slice,
    sync::{Arc, Mutex},
    time::Duration,
};

use futures_util::StreamExt;
use tokio::{
    sync::{Notify, Semaphore, mpsc, oneshot},
    task::{JoinHandle, JoinSet},
    time::{Instant, sleep, sleep_until, timeout},
};


use crate::game_config::GameConfig;
use crate::room_service::{is_coin_settlement, is_live_coin_settlement};

use super::game_config::Cache;
use super::net::{
    Code, INVALID_RESPONSE, Reply, Request, ServerSocket, TIMEOUT, UNAVAILABLE, Endpoint, EndpointInput, endpoint_from_c,
    error_line, open_game, parse_reply, password_from_c, read_frame, receive, runtime, send,
    valid_token,
};
use super::spectate::{Spectate, TicketRequest, side_error};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(8);
const COMMAND_TIMEOUT: Duration = Duration::from_secs(5);
const CONFIG_RETRY_WINDOW: Duration = Duration::from_secs(8);
const CONFIG_RETRY_DELAY: Duration = Duration::from_millis(350);
const COMMAND_SPACING: Duration = Duration::from_millis(8);
const MAX_PENDING: usize = 64;
const MAX_COMMAND: usize = 1024;
const MAX_ADMISSION: usize = 2048 + 21 * crate::room_service::MAX_EXTENSIONS;
const COMMAND_CAPACITY: usize = 64 * 1024;
const REPLY_CAPACITY: usize = 512 * 1024;
const CREATE_UNCERTAIN: Code = "CREATE_UNCERTAIN";

#[derive(Default)]
struct Buffers {
    commands: VecDeque<u8>,
    replies: VecDeque<u8>,
    closed: bool,
    settling: bool,
    create_started: bool,
}

impl Buffers {
    fn command_capacity(&self) -> usize {
        if self.closed || self.settling {
            0
        } else {
            COMMAND_CAPACITY - self.commands.len()
        }
    }

    fn push_reply(&mut self, text: &str) -> Result<(), Code> {
        if text.len() > REPLY_CAPACITY - self.replies.len() {
            return Err(UNAVAILABLE);
        }
        self.replies.extend(text.bytes());
        Ok(())
    }
}

#[derive(Default)]
struct Connection {
    buffers: Mutex<Buffers>,
    command_available: Notify,
    spectate: Arc<Spectate>,
}

impl Connection {
    fn push_reply(&self, text: &str) -> Result<(), Code> {
        self.buffers.lock().unwrap().push_reply(text)
    }

    fn begin_settlement(&self, text: &str) -> Result<(), Code> {
        let mut buffers = self.buffers.lock().unwrap();
        buffers.push_reply(text)?;
        buffers.settling = true;
        buffers.commands.clear();
        Ok(())
    }

    fn finish(&self, error: Option<Code>) {
        self.spectate.stop();
        let mut buffers = self.buffers.lock().unwrap();
        if let Some(error) = error {
            let _ = buffers.push_reply(&error_line(error));
        }
        buffers.closed = true;
        buffers.commands.clear();
    }

    fn pop_command(&self, limit: usize) -> Result<Option<String>, Code> {
        let mut buffers = self.buffers.lock().unwrap();
        if buffers.commands.is_empty() {
            return Ok(None);
        }
        let Some(end) = buffers
            .commands
            .iter()
            .take(limit + 1)
            .position(|&byte| byte == b'\n')
        else {
            return Err("INVALID");
        };
        let mut line: Vec<u8> = buffers.commands.drain(..=end).collect();
        line.pop();
        let line = String::from_utf8(line).map_err(|_| "INVALID")?;
        if line.is_empty() || line.chars().any(char::is_control) {
            return Err("INVALID");
        }
        Ok(Some(line))
    }

    async fn next_command(&self, limit: usize) -> Result<String, Code> {
        loop {
            if let Some(line) = self.pop_command(limit)? {
                return Ok(line);
            }
            self.command_available.notified().await;
        }
    }
}

pub struct Peer {
    connection: Arc<Connection>,
    task: Option<JoinHandle<()>>,
}

pub(super) struct AdmissionOptions {
    pub uid: Option<String>,
    pub key: Option<String>,
    pub slot: Option<u8>,
    pub code: Option<String>,
    pub allow_spectate: bool,
    pub use_qq_avatar: bool,
    pub avatar_save_key: Option<String>,
}

impl Default for AdmissionOptions {
    fn default() -> Self {
        Self {
            uid: None,
            key: None,
            slot: None,
            code: None,
            allow_spectate: true,
            use_qq_avatar: false,
            avatar_save_key: None,
        }
    }
}
impl Peer {
    pub(super) fn open(
        address: Endpoint,
        password: Option<String>,
        cache_path: Option<PathBuf>,
        options: AdmissionOptions,
    ) -> Result<Self, Code> {
        let connection = Arc::new(Connection::default());
        let worker = Arc::clone(&connection);
        let task = runtime()?.spawn(async move {
            worker.finish(
                run_peer(&worker, &address, password.as_deref(), cache_path, options)
                    .await
                    .err(),
            );
        });
        Ok(Self {
            connection,
            task: Some(task),
        })
    }

    pub(super) fn failure(code: Code) -> Self {
        let connection = Arc::new(Connection::default());
        connection.finish(Some(code));
        Self {
            connection,
            task: None,
        }
    }

    pub(super) fn spectate(&self) -> &Spectate {
        &self.connection.spectate
    }
}

impl Drop for Peer {
    fn drop(&mut self) {
        if let Some(task) = &self.task {
            task.abort();
        }
    }
}

async fn run_peer(
    connection: &Connection,
    address: &Endpoint,
    password: Option<&str>,
    cache_path: Option<PathBuf>,
    options: AdmissionOptions,
) -> Result<(), Code> {
    static PEER_SLOTS: Semaphore = Semaphore::const_new(8);
    let _permit = PEER_SLOTS.try_acquire().map_err(|_| "BUSY")?;
    let (mut ws, join_resume_token) = timeout(
        CONNECT_TIMEOUT,
        open_game(address, password, false, options.uid.clone()),
    )
    .await
    .map_err(|_| TIMEOUT)??;
    let line = timeout(COMMAND_TIMEOUT, connection.next_command(MAX_ADMISSION))
        .await
        .map_err(|_| TIMEOUT)??;
    let cache = Arc::new(Cache::new(cache_path, address));
    let mut side_task = JoinSet::new();
    let refresh_cache = Arc::clone(&cache);
    let refresh_address = address.clone();
    side_task.spawn(async move { refresh_cache.refresh(&refresh_address).await });
    if !admit(
        connection,
        &mut ws,
        &line,
        join_resume_token,
        address,
        &cache,
        options,
    )
    .await?
    {
        return Ok(());
    }
    let (tickets, mut ticket_requests) = mpsc::channel(1);
    let spectate = Arc::clone(&connection.spectate);
    let side_address = address.clone();
    side_task.spawn(async move { spectate.run(&side_address, tickets).await });
    // Resume has no role field. Until the first snapshot treat it as watch-only.
    let watching = !line.starts_with("CREATE ") && !line.starts_with("JOIN ");
    match serve_commands(connection, &mut ws, &mut ticket_requests, address, watching).await {
        // The caller uses the resume token after a transport interruption.
        Err(UNAVAILABLE | TIMEOUT) => Ok(()),
        result => result,
    }
}

async fn admit(
    connection: &Connection,
    ws: &mut ServerSocket,
    line: &str,
    join_resume_token: bool,
    address: &Endpoint,
    cache: &Cache,
    options: AdmissionOptions,
) -> Result<bool, Code> {
    let (mut request, expected_room) = admission_request(line, join_resume_token)?;
    let cloud = options.key.is_some() || options.code.is_some();
    if cloud && !address.capabilities().cloud {
        return Err("CLOUD_SAVE_DISABLED");
    }
    match &mut request {
        Request::Create {
            client_uid,
            cloud_save_key,
            cloud_save_slot,
            resume_code,
            allow_spectate,
            use_qq_avatar,
            avatar_save_key,
            ..
        } => {
            *client_uid = options.uid;
            *cloud_save_key = options.key;
            *cloud_save_slot = options.slot;
            *resume_code = options.code;
            *allow_spectate = *allow_spectate && options.allow_spectate;
            (*use_qq_avatar, *avatar_save_key) =
                address.identity(false, options.use_qq_avatar, options.avatar_save_key);
        }
        Request::Join {
            client_uid,
            watch,
            use_qq_avatar,
            avatar_save_key,
            ..
        } if !cloud => {
            *client_uid = options.uid;
            (*use_qq_avatar, *avatar_save_key) =
                address.identity(*watch == Some(true), options.use_qq_avatar, options.avatar_save_key);
        }
        Request::Resume { client_uid, .. } if !cloud => {
            *client_uid = options.uid
        }
        _ => return Err("INVALID"),
    }
    let create = matches!(request, Request::Create { .. });
    let resuming = matches!(request, Request::Resume { .. });
    let expected_token = match &request {
        Request::Join { resume_token, .. } => *resume_token,
        Request::Resume { resume_token, .. } => Some(*resume_token),
        _ => None,
    };
    if create {
        let mut buffers = connection.buffers.lock().unwrap();
        if buffers.closed {
            return Ok(false);
        }
        buffers.create_started = true;
    }
    // After sending begins, an ambiguous result may mean the server created a room.
    let ambiguous = |code| if create { CREATE_UNCERTAIN } else { code };
    let reply = timeout(
        if cloud {
            Duration::from_secs(10)
        } else {
            COMMAND_TIMEOUT
        },
        async {
            send(ws, request).await?;
            receive(ws).await
        },
    )
    .await
    .map_err(|_| ambiguous(TIMEOUT))?
    .map_err(ambiguous)?;
    match reply {
        Reply::Joined {
            room_id,
            resume_token,
            config_hash,
        } if valid_token(&room_id)
            && valid_token(&resume_token)
            && expected_room.is_none_or(|expected| room_id == expected)
            && expected_token.is_none_or(|expected| resume_token == expected) =>
        {
            let config = if resuming {
                resumed_room_config(ws, cache, address, &room_id, &config_hash).await
            } else {
                cache.room(address, &room_id, &config_hash).await
            };
            let config = match config {
                Ok(config) => config,
                Err("SERVER_RETIRED") if resuming => return Err("SERVER_RETIRED"),
                Err(UNAVAILABLE | TIMEOUT | "CONNECTION_REFUSED") if resuming => return Err(UNAVAILABLE),
                Err(_) if resuming => return Err(INVALID_RESPONSE),
                Err(code) => {
                    // Admission already succeeded. Release the allocated seat on failure.
                    let _ = timeout(COMMAND_TIMEOUT, async {
                        send(
                            ws,
                            Request::Command {
                                line: "LEAVE",
                                use_qq_avatar: false,
                                avatar_save_key: None,
                            },
                        )
                        .await?;
                        receive(ws).await
                    })
                    .await;
                    return Err(if matches!(code, "SERVER_RETIRED" | "CONNECTION_REFUSED") {
                        code
                    } else {
                        INVALID_RESPONSE
                    });
                }
            };
            connection.push_reply(&format!("{}JOINED {room_id} {resume_token}\n", config.wire()))?;
            Ok(true)
        }
        Reply::Command { text } if expected_token.is_some() && is_coin_settlement(&text) => {
            settle_coins(connection, ws, &text).await?;
            Ok(false)
        }
        Reply::Error { code } => {
            connection.push_reply(&error_line(&code))?;
            Ok(false)
        }
        _ => Err(ambiguous(INVALID_RESPONSE)),
    }
}

async fn resumed_room_config(
    ws: &mut ServerSocket,
    cache: &Cache,
    address: &Endpoint,
    room_id: &str,
    hash: &str,
) -> Result<GameConfig, Code> {
    timeout(CONFIG_RETRY_WINDOW, async {
        loop {
            match cache.room(address, room_id, hash).await {
                Err(UNAVAILABLE | TIMEOUT | "CONNECTION_REFUSED") => {}
                result => return result,
            }
            sleep(CONFIG_RETRY_DELAY).await;
            // Renew the admitted seat before another HTTP attempt and consume the
            // reply here so it cannot interfere with the command queue.
            send(
                ws,
                Request::Command {
                    line: "PING",
                    use_qq_avatar: false,
                    avatar_save_key: None,
                },
            )
            .await?;
            match receive(ws).await? {
                Reply::Command { text } if text == "PONG\n" => {}
                Reply::Command { text } if text == "ERR SESSION\n" => return Err(UNAVAILABLE),
                _ => return Err(INVALID_RESPONSE),
            }
        }
    })
    .await
    .map_err(|_| TIMEOUT)?
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pvz_online_peer_cancel_and_check_create(peer: *const Peer) -> bool {
    let Some(peer) = (unsafe { peer.as_ref() }) else {
        return false;
    };
    let mut buffers = peer.connection.buffers.lock().unwrap();
    buffers.closed = true;
    buffers.create_started
}

fn admission_request(line: &str, join_resume_token: bool) -> Result<(Request<'_>, Option<&str>), Code> {
    let parts: Vec<_> = line.split_ascii_whitespace().collect();
    let (extensions, parts) = crate::room_service::split_extensions(&parts)?;
    match parts {
        [
            "CREATE",
            capacity,
            difficulty,
            name_hex,
            password,
            identity,
            avatar,
            player_name_hex,
            rest @ ..,
        ] if rest.is_empty()
            || matches!(rest, ["0" | "1"])
            || matches!(rest, ["0" | "1", "0" | "1"])
            || matches!(rest, ["0" | "1", "0" | "1", "0" | "1" | "2"]) => Ok((
            Request::Create {
                client_uid: None,
                cloud_save_key: None,
                cloud_save_slot: None,
                resume_code: None,
                extensions,
                capacity: capacity.parse().map_err(|_| "CAPACITY")?,
                difficulty: difficulty.parse().map_err(|_| "INVALID")?,
                allow_spectate: rest.first().is_none_or(|flag| *flag == "1"),
                game_mode: rest.get(1).map_or(0, |flag| u8::from(*flag == "1")),
                name_hex,
                room_password_hex: (*password != "-").then_some(*password),
                identity,
                avatar: avatar.parse().map_err(|_| "INVALID")?,
                player_name_hex,
                sunflower_trophy: rest.get(2).map_or(Ok(0), |v| v.parse().map_err(|_| "INVALID"))?,
                use_qq_avatar: false,
                avatar_save_key: None,
            },
            None,
        )),
        [
            mode @ ("JOIN" | "WATCH"),
            crate::room_service::ROOM_HANDSHAKE_VERSION,
            room_id,
            resume_token,
            identity,
            avatar,
            player_name_hex,
            password,
            sunflower_trophy,
        ] => {
            let sunflower_trophy = sunflower_trophy
                .parse::<u8>()
                .ok()
                .filter(|&v| v <= 2)
                .ok_or("INVALID")?;
            Ok((
                Request::Join {
                    client_uid: None,
                    extensions,
                    room_id,
                    watch: (*mode == "WATCH").then_some(true),
                    resume_token: (join_resume_token && *resume_token != "-").then_some(*resume_token),
                    room_password_hex: (*password != "-").then_some(*password),
                    identity,
                    avatar: avatar.parse().map_err(|_| "INVALID")?,
                    player_name_hex,
                    sunflower_trophy,
                    use_qq_avatar: false,
                    avatar_save_key: None,
                },
                Some(room_id),
            ))
        }
        ["RESUME", crate::room_service::ROOM_HANDSHAKE_VERSION, room_id, resume_token] => Ok((
            Request::Resume {
                client_uid: None,
                extensions,
                room_id,
                resume_token,
            },
            Some(room_id),
        )),
        _ => Err("INVALID"),
    }
}

enum PendingReply {
    RoomCommand(Instant),
    SpectateTicket(oneshot::Sender<Result<String, Code>>),
}

// Publish the whole terminal record and the drain flag under the same lock.
// The only allowed outgoing command now is a durable receipt from the game.
async fn settle_coins(connection: &Connection, ws: &mut ServerSocket, text: &str) -> Result<(), Code> {
    connection.begin_settlement(text)?;
    let _ = timeout(COMMAND_TIMEOUT, async {
        let line = connection.next_command(MAX_COMMAND).await?;
        send(ws, Request::Command { line: &line, use_qq_avatar: false, avatar_save_key: None }).await
    }).await;
    Ok(())
}

async fn serve_commands(
    connection: &Connection,
    ws: &mut ServerSocket,
    ticket_requests: &mut mpsc::Receiver<TicketRequest>,
    address: &Endpoint,
    mut watching: bool,
) -> Result<(), Code> {
    let mut replies = VecDeque::new();
    let mut next_send = Instant::now();
    let mut ticket_in_flight = false;
    let mut tickets_open = true;
    loop {
        // Ticket timeouts are handled by the side task. Keep their FIFO position
        // until a reply arrives so a late ticket cannot consume a room response.
        let deadline = replies.iter().find_map(|reply| match reply {
            PendingReply::RoomCommand(deadline) => Some(*deadline),
            PendingReply::SpectateTicket(_) => None,
        });
        tokio::select! {
            frame = ws.next() => {
                if let Some(Ok(msg)) = &frame && let Some(line) = super::net::status_line(msg) {
                    connection.push_reply(&line)?;
                    continue;
                }
                let Some(text) = read_frame(ws, frame).await? else { continue; };
                if let Ok(Reply::Command { text: cmd_text }) = parse_reply(&text)
                    && is_live_coin_settlement(&cmd_text)
                {
                    return settle_coins(connection, ws, &cmd_text).await;
                }
                if replies.is_empty() {
                    if let Ok(Reply::Error { code }) = parse_reply(&text) {
                        connection.push_reply(&error_line(&code))?;
                        return Ok(());
                    }
                    return Err(INVALID_RESPONSE);
                }
                match replies.pop_front().ok_or(INVALID_RESPONSE)? {
                    PendingReply::SpectateTicket(reply) => {
                        ticket_in_flight = false;
                        let result = match parse_reply(&text) {
                            Ok(Reply::SpectateTicket { ticket }) if valid_token(&ticket) => Ok(ticket),
                            Ok(Reply::Error { code }) => Err(side_error(&code)),
                            _ => Err(INVALID_RESPONSE),
                        };
                        let _ = reply.send(result);
                    }
                    PendingReply::RoomCommand(_) => {
                        let text = match parse_reply(&text)? {
                            Reply::Command { text } => legacy_room_reply(&text)?,
                            Reply::Error { code } => error_line(&code),
                            _ => return Err(INVALID_RESPONSE),
                        };
                        if text.lines().any(|line| line.starts_with("ROOM ")) {
                            watching = text.lines().any(|line| line.starts_with("WATCH_SELF "));
                        }
                        connection.push_reply(&text)?;
                        if text == "LEFT\n" || text == "CLOSED\n" {
                            return Ok(());
                        }
                    }
                }
            }
            command = paced_command(connection, next_send), if replies.len() < MAX_PENDING => {
                let line = command?;
                next_send = Instant::now() + COMMAND_SPACING;
                if let Some(rest) = line.strip_prefix("AVATAR_QQ ") {
                    let mut parts = rest.split_ascii_whitespace();
                    let avatar = parts.next().ok_or("INVALID")?;
                    let use_qq = parts.next().ok_or("INVALID")? == "1";
                    let key = parts
                        .next()
                        .filter(|k| *k != "-" && !k.is_empty())
                        .map(str::to_owned);
                    let cmd = format!("AVATAR {avatar}");
                    let (use_qq, key) = address.identity(watching, use_qq, key);
                    send(
                        ws,
                        Request::Command {
                            line: &cmd,
                            use_qq_avatar: use_qq,
                            avatar_save_key: key,
                        },
                    )
                    .await?;
                } else {
                    let line = hosted_command(&line);
                    send(
                        ws,
                        Request::Command {
                            line: &line,
                            use_qq_avatar: false,
                            avatar_save_key: None,
                        },
                    )
                    .await?;
                }
                replies.push_back(PendingReply::RoomCommand(Instant::now() + COMMAND_TIMEOUT));
            }
            ticket = paced_ticket(ticket_requests, next_send), if tickets_open && !ticket_in_flight && replies.len() < MAX_PENDING => {
                let Some(TicketRequest { match_id, reply }) = ticket else {
                    tickets_open = false;
                    continue;
                };
                if reply.is_closed() {
                    continue;
                }
                next_send = Instant::now() + COMMAND_SPACING;
                send(ws, Request::SpectateTicket { match_id }).await?;
                replies.push_back(PendingReply::SpectateTicket(reply));
                ticket_in_flight = true;
            }
            _ = response_deadline(deadline) => return Err(TIMEOUT),
        }
    }
}

async fn paced_command(connection: &Connection, next_send: Instant) -> Result<String, Code> {
    sleep_until(next_send).await;
    connection.next_command(MAX_COMMAND).await
}

async fn paced_ticket(
    tickets: &mut mpsc::Receiver<TicketRequest>,
    next_send: Instant,
) -> Option<TicketRequest> {
    sleep_until(next_send).await;
    tickets.recv().await
}

async fn response_deadline(deadline: Option<Instant>) {
    match deadline {
        Some(deadline) => sleep_until(deadline).await,
        None => pending().await,
    }
}

fn hosted_command(line: &str) -> std::borrow::Cow<'_, str> {
    if line.starts_with("CONFIG ") {
        let fields: Vec<_> = line.split_ascii_whitespace().collect();
        if let ["CONFIG", capacity, difficulty, _port, allow_spectate @ ("0" | "1"), name, password, game_mode @ ("0" | "1")] = fields.as_slice() {
            return format!("CONFIG {capacity} {difficulty} {allow_spectate} {name} {password} {game_mode}").into();
        }
        if let ["CONFIG", capacity, difficulty, _port, allow_spectate @ ("0" | "1"), name, password] = fields.as_slice() {
            return format!("CONFIG {capacity} {difficulty} {allow_spectate} {name} {password}").into();
        }
        if let ["CONFIG", capacity, difficulty, _port, name, password] = fields.as_slice() {
            return format!("CONFIG {capacity} {difficulty} {name} {password}").into();
        }
    }
    line.into()
}

fn legacy_room_reply(text: &str) -> Result<String, Code> {
    if !text.ends_with('\n') || text.chars().any(|c| c != '\n' && c.is_control()) {
        return Err(INVALID_RESPONSE);
    }
    let mut output = String::with_capacity(text.len());
    for line in text.split_inclusive('\n') {
        if line.starts_with("ROOM ") {
            let mut fields = line.splitn(6, ' ');
            let prefix = fields.by_ref().take(5).collect::<Vec<_>>().join(" ");
            let rest = fields.next().ok_or(INVALID_RESPONSE)?;
            output.push_str(&prefix);
            output.push_str(" 0 ");
            output.push_str(rest);
        } else {
            output.push_str(line);
        }
    }
    Ok(output)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pvz_online_peer_open(
    endpoint: *const EndpointInput,
    password: *const c_char,
    allow_insecure: bool,
    cache_path: *const c_char,
) -> *mut Peer {
    let peer = (|| {
        // The caller supplies NUL-terminated strings for the duration of this call.
        let address = unsafe { endpoint_from_c(endpoint, allow_insecure) }?;
        let password = unsafe { password_from_c(password) }?;
        let cache_path = (!cache_path.is_null())
            .then(|| unsafe { std::ffi::CStr::from_ptr(cache_path) })
            .and_then(|path| path.to_str().ok())
            .filter(|path| !path.is_empty())
            .map(PathBuf::from);
        Peer::open(address, password, cache_path, Default::default())
    })();
    Box::into_raw(Box::new(peer.unwrap_or_else(Peer::failure)))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pvz_online_peer_free(peer: *mut Peer) {
    if !peer.is_null() {
        drop(unsafe { Box::from_raw(peer) });
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pvz_online_peer_poll(peer: *mut Peer, out: *mut u8, len: usize) -> isize {
    let Some(peer) = (unsafe { peer.as_ref() }) else {
        return -1;
    };
    if out.is_null() || len == 0 {
        return -1;
    }
    let mut buffers = peer.connection.buffers.lock().unwrap();
    let count = len.min(buffers.replies.len());
    if count == 0 {
        return if buffers.closed { -1 } else { 0 };
    }
    let (head, tail) = buffers.replies.as_slices();
    let head_count = head.len().min(count);
    unsafe {
        ptr::copy_nonoverlapping(head.as_ptr(), out, head_count);
        ptr::copy_nonoverlapping(tail.as_ptr(), out.add(head_count), count - head_count);
    }
    buffers.replies.drain(..count);
    count as isize
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pvz_online_peer_send(
    peer: *mut Peer,
    data: *const u8,
    len: usize,
) -> bool {
    let Some(peer) = (unsafe { peer.as_ref() }) else {
        return false;
    };
    if len == 0 || len > COMMAND_CAPACITY || data.is_null() {
        return false;
    }
    let input = unsafe { slice::from_raw_parts(data, len) };
    if input.last() != Some(&b'\n') {
        return false;
    }
    {
        let mut buffers = peer.connection.buffers.lock().unwrap();
        if buffers.settling {
            if buffers.closed || !buffers.commands.is_empty()
                || !input.strip_prefix(b"COOP_COINS_SAVED ").is_some_and(|rest| {
                    rest.len() > 1 && rest[..rest.len() - 1].iter().all(u8::is_ascii_digit)
                })
            {
                return false;
            }
        } else if len > buffers.command_capacity() {
            return false;
        }
        buffers.commands.extend(input);
    }
    peer.connection.command_available.notify_one();
    true
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pvz_online_peer_drain_state(peer: *const Peer) -> u8 {
    let Some(peer) = (unsafe { peer.as_ref() }) else { return 0 };
    let buffers = peer.connection.buffers.lock().unwrap();
    if buffers.settling || (buffers.closed && !buffers.replies.is_empty()) {
        if buffers.replies.is_empty() { 1 } else { 2 }
    } else {
        0
    }
}

// Linked only by the Windows regression harness. Reuse the production queue,
// terminal transition, close path and FFI reader without opening a live server.
#[cfg(windows)]
#[unsafe(no_mangle)]
pub extern "C" fn pvz_online_peer_coin_replay(split: usize, scenario: u8) -> *mut Peer {
    let reason = match scenario {
        0 => "COOP_HOST_KICKED",
        1 => "FULL",
        2 => "STARTED",
        _ => return ptr::null_mut(),
    };
    let text = format!("COOP_COINS_CREDIT 4294967297 25\nCOOP_COINS_CREDIT 4294967298 40\nERR {reason}\n");
    if split != usize::MAX && split > text.len() {
        return ptr::null_mut();
    }
    let connection = Arc::new(Connection::default());
    let padding = if split == usize::MAX { 0 } else { 8192 - split };
    // Status frames are legal both before JOINED and during a match. Two
    // adjacent lengths place the terminal at every requested byte offset.
    let status = "PVZ 1 1 0 - 0\n";
    let longer = padding % status.len();
    let prefix = status.repeat(padding / status.len() - longer)
        + &"PVZ 10 1 0 - 0\n".repeat(longer);
    debug_assert_eq!(prefix.len(), padding);
    if connection.push_reply(&prefix).is_err() || connection.begin_settlement(&text).is_err() {
        return ptr::null_mut();
    }
    connection.finish(None);
    Box::into_raw(Box::new(Peer { connection, task: None }))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pvz_online_peer_capacity(peer: *mut Peer) -> usize {
    let Some(peer) = (unsafe { peer.as_ref() }) else {
        return 0;
    };
    peer.connection.buffers.lock().unwrap().command_capacity()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn live_coin_role_errors_keep_websocket_open() {
        use futures_util::SinkExt;
        use tokio::net::TcpListener;
        use tokio_tungstenite::{accept_async, tungstenite::Message};

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = Endpoint::manual(url::Url::parse(&format!("http://{}", listener.local_addr().unwrap())).unwrap());
        let mut peer = Peer { connection: Arc::new(Connection::default()), task: None };
        let connection = peer.connection.clone();
        let replies = [
            "COOP_COINS_CREDIT 4294967297 25\nERR COOP_ROLE\n",
            "COOP_COINS_CREDIT 4294967298 40\nERR WATCH_ROLE\n",
            "PONG\n", "LEFT\n",
        ];
        let server = async {
            let (socket, _) = listener.accept().await.unwrap();
            let mut game = accept_async(socket).await.unwrap();
            for text in replies {
                let _request = game.next().await.unwrap().unwrap().into_text().unwrap();
                let reply = serde_json::json!({"type":"command", "text":text});
                game.send(Message::Text(reply.to_string().into())).await.unwrap();
            }
        };
        let client = async {
            let mut game = super::super::net::open_websocket(&address, "/game", 4096).await.unwrap();
            let (_tx, mut rx) = mpsc::channel(1);
            serve_commands(&connection, &mut game, &mut rx, &address, true).await.unwrap();
        };
        let consumer = async {
            for (line, reply) in ["COOP_COINS_DRAIN\n", "COOP_COINS_DRAIN\n", "PING\n", "LEAVE\n"].into_iter().zip(replies) {
                assert!(unsafe { pvz_online_peer_send(&mut peer, line.as_ptr(), line.len()) });
                let mut data = vec![0; reply.len()];
                loop {
                    assert_eq!(unsafe { pvz_online_peer_drain_state(&peer) }, 0);
                    let n = unsafe { pvz_online_peer_poll(&mut peer, data.as_mut_ptr(), data.len()) };
                    if n != 0 {
                        assert_eq!(n, reply.len() as isize);
                        assert_eq!(data, reply.as_bytes());
                        break;
                    }
                    tokio::task::yield_now().await;
                }
            }
        };
        timeout(Duration::from_secs(8), async { tokio::join!(server, client, consumer) }).await.unwrap();
    }

    #[tokio::test]
    async fn coin_terminal_websocket_resume_and_live_ack() {
        use futures_util::SinkExt;
        use tokio::net::TcpListener;
        use tokio_tungstenite::{accept_async, tungstenite::Message};

        for (resume, reason) in [(false, "COOP_HOST_KICKED"), (true, "COOP_HOST_KICKED"), (true, "FULL"), (true, "STARTED")] {
            let text = format!("COOP_COINS_CREDIT 4294967297 25\nCOOP_COINS_CREDIT 4294967298 40\nERR {reason}\n");
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let address = Endpoint::manual(url::Url::parse(&format!("http://{}", listener.local_addr().unwrap())).unwrap());
            let mut peer = Peer { connection: Arc::new(Connection::default()), task: None };
            let connection = peer.connection.clone();
            let server = async {
                let (socket, _) = listener.accept().await.unwrap();
                let mut game = accept_async(socket).await.unwrap();
                if resume {
                    let req = game.next().await.unwrap().unwrap().into_text().unwrap();
                    assert_eq!(serde_json::from_str::<serde_json::Value>(&req).unwrap()["type"], "resume");
                }
                let reply = serde_json::json!({"type":"command", "text":text});
                game.send(Message::Text(reply.to_string().into())).await.unwrap();
                let msg = game.next().await.unwrap().unwrap().into_text().unwrap();
                assert_eq!(serde_json::from_str::<serde_json::Value>(&msg).unwrap(),
                    serde_json::json!({"type":"command", "line":"COOP_COINS_SAVED 4294967298"}));
            };
            let client = async {
                let mut game = super::super::net::open_websocket(&address, "/game", 4096).await.unwrap();
                if resume {
                    let cache = Cache::new(None, &address);
                    let hello = format!("RESUME {} room token", crate::room_service::ROOM_HANDSHAKE_VERSION);
                    assert!(!admit(&connection, &mut game, &hello, true, &address, &cache, Default::default()).await.unwrap());
                } else {
                    let (_tx, mut rx) = mpsc::channel(1);
                    serve_commands(&connection, &mut game, &mut rx, &address, true).await.unwrap();
                }
            };
            let consumer = async {
                while unsafe { pvz_online_peer_drain_state(&peer) } != 2 {
                    tokio::task::yield_now().await;
                }
                let mut data = vec![0; text.len()];
                let ack = b"COOP_COINS_SAVED 4294967298\n";
                unsafe {
                    assert!(!pvz_online_peer_send(&mut peer, b"PING\n".as_ptr(), 5));
                    assert_eq!(pvz_online_peer_poll(&mut peer, data.as_mut_ptr(), data.len()), text.len() as isize);
                    assert_eq!(data, text.as_bytes());
                    assert_eq!(pvz_online_peer_drain_state(&peer), 1);
                    assert!(pvz_online_peer_send(&mut peer, ack.as_ptr(), ack.len()));
                }
            };
            timeout(Duration::from_secs(8), async { tokio::join!(server, client, consumer) }).await.unwrap();
        }
    }

    #[tokio::test]
    async fn resumes_same_socket_after_temporary_config_errors() {
        use futures_util::SinkExt;
        use tokio::{
            io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
            net::TcpListener,
        };
        use tokio_tungstenite::{accept_async, tungstenite::Message};

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = Endpoint::manual(url::Url::parse(&format!("http://{}", listener.local_addr().unwrap())).unwrap());
        let config = GameConfig::empty();
        let cache = Cache::new(None, &address);
        let server = async {
            let (socket, _) = listener.accept().await.unwrap();
            let mut game = accept_async(socket).await.unwrap();
            let chunked = format!(
                "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nX-Config-Hash: {}\r\n\r\n2\r\n{{}}\r\n",
                config.hash(),
            );
            let responses = [
                ("HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\n\r\n".to_owned(), true),
                ("HTTP/1.1 502 Bad Gateway\r\nContent-Length: 0\r\n\r\n".to_owned(), true),
                (chunked.clone(), true),
                (format!("{chunked}0\r\n"), true),
                (format!("{chunked}0\r\n\r\n"), false),
            ];
            for (response, retry) in responses {
                let (socket, _) = listener.accept().await.unwrap();
                let mut http = BufReader::new(socket);
                let mut line = String::new();
                http.read_line(&mut line).await.unwrap();
                assert_eq!(line, "GET /config?room=room HTTP/1.1\r\n");
                loop {
                    line.clear();
                    assert!(http.read_line(&mut line).await.unwrap() > 0);
                    if line == "\r\n" {
                        break;
                    }
                }
                http.get_mut().write_all(response.as_bytes()).await.unwrap();
                http.get_mut().shutdown().await.unwrap();
                if retry {
                    let message = game.next().await.unwrap().unwrap().into_text().unwrap();
                    let request: serde_json::Value = serde_json::from_str(&message).unwrap();
                    assert_eq!(request, serde_json::json!({"type": "command", "line": "PING"}));
                    game.send(Message::Text(r#"{"type":"command","text":"PONG\n"}"#.into()))
                        .await
                        .unwrap();
                }
            }
        };
        let client = async {
            let mut game = super::super::net::open_websocket(&address, "/game", 4096).await.unwrap();
            resumed_room_config(&mut game, &cache, &address, "room", config.hash()).await
        };
        let ((), fetched) = timeout(Duration::from_secs(10), async { tokio::join!(server, client) })
            .await
            .unwrap();
        assert_eq!(fetched.unwrap().hash(), config.hash());
    }

    #[cfg(feature = "online-server")]
    #[test]
    fn admission_fingerprints_round_trip() {
        use crate::online_server::AdmissionRequest as Incoming;
        use crate::room_service::{MAX_EXTENSIONS, ROOM_HANDSHAKE_VERSION as V};
        for n in [0, 1, 2, 4, 6, MAX_EXTENSIONS] {
            let values: Vec<_> = (0..n).map(|i| u64::MAX - i as u64).collect();
            let csv = values.iter().map(u64::to_string).collect::<Vec<_>>().join(",");
            for command in [
                "CREATE 2 0 41 - id 0 41 1 0 2".to_string(),
                format!("JOIN {V} room token id 0 41 - 1"),
                format!("WATCH {V} room token id 0 41 - 2"),
                format!("RESUME {V} room token"),
            ] {
                let line = format!("{command} ext={csv}");
                let (request, _) = admission_request(&line, true).unwrap();
                let mut json = serde_json::to_value(request).unwrap();
                let decode = |json| match serde_json::from_value::<Incoming>(json).unwrap() {
                    Incoming::Create { extensions, .. } if command.starts_with("CREATE") => extensions,
                    Incoming::Join { extensions, watch, .. } if watch == command.starts_with("WATCH") => extensions,
                    Incoming::Resume { extensions, .. } if command.starts_with("RESUME") => extensions,
                    _ => panic!("unexpected admission"),
                };
                assert_eq!(decode(json.clone()), values);
                json.as_object_mut().unwrap().remove("extensions");
                assert!(decode(json.clone()).is_empty());
                json["extensions"] = serde_json::json!(vec![1; MAX_EXTENSIONS + 1]);
                assert!(serde_json::from_value::<Incoming>(json).is_err());
            }
        }
    }

    #[test]
    fn full_create_fields_fit_admission_queue() {
        let name = "41".repeat(192);
        let password = "70".repeat(128);
        let identity = "i".repeat(128);
        let line = format!("CREATE 4 2 {name} {password} {identity} 4 {name} ext=123,456\n");
        assert!(line.len() > MAX_COMMAND);

        let connection = Connection::default();
        connection
            .buffers
            .lock()
            .unwrap()
            .commands
            .extend(line.bytes());
        let command = connection.pop_command(MAX_ADMISSION).unwrap().unwrap();
        let (request, expected) = admission_request(&command, true).unwrap();
        let request = serde_json::to_value(request).unwrap();
        assert_eq!(expected, None);
        assert_eq!(
            request,
            serde_json::json!({
                "type": "create", "extensions": [123, 456], "capacity": 4, "difficulty": 2, "name_hex": name,
                "room_password_hex": password, "identity": identity, "avatar": 4,
                "player_name_hex": name, "sunflower_trophy": 0, "allow_spectate": true, "want_qq_avatar": false, "game_mode": 0
            })
        );
    }

    #[test]
    fn hosted_room_inserts_port_without_changing_other_lines() {
        let input = "MEMBER 1 21 1 1 0 41\nROOM W 0 2 1 1 1 1 0 0 4e id 70 R 3\nSTATE 0 0 R 0 -\n";
        let expected =
            "MEMBER 1 21 1 1 0 41\nROOM W 0 2 1 0 1 1 1 0 0 4e id 70 R 3\nSTATE 0 0 R 0 -\n";
        assert_eq!(legacy_room_reply(input).unwrap(), expected);
    }

    #[test]
    fn config_removes_only_legacy_port() {
        let hosted = "CONFIG 4 2 4e -";
        assert_eq!(hosted_command("CONFIG 4 2 27015 4e -"), hosted);
        assert_eq!(hosted_command(hosted), hosted);
    }
}
