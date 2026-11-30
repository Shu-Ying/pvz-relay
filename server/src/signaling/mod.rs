mod config;
mod ice;
mod protocol;
mod state;
#[cfg(test)]
mod tests;

use std::fmt;
use std::io::{self, Cursor, Write as _};
use std::net::IpAddr;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use futures_util::{SinkExt, StreamExt};
use pvz_relay::relay_diagnostics::{diagnostic_tag, unix_millis};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{Semaphore, mpsc};
use tokio::time::{interval, sleep, timeout};
use tokio_tungstenite::tungstenite::{
    Message,
    handshake::server::{ErrorResponse, Request, Response},
    http::StatusCode,
    protocol::WebSocketConfig,
};
use tokio_tungstenite::{WebSocketStream, accept_hdr_async_with_config};

use config::Settings;
use protocol::{Command, Path, ServerMessage};
use state::{Broker, Peer, Session, Window};

const SIGNAL_PATH: &str = "/signal";
const MAX_CONNECTIONS: usize = 256;
const MAX_HEADER_BYTES: u64 = 8192;
const MAX_MESSAGE_BYTES: usize = 64 * 1024;
const OUTGOING_CAPACITY: usize = 32;
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(5);
const HELLO_TIMEOUT: Duration = Duration::from_secs(8);
const IDLE_TIMEOUT: Duration = Duration::from_secs(90);
const WRITE_TIMEOUT: Duration = Duration::from_secs(5);
const RATE_PERIOD: Duration = Duration::from_secs(10);
const MAX_FRAMES_PER_PERIOD: u16 = 128;

type SharedBroker = Arc<Mutex<Broker>>;

pub async fn run() -> io::Result<()> {
    let Settings {
        bind,
        trusted_proxy,
        ice,
    } = Settings::load()?;
    let turn_configured = ice.issues_turn(&[Path::Relay]);
    let broker = Arc::new(Mutex::new(Broker::new(ice)));
    let listener = TcpListener::bind(bind).await?;
    eprintln!(
        "PVZ signaling listening on {}{SIGNAL_PATH}",
        listener.local_addr()?
    );
    log_diagnostic(format_args!("startup turn_configured={turn_configured}"));

    let expiring_state = Arc::clone(&broker);
    tokio::spawn(async move {
        let mut sweep = interval(Duration::from_secs(1));
        loop {
            sweep.tick().await;
            expiring_state
                .lock()
                .expect("broker lock poisoned")
                .sweep(Instant::now());
        }
    });

    let slots = Arc::new(Semaphore::new(MAX_CONNECTIONS));
    let mut next_id = 0_u64;
    loop {
        let (socket, address) = listener.accept().await?;
        let Ok(slot) = Arc::clone(&slots).try_acquire_owned() else {
            continue;
        };
        let broker = Arc::clone(&broker);
        next_id = next_id.wrapping_add(1);
        let id = next_id;
        tokio::spawn(async move {
            let _slot = slot;
            let ip = address.ip().to_canonical();
            let _ = socket.set_nodelay(true);
            if let Ok(Ok(Some((socket, client_ip)))) =
                timeout(HANDSHAKE_TIMEOUT, accept(socket, ip, trusted_proxy)).await
            {
                serve_socket(socket, client_ip, id, broker).await;
            }
        });
    }
}

async fn accept(
    socket: TcpStream,
    ip: IpAddr,
    trusted_proxy: Option<IpAddr>,
) -> io::Result<Option<(WebSocketStream<impl AsyncRead + AsyncWrite + Unpin>, IpAddr)>> {
    let (reader, writer) = socket.into_split();
    let mut reader = BufReader::new(reader);
    let mut first_line = Vec::new();
    (&mut reader)
        .take(MAX_HEADER_BYTES)
        .read_until(b'\n', &mut first_line)
        .await?;
    if !first_line.ends_with(b"\r\n") {
        return Ok(None);
    }

    match first_line.as_slice() {
        b"GET /healthz HTTP/1.1\r\n" | b"GET /healthz HTTP/1.0\r\n" => {
            health_check(reader, writer, true).await?;
            return Ok(None);
        }
        b"HEAD /healthz HTTP/1.1\r\n" | b"HEAD /healthz HTTP/1.0\r\n" => {
            health_check(reader, writer, false).await?;
            return Ok(None);
        }
        _ => (),
    }

    // Replay the request line so the WebSocket library validates the full upgrade request.
    let io = tokio::io::join(Cursor::new(first_line).chain(reader), writer);
    let mut client_ip = ip;
    let callback = |request: &Request, response: Response| {
        if request.uri().path() != SIGNAL_PATH || request.uri().query().is_some() {
            return Err(reject_upgrade(StatusCode::NOT_FOUND));
        }
        if trusted_proxy == Some(ip) {
            let mut headers = request.headers().get_all("x-real-ip").iter();
            let forwarded = headers
                .next()
                .and_then(|value| value.to_str().ok())
                .and_then(|value| value.parse::<IpAddr>().ok());
            client_ip = match (forwarded, headers.next()) {
                (Some(forwarded), None) => forwarded.to_canonical(),
                _ => return Err(reject_upgrade(StatusCode::BAD_REQUEST)),
            };
        }
        Ok(response)
    };
    let config = WebSocketConfig::default()
        .read_buffer_size(4096)
        .write_buffer_size(0)
        .max_write_buffer_size(MAX_MESSAGE_BYTES * 4)
        .max_message_size(Some(MAX_MESSAGE_BYTES))
        .max_frame_size(Some(MAX_MESSAGE_BYTES));
    let socket = accept_hdr_async_with_config(io, callback, Some(config))
        .await
        .map_err(io::Error::other)?;
    Ok(Some((socket, client_ip)))
}

