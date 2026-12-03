use std::time::{Duration, Instant};

use super::{ROOM_HANDSHAKE_VERSION, RoomSettings, RoomState};

#[test]
fn enemy_hex_nodes_follow_regular_stage_order() {
    use crate::stage::{Difficulty, StageMap, stages_for_difficulty};
    use super::enemy_hex::tier_at;
    let schedules: &[(Difficulty, &[(usize, usize)])] = &[
        (Difficulty::Fast, &[(3, 1), (5, 2)]),
        (Difficulty::Normal, &[(3, 1), (5, 2), (7, 3)]),
        (Difficulty::Hard, &[(4, 1), (7, 2), (10, 2), (12, 3)]),
        (Difficulty::Extreme, &[(3, 1), (5, 2), (8, 2), (10, 3), (12, 3)]),
    ];
    for &(difficulty, expected) in schedules {
        let mut stages = stages_for_difficulty(difficulty).to_vec();
        let mut lightning = stages[0];
        lightning.map = StageMap::Lightning;
        stages.insert(1, lightning);
        let nodes = (0..stages.len()).filter_map(|index| {
            let regular = index + 1 - usize::from(index >= 1);
            tier_at(difficulty, &stages, index).map(|tier| (regular, tier))
        }).collect::<Vec<_>>();
        assert_eq!(nodes, expected);
        assert_eq!(tier_at(difficulty, &stages, 1), None);
    }
}

#[test]
fn enemy_hex_vote_waits_for_rewards_allows_changes_and_persists() {
    let (mut room, now) = room(&["3", "0", "27015", "-", "-"]);
    for (token, key) in [(2, "guest-two"), (3, "guest-three")] {
        join(&mut room, token, key, key, "-", now).unwrap();
    }
    start(&mut room, now, &[2, 3]);
    room.run.as_mut().unwrap().stages = crate::stage::stages_for_difficulty(crate::stage::Difficulty::Fast).to_vec();
    room.advance_to_next_stage(now);
    room.advance_to_next_stage(now);
    for seat in 1..=3 {
        assert_eq!(command(&mut room, seat as u64, "LOAD 3", now), "OK\n");
        for slot in &mut room.member_mut(seat).augments {
            slot.draft.status = 3;
        }
    }
    assert_eq!(command(&mut room, 1, "PICK 3", now), "ERR READY\n");
    for token in 1..=2 {
        assert_eq!(command(&mut room, token, "ENEMY_HEX_READY 3", now), "OK\n");
    }
    assert!(!command(&mut room, 1, "SYNC", now).contains("ENEMY_HEX_VOTE_START"));
    assert_eq!(command(&mut room, 3, "ENEMY_HEX_READY 3", now), "OK\n");
    let snapshot = command(&mut room, 1, "SYNC", now);
    let start = snapshot.lines().find(|line| line.starts_with("ENEMY_HEX_VOTE_START ")).unwrap();
    let fields = start.split_whitespace().collect::<Vec<_>>();
    assert_eq!(&fields[1..4], &["3", "3", "1"]);
    assert_eq!(&fields[6..], &["15000", "15000"]);
    let [first, second] = [fields[4], fields[5]];
    assert_ne!(first, second);
    for (seat, hex) in [(1, first), (2, first), (1, second)] {
        assert_eq!(command(&mut room, seat, &format!("ENEMY_HEX_VOTE_CAST 3 {hex}"), now), "OK\n");
    }
    let snapshot = command(&mut room, 2, "SYNC", now);
    assert!(snapshot.contains(&format!("ENEMY_HEX_VOTE_UPDATE 3 1:{second} 2:{first}\n")));
    assert!(!snapshot.contains("ENEMY_HEX_VOTE_RESULT"));
    assert_eq!(command(&mut room, 3, &format!("ENEMY_HEX_VOTE_CAST 3 {second}"), now), "OK\n");
    for seat in 1..=3 {
        let snapshot = command(&mut room, seat, "SYNC", now);
        assert!(snapshot.contains(&format!("ENEMY_HEX_VOTE_RESULT 3 {second} {second}\n")));
        assert_eq!(command(&mut room, seat, "PICK 3", now), "OK\n");
    }
    room.advance_to_next_stage(now);
    let snapshot = command(&mut room, 1, "SYNC", now);
    assert!(snapshot.contains(&format!("ACTIVE_ENEMY_HEXES 4 {second}\n")));
    assert!(!snapshot.contains("ENEMY_HEX_VOTE_START"));
}

#[test]
fn enemy_hex_vote_excludes_multiplayer_hexes_and_times_out_without_votes() {
    let (mut room, now) = room(&["2", "0", "27015", "-", "-"]);
    start(&mut room, now, &[]);
    room.run.as_mut().unwrap().stages = crate::stage::stages_for_difficulty(crate::stage::Difficulty::Fast).to_vec();
    room.advance_to_next_stage(now);
    room.advance_to_next_stage(now);
    assert_eq!(command(&mut room, 1, "LOAD 3", now), "OK\n");
    for slot in &mut room.member_mut(1).augments {
        slot.draft.status = 3;
    }
    assert_eq!(command(&mut room, 1, "ENEMY_HEX_READY 3", now), "OK\n");
    let snapshot = command(&mut room, 1, "SYNC", now);
    let fields = snapshot.lines().find(|line| line.starts_with("ENEMY_HEX_VOTE_START ")).unwrap()
        .split_whitespace().collect::<Vec<_>>();
    assert!(!fields[4..6].contains(&"relay_momentum"));
    let deadline = now + Duration::from_secs(15);
    for seconds in [5, 10] {
        command(&mut room, 1, "SYNC", now + Duration::from_secs(seconds));
    }
    let before = command(&mut room, 1, "SYNC", deadline - Duration::from_secs(1));
    assert!(!before.contains("ENEMY_HEX_VOTE_RESULT"));
    let snapshot = command(&mut room, 1, "SYNC", deadline);
    let run = room.run.as_ref().unwrap();
    assert_eq!(run.active_enemy_hexes.len(), 1);
    assert!(fields[4..6].contains(&run.active_enemy_hexes[0]));
    assert!(snapshot.contains("ENEMY_HEX_VOTE_RESULT"));
}

#[test]
fn stage_mutator_is_selected_once_and_reused_by_sync() {
    let (mut room, now) = room(&["2", "1", "27015", "-", "-"]);
    room.set_stage_mutator_registry(vec![crate::stage_mutator::StageMutatorEntry {
        id: "portal".into(), base_weight: 100.0, min_stage: 2, enabled: true,
    }]).unwrap();
    join(&mut room, 2, "guest-key", "guest-id", "-", now).unwrap();
    start(&mut room, now, &[2]);

    let mutators = &mut room.run.as_mut().unwrap().mutators;
    assert_eq!(mutators.active_mutator_id(), None);
    assert_eq!(mutators.mutator_miss_streak, 1);
    mutators.mutator_miss_streak = 9;
    room.advance_to_next_stage(now);

    for token in [1, 2, 1] {
        let reply = command(&mut room, token, "SYNC", now);
        assert!(
            reply.lines().any(|line| line.starts_with("STAGE ") && line.split_whitespace().nth(14) == Some("portal"))
        );
    }
    let run = room.run.as_ref().unwrap();
    assert_eq!(run.mutators.mutator_miss_streak, 0);
    assert!(run.mutators.last_stage_had_mutator);
    assert_eq!(run.mutators.mutator_weights["portal"], 25.0);
    while room.has_next_stage() {
        room.advance_to_next_stage(now);
    }
    let run = room.run.as_ref().unwrap();
    assert_eq!(run.mutators.active_mutator_id(), None);
    assert!(!run.mutators.last_stage_had_mutator);
}

#[test]
fn golden_sunflower_losses_downgrade_the_next_stage_reward() {
    for (losses, expected) in [(0, Some(3)), (1, Some(2)), (2, Some(1)), (3, None)] {
        let (mut room, now) = room(&["4", "1", "27015", "-", "-"]);
        for (token, key) in [(2, "guest-two"), (3, "guest-three"), (4, "guest-four")] {
            join(&mut room, token, key, key, "-", now).unwrap();
        }
        room.set_stage_mutator_registry(vec![crate::stage_mutator::StageMutatorEntry {
            id: super::PROTECT_SUNFLOWER.into(),
            base_weight: 100.0,
            min_stage: 2,
            enabled: true,
        }]).unwrap();
        for token in 1..=4 {
            command(&mut room, token, "SYNC RESULTS", now);
        }
        start(&mut room, now, &[2, 3, 4]);
        room.run.as_mut().unwrap().mutators.mutator_miss_streak = 9;
        room.advance_to_next_stage(now);
        room.phase = super::Phase::Playing;
        assert_eq!(command(&mut room, 1, "M 2 CLEAR 1 1 0 1", now), "RETRY\n");
        for token in 1..=4 {
            let alive = u8::from(token > losses);
            assert_eq!(command(&mut room, token, &format!("M 2 CLEAR 0 1 0 {alive}"), now), "OK\n");
        }
        assert_eq!(room.run.as_ref().unwrap().pending_sunflower_tier, expected);
        if let Some(tier) = expected {
            room.advance_to_next_stage(now);
            for seat in 1..=4 {
                assert_eq!(room.member(seat).augments.last().unwrap().tier, tier);
            }
            assert_eq!(room.run.as_ref().unwrap().pending_sunflower_tier, None);
        }
    }
}

