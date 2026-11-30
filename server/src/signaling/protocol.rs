use serde::{Deserialize, Serialize};
use serde_json::Value;

const PROTOCOL_VERSION: u32 = 4;
const SIGNALING_VERSION: u32 = 1;
const MAX_NAME_BYTES: usize = 192;

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub(super) struct Version {
    pub protocol_version: u32,
    pub signaling_version: u32,
    pub app_version: String,
}

impl Version {
    pub fn supported(&self) -> bool {
        self.protocol_version == PROTOCOL_VERSION
            && self.signaling_version == SIGNALING_VERSION
            && !self.app_version.is_empty()
            && valid_text(&self.app_version, 128)
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub(super) struct Room {
    pub room_id: String,
    pub name: String,
    pub host: String,
    pub occupied: u8,
    pub capacity: u8,
    pub has_password: bool,
    pub joinable: bool,
}

impl Room {
    pub fn valid(&self) -> bool {
        valid_id(&self.room_id)
            && valid_text(&self.name, MAX_NAME_BYTES)
            && valid_text(&self.host, MAX_NAME_BYTES)
            && (2..=4).contains(&self.capacity)
            && self.occupied <= self.capacity
    }
}

fn valid_text(value: &str, max_len: usize) -> bool {
    value.len() <= max_len && !value.chars().any(char::is_control)
}

pub(super) fn valid_id(value: &str) -> bool {
    (1..=64).contains(&value.len())
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"-_.".contains(&byte))
}

pub(super) fn valid_token(value: &str, min_len: usize, max_len: usize) -> bool {
    (min_len..=max_len).contains(&value.len()) && value.bytes().all(|byte| byte.is_ascii_graphic())
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Path {
    Direct,
    Relay,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub(super) enum Command {
    Hello(Version),
    Register {
        room: Room,
        owner_key: String,
        #[serde(default)]
        resume_keys: Vec<String>,
    },
    Heartbeat {
        room_id: String,
        room: Room,
        #[serde(default)]
        resume_keys: Vec<String>,
    },
    CloseRoom {
        room_id: String,
    },
    ListRooms,
    Join(JoinRequest),
    Offer {
        attempt_id: String,
        path: Path,
        sdp: String,
    },
    Answer {
        attempt_id: String,
        path: Path,
        sdp: String,
    },
    Candidate {
        attempt_id: String,
        path: Path,
        candidate: Value,
    },
    Cancel {
        attempt_id: String,
    },
}

#[derive(Debug, Deserialize)]
pub(super) struct JoinRequest {
    pub room_id: String,
    pub attempt_id: String,
    pub resume: bool,
    pub peer_key: String,
    pub paths: Vec<Path>,
}

#[derive(Debug, Serialize)]
pub(super) struct ListedRoom {
    #[serde(flatten)]
    pub room: Room,
    #[serde(flatten)]
    pub version: Version,
}

#[derive(Clone, Debug, Serialize)]
pub(super) struct IceServer {
    pub urls: Vec<String>,
    pub username: String,
    pub credential: String,
}

#[derive(Debug, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub(super) enum ServerMessage {
    HelloOk,
    Registered {
        room_id: String,
    },
    Rooms {
        rooms: Vec<ListedRoom>,
    },
    JoinRequested {
        room_id: String,
        attempt_id: String,
        resume: bool,
        peer_key: String,
        paths: Vec<Path>,
        ice_servers: Vec<IceServer>,
    },
    JoinReady {
        room_id: String,
        attempt_id: String,
        paths: Vec<Path>,
        ice_servers: Vec<IceServer>,
    },
    Offer {
        attempt_id: String,
        path: Path,
        sdp: String,
    },
    Answer {
        attempt_id: String,
        path: Path,
        sdp: String,
    },
    Candidate {
        attempt_id: String,
        path: Path,
        candidate: Value,
    },
    Cancel {
        attempt_id: String,
    },
    Error {
        code: &'static str,
        #[serde(skip_serializing_if = "Option::is_none")]
        attempt_id: Option<String>,
    },
}

impl ServerMessage {
    pub fn error(code: &'static str, attempt_id: Option<String>) -> Self {
        Self::Error {
            code,
            attempt_id: attempt_id.filter(|id| valid_id(id)),
        }
    }
}
