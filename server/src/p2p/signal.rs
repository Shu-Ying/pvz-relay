use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use tokio::{net::TcpStream, time::timeout};
use tokio_tungstenite::{
    MaybeTlsStream, WebSocketStream, connect_async_with_config,
    tungstenite::{Error as WebSocketError, Message, protocol::WebSocketConfig},
};
use webrtc::ice_transport::ice_candidate::RTCIceCandidateInit;

use super::{
    HostRoom,
    config::{Config, IceServer, Path},
};

const SIGNALING_URL: &str = "wss://pvz.diuse.work/signal";
const SIGNAL_TIMEOUT: Duration = Duration::from_secs(8);
pub(super) const ATTEMPT_TIMEOUT: Duration = Duration::from_secs(9);
const PROTOCOL_VERSION: u8 = 4;
const SIGNALING_VERSION: u8 = 1;

#[derive(Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub(super) enum Negotiation {
    Offer {
        sdp: String,
    },
    Answer {
        sdp: String,
    },
    Candidate {
        candidate: Option<RTCIceCandidateInit>,
    },
}

#[derive(Serialize, Deserialize)]
pub(super) struct Routed {
    pub attempt_id: String,
    pub path: Path,
    #[serde(flatten)]
    pub negotiation: Negotiation,
}

#[derive(Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub(super) enum Request<'a> {
    Hello {
        protocol_version: u8,
        signaling_version: u8,
        app_version: &'a str,
    },
    Register {
        room: &'a HostRoom,
        owner_key: &'a str,
        resume_keys: &'a [String],
    },
    Heartbeat {
        room_id: &'a str,
        room: &'a HostRoom,
        resume_keys: &'a [String],
    },
    CloseRoom {
        room_id: &'a str,
    },
    Cancel {
        attempt_id: &'a str,
    },
    #[cfg(any(windows, target_os = "android"))]
    ListRooms,
    #[cfg(any(windows, target_os = "android"))]
    Join {
        room_id: &'a str,
        attempt_id: &'a str,
        resume: bool,
        peer_key: &'a str,
        paths: &'a [Path],
    },
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Incoming {
    HelloOk,
    Registered {
        room_id: String,
    },
    JoinRequested {
        room_id: String,
        attempt_id: String,
        peer_key: String,
        paths: Vec<Path>,
        ice_servers: Vec<IceServer>,
    },
    #[cfg(any(windows, target_os = "android"))]
    JoinReady {
        room_id: String,
        attempt_id: String,
        paths: Vec<Path>,
        ice_servers: Vec<IceServer>,
    },
    #[cfg(any(windows, target_os = "android"))]
    Rooms {
        rooms: Vec<ListedRoom>,
    },
    Cancel {
        attempt_id: String,
    },
    Error {
        code: String,
        attempt_id: Option<String>,
    },
    #[serde(other)]
    Other,
}

#[cfg(any(windows, target_os = "android"))]
#[derive(Deserialize)]
pub(super) struct ListedRoom {
    #[serde(flatten)]
    pub room: HostRoom,
    protocol_version: u8,
    signaling_version: u8,
    app_version: String,
}

