//! Test peer for Run-RelaySyncV2Tests.ps1. Feed the client's battle line to a
//! real room and return only the acknowledgement and undelivered gift refund.
use pvz_relay::room_service::{MemberProfile, RoomAdmission, RoomSettings, RoomState};
use std::time::Instant;

fn main() {
    let now = Instant::now();
    let settings = RoomSettings::hosted(3, 0, "41", "-").unwrap();
    let mut room = RoomState::new("gift".into(), settings, now);
    for (id, key) in [(1, "host"), (2, "recipient"), (3, "other")] {
        let profile = MemberProfile {
            extensions: &[],
            key,
            identity: key,
            avatar: "0",
            name_hex: "41",
            sunflower_trophy: 0,
        };
        let admission = if id == 1 {
            RoomAdmission::Host(profile)
        } else {
            RoomAdmission::Join {
                profile,
                password_hex: "-",
            }
        };
        room.admit(id, admission, now).unwrap();
    }
    let mut command =
        |id, line: &str| room.command(id, &line.split_ascii_whitespace().collect::<Vec<_>>(), now);
    for id in 2..=3 {
        assert_eq!(command(id, "READY 1"), "OK\n");
    }
    assert_eq!(command(1, "START"), "OK\n");
    for id in 1..=3 {
        assert_eq!(command(id, "LOAD 1"), "OK\n");
    }
    let snapshot = command(1, "SYNC");
    let tier = snapshot
        .lines()
        .find(|l| l.starts_with("AUGMENT "))
        .unwrap()
        .split_whitespace()
        .nth(4)
        .unwrap();
    for id in 1..=3 {
        assert_eq!(command(id, &format!("AUGMENT 1 1 {tier} 1 0 3 -")), "OK\n");
        assert_eq!(command(id, "PICK 1"), "OK\n");
    }
    for id in 1..=2 {
        assert_eq!(command(id, "M 1 CARDREADY HEX"), "OK\n");
    }
    let gift = std::env::args().skip(1).collect::<Vec<_>>().join(" ");
    let ack = command(1, &gift);
    assert!(ack.starts_with("GIFTED "));
    assert_eq!(command(2, "LEAVE"), "LEFT\n");
    let sync = command(1, "SYNC");
    let refund = sync.lines().find(|l| l.starts_with("REFUND ")).unwrap();
    println!("{ack}{refund}");
}
