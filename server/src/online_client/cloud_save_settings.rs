use super::{
    net::*,
    peer::{AdmissionOptions, Peer, pvz_online_peer_send},
};
use crate::http_wire::{connect, read_body_limited, read_http_head};
use serde::{Deserialize, Serialize};
use std::{
    ffi::c_char,
    fs,
    io::Write,
    path::{Path, PathBuf},
    sync::Mutex,
    time::Duration,
};
use tokio::io::{AsyncWriteExt, BufReader};
use url::Position;
use uuid::Uuid;

static LOCK: Mutex<()> = Mutex::new(());
static CACHED_UID: Mutex<Option<String>> = Mutex::new(None);
const MAX_PROFILE_SYNC_BYTES: usize = 65_536;
const PROFILE_SYNC_TIMEOUT: Duration = Duration::from_secs(6);

#[derive(Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
struct Settings {
    client_uid: String,
    cloud_save_key: Option<String>,
    last_profile_sync_at: i64,
    last_profile_revision: u64,
}
fn valid_key(key: &str) -> bool {
    !key.trim().is_empty() && key.len() <= 256 && !key.chars().any(char::is_control)
}
fn valid_uid(id: &str) -> bool {
    id.len() == 36
        && Uuid::parse_str(id)
            .is_ok_and(|u| u.get_version_num() == 4 && u.get_variant() == uuid::Variant::RFC4122)
}
fn access(
    dir: &Path,
    change: Option<Option<String>>,
    meta: Option<(i64, u64)>,
) -> Result<Settings, Code> {
    let _lock = LOCK.lock().map_err(|_| "CONFIG")?;
    if dir.as_os_str().is_empty() {
        return Err("CONFIG");
    }
    let file = dir.join("relay-cloud-save.json");
    let mut settings: Settings = match fs::read(&file) {
        Ok(bytes) if bytes.len() <= 4096 => {
            serde_json::from_slice(bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes))
                .map_err(|_| "CONFIG")?
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Settings::default(),
        _ => return Err("CONFIG"),
    };
    let create = settings.client_uid.is_empty();
    if create {
        settings.client_uid = Uuid::new_v4().to_string();
    }
    if let Some(ref key) = change {
        settings.cloud_save_key = key.clone();
    }
    if let Some((sync_at, revision)) = meta {
        settings.last_profile_sync_at = sync_at;
        settings.last_profile_revision = revision;
    }
    if !valid_uid(&settings.client_uid)
        || settings
            .cloud_save_key
            .as_deref()
            .is_some_and(|v| !valid_key(v))
    {
        return Err("CONFIG");
    }
    if create || change.is_some() || meta.is_some() {
        fs::create_dir_all(dir).map_err(|_| "CONFIG")?;
        let tmp = dir.join(format!(".relay-cloud-save-{}.tmp", Uuid::new_v4()));
        let mut options = fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        let mut f = options.open(&tmp).map_err(|_| "CONFIG")?;
        let store = (|| -> std::io::Result<()> {
            serde_json::to_writer_pretty(&mut f, &settings)?;
            f.write_all(b"\n")?;
            f.sync_all()?;
            drop(f);
            fs::rename(&tmp, file)
        })();
        if store.is_err() {
            let _ = fs::remove_file(tmp);
            return Err("CONFIG");
        }
    }
    if let Ok(mut cached) = CACHED_UID.lock() {
        *cached = Some(settings.client_uid.clone());
    }
    Ok(settings)
}

