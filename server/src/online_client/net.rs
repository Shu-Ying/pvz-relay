use std::{
    ffi::{CStr, c_char},
    fmt::Write as _,
    io::ErrorKind,
    ptr,
    sync::{Arc, OnceLock},
    time::Duration,
};

use futures_util::{SinkExt, StreamExt};
use rustls::{ClientConfig, RootCertStore, pki_types::ServerName};
use serde::{Deserialize, Serialize};
use tokio::{
    io::{AsyncBufRead, AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::{TcpStream, lookup_host},
    runtime::{Builder, Runtime},
    sync::{Semaphore, oneshot},
    task::JoinHandle,
    time::{Instant, timeout},
};
use tokio_rustls::TlsConnector;
use tokio_tungstenite::{
    MaybeTlsStream, WebSocketStream, client_async_with_config,
    tungstenite::{
        Error as WsError, Message, Utf8Bytes, error::ProtocolError, protocol::WebSocketConfig,
    },
};
use url::{Host, Position, Url};

use super::settings::{normalize_address, private_ip};
use crate::stage::Difficulty;

pub(super) const VERSION: u32 = 25;
const MAX_ROOM_COUNT: usize = 256;
const MAX_LIST_MESSAGE: usize = 512 * 1024;
const MAX_GAME_MESSAGE: usize = 64 * 1024;
const MAX_HEALTH_HEADERS: usize = 16 * 1024;
const MAX_HEALTH_BODY: usize = 4096;
const MAX_HEALTH_WIRE: u64 = 48 * 1024;
const QUERY_TIMEOUT: Duration = Duration::from_secs(8);
const WRITE_TIMEOUT: Duration = Duration::from_secs(3);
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
        protocol_version: u32,
        server_password: Option<&'a str>,
    },
    List,
    Create {
        capacity: usize,
        difficulty: u8,
        name_hex: &'a str,
        room_password_hex: Option<&'a str>,
        identity: &'a str,
        avatar: u8,
        player_name_hex: &'a str,
    },
    Join {
        room_id: &'a str,
        #[serde(skip_serializing_if = "Option::is_none")]
        resume_token: Option<&'a str>,
        room_password_hex: Option<&'a str>,
        identity: &'a str,
        avatar: u8,
        player_name_hex: &'a str,
    },
    Resume {
        room_id: &'a str,
        resume_token: &'a str,
    },
    Command {
        line: &'a str,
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
    difficulty: u8,
    locked: bool,
    name_hex: String,
    host_name_hex: String,
    #[serde(default)]
    started: bool,
}