fn reject_upgrade(status: StatusCode) -> ErrorResponse {
    let mut response = ErrorResponse::new(None);
    *response.status_mut() = status;
    response
}

async fn health_check(
    reader: impl AsyncRead + Unpin,
    mut writer: impl AsyncWrite + Unpin,
    include_body: bool,
) -> io::Result<()> {
    let mut headers = BufReader::new(reader.take(MAX_HEADER_BYTES));
    let mut line = Vec::new();
    loop {
        line.clear();
        if headers.read_until(b'\n', &mut line).await? == 0 {
            return Ok(());
        }
        if line == b"\r\n" {
            break;
        }
    }
    writer.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: 3\r\nConnection: close\r\n\r\n").await?;
    if include_body {
        writer.write_all(b"ok\n").await?;
    }
    writer.shutdown().await
}

async fn serve_socket(
    mut socket: WebSocketStream<impl AsyncRead + AsyncWrite + Unpin>,
    ip: IpAddr,
    id: u64,
    broker: SharedBroker,
) {
    let accepted = broker.lock().expect("broker lock poisoned").connect(ip);
    if !accepted {
        send(&mut socket, ServerMessage::error("RATE_LIMIT", None)).await;
        return;
    }
    let (outgoing, mut incoming) = mpsc::channel(OUTGOING_CAPACITY);
    let mut session = Session::new(Peer { id, outgoing }, ip);
    let mut rate = Window::new(Instant::now(), RATE_PERIOD);
    let idle = sleep(HELLO_TIMEOUT);
    tokio::pin!(idle);

    loop {
        tokio::select! {
            _ = &mut idle => break,
            Some(message) = incoming.recv() => {
                if !send(&mut socket, message).await { break }
            }
            frame = socket.next() => {
                let Some(Ok(frame)) = frame else { break };
                let now = Instant::now();
                if !rate.permits(now, MAX_FRAMES_PER_PERIOD) {
                    send(&mut socket, ServerMessage::error("RATE_LIMIT", None)).await;
                    break;
                }
                rate.record(now, RATE_PERIOD);
                let response = match frame {
                    Message::Text(text) => match serde_json::from_str::<Command>(text.as_str()) {
                        Ok(command) => broker.lock().expect("broker lock poisoned").dispatch(&mut session, command, now),
                        Err(_) => Some(ServerMessage::error("INVALID", None)),
                    },
                    Message::Close(_) => break,
                    Message::Ping(_) => {
                        if !timeout(WRITE_TIMEOUT, socket.flush()).await.is_ok_and(|result| result.is_ok()) {
                            break;
                        }
                        None
                    }
                    Message::Pong(_) => None,
                    _ => Some(ServerMessage::error("INVALID", None)),
                };
                if session.has_hello() {
                    idle.as_mut().reset(tokio::time::Instant::now() + IDLE_TIMEOUT);
                }
                if let Some(response) = response {
                    log_response(&response);
                    if !send(&mut socket, response).await {
                        break;
                    }
                }
            }
        }
    }
    broker
        .lock()
        .expect("broker lock poisoned")
        .disconnect(&session);
    let _ = timeout(WRITE_TIMEOUT, socket.close(None)).await;
}

fn log_response(response: &ServerMessage) {
    match response {
        ServerMessage::Registered { .. } => {
            log_diagnostic(format_args!("register_ok"));
        }
        ServerMessage::JoinReady {
            attempt_id,
            paths,
            ice_servers,
            ..
        } => {
            let turn_issued = ice_servers
                .iter()
                .any(|server| !server.credential.is_empty());
            log_diagnostic(format_args!(
                "join_ready attempt={:016x} paths={paths:?} turn_issued={turn_issued}",
                diagnostic_tag(attempt_id)
            ));
        }
        ServerMessage::Error {
            code,
            attempt_id: Some(attempt_id),
        } => {
            log_diagnostic(format_args!(
                "attempt_rejected attempt={:016x} reason={code}",
                diagnostic_tag(attempt_id)
            ));
        }
        _ => {}
    }
}

fn log_diagnostic(event: fmt::Arguments<'_>) {
    let _ = writeln!(
        io::stderr().lock(),
        "{} role=signaling {event}",
        unix_millis()
    );
}

async fn send(
    socket: &mut WebSocketStream<impl AsyncRead + AsyncWrite + Unpin>,
    message: ServerMessage,
) -> bool {
    let Ok(text) = serde_json::to_string(&message) else {
        return false;
    };
    timeout(WRITE_TIMEOUT, socket.send(Message::Text(text.into())))
        .await
        .is_ok_and(|result| result.is_ok())
}
