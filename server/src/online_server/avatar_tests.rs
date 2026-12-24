use std::{
    ffi::{CStr, CString},
    net::SocketAddr,
    ptr,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use futures_util::{SinkExt, StreamExt};
use ring::hmac;
use serde_json::{Value, json};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::{TcpListener, TcpStream},
    time::{sleep, timeout},
};
use tokio_tungstenite::{connect_async, tungstenite::Message};

use super::{config::Settings, maintenance::sha256, protocol::VERSION};
use crate::online_client::{
    pvz_online_announce_fetch_open, pvz_online_avatar_fetch_free, pvz_online_avatar_fetch_open,
    pvz_online_avatar_fetch_poll, pvz_online_query_free, pvz_online_query_poll,
};

const VALID_PNG: &[u8] = b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR\x00\x00\x00\x01";
const TEST_TOKEN: &str = "tok_0123456789abcdef";

async fn http_raw(addr: SocketAddr, req: &[u8]) -> (u16, String, Vec<u8>) {
    let mut s = TcpStream::connect(addr).await.unwrap();
    s.write_all(req).await.unwrap();
    let mut buf = Vec::new();
    timeout(Duration::from_secs(4), s.read_to_end(&mut buf))
        .await
        .unwrap()
        .unwrap();
    let split = buf.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
    let head = String::from_utf8_lossy(&buf[..split]).into_owned();
    let status = head
        .lines()
        .next()
        .unwrap()
        .split_ascii_whitespace()
        .nth(1)
        .unwrap()
        .parse::<u16>()
        .unwrap();
    (status, head, buf[split + 4..].to_vec())
}

async fn read_http_request(stream: &mut TcpStream) -> (String, String, Vec<u8>) {
    let mut reader = BufReader::new(stream);
    let mut first = String::new();
    reader.read_line(&mut first).await.unwrap();
    let mut parts = first.split_ascii_whitespace();
    let method = parts.next().unwrap_or("").to_owned();
    let path = parts.next().unwrap_or("").to_owned();
    let mut content_len = 0usize;
    loop {
        let mut line = String::new();
        reader.read_line(&mut line).await.unwrap();
        if line == "\r\n" || line.is_empty() {
            break;
        }
        if let Some((k, v)) = line.split_once(':')
            && k.eq_ignore_ascii_case("Content-Length")
        {
            content_len = v.trim().parse().unwrap_or(0);
        }
    }
    let mut body = vec![0u8; content_len];
    if content_len > 0 {
        reader.read_exact(&mut body).await.unwrap();
    }
    (method, path, body)
}

