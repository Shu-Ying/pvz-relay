use super::{config::Settings, serve};
use crate::online_client::{
    EndpointInput, UID_TEST_LOCK, pvz_online_cloud_get_profile_meta, pvz_online_cloud_load,
    pvz_online_cloud_set_profile_meta, pvz_online_profile_sync_open, pvz_online_query_free,
    pvz_online_query_open, pvz_online_query_poll,
};
use serde_json::{Value, json};
use std::{ffi::CString, fs, ptr, time::Duration};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::{TcpListener, TcpStream},
    sync::mpsc,
    time::{sleep, timeout},
};
use uuid::Uuid;

struct UpstreamReply {
    status: u16,
    delay_ms: u64,
    retry_after: Option<&'static str>,
    body: String,
}

async fn spawn_mock_upstream(
    replies: Vec<UpstreamReply>,
) -> (String, mpsc::UnboundedReceiver<Value>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let (tx, rx) = mpsc::unbounded_channel();
    tokio::spawn(async move {
        for reply in replies {
            let (socket, _) = listener.accept().await.unwrap();
            let mut reader = BufReader::new(socket);
            let mut line = String::new();
            reader.read_line(&mut line).await.unwrap();
            assert!(
                line.starts_with("POST /internal/pvz/profile/sync HTTP/1.1"),
                "unexpected request line: {line}"
            );
            let mut len = 0usize;
            let mut auth_ok = false;
            loop {
                line.clear();
                assert!(reader.read_line(&mut line).await.unwrap() > 0);
                if line == "\r\n" {
                    break;
                }
                if let Some(v) = line.strip_prefix("Content-Length: ") {
                    len = v.trim().parse().unwrap();
                }
                if line.trim() == "Authorization: Bearer test-bearer" {
                    auth_ok = true;
                }
            }
            assert!(auth_ok, "missing Bearer token");
            let mut body = vec![0u8; len];
            reader.read_exact(&mut body).await.unwrap();
            let parsed: Value = serde_json::from_slice(&body).unwrap();
            let _ = tx.send(parsed);
            tokio::spawn(async move {
                if reply.delay_ms > 0 {
                    sleep(Duration::from_millis(reply.delay_ms)).await;
                }
                let extra = reply
                    .retry_after
                    .map(|s| format!("Retry-After: {s}\r\n"))
                    .unwrap_or_default();
                let resp = format!(
                    "HTTP/1.1 {} Test\r\n{}Content-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    reply.status,
                    extra,
                    reply.body.len(),
                    reply.body
                );
                let _ = reader.into_inner().write_all(resp.as_bytes()).await;
            });
        }
    });
    (url, rx)
}

async fn spawn_online_server(
    upstream_url: &str,
    profile_sync_enabled: Option<bool>,
    timeout_ms: u64,
    server_password: Option<&str>,
) -> (String, tokio::task::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = format!("http://{}", listener.local_addr().unwrap());
    let mut cfg = json!({
        "cloud_save_enabled": true,
        "cloud_save_base_url": upstream_url,
        "cloud_save_bearer_token": "test-bearer",
        "cloud_save_timeout_ms": timeout_ms,
    });
    if let Some(enabled) = profile_sync_enabled {
        cfg["profile_sync_enabled"] = json!(enabled);
    }
    if let Some(pw) = server_password {
        cfg["server_password"] = json!(pw);
    }
    let settings = Settings::parse(cfg.to_string().as_bytes()).unwrap();
    let handle = tokio::spawn(async move {
        let _ = serve(listener, settings).await;
    });
    (addr, handle)
}

async fn poll_query_string(q: *mut crate::online_client::Query) -> String {
    let mut buf = vec![0u8; 64 * 1024];
    for _ in 0..400 {
        let n = unsafe { pvz_online_query_poll(q, buf.as_mut_ptr(), buf.len()) };
        if n > 0 {
            let s = String::from_utf8(buf[..n as usize].to_vec()).unwrap();
            unsafe { pvz_online_query_free(q) };
            return s;
        }
        assert_eq!(n, 0, "unexpected poll code {n}");
        sleep(Duration::from_millis(15)).await;
    }
    unsafe { pvz_online_query_free(q) };
    panic!("query poll timed out");
}

