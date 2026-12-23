use super::protocol::Reply;
use crate::{
    http_wire::{connect, read_body_limited, read_http_head},
    room_service::{RoomError, cloud_save::*},
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::{sync::Arc, time::Duration};
use tokio::{
    io::{AsyncWriteExt, BufReader},
    time::timeout,
};
use url::{Position, Url};

#[derive(Clone)]
pub(super) struct Client {
    base: Url,
    token: Arc<str>,
    limit: Duration,
}
#[derive(Serialize, Deserialize)]
pub(super) struct CloudSaveSlotSummary {
    slot_index: u8,
    save_code: String,
    summary: RunSaveSummary,
    updated_at: i64,
    snapshot_seq: u64,
}
#[derive(Deserialize)]
struct Auth {
    valid: bool,
    max_slots: u8,
    slots: Vec<CloudSaveSlotSummary>,
}
#[derive(Deserialize)]
struct Prepared {
    write_token: String,
    save_code: String,
    slot_index: u8,
    snapshot_seq: u64,
    owns_resume_code: bool,
}
#[derive(Deserialize)]
struct Saved {
    save_code: String,
    snapshot_seq: u64,
    checkpoint: RunCheckpoint,
}
#[derive(Default)]
pub(super) struct Creation {
    pub config: Option<Arc<crate::game_config::GameConfig>>,
    pub uid: Option<String>,
    pub resume: Option<(String, RunCheckpoint)>,
    pub binding: Option<RoomCloudSaveBinding>,
    pub identity: Identity,
}
#[derive(Default)]
pub(super) struct Identity {
    pub avatar: Option<(String, u32)>,
    pub token: Option<String>,
    pub want: bool,
}
pub(super) struct ProfileSyncUpstreamResponse {
    pub status: u16,
    pub retry_after: Option<String>,
    pub body: Vec<u8>,
}

pub(super) enum ProfileSyncUpstreamError {
    Timeout,
    Unavailable,
}

pub(super) enum AvatarUpstreamResult {
    Ok { bytes: Vec<u8>, etag: Option<String> },
    NotModified,
    Forbidden,
    NotFound,
    BadGateway,
}

#[derive(Deserialize)]
struct AvatarBindResponse {
    avatar_token: String,
    avatar_rev: u32,
}

pub(super) const MAX_AVATAR_BYTES: usize = 32 * 1024;
const AVATAR_BIND_TIMEOUT: Duration = Duration::from_millis(1500);
const AVATAR_FETCH_TIMEOUT: Duration = Duration::from_millis(4000);
const PNG_MAGIC: &[u8; 8] = b"\x89PNG\r\n\x1a\n";

pub(super) fn valid_avatar_token(token: &str) -> bool {
    (16..=40).contains(&token.len())
        && token
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

const DOWN: RoomError = "CLOUD_SAVE_UNAVAILABLE";
fn code_ok(code: &str) -> bool {
    code.len() == 9
        && code.bytes().enumerate().all(|(i, b)| {
            if i == 4 {
                b == b'-'
            } else {
                b.is_ascii_alphanumeric()
            }
        })
}
fn key_ok(key: &str) -> bool {
    !key.trim().is_empty() && key.len() <= 256 && !key.chars().any(char::is_control)
}
impl Client {
    pub fn new(
        enabled: bool,
        base: Option<String>,
        token: Option<String>,
        limit: u64,
    ) -> Option<Self> {
        let base = Url::parse(base?.trim()).ok()?;
        let token = token?;
        if !enabled
            || token.is_empty()
            || !token.bytes().all(|b| b.is_ascii_graphic())
            || base.host().is_none()
            || !base.username().is_empty()
            || base.password().is_some()
            || base.query().is_some()
            || base.fragment().is_some()
            || !(base.scheme() == "https"
                || base.scheme() == "http"
                    && matches!(base.host_str(), Some("127.0.0.1" | "localhost" | "[::1]")))
        {
            return None;
        }
        Some(Self {
            base,
            token: token.into(),
            limit: Duration::from_millis(limit.clamp(1, 60000)),
        })
    }
    async fn raw_request(
        &self,
        method: &str,
        subpath: &str,
        data: &[u8],
    ) -> Result<ProfileSyncUpstreamResponse, ProfileSyncUpstreamError> {
        let exchange = async {
            let host = &self.base[Position::BeforeHost..Position::AfterPort];
            let prefix = self.base.path().trim_end_matches('/');
            let head = format!(
                "{method} {prefix}{subpath} HTTP/1.1\r\n\
                 Host: {host}\r\nAuthorization: Bearer {}\r\n\
                 Connection: close\r\nContent-Type: application/json\r\n\
                 Content-Length: {}\r\n\r\n",
                self.token,
                data.len()
            );
            let mut stream = connect(&self.base)
                .await
                .map_err(|_| ProfileSyncUpstreamError::Unavailable)?;
            stream
                .write_all(head.as_bytes())
                .await
                .map_err(|_| ProfileSyncUpstreamError::Unavailable)?;
            stream
                .write_all(data)
                .await
                .map_err(|_| ProfileSyncUpstreamError::Unavailable)?;
            stream
                .flush()
                .await
                .map_err(|_| ProfileSyncUpstreamError::Unavailable)?;
            let mut reader = BufReader::new(stream);
            let h = read_http_head(&mut reader)
                .await
                .map_err(|_| ProfileSyncUpstreamError::Unavailable)?;
            // Submit only consumes the status. A truncated error body cannot turn 4xx into a retry.
            if subpath == "/internal/pvz/speedrun/submit" {
                return Ok(ProfileSyncUpstreamResponse { status: h.status, retry_after: None, body: vec![] });
            }
            let body = read_body_limited(&mut reader, h.length, h.chunked, 256 * 1024)
                .await
                .map_err(|_| ProfileSyncUpstreamError::Unavailable)?;
            Ok(ProfileSyncUpstreamResponse {
                status: h.status,
                retry_after: h.retry_after,
                body,
            })
        };
        timeout(self.limit, exchange)
            .await
            .unwrap_or(Err(ProfileSyncUpstreamError::Timeout))
    }

    pub async fn sync_profile(
        &self,
        payload_json: &[u8],
    ) -> Result<ProfileSyncUpstreamResponse, ProfileSyncUpstreamError> {
        self.raw_request("POST", "/internal/pvz/profile/sync", payload_json)
            .await
    }

    pub async fn bind_speedrun(&self, key: &str) -> Option<String> {
        if !key_ok(key) { return None; }
        let data = serde_json::to_vec(&json!({"save_key":key})).ok()?;
        let mut client = self.clone();
        client.limit = Duration::from_millis(1500);
        let reply = client.raw_request("POST", "/internal/pvz/speedrun/bind", &data).await.ok()?;
        if reply.status != 200 { return None; }
        let parsed: Value = serde_json::from_slice(&reply.body).ok()?;
        let token = parsed["leaderboard_token"].as_str()?;
        (!token.trim().is_empty()).then(|| token.to_owned())
    }

    pub async fn submit(&self, payload: Value) {
        let data = payload.to_string();
        for attempt in 0..2 {
            let error = match self.raw_request("POST", "/internal/pvz/speedrun/submit", data.as_bytes()).await {
                Ok(r) if (200..300).contains(&r.status) => return,
                Ok(r) if attempt == 0 && (500..600).contains(&r.status) => None,
                Ok(r) => Some(r.status.to_string()),
                Err(_) if attempt == 0 => None,
                Err(ProfileSyncUpstreamError::Timeout) => Some("timeout".into()),
                Err(_) => Some("network".into()),
            };
            if let Some(error) = error {
                eprintln!("[warn] speedrun match_id={} error={error}", payload["match_id"]);
                return;
            }
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
    }

    pub async fn bind_avatar(&self, save_key: &str) -> Option<(String, u32)> {
        if !key_ok(save_key) {
            return None;
        }
        let data = serde_json::to_vec(&json!({ "save_key": save_key })).ok()?;
        let exchange = async {
            let host = &self.base[Position::BeforeHost..Position::AfterPort];
            let prefix = self.base.path().trim_end_matches('/');
            let head = format!(
                "POST {prefix}/internal/pvz/avatar/bind HTTP/1.1\r\n\
                 Host: {host}\r\nAuthorization: Bearer {}\r\n\
                 Connection: close\r\nContent-Type: application/json\r\n\
                 Content-Length: {}\r\n\r\n",
                self.token,
                data.len()
            );
            let mut stream = connect(&self.base).await.ok()?;
            stream.write_all(head.as_bytes()).await.ok()?;
            stream.write_all(&data).await.ok()?;
            stream.flush().await.ok()?;
            let mut reader = BufReader::new(stream);
            let h = read_http_head(&mut reader).await.ok()?;
            if h.status != 200 {
                eprintln!("[avatar] bind upstream status={}", h.status);
                return None;
            }
            let body = read_body_limited(&mut reader, h.length, h.chunked, 4096)
                .await
                .ok()?;
            let parsed: AvatarBindResponse = serde_json::from_slice(&body).ok()?;
            if !valid_avatar_token(&parsed.avatar_token) || parsed.avatar_rev < 1 {
                eprintln!("[avatar] bind invalid payload");
                return None;
            }
            Some((parsed.avatar_token, parsed.avatar_rev))
        };
        match timeout(AVATAR_BIND_TIMEOUT, exchange).await {
            Ok(result) => result,
            Err(_) => {
                eprintln!("[avatar] bind upstream timeout");
                None
            }
        }
    }

    pub async fn fetch_avatar(
        &self,
        avatar_token: &str,
        if_none_match: Option<&str>,
    ) -> AvatarUpstreamResult {
        if !valid_avatar_token(avatar_token) {
            return AvatarUpstreamResult::NotFound;
        }
        let exchange = async {
            let host = &self.base[Position::BeforeHost..Position::AfterPort];
            let prefix = self.base.path().trim_end_matches('/');
            let inm = if_none_match
                .filter(|v| !v.is_empty() && v.len() <= 128 && !v.chars().any(char::is_control))
                .map(|v| format!("If-None-Match: {v}\r\n"))
                .unwrap_or_default();
            let head = format!(
                "GET {prefix}/internal/pvz/avatar/{avatar_token} HTTP/1.1\r\n\
                 Host: {host}\r\nAuthorization: Bearer {}\r\n\
                 {inm}Connection: close\r\n\r\n",
                self.token,
            );
            let Ok(mut stream) = connect(&self.base).await else {
                return AvatarUpstreamResult::BadGateway;
            };
            if stream.write_all(head.as_bytes()).await.is_err() || stream.flush().await.is_err() {
                return AvatarUpstreamResult::BadGateway;
            }
            let mut reader = BufReader::new(stream);
            let Ok(h) = read_http_head(&mut reader).await else {
                return AvatarUpstreamResult::BadGateway;
            };
            match h.status {
                304 => AvatarUpstreamResult::NotModified,
                403 => AvatarUpstreamResult::Forbidden,
                404 => AvatarUpstreamResult::NotFound,
                200 => {
                    let is_png_ct = h.content_type.as_deref().is_some_and(|ct| {
                        ct.split(';')
                            .next()
                            .is_some_and(|mime| mime.trim().eq_ignore_ascii_case("image/png"))
                    });
                    if !is_png_ct {
                        return AvatarUpstreamResult::BadGateway;
                    }
                    let Ok(bytes) =
                        read_body_limited(&mut reader, h.length, h.chunked, MAX_AVATAR_BYTES).await
                    else {
                        return AvatarUpstreamResult::BadGateway;
                    };
                    if !bytes.starts_with(PNG_MAGIC) {
                        return AvatarUpstreamResult::BadGateway;
                    }
                    AvatarUpstreamResult::Ok {
                        bytes,
                        etag: h.etag,
                    }
                }
                _ => AvatarUpstreamResult::BadGateway,
            }
        };
        timeout(AVATAR_FETCH_TIMEOUT, exchange)
            .await
            .unwrap_or(AvatarUpstreamResult::BadGateway)
    }

    async fn request<T: DeserializeOwned>(
        &self,
        method: &str,
        path: &str,
        body: Value,
    ) -> Result<T, RoomError> {
        let data = if body.is_null() {
            Vec::new()
        } else {
            serde_json::to_vec(&body).map_err(|_| DOWN)?
        };
        let resp = self
            .raw_request(method, &format!("/internal/pvz/saves/{path}"), &data)
            .await
            .map_err(|e| match e {
                ProfileSyncUpstreamError::Timeout => "CLOUD_SAVE_TIMEOUT",
                ProfileSyncUpstreamError::Unavailable => DOWN,
            })?;
        if method == "PUT" {
            eprintln!("[cloud] PUT HTTP status={}", resp.status);
        }
        match resp.status {
            200 => {}
            401 => return Err("CLOUD_SAVE_INVALID_KEY"),
            403 => return Err("CLOUD_SAVE_FORBIDDEN"),
            404 => return Err("CLOUD_SAVE_NOT_FOUND"),
            409 => return Err("CLOUD_SAVE_CONFLICT"),
            429 => return Err("CLOUD_SAVE_RATE_LIMIT"),
            _ => return Err(DOWN),
        }
        serde_json::from_slice(&resp.body).map_err(|_| {
            if method == "GET" { "INVALID_CHECKPOINT" } else { DOWN }
        })
    }
    pub async fn auth(&self, key: String) -> Reply {
        let result: Result<Auth, _> = if key_ok(&key) {
            self.request("POST", "auth", json!({"save_key":key})).await
        } else {
            Err("CLOUD_SAVE_INVALID_KEY")
        };
        match result {
            Ok(a) if a.valid => Reply::CloudSaveAuthResult {
                valid: true,
                error: None,
                max_slots: a.max_slots,
                slots: a.slots,
            },
            other => Reply::CloudSaveAuthResult {
                valid: false,
                error: Some(other.err().unwrap_or("CLOUD_SAVE_INVALID_KEY").into()),
                max_slots: 0,
                slots: vec![],
            },
        }
    }
    pub async fn prepare(
        &self,
        key: Option<String>,
        slot: Option<u8>,
        code: Option<String>,
        config: &crate::game_config::GameConfig,
    ) -> Result<Creation, RoomError> {
        if key.is_some() != slot.is_some()
            || key.as_deref().is_some_and(|s| !key_ok(s))
            || slot.is_some_and(|s| !(1..=3).contains(&s))
        {
            return Err("INVALID");
        }
        let mut out = Creation::default();
        let mut previous = 0;
        if let Some(c) = &code {
            if !code_ok(c) {
                return Err("INVALID");
            }
            let save: Saved = self.request("GET", c, Value::Null).await?;
            if save.save_code != *c {
                return Err(DOWN);
            }
            save.checkpoint.validate(config)?;
            previous = save.snapshot_seq;
            out.resume = Some((c.clone(), save.checkpoint));
        }
        if let Some(key) = key {
            let p: Prepared = self
                .request(
                    "POST",
                    "prepare",
                    json!({"save_key":key,"slot_index":slot,"resume_code":code}),
                )
                .await?;
            if !code_ok(&p.save_code)
                || p.write_token.is_empty()
                || Some(p.slot_index) != slot
                || p.snapshot_seq >= u64::MAX - 32
            {
                return Err(DOWN);
            }
            if code.as_ref() == Some(&p.save_code)
                && (!p.owns_resume_code || previous != p.snapshot_seq)
            {
                return Err("CLOUD_SAVE_CONFLICT");
            }
            out.binding = Some(RoomCloudSaveBinding {
                save_code: p.save_code,
                write_token: p.write_token,
                slot_index: p.slot_index,
                next_snapshot_seq: p.snapshot_seq + 1,
                latest: p.snapshot_seq,
                last_failed_snapshot: None,
                retry_available: false,
                finalized: false,
            });
        }
        Ok(out)
    }
    pub async fn put(
        &self,
        code: &str,
        token: &str,
        p: &FailedSnapshotPayload,
    ) -> Result<(), RoomError> {
        let mut body = serde_json::to_value(p).map_err(|_| DOWN)?;
        body["write_token"] = json!(token);
        let result: Value = self.request("PUT", code, body).await?;
        if result["ok"] == true
            && result["snapshot_seq"] == p.snapshot_seq
            && result["save_code"] == code
        {
            Ok(())
        } else {
            Err(DOWN)
        }
    }
    pub async fn delete(&self, e: &CloudSaveFinalizeEvent) -> Result<(), RoomError> {
        let result: Value = self
            .request(
                "DELETE",
                &e.save_code,
                json!({"write_token":e.write_token,"reason":e.reason}),
            )
            .await?;
        if result["ok"] == true {
            Ok(())
        } else {
            Err(DOWN)
        }
    }
}