fn room(settings: &[&str]) -> (RoomState, Instant) {
    let now = Instant::now();
    let mut room = RoomState::new(
        "room-id".into(),
        RoomSettings::parse(settings).unwrap(),
        now,
    );
    assert_eq!(
        room.handshake_v4(
            1,
            true,
            "host-secret",
            &[
                "HOST",
                ROOM_HANDSHAKE_VERSION,
                "room-id",
                "host-secret",
                "host-key",
                "host-id",
                "0",
                "486f7374"
            ],
            now
        ),
        Ok(())
    );
    (room, now)
}

fn join(
    room: &mut RoomState,
    token: u64,
    key: &str,
    identity: &str,
    pass: &str,
    now: Instant,
) -> Result<(), &'static str> {
    room.handshake_v4(
        token,
        false,
        "host-secret",
        &[
            "JOIN",
            ROOM_HANDSHAKE_VERSION,
            "room-id",
            key,
            identity,
            "1",
            "4775657374",
            pass,
        ],
        now,
    )
}

fn command(room: &mut RoomState, token: u64, command: &str, now: Instant) -> String {
    room.command(
        token,
        &command.split_ascii_whitespace().collect::<Vec<_>>(),
        now,
    )
}

fn skip_empty_augment(room: &mut RoomState, token: u64, now: Instant) {
    let tier = room.augment_tiers[0];
    assert_eq!(command(room, token, &format!("AUGMENT 1 1 {tier} 1 0 3 -"), now), "OK\n");
}

fn start(room: &mut RoomState, now: Instant, guests: &[u64]) {
    for &token in guests {
        assert_eq!(command(room, token, "READY 1", now), "OK\n");
    }
    assert_eq!(command(room, 1, "START", now), "OK\n");
    for token in [1].iter().chain(guests) {
        assert_eq!(command(room, *token, "LOAD 1", now), "OK\n");
    }
    for token in [1].iter().chain(guests) {
        skip_empty_augment(room, *token, now);
        assert_eq!(command(room, *token, "PICK 1", now), "OK\n");
    }
}

#[test]
fn mixed_clients_follow_legacy_finish_without_partial_stats() {
    let (mut room, now) = room(&["2", "0", "27015", "-", "-"]);
    join(&mut room, 2, "guest-key", "guest-id", "-", now).unwrap();
    start(&mut room, now, &[2]);
    room.run.as_mut().unwrap().stages.truncate(1);
    let legacy = command(&mut room, 2, "SYNC", now);
    assert!(legacy.contains(" 0 RESULTS ANIM MOWER 0\n"));
    assert!(!legacy.contains("RESULTCAP "));
    assert_eq!(command(&mut room, 1, "M 1 CLEAR 0 1 12", now), "OK\n");
    assert_eq!(command(&mut room, 2, "M 1 CLEAR 0", now), "OK\n");
    let snapshot = command(&mut room, 1, "SYNC RESULTS", now + Duration::from_secs(1));
    assert!(snapshot.contains("ROOM F 1 "));
    assert!(!snapshot.contains("RESULTS V "));
    assert!(!snapshot.contains("RESULTROW "));
    let snapshot = command(&mut room, 1, "SYNC RESULTS", now + Duration::from_secs(5));
    assert!(snapshot.contains("ROOM W 0 "));
}

#[test]
fn final_results_include_atomic_clear_and_confirmed_support_once() {
    let (mut room, now) = room(&["2", "0", "27015", "-", "-"]);
    join(&mut room, 2, "guest-key", "guest-id", "-", now).unwrap();
    assert!(!command(&mut room, 1, "SYNC", now).contains("RESULTCAP "));
    assert!(command(&mut room, 1, "SYNC RESULTS", now).contains("RESULTCAP 0 0\n"));
    start(&mut room, now, &[2]);
    room.run.as_mut().unwrap().stages.truncate(1);

    assert_eq!(command(&mut room, 1, "M 1 DAMAGE 1 10", now), "OK\n");
    assert_eq!(
        command(&mut room, 1, "M 1 DMGREBUILD 1", now),
        "DMGBASE 2 10\n"
    );
    assert_eq!(
        command(&mut room, 1, "M 1 DMGREBUILD 1", now),
        "DMGBASE 2 10\n"
    );
    assert_eq!(command(&mut room, 1, "M 1 DAMAGE 1 50", now), "RETRY\n");
    assert_eq!(command(&mut room, 1, "M 1 CLEAR 1 2 99", now), "RETRY\n");
    assert!(command(&mut room, 1, "SYNC RESULTS", now).contains("RESULTCAP 2 10\n"));
    assert_eq!(command(&mut room, 1, "M 1 GIFT 1 2", now), "GIFTED 1\n");
    for seat in [1, 2] {
        assert_eq!(command(&mut room, seat, "M 1 CARDREADY", now), "OK\n");
    }
    assert_eq!(
        command(&mut room, 1, "M 1 GIFTCARD 2 2 0 -1 50", now),
        "GIFTED 2\n"
    );
    let deliveries = command(&mut room, 2, "SYNC RESULTS", now);
    assert!(deliveries.contains("SUN 1 1 80\n"));
    assert!(deliveries.contains("CARD 1 2 0 -1\n"));
    for id in [1, 1, 2, 2] {
        assert_eq!(
            command(&mut room, 2, &format!("M 1 ACKS 1 {id}"), now),
            "OK\n"
        );
    }
    assert_eq!(command(&mut room, 1, "M 1 CLEAR 0 2 23", now), "OK\n");
    assert_eq!(command(&mut room, 2, "M 1 CLEAR 0 1 5", now), "OK\n");
    let snapshot = command(&mut room, 1, "SYNC RESULTS", now);
    assert!(snapshot.contains("RESULTS V 10000\n"));
    assert!(snapshot.contains("RESULTROW 1 486f7374 23 80 1\nRESULTROW 2 4775657374 5 0 0\n"));
}

#[test]
fn defeat_waits_for_online_final_reports_and_keeps_a_single_deadline() {
    let (mut room, now) = room(&["2", "0", "27015", "-", "-"]);
    join(&mut room, 2, "guest-key", "guest-id", "-", now).unwrap();
    start(&mut room, now, &[2]);
    for seat in [1, 2] {
        command(&mut room, seat, "SYNC RESULTS", now);
    }
    assert_eq!(
        command(&mut room, 2, "M 1 BREACH 1 4 0 38 12 0 0 0 0 0 ELEMENT 0 0 0 0 0 0 0 -1 -1 0 0 0 0 0", now),
        "BREACHED 1\n"
    );
    assert!(command(&mut room, 1, "SYNC RESULTS", now).contains("RESULTS P 1500\n"));
    assert_eq!(command(&mut room, 1, "M 1 DAMAGEDONE 1 23", now), "OK\n");
    let freeze = now + Duration::from_millis(1500);
    let snapshot = command(&mut room, 1, "SYNC RESULTS", freeze);
    assert!(snapshot.contains("RESULTS P 0\n"));
    assert!(!snapshot.contains("DEFEATSCENE "));
    assert!(!snapshot.contains("RESULTROW "));
    assert_eq!(
        command(&mut room, 2, "M 1 DAMAGEDONE 1 42", freeze),
        "RETRY\n"
    );
    room.disconnect(2, freeze);
    let reconnect = freeze + Duration::from_secs(2);
    assert_eq!(
        room.admit(
            3,
            super::RoomAdmission::Resume { key: "guest-key" },
            reconnect
        ),
        Ok(())
    );
    let snapshot = command(&mut room, 3, "SYNC RESULTS", reconnect);
    assert!(snapshot.contains("RESULTS P 0\n"));
    for connection in [1, 3] {
        assert_eq!(
            command(&mut room, connection, "PING", now + Duration::from_secs(7)),
            "PONG\n"
        );
    }
    let scene_end = now + Duration::from_secs(11);
    let snapshot = command(&mut room, 1, "SYNC RESULTS", scene_end);
    assert!(snapshot.contains("RESULTS D 10000\n"));
    assert!(snapshot.contains("RESULTROW 1 486f7374 23 0 0\n"));
    assert!(snapshot.contains("RESULTROW 2 4775657374 0 0 0\n"));
    assert_eq!(
        command(&mut room, 1, "PING", scene_end + Duration::from_secs(5)),
        "PONG\n"
    );
    assert!(
        command(
            &mut room,
            1,
            "SYNC RESULTS",
            scene_end + Duration::from_secs(10)
        )
        .contains("ROOM W 0 ")
    );
}

