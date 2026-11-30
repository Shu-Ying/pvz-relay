use std::{
    net::SocketAddr,
    time::{Duration, Instant},
};

use tokio::sync::mpsc;

use super::config::Settings;
use super::ice::IceConfig;
use super::protocol::{Command, JoinRequest, Path, Room, ServerMessage, Version};
use super::state::{Broker, Peer, Session};

const OWNER_KEY: &str = "owner-key-0123456789";
const ROOM_ID: &str = "98e285b8d8453a81da314516785fc006";

#[test]
fn config_requires_an_explicit_turn_setting() {
    assert!(Settings::parse(br#"{}"#).is_err());
    let settings = Settings::parse(br#"{"turn":null}"#).unwrap();
    assert_eq!(
        settings.bind,
        "127.0.0.1:8765".parse::<SocketAddr>().unwrap()
    );
    assert!(!settings.ice.issues_turn(&[Path::Relay]));
}

#[test]
fn config_accepts_a_utf8_byte_order_mark() {
    let settings = Settings::parse(b"\xef\xbb\xbf{\"turn\":null}").unwrap();
    assert!(!settings.ice.issues_turn(&[Path::Relay]));
}

#[test]
fn config_requires_a_turn_secret_and_usable_udp_urls() {
    for turn in [
        r#"{"urls":["turn:relay.example.test"]}"#,
        r#"{"urls":["turn:relay.example.test"],"secret":" "}"#,
        r#"{"urls":[],"secret":"test"}"#,
        r#"{"urls":["turn:relay.example.test?transport=tcp"],"secret":"test"}"#,
        r#"{"urls":["turns:relay.example.test"],"secret":"test"}"#,
        r#"{"urls":["turn::3478"],"secret":"test"}"#,
        r#"{"urls":["turn:relay.example.test:65536"],"secret":"test"}"#,
        r#"{"urls":["turn:relay.example.test:0"],"secret":"test"}"#,
        r#"{"urls":["turn:relay.example.test/path"],"secret":"test"}"#,
    ] {
        let json = format!(r#"{{"turn":{turn}}}"#);
        assert!(Settings::parse(json.as_bytes()).is_err(), "{turn}");
    }
    let settings = Settings::parse(
        br#"{
            "bind":"[::1]:8766",
            "trusted_proxy":"::ffff:127.0.0.1",
            "stun_urls":["stun:stun.example.test"],
            "turn":{"urls":["turn:[2001:db8::1]:3478?transport=udp"],"secret":"test"}
        }"#,
    )
    .unwrap();
    assert_eq!(settings.bind, "[::1]:8766".parse::<SocketAddr>().unwrap());
    assert_eq!(settings.trusted_proxy, Some("127.0.0.1".parse().unwrap()));
    assert!(settings.ice.issues_turn(&[Path::Relay]));
}

#[test]
fn config_parse_errors_keep_raw_input_out_of_diagnostics() {
    let error = Settings::parse(br#"{"turn":{"never-log-this":"test"}}"#)
        .err()
        .unwrap();
    let message = error.to_string();
    assert!(!message.contains("never-log-this"));
    assert!(message.contains("line 1"));
}

#[cfg(feature = "turn-server")]
#[test]
fn turn_auth_verifies_host_and_guest_credentials_issued_by_signaling() {
    use pvz_relay::turn_server::TurnAuth;
    use stun::{
        agent::TransactionId,
        integrity::MessageIntegrity,
        message::{CLASS_REQUEST, METHOD_ALLOCATE, Message, MessageType},
    };
    use turn::auth::AuthHandler;

    let secret = b"test shared secret ";
    let realm = "turn.example.test";
    let source = "198.51.100.1:50000".parse().unwrap();
    let ice = IceConfig::with_turn(
        Vec::new(),
        vec!["turn:turn.example.test:3478".into()],
        secret,
    );
    let (host, guest) = ice.for_join(&[Path::Relay], true).unwrap();
    assert_eq!((host.len(), guest.len()), (1, 1));
    assert!(host[0].username.ends_with("-host"));
    assert!(guest[0].username.ends_with("-guest"));
    let auth = TurnAuth::new(secret);
    let wrong_auth = TurnAuth::new(b"wrong secret");

    for server in host.into_iter().chain(guest) {
        let client = MessageIntegrity::new_long_term_integrity(
            server.username.clone(),
            realm.to_owned(),
            server.credential,
        );
        let mut request = Message::new();
        request
            .build(&[
                Box::new(TransactionId::new()),
                Box::new(MessageType::new(METHOD_ALLOCATE, CLASS_REQUEST)),
                Box::new(client),
            ])
            .unwrap();
        let key = auth.auth_handle(&server.username, realm, source).unwrap();
        assert!(MessageIntegrity(key).check(&mut request).is_ok());
        let key = wrong_auth
            .auth_handle(&server.username, realm, source)
            .unwrap();
        assert!(MessageIntegrity(key).check(&mut request).is_err());
    }
}

fn connect(id: u64) -> (Session, mpsc::Receiver<ServerMessage>) {
    let (outgoing, incoming) = mpsc::channel(8);
    (
        Session::new(Peer { id, outgoing }, "198.51.100.1".parse().unwrap()),
        incoming,
    )
}

fn hello(app_version: &str) -> Command {
    Command::Hello(Version {
        protocol_version: 4,
        signaling_version: 1,
        app_version: app_version.to_owned(),
    })
}

fn register(owner_key: &str) -> Command {
    Command::Register {
        room: Room {
            room_id: ROOM_ID.to_owned(),
            name: "Sunflowers".to_owned(),
            host: "Host".to_owned(),
            occupied: 1,
            capacity: 2,
            has_password: true,
            joinable: true,
        },
        owner_key: owner_key.to_owned(),
        resume_keys: Vec::new(),
    }
}

fn join(attempt_id: &str) -> Command {
    Command::Join(JoinRequest {
        room_id: ROOM_ID.to_owned(),
        attempt_id: attempt_id.to_owned(),
        resume: false,
        peer_key: "joining-player".to_owned(),
        paths: vec![Path::Direct, Path::Relay],
    })
}

fn rooms(broker: &mut Broker, guest: &mut Session, now: Instant) -> usize {
    match broker.dispatch(guest, Command::ListRooms, now) {
        Some(ServerMessage::Rooms { rooms }) => rooms.len(),
        _ => panic!("room list expected"),
    }
}

#[test]
fn disconnected_owner_can_reclaim_hidden_room_before_lease_expires() {
    let now = Instant::now();
    let mut broker = Broker::new(IceConfig::default());
    let (mut host, _host_events) = connect(1);
    let (mut guest, _guest_events) = connect(2);
    let (mut reconnect, _reconnect_events) = connect(3);
    for session in [&mut host, &mut guest, &mut reconnect] {
        broker.dispatch(session, hello("same-build"), now);
    }

    assert!(matches!(
        broker.dispatch(&mut reconnect, register("wrong-key-0123456789"), now),
        Some(ServerMessage::Error {
            code: "UNAUTHORIZED",
            ..
        })
    ));
    assert!(matches!(
        broker.dispatch(&mut host, register(OWNER_KEY), now),
        Some(ServerMessage::Registered { .. })
    ));
    assert_eq!(rooms(&mut broker, &mut guest, now), 1);
    broker.disconnect(&host);
    assert_eq!(rooms(&mut broker, &mut guest, now), 0);

    assert!(matches!(
        broker.dispatch(&mut reconnect, register("wrong-key-0123456789"), now),
        Some(ServerMessage::Error {
            code: "UNAUTHORIZED",
            ..
        })
    ));
    assert!(matches!(
        broker.dispatch(&mut reconnect, register(OWNER_KEY), now),
        Some(ServerMessage::Registered { .. })
    ));
    assert_eq!(rooms(&mut broker, &mut guest, now), 1);
    assert_eq!(
        rooms(&mut broker, &mut guest, now + Duration::from_secs(45)),
        0
    );
}

#[test]
fn different_app_version_cannot_discover_or_negotiate_room() {
    let now = Instant::now();
    let mut broker = Broker::new(IceConfig::default());
    let (mut host, mut host_events) = connect(1);
    let (mut guest, _guest_events) = connect(2);
    broker.dispatch(&mut host, hello("host-build"), now);
    broker.dispatch(&mut host, register(OWNER_KEY), now);
    broker.dispatch(&mut guest, hello("guest-build"), now);

    assert_eq!(rooms(&mut broker, &mut guest, now), 0);
    assert!(matches!(
        broker.dispatch(&mut guest, join("attempt"), now),
        Some(ServerMessage::Error {
            code: "VERSION",
            ..
        })
    ));
    assert!(host_events.try_recv().is_err());
}

#[test]
fn register_and_list_wire_messages_publish_metadata_and_versions() {
    let now = Instant::now();
    let mut broker = Broker::new(IceConfig::default());
    let (mut host, _host_events) = connect(1);
    let hello = serde_json::from_str::<Command>(
        r#"{"type":"hello","protocol_version":4,"signaling_version":1,"app_version":"same-build"}"#,
    )
    .unwrap();
    assert!(matches!(
        broker.dispatch(&mut host, hello, now),
        Some(ServerMessage::HelloOk)
    ));
    let register = serde_json::from_str::<Command>(
        r#"{"type":"register","room":{"room_id":"98e285b8d8453a81da314516785fc006","name":"Sunflowers","host":"Host","occupied":1,"capacity":2,"has_password":true,"joinable":true},"owner_key":"owner-key-0123456789","resume_keys":["accepted-seat-key"]}"#,
    )
    .unwrap();
    assert!(matches!(
        broker.dispatch(&mut host, register, now),
        Some(ServerMessage::Registered { .. })
    ));
    let list = broker.dispatch(&mut host, Command::ListRooms, now).unwrap();
    assert_eq!(
        serde_json::to_value(list).unwrap(),
        serde_json::json!({
            "type": "rooms",
            "rooms": [{
                "room_id": ROOM_ID, "name": "Sunflowers", "host": "Host", "occupied": 1,
                "capacity": 2, "has_password": true, "joinable": true, "protocol_version": 4,
                "signaling_version": 1, "app_version": "same-build"
            }]
        })
    );
}

#[test]
fn full_room_accepts_recent_join_retry_and_blocks_unknown_resume() {
    let now = Instant::now();
    let mut broker = Broker::new(IceConfig::with_turn(
        vec![],
        vec!["turn:relay.example.test".to_owned()],
        b"example-shared-secret",
    ));
    let (mut host, mut host_events) = connect(1);
    let (mut guest, _guest_events) = connect(2);
    let (mut stranger, _stranger_events) = connect(3);
    for session in [&mut host, &mut guest, &mut stranger] {
        broker.dispatch(session, hello("same-build"), now);
    }
    broker.dispatch(&mut host, register(OWNER_KEY), now);
    assert!(matches!(
        broker.dispatch(&mut guest, join("first-attempt"), now),
        Some(ServerMessage::JoinReady { .. })
    ));
    host_events.try_recv().unwrap();

    let Command::Register { mut room, .. } = register(OWNER_KEY) else {
        unreachable!()
    };
    room.occupied = room.capacity;
    room.joinable = false;
    broker.dispatch(
        &mut host,
        Command::Heartbeat {
            room_id: room.room_id.clone(),
            room,
            resume_keys: Vec::new(),
        },
        now,
    );
    assert!(matches!(
        broker.dispatch(&mut guest, join("retry"), now + Duration::from_secs(10)),
        Some(ServerMessage::JoinReady { .. })
    ));
    host_events.try_recv().unwrap();
    assert!(matches!(
        broker.dispatch(
            &mut guest,
            join("expired-retry"),
            now + Duration::from_secs(12)
        ),
        Some(ServerMessage::Error { code: "FULL", .. })
    ));

    let Command::Join(mut resume) = join("unauthorized-resume") else {
        unreachable!()
    };
    resume.peer_key = "unknown-player".to_owned();
    resume.resume = true;
    assert!(matches!(
        broker.dispatch(&mut stranger, Command::Join(resume), now),
        Some(ServerMessage::Error {
            code: "UNAUTHORIZED",
            ..
        })
    ));
    assert!(host_events.try_recv().is_err());
}

#[test]
fn active_join_issues_individual_credentials_and_rejects_third_socket() {
    let now = Instant::now();
    let settings = Settings::parse(
        br#"{"turn":{"urls":["turn:relay.example.test"],"secret":"example-shared-secret"}}"#,
    )
    .unwrap();
    let mut broker = Broker::new(settings.ice);
    let (mut host, mut host_events) = connect(1);
    let (mut guest, mut guest_events) = connect(2);
    let (mut stranger, _stranger_events) = connect(3);
    for session in [&mut host, &mut guest, &mut stranger] {
        broker.dispatch(session, hello("same-build"), now);
    }
    broker.dispatch(&mut host, register(OWNER_KEY), now);

    let Some(ServerMessage::JoinReady {
        ice_servers: guest_ice,
        ..
    }) = broker.dispatch(&mut guest, join("attempt"), now)
    else {
        panic!("join credentials expected");
    };
    let ServerMessage::JoinRequested {
        ice_servers: host_ice,
        ..
    } = host_events.try_recv().unwrap()
    else {
        panic!("host credentials expected");
    };
    assert_eq!(host_ice[0].urls, ["turn:relay.example.test"]);
    assert_ne!(host_ice[0].username, guest_ice[0].username);
    assert_ne!(host_ice[0].credential, guest_ice[0].credential);
    assert!(matches!(
        broker.dispatch(&mut stranger, join("attempt"), now),
        Some(ServerMessage::Error { code: "BUSY", .. })
    ));
    assert!(matches!(
        broker.dispatch(
            &mut stranger,
            Command::Cancel {
                attempt_id: "attempt".to_owned()
            },
            now
        ),
        Some(ServerMessage::Error {
            code: "UNAUTHORIZED",
            ..
        })
    ));
    assert!(guest_events.try_recv().is_err());
    broker.disconnect(&guest);
    assert!(matches!(
        host_events.try_recv(),
        Ok(ServerMessage::Cancel { .. })
    ));
}
