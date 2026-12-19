use ring::{digest, hmac};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    env, fs,
    net::IpAddr,
    path::PathBuf,
    sync::{Mutex, OnceLock},
    time::{SystemTime, UNIX_EPOCH},
};

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn state(name: &str) -> PathBuf {
    PathBuf::from(env::var_os("PVZ_STATE").unwrap_or_else(|| "state".into())).join(name)
}

#[derive(Serialize, Deserialize)]
pub(super) struct Pending {
    #[serde(skip_serializing)]
    id: String,
    pub target_version: String,
    scheduled_at: u64,
    pub execute_at: u64,
    #[serde(default)]
    pub remaining_sec: u64,
    #[serde(default)]
    pub draining: bool,
}

impl Pending {
    pub fn step(&self) -> usize {
        [3600, 1800, 900, 300, 60]
            .iter()
            .filter(|&&t| self.remaining_sec <= t)
            .count()
    }

    pub fn event(&self) -> (String, usize) {
        (self.id.clone(), self.step())
    }
}

pub(super) fn pending() -> Option<Pending> {
    let mut p: Pending =
        serde_json::from_slice(&fs::read(state("pending_update.json")).ok()?).ok()?;
    p.remaining_sec = p.execute_at.saturating_sub(now());
    p.draining = p.remaining_sec <= 900;
    Some(p)
}

pub(super) fn release_version() -> Option<String> {
    env::var("PVZ_RELAY_RELEASE_VERSION")
        .ok()
        .or_else(|| option_env!("PVZ_RELAY_RELEASE_VERSION").map(str::to_owned))
}

fn authenticate(ip: IpAddr, request: &httparse::Request<'_, '_>, body: &[u8]) -> Option<()> {
    let secret = env::var("PVZ_SHARED_SECRET").ok()?;
    let allow = env::var("PVZ_ADMIN_IPS").unwrap_or_default();
    if secret.len() < 32
        || (!allow.is_empty()
            && !allow
                .split(',')
                .any(|v| v.trim().parse::<IpAddr>() == Ok(ip)))
    {
        return None;
    }
    let header = |name: &str| {
        let mut fields = request
            .headers
            .iter()
            .filter(|h| h.name.eq_ignore_ascii_case(name));
        let value = std::str::from_utf8(fields.next()?.value).ok()?;
        fields.next().is_none().then_some(value)
    };
    let stamp = header("X-PVZ-Timestamp")?;
    let timestamp = stamp.parse::<u64>().ok()?;
    let current = now();
    let signature = header("X-PVZ-Signature")?;
    if current.abs_diff(timestamp) > 60
        || signature.len() != 64
        || !signature
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        || !stamp.bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }
    let mut mac = [0; 32];
    for (i, byte) in mac.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&signature[2 * i..2 * i + 2], 16).ok()?;
    }
    let hash = sha256(body);
    let input = format!("{stamp}\n{}\n{}\n{hash}", request.method?, request.path?);
    let key = hmac::Key::new(hmac::HMAC_SHA256, secret.as_bytes());
    hmac::verify(&key, input.as_bytes(), &mac).ok()?;
    static SEEN: OnceLock<Mutex<HashMap<[u8; 32], u64>>> = OnceLock::new();
    let mut seen = SEEN.get_or_init(Default::default).lock().ok()?;
    seen.retain(|_, expiry| *expiry >= current);
    seen.insert(mac, timestamp.saturating_add(60))
        .is_none()
        .then_some(())
}