#[test]
fn defeat_animation_survives_a_legacy_member_and_reconnect_before_sync() {
    let (mut room, now) = room(&["2", "0", "27015", "-", "-"]);
    join(&mut room, 2, "guest-key", "guest-id", "-", now).unwrap();
    start(&mut room, now, &[2]);
    command(&mut room, 1, "SYNC", now);
    command(&mut room, 2, "SYNC RESULTS ANIM", now);
    room.disconnect(2, now);
    room.admit(3, super::RoomAdmission::Resume { key: "guest-key" }, now)
        .unwrap();
    assert_eq!(
        command(&mut room, 3, "M 1 BREACH 1 4 2 38 12 0 0 0 0 0 ELEMENT 0 0 0 0 0 0 0 -1 -1 0 0 0 0 0", now),
        "BREACHED 1\n"
    );
    let legacy = command(&mut room, 1, "SYNC", now);
    assert!(legacy.contains("ROOM F 1 "));
    assert!(!legacy.contains("DEFEATSCENE "));
    let snapshot = command(&mut room, 3, "SYNC RESULTS ANIM", now);
    assert!(snapshot.contains("RESULTS P 11000\nDEFEATSCENE 2 4 2\n"));
    assert_eq!(command(&mut room, 3, "M 1 DAMAGEDONE 1 10", now), "OK\n");
    let mid = now + Duration::from_millis(5500);
    room.disconnect(3, mid);
    room.admit(4, super::RoomAdmission::Resume { key: "guest-key" }, mid)
        .unwrap();
    for connection in [1, 4] {
        let snapshot = command(&mut room, connection, "SYNC RESULTS ANIM", mid);
        assert!(snapshot.contains("RESULTS P 5500\nDEFEATSCENE 2 4 2\n"));
        assert!(!snapshot.contains("RESULTROW "));
    }
    let end = now + Duration::from_secs(11);
    for connection in [1, 4] {
        let snapshot = command(&mut room, connection, "SYNC RESULTS ANIM", end);
        assert!(snapshot.contains("RESULTS D 10000\nDEFEATSCENE 2 4 2\n"));
        assert!(snapshot.contains("RESULTROW 2 4775657374 10 0 0\n"));
    }
}

#[test]
fn stage_clear_keeps_run_totals_and_credits_fire_to_departed_player() {
    let (mut room, now) = room(&["3", "1", "27015", "-", "-"]);
    join(&mut room, 2, "guest-two-key", "guest-two-id", "-", now).unwrap();
    join(&mut room, 3, "guest-three-key", "guest-three-id", "-", now).unwrap();
    start(&mut room, now, &[2, 3]);
    room.run.as_mut().unwrap().stages.truncate(2);
    assert_eq!(command(&mut room, 1, "M 1 DAMAGE 1 7", now), "OK\n");
    assert_eq!(command(&mut room, 2, "M 1 DAMAGE 1 8", now), "OK\n");
    room.member_mut(2).has_glacial_epoch = true;
    assert_eq!(
        command(&mut room, 2, "M 1 ICECAST 9 20 40 1", now),
        "ICECASTED 9\n"
    );
    assert_eq!(command(&mut room, 1, "M 1 GIFT 1 2", now), "GIFTED 1\n");
    assert_eq!(
        command(
            &mut room,
            2,
            "M 1 BREACH 1 4 2 38 12 0 0 0 0 0 ELEMENT 2 1 10000 250 0 0 90000 20 2 360 0 0 0 0",
            now
        ),
        "BREACHED 1\n"
    );
    assert_eq!(command(&mut room, 2, "LEAVE", now), "LEFT\n");
    let delivery = command(&mut room, 3, "SYNC RESULTS", now);
    assert!(delivery.contains("ZOMBIE 2 1 "));
    assert!(!delivery.contains("SUN 1 1 80\n"));
    assert_eq!(command(&mut room, 1, "M 1 ACKR 1", now), "OK\n");
    assert_eq!(
        command(&mut room, 1, "M 1 ICEDAMAGE 1 2 8 6", now),
        "RETRY\n"
    );
    for _ in 0..2 {
        assert_eq!(command(&mut room, 1, "M 1 ICEDAMAGE 1 2 9 6", now), "OK\n");
    }
    assert_eq!(command(&mut room, 3, "M 1 ACKZ 2 1", now), "OK\n");
    assert_eq!(
        command(&mut room, 3, "M 1 BURNDAMAGE 1 2 1 20 1 4", now),
        "RETRY\n"
    );
    assert_eq!(
        command(&mut room, 3, "M 1 BURNDAMAGE 1 2 1 20 2 10", now),
        "RETRY\n"
    );
    for damage in [4, 4, 3, 6] {
        assert_eq!(
            command(
                &mut room,
                3,
                &format!("M 1 BURNDAMAGE 1 2 1 20 2 {damage}"),
                now
            ),
            "OK\n"
        );
    }
    assert_eq!(command(&mut room, 1, "M 1 CLEAR 0 1 9", now), "OK\n");
    assert_eq!(command(&mut room, 3, "M 1 CLEAR 1 1 0", now), "OK\n");
    let snapshot = command(&mut room, 1, "SYNC RESULTS", now);
    assert!(snapshot.contains("RESULTS S 2500\n"));
    assert!(!snapshot.contains("RESULTROW "));

    let next = now + Duration::from_millis(2500);
    let snapshot = command(&mut room, 1, "SYNC RESULTS", next);
    assert!(snapshot.contains("ROOM L 2 "));
    assert!(snapshot.contains("RESULTCAP 1 0\n"));
    for connection in [1, 3] {
        assert_eq!(command(&mut room, connection, "LOAD 2", next), "OK\n");
    }
    for connection in [1, 3] {
        let seat = room.connection_seat(connection).unwrap();
        let tiers: Vec<_> = room
            .member(seat)
            .augments
            .iter()
            .map(|slot| slot.tier)
            .collect();
        for (index, tier) in tiers.into_iter().enumerate() {
            let draft = format!("AUGMENT 2 {} {tier} 1 0 3 -", index + 1);
            assert_eq!(command(&mut room, connection, &draft, next), "OK\n");
        }
        assert_eq!(command(&mut room, connection, "PICK 2", next), "OK\n");
    }
    assert_eq!(command(&mut room, 1, "M 1 DAMAGE 1 999", next), "RETRY\n");
    assert_eq!(command(&mut room, 1, "M 2 CLEAR 0 1 5", next), "OK\n");
    assert_eq!(command(&mut room, 3, "M 2 CLEAR 0 1 2", next), "OK\n");
    let snapshot = command(&mut room, 1, "SYNC RESULTS", next);
    assert!(snapshot.contains("RESULTS V 10000\n"));
    assert!(snapshot.contains(
        "RESULTROW 1 486f7374 14 0 0\nRESULTROW 2 4775657374 20 0 0\nRESULTROW 3 4775657374 2 0 0\n"
    ));
}

#[test]
fn room_breaches_require_the_element_component_and_preserve_frostbite() {
    let (mut room, now) = room(&["2", "1", "27015", "-", "-"]);
    join(&mut room, 2, "guest-key", "guest-id", "-", now).unwrap();
    start(&mut room, now, &[2]);

    let base = "M 1 BREACH 1 4 2 38 12 0 0 0 8 1";
    assert_eq!(command(&mut room, 1, base, now), "REJECT 1\n");
    let invalid = format!("{base} ELEMENT 1 1 10000 151 0 0 0 1 1 0 0 1 400 300");
    assert_eq!(command(&mut room, 1, &invalid, now), "REJECT 1\n");
    let valid = format!("{base} ELEMENT 1 1 10000 150 0 0 0 1 1 0 0 1 400 300");
    assert_eq!(command(&mut room, 1, &valid, now), "BREACHED 1\n");
    assert!(command(&mut room, 2, "SYNC", now).contains(
        "ZOMBIE 1 1 4 2 38 12 0 0 0 8 1 ELEMENT 1 1 10000 150 0 0 0 1 1 0 0 1 400 300\n"
    ));
    assert_eq!(command(&mut room, 2, "M 1 BURNKILL 2 1 1 1 1 1 1", now), "REJECT 2\n");
}

#[test]
fn room_delivers_layered_armor_and_rejects_a_shield_on_a_ducky_tube() {
    let (mut room, now) = room(&["2", "1", "27015", "-", "-"]);
    join(&mut room, 2, "guest-key", "guest-id", "-", now).unwrap();
    start(&mut room, now, &[2]);

    let element = "ELEMENT 0 0 0 0 0 0 0 -1 -1 0 0 0 0 0";
    let shielded = format!("0 2 90 610 0 0 0 72 0 {element} ARMOR 2 2 931 2 0");
    let enraged = format!("0 2 90 610 0 0 0 0 0 {element} ARMOR 2 2 931 0 1");
    let invalid = format!("10 2 90 610 0 0 0 72 0 {element} ARMOR 2 2 931 2 0");
    for (id, armor, response) in [(1, &shielded, "BREACHED"), (2, &enraged, "BREACHED"), (3, &invalid, "REJECT")] {
        assert_eq!(command(&mut room, 1, &format!("M 1 BREACH {id} {armor}"), now), format!("{response} {id}\n"));
    }

    let snapshot = command(&mut room, 2, "SYNC", now);
    assert!(snapshot.lines().any(|line| line == format!("ZOMBIE 1 1 {shielded}")));
    assert!(snapshot.lines().any(|line| line == format!("ZOMBIE 1 2 {enraged}")));
    assert!(!snapshot.lines().any(|line| line.starts_with("ZOMBIE 1 3 ")));
}