#[cfg(any(windows, target_os = "android"))]
impl ListedRoom {
    pub fn compatible(&self, config: &Config) -> bool {
        self.protocol_version == PROTOCOL_VERSION
            && self.signaling_version == SIGNALING_VERSION
            && self.app_version == config.app_version
    }
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Wire {
    Routed(Routed),
    Incoming(Incoming),
}

pub(super) enum Event {
    HelloOk,
    Registered(String),
    JoinRequested {
        room_id: String,
        attempt_id: String,
        peer_key: String,
        paths: Vec<Path>,
        ice_servers: Vec<IceServer>,
    },
    #[cfg(any(windows, target_os = "android"))]
    JoinReady {
        room_id: String,
        attempt_id: String,
        paths: Vec<Path>,
        ice_servers: Vec<IceServer>,
    },
    #[cfg(any(windows, target_os = "android"))]
    Rooms(Vec<ListedRoom>),
    Routed(Routed),
    Cancel(String),
    Error {
        code: String,
        attempt_id: Option<String>,
    },
    Other,
}

impl From<Wire> for Event {
    fn from(wire: Wire) -> Self {
        match wire {
            Wire::Routed(routed) => Self::Routed(routed),
            Wire::Incoming(incoming) => match incoming {
                Incoming::HelloOk => Self::HelloOk,
                Incoming::Registered { room_id } => Self::Registered(room_id),
                Incoming::JoinRequested {
                    room_id,
                    attempt_id,
                    peer_key,
                    paths,
                    ice_servers,
                } => Self::JoinRequested {
                    room_id,
                    attempt_id,
                    peer_key,
                    paths,
                    ice_servers,
                },
                #[cfg(any(windows, target_os = "android"))]
                Incoming::JoinReady {
                    room_id,
                    attempt_id,
                    paths,
                    ice_servers,
                } => Self::JoinReady {
                    room_id,
                    attempt_id,
                    paths,
                    ice_servers,
                },
                #[cfg(any(windows, target_os = "android"))]
                Incoming::Rooms { rooms } => Self::Rooms(rooms),
                Incoming::Cancel { attempt_id } => Self::Cancel(attempt_id),
                Incoming::Error { code, attempt_id } => Self::Error { code, attempt_id },
                Incoming::Other => Self::Other,
            },
        }
    }
}

#[derive(Debug)]
pub(super) enum SignalError {
    Server(String),
    Transport,
    Stage(String),
}

impl SignalError {
    pub fn diagnostic(&self) -> &str {
        match self {
            Self::Transport => "transport",
            Self::Stage(stage) => stage,
            Self::Server(code) => match code.as_str() {
                "VERSION" | "NOT_FOUND" | "OFFLINE" | "STARTED" | "BUSY" | "RATE_LIMIT"
                | "TURN_CONFIG" | "FULL" | "INVALID" | "UNAUTHORIZED" => code,
                _ => "unknown_server_error",
            },
        }
    }
}

pub(super) struct Signal(WebSocketStream<MaybeTlsStream<TcpStream>>);

impl Signal {
    pub async fn open(config: &Config) -> Result<Self, SignalError> {
        let websocket_config = WebSocketConfig::default()
            .max_message_size(Some(256 * 1024))
            .max_frame_size(Some(256 * 1024));
        let (socket, _) = timeout(
            SIGNAL_TIMEOUT,
            connect_async_with_config(SIGNALING_URL, Some(websocket_config), true),
        )
        .await
        .map_err(|_| SignalError::Stage("websocket_connect_timeout".to_owned()))?
        .map_err(|error| {
            let stage = match error {
                WebSocketError::Io(error) => format!(
                    "websocket_io_{:?}_os={:?}",
                    error.kind(),
                    error.raw_os_error()
                ),
                WebSocketError::Tls(_) => "websocket_tls".to_owned(),
                WebSocketError::Http(response) => {
                    format!("websocket_http_{}", response.status().as_u16())
                }
                WebSocketError::Protocol(_) => "websocket_protocol".to_owned(),
                _ => "websocket_connect".to_owned(),
            };
            SignalError::Stage(stage)
        })?;
        let mut signal = Self(socket);
        signal
            .send(&Request::Hello {
                protocol_version: PROTOCOL_VERSION,
                signaling_version: SIGNALING_VERSION,
                app_version: &config.app_version,
            })
            .await
            .map_err(|_| SignalError::Stage("hello_write".to_owned()))?;
        match signal
            .recv_timeout()
            .await
            .map_err(|_| SignalError::Stage("hello_reply".to_owned()))?
        {
            Event::HelloOk => Ok(signal),
            Event::Error { code, .. } => Err(SignalError::Server(code)),
            _ => Err(SignalError::Transport),
        }
    }

    pub async fn send(&mut self, message: &impl Serialize) -> Result<(), SignalError> {
        let serialized = serde_json::to_string(message).map_err(|_| SignalError::Transport)?;
        self.send_message(Message::Text(serialized.into())).await
    }

    pub async fn ping(&mut self) -> Result<(), SignalError> {
        self.send_message(Message::Ping(Default::default())).await
    }

    async fn send_message(&mut self, message: Message) -> Result<(), SignalError> {
        timeout(SIGNAL_TIMEOUT, self.0.send(message))
            .await
            .map_err(|_| SignalError::Transport)?
            .map_err(|_| SignalError::Transport)
    }

    pub async fn recv(&mut self) -> Result<Event, SignalError> {
        match self.0.next().await {
            Some(Ok(Message::Text(message))) => serde_json::from_str::<Wire>(&message)
                .map(Event::from)
                .map_err(|_| SignalError::Transport),
            Some(Ok(Message::Ping(_))) => {
                timeout(SIGNAL_TIMEOUT, self.0.flush())
                    .await
                    .map_err(|_| SignalError::Transport)?
                    .map_err(|_| SignalError::Transport)?;
                Ok(Event::Other)
            }
            Some(Ok(Message::Pong(_))) => Ok(Event::Other),
            _ => Err(SignalError::Transport),
        }
    }

    pub async fn recv_timeout(&mut self) -> Result<Event, SignalError> {
        timeout(SIGNAL_TIMEOUT, async {
            loop {
                match self.recv().await? {
                    Event::Other => continue,
                    event => return Ok(event),
                }
            }
        })
        .await
        .map_err(|_| SignalError::Transport)?
    }
}
