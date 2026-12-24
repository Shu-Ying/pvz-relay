use super::super::protocol::Reply;
use super::*;
use crate::room_service::cloud_save::tests::{defeat, first_win, sample};
use serde_json::{Value, json};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::TcpListener,
    sync::mpsc,
    time::{sleep, timeout},
};

struct Call {
    method: String,
    path: String,
    data: Value,
}
struct Mock {
    client: Client,
    calls: mpsc::UnboundedReceiver<Call>,
}
impl Mock {
    async fn new(replies: Vec<(u16, u64, Value)>, limit: u64) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let (tx, calls) = mpsc::unbounded_channel();
        tokio::spawn(async move {
            for (status, delay, body) in replies {
                let (socket, _) = listener.accept().await.unwrap();
                let mut reader = BufReader::new(socket);
                let mut line = String::new();
                reader.read_line(&mut line).await.unwrap();
                let mut parts = line.split_ascii_whitespace();
                let method = parts.next().unwrap().to_string();
                let path = parts
                    .next()
                    .unwrap()
                    .strip_prefix("/internal/pvz/")
                    .unwrap()
                    .trim_start_matches("saves/")
                    .to_string();
                let mut len = 0;
                let mut auth = false;
                loop {
                    line.clear();
                    assert!(reader.read_line(&mut line).await.unwrap() > 0);
                    if line == "\r\n" {
                        break;
                    }
                    if let Some(v) = line.strip_prefix("Content-Length: ") {
                        len = v.trim().parse().unwrap();
                    }
                    if line.trim() == "Authorization: Bearer sample" {
                        auth = true;
                    }
                }
                assert!(auth);
                let mut bytes = vec![0; len];
                reader.read_exact(&mut bytes).await.unwrap();
                let data = if bytes.is_empty() {
                    Value::Null
                } else {
                    serde_json::from_slice(&bytes).unwrap()
                };
                tx.send(Call { method, path, data }).unwrap();
                tokio::spawn(async move {
                    sleep(Duration::from_millis(delay)).await;
                    let body = body.to_string();
                    let _ = reader
                        .into_inner()
                        .write_all(
                            format!(
                                "HTTP/1.1 {status} Test\r\nContent-Length: {}\r\n\r\n{body}",
                                body.len()
                            )
                            .as_bytes(),
                        )
                        .await;
                });
            }
        });
        Self {
            client: Client::new(true, Some(url), Some("sample".into()), limit).unwrap(),
            calls,
        }
    }
    async fn expect(&mut self, method: &str, path: &str) -> Value {
        let call = timeout(Duration::from_secs(3), self.calls.recv())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(call.method, method);
        assert_eq!(call.path, path);
        call.data
    }
}
const CODE: &str = "AAAA-BBBB";
fn prepared() -> Value {
    json!({"save_code":CODE,"write_token":"sample","snapshot_seq":0,"slot_index":1,"owns_resume_code":false})
}
fn success() -> Value {
    json!({"save_code":CODE,"ok":true,"snapshot_seq":1,"updated_at":1,"idempotent":true})
}
fn profile() -> MemberProfile<'static> {
    MemberProfile {
        extensions: &[],
        key: "host",
        identity: "host",
        avatar: "0",
        name_hex: "41",
        sunflower_trophy: 0,
    }
}
async fn start(mock: &mut Mock) -> (Rooms, Membership) {
    let rooms = Rooms::new(1, Duration::from_secs(3)).with_cloud(Some(mock.client.clone()));
    let opts = mock
        .client
        .prepare(
            Some("example".into()),
            Some(1),
            None,
            &rooms.config.latest(),
        )
        .await
        .unwrap();
    assert_eq!(mock.expect("POST", "prepare").await["slot_index"], 1);
    let now = Instant::now();
    let (_, m) = rooms
        .create_online(
            1,
            RoomSettings::hosted(2, 0, "41", "-").unwrap(),
            profile(),
            now,
            opts,
        )
        .unwrap();
    first_win(&mut m.room.lock().unwrap().state, now);
    (rooms, m)
}
async fn status(m: &Membership, expected: &str) {
    timeout(Duration::from_secs(3), async {
        loop {
            if m.command(&["SYNC"], Instant::now()).contains(expected) {
                break;
            }
            sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap();
}
#[tokio::test]
async fn auth_load_borrow_and_http_errors() {
    let p = sample();
    let saved =
        json!({"save_code":CODE,"snapshot_seq":1,"summary":p.summary,"checkpoint":p.checkpoint});
    let auth = json!({"valid":true,"max_slots":3,"slots":[{
        "save_code":CODE, "slot_index":1, "summary":p.summary,
        "snapshot_seq":1, "updated_at":0
    }]});
    let mut mock = Mock::new(
        vec![
            (200, 0, auth),
            (200, 0, saved.clone()),
            (200, 0, saved),
            (200, 0, prepared()),
            (404, 0, json!({})),
            (401, 0, json!({})),
            (403, 0, json!({})),
        ],
        1500,
    )
    .await;
    let config = crate::game_config::GameConfig::empty();
    assert!(matches!(
        mock.client.auth("sample".into()).await,
        Reply::CloudSaveAuthResult {
            valid: true,
            max_slots: 3,
            ..
        }
    ));
    mock.expect("POST", "auth").await;
    let ro = mock
        .client
        .prepare(None, None, Some(CODE.into()), &config)
        .await
        .unwrap();
    assert!(ro.binding.is_none() && ro.resume.is_some());
    mock.expect("GET", CODE).await;
    let rooms = Rooms::new(1, Duration::from_secs(5)).with_speedrun(Some(mock.client.clone()));
    let (_, member) = rooms
        .create_online(
            1,
            RoomSettings::hosted(2, 0, "41", "-").unwrap(),
            profile(),
            Instant::now(),
            ro,
        )
        .unwrap();
    assert!(member.speedrun_enabled());
    assert!(
        member
            .command(&["SYNC"], Instant::now())
            .contains("\"resume_stage_index\":2")
    );
    assert!(matches!(
        mock.client
            .prepare(Some("example".into()), Some(1), Some(CODE.into()), &config)
            .await,
        Err("CLOUD_SAVE_CONFLICT")
    ));
    mock.expect("GET", CODE).await;
    assert_eq!(mock.expect("POST", "prepare").await["resume_code"], CODE);
    assert!(matches!(
        mock.client
            .prepare(None, None, Some(CODE.into()), &config)
            .await,
        Err("CLOUD_SAVE_NOT_FOUND")
    ));
    for reason in ["CLOUD_SAVE_INVALID_KEY", "CLOUD_SAVE_FORBIDDEN"] {
        let Reply::CloudSaveAuthResult { error, .. } = mock.client.auth("example".into()).await
        else {
            panic!()
        };
        assert_eq!(error.as_deref(), Some(reason));
    }
}
#[tokio::test]
async fn slow_put_heartbeat_timeout_retry_same_sequence_and_defeat() {
    let mut mock = Mock::new(
        vec![
            (200, 0, prepared()),
            (200, 2000, success()),
            (200, 0, success()),
            (200, 0, json!({"ok":true})),
        ],
        450,
    )
    .await;
    let (rooms, m) = start(&mut mock).await;
    let first = mock.expect("PUT", CODE).await;
    assert_eq!(first["snapshot_seq"], 1);
    assert_eq!(first["summary"]["stage_index"], 2);
    assert_eq!(first["checkpoint"]["stage_index"], 1);
    assert_eq!(m.command(&["PING"], Instant::now()), "PONG\n");
    assert_eq!(rooms.active_count(), 1);
    status(&m, "CLOUD_SAVE_TIMEOUT").await;
    assert_eq!(m.command(&["CLOUD_SAVE_RETRY"], Instant::now()), "OK\n");
    let retry = mock.expect("PUT", CODE).await;
    assert!(first == retry);
    status(&m, "CLOUD_SAVE_STATUS saved").await;
    {
        let mut room = m.room.lock().unwrap();
        assert_eq!(
            room.state.cloud.binding.as_ref().unwrap().next_snapshot_seq,
            2
        );
        defeat(&mut room.state);
    }
    assert_eq!(mock.expect("DELETE", CODE).await["reason"], "defeat");
    status(&m, "wiped_on_defeat").await;
}
#[tokio::test]
async fn late_success_cannot_overwrite_delete() {
    let mut mock = Mock::new(
        vec![
            (200, 0, prepared()),
            (200, 300, success()),
            (200, 0, json!({"ok":true})),
        ],
        2000,
    )
    .await;
    let (_rooms, m) = start(&mut mock).await;
    mock.expect("PUT", CODE).await;
    defeat(&mut m.room.lock().unwrap().state);
    mock.expect("DELETE", CODE).await;
    status(&m, "wiped_on_defeat").await;
    sleep(Duration::from_millis(400)).await;
    let r = m.room.lock().unwrap();
    assert!(
        r.state
            .cloud
            .status
            .as_ref()
            .unwrap()
            .contains("wiped_on_defeat")
    );
    assert_eq!(r.state.cloud.binding.as_ref().unwrap().next_snapshot_seq, 1);
}
#[tokio::test]
async fn conflict_rate_limit_and_invalid_binding() {
    for (code, retry, invalid) in [
        (409, false, false),
        (429, true, false),
        (503, true, false),
        (404, false, true),
        (403, false, true),
    ] {
        let mut mock = Mock::new(vec![(200, 0, prepared()), (code, 0, json!({}))], 1000).await;
        let (_rooms, m) = start(&mut mock).await;
        mock.expect("PUT", CODE).await;
        status(&m, "CLOUD_SAVE_STATUS failed").await;
        let room = m.room.lock().unwrap();
        let b = room.state.cloud.binding.as_ref().unwrap();
        assert_eq!(b.retry_available, retry);
        assert_eq!(b.last_failed_snapshot.is_some(), retry);
        assert_eq!(b.write_token.is_empty(), invalid);
    }
}

#[tokio::test]
async fn same_owner_reuses_sequence_and_borrower_writes_only_to_destination() {
    let p = sample();
    let saved =
        json!({"save_code":CODE,"snapshot_seq":41,"summary":p.summary,"checkpoint":p.checkpoint});
    let mut owner = prepared();
    owner["owns_resume_code"] = json!(true);
    owner["snapshot_seq"] = json!(41);
    let mut borrowed = prepared();
    borrowed["save_code"] = json!("BBBB-CCCC");
    let mut mock = Mock::new(
        vec![
            (200, 0, saved.clone()),
            (200, 0, owner),
            (200, 0, saved),
            (200, 0, borrowed),
        ],
        1500,
    )
    .await;
    for (expected, seq) in [(CODE, 42), ("BBBB-CCCC", 1)] {
        let opts = mock
            .client
            .prepare(
                Some("sample".into()),
                Some(1),
                Some(CODE.into()),
                &crate::game_config::GameConfig::empty(),
            )
            .await
            .unwrap();
        assert_eq!(opts.resume.unwrap().0, CODE);
        let b = opts.binding.unwrap();
        assert_eq!(b.save_code, expected);
        assert_eq!(b.next_snapshot_seq, seq);
        mock.expect("GET", CODE).await;
        mock.expect("POST", "prepare").await;
    }
}

#[tokio::test]
async fn speedrun_bind_and_submit_retry_boundaries() {
    let token = "abcdefghijklmnopqrstuv";
    let mut mock = Mock::new(vec![
        (200, 0, json!({"leaderboard_token": token})),
        (403, 0, json!({})),
        (503, 0, json!({})),
        (200, 0, json!({})),
        (400, 0, json!({})),
        (200, 0, json!({})),
    ], 3000).await;
    assert_eq!(mock.client.bind_speedrun("key").await.as_deref(), Some(token));
    assert_eq!(mock.expect("POST", "speedrun/bind").await, json!({"save_key":"key"}));
    assert!(mock.client.bind_speedrun("key").await.is_none());
    mock.expect("POST", "speedrun/bind").await;
    let data = json!({"match_id":"test","participants":[{"leaderboard_token":token}]});
    let start = Instant::now();
    mock.client.submit(data.clone()).await;
    assert!(start.elapsed() >= Duration::from_secs(1));
    for _ in 0..2 {
        assert_eq!(mock.expect("POST", "speedrun/submit").await, data);
    }
    mock.client.submit(data.clone()).await;
    assert_eq!(mock.expect("POST", "speedrun/submit").await, data);
    assert!(mock.calls.try_recv().is_err());
}

#[tokio::test]
async fn speedrun_timeout_and_repeated_5xx_stop_after_one_retry() {
    let mut mock = Mock::new(vec![
        (200, 500, json!({})),
        (503, 0, json!({})),
        (503, 0, json!({})),
        (503, 0, json!({})),
        (200, 0, json!({})),
    ], 150).await;
    for id in ["timeout", "unavailable"] {
        let data = json!({"match_id":id});
        mock.client.submit(data.clone()).await;
        for _ in 0..2 {
            assert_eq!(mock.expect("POST", "speedrun/submit").await, data);
        }
        assert!(mock.calls.try_recv().is_err());
    }
}

#[tokio::test]
async fn invalid_snapshot_is_distinct_from_upstream_failure() {
    let mut checkpoint = json!(sample().checkpoint);
    checkpoint.as_object_mut().unwrap().remove("active_enemy_hexes");
    let saved = json!({"save_code": CODE, "snapshot_seq": 1, "checkpoint": checkpoint});
    let mut mock = Mock::new(vec![(200, 0, saved), (200, 0, json!([])), (503, 0, json!({}))], 1500).await;
    let config = crate::game_config::GameConfig::empty();
    for expected in ["INVALID_CHECKPOINT", "INVALID_CHECKPOINT", "CLOUD_SAVE_UNAVAILABLE"] {
        let result = mock.client.prepare(None, None, Some(CODE.into()), &config).await;
        assert_eq!(result.err(), Some(expected));
        mock.expect("GET", CODE).await;
    }
}