#[test]
fn stripped_armor_keeps_its_experience_in_local_and_remote_kills() {
    let (mut room, now) = room(&["2", "1", "27015", "-", "-"]);
    join(&mut room, 2, "guest-key", "guest-id", "-", now).unwrap();
    start(&mut room, now, &[2]);

    let before = room.member(1).progress.as_ref().unwrap().earned_experience;
    assert_eq!(command(&mut room, 1, "M 1 KILL 1 10 80", now), "KILLED 1\n");
    assert_eq!(command(&mut room, 1, "M 1 KILL 1 10 80", now), "KILLED 1\n");
    assert_eq!(room.member(1).progress.as_ref().unwrap().earned_experience, before + 90);

    let stripped = "0 2 90 0 0 0 0 0 0 ELEMENT 2 1 10000 250 0 0 90000 20 1 360 0 0 0 0 ARMOR 0 0 0 0 1 70";
    let breach = format!("M 1 BREACH 1 {stripped}");
    assert_eq!(command(&mut room, 1, &breach, now), "BREACHED 1\n");
    assert!(command(&mut room, 2, "SYNC", now).lines().any(|line| line == format!("ZOMBIE 1 1 {stripped}")));
    for _ in 0..2 {
        assert_eq!(command(&mut room, 2, "M 1 BURNKILL 1 1 1 20 1 1 1", now), "BURNKILLED 1\n");
    }
    assert_eq!(room.member(1).progress.as_ref().unwrap().earned_experience, before + 170);
}

#[test]
fn remote_poison_damage_includes_the_remaining_extension_budget() {
    let (mut room, now) = room(&["2", "1", "27015", "-", "-"]);
    join(&mut room, 2, "guest-key", "guest-id", "-", now).unwrap();
    start(&mut room, now, &[2]);

    let breach = "M 1 BREACH 1 4 2 38 12 0 0 0 0 0 ELEMENT 3 1 10000 55 0 250 5500 20 1 100 9500 0 0 0";
    assert_eq!(command(&mut room, 1, breach, now), "BREACHED 1\n");
    assert!(command(&mut room, 2, "SYNC", now).contains("ZOMBIE 1 1 "));
    assert_eq!(command(&mut room, 2, "M 1 ACKZ 1 1", now), "OK\n");
    assert_eq!(command(&mut room, 2, "M 1 BURNDAMAGE 1 1 1 20 1 2", now), "OK\n");
    assert_eq!(command(&mut room, 2, "M 1 BURNDAMAGE 1 1 1 20 1 3", now), "RETRY\n");
}

#[test]
fn propagated_poison_kills_credit_each_child_once_and_allow_separate_star_reports() {
    let (mut room, now) = room(&["2", "1", "27015", "-", "-"]);
    join(&mut room, 2, "guest-key", "guest-id", "-", now).unwrap();
    start(&mut room, now, &[2]);

    let poison = "M 1 BREACH 1 4 2 38 12 0 0 0 0 0 ELEMENT 3 1 10000 250 0 300 90000 20 1 360 0 0 0 0";
    let fire = "M 1 BREACH 2 4 2 38 12 0 0 0 0 0 ELEMENT 2 1 10000 250 0 0 90000 20 1 360 0 0 0 0";
    assert_eq!(command(&mut room, 1, poison, now), "BREACHED 1\n");
    assert_eq!(command(&mut room, 1, fire, now), "BREACHED 2\n");
    assert!(command(&mut room, 2, "SYNC", now).contains("ZOMBIE 1 1 "));
    assert_eq!(command(&mut room, 2, "M 1 ACKZ 1 1", now), "OK\n");

    assert_eq!(command(&mut room, 2, "M 1 POISONKILL 3 1 2 7 2 20 1 1 1", now), "REJECT 3\n");
    assert_eq!(command(&mut room, 2, "M 1 POISONKILL 4 1 1 7 2 21 1 1 1", now), "REJECT 4\n");
    for _ in 0..2 {
        assert_eq!(command(&mut room, 2, "M 1 POISONKILL 5 1 1 7 2 20 1 1 0", now), "POISONKILLED 5\n");
        assert_eq!(command(&mut room, 2, "M 1 POISONKILL 6 1 1 7 2 20 1 0 1", now), "POISONKILLED 6\n");
    }
    assert_eq!(command(&mut room, 2, "M 1 POISONKILL 7 1 1 7 4 20 1 1 1", now), "REJECT 7\n");
    assert_eq!(command(&mut room, 2, "M 1 POISONKILL 8 1 1 8 4 20 1 1 1", now), "POISONKILLED 8\n");
    assert_eq!(room.member(1).progress.as_ref().unwrap().earned_experience, 60);
    let credit = "POISON_CREDIT 1 1 1 7 20\n";
    let other_credit = "POISON_CREDIT 1 1 1 8 20\n";
    let snapshot = command(&mut room, 1, "SYNC", now);
    assert_eq!(snapshot.matches(credit).count(), 1);
    assert_eq!(snapshot.matches(other_credit).count(), 1);
    assert_eq!(command(&mut room, 1, "ACKPC 1 1 1 7", now), "OK\n");
    assert_eq!(command(&mut room, 2, "M 1 POISONKILL 6 1 1 7 2 20 1 0 1", now), "POISONKILLED 6\n");
    let snapshot = command(&mut room, 1, "SYNC", now);
    assert!(!snapshot.contains(credit));
    assert!(snapshot.contains(other_credit));
}

#[test]
fn poison_credit_survives_two_hops_and_replay() {
    let (mut room, now) = room(&["3", "1", "27015", "-", "-"]);
    join(&mut room, 2, "guest-two-key", "guest-two-id", "-", now).unwrap();
    join(&mut room, 3, "guest-three-key", "guest-three-id", "-", now).unwrap();
    start(&mut room, now, &[2, 3]);

    assert_eq!(command(&mut room, 1, "M 1 BREACH 1 4 2 38 12 0 0 0 0 0 ELEMENT 3 1 10000 250 0 300 90000 20 1 360 0 0 0 0", now),
        "BREACHED 1\n");
    assert!(command(&mut room, 2, "SYNC", now).contains("ZOMBIE 1 1 4 2 38 12 0 0 0 0 0 ELEMENT 3 1 10000 250 0 300 90000 20 1 360 0 0 0 0\n"));
    assert_eq!(command(&mut room, 2, "M 1 ACKZ 1 1", now), "OK\n");
    assert_eq!(command(&mut room, 2, "M 1 BREACH 1 4 2 12 0 0 0 0 0 0 ELEMENT 3 1 10000 150 0 300 50000 20 1 333 50 0 0 0", now),
        "BREACHED 1\n");
    assert!(command(&mut room, 3, "SYNC", now).contains("ZOMBIE 2 1 4 2 12 0 0 0 0 0 0 ELEMENT 3 1 10000 150 0 300 50000 20 1 333 50 0 0 0\n"));
    assert_eq!(command(&mut room, 3, "M 1 BURNKILL 8 2 1 20 2 1 1", now), "REJECT 8\n");
    for _ in 0..2 {
        assert_eq!(command(&mut room, 3, "M 1 BURNKILL 9 2 1 20 1 1 0", now), "BURNKILLED 9\n");
        assert_eq!(command(&mut room, 3, "M 1 BURNKILL 10 2 1 20 1 0 1", now), "BURNKILLED 10\n");
    }
    assert_eq!(room.member(1).progress.as_ref().unwrap().earned_experience, 40);
    assert_eq!(room.member(3).progress.as_ref().unwrap().earned_experience, 0);
    let credit = "BURN_CREDIT 1 2 1 20\n";
    assert_eq!(command(&mut room, 1, "SYNC", now).matches(credit).count(), 1);
    assert!(!command(&mut room, 3, "SYNC", now).contains(credit));
    assert_eq!(command(&mut room, 1, "ACKBC 1 2 1", now), "OK\n");
    assert_eq!(command(&mut room, 3, "M 1 BURNKILL 10 2 1 20 1 0 1", now), "BURNKILLED 10\n");
    assert!(!command(&mut room, 1, "SYNC", now).contains(credit));
}

