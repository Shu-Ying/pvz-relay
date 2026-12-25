use serde::{Deserialize, Serialize};

use crate::room_service::{HostedListing, RoomError};

fn extension_versions<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Vec<u64>, D::Error> {
    let values = Vec::<u64>::deserialize(d)?;
    if values.len() > crate::room_service::MAX_EXTENSIONS {
        return Err(serde::de::Error::custom("too many extension fingerprints"));
    }
    Ok(values)
}

pub(super) const VERSION: u32 = 45;

fn default_true() -> bool {
    true
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum Request {
    Hello {
        client_uid: Option<String>,
        protocol_version: u32,
        server_password: Option<String>,
    },
    CloudSaveAuth {
        save_key: String,
    },
    List,
    Create {
        client_uid: Option<String>,
        cloud_save_key: Option<String>,
        cloud_save_slot: Option<u8>,
        resume_code: Option<String>,
        #[serde(default, deserialize_with = "extension_versions")]
        extensions: Vec<u64>,
        capacity: usize,
        difficulty: u8,
        #[serde(default = "default_true")]
        allow_spectate: bool,
        #[serde(default)]
        game_mode: u8,
        name_hex: String,
        room_password_hex: Option<String>,
        identity: String,
        avatar: u8,
        player_name_hex: String,
        #[serde(default)]
        sunflower_trophy: u8,
        #[serde(default)]
        #[serde(rename = "want_qq_avatar")]
        use_qq_avatar: bool,
        #[serde(default)]
        #[serde(rename = "save_key")]
        avatar_save_key: Option<String>,
    },
    Join {
        client_uid: Option<String>,
        #[serde(default, deserialize_with = "extension_versions")]
        extensions: Vec<u64>,
        room_id: String,
        #[serde(default)]
        watch: bool,
        resume_token: Option<String>,
        room_password_hex: Option<String>,
        identity: String,
        avatar: u8,
        player_name_hex: String,
        #[serde(default)]
        sunflower_trophy: u8,
        #[serde(default)]
        #[serde(rename = "want_qq_avatar")]
        use_qq_avatar: bool,
        #[serde(default)]
        #[serde(rename = "save_key")]
        avatar_save_key: Option<String>,
    },
    Resume {
        client_uid: Option<String>,
        #[serde(default, deserialize_with = "extension_versions")]
        extensions: Vec<u64>,
        room_id: String,
        resume_token: String,
    },
    Command {
        line: String,
        #[serde(default)]
        #[serde(rename = "want_qq_avatar")]
        use_qq_avatar: bool,
        #[serde(default)]
        #[serde(rename = "save_key")]
        avatar_save_key: Option<String>,
    },
    SpectateTicket {
        match_id: u64,
    },
    CoopTicket {
        match_id: u64,
        seat: usize,
        role: String,
        channel: String,
        version: u8,
        capabilities: u32,
    },
}

#[derive(Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub(super) enum Reply {
    Hello {
        protocol_version: u32,
        join_resume_token: bool,
    },
    CloudSaveAuthResult {
        valid: bool,
        error: Option<String>,
        max_slots: u8,
        slots: Vec<super::cloud_save_client::CloudSaveSlotSummary>,
    },
    Rooms {
        rooms: Vec<HostedListing>,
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
    CoopTicket {
        ticket: String,
    },
    Error {
        code: RoomError,
    },
}

#[derive(Serialize)]
pub(super) struct Health {
    pub cloud_save_enabled: bool,
    pub speedrun_leaderboard_enabled: bool,
    pub profile_sync_enabled: bool,
    pub qq_avatar_enabled: bool,
    pub status: &'static str,
    pub protocol_version: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub release_version: Option<String>,
    pub online_clients: usize,
    pub active_rooms: usize,
    pub pending_update: Option<super::maintenance::Pending>,
    pub requires_password: bool,
    pub spectate_enabled: bool,
    pub coop_enabled: bool,
    pub coop_version: u8,
    pub coop_capabilities: u32,
}

#[derive(Deserialize, Serialize)]
pub(super) struct VersionPlatform {
    pub url: String,
    pub sha256: String,
}

#[derive(Deserialize, Serialize)]
pub(super) struct VersionManifest {
    pub latest_version: String,
    pub min_protocol: u32,
    pub changelog: String,
    pub windows: VersionPlatform,
    pub android: VersionPlatform,
}