#[derive(Deserialize)]
struct Health {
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

pub(super) unsafe fn address_from_c(
    address: *const c_char,
    allow_insecure: bool,
) -> Result<Url, Code> {
    if address.is_null() {
        return Err(INVALID_SERVER);
    }
    let address = unsafe { CStr::from_ptr(address) }
        .to_str()
        .map_err(|_| INVALID_SERVER)?;
    normalize_address(address, allow_insecure)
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

fn tls_config() -> Arc<ClientConfig> {
    static CONFIG: OnceLock<Arc<ClientConfig>> = OnceLock::new();
    CONFIG
        .get_or_init(|| {
            let roots = RootCertStore::from_iter(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
            Arc::new(
                ClientConfig::builder()
                    .with_root_certificates(roots)
                    .with_no_client_auth(),
            )
        })
        .clone()
}

pub(super) async fn connect(address: &Url) -> Result<Socket, Code> {
    let host = address.host_str().ok_or(INVALID_SERVER)?;
    let host = host
        .strip_prefix('[')
        .and_then(|v| v.strip_suffix(']'))
        .unwrap_or(host);
    let port = address.port_or_known_default().ok_or(INVALID_SERVER)?;
    let tcp = TcpStream::connect((host, port))
        .await
        .map_err(|_| UNAVAILABLE)?;
    let _ = tcp.set_nodelay(true);
    if address.scheme() == "http" {
        return Ok(Socket::Plain(tcp));
    }
    let hostname = ServerName::try_from(host.to_owned()).map_err(|_| INVALID_SERVER)?;
    TlsConnector::from(tls_config())
        .connect(hostname, tcp)
        .await
        .map(Socket::Rustls)
        .map_err(|error| match error.kind() {
            ErrorKind::InvalidData => "TLS",
            _ => UNAVAILABLE,
        })
}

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
    address: &Url,
    path: &str,
    message_limit: usize,
) -> Result<ServerSocket, Code> {
    let stream = connect(address).await?;
    let mut endpoint = address.join(path).map_err(|_| INVALID_SERVER)?;
    let scheme = if address.scheme() == "https" {
        "wss"
    } else {
        "ws"
    };
    endpoint.set_scheme(scheme).map_err(|_| INVALID_SERVER)?;
    let config = WebSocketConfig::default()
        .read_buffer_size(4096)
        .write_buffer_size(0)
        .max_write_buffer_size(MAX_GAME_MESSAGE)
        .max_message_size(Some(message_limit))
        .max_frame_size(Some(message_limit));
    let (ws, _) = client_async_with_config(endpoint.as_str(), stream, Some(config))
        .await
        .map_err(websocket_error)?;
    Ok(ws)
}

pub(super) async fn open_game(
    address: &Url,
    password: Option<&str>,
    list: bool,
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
    let text = serde_json::to_string(&request).map_err(|_| "INVALID")?;
    send_message(ws, Message::Text(text.into())).await
}

pub(super) async fn send_message(ws: &mut ServerSocket, message: Message) -> Result<(), Code> {
    timeout(WRITE_TIMEOUT, ws.send(message))
        .await
        .map_err(|_| TIMEOUT)?
        .map_err(websocket_error)
}

pub(super) async fn read_frame(
    ws: &mut ServerSocket,
    frame: Option<Result<Message, WsError>>,
) -> Result<Option<Utf8Bytes>, Code> {
    match read_message(ws, frame).await? {
        Some(Message::Text(text)) => Ok(Some(text)),
        None => Ok(None),
        _ => Err(INVALID_RESPONSE),
    }
}

pub(super) async fn read_message(
    ws: &mut ServerSocket,
    frame: Option<Result<Message, WsError>>,
) -> Result<Option<Message>, Code> {
    match frame.ok_or(UNAVAILABLE)?.map_err(websocket_error)? {
        message @ (Message::Text(_) | Message::Binary(_)) => Ok(Some(message)),
        Message::Ping(_) => {
            timeout(WRITE_TIMEOUT, ws.flush())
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

async fn fetch_health(address: &Url) -> Result<String, Code> {
    let started = Instant::now();
    let endpoint = address.join("/health").map_err(|_| INVALID_SERVER)?;
    let mut socket = connect(address).await?;
    let authority = &endpoint[Position::BeforeHost..Position::AfterPort];
    let request = format!(
        "GET {} HTTP/1.1\r\nHost: {authority}\r\nAccept: application/json\r\nAccept-Encoding: identity\r\nConnection: close\r\n\r\n",
        endpoint.path()
    );
    socket
        .write_all(request.as_bytes())
        .await
        .map_err(|_| UNAVAILABLE)?;
    let health: Health =
        serde_json::from_slice(&read_health_body(socket).await?).map_err(|_| INVALID_RESPONSE)?;
    if health.status != "ok" {
        return Err(UNAVAILABLE);
    }
    Ok(format!(
        "OK {} {} {} {}\n",
        started.elapsed().as_millis(),
        health.protocol_version,
        u8::from(health.requires_password),
        u8::from(health.spectate_enabled)
    ))
}

async fn read_health_body(socket: Socket) -> Result<Vec<u8>, Code> {
    let mut response = BufReader::new(socket).take(MAX_HEALTH_WIRE);
    let mut head = Vec::new();
    loop {
        let start = head.len();
        response
            .read_until(b'\n', &mut head)
            .await
            .map_err(|_| UNAVAILABLE)?;
        if head.len() == start || head.len() > MAX_HEALTH_HEADERS {
            return Err(INVALID_RESPONSE);
        }
        if &head[start..] == b"\r\n" {
            break;
        }
    }
    let mut headers = [httparse::EMPTY_HEADER; 64];
    let mut parsed = httparse::Response::new(&mut headers);
    if !parsed.parse(&head).is_ok_and(|status| status.is_complete()) {
        return Err(INVALID_RESPONSE);
    }
    if parsed.code != Some(200) {
        return Err(UNAVAILABLE);
    }
    let mut length = None;
    let mut chunked = false;
    for header in parsed.headers {
        if header.name.eq_ignore_ascii_case("Content-Length") {
            if length.is_some() {
                return Err(INVALID_RESPONSE);
            }
            length = Some(
                std::str::from_utf8(header.value)
                    .ok()
                    .filter(|value| value.bytes().all(|byte| byte.is_ascii_digit()))
                    .and_then(|value| value.parse::<usize>().ok())
                    .filter(|&value| value <= MAX_HEALTH_BODY)
                    .ok_or(INVALID_RESPONSE)?,
            );
        }
        if header.name.eq_ignore_ascii_case("Transfer-Encoding") {
            if chunked || !header.value.eq_ignore_ascii_case(b"chunked") {
                return Err(INVALID_RESPONSE);
            }
            chunked = true;
        }
    }
    match (chunked, length) {
        (true, None) => read_chunks(&mut response).await,
        (true, Some(_)) => Err(INVALID_RESPONSE),
        (false, Some(length)) => {
            let mut body = vec![0; length];
            response
                .read_exact(&mut body)
                .await
                .map_err(|_| UNAVAILABLE)?;
            Ok(body)
        }
        (false, None) => {
            let mut body = Vec::new();
            response
                .take((MAX_HEALTH_BODY + 1) as u64)
                .read_to_end(&mut body)
                .await
                .map_err(|_| UNAVAILABLE)?;
            if body.len() > MAX_HEALTH_BODY {
                return Err(INVALID_RESPONSE);
            }
            Ok(body)
        }
    }
}

async fn read_chunks(response: &mut (impl AsyncBufRead + Unpin)) -> Result<Vec<u8>, Code> {
    let mut body = Vec::new();
    let mut line = Vec::new();
    loop {
        line.clear();
        response
            .read_until(b'\n', &mut line)
            .await
            .map_err(|_| UNAVAILABLE)?;
        let Ok(httparse::Status::Complete((_, size))) = httparse::parse_chunk_size(&line) else {
            return Err(INVALID_RESPONSE);
        };
        if size > (MAX_HEALTH_BODY - body.len()) as u64 {
            return Err(INVALID_RESPONSE);
        }
        if size == 0 {
            loop {
                line.clear();
                response
                    .read_until(b'\n', &mut line)
                    .await
                    .map_err(|_| UNAVAILABLE)?;
                if !line.ends_with(b"\r\n") {
                    return Err(INVALID_RESPONSE);
                }
                if line == b"\r\n" {
                    return Ok(body);
                }
            }
        }
        let start = body.len();
        body.resize(start + size as usize, 0);
        response
            .read_exact(&mut body[start..])
            .await
            .map_err(|_| UNAVAILABLE)?;
        let mut ending = [0; 2];
        response
            .read_exact(&mut ending)
            .await
            .map_err(|_| UNAVAILABLE)?;
        if ending != *b"\r\n" {
            return Err(INVALID_RESPONSE);
        }
    }
}

async fn fetch_list(address: &Url, password: Option<&str>) -> Result<String, Code> {
    let (mut ws, _) = open_game(address, password, true).await?;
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
            || !(2..=4).contains(&room.capacity)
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
            "{} {} {} {} {} {} {}{}",
            room.room_id,
            room.capacity,
            room.occupied,
            room.difficulty,
            u8::from(room.locked),
            room.name_hex,
            room.host_name_hex,
            if room.started { " 1" } else { "" }
        )
        .expect("string writer");
    }
    Ok(result)
}

pub struct Query {
    result: Option<oneshot::Receiver<String>>,
    ready: Option<String>,
    task: Option<JoinHandle<()>>,
}

enum QueryOperation {
    Health,
    Rooms,
    LocalNetwork,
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
    fn failure(code: Code) -> Self {
        Self {
            result: None,
            ready: Some(error_line(code)),
            task: None,
        }
    }

    fn start(address: Url, password: Option<String>, operation: QueryOperation) -> Result<Self, Code> {
        static QUERY_SLOTS: Semaphore = Semaphore::const_new(8);
        let (sender, result) = oneshot::channel();
        let task = runtime()?.spawn(async move {
            let query = async {
                let _permit = QUERY_SLOTS.acquire().await.map_err(|_| UNAVAILABLE)?;
                match operation {
                    QueryOperation::Health => fetch_health(&address).await,
                    QueryOperation::Rooms => fetch_list(&address, password.as_deref()).await,
                    QueryOperation::LocalNetwork => classify_local_network(&address).await,
                }
            };
            let reply = timeout(QUERY_TIMEOUT, query).await.unwrap_or(Err(TIMEOUT));
            let _ = sender.send(reply.unwrap_or_else(error_line));
        });
        Ok(Self {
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
    address: *const c_char,
    password: *const c_char,
    allow_insecure: bool,
    op: u8,
) -> *mut Query {
    let query = (|| {
        let operation = match op {
            0 => QueryOperation::Health,
            1 => QueryOperation::Rooms,
            2 => QueryOperation::LocalNetwork,
            _ => return Err("INVALID"),
        };
        // The caller supplies NUL-terminated strings for the duration of this call.
        let address = unsafe { address_from_c(address, allow_insecure) }?;
        let password = if op == 1 {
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