pub(super) async fn admin(
    ip: IpAddr,
    headers: &[u8],
    reader: &mut (impl tokio::io::AsyncRead + Unpin),
    rooms: &super::rooms::Rooms,
    avatar_cache: &super::avatar_cache::AvatarCache,
) -> Result<Vec<u8>, &'static str> {
    use tokio::io::AsyncReadExt;
    let bad = "400 Bad Request";
    let mut fields = [httparse::EMPTY_HEADER; 64];
    let mut req = httparse::Request::new(&mut fields);
    if !req.parse(headers).map_err(|_| bad)?.is_complete() {
        return Err(bad);
    }
    let mut length = None;
    for h in req.headers.iter() {
        if h.name.eq_ignore_ascii_case("Transfer-Encoding") {
            return Err(bad);
        }
        if h.name.eq_ignore_ascii_case("Content-Length") {
            if length.is_some() {
                return Err(bad);
            }
            length = Some(
                std::str::from_utf8(h.value)
                    .map_err(|_| bad)?
                    .parse::<usize>()
                    .map_err(|_| bad)?,
            );
        }
    }
    let len = length.unwrap_or(0);
    if len > 4096 {
        return Err(bad);
    }
    let mut body = vec![0; len];
    reader.read_exact(&mut body).await.map_err(|_| bad)?;
    req.path = req.path.and_then(|v| v.split('?').next());
    authenticate(ip, &req, &body).ok_or("403 Forbidden")?;
    let command = match (req.method, req.path) {
        (Some("GET"), Some("/admin/version/latest")) => {
            return fs::read(state("version.json")).map_err(|_| "404 Not Found");
        }
        (Some("POST"), Some("/admin/avatar/evict")) => {
            #[derive(Deserialize)]
            #[serde(deny_unknown_fields)]
            struct EvictRequest {
                avatar_token: String,
            }
            let parsed: EvictRequest = serde_json::from_slice(&body).map_err(|_| bad)?;
            if !super::cloud_save_client::valid_avatar_token(&parsed.avatar_token) {
                return Err(bad);
            }
            avatar_cache.evict(&parsed.avatar_token);
            let cleared_members = rooms.evict_avatar_token(&parsed.avatar_token);
            return Ok(serde_json::json!({
                "ok": true,
                "evicted_cache": true,
                "cleared_members": cleared_members,
            })
            .to_string()
            .into_bytes());
        }
        (Some("POST"), Some("/admin/update/now")) => "trigger_now",
        (Some("POST"), Some("/admin/update/cancel")) => "cancel",
        _ => return Err("404 Not Found"),
    };
    let p = pending().ok_or("409 Conflict")?;
    let unavailable = "503 Service Unavailable";

    use std::io::Write;
    let mut signal = fs::OpenOptions::new()
        .write(true)
        .open(state("control"))
        .map_err(|_| unavailable)?;
    let busy = "409 Update Busy";
    signal.try_lock().map_err(|_| busy)?;
    if signal.metadata().map_err(|_| unavailable)?.len() != 0
        || state("installing.json").exists()
        || !pending().is_some_and(|current| current.id == p.id)
    {
        return Err(busy);
    }
    signal
        .write_all(format!("{command} {}", p.id).as_bytes())
        .map_err(|_| unavailable)?;
    Ok(if command == "cancel" {
        serde_json::json!({"ok":true,"cancelled_version":p.target_version,"message":"已提交取消预约请求"})
    } else {
        serde_json::json!({"ok":true,"target_version":p.target_version,"message":"已触发立即更新"})
    }.to_string().into_bytes())
}

pub(super) fn sha256(body: &[u8]) -> String {
    digest::digest(&digest::SHA256, body)
        .as_ref()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

pub(super) fn error(status: &str) -> Vec<u8> {
    let (error, message) = match status {
        "404 Not Found" => ("not_found", "暂无已发布版本清单"),
        "409 Update Busy" => ("busy", "已有更新操作正在处理，请稍后重试"),
        "409 Conflict" => ("no_pending_update", "当前没有可执行的预约更新"),
        "403 Forbidden" => ("forbidden", "签名或来源无效"),
        "503 Service Unavailable" => ("unavailable", "调度服务不可用"),
        _ => ("bad_request", "请求无效"),
    };
    serde_json::json!({"ok":false,"error":error,"message":message})
        .to_string()
        .into_bytes()
}