#[tokio::test]
async fn avatar_bind_degrade_proxy_cache_singleflight_evict_and_ffi() {
    // Mock pvz_ops upstream
    let upstream_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let upstream_addr = upstream_listener.local_addr().unwrap();
    let avatar_hits = Arc::new(AtomicUsize::new(0));
    let avatar_hits_bg = Arc::clone(&avatar_hits);
    let upstream_task = tokio::spawn(async move {
        loop {
            let Ok((mut sock, _)) = upstream_listener.accept().await else {
                break;
            };
            let hits = Arc::clone(&avatar_hits_bg);
            tokio::spawn(async move {
                let (method, path, body) = read_http_request(&mut sock).await;
                if method == "POST" && path == "/internal/pvz/avatar/bind" {
                    let v: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
                    match v["save_key"].as_str() {
                        Some("good-key") => {
                            let resp = json!({"avatar_token": TEST_TOKEN, "avatar_rev": 3}).to_string();
                            let _ = sock
                                .write_all(
                                    format!(
                                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{resp}",
                                        resp.len()
                                    )
                                    .as_bytes(),
                                )
                                .await;
                        }
                        Some("forbidden-key") => {
                            let _ = sock
                                .write_all(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                                .await;
                        }
                        Some("slow-key") => {
                            sleep(Duration::from_millis(1800)).await;
                        }
                        _ => {
                            let _ = sock
                                .write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                                .await;
                        }
                    }
                } else if method == "GET" && path == format!("/internal/pvz/avatar/{TEST_TOKEN}") {
                    hits.fetch_add(1, Ordering::SeqCst);
                    sleep(Duration::from_millis(80)).await;
                    let header = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: image/png\r\nETag: \"rev-3\"\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        VALID_PNG.len()
                    );
                    let _ = sock.write_all(header.as_bytes()).await;
                    let _ = sock.write_all(VALID_PNG).await;
                } else if method == "GET" && path == "/internal/pvz/avatar/missing_token_12345" {
                    hits.fetch_add(1, Ordering::SeqCst);
                    let _ = sock
                        .write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                        .await;
                } else {
                    let _ = sock
                        .write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                        .await;
                }
            });
        }
    });

    let server_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let server_addr = server_listener.local_addr().unwrap();
    let cfg = json!({
        "cloud_save_enabled": true,
        "qq_avatar_enabled": true,
        "avatar_cache_max_entries": 2,
        "avatar_cache_max_bytes": 1024,
        "avatar_cache_ttl_sec": 60,
        "cloud_save_base_url": format!("http://{upstream_addr}"),
        "cloud_save_bearer_token": "secret-token",
        "max_rooms": 4
    });
    let settings = Settings::parse(cfg.to_string().as_bytes()).unwrap();
    let server_task = tokio::spawn(super::serve(server_listener, settings));

    // 1. Connect host with valid key -> receives avatar_token + avatar_rev in SYNC
    let ws_url = format!("ws://{server_addr}/game");
    let (mut ws, _) = connect_async(&ws_url).await.unwrap();
    ws.send(Message::Text(
        json!({"type": "hello", "protocol_version": VERSION})
            .to_string()
            .into(),
    ))
    .await
    .unwrap();
    let hello: Value = serde_json::from_str(ws.next().await.unwrap().unwrap().to_text().unwrap()).unwrap();
    assert_eq!(hello["protocol_version"], VERSION);

    ws.send(Message::Text(
        json!({
            "type": "create",
            "capacity": 2,
            "difficulty": 0,
            "name_hex": "41",
            "identity": "host-id",
            "avatar": 1,
            "player_name_hex": "41",
            "want_qq_avatar": true,
            "save_key": "good-key"
        })
        .to_string()
        .into(),
    ))
    .await
    .unwrap();
    let joined: Value = serde_json::from_str(ws.next().await.unwrap().unwrap().to_text().unwrap()).unwrap();
    let room_id = joined["room_id"].as_str().unwrap().to_owned();

    ws.send(Message::Text(json!({"type": "command", "line": "SYNC"}).to_string().into()))
        .await
        .unwrap();
    let sync: Value = serde_json::from_str(ws.next().await.unwrap().unwrap().to_text().unwrap()).unwrap();
    let sync_text = sync["text"].as_str().unwrap();
    assert!(
        sync_text.contains(&format!(" {TEST_TOKEN} 3\n")),
        "expected avatar token & rev in MEMBER line, got: {sync_text}"
    );

    // 2. Guest joins with 403 key -> succeeds and degrades to "- 0"
    let (mut guest, _) = connect_async(&ws_url).await.unwrap();
    guest
        .send(Message::Text(
            json!({"type": "hello", "protocol_version": VERSION})
                .to_string()
                .into(),
        ))
        .await
        .unwrap();
    let _ = guest.next().await;
    guest
        .send(Message::Text(
            json!({
                "type": "join",
                "room_id": room_id,
                "identity": "guest-id",
                "avatar": 2,
                "player_name_hex": "42",
                "want_qq_avatar": true,
                "save_key": "forbidden-key"
            })
            .to_string()
            .into(),
        ))
        .await
        .unwrap();
    let g_joined: Value = serde_json::from_str(guest.next().await.unwrap().unwrap().to_text().unwrap()).unwrap();
    assert_eq!(g_joined["type"], "joined");
    guest
        .send(Message::Text(json!({"type": "command", "line": "SYNC"}).to_string().into()))
        .await
        .unwrap();
    let g_sync: Value = serde_json::from_str(guest.next().await.unwrap().unwrap().to_text().unwrap()).unwrap();
    assert!(g_sync["text"].as_str().unwrap().contains(" - 0\n"));

    // 3. Invalid token -> 400
    let (st_bad, _, _) = http_raw(server_addr, b"GET /avatar/short HTTP/1.1\r\nHost: localhost\r\n\r\n").await;
    assert_eq!(st_bad, 400);

    // 4. Singleflight: 4 concurrent requests hit upstream only once!
    let sf_req = format!("GET /avatar/{TEST_TOKEN}?rev=3 HTTP/1.1\r\nHost: localhost\r\n\r\n");
    let futs = (0..4).map(|_| http_raw(server_addr, sf_req.as_bytes()));
    let results = futures_util::future::join_all(futs).await;
    for (st, head, body) in &results {
        assert_eq!(*st, 200);
        assert!(head.contains("Content-Type: image/png"));
        assert_eq!(body.as_slice(), VALID_PNG);
    }
    assert_eq!(avatar_hits.load(Ordering::SeqCst), 1);

    // 5. Conditional If-None-Match -> 304 Not Modified without hitting upstream
    let (st_304, _, body_304) = http_raw(
        server_addr,
        format!("GET /avatar/{TEST_TOKEN}?rev=3 HTTP/1.1\r\nHost: localhost\r\nIf-None-Match: \"rev-3\"\r\n\r\n").as_bytes(),
    )
    .await;
    assert_eq!(st_304, 304);
    assert!(body_304.is_empty());
    assert_eq!(avatar_hits.load(Ordering::SeqCst), 1);

    // 6. Negative cache on 404: 2 requests -> only 1 upstream hit
    let before = avatar_hits.load(Ordering::SeqCst);
    let (st1, _, _) = http_raw(
        server_addr,
        b"GET /avatar/missing_token_12345 HTTP/1.1\r\nHost: localhost\r\n\r\n",
    )
    .await;
    let (st2, _, _) = http_raw(
        server_addr,
        b"GET /avatar/missing_token_12345 HTTP/1.1\r\nHost: localhost\r\n\r\n",
    )
    .await;
    assert_eq!(st1, 404);
    assert_eq!(st2, 404);
    assert_eq!(avatar_hits.load(Ordering::SeqCst), before + 1);

    // 7. Binary avatar FFI: test -2 buffer too small retention + 200 success + 304
    let ep_c = CString::new(format!("http://{server_addr}")).unwrap();
    let tok_c = CString::new(TEST_TOKEN).unwrap();
    let h = unsafe {
        pvz_online_avatar_fetch_open(ep_c.as_ptr(), ptr::null(), 1, tok_c.as_ptr(), 3, ptr::null())
    };
    assert_ne!(h, 0);
    let mut http_st = 0;
    let mut etag = [0i8; 64];
    let mut small = [0u8; 4];
    let mut out_len = 0usize;
    let rc_small = loop {
        let rc = unsafe {
            pvz_online_avatar_fetch_poll(
                h,
                &mut http_st,
                etag.as_mut_ptr(),
                etag.len(),
                small.as_mut_ptr(),
                small.len(),
                &mut out_len,
            )
        };
        if rc != 0 {
            break rc;
        }
        sleep(Duration::from_millis(10)).await;
    };
    assert_eq!(rc_small, -2);
    assert_eq!(out_len, VALID_PNG.len());
    let mut full = vec![0u8; out_len];
    let rc_ok = unsafe {
        pvz_online_avatar_fetch_poll(
            h,
            &mut http_st,
            etag.as_mut_ptr(),
            etag.len(),
            full.as_mut_ptr(),
            full.len(),
            &mut out_len,
        )
    };
    assert_eq!(rc_ok, 1);
    assert_eq!(http_st, 200);
    assert_eq!(full.as_slice(), VALID_PNG);
    let etag_str = unsafe { CStr::from_ptr(etag.as_ptr()) }.to_str().unwrap();
    assert_eq!(etag_str, "\"rev-3\"");
    pvz_online_avatar_fetch_free(h);

    // 8. POST /admin/avatar/evict clears cache (inserts 403 neg cache) AND clears active room member
    let secret = "0123456789abcdef0123456789abcdef";
    unsafe {
        std::env::set_var("PVZ_SHARED_SECRET", secret);
        std::env::remove_var("PVZ_ADMIN_IPS");
    }
    let evict_body = json!({"avatar_token": TEST_TOKEN}).to_string();
    let ts = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs();
    let sig_input = format!("{ts}\nPOST\n/admin/avatar/evict\n{}", sha256(evict_body.as_bytes()));
    let key = hmac::Key::new(hmac::HMAC_SHA256, secret.as_bytes());
    let sig_hex: String = hmac::sign(&key, sig_input.as_bytes())
        .as_ref()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    let evict_req = format!(
        "POST /admin/avatar/evict HTTP/1.1\r\nHost: localhost\r\nX-PVZ-Timestamp: {ts}\r\nX-PVZ-Signature: {sig_hex}\r\nContent-Length: {}\r\n\r\n{evict_body}",
        evict_body.len()
    );
    let (ev_st, _, ev_resp_bytes) = http_raw(server_addr, evict_req.as_bytes()).await;
    assert_eq!(ev_st, 200);
    let ev_json: Value = serde_json::from_slice(&ev_resp_bytes).unwrap();
    assert_eq!(ev_json["ok"], true);
    assert_eq!(ev_json["evicted_cache"], true);
    assert_eq!(ev_json["cleared_members"], 1);

    // Subsequent GET /avatar/{token} returns 403 from negative cache!
    let (st_after_evict, _, _) = http_raw(
        server_addr,
        format!("GET /avatar/{TEST_TOKEN} HTTP/1.1\r\nHost: localhost\r\n\r\n").as_bytes(),
    )
    .await;
    assert_eq!(st_after_evict, 403);

    // Host SYNC immediately shows "- 0" instead of TEST_TOKEN!
    ws.send(Message::Text(json!({"type": "command", "line": "SYNC"}).to_string().into()))
        .await
        .unwrap();
    let sync_after: Value = serde_json::from_str(ws.next().await.unwrap().unwrap().to_text().unwrap()).unwrap();
    assert!(!sync_after["text"].as_str().unwrap().contains(TEST_TOKEN));

    // 9. Rate limit (burst 30 -> subsequent request returns 429)
    let mut got_429 = false;
    for _ in 0..35 {
        let (st, _, _) = http_raw(
            server_addr,
            format!("GET /avatar/{TEST_TOKEN} HTTP/1.1\r\nHost: localhost\r\n\r\n").as_bytes(),
        )
        .await;
        if st == 429 {
            got_429 = true;
            break;
        }
    }
    assert!(got_429, "expected 429 after exceeding per-IP burst");

    // 10. Announce fetch FFI test
    let ann_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let ann_addr = ann_listener.local_addr().unwrap();
    let ann_task = tokio::spawn(async move {
        let (mut s, _) = ann_listener.accept().await.unwrap();
        let _ = read_http_request(&mut s).await;
        let payload = r#"{"schema_version":1,"id":"ann-1","level":"info","active":true,"text":"Hello!"}"#;
        let _ = s
            .write_all(
                format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{payload}",
                    payload.len()
                )
                .as_bytes(),
            )
            .await;
    });
    let ann_url = CString::new(format!("http://{ann_addr}/announce.json")).unwrap();
    let q = unsafe { pvz_online_announce_fetch_open(ann_url.as_ptr()) };
    let mut buf = vec![0u8; 4096];
    let n = loop {
        let r = unsafe { pvz_online_query_poll(q, buf.as_mut_ptr(), buf.len()) };
        if r != 0 {
            break r;
        }
        sleep(Duration::from_millis(10)).await;
    };
    unsafe { pvz_online_query_free(q) };
    assert!(n > 0);
    let reply = std::str::from_utf8(&buf[..n as usize]).unwrap();
    assert!(reply.starts_with("OK\n"));
    assert!(reply.contains("\"ann-1\""));

    ann_task.abort();
    server_task.abort();
    upstream_task.abort();
}

#[test]
fn lan_v37_sync_lines_omit_qq_avatar_fields() {
    use crate::room_service::{MemberProfile, RoomAdmission, RoomSettings, RoomState};
    let settings = RoomSettings::parse(&["2", "0", "27015", "41", "-"]).unwrap();
    let now = std::time::Instant::now();
    let mut state = RoomState::new("lan-room".into(), settings, now);
    state
        .admit(
            1,
            RoomAdmission::Host(MemberProfile {
                extensions: &[],
                key: "k1",
                identity: "id1",
                avatar: "0",
                name_hex: "41",
                sunflower_trophy: 0,
            }),
            now,
        )
        .unwrap();
    let sync = state.command(1, &["SYNC"], now);
    let member_line = sync.lines().find(|l| l.starts_with("MEMBER ")).unwrap();
    assert!(
        member_line.ends_with("SEAT_MODIFIERS 1 1 0 0"),
        "LAN MEMBER line must not contain qq avatar tail: {member_line}"
    );
}
