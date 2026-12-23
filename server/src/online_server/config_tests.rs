use super::super::config::{Candidate, discover};
use super::{Peer, create};
use std::{fs, time::Duration};

#[test]
fn discovery_keeps_legacy_json_and_prioritizes_yaml() {
    let dir = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
    fs::create_dir(&dir).unwrap();
    assert!(discover(&dir).is_err());
    for (ext, text, rooms) in [
        ("json", "\u{feff}{\"max_rooms\":12}", 12),
        ("yml", "# 中文注释\nmax_rooms: 23", 23),
        ("yaml", "\u{feff}max_rooms: 34 # 房间数", 34),
    ] {
        let path = dir.join(format!("pvz-relay-server.{ext}"));
        fs::write(&path, text).unwrap();
        assert_eq!(discover(&dir).unwrap(), path);
        assert_eq!(Candidate::read(&path).unwrap().settings.max_rooms, rooms);
    }
    let path = discover(&dir).unwrap();
    fs::write(&path, "max_rooms: 0").unwrap();
    assert!(Candidate::read(&discover(&dir).unwrap()).is_err());
    for ext in ["yaml", "yml", "json"] {
        fs::remove_file(dir.join(format!("pvz-relay-server.{ext}"))).unwrap();
    }
    fs::remove_dir(dir).unwrap();
}

#[tokio::test]
async fn five_second_reload_keeps_rooms_and_last_valid_capacity() {
    let path = std::env::temp_dir().join(format!("{}.yaml", uuid::Uuid::new_v4()));
    let replace = |text| {
        let tmp = path.with_extension("tmp");
        fs::write(&tmp, text).unwrap();
        fs::rename(tmp, &path).unwrap();
    };
    replace("max_rooms: 1");
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("ws://{}/game", listener.local_addr().unwrap());
    let task = tokio::spawn(super::super::serve_with_stats(
        listener,
        Candidate::read(&path).unwrap().settings,
        None,
        Some(path.clone()),
    ));
    let mut host = Peer::authenticated(&url).await;
    let mut next = Peer::authenticated(&url).await;
    assert!(host.request(create("host-id")).await["room_id"].is_string());
    assert_eq!(
        next.request(create("other-id")).await["code"],
        "SERVER_FULL"
    );
    replace("max_rooms: 2");
    tokio::time::sleep(Duration::from_millis(5500)).await;
    assert!(next.request(create("other-id")).await["room_id"].is_string());
    assert_eq!(host.command("PING").await, "PONG\n");
    replace("max_rooms: 3\n  bind: 127.0.0.1:8765");
    tokio::time::sleep(Duration::from_millis(5500)).await;
    assert_eq!(host.command("PING").await, "PONG\n");
    let mut extra = Peer::authenticated(&url).await;
    assert_eq!(
        extra.request(create("extra-id")).await["code"],
        "SERVER_FULL"
    );
    task.abort();
    fs::remove_file(path).unwrap();
}