#[test]
fn teammate_setup_is_visible_before_picking_and_survives_reconnect() {
    let (mut room, now) = room(&["2", "1", "27015", "-", "-"]);
    join(&mut room, 2, "guest-key", "guest-id", "-", now).unwrap();
    assert_eq!(command(&mut room, 2, "READY 1", now), "OK\n");
    assert_eq!(command(&mut room, 1, "START", now), "OK\n");
    for id in [1, 2] {
        assert_eq!(command(&mut room, id, "LOAD 1", now), "OK\n");
    }
    let tier = room.augment_tiers[0];
    let initial = format!("AUGMENT 1 1 {tier} 1 0 0 - damage plant-health");
    let refreshed = format!("AUGMENT 1 1 {tier} 2 1 0 - damage seed-cooldown");
    let selected = format!("AUGMENT 1 1 {tier} 3 1 1 seed-cooldown damage seed-cooldown");
    assert_eq!(command(&mut room, 2, "PICK 1", now), "ERR READY\n");
    assert_eq!(command(&mut room, 2, &initial, now), "OK\n");
    assert_eq!(command(&mut room, 2, &refreshed, now), "OK\n");
    assert!(command(&mut room, 1, "SYNC", now).contains("seed-cooldown"));
    skip_empty_augment(&mut room, 1, now);
    assert_eq!(command(&mut room, 1, "PICK 1", now), "OK\n");
    assert!(command(&mut room, 1, "SYNC", now).contains("damage seed-cooldown"));
    room.disconnect(2, now);
    room.handshake_v4(3, false, "host-secret", &["RESUME", ROOM_HANDSHAKE_VERSION, "room-id", "guest-key"], now).unwrap();
    for update in [&refreshed, &initial, &selected, &selected] {
        assert_eq!(command(&mut room, 3, update, now), "OK\n");
    }
    assert!(command(&mut room, 1, "SYNC", now).contains(" 3 1 1 seed-cooldown damage seed-cooldown"));
    assert_eq!(command(&mut room, 3, "LOADOUT_PREVIEW 1 6 0,1 1,49", now), "OK\n");
    assert!(command(&mut room, 1, "SYNC", now).contains(" LOADOUT 6 0,1 1,49 0\n"));
    assert_eq!(command(&mut room, 3, "PICK 1", now), "OK\n");
    assert!(command(&mut room, 1, "SYNC", now).contains("ROOM P 1 "));
}

#[test]
fn room_service_validates_room_password_and_hides_it_from_guests() {
    let (mut room, now) = room(&["2", "1", "27015", "e688bf", "7077"]);
    assert_eq!(
        room.discovery().as_deref(),
        Some("PVZ_RELAY_ROOM 4 room-id 27015 2 1 1 1 e688bf 486f7374")
    );
    assert_eq!(
        join(&mut room, 2, "guest-key", "guest-id", "-", now),
        Err("PASSWORD")
    );
    assert_eq!(
        join(&mut room, 2, "guest-key", "guest-id", "7077", now),
        Ok(())
    );
    assert_eq!(
        join(&mut room, 3, "other-key", "other-id", "7077", now),
        Err("FULL")
    );
    assert!(
        command(&mut room, 1, "SYNC", now)
            .contains("ROOM W 0 2 1 27015 1 1 1 0 0 e688bf room-id 7077 R\n")
    );
    assert!(
        command(&mut room, 2, "SYNC", now)
            .contains("ROOM W 0 2 1 27015 1 2 1 0 0 e688bf room-id - R\n")
    );
}

#[test]
fn room_service_syncs_avatar_changes_for_each_member_and_preserves_them_on_resume() {
    let (mut room, now) = room(&["2", "0", "27015", "-", "-"]);
    join(&mut room, 2, "guest-key", "guest-id", "-", now).unwrap();
    assert_eq!(command(&mut room, 2, "READY 1", now), "OK\n");
    assert_eq!(command(&mut room, 1, "AVATAR 4", now), "OK\n");
    assert_eq!(command(&mut room, 2, "AVATAR 3", now), "OK\n");
    assert_eq!(command(&mut room, 2, "AVATAR 0", now), "OK\n");
    assert_eq!(command(&mut room, 2, "AVATAR 5", now), "ERR INVALID\n");
    assert_eq!(command(&mut room, 2, "AVATAR 1 2", now), "ERR COMMAND\n");

    for token in [1, 2] {
        let snapshot = command(&mut room, token, "SYNC", now);
        assert!(snapshot.contains("MEMBER 1 1 1 0 4 486f7374\n"));
        assert!(snapshot.contains("MEMBER 2 2 1 1 0 4775657374\n"));
    }

    room.disconnect(2, now);
    room.handshake_v4(
        3,
        false,
        "host-secret",
        &["RESUME", ROOM_HANDSHAKE_VERSION, "room-id", "guest-key"],
        now,
    )
    .unwrap();
    assert_eq!(command(&mut room, 2, "AVATAR 2", now), "ERR SESSION\n");
    assert!(command(&mut room, 3, "SYNC", now).contains("MEMBER 2 2 1 0 0 4775657374\n"));
}

#[test]
fn room_service_preserves_swap_target_readiness_and_blocks_start_on_unready_guest() {
    let (mut room, now) = room(&["4", "0", "27015", "-", "-"]);
    join(&mut room, 2, "key-two", "guest-two", "-", now).unwrap();
    join(&mut room, 3, "key-three", "guest-three", "-", now).unwrap();
    assert_eq!(command(&mut room, 1, "MOVE 4", now), "OK\n");
    assert_eq!(command(&mut room, 3, "READY 1", now), "OK\n");
    assert_eq!(command(&mut room, 2, "SWAP 3 3", now), "OK\n");
    assert_eq!(command(&mut room, 3, "SWAPREPLY 1 2", now), "OK\n");
    let snapshot = command(&mut room, 1, "SYNC", now);
    assert!(snapshot.contains("MEMBER 2 3 1 1 1 4775657374\n"));
    assert!(snapshot.contains("MEMBER 3 2 1 0 1 4775657374\n"));
    assert!(snapshot.contains("ROOM W 0 4 0 27015 0 4 4 0 0 - room-id - R\n"));
    assert_eq!(command(&mut room, 1, "START", now), "ERR READY\n");
}

#[test]
fn room_service_does_not_apply_a_stale_targeted_command_to_a_replacement_member() {
    let (mut room, now) = room(&["3", "0", "27015", "-", "-"]);
    join(&mut room, 2, "old-key", "old-guest", "-", now).unwrap();
    join(&mut room, 3, "peer-key", "peer-guest", "-", now).unwrap();
    assert_eq!(command(&mut room, 2, "LEAVE", now), "LEFT\n");
    join(&mut room, 4, "new-key", "new-guest", "-", now).unwrap();
    assert_eq!(command(&mut room, 1, "KICK 2 2", now), "ERR SEAT\n");
    assert_eq!(command(&mut room, 3, "SWAP 2 2", now), "ERR SEAT\n");
    assert_eq!(command(&mut room, 3, "SWAP 2 4", now), "OK\n");
    assert_eq!(command(&mut room, 4, "SWAPREPLY 1 3", now), "OK\n");
    assert_eq!(command(&mut room, 1, "KICK 3 4", now), "OK\n");
    assert_eq!(command(&mut room, 4, "PING", now), "ERR KICKED\n");
}

#[test]
fn room_service_allows_disjoint_swaps_and_validates_the_requester_on_reply() {
    let (mut room, now) = room(&["4", "0", "27015", "-", "-"]);
    for (token, key, id) in [
        (2, "key-two", "guest-two"),
        (3, "key-three", "guest-three"),
        (4, "key-four", "guest-four"),
    ] {
        join(&mut room, token, key, id, "-", now).unwrap();
    }
    assert_eq!(command(&mut room, 1, "SWAP 2 2", now), "OK\n");
    assert_eq!(command(&mut room, 3, "SWAP 4 4", now), "OK\n");
    assert!(
        command(&mut room, 2, "SYNC", now).contains("ROOM W 0 4 0 27015 0 2 1 1 2 - room-id - R\n")
    );
    assert!(
        command(&mut room, 4, "SYNC", now).contains("ROOM W 0 4 0 27015 0 4 1 3 4 - room-id - R\n")
    );
    assert_eq!(command(&mut room, 2, "SWAPREPLY 1 3", now), "ERR SWAP\n");
    assert_eq!(command(&mut room, 2, "SWAPREPLY 1 1", now), "OK\n");
    assert_eq!(command(&mut room, 4, "SWAPREPLY 1 3", now), "OK\n");
}

#[test]
fn room_service_config_keeps_the_creation_port() {
    let (mut room, now) = room(&["2", "0", "27015", "-", "-"]);
    let update = "CONFIG 3 2 27022 4e6577 7077";
    assert_eq!(command(&mut room, 1, update, now), "ERR INVALID\n");
    assert!(
        command(&mut room, 1, "SYNC", now).contains("ROOM W 0 2 0 27015 0 1 1 0 0 - room-id - R\n")
    );
    join(&mut room, 2, "guest-key", "guest-id", "-", now).unwrap();
    assert_eq!(command(&mut room, 1, update, now), "ERR INVALID\n");
    assert_eq!(command(&mut room, 2, "LEAVE", now), "LEFT\n");
    assert_eq!(
        command(&mut room, 1, "CONFIG 3 2 27015 4e6577 7077", now),
        "OK\n"
    );
    assert_eq!(room.control_port("room-id", now), Ok(27015));
    assert_eq!(room.control_port("previous-room", now), Err("CLOSED"));
    assert!(
        command(&mut room, 1, "SYNC", now)
            .contains("ROOM W 0 3 2 27015 1 1 1 0 0 4e6577 room-id 7077 R\n")
    );
    assert_eq!(command(&mut room, 1, "CLOSE", now), "CLOSED\n");
    assert_eq!(room.control_port("room-id", now), Err("CLOSED"));
}

