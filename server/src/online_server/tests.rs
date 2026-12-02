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

use super::{config::Settings, protocol::VERSION, rooms::Rooms};

#[test]
fn empty_rooms_release_capacity_but_reserved_members_can_resume() {
    let now = Instant::now();
    let rooms = Rooms::new(1, Duration::from_secs(1));
    let settings = || RoomSettings::hosted(2, 0, "74657374", "-").unwrap();
    let host = MemberProfile {
        key: "host-token",
        identity: "host-id",
        avatar: "0",
        name_hex: "686f7374",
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
            RoomAdmission::Resume { key: host.key },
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
            RoomAdmission::Resume { key: host.key },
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
    assert_eq!(
        health,
        json!({"status":"ok", "protocol_version":VERSION, "requires_password":true, "spectate_enabled":false})
    );

    let url = format!("ws://{address}/game");
    let mut wrong = Peer::connect(&url).await;
    assert_eq!(
        wrong
            .request(json!({"type":"hello", "protocol_version":VERSION, "server_password":"wrong"}))
            .await["code"],
        "SERVER_PASSWORD"
    );

    let mut host = Peer::authenticated(&url).await;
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

#[tokio::test]
async fn spectate_requires_a_live_game_ticket_and_keeps_game_requests_separate() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let settings = Settings::parse(br#"{"server_password":"server-secret","spectate_enabled":true,"spectate_publish_max_fps":12,"spectate_publish_bytes_per_sec":40000}"#).unwrap();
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
    let _ = viewer.next_message().await;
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
    assert_eq!(notice["max_fps"], 12);
    assert_eq!(notice["max_bytes_per_sec"], 40000);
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

impl Peer {
    async fn next_message(&mut self) -> Message {
        timeout(Duration::from_secs(3), self.0.next())
            .await
            .unwrap()
            .unwrap()
            .unwrap()
    }
}
