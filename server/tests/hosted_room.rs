use std::time::{Duration, Instant};

use pvz_relay::room_service::{MemberProfile, RoomAdmission, RoomSettings, RoomState};

#[test]
fn host_leaving_a_live_match_preserves_the_match_and_promotes_the_next_seat() {
    let now = Instant::now();
    let mut room = hosted_room(now);
    start(&mut room, now);
    assert_eq!(room.command(1, &["LEAVE"], now), "LEFT\n");
    let sync = room.command(2, &["SYNC"], now);
    assert!(sync.contains("ROOM P 1 2 0 0 2 2 "));
    assert!(sync.contains("STATE 1 0 R "));
}

#[test]
fn host_expiry_releases_the_pause_and_keeps_the_live_match() {
    let now = Instant::now();
    let mut room = hosted_room(now);
    start(&mut room, now);
    room.disconnect(1, now);
    for seconds in [0, 5, 10, 15, 20, 25] {
        let sync = room.command(2, &["SYNC"], now + Duration::from_secs(seconds));
        assert!(sync.contains("ROOM P 1 2 0 0 2 1 "));
        assert!(sync.contains("STATE 0 1 R "));
    }
    let expired = now + Duration::from_secs(30);
    let sync = room.command(2, &["SYNC"], expired);
    assert!(sync.contains("ROOM P 1 2 0 0 2 1 "));
    assert!(sync.contains("STATE 0 1 R "));
    assert!(sync.contains("KICK_VOTE 1 1 1 30000 0 0 1 1 -1\n"));
    assert_eq!(room.command(2, &["KICK_VOTE_CAST", "1", "yes"], expired), "OK\n");
    let after_kick = room.command(2, &["SYNC"], expired);
    assert!(after_kick.contains("ROOM P 1 2 0 0 2 2 "));
    assert!(after_kick.contains("STATE 1 0 R "));
    assert_eq!(
        room.admit(3, RoomAdmission::Resume { extensions: &[], key: "host-key" }, expired),
        Err("VOTE_KICKED")
    );
}

#[test]
fn the_first_reserved_member_to_resume_becomes_host_when_no_one_is_online() {
    let now = Instant::now();
    let mut room = hosted_room(now);
    room.disconnect(1, now);
    room.disconnect(2, now + Duration::from_secs(5));
    let resume = now + Duration::from_secs(16);
    room.admit(3, RoomAdmission::Resume { extensions: &[], key: "guest-key" }, resume)
        .unwrap();
    assert!(
        room.command(3, &["SYNC"], resume)
            .contains("ROOM W 0 2 0 0 2 2 ")
    );
    assert_eq!(room.command(3, &["START"], resume), "OK\n");
}

#[test]
fn kicked_guest_keeps_the_removal_reason_through_start() {
    let now = Instant::now();
    let mut room = hosted_room(now);
    assert_eq!(room.command(1, &["KICK", "2", "2"], now), "OK\n");
    assert_eq!(room.command(1, &["START"], now), "OK\n");
    assert_eq!(
        room.admit(3, RoomAdmission::Resume { extensions: &[], key: "guest-key" }, now),
        Err("KICKED")
    );
    assert_eq!(
        room.admit(4, RoomAdmission::Resume { extensions: &[], key: "guest-key" }, now + Duration::from_secs(30)),
        Err("SESSION")
    );
}

fn hosted_room(now: Instant) -> RoomState {
    let mut room = RoomState::new(
        "room".into(),
        RoomSettings::hosted(2, 0, "74657374", "-").unwrap(),
        now,
    );
    let profile = |key, identity| MemberProfile {
        extensions: &[],
        key,
        identity,
        avatar: "0",
        name_hex: "706c61796572",
        sunflower_trophy: 0,
    };
    room.admit(1, RoomAdmission::Host(profile("host-key", "host-id")), now)
        .unwrap();
    room.admit(
        2,
        RoomAdmission::Join {
            profile: profile("guest-key", "guest-id"),
            password_hex: "-",
        },
        now,
    )
    .unwrap();
    room
}

fn start(room: &mut RoomState, now: Instant) {
    assert_eq!(room.command(2, &["READY", "1"], now), "OK\n");
    assert_eq!(room.command(1, &["START"], now), "OK\n");
    for id in [1, 2] {
        assert_eq!(room.command(id, &["LOAD", "1"], now), "OK\n");
    }
    for id in [1, 2] {
        let sync = room.command(id, &["SYNC"], now);
        let tier = sync.lines().find(|line| line.starts_with("AUGMENT "))
            .unwrap().split_ascii_whitespace().nth(4).unwrap();
        assert_eq!(room.command(id, &["AUGMENT", "1", "1", tier, "1", "0", "3", "-"], now), "OK\n");
        assert_eq!(room.command(id, &["PICK", "1"], now), "OK\n");
    }
}