#[tokio::test]
async fn profile_sync_e2e_and_health_op4_and_64bit_roundtrip() {
    let _uid_guard = UID_TEST_LOCK.lock().await;
    // Load/create a persisted client_uid via pvz_online_cloud_load
    let dir = std::env::temp_dir().join(format!("pvz-prof-{}", Uuid::new_v4()));
    fs::create_dir(&dir).unwrap();
    let dir_c = CString::new(dir.to_str().unwrap()).unwrap();
    let mut load_buf = vec![0u8; 4096];
    let loaded_len = unsafe { pvz_online_cloud_load(dir_c.as_ptr(), load_buf.as_mut_ptr(), load_buf.len()) };
    assert!(loaded_len > 0);
    let loaded_json: Value = serde_json::from_slice(&load_buf[..loaded_len as usize]).unwrap();
    let expected_uid = loaded_json["client_uid"].as_str().unwrap().to_owned();

    let merged_reply = json!({
        "revision": 7,
        "changed": true,
        "updated_at": 1760000123,
        "device_count": 2,
        "max_devices": 5,
        "profile": {
            "plant_stars": {
                "peashooter": { "damageDealt": 5_000_000_000_u64, "zombiesKilled": 420 },
                "solar_sage": { "purifiedZombies": 1200 }
            },
            "custom_minigames": {
                "new_column": 3,
                "waterway_tracks": 2
            }
        }
    });
    let (upstream_url, mut calls) = spawn_mock_upstream(vec![UpstreamReply {
        status: 200,
        delay_ms: 0,
        retry_after: None,
        body: merged_reply.to_string(),
    }])
    .await;
    let (server_url, server_task) = spawn_online_server(&upstream_url, None, 3000, None).await;

    // Op 4 includes the optional leaderboard bit. Op 0 keeps the original four fields.
    let addr_c = CString::new(server_url.clone()).unwrap();
    let ep = EndpointInput::test_official(addr_c.as_ptr());
    let q4 = unsafe { pvz_online_query_open(&ep, ptr::null(), true, 4) };
    let h4 = poll_query_string(q4).await;
    let parts4: Vec<&str> = h4.split_ascii_whitespace().collect();
    assert_eq!(parts4.len(), 9, "op4 reply: {h4}");
    assert_eq!(parts4[0], "OK");
    assert_eq!(parts4[5], "1");
    assert_eq!(parts4[6], "1");
    assert_eq!(parts4[7], "1");
    assert_eq!(parts4[8], "1");

    let q0 = unsafe { pvz_online_query_open(&ep, ptr::null(), true, 0) };
    let h0 = poll_query_string(q0).await;
    let parts0: Vec<&str> = h0.split_ascii_whitespace().collect();
    assert_eq!(parts0.len(), 5, "op0 reply: {h0}");

    // Run profile sync through online_client FFI -> online_server -> mock upstream
    let profile_c = CString::new(
        json!({
            "plant_stars": { "peashooter": { "damageDealt": 5_000_000_000_u64 },
                "solar_sage": { "purifiedZombies": 320 } },
            "custom_minigames": { "waterway_tracks": 2 }
        })
        .to_string(),
    )
    .unwrap();
    let key_c = CString::new("sample-sync-key").unwrap();
    let q = unsafe {
        pvz_online_profile_sync_open(&ep, ptr::null(), true, key_c.as_ptr(), profile_c.as_ptr())
    };
    let reply = poll_query_string(q).await;
    assert!(reply.starts_with("OK "), "unexpected reply: {reply}");
    let out: Value = serde_json::from_str(reply[3..].trim()).unwrap();
    assert_eq!(out["revision"], 7);
    assert_eq!(out["profile"]["plant_stars"]["solar_sage"]["purifiedZombies"], 1200);
    assert_eq!(
        out["profile"]["plant_stars"]["peashooter"]["damageDealt"].as_u64(),
        Some(5_000_000_000_u64)
    );
    assert_eq!(out["profile"]["custom_minigames"]["waterway_tracks"], 2);

    // Confirm upstream received auto-injected client_uid and schema_version=1
    let forwarded = timeout(Duration::from_secs(2), calls.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(forwarded["save_key"], "sample-sync-key");
    assert_eq!(forwarded["client_uid"], expected_uid);
    assert_eq!(forwarded["schema_version"], 1);
    assert_eq!(forwarded["profile"]["plant_stars"]["solar_sage"]["purifiedZombies"], 320);
    assert_eq!(
        forwarded["profile"]["plant_stars"]["peashooter"]["damageDealt"].as_u64(),
        Some(5_000_000_000_u64)
    );

    server_task.abort();
    let _ = fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn profile_sync_error_status_mapping_and_timeout_and_disabled() {
    let (upstream_url, _calls) = spawn_mock_upstream(vec![
        UpstreamReply {
            status: 401,
            delay_ms: 0,
            retry_after: None,
            body: r#"{"error":"invalid_key"}"#.into(),
        },
        UpstreamReply {
            status: 403,
            delay_ms: 0,
            retry_after: None,
            body: r#"{"error":"banned"}"#.into(),
        },
        UpstreamReply {
            status: 403,
            delay_ms: 0,
            retry_after: None,
            body: r#"{"error":"device_limit_exceeded"}"#.into(),
        },
        UpstreamReply {
            status: 429,
            delay_ms: 0,
            retry_after: Some("45"),
            body: r#"{"error":"rate_limited"}"#.into(),
        },
        UpstreamReply {
            status: 200,
            delay_ms: 400,
            retry_after: None,
            body: r#"{"revision":1}"#.into(),
        },
    ])
    .await;
    // Set upstream timeout to 150ms so the 400ms delay triggers 504 -> TIMEOUT
    let (server_url, server_task) = spawn_online_server(&upstream_url, Some(true), 150, None).await;
    let addr_c = CString::new(server_url.clone()).unwrap();
    let ep = EndpointInput::test_official(addr_c.as_ptr());
    let probe = unsafe { pvz_online_query_open(&ep, ptr::null(), true, 4) };
    assert!(poll_query_string(probe).await.starts_with("OK "));
    let key_c = CString::new("sample-key").unwrap();
    let prof_c = CString::new(r#"{"plant_stars":{}}"#).unwrap();

    for expected in [
        "ERR INVALID_KEY\n",
        "ERR BANNED\n",
        "ERR DEVICE_LIMIT_EXCEEDED\n",
        "ERR RATE_LIMITED 45\n",
        "ERR TIMEOUT\n",
    ] {
        let q = unsafe {
            pvz_online_profile_sync_open(&ep, ptr::null(), true, key_c.as_ptr(), prof_c.as_ptr())
        };
        assert_eq!(poll_query_string(q).await, expected);
    }

    // 413 Payload Too Large: both client pre-check and direct HTTP POST to online_server
    let huge = format!(r#"{{"pad":"{}"}}"#, "x".repeat(66_000));
    let huge_c = CString::new(huge.clone()).unwrap();
    let q_huge = unsafe {
        pvz_online_profile_sync_open(&ep, ptr::null(), true, key_c.as_ptr(), huge_c.as_ptr())
    };
    assert_eq!(poll_query_string(q_huge).await, "ERR PAYLOAD_TOO_LARGE\n");

    let host_port = server_url.strip_prefix("http://").unwrap();
    let mut raw = TcpStream::connect(host_port).await.unwrap();
    let req = format!(
        "POST /profile/sync HTTP/1.1\r\nHost: {host_port}\r\nContent-Type: application/json\r\nContent-Length: 65537\r\nConnection: close\r\n\r\n"
    );
    raw.write_all(req.as_bytes()).await.unwrap();
    let mut resp_bytes = Vec::new();
    raw.read_to_end(&mut resp_bytes).await.unwrap();
    let resp_text = String::from_utf8_lossy(&resp_bytes);
    assert!(resp_text.starts_with("HTTP/1.1 413 Payload Too Large"), "{resp_text}");
    assert!(resp_text.contains("payload_too_large"), "{resp_text}");

    server_task.abort();

    // profile_sync_enabled == false -> 503 PROFILE_SYNC_DISABLED & health op 4 reports 1 0
    let (disabled_url, disabled_task) =
        spawn_online_server(&upstream_url, Some(false), 1000, None).await;
    let dis_c = CString::new(disabled_url).unwrap();
    let dis_ep = EndpointInput::test_official(dis_c.as_ptr());
    let q_dis = unsafe {
        pvz_online_profile_sync_open(&dis_ep, ptr::null(), true, key_c.as_ptr(), prof_c.as_ptr())
    };
    assert_eq!(poll_query_string(q_dis).await, "ERR PROFILE_SYNC_DISABLED\n");

    let q_h4 = unsafe { pvz_online_query_open(&dis_ep, ptr::null(), true, 4) };
    let h4 = poll_query_string(q_h4).await;
    let parts: Vec<&str> = h4.split_ascii_whitespace().collect();
    assert_eq!(parts[5], "1");
    assert_eq!(parts[6], "0");
    disabled_task.abort();
}

#[tokio::test]
async fn profile_sync_large_24kb_response_retains_buffer_on_minus_two() {
    let large_body = json!({
        "revision": 9,
        "changed": true,
        "updated_at": 1760000999,
        "device_count": 1,
        "max_devices": 5,
        "profile": {
            "plant_stars": {
                "sunflower": { "sunProduced": 999999 },
                "blob": "a".repeat(24 * 1024)
            }
        }
    })
    .to_string();
    assert!(large_body.len() > 24 * 1024);

    let (upstream_url, _calls) = spawn_mock_upstream(vec![UpstreamReply {
        status: 200,
        delay_ms: 0,
        retry_after: None,
        body: large_body.clone(),
    }])
    .await;
    let (server_url, server_task) = spawn_online_server(&upstream_url, Some(true), 3000, None).await;
    let addr_c = CString::new(server_url).unwrap();
    let ep = EndpointInput::test_official(addr_c.as_ptr());
    let probe = unsafe { pvz_online_query_open(&ep, ptr::null(), true, 4) };
    assert!(poll_query_string(probe).await.starts_with("OK "));
    let key_c = CString::new("sample-key").unwrap();
    let prof_c = CString::new(r#"{"plant_stars":{}}"#).unwrap();

    let q = unsafe {
        pvz_online_profile_sync_open(&ep, ptr::null(), true, key_c.as_ptr(), prof_c.as_ptr())
    };
    // First poll with 1 KB buffer -> must eventually return -2 without discarding result
    let mut small = vec![0u8; 1024];
    let mut got_minus_two = false;
    for _ in 0..200 {
        let n = unsafe { pvz_online_query_poll(q, small.as_mut_ptr(), small.len()) };
        if n == -2 {
            got_minus_two = true;
            break;
        }
        assert_eq!(n, 0, "unexpected code before -2: {n}");
        sleep(Duration::from_millis(15)).await;
    }
    assert!(got_minus_two, "expected -2 for 1 KB buffer on 24 KB payload");

    // Re-poll with 32 KB buffer -> must return complete OK {...}\n
    let mut big = vec![0u8; 32 * 1024];
    let n = unsafe { pvz_online_query_poll(q, big.as_mut_ptr(), big.len()) };
    assert!(n > 24 * 1024, "expected full payload, got {n}");
    let text = String::from_utf8(big[..n as usize].to_vec()).unwrap();
    assert_eq!(text, format!("OK {large_body}\n"));
    unsafe { pvz_online_query_free(q) };
    server_task.abort();
}

#[tokio::test]
async fn legacy_cloud_save_json_deserializes_and_profile_meta_persists() {
    let _uid_guard = UID_TEST_LOCK.lock().await;
    let dir = std::env::temp_dir().join(format!("pvz-legacy-meta-{}", Uuid::new_v4()));
    fs::create_dir(&dir).unwrap();
    let uid = Uuid::new_v4().to_string();
    let legacy = format!(r#"{{"client_uid":"{uid}","cloud_save_key":"legacy-k"}}"#);
    fs::write(dir.join("relay-cloud-save.json"), legacy.as_bytes()).unwrap();

    let dir_c = CString::new(dir.to_str().unwrap()).unwrap();
    let mut sync_at: i64 = -1;
    let mut rev: u64 = 99;
    assert!(unsafe { pvz_online_cloud_get_profile_meta(dir_c.as_ptr(), &mut sync_at, &mut rev) });
    assert_eq!(sync_at, 0);
    assert_eq!(rev, 0);

    assert!(unsafe { pvz_online_cloud_set_profile_meta(dir_c.as_ptr(), 1760001234, 12) });
    assert!(unsafe { pvz_online_cloud_get_profile_meta(dir_c.as_ptr(), &mut sync_at, &mut rev) });
    assert_eq!(sync_at, 1760001234);
    assert_eq!(rev, 12);

    // Ensure client_uid and cloud_save_key were preserved intact
    let mut buf = vec![0u8; 4096];
    let n = unsafe { pvz_online_cloud_load(dir_c.as_ptr(), buf.as_mut_ptr(), buf.len()) };
    assert!(n > 0);
    let parsed: Value = serde_json::from_slice(&buf[..n as usize]).unwrap();
    assert_eq!(parsed["client_uid"], uid);
    assert_eq!(parsed["cloud_save_key"], "legacy-k");
    assert_eq!(parsed["last_profile_sync_at"], 1760001234);
    assert_eq!(parsed["last_profile_revision"], 12);

    let _ = fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn profile_sync_quick_chat_passthrough_and_legacy_fallback() {
    let _uid_guard = UID_TEST_LOCK.lock().await;
    let dir = std::env::temp_dir().join(format!("pvz-prof-qc-{}", Uuid::new_v4()));
    fs::create_dir(&dir).unwrap();
    let dir_c = CString::new(dir.to_str().unwrap()).unwrap();
    let mut load_buf = vec![0u8; 4096];
    assert!(unsafe { pvz_online_cloud_load(dir_c.as_ptr(), load_buf.as_mut_ptr(), load_buf.len()) } > 0);

    let merged_qc_reply = json!({
        "revision": 9,
        "changed": true,
        "updated_at": 1760000900,
        "device_count": 2,
        "max_devices": 5,
        "profile": {
            "plant_stars": {},
            "custom_minigames": {},
            "quick_chat": {
                "updated_at": 1760000900000_i64,
                "items": ["缺阳光！", "小心这路！", "准备催波"]
            }
        }
    });
    let legacy_reply = json!({
        "revision": 10,
        "changed": false,
        "updated_at": 1760000901,
        "device_count": 2,
        "max_devices": 5,
        "profile": {
            "plant_stars": {},
            "custom_minigames": {}
        }
    });

    let (upstream_url, mut calls) = spawn_mock_upstream(vec![
        UpstreamReply {
            status: 200,
            delay_ms: 0,
            retry_after: None,
            body: merged_qc_reply.to_string(),
        },
        UpstreamReply {
            status: 200,
            delay_ms: 0,
            retry_after: None,
            body: legacy_reply.to_string(),
        },
    ])
    .await;
    let (server_url, server_task) = spawn_online_server(&upstream_url, None, 3000, None).await;
    let addr_c = CString::new(server_url).unwrap();
    let ep = EndpointInput::test_official(addr_c.as_ptr());
    let key_c = CString::new("sample-qc-key").unwrap();

    // 1. Upload & receive quick_chat with UTF-8 Chinese phrases
    let prof_qc = CString::new(
        json!({
            "plant_stars": {},
            "custom_minigames": {},
            "quick_chat": {
                "updated_at": 1760000500000_i64,
                "items": ["缺阳光！", "小心这路！"]
            }
        })
        .to_string(),
    )
    .unwrap();
    let q1 = unsafe {
        pvz_online_profile_sync_open(&ep, ptr::null(), true, key_c.as_ptr(), prof_qc.as_ptr())
    };
    let r1 = poll_query_string(q1).await;
    assert!(r1.starts_with("OK "), "unexpected r1: {r1}");
    let out1: Value = serde_json::from_str(r1[3..].trim()).unwrap();
    assert_eq!(out1["profile"]["quick_chat"]["updated_at"], 1760000900000_i64);
    assert_eq!(
        out1["profile"]["quick_chat"]["items"],
        json!(["缺阳光！", "小心这路！", "准备催波"])
    );
    let fwd1 = timeout(Duration::from_secs(2), calls.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(fwd1["profile"]["quick_chat"]["updated_at"], 1760000500000_i64);
    assert_eq!(
        fwd1["profile"]["quick_chat"]["items"],
        json!(["缺阳光！", "小心这路！"])
    );

    // 2. Pull-only {updated_at: 0, items: []} against legacy upstream omitting quick_chat
    let prof_pull = CString::new(
        json!({
            "plant_stars": {},
            "custom_minigames": {},
            "quick_chat": {
                "updated_at": 0,
                "items": []
            }
        })
        .to_string(),
    )
    .unwrap();
    let q2 = unsafe {
        pvz_online_profile_sync_open(&ep, ptr::null(), true, key_c.as_ptr(), prof_pull.as_ptr())
    };
    let r2 = poll_query_string(q2).await;
    assert!(r2.starts_with("OK "), "unexpected r2: {r2}");
    let out2: Value = serde_json::from_str(r2[3..].trim()).unwrap();
    assert!(out2["profile"].get("quick_chat").is_none());
    let fwd2 = timeout(Duration::from_secs(2), calls.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(fwd2["profile"]["quick_chat"]["updated_at"], 0);
    assert_eq!(fwd2["profile"]["quick_chat"]["items"], json!([]));

    server_task.abort();
    let _ = fs::remove_dir_all(&dir);
}
