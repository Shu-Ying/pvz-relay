use std::{
    ffi::{CStr, CString, c_char},
    fmt::Write as _,
    ptr,
    sync::{
        OnceLock,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use futures_util::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use tokio::{
    io::{AsyncWriteExt, BufReader},
    net::{TcpStream, lookup_host},
    runtime::{Builder, Runtime},
    sync::{Semaphore, oneshot},
    task::JoinHandle,
    time::{Instant, timeout},
};
use tokio_tungstenite::{
    MaybeTlsStream, WebSocketStream, client_async_with_config,
    tungstenite::{
        Error as WsError, Message, Utf8Bytes, error::ProtocolError, protocol::WebSocketConfig,
    },
};
use url::{Host, Position, Url};

use super::{
    settings::{metadata_host, normalize_address, private_ip},
    update::{read_body_limited, read_http_head},
};
use crate::stage::Difficulty;

pub(super) const VERSION: u32 = 50;

fn default_true() -> bool {
    true
}
const MAX_ROOM_COUNT: usize = 512;
const MAX_LIST_MESSAGE: usize = 1024 * 1024;
const MAX_GAME_MESSAGE: usize = 64 * 1024;
const MAX_HEALTH_BODY: usize = 4096;
const QUERY_TIMEOUT: Duration = Duration::from_secs(8);
pub(super) const GAME_WRITE_TIMEOUT: Duration = Duration::from_secs(6);
pub(super) const SPECTATE_WRITE_TIMEOUT: Duration = Duration::from_secs(3);
const MAX_SERVER_PASSWORD: usize = 128;

pub(super) const UNAVAILABLE: &str = "UNAVAILABLE";
pub(super) const TIMEOUT: &str = "TIMEOUT";
pub(super) const INVALID_RESPONSE: &str = "INVALID_RESPONSE";
const INVALID_SERVER: &str = "INVALID_SERVER";
pub(super) type Code = &'static str;
pub(super) type Socket = MaybeTlsStream<TcpStream>;
pub(super) type ServerSocket = WebSocketStream<Socket>;

#[derive(Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub(super) enum Request<'a> {
    Hello {
        #[serde(skip_serializing_if = "Option::is_none")]
        client_uid: Option<String>,
        protocol_version: u32,
        server_password: Option<&'a str>,
    },
    CloudSaveAuth {
        save_key: String,
    },
    List,
    Create {
        #[serde(skip_serializing_if = "Option::is_none")]
        client_uid: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        cloud_save_key: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        cloud_save_slot: Option<u8>,
        #[serde(skip_serializing_if = "Option::is_none")]
        resume_code: Option<String>,
        extensions: Vec<u64>,
        capacity: usize,
        difficulty: u8,
        allow_spectate: bool,
        game_mode: u8,
        name_hex: &'a str,
        room_password_hex: Option<&'a str>,
        identity: &'a str,
        avatar: u8,
        player_name_hex: &'a str,
        sunflower_trophy: u8,
        #[serde(rename = "want_qq_avatar")]
        use_qq_avatar: bool,
        #[serde(skip_serializing_if = "Option::is_none")]
        #[serde(rename = "save_key")]
        avatar_save_key: Option<String>,
    },
    Join {
        #[serde(skip_serializing_if = "Option::is_none")]
        client_uid: Option<String>,
        extensions: Vec<u64>,
        room_id: &'a str,
        #[serde(skip_serializing_if = "Option::is_none")]
        watch: Option<bool>,
        #[serde(skip_serializing_if = "Option::is_none")]
        resume_token: Option<&'a str>,
        room_password_hex: Option<&'a str>,
        identity: &'a str,
        avatar: u8,
        player_name_hex: &'a str,
        sunflower_trophy: u8,
        #[serde(rename = "want_qq_avatar")]
        use_qq_avatar: bool,
        #[serde(skip_serializing_if = "Option::is_none")]
        #[serde(rename = "save_key")]
        avatar_save_key: Option<String>,
    },
    Resume {
        #[serde(skip_serializing_if = "Option::is_none")]
        client_uid: Option<String>,
        extensions: Vec<u64>,
        room_id: &'a str,
        resume_token: &'a str,
    },
    Command {
        line: &'a str,
        #[serde(rename = "want_qq_avatar", skip_serializing_if = "std::ops::Not::not")]
        use_qq_avatar: bool,
        #[serde(skip_serializing_if = "Option::is_none")]
        #[serde(rename = "save_key")]
        avatar_save_key: Option<String>,
    },
    SpectateTicket {
        match_id: u64,
    },
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub(super) enum Reply {
    Hello {
        protocol_version: u32,
        #[serde(default)]
        join_resume_token: bool,
    },
    CloudSaveAuthResult {
        valid: bool,
        error: Option<String>,
        max_slots: u8,
        slots: Vec<serde_json::Value>,
    },
    Rooms {
        rooms: Vec<Listing>,
    },
    Joined {
        room_id: String,
        resume_token: String,
        config_hash: String,
    },
    Command {
        text: String,
    },
    SpectateTicket {
        ticket: String,
    },
    Error {
        code: String,
    },
}

#[derive(Deserialize)]
pub(super) struct Listing {
    room_id: String,
    capacity: usize,
    occupied: usize,
    #[serde(default)]
    resumed: bool,
    difficulty: u8,
    locked: bool,
    name_hex: String,
    host_name_hex: String,
    #[serde(default)]
    started: bool,
    #[serde(default = "default_true")]
    allow_spectate: bool,
    #[serde(default)]
    game_mode: u8,
}

#[derive(Deserialize)]
struct Health {
    #[serde(default)]
    speedrun_leaderboard_enabled: bool,
    #[serde(default)]
    cloud_save_enabled: bool,
    #[serde(default)]
    profile_sync_enabled: bool,
    #[serde(default)]
    qq_avatar_enabled: bool,
    status: String,
    protocol_version: u32,
    requires_password: bool,
    spectate_enabled: bool,
}

pub(super) fn runtime() -> Result<&'static Runtime, Code> {
    static RUNTIME: OnceLock<Option<Runtime>> = OnceLock::new();
    RUNTIME
        .get_or_init(|| {
            Builder::new_multi_thread()
                .worker_threads(2)
                .thread_name("pvz-online")
                .enable_all()
                .build()
                .ok()
        })
        .as_ref()
        .ok_or(UNAVAILABLE)
}

#[derive(Clone, PartialEq, Eq)]
pub(super) struct Endpoint {
    pub http: Url,
    // Stored as http(s) for the shared TCP/TLS connector.
    pub ws: Url,
    pub id: String,
    pub name: String,
    pub source: &'static str,
}

// Only op 4 can grant capabilities. Keep them in memory, scoped to the exact
// directory source, node and both origins. A manual node can serve images only.
#[derive(Clone, Copy, Default)]
pub(super) struct Capabilities {
    pub cloud: bool,
    pub profile: bool,
    pub avatar: bool,
    pub leaderboard: bool,
}

static PROBES: std::sync::Mutex<Vec<(Endpoint, Capabilities)>> = std::sync::Mutex::new(Vec::new());

impl Endpoint {
    pub(super) fn official(&self) -> bool {
        matches!(self.source, "remote_servers_json" | "cached_servers_json")
    }

    pub(super) fn remember(&self, capabilities: Capabilities) {
        let mut probes = PROBES.lock().unwrap();
        probes.retain(|(node, _)| node != self);
        if probes.len() >= 128 {
            probes.remove(0);
        }
        probes.push((self.clone(), capabilities));
    }

    pub(super) fn capabilities(&self) -> Capabilities {
        let caps = PROBES.lock().unwrap().iter()
            .find(|(node, _)| node == self).map(|(_, caps)| *caps).unwrap_or_default();
        if self.official() { caps } else { Capabilities { avatar: caps.avatar, ..Default::default() } }
    }

    pub(super) fn identity(&self, watching: bool, want: bool, key: Option<String>) -> (bool, Option<String>) {
        let caps = self.capabilities();
        let show = self.official() && caps.avatar && want && key.is_some();
        (show, key.filter(|_| show || (!watching && caps.leaderboard)))
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pvz_online_capabilities(input: *const EndpointInput, insecure: bool) -> u8 {
    let Ok(endpoint) = (unsafe { endpoint_from_c(input, insecure) }) else { return 0 };
    let caps = endpoint.capabilities();
    u8::from(caps.cloud) | (u8::from(caps.profile) << 1)
        | (u8::from(caps.avatar) << 2) | (u8::from(caps.leaderboard) << 3)
}

impl Endpoint {
    pub fn manual(http: Url) -> Self {
        Self {
            ws: http.clone(),
            http,
            id: "manual".into(),
            name: "manual".into(),
            source: "manual",
        }
    }
}

#[repr(C)]
pub struct EndpointInput {
    address: *const c_char,
    ws: *const c_char,
    id: *const c_char,
    name: *const c_char,
    source: u8,
}

#[cfg(test)]
impl EndpointInput {
    pub(crate) fn test_local(address: *const c_char) -> Self {
        Self { address, ws: ptr::null(), id: ptr::null(), name: ptr::null(), source: 0 }
    }

    pub(crate) fn test_official(address: *const c_char) -> Self {
        Self { address, ws: address, id: c"test".as_ptr(), name: c"test".as_ptr(), source: 1 }
    }
}

pub(super) unsafe fn text_from_c<'a>(value: *const c_char) -> Result<&'a str, Code> {
    if value.is_null() {
        return Err(INVALID_SERVER);
    }
    unsafe { CStr::from_ptr(value) }
        .to_str()
        .map_err(|_| INVALID_SERVER)
}

pub(super) unsafe fn endpoint_from_c(
    input: *const EndpointInput,
    allow_insecure: bool,
) -> Result<Endpoint, Code> {
    let input = unsafe { input.as_ref() }.ok_or(INVALID_SERVER)?;
    let http = normalize_address(unsafe { text_from_c(input.address) }?, allow_insecure)?;
    let mut endpoint = Endpoint::manual(http);
    if input.source != 0 {
        endpoint.source = match input.source {
            1 => "remote_servers_json",
            2 => "cached_servers_json",
            _ => return Err(INVALID_SERVER),
        };
        endpoint.ws = normalize_address(unsafe { text_from_c(input.ws) }?, allow_insecure)?;
        endpoint.id = unsafe { text_from_c(input.id) }?.to_owned();
        endpoint.name = unsafe { text_from_c(input.name) }?.to_owned();
    }
    if metadata_host(&endpoint.http) || metadata_host(&endpoint.ws) {
        return Err("SERVER_RETIRED");
    }
    Ok(endpoint)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pvz_online_log_selection(
    input: *const EndpointInput,
    allow_insecure: bool,
) {
    if let Ok(endpoint) = unsafe { endpoint_from_c(input, allow_insecure) } {
        log_target("SelectNode", &endpoint.http, Some(&endpoint), "");
        if let Ok(ws) = websocket_endpoint(&endpoint.ws, "/") {
            log_target("SelectNode", &ws, Some(&endpoint), "");
        }
    }
}

type CutoverLogger = extern "C" fn(*const c_char);
static CUTOVER_LOGGER: OnceLock<CutoverLogger> = OnceLock::new();

#[unsafe(no_mangle)]
pub extern "C" fn pvz_online_set_cutover_logger(logger: CutoverLogger) {
    let _ = CUTOVER_LOGGER.set(logger);
}

pub(super) fn log_target(event: &str, url: &Url, endpoint: Option<&Endpoint>, details: &str) {
    let (id, name, source) = endpoint
        .map_or(("official", "official", "remote_servers_json"), |node| {
            (node.id.as_str(), node.name.as_str(), node.source)
        });
    let authority = &url[Position::BeforeHost..Position::AfterPort];
    let digest = ring::digest::digest(&ring::digest::SHA256, authority.as_bytes());
    let host_hash = crate::game_config::hex(&digest.as_ref()[..6]);
    let debug = if std::env::var("PVZ_DEBUG_RELAY_URL").as_deref() == Ok("1") {
        format!(" url={url}")
    } else {
        String::new()
    };
    let message = format!(
        "[RelayCutover][{event}] node_id={id} name={name:?} source={source} protocol={} path={} host_hash={host_hash}{details}{debug}",
        url.scheme(),
        url.path()
    );
    if let Some(logger) = CUTOVER_LOGGER.get() {
        if let Ok(message) = CString::new(message) {
            logger(message.as_ptr());
        }
    } else {
        use std::io::Write;
        let _ = writeln!(std::io::stderr(), "{message}");
    }
}

static RETIRED: AtomicBool = AtomicBool::new(false);

pub(super) fn retired(address: &Endpoint, url: &Url, status: u16) -> bool {
    if status != 410 {
        return false;
    }
    let official = address.source != "manual";
    log_target(
        "Retired",
        url,
        Some(address),
        if official {
            " status=410 reason=entry_retired refresh=servers_json"
        } else {
            " status=410 reason=entry_retired"
        },
    );
    if official {
        RETIRED.store(true, Ordering::Relaxed);
    }
    true
}

#[unsafe(no_mangle)]
pub extern "C" fn pvz_online_take_retired() -> bool {
    RETIRED.swap(false, Ordering::Relaxed)
}

pub(super) fn websocket_endpoint(address: &Url, path: &str) -> Result<Url, Code> {
    let mut endpoint = address.join(path).map_err(|_| INVALID_SERVER)?;
    let scheme = if address.scheme() == "https" {
        "wss"
    } else {
        "ws"
    };
    endpoint.set_scheme(scheme).map_err(|_| INVALID_SERVER)?;
    Ok(endpoint)
}

pub(super) unsafe fn password_from_c(password: *const c_char) -> Result<Option<String>, Code> {
    if password.is_null() {
        return Ok(None);
    }
    let password = unsafe { CStr::from_ptr(password) }
        .to_str()
        .map_err(|_| "SERVER_PASSWORD")?;
    if password.len() > MAX_SERVER_PASSWORD || password.chars().any(char::is_control) {
        return Err("SERVER_PASSWORD");
    }
    Ok((!password.is_empty()).then(|| password.to_owned()))
}

pub(super) use crate::http_wire::connect;
fn websocket_error(error: WsError) -> Code {
    match error {
        WsError::Tls(_) => "TLS",
        WsError::Protocol(ProtocolError::ResetWithoutClosingHandshake) => UNAVAILABLE,
        WsError::Protocol(_) | WsError::Utf8(_) | WsError::Capacity(_) | WsError::AttackAttempt => {
            INVALID_RESPONSE
        }
        _ => UNAVAILABLE,
    }
}

pub(super) async fn open_websocket(
    address: &Endpoint,
    path: &str,
    message_limit: usize,
) -> Result<ServerSocket, Code> {
    let endpoint = websocket_endpoint(&address.ws, path)?;
    log_target("Connect", &endpoint, Some(address), "");
    let stream = connect(&address.ws).await?;
    let config = WebSocketConfig::default()
        .read_buffer_size(4096)
        .write_buffer_size(0)
        .max_write_buffer_size(MAX_GAME_MESSAGE)
        .max_message_size(Some(message_limit))
        .max_frame_size(Some(message_limit));
    use tokio_tungstenite::tungstenite::client::IntoClientRequest;
    let mut request = endpoint.as_str().into_client_request().map_err(websocket_error)?;
    if path == "/game" {
        request.headers_mut().insert("x-pvz-status", "1".parse().unwrap());
    }
    let (ws, _) = client_async_with_config(request, stream, Some(config))
        .await
        .map_err(|error| match &error {
            WsError::Http(response) if retired(address, &endpoint, response.status().as_u16()) => {
                "SERVER_RETIRED"
            }
            _ => websocket_error(error),
        })?;
    Ok(ws)
}

pub(super) async fn open_game(
    address: &Endpoint,
    password: Option<&str>,
    list: bool,
    client_uid: Option<String>,
) -> Result<(ServerSocket, bool), Code> {
    let message_limit = if list {
        MAX_LIST_MESSAGE
    } else {
        MAX_GAME_MESSAGE
    };
    let mut ws = open_websocket(address, "/game", message_limit).await?;
    send(
        &mut ws,
        Request::Hello {
            client_uid,
            protocol_version: VERSION,
            server_password: password,
        },
    )
    .await?;
    match receive(&mut ws).await? {
        Reply::Hello {
            protocol_version: VERSION,
            join_resume_token,
        } => Ok((ws, join_resume_token)),
        Reply::Hello { .. } => Err("VERSION"),
        Reply::Error { code } => Err(hello_error(&code)),
        _ => Err(INVALID_RESPONSE),
    }
}

fn hello_error(code: &str) -> Code {
    match code {
        "SERVER_PASSWORD" => "SERVER_PASSWORD",
        "VERSION" => "VERSION",
        "VERSION_OUTDATED" => "VERSION_OUTDATED",
        _ => INVALID_RESPONSE,
    }
}

pub(super) async fn send(ws: &mut ServerSocket, request: impl Serialize) -> Result<(), Code> {
    send_with_timeout(ws, request, GAME_WRITE_TIMEOUT).await
}

pub(super) async fn send_with_timeout(
    ws: &mut ServerSocket,
    request: impl Serialize,
    write_timeout: Duration,
) -> Result<(), Code> {
    let text = serde_json::to_string(&request).map_err(|_| "INVALID")?;
    send_message_with_timeout(ws, Message::Text(text.into()), write_timeout).await
}

pub(super) async fn send_message(ws: &mut ServerSocket, message: Message) -> Result<(), Code> {
    send_message_with_timeout(ws, message, GAME_WRITE_TIMEOUT).await
}

pub(super) async fn send_message_with_timeout(
    ws: &mut ServerSocket,
    message: Message,
    write_timeout: Duration,
) -> Result<(), Code> {
    timeout(write_timeout, ws.send(message))
        .await
        .map_err(|_| TIMEOUT)?
        .map_err(websocket_error)
}

pub(super) async fn read_frame(
    ws: &mut ServerSocket,
    frame: Option<Result<Message, WsError>>,
) -> Result<Option<Utf8Bytes>, Code> {
    read_frame_with_timeout(ws, frame, GAME_WRITE_TIMEOUT).await
}

pub(super) async fn read_frame_with_timeout(
    ws: &mut ServerSocket,
    frame: Option<Result<Message, WsError>>,
    write_timeout: Duration,
) -> Result<Option<Utf8Bytes>, Code> {
    match read_message_with_timeout(ws, frame, write_timeout).await? {
        Some(Message::Text(text)) => Ok(Some(text)),
        None => Ok(None),
        _ => Err(INVALID_RESPONSE),
    }
}

pub(super) async fn read_message_with_timeout(
    ws: &mut ServerSocket,
    frame: Option<Result<Message, WsError>>,
    write_timeout: Duration,
) -> Result<Option<Message>, Code> {
    match frame.ok_or(UNAVAILABLE)?.map_err(websocket_error)? {
        message @ (Message::Text(_) | Message::Binary(_)) => Ok(Some(message)),
        Message::Ping(_) => {
            timeout(write_timeout, ws.flush())
                .await
                .map_err(|_| TIMEOUT)?
                .map_err(websocket_error)?;
            Ok(None)
        }
        Message::Pong(_) => Ok(None),
        Message::Close(_) => Err(UNAVAILABLE),
        _ => Err(INVALID_RESPONSE),
    }
}

pub(super) fn parse_reply(text: &str) -> Result<Reply, Code> {
    serde_json::from_str(text).map_err(|_| INVALID_RESPONSE)
}

pub(super) async fn receive(ws: &mut ServerSocket) -> Result<Reply, Code> {
    loop {
        let frame = ws.next().await;
        if let Some(text) = read_frame(ws, frame).await? {
            return parse_reply(&text);
        }
    }
}

pub(super) fn error_line(code: &str) -> String {
    let valid = !code.is_empty()
        && code.len() <= 48
        && code
            .bytes()
            .all(|byte| byte.is_ascii_uppercase() || byte.is_ascii_digit() || byte == b'_');
    format!("ERR {}\n", if valid { code } else { INVALID_RESPONSE })
}

pub(super) fn valid_token(token: &str) -> bool {
    !token.is_empty()
        && token.len() <= 128
        && token
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-')
}

pub(super) async fn get_json(endpoint: &Url) -> Result<BufReader<Socket>, Code> {
    get_resource(endpoint, "application/json").await
}

pub(super) async fn get_resource(endpoint: &Url, accept: &str) -> Result<BufReader<Socket>, Code> {
    let mut socket = timeout(Duration::from_secs(3), connect(endpoint))
        .await
        .map_err(|_| TIMEOUT)??;
    let authority = &endpoint[Position::BeforeHost..Position::AfterPort];
    let request = format!(
        "GET {} HTTP/1.1\r\nHost: {authority}\r\nAccept: {accept}\r\nAccept-Encoding: identity\r\nConnection: close\r\n\r\n",
        &endpoint[Position::BeforePath..Position::AfterQuery]
    );
    socket
        .write_all(request.as_bytes())
        .await
        .map_err(|_| UNAVAILABLE)?;
    Ok(BufReader::new(socket))
}

pub(super) async fn fetch_health(address: &Endpoint, include_cloud: bool) -> Result<String, Code> {
    let mut capabilities = Capabilities::default();
    let started = Instant::now();
    let endpoint = address.http.join("/health").map_err(|_| INVALID_SERVER)?;
    let mut status = 0;
    let result = timeout(Duration::from_secs(3), async {
        let mut reader = get_json(&endpoint).await?;
        let head = read_http_head(&mut reader).await?;
        status = head.status;
        if retired(address, &endpoint, status) {
            return Err("SERVER_RETIRED");
        }
        if status != 200 {
            return Ok(error_line(&format!("HTTP_{status}")));
        }
        let body =
            read_body_limited(&mut reader, head.length, head.chunked, MAX_HEALTH_BODY).await?;
        let health: Health = serde_json::from_slice(&body).map_err(|_| INVALID_RESPONSE)?;
        if health.status != "ok" {
            return Err(UNAVAILABLE);
        }
        if health.protocol_version == VERSION {
            capabilities = Capabilities {
                cloud: health.cloud_save_enabled,
                profile: health.profile_sync_enabled,
                avatar: health.qq_avatar_enabled,
                leaderboard: health.speedrun_leaderboard_enabled,
            };
        }
        Ok(format!(
            "OK {} {} {} {}{}\n",
            started.elapsed().as_millis(),
            health.protocol_version,
            u8::from(health.requires_password),
            u8::from(health.spectate_enabled),
            if include_cloud {
                format!(
                    " {} {} {} {}",
                    u8::from(health.cloud_save_enabled),
                    u8::from(health.profile_sync_enabled),
                    u8::from(health.qq_avatar_enabled),
                    u8::from(health.speedrun_leaderboard_enabled),
                )
            } else {
                String::new()
            }
        ))
    })
    .await
    .unwrap_or(Err(TIMEOUT));
    if include_cloud {
        address.remember(capabilities);
    }
    let reason = match &result {
        Err(code) => *code,
        Ok(reply) if reply.starts_with("ERR ") => "HTTP_STATUS",
        Ok(_) => "OK",
    };
    log_target(
        "HealthCheck",
        &endpoint,
        Some(address),
        &format!(
            " status={status} rtt_ms={} reason={reason}",
            started.elapsed().as_millis()
        ),
    );
    result
}

async fn fetch_list(address: &Endpoint, password: Option<&str>) -> Result<String, Code> {
    let (mut ws, _) = open_game(address, password, true, None).await?;
    send(&mut ws, Request::List).await?;
    match receive(&mut ws).await? {
        Reply::Rooms { rooms } => format_rooms(&rooms),
        Reply::Error { code } => Ok(error_line(&code)),
        _ => Err(INVALID_RESPONSE),
    }
}

fn hex_name(text: &str) -> bool {
    text == "-"
        || (!text.is_empty()
            && text.len() <= 384
            && text.len().is_multiple_of(2)
            && text.bytes().all(|byte| byte.is_ascii_hexdigit()))
}

fn format_rooms(rooms: &[Listing]) -> Result<String, Code> {
    if rooms.len() > MAX_ROOM_COUNT {
        return Err(INVALID_RESPONSE);
    }
    let mut result = String::from("OK\n");
    for room in rooms {
        if !valid_token(&room.room_id)
            || !(1..=4).contains(&room.capacity)
            || room.occupied == 0
            || room.occupied > room.capacity
            || Difficulty::from_u8(room.difficulty).is_none()
            || !hex_name(&room.name_hex)
            || !hex_name(&room.host_name_hex)
        {
            return Err(INVALID_RESPONSE);
        }
        writeln!(
            result,
            "{} {} {} {} {} {} {} {} {} {}{}",
            room.room_id,
            room.capacity,
            room.occupied,
            room.difficulty,
            u8::from(room.locked),
            room.name_hex,
            room.host_name_hex,
            u8::from(room.started),
            u8::from(room.allow_spectate),
            room.game_mode,
            if room.resumed { " RESUMED" } else { "" },
        )
        .expect("string writer");
    }
    Ok(result)
}

pub(super) fn status_line(frame: &Message) -> Option<String> {
    let Message::Pong(data) = frame else { return None };
    let text = std::str::from_utf8(data).ok()?;
    if !text.starts_with("PVZ ") || !text.bytes().all(|b| b.is_ascii_alphanumeric() || b" .-".contains(&b)) {
        return None;
    }
    Some(format!("{text}\n"))
}

async fn lobby(
    address: Endpoint,
    password: Option<String>,
    tx: tokio::sync::mpsc::Sender<String>,
) -> Result<(), Code> {
    let (mut ws, _) = timeout(
        QUERY_TIMEOUT,
        open_game(&address, password.as_deref(), false, None),
    )
    .await
    .map_err(|_| TIMEOUT)??;
    let mut ping = tokio::time::interval(Duration::from_secs(25));
    let mut deadline = tokio::time::Instant::now() + Duration::from_secs(15);
    loop {
        tokio::select! {
            _ = ping.tick() => send_message(&mut ws, Message::Ping(Default::default())).await?,
            _ = tokio::time::sleep_until(deadline) => return Err(TIMEOUT),
            frame = ws.next() => {
                let msg = frame.ok_or(UNAVAILABLE)?.map_err(websocket_error)?;
                if let Some(line) = status_line(&msg) {
                    deadline = tokio::time::Instant::now() + Duration::from_secs(15);
                    let _ = tx.try_send(line);
                } else if read_frame(&mut ws, Some(Ok(msg))).await?.is_some() {
                    return Err(INVALID_RESPONSE);
                }
            }
        }
    }
}

pub struct Query {
    stream: Option<tokio::sync::mpsc::Receiver<String>>,
    result: Option<oneshot::Receiver<String>>,
    ready: Option<String>,
    task: Option<JoinHandle<()>>,
}

enum QueryOperation {
    Health(bool),
    Rooms,
    LocalNetwork,
    Status,
}

async fn classify_local_network(address: &Url) -> Result<String, Code> {
    let local = match address.host().ok_or(INVALID_SERVER)? {
        Host::Ipv4(ip) => private_ip(ip.into()),
        Host::Ipv6(ip) => private_ip(ip.into()),
        // Android requires the permission even to resolve .local via mDNS.
        Host::Domain(host) if host.trim_end_matches('.').ends_with(".local") => true,
        Host::Domain(host) => {
            let port = address.port_or_known_default().ok_or(INVALID_SERVER)?;
            lookup_host((host, port))
                .await
                .map_err(|_| UNAVAILABLE)?
                .any(|destination| private_ip(destination.ip()))
        }
    };
    Ok(if local { "LOCAL\n" } else { "PUBLIC\n" }.to_owned())
}

impl Query {
    pub(super) fn failure(code: Code) -> Self {
        Self {
            stream: None,
            result: None,
            ready: Some(error_line(code)),
            task: None,
        }
    }

    fn start(
        address: Endpoint,
        password: Option<String>,
        operation: QueryOperation,
    ) -> Result<Self, Code> {
        if matches!(operation, QueryOperation::Status) {
            let (tx, rx) = tokio::sync::mpsc::channel(1);
            let task = runtime()?.spawn(async move { let _ = lobby(address, password, tx).await; });
            return Ok(Self {stream: Some(rx), result: None, ready: None, task: Some(task)});
        }
        static QUERY_SLOTS: Semaphore = Semaphore::const_new(8);
        Self::spawn(async move {
            let query = async {
                let _permit = QUERY_SLOTS.acquire().await.map_err(|_| UNAVAILABLE)?;
                match operation {
                    QueryOperation::Status => unreachable!(),
                    QueryOperation::Health(include_cloud) => {
                        fetch_health(&address, include_cloud).await
                    }
                    QueryOperation::Rooms => fetch_list(&address, password.as_deref()).await,
                    QueryOperation::LocalNetwork => {
                        let status = classify_local_network(&address.http).await?;
                        if status == "PUBLIC\n" && address.ws.origin() != address.http.origin() {
                            classify_local_network(&address.ws).await
                        } else {
                            Ok(status)
                        }
                    }
                }
            };
            timeout(QUERY_TIMEOUT, query).await.unwrap_or(Err(TIMEOUT))
        })
    }

    pub(super) fn spawn(
        query: impl Future<Output = Result<String, Code>> + Send + 'static,
    ) -> Result<Self, Code> {
        let (sender, result) = oneshot::channel();
        let task = runtime()?.spawn(async move {
            let _ = sender.send(query.await.unwrap_or_else(error_line));
        });
        Ok(Self {
            stream: None,
            result: Some(result),
            ready: None,
            task: Some(task),
        })
    }
}

impl Drop for Query {
    fn drop(&mut self) {
        if let Some(task) = &self.task {
            task.abort();
        }
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pvz_online_query_open(
    endpoint: *const EndpointInput,
    password: *const c_char,
    allow_insecure: bool,
    op: u8,
) -> *mut Query {
    let query = (|| {
        let operation = match op {
            0 => QueryOperation::Health(false),
            4 => QueryOperation::Health(true),
            1 => QueryOperation::Rooms,
            2 => QueryOperation::LocalNetwork,
            3 => QueryOperation::Status,
            _ => return Err("INVALID"),
        };
        // The caller supplies NUL-terminated strings for the duration of this call.
        let address = unsafe { endpoint_from_c(endpoint, allow_insecure) }?;
        let password = if op == 1 || op == 3 {
            unsafe { password_from_c(password) }?
        } else {
            None
        };
        Query::start(address, password, operation)
    })();
    Box::into_raw(Box::new(query.unwrap_or_else(Query::failure)))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pvz_online_query_free(query: *mut Query) {
    if !query.is_null() {
        drop(unsafe { Box::from_raw(query) });
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pvz_online_query_poll(
    query: *mut Query,
    out: *mut u8,
    len: usize,
) -> isize {
    let Some(query) = (unsafe { query.as_mut() }) else {
        return -1;
    };
    if let Some(rx) = &mut query.stream {
        match rx.try_recv() {
            Ok(text) => query.ready = Some(text),
            Err(tokio::sync::mpsc::error::TryRecvError::Empty) => return 0,
            Err(_) => return -1,
        }
    }
    if let Some(receiver) = &mut query.result {
        match receiver.try_recv() {
            Ok(text) => query.ready = Some(text),
            Err(oneshot::error::TryRecvError::Empty) => return 0,
            Err(oneshot::error::TryRecvError::Closed) => {
                query.ready = Some(error_line(UNAVAILABLE))
            }
        }
        query.result = None;
    }
    let Some(text) = &query.ready else {
        return -1;
    };
    if out.is_null() || text.len() > len {
        return -2;
    }
    unsafe { ptr::copy_nonoverlapping(text.as_ptr(), out, text.len()) };
    let written = text.len() as isize;
    query.ready = None;
    written
}

#[unsafe(no_mangle)]
pub extern "C" fn pvz_online_protocol_version() -> u32 {
    VERSION
}

const ANNOUNCE_TOTAL_TIMEOUT: Duration = Duration::from_secs(5);
const MAX_ANNOUNCE_BODY: usize = 16 * 1024;

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pvz_online_announce_fetch_open(url: *const c_char) -> *mut Query {
    let q = (|| {
        let raw = unsafe { text_from_c(url) }?;
        let parsed = Url::parse(raw.trim()).map_err(|_| INVALID_SERVER)?;
        let scheme_ok = parsed.scheme() == "https"
            || (parsed.scheme() == "http"
                && matches!(parsed.host_str(), Some("127.0.0.1" | "localhost" | "[::1]")));
        if !scheme_ok || parsed.host().is_none() || !parsed.username().is_empty() || parsed.password().is_some() {
            return Err(INVALID_SERVER);
        }
        Query::spawn(async move {
            let exchange = async {
                let mut reader = get_json(&parsed).await?;
                let head = read_http_head(&mut reader).await?;
                if head.status != 200 {
                    return Ok(error_line(&format!("HTTP_{}", head.status)));
                }
                let body =
                    read_body_limited(&mut reader, head.length, head.chunked, MAX_ANNOUNCE_BODY)
                        .await?;
                let text = String::from_utf8(body).map_err(|_| INVALID_RESPONSE)?;
                Ok(format!("OK\n{text}"))
            };
            timeout(ANNOUNCE_TOTAL_TIMEOUT, exchange)
                .await
                .unwrap_or(Err(TIMEOUT))
        })
    })();
    Box::into_raw(Box::new(q.unwrap_or_else(Query::failure)))
}