#[test]
fn room_service_reconnect_replaces_socket_and_kick_blocks_the_identity_until_start() {
    let (mut room, now) = room(&["2", "0", "27015", "-", "-"]);
    join(&mut room, 2, "guest-key", "guest-id", "-", now).unwrap();
    assert_eq!(
        room.handshake_v4(
            3,
            false,
            "host-secret",
            &["RESUME", ROOM_HANDSHAKE_VERSION, "room-id", "guest-key"],
            now
        ),
        Ok(())
    );
    room.disconnect(2, now);
    assert_eq!(command(&mut room, 3, "PING", now), "PONG\n");
    assert_eq!(command(&mut room, 2, "PING", now), "ERR SESSION\n");
    assert_eq!(command(&mut room, 1, "KICK 2 2", now), "OK\n");
    assert_eq!(command(&mut room, 3, "PING", now), "ERR KICKED\n");
    assert_eq!(
        join(&mut room, 4, "fresh-key", "guest-id", "-", now),
        Err("KICKED")
    );
    assert_eq!(command(&mut room, 1, "START", now), "OK\n");
    assert_eq!(command(&mut room, 1, "CANCEL 1", now), "OK\n");
    assert_eq!(
        join(&mut room, 4, "fresh-key", "guest-id", "-", now),
        Ok(())
    );
}

#[test]
fn room_service_retries_an_initial_host_handshake_only_for_the_original_local_host() {
    let (mut room, now) = room(&["2", "0", "27015", "-", "-"]);
    let hello = [
        "HOST",
        ROOM_HANDSHAKE_VERSION,
        "room-id",
        "host-secret",
        "host-key",
        "host-id",
        "0",
        "486f7374",
    ];
    let mut wrong_identity = hello;
    wrong_identity[5] = "someone-else";
    assert_eq!(
        room.handshake_v4(2, true, "host-secret", &wrong_identity, now),
        Err("HOST_BUSY")
    );
    assert_eq!(
        room.handshake_v4(2, false, "host-secret", &hello, now),
        Err("NOT_HOST")
    );
    assert_eq!(
        room.handshake_v4(2, true, "host-secret", &hello, now),
        Ok(())
    );
    room.disconnect(1, now);
    assert_eq!(command(&mut room, 1, "PING", now), "ERR SESSION\n");
    assert_eq!(command(&mut room, 2, "PING", now), "PONG\n");
}

#[test]
fn room_service_retries_an_initial_guest_handshake_with_its_original_membership() {
    let (mut room, now) = room(&["2", "0", "27015", "-", "7077"]);
    join(&mut room, 2, "guest-key", "guest-id", "7077", now).unwrap();
    assert_eq!(command(&mut room, 2, "READY 1", now), "OK\n");
    room.disconnect(2, now);
    assert_eq!(
        command(&mut room, 1, "CONFIG 2 0 27015 - 6e6577", now),
        "OK\n"
    );
    assert_eq!(
        join(&mut room, 3, "guest-key", "guest-id", "7077", now),
        Ok(())
    );
    assert_eq!(
        join(&mut room, 4, "other-key", "guest-id", "6e6577", now),
        Err("SESSION")
    );
    assert_eq!(
        join(&mut room, 4, "host-key", "host-id", "6e6577", now),
        Err("SESSION")
    );
    room.disconnect(2, now);
    assert!(command(&mut room, 3, "SYNC", now).contains("MEMBER 2 2 1 0 1 4775657374\n"));
}

#[test]
fn room_service_load_deadline_returns_to_waiting_and_invalidates_commands() {
    let (mut room, now) = room(&["2", "0", "27015", "-", "-"]);
    join(&mut room, 2, "guest-key", "guest-id", "-", now).unwrap();
    assert_eq!(command(&mut room, 2, "READY 1", now), "OK\n");
    assert_eq!(command(&mut room, 1, "START", now), "OK\n");
    assert_eq!(command(&mut room, 1, "LOAD 1", now), "OK\n");
    for second in [5, 10, 15, 20, 25] {
        let heartbeat = now + Duration::from_secs(second);
        assert_eq!(command(&mut room, 1, "PING", heartbeat), "PONG\n");
        assert_eq!(command(&mut room, 2, "PING", heartbeat), "PONG\n");
    }
    let expired = now + Duration::from_secs(30);
    assert_eq!(command(&mut room, 1, "SYNC", expired), "ERR LOAD_TIMEOUT\n");
    assert_eq!(
        command(&mut room, 2, "LOAD 1", expired),
        "ERR LOAD_TIMEOUT\n"
    );
    assert!(
        command(&mut room, 1, "SYNC", expired)
            .contains("ROOM W 0 2 0 27015 0 1 1 0 0 - room-id - R\n")
    );
    assert_eq!(command(&mut room, 1, "START", expired), "ERR READY\n");
}

#[test]
fn room_service_leaving_battle_drops_incoming_and_preserves_accepted_outbound() {
    let (mut room, now) = room(&["4", "0", "27015", "-", "-"]);
    join(&mut room, 2, "key-two", "guest-two", "-", now).unwrap();
    join(&mut room, 3, "key-three", "guest-three", "-", now).unwrap();
    start(&mut room, now, &[2, 3]);
    assert_eq!(
        command(&mut room, 1, "M 1 BREACH 10 0 0 20 0 0 0 0 0 0 ELEMENT 0 0 0 0 0 0 0 -1 -1 0 0 0 0 0", now),
        "BREACHED 10\n"
    );
    assert_eq!(
        command(&mut room, 2, "M 1 BREACH 20 0 0 20 0 0 0 0 0 0 ELEMENT 0 0 0 0 0 0 0 -1 -1 0 0 0 0 0", now),
        "BREACHED 20\n"
    );
    assert_eq!(command(&mut room, 2, "LEAVE", now), "LEFT\n");
    assert!(!command(&mut room, 3, "SYNC", now).contains("ZOMBIE 1 10"));
    assert!(command(&mut room, 3, "SYNC", now).contains("ZOMBIE 2 20 0 0 20 0 0"));
    assert_eq!(
        command(&mut room, 1, "M 1 BREACH 11 0 0 20 0 0 0 0 0 0 ELEMENT 0 0 0 0 0 0 0 -1 -1 0 0 0 0 0", now),
        "BREACHED 11\n"
    );
    assert!(command(&mut room, 3, "SYNC", now).contains("ZOMBIE 1 11 0 0 20 0 0"));
    assert_eq!(command(&mut room, 3, "LEAVE", now), "LEFT\n");
    assert_eq!(
        command(&mut room, 1, "M 1 BREACH 12 0 0 20 0 0 0 0 0 0 ELEMENT 0 0 0 0 0 0 0 -1 -1 0 0 0 0 0", now),
        "BREACHED 12\n"
    );
    assert!(command(&mut room, 1, "SYNC", now).contains("STATE 1 0 D 3 1---\n"));
}

#[test]
fn room_service_keeps_used_mower_rows_across_successive_defender_departures() {
    let (mut room, now) = room(&["4", "0", "27015", "-", "-"]);
    join(&mut room, 2, "key-two", "guest-two", "-", now).unwrap();
    join(&mut room, 3, "key-three", "guest-three", "-", now).unwrap();
    start(&mut room, now, &[2, 3]);

    assert_eq!(command(&mut room, 2, "M 1 MOWERS 2", now), "ERR SEAT\n");
    assert_eq!(
        command(&mut room, 3, "M 1 MOWERS 128", now),
        "ERR INVALID\n"
    );
    for _ in 0..2 {
        assert_eq!(command(&mut room, 3, "M 1 MOWERS 36", now), "OK\n");
    }
    assert_eq!(command(&mut room, 3, "LEAVE", now), "LEFT\n");
    assert!(command(&mut room, 2, "SYNC", now).contains("room-id - R 36 1 0 0 RESULTS ANIM MOWER 36\n"));
    assert_eq!(command(&mut room, 2, "M 1 MOWERS 72", now), "OK\n");
    assert_eq!(command(&mut room, 2, "LEAVE", now), "LEFT\n");
    assert!(command(&mut room, 1, "SYNC", now).contains("room-id - R 108 1 0 0 RESULTS ANIM MOWER 108\n"));

    room.run.as_mut().unwrap().stages.truncate(1);
    assert_eq!(command(&mut room, 1, "M 1 CLEAR 0", now), "OK\n");
    let next = now + Duration::from_secs(5);
    assert_eq!(command(&mut room, 1, "START", next), "OK\n");
    let snapshot = command(&mut room, 1, "SYNC", next);
    assert!(snapshot.contains("ROOM L 2 "));
    assert!(snapshot.contains("room-id - R 0 1 0 0 RESULTS ANIM\n"));
}

