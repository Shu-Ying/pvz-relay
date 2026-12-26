use std::time::{Duration, Instant};

use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    time::timeout,
};
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, connect_async, tungstenite::Message};

use crate::room_service::{MemberProfile, RoomAdmission, RoomSettings};

use super::{config::Settings, protocol::VERSION, rooms::{Membership, Rooms}};

#[test]
fn hosted_room_default_and_deployment_capacity() {
    let config = Settings::parse(b"{}").unwrap();
    assert_eq!(config.max_rooms, 200);
    assert_eq!(Settings::parse(br#"{"max_rooms":32}"#).unwrap().max_rooms, 32);
    assert_eq!(Settings::parse(br#"{"max_rooms":512}"#).unwrap().max_rooms, 512);
    assert!(Settings::parse(br#"{"max_rooms":513}"#).is_err());
    let production = Settings::parse(include_bytes!("../../../deploy/pvz-relay-server.json")).unwrap();
    assert_eq!(production.max_rooms, 200);
    assert_eq!(Settings::parse(br#"{"max_rooms":2}"#).unwrap().max_rooms, 2);

    let now = Instant::now();
    let rooms = Rooms::new(config.max_rooms, config.empty_room_ttl);
    let settings = || RoomSettings::hosted(2, 0, "74657374", "-").unwrap();
    let host = MemberProfile {
        extensions: &[],
        key: "host-token",
        identity: "host-id",
        avatar: "0",
        name_hex: "686f7374",
        sunflower_trophy: 0,
    };
    let _members: Vec<_> = (1..=200)
        .map(|id| rooms.create(id, settings(), host, now).unwrap())
        .collect();
    assert!(matches!(rooms.create(201, settings(), host, now), Err("SERVER_FULL")));
    assert_eq!(rooms.list().len(), 200);

    // Hot-reload scale up allows room #201 immediately.
    assert_eq!(rooms.set_max_rooms(205), 200);
    let extra = rooms.create(201, settings(), host, now).unwrap();
    assert_eq!(rooms.list().len(), 201);

    // Hot-reload scale down below active count blocks new rooms without evicting existing rooms.
    assert_eq!(rooms.set_max_rooms(150), 205);
    assert!(matches!(rooms.create(202, settings(), host, now), Err("SERVER_FULL")));
    assert_eq!(rooms.list().len(), 201);
    assert!(extra.1.command(&["SYNC", "0"], now).contains("ROOM W "));
}

#[test]
fn finished_disconnects_release_hosted_capacity_after_lobby_and_empty_ttl() {
    let now = Instant::now();
    let rooms = Rooms::new(1, Duration::from_secs(1));
    let settings = || RoomSettings::hosted(2, 0, "4e", "-").unwrap();
    let profile = MemberProfile { key: "k1", identity: "i1", name_hex: "41", avatar: "0",
        extensions: &[], sunflower_trophy: 0 };
    let (id, a) = rooms.create(1, settings(), profile, now).unwrap();
    let b = rooms.attach(&id, 2, RoomAdmission::Join {
        profile: MemberProfile { key: "k2", identity: "i2", ..profile }, password_hex: "-",
    }, now).unwrap();
    assert_eq!(b.command(&["READY", "1"], now), "OK\n");
    assert_eq!(a.command(&["START"], now), "OK\n");
    for p in [&a, &b] { assert_eq!(p.command(&["LOAD", "1"], now), "OK\n"); }
    let snapshot = a.command(&["SYNC"], now);
    let tier = snapshot.lines().find(|l| l.starts_with("AUGMENT ")).unwrap().split_whitespace().nth(4).unwrap();
    for p in [&a, &b] {
        assert_eq!(p.command(&["AUGMENT", "1", "1", tier, "1", "0", "3", "-"], now), "OK\n");
        assert_eq!(p.command(&["PICK", "1"], now), "OK\n");
    }
    let breach = "M 1 BREACH 1 4 0 38 12 0 0 0 0 0 ELEMENT 0 0 0 0 0 0 0 -1 -1 0 0 0 0 0";
    assert_eq!(b.command(&breach.split_whitespace().collect::<Vec<_>>(), now), "BREACHED 1\n");
    assert!(a.command(&["SYNC"], now).contains("ROOM F 1 "));
    drop((a, b));
    // Include both the defeat animation and the final results display.
    let lobby = now + Duration::from_secs(30);
    rooms.sweep(lobby);
    rooms.sweep(lobby + Duration::from_secs(15));
    assert!(matches!(rooms.create(3, settings(), profile, lobby + Duration::from_secs(15)), Err("SERVER_FULL")));
    let expired = lobby + Duration::from_secs(16);
    rooms.sweep(expired);
    assert!(rooms.create(4, settings(), profile, expired).is_ok());
}

#[test]
fn empty_rooms_release_capacity_but_reserved_members_can_resume() {
    let now = Instant::now();
    let rooms = Rooms::new(1, Duration::from_secs(1));
    let settings = || RoomSettings::hosted(2, 0, "74657374", "-").unwrap();
    let host = MemberProfile {
        extensions: &[],
        key: "host-token",
        identity: "host-id",
        avatar: "0",
        name_hex: "686f7374",
        sunflower_trophy: 0,
    };
    let (id, member) = rooms.create(1, settings(), host, now).unwrap();
    drop(member);
    assert!(matches!(
        rooms.create(2, settings(), host, now),
        Err("SERVER_FULL")
    ));
    rooms.sweep(now + Duration::from_secs(14));
    let resumed = rooms
        .attach(
            &id,
            3,
            RoomAdmission::Resume { extensions: &[], key: host.key },
            now + Duration::from_secs(14),
        )
        .unwrap();
    assert_eq!(
        resumed.command(&["LEAVE"], now + Duration::from_secs(14)),
        "LEFT\n"
    );
    rooms.sweep(now + Duration::from_secs(15));
    assert!(matches!(
        rooms.attach(
            &id,
            4,
            RoomAdmission::Resume { extensions: &[], key: host.key },
            now + Duration::from_secs(15)
        ),
        Err("NOT_FOUND")
    ));
    assert!(
        rooms
            .create(4, settings(), host, now + Duration::from_secs(15))
            .is_ok()
    );
}

#[test]
fn config_reload_preserves_existing_room_snapshots_and_rejects_malformed_json() {
    let path = std::env::temp_dir().join(format!("pvz-game-config-{:032x}.json", rand::random::<u128>()));
    let rooms = Rooms::new(3, Duration::from_secs(1)).with_game_config(path.clone());
    let settings = || RoomSettings::hosted(2, 0, "74657374", "-").unwrap();
    let host = MemberProfile { extensions: &[], key: "host-token", identity: "host-id", avatar: "0", name_hex: "686f7374", sunflower_trophy: 0 };
    let now = Instant::now();
    assert_eq!(rooms.config.latest().bytes(), b"{}");

    std::fs::write(&path, br#"{"blind_box":{"shell_health":125}}"#).unwrap();
    let (first, _first_host) = rooms.create(1, settings(), host, now).unwrap();
    let old = rooms.game_config(&first).unwrap();
    assert_eq!(old.blind_box_health(), 125);

    std::fs::write(&path, br#"{"blind_box":{"shell_health":175}}"#).unwrap();
    let latest = rooms.config.latest();
    assert_ne!(latest.hash(), old.hash());
    std::fs::write(&path, b"{ broken").unwrap();
    let (second, _second_host) = rooms.create(2, settings(), host, now).unwrap();
    std::fs::remove_file(path).unwrap();

    let second = rooms.game_config(&second).unwrap();
    assert_eq!(second.hash(), latest.hash());
    assert_eq!(second.blind_box_health(), 175);
    assert_eq!(rooms.game_config(&first).unwrap().hash(), old.hash());
    assert_eq!(rooms.game_config(&first).unwrap().blind_box_health(), 125);
}

#[test]
fn invalid_configuration_does_not_include_password_values() {
    let error = Settings::parse(br#"{"server_password":{"secret-marker":"secret-value"}}"#)
        .err()
        .unwrap();
    assert!(!error.to_string().contains("secret-marker"));
    assert!(!error.to_string().contains("secret-value"));
    assert!(Settings::parse(br#"{"max_rooms":0}"#).is_err());
    assert!(Settings::parse(br#"{"empty_room_ttl_seconds":0}"#).is_err());
    assert!(Settings::parse(br#"{"server_password":"  "}"#).is_err());
}

#[tokio::test]
async fn clients_share_one_listener_with_auth_isolation_and_token_reconnect() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let settings =
        Settings::parse(br#"{"server_password":"server-secret","max_rooms":2}"#).unwrap();
    let task = tokio::spawn(super::serve(listener, settings));
    let mut http = TcpStream::connect(address).await.unwrap();
    http.write_all(b"GET /health HTTP/1.1\r\nHost: localhost\r\n\r\n")
        .await
        .unwrap();
    let mut response = String::new();
    timeout(Duration::from_secs(3), http.read_to_string(&mut response))
        .await
        .unwrap()
        .unwrap();
    assert!(response.starts_with("HTTP/1.1 200 OK"));
    let health: Value = serde_json::from_str(response.split_once("\r\n\r\n").unwrap().1).unwrap();
    let mut expected_health = json!({"status":"ok", "cloud_save_enabled":false, "profile_sync_enabled":false, "qq_avatar_enabled":false, "protocol_version":VERSION, "requires_password":true, "spectate_enabled":false,
        "coop_enabled":true, "coop_version":crate::coop::VERSION, "coop_capabilities":crate::coop::CAPABILITIES});
    expected_health["online_clients"] = json!(0);
    expected_health["speedrun_leaderboard_enabled"] = json!(false);
    expected_health["active_rooms"] = json!(0);
    expected_health["pending_update"] = Value::Null;
    if let Some(version) = super::maintenance::release_version() {
        expected_health["release_version"] = json!(version);
    }
    assert_eq!(health, expected_health);

    let request_config = |target: String, conditional: String| async move {
        let mut socket = TcpStream::connect(address).await.unwrap();
        socket.write_all(format!("GET {target} HTTP/1.1\r\nHost: localhost\r\n{conditional}\r\n").as_bytes()).await.unwrap();
        let mut response = Vec::new();
        timeout(Duration::from_secs(3), socket.read_to_end(&mut response)).await.unwrap().unwrap();
        response
    };
    let response = request_config("/config".into(), String::new()).await;
    let body = response.windows(4).position(|w| w == b"\r\n\r\n").unwrap() + 4;
    let headers = std::str::from_utf8(&response[..body]).unwrap();
    assert!(headers.starts_with("HTTP/1.1 200 OK"));
    assert!(headers.contains("Content-Encoding: gzip"));
    let hash = headers.lines().find_map(|line| line.strip_prefix("X-Config-Hash: ")).unwrap();
    let mut gzip = flate2::read::GzDecoder::new(&response[body..]);
    let mut json = Vec::new();
    std::io::Read::read_to_end(&mut gzip, &mut json).unwrap();
    assert_eq!(crate::game_config::GameConfig::parse(&json).unwrap().hash(), hash);
    for response in [
        request_config("/config".into(), format!("If-None-Match: \"{hash}\"\r\n")).await,
        request_config(format!("/config?hash={hash}"), String::new()).await,
    ] {
        let reply = std::str::from_utf8(&response).unwrap();
        assert!(reply.starts_with("HTTP/1.1 304 Not Modified"));
        assert_eq!(reply.split_once("\r\n\r\n").unwrap().1, "");
    }

    let url = format!("ws://{address}/game");
    for version in [VERSION - 1, VERSION + 1] {
        let mut incompatible = Peer::connect(&url).await;
        assert_eq!(
            incompatible.request(json!({"type":"hello", "protocol_version":version,
                "server_password":"server-secret"})).await["code"],
            "VERSION"
        );
    }
    #[cfg(feature = "online-client")]
    assert_eq!(crate::online_client::pvz_online_protocol_version(), VERSION);
    let mut wrong = Peer::connect(&url).await;
    assert_eq!(
        wrong
            .request(json!({"type":"hello", "protocol_version":VERSION, "server_password":"wrong"}))
            .await["code"],
        "SERVER_PASSWORD"
    );

    assert_eq!(VERSION, 47);
    let mut host = Peer::authenticated(&url).await;
    assert_eq!(
        host.request(json!({"type":"cloud_save_auth","save_key":"sample"}))
            .await["code"],
        "CLOUD_SAVE_DISABLED"
    );
    let mut invalid = create("invalid");
    invalid["client_uid"] = json!("not-a-uuid");
    assert_eq!(host.request(invalid).await["code"], "INVALID");
    let mut disabled = create("disabled");
    disabled["resume_code"] = json!("AAAA-BBBB");
    assert_eq!(host.request(disabled).await["code"], "CLOUD_SAVE_DISABLED");
    let mut other = Peer::authenticated(&url).await;
    let mut guest = Peer::authenticated(&url).await;
    let mut extra = Peer::authenticated(&url).await;
    let first = host.request(create("host-id")).await;
    let second = other.request(create("other-id")).await;
    let room = first["room_id"].as_str().unwrap();
    assert_ne!(first["room_id"], second["room_id"]);
    assert_eq!(
        extra.request(create("extra-id")).await["code"],
        "SERVER_FULL"
    );
    assert_eq!(
        extra.request(json!({"type":"list"})).await["rooms"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    assert_eq!(
        guest.request(join(room, "guest-id", "-")).await["code"],
        "PASSWORD"
    );
    let joined = guest.request(join(room, "guest-id", "7077")).await;
    assert_eq!(joined["room_id"], room);
    assert_eq!(joined["config_hash"], first["config_hash"]);
    let token = joined["resume_token"].as_str().unwrap();
    assert_eq!(
        extra.request(join(room, "extra-id", "7077")).await["code"],
        "FULL"
    );
    assert_eq!(
        extra
            .request(json!({"type":"resume", "room_id":second["room_id"], "resume_token":token}))
            .await["code"],
        "SESSION"
    );
    assert_eq!(
        extra
            .request(json!({"type":"resume", "room_id":room, "resume_token":token}))
            .await["type"],
        "joined"
    );
    assert!(matches!(
        timeout(Duration::from_secs(3), guest.0.next())
            .await
            .unwrap(),
        Some(Ok(Message::Close(_))) | None
    ));
    drop(guest);
    assert_eq!(extra.command("PING").await, "PONG\n");
    assert_eq!(host.command("LEAVE").await, "LEFT\n");
    assert!(extra.command("SYNC").await.contains("ROOM W 0 2 0 1 2 2 "));
    assert_eq!(extra.command("START").await, "OK\n");
    assert!(other.command("SYNC").await.contains("ROOM W 0 2 0 1 1 1 "));
    task.abort();
}

#[tokio::test]
async fn a_guest_can_leave_using_the_token_it_sent_before_admission() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let settings = Settings::parse(br#"{"server_password":"server-secret"}"#).unwrap();
    let task = tokio::spawn(super::serve(listener, settings));
    let url = format!("ws://{address}/game");
    let mut host = Peer::authenticated(&url).await;
    let mut guest = Peer::authenticated(&url).await;
    let created = host.request(create("host-id")).await;
    let room = created["room_id"].as_str().unwrap();
    let token = "0123456789abcdef0123456789abcdef";
    let mut request = join(room, "guest-id", "7077");
    request["resume_token"] = json!(token);
    assert_eq!(guest.request(request).await["resume_token"], token);
    drop(guest);

    let mut guest = Peer::authenticated(&url).await;
    let resumed = guest
        .request(json!({"type":"resume", "room_id":room, "resume_token":token}))
        .await;
    assert_eq!(resumed["type"], "joined");
    assert_eq!(guest.command("LEAVE").await, "LEFT\n");
    assert_eq!(guest.request(join(room, "guest-id", "7077")).await["type"], "joined");
    task.abort();
}

struct Peer(WebSocketStream<MaybeTlsStream<TcpStream>>);

impl Peer {
    async fn connect(url: &str) -> Self {
        Self(connect_async(url).await.unwrap().0)
    }

    async fn authenticated(url: &str) -> Self {
        let mut peer = Self::connect(url).await;
        let reply = peer
            .request(
                json!({"type":"hello", "protocol_version":VERSION, "server_password":"server-secret"}),
            )
            .await;
        assert_eq!(reply, json!({"type":"hello", "protocol_version":VERSION, "join_resume_token":true}));
        peer
    }

    async fn request(&mut self, message: Value) -> Value {
        self.0
            .send(Message::Text(message.to_string().into()))
            .await
            .unwrap();
        let response = timeout(Duration::from_secs(3), self.0.next())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        serde_json::from_str(response.to_text().unwrap()).unwrap()
    }

    async fn command(&mut self, line: &str) -> String {
        self.request(json!({"type":"command", "line":line})).await["text"]
            .as_str()
            .unwrap()
            .to_owned()
    }
}

fn create(identity: &str) -> Value {
    json!({"type":"create", "capacity":2, "difficulty":0, "name_hex":"726f6f6d", "room_password_hex":"7077", "identity":identity, "avatar":0, "player_name_hex":"686f7374"})
}

fn join(room_id: &str, identity: &str, password: &str) -> Value {
    json!({"type":"join", "room_id":room_id, "room_password_hex":password, "identity":identity, "avatar":1, "player_name_hex":"6775657374"})
}

#[test]
fn hosted_frame_bandwidth_defaults_to_unlimited() {
    let settings = Settings::parse(br#"{"spectate_enabled":true}"#).unwrap();
    let limits = settings.spectate.unwrap();
    assert_eq!(settings.frame_budget_rate, 0);
    assert_eq!(settings.pair_thresholds, [12, 30]);
    assert_eq!(settings.spectator_soft_rate, 0);
    assert!(Settings::parse(br#"{"coop_60hz_max_pairs":30,"coop_30hz_max_pairs":30}"#).is_err());
    assert_eq!(settings.coop_pair_rate, Some(0));
    assert_eq!((limits.publisher_bytes, limits.viewer_bytes, limits.global_bytes), (0, 0, 0));
    assert_eq!(limits.publisher_fps, 60);
    assert_eq!(limits.max_frame_bytes(), crate::coop::MAX_FRAME);

    let limited = Settings::parse(br#"{
        "spectate_enabled":true,"spectate_publish_bytes_per_sec":12000,
        "spectate_per_viewer_bytes_per_sec":10000,"spectate_global_bytes_per_sec":2097152,
        "spectate_publish_max_fps":12,"coop_pair_bytes_per_sec":196608
    }"#).unwrap();
    let limits = limited.spectate.unwrap();
    assert_eq!(limited.frame_budget_rate, 2097152);
    assert_eq!(limited.coop_pair_rate, Some(196608));
    assert_eq!(limits.max_frame_bytes(), 10000 - 18);
    assert_eq!(limits.publisher_fps, 12);
}

#[tokio::test]
async fn spectate_requires_a_live_game_ticket_and_keeps_game_requests_separate() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let settings = Settings::parse(br#"{"server_password":"server-secret","spectate_enabled":true}"#).unwrap();
    let task = tokio::spawn(super::serve(listener, settings));
    let game = format!("ws://{address}/game");
    let spectate = format!("ws://{address}/spectate");
    let mut host = Peer::authenticated(&game).await;
    let mut guest = Peer::authenticated(&game).await;
    let room = host.request(create("host-id")).await;
    let room = room["room_id"].as_str().unwrap();
    assert_eq!(
        guest.request(join(room, "guest-id", "7077")).await["type"],
        "joined"
    );
    let ticket = json!({"type":"spectate_ticket", "match_id":1});
    assert_eq!(guest.request(ticket.clone()).await["code"], "MATCH");
    assert_eq!(guest.command("READY 1").await, "OK\n");
    assert_eq!(host.command("START").await, "OK\n");
    assert_eq!(host.command("LOAD 1").await, "OK\n");
    assert_eq!(guest.command("LOAD 1").await, "OK\n");
    for peer in [&mut host, &mut guest] {
        let sync = peer.command("SYNC").await;
        let tier = sync.lines().find(|line| line.starts_with("AUGMENT "))
            .unwrap().split_ascii_whitespace().nth(4).unwrap();
        assert_eq!(peer.command(&format!("AUGMENT 1 1 {tier} 1 0 3 -")).await, "OK\n");
        assert_eq!(peer.command("PICK 1").await, "OK\n");
    }

    let publisher_token = host.request(ticket.clone()).await;
    let viewer_token = guest.request(ticket).await;
    let mut publisher = Peer::connect(&spectate).await;
    let mut viewer = Peer::connect(&spectate).await;
    assert_eq!(
        publisher
            .request(json!({"type":"bind", "ticket":publisher_token["ticket"]}))
            .await["type"],
        "bound"
    );
    assert_eq!(
        viewer
            .request(json!({"type":"bind", "ticket":viewer_token["ticket"]}))
            .await["type"],
        "bound"
    );
    let initial = publisher.next_message().await;
    assert_eq!(
        serde_json::from_str::<Value>(initial.to_text().unwrap()).unwrap()["max_fps"],
        0
    );
    async fn assert_prompt_pong(peer: &mut Peer, serial: u64) {
        let payload = serial.to_le_bytes().to_vec();
        timeout(Duration::from_millis(80), async {
            peer.0.send(Message::Ping(payload.clone().into())).await.unwrap();
            assert_eq!(peer.0.next().await.unwrap().unwrap(), Message::Pong(payload.into()));
        }).await.expect("spectate Pong must not wait for the next publish notice");
    }
    let _ = viewer.next_message().await;
    assert_prompt_pong(&mut publisher, 1).await;
    assert_prompt_pong(&mut publisher, 2).await;
    viewer
        .0
        .send(Message::text(
            r#"{"type":"watch","seat":1,"generation":42}"#,
        ))
        .await
        .unwrap();
    let notice = publisher.next_message().await;
    let notice: Value = serde_json::from_str(notice.to_text().unwrap()).unwrap();
    assert_eq!(notice["type"], "publish");
    assert_eq!(notice["max_fps"], 60);
    assert_eq!(notice["max_bytes_per_sec"], 0);
    assert_eq!(notice["max_frame_bytes"], crate::coop::MAX_FRAME);
    assert_prompt_pong(&mut publisher, 3).await;
    assert_prompt_pong(&mut publisher, 4).await;
    assert_prompt_pong(&mut viewer, 5).await;
    publisher
        .0
        .send(Message::binary(b"lawn snapshot".to_vec()))
        .await
        .unwrap();
    let Message::Binary(frame) = viewer.next_message().await else {
        panic!("expected a snapshot")
    };
    assert_eq!(frame[0], 1);
    assert_eq!(&frame[1..9], &1_u64.to_le_bytes());
    assert_eq!(frame[9], 1);
    assert_eq!(&frame[10..14], &42_u32.to_le_bytes());
    assert_eq!(&frame[18..], b"lawn snapshot");
    assert_eq!(guest.command("PING").await, "PONG\n");

    let mut replay = Peer::connect(&spectate).await;
    assert_eq!(
        replay
            .request(json!({"type":"bind", "ticket":viewer_token["ticket"]}))
            .await["code"],
        "SPECTATE_TICKET"
    );
    assert_eq!(host.command("LEAVE").await, "LEFT\n");
    assert_eq!(guest.command("PING").await, "PONG\n");
    task.abort();
}

#[tokio::test]
async fn version_json_hot_reloads_and_rejects_outdated_clients() {
    let temp = std::env::temp_dir().join(format!(
        "pvz-version-test-{}-{}.json",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let manifest_v1 = json!({
        "latest_version": "1.4.0",
        "min_protocol": 11,
        "changelog": "Initial release",
        "windows": { "url": "https://example.com/win.zip", "sha256": "a".repeat(64) },
        "android": { "url": "https://example.com/app.apk", "sha256": "b".repeat(64) }
    });
    std::fs::write(&temp, serde_json::to_vec(&manifest_v1).unwrap()).unwrap();

    assert!(Settings::parse(b"{}").unwrap().version_path.is_none());
    assert!(Settings::parse(br#"{"version_file":"version.json"}"#).is_err());
    let settings = Settings::parse(&serde_json::to_vec(&json!({
        "server_password": "server-secret",
        "spectate_enabled": true,
        "version_file": temp,
    })).unwrap()).unwrap();

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let task = tokio::spawn(super::serve(listener, settings));

    let fetch_version = || async {
        let mut http = TcpStream::connect(address).await.unwrap();
        http.write_all(b"GET /version.json HTTP/1.1\r\nHost: localhost\r\n\r\n")
            .await
            .unwrap();
        let mut response = String::new();
        timeout(Duration::from_secs(3), http.read_to_string(&mut response))
            .await
            .unwrap()
            .unwrap();
        response
    };
    let read_manifest = |response: String| {
        assert!(response.starts_with("HTTP/1.1 200 OK"));
        serde_json::from_str::<Value>(response.split_once("\r\n\r\n").unwrap().1).unwrap()
    };

    let first = fetch_version().await;
    let tag = first.lines().find_map(|s| s.strip_prefix("ETag: ")).unwrap().to_owned();
    assert_eq!(read_manifest(first), manifest_v1);
    let conditional = |method: &'static str, tag: String| async move {
        let mut stream = TcpStream::connect(address).await.unwrap();
        stream.write_all(format!("{method} /version.json HTTP/1.1\r\nHost: localhost\r\nIf-None-Match: W/{tag}\r\n\r\n").as_bytes()).await.unwrap();
        let mut response = String::new();
        stream.read_to_string(&mut response).await.unwrap();
        response
    };
    for method in ["HEAD", "GET"] {
        let reply = conditional(method, tag.clone()).await;
        assert!(reply.starts_with("HTTP/1.1 304 Not Modified"));
        assert!(reply.contains(&format!("ETag: {tag}\r\n")));
        assert!(reply.ends_with("\r\n\r\n"));
    }

    // Hot-update version.json on disk without restarting server
    let manifest_v2 = json!({
        "latest_version": "1.5.0",
        "min_protocol": 15,
        "changelog": "Protocol bump",
        "windows": { "url": "https://example.com/win2.zip", "sha256": "c".repeat(64) },
        "android": { "url": "https://example.com/app2.apk", "sha256": "d".repeat(64) }
    });
    std::fs::write(&temp, serde_json::to_vec(&manifest_v2).unwrap()).unwrap();
    let head = conditional("HEAD", tag.clone()).await;
    assert!(head.starts_with("HTTP/1.1 200 OK") && head.ends_with("\r\n\r\n"));
    assert!(!head.contains(&tag));
    assert_eq!(read_manifest(conditional("GET", tag).await), manifest_v2);

    let mut outdated_game = Peer::connect(&format!("ws://{address}/game")).await;
    assert_eq!(
        outdated_game
            .request(json!({"type":"hello", "protocol_version":14, "server_password":"server-secret"}))
            .await["code"],
        "VERSION_OUTDATED"
    );

    let mut outdated_spectate = Peer::connect(&format!("ws://{address}/spectate")).await;
    assert_eq!(
        outdated_spectate
            .request(json!({"type":"bind", "ticket":"0-0", "protocol_version":14}))
            .await["code"],
        "VERSION_OUTDATED"
    );

    let mut future_manifest = manifest_v2;
    future_manifest["min_protocol"] = json!(VERSION + 1);
    std::fs::write(&temp, serde_json::to_vec(&future_manifest).unwrap()).unwrap();
    assert!(fetch_version().await.starts_with("HTTP/1.1 404 Not Found"));
    let mut current_game = Peer::connect(&format!("ws://{address}/game")).await;
    assert_eq!(
        current_game
            .request(json!({"type":"hello", "protocol_version":VERSION, "server_password":"server-secret"}))
            .await["type"],
        "hello"
    );

    task.abort();
    let _ = std::fs::remove_file(&temp);
}

impl Peer {
    async fn next_message(&mut self) -> Message {
        timeout(Duration::from_secs(3), self.0.next())
            .await
            .unwrap()
            .unwrap()
            .unwrap()
    }
}

#[tokio::test]
async fn coop_control_round_trip_while_the_frame_viewer_is_not_reading() {
    use crate::coop::{self, Header, Kind, Phase};

    async fn binary(peer: &mut Peer) -> Vec<u8> {
        timeout(Duration::from_secs(3), async {
            loop {
                match peer.0.next().await.unwrap().unwrap() {
                    Message::Binary(data) => return data.to_vec(),
                    Message::Ping(_) => peer.0.flush().await.unwrap(),
                    message => panic!("unexpected coop message: {message:?}"),
                }
            }
        }).await.unwrap()
    }

    async fn side(game: &mut Peer, address: std::net::SocketAddr, room: &str, role: &str, frame: bool) -> (Peer, u64) {
        let ticket = game.request(json!({
            "type": "coop_ticket", "match_id": 1, "seat": 1,
            "role": role, "channel": if frame { "F" } else { "C" },
            "version": coop::VERSION, "capabilities": coop::CAPABILITIES,
        })).await;
        let mut peer = Peer::connect(&format!("ws://{address}/coop{}", if frame { "/frame" } else { "" })).await;
        let mut bind = vec![coop::VERSION];
        bind.extend(coop::CAPABILITIES.to_le_bytes());
        bind.extend(room.bytes());
        bind.extend(ticket["ticket"].as_str().unwrap().bytes());
        peer.0.send(Message::binary(bind)).await.unwrap();
        let reply = binary(&mut peer).await;
        assert_eq!(reply.len(), 13);
        (peer, u64::from_le_bytes(reply[5..].try_into().unwrap()))
    }

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let service = tokio::spawn(super::serve(listener, Settings::parse(
        br#"{"server_password":"server-secret","spectate_enabled":true}"#,
    ).unwrap()));
    let game = format!("ws://{address}/game");
    let mut host = Peer::authenticated(&game).await;
    let mut guest = Peer::authenticated(&game).await;
    let mut other = Peer::authenticated(&game).await;
    let mut settings = create("host-coop");
    settings["capacity"] = json!(3);
    let created = host.request(settings).await;
    let room = created["room_id"].as_str().unwrap();
    assert_eq!(guest.request(join(room, "guest-coop", "7077")).await["type"], "joined");
    for peer in [&mut host, &mut guest] {
        assert_eq!(peer.command("COOP_CAP 1 2").await, "COOP_CAPABLE 1 2\n");
        assert_eq!(peer.command("COOP_CAP 1 2 1").await, "COOP_CAPABLE 1 2 1\n");
    }
    assert_eq!(other.request(join(room, "other-coop", "7077")).await["type"], "joined");
    let roster = host.command("SYNC").await;
    let id = |seat: usize| roster.lines().find_map(|line| {
        line.strip_prefix(&format!("MEMBER {seat} ")).and_then(|tail| tail.split_ascii_whitespace().next())
    }).unwrap();
    assert_eq!(host.command(&format!("COOP_INVITE 2 {}", id(2))).await, "OK\n");
    assert_eq!(guest.command(&format!("COOP_REPLY 1 {}", id(1))).await, "OK\n");
    assert_eq!(other.command("READY 1").await, "OK\n");
    assert_eq!(host.command("START").await, "OK\n");
    assert_eq!(guest.command("LOAD 1").await, "ERR COOP_ROLE\n");
    assert_eq!(other.command("LOAD 1").await, "OK\n");
    assert_eq!(host.command("LOAD 1").await, "OK\n");
    let choose = host.command("SYNC").await;
    let tier = choose.lines().find(|line| line.starts_with("AUGMENT ")).unwrap().split_ascii_whitespace().nth(4).unwrap();
    assert_eq!(host.command(&format!("AUGMENT 1 1 {tier} 1 0 3 -")).await, "OK\n");
    assert_eq!(host.command("PICK 1").await, "OK\n");

    assert_eq!(other.command(&format!("AUGMENT 1 1 {tier} 1 0 3 -")).await, "OK\n");
    assert_eq!(other.command("PICK 1").await, "OK\n");

    let (mut primary, p1_gen) = side(&mut host, address, room, "P1", false).await;
    let (mut partner, p2_gen) = side(&mut guest, address, room, "P2", false).await;
    binary(&mut primary).await; // Bootstrap.
    assert_eq!(Header::read(&binary(&mut primary).await).unwrap().conn_gen, p2_gen);
    binary(&mut partner).await; // Bootstrap.
    let control = |kind, phase, revision, conn_gen, cmd_seq| Header {
        kind, phase, match_id: 1, board_epoch: 1, round_revision: revision, conn_gen, cmd_seq,
    };
    for (i, phase) in [Phase::Loading, Phase::Choosing, Phase::Intro, Phase::Playing].into_iter().enumerate() {
        let header = control(Kind::PhaseSync, phase, i as u32 + 1, p1_gen, 0);
        primary.0.send(Message::binary(header.write(&[]))).await.unwrap();
        assert_eq!(Header::read(&binary(&mut partner).await), Some(header));
    }

    let (mut sender, _) = side(&mut host, address, room, "P1", true).await;
    assert_eq!(&binary(&mut sender).await[..], b"CP\x01\x11\x00");
    let (mut stalled_viewer, _) = side(&mut guest, address, room, "P2", true).await;
    // The guest subscribes directly to seat three while both co-op lanes stay bound.
    let spectate = format!("ws://{address}/spectate");
    let mut publisher = Peer::connect(&spectate).await;
    let mut viewer = Peer::connect(&spectate).await;
    for (game, side) in [(&mut other, &mut publisher), (&mut guest, &mut viewer)] {
        let ticket = game.request(json!({"type":"spectate_ticket", "match_id":1})).await;
        assert_eq!(side.request(json!({"type":"bind", "ticket":ticket["ticket"]})).await["type"], "bound");
        side.next_message().await;
    }
    let view = |seq, payload: &[u8]| control(Kind::PartnerStarTableSync, Phase::Playing, 4, p2_gen, seq).write(payload);
    let away = view(1, b"viewing_away=1");
    partner.0.send(Message::binary(away.clone())).await.unwrap();
    assert_eq!(binary(&mut primary).await, away);
    viewer.0.send(Message::text(r#"{"type":"watch","seat":3,"generation":1}"#)).await.unwrap();
    publisher.next_message().await;
    publisher.0.send(Message::binary(b"other lawn".to_vec())).await.unwrap();
    let watched = binary(&mut viewer).await;
    assert_eq!(watched[9], 3);
    assert_eq!(&watched[18..], b"other lawn");
    // Both idle frame sockets still receive and answer heartbeats.
    for peer in [&mut sender, &mut stalled_viewer] {
        assert!(matches!(peer.next_message().await, Message::Ping(_)));
        peer.0.flush().await.unwrap();
    }
    viewer.0.send(Message::text(r#"{"type":"watch","seat":0,"generation":2}"#)).await.unwrap();
    let home = view(2, b"viewing_away=0");
    partner.0.send(Message::binary(home.clone())).await.unwrap();
    assert_eq!(binary(&mut primary).await, home);
    let (burst_sent, burst_ready) = tokio::sync::oneshot::channel();
    let publisher = tokio::spawn(async move {
        let mut ready = Some(burst_sent);
        for seq in 1_u32..=80 {
            let mut frame = vec![42; coop::MAX_FRAME];
            frame[..8].copy_from_slice(&1_u64.to_le_bytes());
            frame[8..16].copy_from_slice(&1_u64.to_le_bytes());
            frame[16..20].copy_from_slice(&seq.to_le_bytes());
            sender.0.send(Message::binary(frame)).await.unwrap();
            if seq == 16 { ready.take().unwrap().send(()).unwrap(); }
            tokio::time::sleep(Duration::from_millis(6)).await;
        }
        // Keep the physical lane alive until the control round trip is checked.
        std::future::pending::<()>().await;
    });
    timeout(Duration::from_secs(3), burst_ready).await.unwrap().unwrap();
    let command = control(Kind::InputCmd, Phase::Playing, 4, p2_gen, 77);
    partner.0.send(Message::binary(command.write(&[0]))).await.unwrap();
    assert_eq!(Header::read(&binary(&mut primary).await), Some(command));
    let ack = control(Kind::InputAck, Phase::Playing, 4, p1_gen, 77);
    let result = [0, 1, 0, 0, 0, 0, 0, 0, 0];
    primary.0.send(Message::binary(ack.write(&result))).await.unwrap();
    assert_eq!(binary(&mut partner).await, ack.write(&result));
    assert_eq!(binary(&mut stalled_viewer).await.len(), coop::MAX_FRAME);
    publisher.abort();
    service.abort();
}

#[tokio::test]
async fn online_solo_room_and_spectate_toggle_enforced() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let settings =
        Settings::parse(br#"{"server_password":"server-secret","max_rooms":4}"#).unwrap();
    let service = tokio::spawn(super::serve(listener, settings));
    let url = format!("ws://{address}/game");
    let mut host = Peer::authenticated(&url).await;
    let mut watcher = Peer::authenticated(&url).await;

    // 1-seat room with allow_spectate = false
    let mut req = create("solo-host");
    req["capacity"] = json!(1);
    req["allow_spectate"] = json!(false);
    let created = host.request(req).await;
    assert_eq!(created["type"], "joined");
    let solo_room = created["room_id"].as_str().unwrap().to_string();

    let rooms = watcher.request(json!({"type": "list"})).await;
    let list = rooms["rooms"].as_array().unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0]["capacity"], 1);
    assert_eq!(list[0]["allow_spectate"], false);

    // Watch rejected with SPECTATE_DISABLED
    let denied = watcher.request(json!({
        "type": "join", "watch": true, "room_id": solo_room, "identity": "watcher-1",
        "avatar": 0, "player_name_hex": "57", "room_password_hex": "-"
    })).await;
    assert_eq!(denied["code"], "SPECTATE_DISABLED");

    // 2-seat room with allow_spectate = true, then host disables spectating via CONFIG
    let mut host2 = Peer::authenticated(&url).await;
    let mut req2 = create("host-2");
    req2["room_password_hex"] = json!("-");
    let created2 = host2.request(req2).await;
    let room2 = created2["room_id"].as_str().unwrap().to_string();
    let watched = watcher.request(json!({
        "type": "join", "watch": true, "room_id": room2, "identity": "watcher-1",
        "avatar": 0, "player_name_hex": "57", "room_password_hex": "-"
    })).await;
    assert_eq!(watched["type"], "joined");
    assert_eq!(VERSION, 47);
    let mut partner = Peer::authenticated(&url).await;
    let mut other = Peer::authenticated(&url).await;
    assert_eq!(partner.request(join(&room2, "partner-2", "-")).await["type"], "joined");
    for peer in [&mut host2, &mut partner] {
        peer.command("COOP_CAP 1 2").await;
    }
    let roster = host2.command("SYNC").await;
    let id = |seat: usize| roster.lines().find_map(|line| {
        line.strip_prefix(&format!("MEMBER {seat} ")).and_then(|tail| tail.split_ascii_whitespace().next())
    }).unwrap();
    assert_eq!(host2.command(&format!("COOP_INVITE 2 {}", id(2))).await, "OK\n");
    assert_eq!(partner.command(&format!("COOP_REPLY 1 {}", id(1))).await, "OK\n");
    let mut req = join(&room2, "other-2", "-");
    req["watch"] = json!(true);
    assert_eq!(other.request(req).await["type"], "joined");
    for peer in [&mut host2, &mut partner, &mut watcher, &mut other] {
        peer.command("CHAT SYNC").await;
    }
    assert_eq!(watcher.command("CHAT text 6869").await, "CHAT_OK text\n");
    assert_eq!(watcher.command("CHAT emoji wave").await, "CHAT_OK emoji\n");
    assert!(watcher.command("CHAT emoji wave").await.starts_with("CHAT_REJECTED EMOJI "));
    for peer in [&mut host2, &mut partner, &mut watcher, &mut other] {
        let sync = peer.command("SYNC").await;
        assert!(sync.contains("W(观战1) text 6869") && sync.contains("W(观战1) emoji wave"));
    }

    assert_eq!(host2.command("CONFIG 2 1 0 4e -").await, "OK\n");

    // Evicted watcher receives SPECTATE_DISABLED error
    let msg = timeout(Duration::from_secs(3), watcher.0.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    let evicted: Value = serde_json::from_str(msg.to_text().unwrap()).unwrap();
    assert_eq!(evicted["type"], "error");
    assert_eq!(evicted["code"], "SPECTATE_DISABLED");

    service.abort();
}

#[tokio::test]
async fn online_sync_short_circuit_and_mismatch_self_heal() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let settings =
        Settings::parse(br#"{"server_password":"server-secret","max_rooms":4}"#).unwrap();
    let service = tokio::spawn(super::serve(listener, settings));
    let url = format!("ws://{address}/game");
    let mut host = Peer::authenticated(&url).await;
    let created = host.request(create("sync-host")).await;
    assert_eq!(created["type"], "joined");

    let extract_rev = |reply: &str| -> u64 {
        reply
            .lines()
            .find_map(|l| l.strip_prefix("SYNC_REV "))
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap()
    };

    // SYNC 0 returns full snapshot + rev=1; next SYNC 1 short-circuits to SYNC_OK 1.
    let first = host.command("SYNC RESULTS ANIM 0").await;
    assert!(first.contains("ROOM W "));
    let rev1 = extract_rev(&first);
    assert_eq!(rev1, 1);
    assert_eq!(host.command(&format!("SYNC RESULTS ANIM {rev1}")).await, format!("SYNC_OK {rev1}\n"));

    // Discrete state change (AVATAR 2) invalidates baseline and advances rev.
    assert_eq!(host.command("AVATAR 2").await, "OK\n");
    let second = host.command(&format!("SYNC RESULTS ANIM {rev1}")).await;
    assert!(second.contains("ROOM W "));
    let rev2 = extract_rev(&second);
    assert_eq!(rev2, 2);
    assert_eq!(host.command(&format!("SYNC RESULTS ANIM {rev2}")).await, format!("SYNC_OK {rev2}\n"));

    // Mismatched rev on server side returns full snapshot + fresh rev; client self-heal sends SYNC 0.
    let mismatch = host.command("SYNC RESULTS ANIM 999").await;
    assert!(mismatch.contains("ROOM W "));
    let rev3 = extract_rev(&mismatch);
    assert_eq!(rev3, 3);
    let healed = host.command("SYNC RESULTS ANIM 0").await;
    assert!(healed.contains("ROOM W "));
    let rev4 = extract_rev(&healed);
    assert_eq!(rev4, 4);
    assert_eq!(host.command(&format!("SYNC RESULTS ANIM {rev4}")).await, format!("SYNC_OK {rev4}\n"));

    service.abort();
}

#[tokio::test]
async fn list_512_max_length_rooms_roundtrip_without_write_buffer_full() {
    let now = Instant::now();
    let settings =
        Settings::parse(br#"{"server_password":"server-secret","max_rooms":512}"#).unwrap();
    let rooms = std::sync::Arc::new(Rooms::new(settings.max_rooms, settings.empty_room_ttl));

    // Max allowed name length: 192 raw bytes = 384 hex characters for both room name and host name.
    let max_room_name_hex = "41".repeat(192);
    let max_host_name_hex = "42".repeat(192);
    assert_eq!(max_room_name_hex.len(), 384);
    assert_eq!(max_host_name_hex.len(), 384);

    let mut _holders = Vec::with_capacity(512);
    for idx in 1..=512u64 {
        let room_settings = RoomSettings::hosted(4, 2, &max_room_name_hex, "31323334").unwrap();
        let key = format!("host-key-{idx}");
        let identity = format!("host-id-{idx}");
        let profile = MemberProfile {
            extensions: &[],
            key: &key,
            identity: &identity,
            avatar: "1",
            name_hex: &max_host_name_hex,
            sunflower_trophy: 0,
        };
        let (_room_id, member) = rooms.create(idx, room_settings, profile, now).unwrap();
        _holders.push(member);
    }
    assert_eq!(rooms.list().len(), 512);

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let service = tokio::spawn(super::serve_with_rooms(listener, settings, rooms));

    // 1) Direct WebSocket /game List roundtrip must exceed old 256 KiB default and return all 512 rooms cleanly.
    let url = format!("ws://{address}/game");
    let mut client = Peer::authenticated(&url).await;
    client
        .0
        .send(Message::Text(json!({ "type": "list" }).to_string().into()))
        .await
        .unwrap();
    let raw_msg = timeout(Duration::from_secs(5), client.0.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    let text = raw_msg.to_text().unwrap();
    assert!(
        text.len() > 400_000 && text.len() < 1024 * 1024,
        "unexpected 512-room JSON payload length: {}",
        text.len()
    );
    let parsed: Value = serde_json::from_str(text).unwrap();
    assert_eq!(parsed["type"], "rooms");
    let listed = parsed["rooms"].as_array().unwrap();
    assert_eq!(listed.len(), 512);
    assert_eq!(listed[0]["name_hex"].as_str().unwrap().len(), 384);
    assert_eq!(listed[511]["host_name_hex"].as_str().unwrap().len(), 384);

    // 2) Exercise online_client FFI room-list query path with 1 MiB buffer (matching RelayOnline.cpp).
    #[cfg(feature = "online-client")]
    {
        use std::ffi::CString;
        let endpoint = CString::new(format!("http://{address}")).unwrap();
        let input = crate::online_client::EndpointInput::test_local(endpoint.as_ptr());
        let password = CString::new("server-secret").unwrap();
        let query = unsafe {
            crate::online_client::pvz_online_query_open(
                &input,
                password.as_ptr(),
                true,
                1, // Operation::Rooms
            )
        };
        assert!(!query.is_null());
        let mut out = vec![0u8; 1024 * 1024];
        let mut written = 0isize;
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        while tokio::time::Instant::now() < deadline {
            written = unsafe {
                crate::online_client::pvz_online_query_poll(query, out.as_mut_ptr(), out.len())
            };
            if written != 0 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        unsafe { crate::online_client::pvz_online_query_free(query) };
        assert!(written > 400_000, "online_client FFI Rooms poll failed or truncated: written={written}");
        let formatted = std::str::from_utf8(&out[..written as usize]).unwrap();
        let mut lines = formatted.lines();
        assert_eq!(lines.next(), Some("OK"));
        let room_lines: Vec<&str> = lines.collect();
        assert_eq!(room_lines.len(), 512);
        assert!(room_lines[0].contains(&max_room_name_hex));
        assert!(room_lines[511].contains(&max_host_name_hex));
    }

    service.abort();
}

#[tokio::test]
async fn online_v43_sunflower_trophy_create_join_watch_and_reject_invalid() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let settings = Settings::parse(br#"{"server_password":"server-secret"}"#).unwrap();
    let service = tokio::spawn(super::serve(listener, settings));
    let url = format!("ws://{address}/game");

    let mut host = Peer::authenticated(&url).await;
    // Invalid trophy (>= 3) on Create must be rejected
    let mut bad_create = create("host-bad");
    bad_create["sunflower_trophy"] = json!(3);
    assert_eq!(host.request(bad_create).await["code"], "INVALID");

    // Valid Create with Gold trophy (2)
    let mut create_req = create("host-gold");
    create_req["room_password_hex"] = json!("-");
    create_req["sunflower_trophy"] = json!(2);
    let created = host.request(create_req).await;
    assert_eq!(created["type"], "joined");
    let room_id = created["room_id"].as_str().unwrap().to_string();

    // Invalid trophy (>= 3) on Join must be rejected
    let mut bad_guest = Peer::authenticated(&url).await;
    let mut bad_join = join(&room_id, "guest-bad", "-");
    bad_join["sunflower_trophy"] = json!(3);
    assert_eq!(bad_guest.request(bad_join).await["code"], "INVALID");

    // Valid Join with Silver trophy (1)
    let mut guest = Peer::authenticated(&url).await;
    let mut guest_join = join(&room_id, "guest-silver", "-");
    guest_join["sunflower_trophy"] = json!(1);
    assert_eq!(guest.request(guest_join).await["type"], "joined");

    // Valid Watch with Gold trophy (2) -> transition to 2P coop on seat 2 -> inherits TROPHY 2
    let mut watcher = Peer::authenticated(&url).await;
    let mut watch_req = join(&room_id, "watcher-gold", "-");
    watch_req["watch"] = json!(true);
    watch_req["sunflower_trophy"] = json!(2);
    assert_eq!(watcher.request(watch_req).await["type"], "joined");

    for peer in [&mut host, &mut guest, &mut watcher] {
        peer.command("COOP_CAP 1 2").await;
    }
    let sync1 = host.command("SYNC").await;
    assert!(sync1.contains("MEMBER 1 ") && sync1.contains(" TROPHY 2 SEAT_MODIFIERS "), "sync1={sync1}");
    assert!(sync1.contains("MEMBER 2 ") && sync1.contains(" TROPHY 1 SEAT_MODIFIERS "), "sync1={sync1}");

    let guest_id = sync1
        .lines()
        .find_map(|line| line.strip_prefix("MEMBER 2 ").and_then(|t| t.split_ascii_whitespace().next()))
        .unwrap()
        .to_string();
    assert_eq!(watcher.command(&format!("COOP_INVITE 2 {guest_id}")).await, "OK\n");
    let watcher_id = guest
        .command("SYNC")
        .await
        .lines()
        .find_map(|line| line.strip_prefix("COOP_SELF ").and_then(|t| t.split_ascii_whitespace().nth(2)))
        .unwrap()
        .to_string();
    assert_eq!(guest.command(&format!("COOP_REPLY 1 {watcher_id}")).await, "OK\n");

    let sync2 = host.command("SYNC").await;
    assert!(
        sync2.lines().any(|line| line.starts_with("COOP_SEAT 2 1 ") && line.ends_with(" TROPHY 2 - 0")),
        "sync2={sync2}"
    );

    service.abort();
}

#[tokio::test]
async fn observer_waiting_room_full_lifecycle_sync_wake_and_v2_frames() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let settings =
        Settings::parse(br#"{"server_password":"server-secret","spectate_enabled":true}"#).unwrap();
    let service = tokio::spawn(super::serve(listener, settings));
    let game_url = format!("ws://{address}/game");
    let spectate_url = format!("ws://{address}/spectate");

    let mut host = Peer::authenticated(&game_url).await;
    let mut observer = Peer::authenticated(&game_url).await;

    let mut req = create("obs-flow-host");
    req["capacity"] = json!(1);
    req["allow_spectate"] = json!(true);
    req["room_password_hex"] = json!("-");
    let created = host.request(req).await;
    assert_eq!(created["type"], "joined");
    let room_id = created["room_id"].as_str().unwrap().to_string();

    // 1) Observer joins directly into observer seat while room is still in Waiting.
    let mut watch_req = join(&room_id, "obs-flow-watcher", "-");
    watch_req["watch"] = json!(true);
    assert_eq!(observer.request(watch_req).await["type"], "joined");
    let wait_sync = observer.command("SYNC").await;
    assert!(wait_sync.contains("WATCH_SELF 1\n"), "wait_sync={wait_sync}");
    assert!(wait_sync.contains("ROOM W "), "wait_sync={wait_sync}");

    // 2) Host starts match -> Phase::Loading (L). Observer SYNC carries STAGE, HELD_AUGMENTS, STATE (seat 0).
    assert_eq!(host.command("START").await, "OK\n");
    let load_sync = observer.command("SYNC").await;
    assert!(load_sync.contains("ROOM L 1 "), "load_sync={load_sync}");
    assert!(load_sync.contains("STAGE 1 "), "load_sync={load_sync}");
    assert!(load_sync.contains("HELD_AUGMENTS 1 "), "load_sync={load_sync}");
    assert!(load_sync.contains("STATE 0 0 R 0 1"), "load_sync={load_sync}");
    assert_eq!(observer.command("LOAD 1").await, "ERR WATCH_ROLE\n");

    // 3) Both host and observer bind /spectate right as match enters Choosing (C).
    assert_eq!(host.command("LOAD 1").await, "OK\n");
    assert_eq!(host.command("PLANT_PREVIEW 1 1 0 1 2").await, "OK\n");
    let draft_sync = observer.command("SYNC").await;
    assert!(draft_sync.contains("ROOM C 1 "), "draft_sync={draft_sync}");
    assert!(draft_sync.contains("PLANT_PREVIEW 1 "), "draft_sync={draft_sync}");
    assert!(draft_sync.contains("AUGMENT 1 "), "draft_sync={draft_sync}");
    assert!(draft_sync.contains("STATE 0 0 R 0 1"), "draft_sync={draft_sync}");

    assert_eq!(host.command("LOADOUT_PREVIEW 1 8 0,1,2 0,49,1,49").await, "OK\n");
    let choose_sync = observer.command("SYNC").await;
    assert!(choose_sync.contains("ROOM C 1 "), "choose_sync={choose_sync}");
    assert!(choose_sync.contains("AUGMENT 1 "), "choose_sync={choose_sync}");
    assert!(choose_sync.contains("LOADOUT 8 0,1,2 0,49,1,49"), "choose_sync={choose_sync}");
    assert!(choose_sync.contains("STATE 0 0 R 0 1"), "choose_sync={choose_sync}");
    assert_eq!(observer.command("PICK 1").await, "ERR WATCH_ROLE\n");

    let ticket_req = json!({"type": "spectate_ticket", "match_id": 1});
    let host_ticket = host.request(ticket_req.clone()).await;
    let obs_ticket = observer.request(ticket_req).await;
    let mut pub_ws = Peer::connect(&spectate_url).await;
    let mut obs_ws = Peer::connect(&spectate_url).await;
    assert_eq!(pub_ws.request(json!({"type": "bind", "ticket": host_ticket["ticket"]})).await["type"], "bound");
    assert_eq!(obs_ws.request(json!({"type": "bind", "ticket": obs_ticket["ticket"]})).await["type"], "bound");

    // Initial publish notice before observer subscribes has max_fps = 0.
    let initial_pub: Value = serde_json::from_str(pub_ws.next_message().await.to_text().unwrap()).unwrap();
    assert_eq!(initial_pub["type"], "publish");
    assert_eq!(initial_pub["max_fps"], 0);
    let _obs_init = obs_ws.next_message().await;

    // Observer subscribes to seat 1 (Watch + V2 CursorSub RC) during Choosing.
    obs_ws
        .0
        .send(Message::text(r#"{"type":"watch","seat":1,"generation":1}"#))
        .await
        .unwrap();
    let rc = crate::sync_v2::CursorSubV2 {
        target_seat: 1,
        switch_gen: 1,
        have_epoch: 0,
        have_seq: 0,
        flags: 0,
    }
    .encode();
    obs_ws.0.send(Message::binary(rc.to_vec())).await.unwrap();

    // Host immediately receives publish wake (max_fps > 0) during Choosing!
    let wake_pub: Value = serde_json::from_str(pub_ws.next_message().await.to_text().unwrap()).unwrap();
    assert_eq!(wake_pub["type"], "publish");
    assert!(wake_pub["max_fps"].as_u64().unwrap() > 0, "wake_pub={wake_pub}");

    // Host sends CoopIntro binary frame (Mutator Reveal / Seed Chooser preview) -> observer receives it!
    let intro_payload = b"CF\x0aobserver-mutator-reveal".to_vec();
    pub_ws.0.send(Message::binary(intro_payload.clone())).await.unwrap();
    let Message::Binary(intro_rx) = obs_ws.next_message().await else {
        panic!("expected CoopIntro frame on observer /spectate");
    };
    assert_eq!(intro_rx[0], 1);
    assert_eq!(intro_rx[9], 1);
    assert_eq!(&intro_rx[18..], intro_payload.as_slice());

    // 4) Host finishes augment & picks -> Choosing -> Playing (same match_id = 1).
    let tier = choose_sync
        .lines()
        .find(|line| line.starts_with("AUGMENT "))
        .unwrap()
        .split_ascii_whitespace()
        .nth(4)
        .unwrap();
    assert_eq!(host.command(&format!("AUGMENT 1 1 {tier} 1 0 3 -")).await, "OK\n");
    assert_eq!(host.command("PICK 1").await, "OK\n");
    let play_sync = observer.command("SYNC").await;
    assert!(play_sync.contains("ROOM P 1 "), "play_sync={play_sync}");
    assert!(play_sync.contains("STATE 1 0 R 0 1"), "play_sync={play_sync}");

    // 5) Host immediately sends RelaySync v2 I-Frame (seq=1) + P-Frame (seq=2) -> observer receives both with 0 drops!
    let mk_v2 = |seq: u32, base: u32| {
        crate::sync_v2::encode_single_frame_raw(
            base == 0,
            0,
            0,
            1,
            seq,
            base,
            seq * 3,
            &crate::sync_v2::SyncFramePayloadV2::default(),
        )
        .unwrap()
    };
    let iframe = mk_v2(1, 0);
    let pframe = mk_v2(2, 1);
    tokio::time::sleep(Duration::from_millis(25)).await;
    pub_ws.0.send(Message::binary(iframe)).await.unwrap();
    tokio::time::sleep(Duration::from_millis(25)).await;
    pub_ws.0.send(Message::binary(pframe)).await.unwrap();

    let mut received_seqs = Vec::new();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
    while received_seqs.len() < 2 && tokio::time::Instant::now() < deadline {
        let msg = obs_ws.next_message().await;
        if let Message::Binary(bin) = msg {
            // Online /spectate wraps frames in 18-byte envelope; V2 payload starts at offset 18.
            let body = if bin.len() > 18 && bin[0] == 1 { &bin[18..] } else { &bin[..] };
            if body.starts_with(b"RS") {
                for f in crate::sync_v2::unpack_sync_bundle(body).unwrap() {
                    let hdr = crate::sync_v2::RelaySyncHeaderV2::parse(f).unwrap();
                    received_seqs.push(hdr.frame_seq);
                }
            }
        }
    }
    assert_eq!(received_seqs, vec![1, 2], "observer must receive Stage 1 V2 I-frame and P-frame immediately");

    service.abort();
}

fn online_coin_match(rooms: &Rooms, now: Instant) -> (String, Membership, Membership, Membership, String) {
    let settings = RoomSettings::hosted_with_spectate(2, 0, false, "4e", "-").unwrap();
    let p1 = MemberProfile {
        extensions: &[],
        key: "k1",
        identity: "id1",
        avatar: "0",
        name_hex: "5031",
        sunflower_trophy: 0,
    };
    let p2 = MemberProfile {
        extensions: &[],
        key: "k2",
        identity: "id2",
        avatar: "1",
        name_hex: "5032",
        sunflower_trophy: 0,
    };
    let p3 = MemberProfile {
        extensions: &[],
        key: "k3",
        identity: "id3",
        avatar: "2",
        name_hex: "5033",
        sunflower_trophy: 0,
    };
    // Keep fixture connection IDs separate from the subsequently started /game server.
    let (room_id, m1) = rooms.create(101, settings, p1, now).unwrap();
    let m2 = rooms
        .attach(&room_id, 102, RoomAdmission::Join { profile: p2, password_hex: "-" }, now)
        .unwrap();
    assert_eq!(m1.command(&["COOP_CAP", "1", "2"], now), "COOP_CAPABLE 1 2\n");
    assert_eq!(m2.command(&["COOP_CAP", "1", "2"], now), "COOP_CAPABLE 1 2\n");

    // Extract Seat 2 member id from SYNC, invite Seat 2 as 2P partner of Seat 1, freeing Seat 2 for Player 3.
    let s1 = m1.command(&["SYNC", "0"], now);
    let seat2_id: String = s1
        .lines()
        .find(|l| l.starts_with("MEMBER 2 "))
        .unwrap()
        .split_ascii_whitespace()
        .nth(2)
        .unwrap()
        .to_owned();
    let seat1_id: String = s1
        .lines()
        .find(|l| l.starts_with("MEMBER 1 "))
        .unwrap()
        .split_ascii_whitespace()
        .nth(2)
        .unwrap()
        .to_owned();
    assert_eq!(m1.command(&["COOP_INVITE", "2", &seat2_id], now), "OK\n");
    assert_eq!(m2.command(&["COOP_REPLY", "1", &seat1_id], now), "OK\n");
    let m3 = rooms
        .attach(&room_id, 103, RoomAdmission::Join { profile: p3, password_hex: "-" }, now)
        .unwrap();
    assert_eq!(m3.command(&["COOP_CAP", "1", "2"], now), "COOP_CAPABLE 1 2\n");
    assert_eq!(m3.command(&["READY", "1"], now), "OK\n");
    assert_eq!(m1.command(&["START"], now), "OK\n");
    assert_eq!(m1.command(&["LOAD", "1"], now), "OK\n");
    assert_eq!(m3.command(&["LOAD", "1"], now), "OK\n");
    let c1 = m1.command(&["SYNC", "0"], now);
    let tier = c1
        .lines()
        .find(|l| l.starts_with("AUGMENT "))
        .unwrap()
        .split_ascii_whitespace()
        .nth(4)
        .unwrap()
        .to_owned();
    assert_eq!(m1.command(&["AUGMENT", "1", "1", &tier, "1", "0", "3", "-"], now), "OK\n");
    assert_eq!(m3.command(&["AUGMENT", "1", "1", &tier, "1", "0", "3", "-"], now), "OK\n");
    assert_eq!(m1.command(&["PICK", "1"], now), "OK\n");
    assert_eq!(m3.command(&["PICK", "1"], now), "OK\n");

    (room_id, m1, m2, m3, seat2_id)
}

#[tokio::test]
async fn online_waiting_coin_timeout_retries_before_real_refusal() {
    for reason in ["FULL", "STARTED"] {
        let rooms = std::sync::Arc::new(Rooms::new(16, Duration::from_secs(30)));
        let now = Instant::now();
        let (room_id, host, partner, guest, target) = online_coin_match(&rooms, now);
        drop(partner);
        for (batch, amount) in [("4294967297", "25"), ("4294967298", "40")] {
            assert_eq!(host.command(&["COOP_COINS", &target, batch, amount, "SHARED"], now),
                format!("COOP_COINS_ACCEPTED {batch}\n"));
        }
        let breach = "M 1 BREACH 1 4 0 38 12 0 0 0 0 0 ELEMENT 0 0 0 0 0 0 0 -1 -1 0 0 0 0 0";
        assert_eq!(guest.command(&breach.split_ascii_whitespace().collect::<Vec<_>>(), now), "BREACHED 1\n");
        let mut at = now;
        for _ in 0..20 {
            at += Duration::from_secs(4);
            guest.command(&["PING"], at);
            if host.command(&["SYNC", "0"], at).contains("ROOM W ") { break; }
        }
        for _ in 0..4 {
            at += Duration::from_secs(4);
            guest.command(&["PING"], at);
            host.command(&["PING"], at);
        }
        if reason == "STARTED" {
            assert_eq!(guest.command(&["LEAVE"], at), "LEFT\n");
            assert_eq!(host.command(&["START"], at), "OK\n");
        }
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("ws://{}/game", listener.local_addr().unwrap());
        let settings = Settings::parse(br#"{"server_password":"server-secret"}"#).unwrap();
        let service = tokio::spawn(super::serve_with_rooms(listener, settings, rooms.clone()));
        for saved in [false, true] {
            let mut peer = Peer::authenticated(&url).await;
            let reply = peer.request(json!({"type":"resume", "room_id":room_id, "resume_token":"k2"})).await;
            assert_eq!(reply, json!({"type":"command", "text":format!(
                "COOP_COINS_CREDIT 4294967297 25\nCOOP_COINS_CREDIT 4294967298 40\nERR {reason}\n")}));
            if saved {
                let ack = json!({"type":"command", "line":"COOP_COINS_SAVED 4294967298"});
                peer.0.send(Message::Text(ack.to_string().into())).await.unwrap();
                assert!(matches!(timeout(Duration::from_secs(2), peer.0.next()).await.unwrap(), Some(Ok(Message::Close(_)))));
            }
        }
        assert!(rooms.attach(&room_id, 110, RoomAdmission::Resume { key: "k2", extensions: &[] }, at).is_err());
        service.abort();
    }
}

#[tokio::test]
async fn online_kick_vote_eviction_flushes_pending_and_queued_coin_credits_on_revocation() {
    let rooms = std::sync::Arc::new(Rooms::new(16, Duration::from_secs(30)));
    let now = Instant::now();
    let (room_id, m1, mut m2, m3, seat2_id) = online_coin_match(&rooms, now);
    // Seat 1 sends two COOP_COINS transfers to 2P (creating both pending_coin_credit and queued_coin_credit).
    let b1 = (1u64 << 32) | 1;
    let b2 = (1u64 << 32) | 2;
    let b1s = b1.to_string();
    let b2s = b2.to_string();
    assert_eq!(m1.command(&["COOP_COINS", &seat2_id, &b1s, "25"], now), format!("COOP_COINS_ACCEPTED {b1}\n"));
    assert_eq!(m1.command(&["COOP_COINS", &seat2_id, &b2s, "40"], now), format!("COOP_COINS_ACCEPTED {b2}\n"));

    // Seat 1 disconnects (Drop uses Instant::now(), slightly after `now`); advance to +31s so 30s threshold is reached.
    drop(m1);
    for sec in [5, 10, 15, 20, 25, 30, 31] {
        let t = now + Duration::from_secs(sec);
        assert_eq!(m3.command(&["PING"], t), "PONG\n");
        assert_eq!(m2.command(&["PING"], t), "PONG\n");
    }
    let t_vote = now + Duration::from_secs(31);
    assert_eq!(m3.command(&["KICK_VOTE_CAST", "1", "yes"], t_vote), "OK\n");

    // HostedRoom::update() must immediately deliver Revocation with BOTH coin batches to 2P.
    let rev = m2
        .revoked
        .try_recv()
        .expect("2P must be revoked immediately")
        .expect("revocation payload");
    assert_eq!(rev.code, "COOP_HOST_KICKED");
    assert_eq!(rev.coin_credits, vec![(b1, 25), (b2, 40)]);
    drop(m2);
    let claim = rooms.attach(&room_id, 4, RoomAdmission::Resume { key: "k2", extensions: &[] }, t_vote).unwrap();
    assert_eq!(claim.settlement_reply().unwrap(),
        format!("COOP_COINS_CREDIT {b1} 25\nCOOP_COINS_CREDIT {b2} 40\nERR COOP_HOST_KICKED\n"));
    assert!(!claim.acknowledge_coins(&format!("COOP_COINS_SAVED {b1}")));
    drop(claim);

    // Exercise the actual authenticated /game admission, terminal write and
    // receipt-only read. No JOINED, seat allocation or config fetch on replay.
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("ws://{}/game", listener.local_addr().unwrap());
    let settings = Settings::parse(br#"{"server_password":"server-secret"}"#).unwrap();
    let service = tokio::spawn(super::serve_with_rooms(listener, settings, rooms.clone()));
    let mut peer = Peer::authenticated(&url).await;
    let reply = peer.request(json!({"type":"resume", "room_id":room_id, "resume_token":"k2"})).await;
    assert_eq!(reply, json!({"type":"command", "text":format!(
        "COOP_COINS_CREDIT {b1} 25\nCOOP_COINS_CREDIT {b2} 40\nERR COOP_HOST_KICKED\n")}));
    let ack = json!({"type":"command", "line":format!("COOP_COINS_SAVED {b2}")});
    peer.0.send(Message::Text(ack.to_string().into())).await.unwrap();
    assert!(matches!(timeout(Duration::from_secs(2), peer.0.next()).await.unwrap(), Some(Ok(Message::Close(_)))));
    service.abort();
    assert!(matches!(rooms.attach(&room_id, 5, RoomAdmission::Resume { key: "k2", extensions: &[] }, t_vote),
        Err("COOP_HOST_KICKED")));
}

#[path = "config_tests.rs"]
mod config_tests;
