use std::time::Instant;

use pvz_relay::room_service::{MemberProfile, RoomAdmission, RoomSettings, RoomState};

#[test]
fn admitted_members_use_the_same_room_commands_without_a_listener() {
    let now = Instant::now();
    let settings = RoomSettings::parse(&["2", "1", "27015", "526f6f6d", "7077"]).unwrap();
    let mut room = RoomState::new("shared-room".into(), settings, now);
    let host = MemberProfile {
        extensions: &[],
        key: "host-key",
        identity: "host-id",
        avatar: "0",
        name_hex: "486f7374",
        sunflower_trophy: 0,
    };
    let guest = MemberProfile {
        extensions: &[],
        key: "guest-key",
        identity: "guest-id",
        avatar: "1",
        name_hex: "4775657374",
        sunflower_trophy: 0,
    };

    room.admit(1, RoomAdmission::Host(host), now).unwrap();
    assert_eq!(
        room.admit(
            2,
            RoomAdmission::Join {
                profile: guest,
                password_hex: "-"
            },
            now
        ),
        Err("PASSWORD")
    );
    room.admit(
        2,
        RoomAdmission::Join {
            profile: guest,
            password_hex: "7077",
        },
        now,
    )
    .unwrap();
    assert_eq!(room.command(2, &["START"], now), "ERR NOT_HOST\n");
    assert_eq!(room.command(2, &["READY", "1"], now), "OK\n");
    room.disconnect(2, now);
    room.admit(3, RoomAdmission::Resume { extensions: &[], key: guest.key }, now)
        .unwrap();
    room.disconnect(2, now);
    assert_eq!(room.command(3, &["PING"], now), "PONG\n");
    assert_eq!(room.command(1, &["CLOSE"], now), "CLOSED\n");
    assert_eq!(room.command(3, &["SYNC"], now), "ERR CLOSED\n");
}