#[test]
fn room_service_advances_mowers_one_board_at_a_time() {
    let (mut room, now) = room(&["4", "0", "27015", "-", "-"]);
    join(&mut room, 2, "key-two", "guest-two", "-", now).unwrap();
    join(&mut room, 3, "key-three", "guest-three", "-", now).unwrap();
    join(&mut room, 4, "key-four", "guest-four", "-", now).unwrap();
    start(&mut room, now, &[2, 3, 4]);
    assert_eq!(command(&mut room, 2, "LEAVE", now), "LEFT\n");

    assert_eq!(command(&mut room, 4, "M 1 MOWERS 3", now), "OK\n");
    assert!(command(&mut room, 4, "SYNC", now).contains(" MOWER 3\n"));
    assert_eq!(command(&mut room, 3, "M 1 MOWER_EXIT 1", now), "OK\n");
    assert!(command(&mut room, 3, "SYNC", now).contains(" MOWER 0\n"));

    for _ in 0..2 {
        assert_eq!(command(&mut room, 4, "M 1 MOWER_EXIT 1", now), "OK\n");
    }
    assert!(command(&mut room, 3, "SYNC", now).contains(" MOWER 1\n"));
    assert!(command(&mut room, 4, "SYNC", now).contains(" MOWER 2\n"));
    assert_eq!(command(&mut room, 3, "M 1 MOWER_EXIT 1", now), "OK\n");
    assert!(command(&mut room, 1, "SYNC", now).contains(" MOWER 1\n"));

    assert_eq!(command(&mut room, 1, "M 1 MOWER_EXIT 1", now), "OK\n");
    assert_eq!(command(&mut room, 4, "M 1 MOWERS 3", now), "OK\n");
    assert!(command(&mut room, 1, "SYNC", now).contains(" MOWER 0\n"));
    assert_eq!(command(&mut room, 4, "LEAVE", now), "LEFT\n");
    assert!(command(&mut room, 3, "SYNC", now).contains(" MOWER 2\n"));
}

#[test]
fn glacial_epoch_delivers_the_casters_variant_once_to_teammates() {
    let (mut room, now) = room(&["3", "1", "27015", "-", "-"]);
    join(&mut room, 2, "key-two", "guest-two", "-", now).unwrap();
    join(&mut room, 3, "key-three", "guest-three", "-", now).unwrap();
    start(&mut room, now, &[2, 3]);

    assert_eq!(command(&mut room, 1, "M 1 ICECAST 9 20 40 1", now), "REJECT 9\n");
    let caster = room.member_mut(1);
    caster.has_glacial_epoch = true;
    caster.has_absolute_zero = true;
    assert_eq!(command(&mut room, 1, "M 1 ICECAST 9 20 40 1", now), "ICECASTED 9\n");
    assert!(!command(&mut room, 1, "SYNC", now).contains("ICEFIELDS "));
    for seat in [2, 3] {
        assert!(command(&mut room, seat, "SYNC", now).contains("ICEFIELDS 1 9 20 40 1 1\n"));
        assert_eq!(command(&mut room, seat, "M 1 ACKICE 1 9", now), "OK\n");
    }
    assert_eq!(command(&mut room, 1, "M 1 ICECAST 9 20 40 1", now), "ICECASTED 9\n");
    assert!(!command(&mut room, 2, "SYNC", now).contains("ICEFIELDS "));
    assert!(!command(&mut room, 3, "SYNC", now).contains("ICEFIELDS "));
}

#[test]
fn colony_sun_replay_delivers_once_to_each_teammate_and_falls_back_to_self() {
    let (mut room, now) = room(&["3", "1", "27015", "-", "-"]);
    join(&mut room, 2, "key-two", "guest-two", "-", now).unwrap();
    join(&mut room, 3, "key-three", "guest-three", "-", now).unwrap();
    start(&mut room, now, &[2, 3]);

    assert_eq!(command(&mut room, 2, "M 1 COLONYSUN 10", now), "REJECT 10\n");
    room.member_mut(1).has_colony_resonance = true;
    assert_eq!(command(&mut room, 1, "M 1 COLONYSUN 10", now), "GIFTED 10\n");
    assert!(!command(&mut room, 1, "SYNC", now).contains("SUN 1 "));
    for (seat, id) in [(2, 11), (3, 12)] {
        assert!(command(&mut room, seat, "SYNC", now).contains(&format!("SUN 1 {id} 15\n")));
        assert_eq!(command(&mut room, seat, &format!("M 1 ACKS 1 {id}"), now), "OK\n");
    }
    assert_eq!(command(&mut room, 2, "LEAVE", now), "LEFT\n");
    assert_eq!(command(&mut room, 3, "LEAVE", now), "LEFT\n");
    assert_eq!(command(&mut room, 1, "M 1 COLONYSUN 10", now), "GIFTED 10\n");
    assert!(!command(&mut room, 1, "SYNC", now).contains("SUN 1 "));
    assert_eq!(command(&mut room, 1, "M 1 COLONYSUN 13", now), "GIFTED 13\n");
    assert!(command(&mut room, 1, "SYNC", now).contains("SUN 1 13 15\n"));
}

#[test]
fn sun_gift_cooldown_applies_to_the_sender_across_recipients() {
    let (mut room, now) = room(&["3", "0", "27015", "-", "-"]);
    join(&mut room, 2, "guest-key", "guest-id", "-", now).unwrap();
    join(&mut room, 3, "other-key", "other-id", "-", now).unwrap();
    start(&mut room, now, &[2, 3]);

    assert_eq!(command(&mut room, 1, "M 1 GIFT 1 2", now), "GIFTED 1\n");
    assert_eq!(command(&mut room, 1, "M 1 GIFT 1 2", now), "GIFTED 1\n");
    assert_eq!(command(&mut room, 1, "M 1 GIFT 2 3", now), "REJECT 2\n");
    assert_eq!(command(&mut room, 2, "M 1 GIFT 1 3", now), "GIFTED 1\n");
    let before = now + Duration::from_millis(2999);
    assert_eq!(command(&mut room, 1, "M 1 GIFT 3 3", before), "REJECT 3\n");
    let deadline = now + Duration::from_secs(3);
    assert_eq!(command(&mut room, 1, "M 1 GIFT 2 3", deadline), "REJECT 2\n");
    assert_eq!(command(&mut room, 1, "M 1 GIFT 4 3", deadline), "GIFTED 4\n");
}

#[test]
fn room_service_delivers_accepted_sun_before_victory() {
    let (mut room, now) = room(&["2", "0", "27015", "-", "-"]);
    join(&mut room, 2, "guest-key", "guest-id", "-", now).unwrap();
    start(&mut room, now, &[2]);

    assert_eq!(command(&mut room, 1, "M 1 CLEAR 0", now), "OK\n");
    assert_eq!(command(&mut room, 1, "M 1 GIFT 1 2", now), "GIFTED 1\n");
    assert_eq!(command(&mut room, 2, "M 1 CLEAR 0", now), "OK\n");
    let snapshot = command(&mut room, 2, "SYNC", now);
    assert!(snapshot.contains("ROOM P 1 "));
    assert!(snapshot.contains("SUN 1 1 80\n"));
    assert_eq!(command(&mut room, 1, "M 1 GIFT 1 2", now), "GIFTED 1\n");
    assert_eq!(command(&mut room, 1, "M 1 GIFT 2 2", now), "REJECT 2\n");

    assert_eq!(command(&mut room, 2, "M 1 ACKS 1 1", now), "OK\n");
    let snapshot = command(&mut room, 1, "SYNC", now);
    assert!(snapshot.contains("ROOM F 1 "));
    assert!(snapshot.contains("STATE 1 0 V 0 11\n"));
}