fn current_client_uid() -> String {
    if let Ok(mut cached) = CACHED_UID.lock() {
        if let Some(uid) = cached.as_ref() {
            return uid.clone();
        }
        let generated = Uuid::new_v4().to_string();
        *cached = Some(generated.clone());
        return generated;
    }
    Uuid::new_v4().to_string()
}
unsafe fn optional(p: *const c_char) -> Result<Option<String>, Code> {
    if p.is_null() {
        return Ok(None);
    }
    let s = unsafe { text_from_c(p) }?;
    Ok((!s.is_empty()).then(|| s.to_owned()))
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pvz_online_cloud_load(
    dir: *const c_char,
    out: *mut u8,
    len: usize,
) -> isize {
    let Ok(dir) = (unsafe { text_from_c(dir) }) else {
        return -1;
    };
    let Ok(settings) = access(Path::new(dir), None, None) else {
        return -1;
    };
    let data = serde_json::to_vec(&settings).unwrap();
    if out.is_null() || len < data.len() {
        return -2;
    }
    unsafe { std::ptr::copy_nonoverlapping(data.as_ptr(), out, data.len()) }
    data.len() as isize
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pvz_online_cloud_set_key(dir: *const c_char, key: *const c_char) -> bool {
    let (Ok(dir), Ok(key)) = (unsafe { text_from_c(dir) }, unsafe { optional(key) }) else {
        return false;
    };
    access(Path::new(dir), Some(key), None).is_ok()
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pvz_online_cloud_get_profile_meta(
    dir: *const c_char,
    out_sync_at: *mut i64,
    out_revision: *mut u64,
) -> bool {
    let Ok(dir) = (unsafe { text_from_c(dir) }) else {
        return false;
    };
    let Ok(settings) = access(Path::new(dir), None, None) else {
        return false;
    };
    if !out_sync_at.is_null() {
        unsafe { *out_sync_at = settings.last_profile_sync_at };
    }
    if !out_revision.is_null() {
        unsafe { *out_revision = settings.last_profile_revision };
    }
    true
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pvz_online_cloud_set_profile_meta(
    dir: *const c_char,
    sync_at: i64,
    revision: u64,
) -> bool {
    let Ok(dir) = (unsafe { text_from_c(dir) }) else {
        return false;
    };
    access(Path::new(dir), None, Some((sync_at, revision))).is_ok()
}

fn error_field(body: &[u8]) -> Option<String> {
    serde_json::from_slice::<serde_json::Value>(body)
        .ok()
        .and_then(|v| v.get("error").and_then(|e| e.as_str()).map(str::to_owned))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pvz_online_profile_sync_open(
    endpoint: *const EndpointInput,
    password: *const c_char,
    allow_insecure: bool,
    save_key: *const c_char,
    profile_json: *const c_char,
) -> *mut Query {
    let q = (|| {
        let address = unsafe { endpoint_from_c(endpoint, allow_insecure) }?;
        if !address.official() {
            return Err("PROFILE_SYNC_DISABLED");
        }
        let password = unsafe { password_from_c(password) }?;
        let key = unsafe { optional(save_key) }?
            .filter(|v| valid_key(v))
            .ok_or("INVALID_KEY")?;
        let raw_profile = unsafe { text_from_c(profile_json) }.map_err(|_| "INVALID_PAYLOAD")?;
        let profile: serde_json::Value =
            serde_json::from_str(raw_profile).map_err(|_| "INVALID_PAYLOAD")?;
        if !profile.is_object() {
            return Err("INVALID_PAYLOAD");
        }
        let client_uid = current_client_uid();
        let payload = serde_json::json!({
            "save_key": key,
            "client_uid": client_uid,
            "schema_version": 1,
            "profile": profile,
        });
        let data = serde_json::to_vec(&payload).map_err(|_| "INVALID_PAYLOAD")?;
        if data.len() > MAX_PROFILE_SYNC_BYTES {
            return Err("PAYLOAD_TOO_LARGE");
        }
        Query::spawn(async move {
            // The menu can request profile sync before the lobby has probed this node.
            if !address.capabilities().profile {
                fetch_health(&address, true).await?;
                if !address.capabilities().profile {
                    return Err("PROFILE_SYNC_DISABLED");
                }
            }
            let exchange = async {
                let mut stream = connect(&address.http)
                    .await
                    .map_err(|_| "NETWORK_ERROR")?;
                let host = &address.http[Position::BeforeHost..Position::AfterPort];
                let prefix = address.http.path().trim_end_matches('/');
                let mut head = format!(
                    "POST {prefix}/profile/sync HTTP/1.1\r\n\
                     Host: {host}\r\n\
                     Content-Type: application/json\r\n\
                     Content-Length: {}\r\n",
                    data.len()
                );
                if let Some(pw) = password.as_deref()
                    && !pw.is_empty()
                    && !pw.chars().any(char::is_control)
                {
                    head.push_str(&format!("X-Pvz-Server-Password: {pw}\r\n"));
                }
                head.push_str("Connection: close\r\n\r\n");
                stream
                    .write_all(head.as_bytes())
                    .await
                    .map_err(|_| "NETWORK_ERROR")?;
                stream
                    .write_all(&data)
                    .await
                    .map_err(|_| "NETWORK_ERROR")?;
                stream.flush().await.map_err(|_| "NETWORK_ERROR")?;
                let mut reader = BufReader::new(stream);
                let h = read_http_head(&mut reader)
                    .await
                    .map_err(|_| "NETWORK_ERROR")?;
                let body = read_body_limited(&mut reader, h.length, h.chunked, 256 * 1024)
                    .await
                    .map_err(|_| "NETWORK_ERROR")?;
                match h.status {
                    200 => {
                        let text = std::str::from_utf8(&body)
                            .map_err(|_| "NETWORK_ERROR")?
                            .trim();
                        Ok(format!("OK {text}\n"))
                    }
                    400 => Err("INVALID_PAYLOAD"),
                    401 => {
                        if error_field(&body).as_deref() == Some("server_password") {
                            Err("SERVER_PASSWORD")
                        } else {
                            Err("INVALID_KEY")
                        }
                    }
                    403 => {
                        if error_field(&body).as_deref() == Some("device_limit_exceeded") {
                            Err("DEVICE_LIMIT_EXCEEDED")
                        } else {
                            Err("BANNED")
                        }
                    }
                    413 => Err("PAYLOAD_TOO_LARGE"),
                    429 => {
                        if let Some(sec) = h
                            .retry_after
                            .as_deref()
                            .filter(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
                        {
                            Ok(format!("ERR RATE_LIMITED {sec}\n"))
                        } else {
                            Err("RATE_LIMITED")
                        }
                    }
                    503 => {
                        if error_field(&body).as_deref() == Some("profile_sync_disabled") {
                            Err("PROFILE_SYNC_DISABLED")
                        } else {
                            Err("NETWORK_ERROR")
                        }
                    }
                    504 => Err("TIMEOUT"),
                    _ => Err("NETWORK_ERROR"),
                }
            };
            tokio::time::timeout(PROFILE_SYNC_TIMEOUT, exchange)
                .await
                .unwrap_or(Err(TIMEOUT))
        })
    })();
    Box::into_raw(Box::new(q.unwrap_or_else(Query::failure)))
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pvz_online_cloud_auth_open(
    endpoint: *const EndpointInput,
    password: *const c_char,
    insecure: bool,
    key: *const c_char,
) -> *mut Query {
    let q = (|| {
        let address = unsafe { endpoint_from_c(endpoint, insecure) }?;
        if !address.capabilities().cloud {
            return Err("CLOUD_SAVE_DISABLED");
        }
        let password = unsafe { password_from_c(password) }?;
        let save_key = unsafe { optional(key) }?
            .filter(|v| valid_key(v))
            .ok_or("INVALID")?;
        Query::spawn(async move {
            let exchange = async {
                let (mut ws, _) = open_game(&address, password.as_deref(), true, None).await?;
                send(&mut ws, Request::CloudSaveAuth { save_key }).await?;
                match receive(&mut ws).await? {
                    Reply::CloudSaveAuthResult {
                        valid,
                        error,
                        max_slots,
                        slots,
                    } => {
                        let data = serde_json::json!({
                           "valid": valid, "error": error, "max_slots": max_slots, "slots": slots
                        });
                        Ok(data.to_string())
                    }
                    Reply::Error { code } => Ok(error_line(&code)),
                    _ => Err(INVALID_RESPONSE),
                }
            };
            tokio::time::timeout(Duration::from_secs(10), exchange)
                .await
                .unwrap_or(Err(TIMEOUT))
        })
    })();
    Box::into_raw(Box::new(q.unwrap_or_else(Query::failure)))
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pvz_online_create_room_ex(
    endpoint: *const EndpointInput,
    password: *const c_char,
    insecure: bool,
    cache: *const c_char,
    uid: *const c_char,
    key: *const c_char,
    slot: u8,
    code: *const c_char,
    allow_spectate: bool,
    use_qq_avatar: std::ffi::c_int,
    avatar_save_key: *const c_char,
) -> *mut Peer {
    let p = (|| {
        let address = unsafe { endpoint_from_c(endpoint, insecure) }?;
        let password = unsafe { password_from_c(password) }?;
        let cache = unsafe { optional(cache) }?.map(PathBuf::from);
        let use_qq = use_qq_avatar != 0;
        let avatar_key = unsafe { optional(avatar_save_key) }?.filter(|v| valid_key(v));
        let options = AdmissionOptions {
            uid: unsafe { optional(uid) }?,
            key: unsafe { optional(key) }?,
            slot: (slot != 0).then_some(slot),
            code: unsafe { optional(code) }?,
            allow_spectate,
            use_qq_avatar: use_qq && avatar_key.is_some(),
            avatar_save_key: avatar_key,
        };
        if options.uid.as_deref().is_some_and(|v| !valid_uid(v))
            || options.key.as_deref().is_some_and(|v| !valid_key(v))
            || options.key.is_some() != options.slot.is_some()
            || slot > 3
        {
            return Err("INVALID");
        }
        Peer::open(address, password, cache, options)
    })();
    Box::into_raw(Box::new(p.unwrap_or_else(Peer::failure)))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pvz_online_peer_send_avatar(
    peer: *mut Peer,
    avatar: u8,
    use_qq_avatar: std::ffi::c_int,
    avatar_save_key: *const c_char,
) -> bool {
    if avatar >= 5 {
        return false;
    }
    let use_qq = use_qq_avatar != 0;
    let key = {
        unsafe { optional(avatar_save_key) }
            .ok()
            .flatten()
            .filter(|v| valid_key(v) && !v.bytes().any(|b| b.is_ascii_whitespace()))
    };
    let line = match key {
        Some(k) => format!("AVATAR_QQ {avatar} {} {k}\n", u8::from(use_qq)),
        None => format!("AVATAR_QQ {avatar} 0 -\n"),
    };
    unsafe { pvz_online_peer_send(peer, line.as_ptr(), line.len()) }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pvz_online_loadout_ready(
    peer: *mut Peer,
    run: *const c_char,
    index: usize,
    seeds: *const i32,
    count: usize,
    used: bool,
    base: u8,
    bonus: i32,
) -> bool {
    let Ok(id) = (unsafe { text_from_c(run) }) else {
        return false;
    };
    if !valid_uid(id) || seeds.is_null() || !(1..=55).contains(&count) {
        return false;
    }
    let csv = unsafe { std::slice::from_raw_parts(seeds, count) }
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join(",");
    let line = format!(
        "LOADOUT_READY {id} {index} {csv} {} {base} {bonus}\n",
        u8::from(used)
    );
    unsafe { pvz_online_peer_send(peer, line.as_ptr(), line.len()) }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pvz_online_cloud_save_retry(peer: *mut Peer) -> bool {
    let line = b"CLOUD_SAVE_RETRY\n";
    unsafe { pvz_online_peer_send(peer, line.as_ptr(), line.len()) }
}

#[cfg(test)]
pub(crate) static UID_TEST_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

#[test]
fn separate_atomic_settings() {
    // access() also updates the process-wide UID used by profile-sync tests.
    let _uid_guard = UID_TEST_LOCK.blocking_lock();
    let dir = std::env::temp_dir().join(Uuid::new_v4().to_string());
    fs::create_dir(&dir).unwrap();
    let servers = dir.join("relay-servers.json");
    fs::write(&servers, b"unchanged").unwrap();
    let a = access(&dir, None, None).unwrap();
    assert!(valid_uid(&a.client_uid));
    let path = dir.join("relay-cloud-save.json");
    fs::write(&path, b"\xef\xbb\xbf{}").unwrap();
    let b = access(&dir, None, None).unwrap();
    assert_ne!(a.client_uid, b.client_uid);
    access(&dir, Some(Some("sample".into())), None).unwrap();
    let c = access(&dir, None, None).unwrap();
    assert_eq!(b.client_uid, c.client_uid);
    assert!(c.cloud_save_key.is_some());
    access(&dir, Some(None), None).unwrap();
    assert!(access(&dir, None, None).unwrap().cloud_save_key.is_none());
    assert_eq!(fs::read(&servers).unwrap(), b"unchanged");
    fs::remove_file(path).unwrap();
    fs::remove_file(servers).unwrap();
    fs::remove_dir(dir).unwrap();
}

#[cfg(test)]
#[tokio::test]
async fn forged_health_and_watch_cannot_obtain_cloud_credentials() {
    use futures_util::{SinkExt, StreamExt};
    use std::{ffi::CString, ptr};
    use tokio_tungstenite::tungstenite::Message;
    for (trusted, watching, want, expected) in [
        (false, false, true, false),
        (false, true, true, false),
        (true, true, false, false),
        (true, true, true, true),
        (true, false, false, true),
    ] {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = CString::new(format!("http://{}", listener.local_addr().unwrap())).unwrap();
        let input = if trusted {
            EndpointInput::test_official(url.as_ptr())
        } else {
            EndpointInput::test_local(url.as_ptr())
        };
        let address = unsafe { endpoint_from_c(&input, true) }.unwrap();
        assert_eq!(address.identity(watching, true, Some("sample".into())), (false, None));
        let server = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut buf = [0; 1024];
            tokio::io::AsyncReadExt::read(&mut stream, &mut buf).await.unwrap();
            let body = serde_json::json!({"status":"ok","protocol_version":VERSION,
                "requires_password":false,"spectate_enabled":true,"cloud_save_enabled":true,
                "profile_sync_enabled":true,"qq_avatar_enabled":true,"speedrun_leaderboard_enabled":true}).to_string();
            stream.write_all(format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{body}", body.len()).as_bytes()).await.unwrap();
            let mut ws = tokio_tungstenite::accept_async(listener.accept().await.unwrap().0).await.unwrap();
            ws.next().await.unwrap().unwrap();
            ws.send(Message::Text(serde_json::json!({"type":"hello","protocol_version":VERSION}).to_string().into())).await.unwrap();
            let frame = ws.next().await.unwrap().unwrap();
            let request: serde_json::Value = serde_json::from_str(frame.to_text().unwrap()).unwrap();
            assert_eq!(request.get("save_key").is_some(), expected);
            assert!(request.get("cloud_save_key").is_none());
            assert_eq!(request["want_qq_avatar"], trusted && want);
        });
        let result = fetch_health(&address, true).await.unwrap();
        assert!(result.starts_with("OK "));
        assert_eq!(address.capabilities().cloud, trusted);
        assert_eq!(address.capabilities().profile, trusted);
        assert!(address.capabilities().avatar);
        let peer = unsafe { pvz_online_create_room_ex(&input, ptr::null(), true, ptr::null(),
            ptr::null(), ptr::null(), 0, ptr::null(), true, i32::from(want), c"sample".as_ptr()) };
        let mode = if watching { "WATCH" } else { "JOIN" };
        let line = format!("{mode} {} room - player 1 41 - 0\n", crate::room_service::ROOM_HANDSHAKE_VERSION);
        assert!(unsafe { pvz_online_peer_send(peer, line.as_ptr(), line.len()) });
        tokio::time::timeout(Duration::from_secs(5), server).await.unwrap().unwrap();
        unsafe { super::peer::pvz_online_peer_free(peer) };
    }
}

#[cfg(test)]
#[tokio::test]
async fn ffi_bridges_create_options_and_extension_tail() {
    for want in [false, true] {
        check_admission(want).await;
    }
}

#[cfg(test)]
async fn check_admission(want: bool) {
    use super::peer::pvz_online_peer_free;
    use futures_util::{SinkExt, StreamExt};
    use std::{ffi::CString, ptr};
    use tokio_tungstenite::tungstenite::Message;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = CString::new(format!("http://{}", listener.local_addr().unwrap())).unwrap();
    let endpoint = EndpointInput::test_official(address.as_ptr());
    unsafe { endpoint_from_c(&endpoint, true) }.unwrap().remember(Capabilities {
        cloud: true, avatar: true, leaderboard: true, profile: false,
    });
    let uid = CString::new(Uuid::new_v4().to_string()).unwrap();
    let server = tokio::spawn(async move {
        let mut socket = tokio_tungstenite::accept_async(listener.accept().await.unwrap().0)
            .await
            .unwrap();
        let msg = socket.next().await.unwrap().unwrap();
        let hello: serde_json::Value = serde_json::from_str(msg.to_text().unwrap()).unwrap();
        assert_eq!(hello["protocol_version"], super::net::VERSION);
        socket
            .send(Message::Text(
                serde_json::json!({"type":"hello","protocol_version":super::net::VERSION,"join_resume_token":true})
                    .to_string()
                    .into(),
            ))
            .await
            .unwrap();
        let msg = socket.next().await.unwrap().unwrap();
        let admission: serde_json::Value = serde_json::from_str(msg.to_text().unwrap()).unwrap();
        assert_eq!(admission["client_uid"], hello["client_uid"]);
        assert_eq!(admission["type"], "create");
        assert_eq!(admission["allow_spectate"], false);
        assert_eq!(admission["cloud_save_slot"], 2);
        assert!(admission["cloud_save_key"] == "sample");
        assert_eq!(admission["resume_code"], "AAAA-BBBB");
        assert_eq!(admission["extensions"], serde_json::json!([123, 456]));
        assert_eq!(admission["want_qq_avatar"], want);
        assert_eq!(admission["save_key"], "sample");
    });
    let peer = unsafe {
        pvz_online_create_room_ex(
            &endpoint,
            ptr::null(),
            true,
            ptr::null(),
            uid.as_ptr(),
            c"sample".as_ptr(),
            2,
            c"AAAA-BBBB".as_ptr(),
            false,
            i32::from(want),
            c"sample".as_ptr(),
        )
    };
    let line = b"CREATE 4 2 41 - guest 0 41 ext=123,456\n";
    assert!(unsafe { pvz_online_peer_send(peer, line.as_ptr(), line.len()) });
    tokio::time::timeout(Duration::from_secs(4), server)
        .await
        .unwrap()
        .unwrap();
    unsafe { pvz_online_peer_free(peer) };
}