#[test]
fn room_service_delivers_cards_once_to_compatible_recipients() {
    let (mut room, now) = room(&["3", "0", "27015", "-", "-"]);
    join(&mut room, 2, "guest-key", "guest-id", "-", now).unwrap();
    join(&mut room, 3, "other-key", "other-id", "-", now).unwrap();
    start(&mut room, now, &[2, 3]);

    assert_eq!(command(&mut room, 1, "M 1 CARDREADY", now), "OK\n");
    let gift = "M 1 GIFTCARD 1 2 48 1 100";
    assert_eq!(command(&mut room, 1, gift, now), "REJECT 1\n");
    assert_eq!(command(&mut room, 2, "M 1 CARDREADY", now), "OK\n");
    for _ in 0..2 {
        assert_eq!(command(&mut room, 1, gift, now), "GIFTED 1\n");
    }
    assert_eq!(command(&mut room, 1, "M 1 GIFT 1 2", now), "REJECT 1\n");
    assert!(!command(&mut room, 3, "SYNC", now).contains("CARD "));
    assert_eq!(
        command(&mut room, 2, "SYNC", now)
            .matches("CARD 1 1 48 1\n")
            .count(),
        1
    );

    assert_eq!(command(&mut room, 2, "M 1 ACKS 1 1", now), "OK\n");
    assert_eq!(command(&mut room, 2, "M 1 ACKS 1 1", now), "OK\n");
    assert!(!command(&mut room, 2, "SYNC", now).contains("CARD "));
    assert_eq!(
        command(&mut room, 1, "M 1 GIFTCARD 2 2 0 -1 150 1", now),
        "GIFTED 2\n"
    );
    assert_eq!(
        command(&mut room, 2, "SYNC", now)
            .matches("CARD 1 2 0 -1 1\n")
            .count(),
        1
    );
    assert_eq!(command(&mut room, 2, "M 1 ACKS 1 2", now), "OK\n");
    assert_eq!(
        command(&mut room, 1, "M 1 GIFTCARD 3 2 48 1 100 1 2", now),
        "GIFTED 3\n"
    );
    assert_eq!(
        command(&mut room, 2, "SYNC", now)
            .matches("CARD 1 3 48 1 1 2\n")
            .count(),
        1
    );
    assert_eq!(command(&mut room, 2, "M 1 ACKS 1 3", now), "OK\n");
    assert_eq!(
        command(&mut room, 1, "M 1 GIFTCARD 4 2 0 -1 150 4", now),
        "REJECT 4\n"
    );
    assert_eq!(
        command(&mut room, 1, "M 1 GIFTCARD 5 2 0 -1 150 1 2", now),
        "REJECT 5\n"
    );
    assert_eq!(
        command(&mut room, 1, "M 1 GIFTCARD 6 2 0 -1 150", now),
        "GIFTED 6\n"
    );
    assert_eq!(command(&mut room, 2, "LEAVE", now), "LEFT\n");
    assert!(command(&mut room, 1, "SYNC", now).contains("REFUND 6 150\n"));
}

#[test]
fn room_service_guest_heartbeat_timeout_pauses_then_aborts_the_battle() {
    let (mut room, now) = room(&["2", "0", "27015", "-", "-"]);
    join(&mut room, 2, "guest-key", "guest-id", "-", now).unwrap();
    start(&mut room, now, &[2]);
    assert_eq!(
        command(&mut room, 1, "PING", now + Duration::from_secs(5)),
        "PONG\n"
    );
    assert!(
        command(&mut room, 1, "SYNC", now + Duration::from_secs(6)).contains("STATE 0 1 R 0 10\n")
    );
    for second in [11, 16, 21, 26, 31] {
        assert_eq!(
            command(&mut room, 1, "PING", now + Duration::from_secs(second)),
            "PONG\n"
        );
    }
    assert!(
        command(&mut room, 1, "SYNC", now + Duration::from_secs(36))
            .contains("ROOM F 1 2 0 27015 0 1 1 0 0 - room-id - A 0 1 0 0 RESULTS ANIM\n")
    );
    assert_eq!(
        room.handshake_v4(
            3,
            false,
            "host-secret",
            &["RESUME", ROOM_HANDSHAKE_VERSION, "room-id", "guest-key"],
            now + Duration::from_secs(36)
        ),
        Err("SESSION")
    );
    assert_eq!(
        command(&mut room, 1, "M 2 CLEAR 0", now + Duration::from_secs(36)),
        "ERR MATCH\n"
    );
    assert!(
        command(&mut room, 1, "SYNC", now + Duration::from_secs(41))
            .contains("ROOM W 0 2 0 27015 0 1 1 0 0 - room-id - R\n")
    );
    assert_eq!(
        join(
            &mut room,
            3,
            "new-key",
            "new-guest",
            "-",
            now + Duration::from_secs(41)
        ),
        Ok(())
    );
}

#[test]
fn room_service_blocks_a_new_last_seat_breach_until_reconnect_without_losing_receipts() {
    let (mut room, now) = room(&["4", "0", "27015", "-", "-"]);
    assert_eq!(command(&mut room, 1, "MOVE 4", now), "OK\n");
    join(&mut room, 2, "key-two", "guest-two", "-", now).unwrap();
    join(&mut room, 3, "key-three", "guest-three", "-", now).unwrap();
    start(&mut room, now, &[2, 3]);
    let prior = "M 1 BREACH 9 0 0 20 0 0 0 0 0 0 ELEMENT 0 0 0 0 0 0 0 -1 -1 0 0 0 0 0";
    let last_seat = "M 1 BREACH 10 0 0 20 0 0 0 0 0 0 ELEMENT 0 0 0 0 0 0 0 -1 -1 0 0 0 0 0";
    assert_eq!(command(&mut room, 3, prior, now), "BREACHED 9\n");
    room.disconnect(2, now);
    assert_eq!(command(&mut room, 3, prior, now), "BREACHED 9\n");
    assert_eq!(command(&mut room, 1, "M 1 ACKZ 2 9", now), "OK\n");
    assert_eq!(command(&mut room, 1, last_seat, now), "REJECT 10\n");
    assert_eq!(command(&mut room, 1, "M 1 CLEAR 1", now), "RETRY\n");
    assert!(command(&mut room, 1, "SYNC", now).contains("STATE 0 1 R 1 01-1\n"));
    assert_eq!(
        room.handshake_v4(
            4,
            false,
            "host-secret",
            &["RESUME", ROOM_HANDSHAKE_VERSION, "room-id", "key-two"],
            now
        ),
        Ok(())
    );
    assert_eq!(command(&mut room, 1, last_seat, now), "BREACHED 10\n");
    assert!(command(&mut room, 1, "SYNC", now).contains("STATE 1 0 D 2 11-1\n"));
}

#[test]
fn room_service_selection_releases_when_a_picked_player_resumes() {
    let (mut room, now) = room(&["2", "0", "27015", "-", "-"]);
    join(&mut room, 2, "guest-key", "guest-id", "-", now).unwrap();
    assert_eq!(command(&mut room, 2, "READY 1", now), "OK\n");
    assert_eq!(command(&mut room, 1, "START", now), "OK\n");
    assert_eq!(command(&mut room, 1, "LOAD 1", now), "OK\n");
    assert_eq!(command(&mut room, 2, "LOAD 1", now), "OK\n");
    skip_empty_augment(&mut room, 2, now);
    assert_eq!(command(&mut room, 2, "PICK 1", now), "OK\n");
    room.disconnect(2, now);
    skip_empty_augment(&mut room, 1, now);
    assert_eq!(command(&mut room, 1, "PICK 1", now), "OK\n");
    assert!(command(&mut room, 1, "SYNC", now).contains("ROOM C 1 "));
    assert_eq!(
        room.handshake_v4(
            3,
            false,
            "host-secret",
            &["RESUME", ROOM_HANDSHAKE_VERSION, "room-id", "guest-key"],
            now
        ),
        Ok(())
    );
    assert!(command(&mut room, 1, "SYNC", now).contains("ROOM P 1 "));
}

#[test]
fn room_service_reconnect_preserves_a_members_manual_pause() {
    let (mut room, now) = room(&["2", "0", "27015", "-", "-"]);
    join(&mut room, 2, "guest-key", "guest-id", "-", now).unwrap();
    start(&mut room, now, &[2]);
    assert_eq!(command(&mut room, 2, "M 1 PAUSE 1", now), "OK\n");
    room.disconnect(2, now);
    assert_eq!(
        room.handshake_v4(
            3,
            false,
            "host-secret",
            &["RESUME", ROOM_HANDSHAKE_VERSION, "room-id", "guest-key"],
            now
        ),
        Ok(())
    );
    assert!(command(&mut room, 1, "SYNC", now).contains("STATE 1 1 R 0 11\n"));
    assert_eq!(command(&mut room, 3, "M 1 PAUSE 0", now), "OK\n");
    assert!(command(&mut room, 1, "SYNC", now).contains("STATE 1 0 R 0 11\n"));
}

#[test]
fn room_service_waiting_reservation_keeps_the_trailing_seat_until_expiration() {
    let (mut room, now) = room(&["4", "0", "27015", "-", "-"]);
    join(&mut room, 2, "guest-key", "guest-id", "-", now).unwrap();
    assert_eq!(command(&mut room, 2, "MOVE 4", now), "OK\n");
    assert_eq!(command(&mut room, 2, "READY 1", now), "OK\n");
    room.disconnect(2, now);
    assert_eq!(command(&mut room, 1, "START", now), "ERR READY\n");
    assert_eq!(
        command(&mut room, 1, "CONFIG 3 0 27015 - -", now),
        "ERR CAPACITY\n"
    );
    assert!(command(&mut room, 1, "SYNC", now).contains("MEMBER 4 2 0 0 1 4775657374\n"));
    for second in [5, 10] {
        assert_eq!(
            command(&mut room, 1, "PING", now + Duration::from_secs(second)),
            "PONG\n"
        );
    }
    let expired = now + Duration::from_secs(15);
    assert_eq!(
        command(&mut room, 1, "CONFIG 3 0 27015 - -", expired),
        "OK\n"
    );
    assert_eq!(
        room.handshake_v4(
            3,
            false,
            "host-secret",
            &["RESUME", ROOM_HANDSHAKE_VERSION, "room-id", "guest-key"],
            expired
        ),
        Err("SESSION")
    );
}
