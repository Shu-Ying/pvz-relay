use std::time::{Duration, Instant};

use super::{ROOM_HANDSHAKE_VERSION, RoomSettings, RoomState};
#[cfg(feature = "online-server")]
use super::{Phase, StageMap, FULL_POOL};

#[test]
fn enemy_hex_nodes_follow_regular_stage_order() {
    use crate::stage::{Difficulty, stages_for_difficulty};
    use super::enemy_hex::tier_at;
    let schedules: &[(Difficulty, &[(usize, usize)])] = &[
        (Difficulty::Fast, &[(3, 1), (5, 2)]),
        (Difficulty::Normal, &[(3, 1), (5, 2), (7, 3)]),
        (Difficulty::Hard, &[(3, 1), (6, 2), (9, 3)]),
        (Difficulty::Extreme, &[(3, 1), (5, 2), (8, 2), (10, 3), (12, 3)]),
    ];
    for &(difficulty, expected) in schedules {
        let stages = stages_for_difficulty(difficulty);
        let nodes = (0..stages.len()).filter_map(|index| {
            tier_at(difficulty, stages, index).map(|tier| (index + 1, tier))
        }).collect::<Vec<_>>();
        assert_eq!(nodes, expected);
        assert_eq!(tier_at(difficulty, stages, 1), None);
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
    assert_eq!(&fields[6..], &["15000", "15000", "PLAYERS"]);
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
fn coop_partner_receives_enemy_hex_choices_and_votes_before_resolution() {
    let (mut room, now) = room(&["3", "0", "27015", "-", "-"]);
    join(&mut room, 2, "partner-key", "partner-id", "-", now).unwrap();
    join(&mut room, 3, "solo-key", "solo-id", "-", now).unwrap();
    for player in [1, 2] {
        assert_eq!(command(&mut room, player, "COOP_CAP 1 2", now), "COOP_CAPABLE 1 2\n");
    }
    assert_eq!(command(&mut room, 1, "COOP_INVITE 2 2", now), "OK\n");
    assert_eq!(command(&mut room, 2, "COOP_REPLY 1 1", now), "OK\n");
    start(&mut room, now, &[3]);
    room.run.as_mut().unwrap().stages = crate::stage::stages_for_difficulty(crate::stage::Difficulty::Fast).to_vec();
    room.advance_to_next_stage(now);
    room.advance_to_next_stage(now);
    for seat in [1, 3] {
        assert_eq!(command(&mut room, seat as u64, "LOAD 3", now), "OK\n");
        for slot in &mut room.member_mut(seat).augments {
            slot.draft.status = 3;
        }
    }
    for actor in [1, 3] {
        assert_eq!(command(&mut room, actor, "ENEMY_HEX_READY 3", now), "OK\n");
    }
    let snapshot = command(&mut room, 2, "SYNC", now);
    assert!(snapshot.contains("STAGE 3 3 "));
    let start = snapshot.lines().find(|line| line.starts_with("ENEMY_HEX_VOTE_START ")).unwrap();
    let choice = start.split_whitespace().nth(4).unwrap();
    let other = start.split_whitespace().nth(5).unwrap();
    let change = format!("ENEMY_HEX_VOTE_CAST 3 {other}");
    assert_eq!(command(&mut room, 2, &change, now), "OK\n");
    let cast = format!("ENEMY_HEX_VOTE_CAST 3 {choice}");
    assert_eq!(command(&mut room, 2, &cast, now), "OK\n");
    let snapshot = command(&mut room, 2, "SYNC", now);
    assert!(snapshot.contains(&format!("ENEMY_HEX_VOTE_UPDATE 3 1:{choice}\n")));
    assert!(!snapshot.contains("ENEMY_HEX_VOTE_RESULT"));
    assert_eq!(command(&mut room, 1, &cast, now), "OK\n");
    let snapshot = command(&mut room, 3, "SYNC", now);
    assert!(snapshot.contains(" PLAYERS 1:0 2:0\n"), "{snapshot}");
    assert!(!snapshot.contains("ENEMY_HEX_VOTE_RESULT"));
    assert_eq!(command(&mut room, 3, &change, now), "OK\n");
    for player in [1, 2, 3] {
        let snapshot = command(&mut room, player, "SYNC", now);
        assert!(snapshot.contains(" PLAYERS 1:0 2:0 3:1\n"), "{snapshot}");
        assert!(snapshot.contains(&format!("ENEMY_HEX_VOTE_RESULT 3 {choice} {choice}\n")));
    }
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
fn score_prep_freezes_weather_and_rearms_lightning_on_start() {
    let (mut room, now) = room(&["2", "1", "27015", "-", "-"]);
    join(&mut room, 2, "weather-two", "weather-id-two", "-", now).unwrap();
    start(&mut room, now, &[2]);
    room.settings.game_mode = crate::stage::GameMode::Score;
    room.phase = super::Phase::Prep;
    let run = room.run.as_mut().unwrap();
    run.mutators.active_mutator_id = Some(crate::stage::LIGHTNING_NIGHT.into());
    run.lightning_remaining = Duration::from_millis(1);
    run.last_lightning_tick = Some(now);
    let battle = now + Duration::from_secs(300);
    room.tick_stage_weather(battle);
    let run = room.run.as_ref().unwrap();
    assert_eq!(run.lightning_remaining, Duration::from_millis(1));
    assert_eq!(run.lightning_seq, 0);
    for member in room.members.iter_mut().flatten() {
        member.prep_ready = true;
    }
    room.begin_pending_battle(battle);
    assert!(room.phase == super::Phase::Playing);
    room.tick_stage_weather(battle);
    let run = room.run.as_ref().unwrap();
    assert_eq!(run.lightning_seq, 0);
    assert_eq!(run.last_lightning_tick, Some(battle));
    assert!(run.lightning_remaining >= Duration::from_millis(room.lightning_night.min_interval_ms.into()));
}

#[test]
fn snow_stack_routes_to_next_seat_and_deduplicates_retries() {
    let (mut room, now) = room(&["3", "1", "27015", "-", "-"]);
    room.set_stage_mutator_registry(vec![crate::stage_mutator::StageMutatorEntry {
        id: crate::stage::SNOW_SKATING.into(), base_weight: 100.0, min_stage: 2, max_stage: 100, enabled: true,
    }]).unwrap();
    join(&mut room, 2, "snow-two", "snow-id-two", "-", now).unwrap();
    join(&mut room, 3, "snow-three", "snow-id-three", "-", now).unwrap();
    start(&mut room, now, &[2, 3]);
    room.run.as_mut().unwrap().mutators.mutator_miss_streak = 9;
    room.advance_to_next_stage(now);
    room.phase = super::Phase::Playing;
    let run = room.run.as_mut().unwrap();
    assert_ne!(run.mutators.active_mutator_id(), Some(crate::stage::SNOW_SKATING));
    run.mutators.active_mutator_id = Some(crate::stage::SNOW_SKATING.into()); // legacy transport fixture
    run.lightning_seq = 1;
    run.snow_ticks = 1;
    run.last_lightning_tick = Some(now);
    run.lightning_remaining = Duration::ZERO;
    room.tick_stage_weather(now);
    let run = room.run.as_mut().unwrap();
    assert_eq!(run.snow_routes, vec![(1, 2), (2, 3)]);
    run.snow_columns = (1 << 0) | (1 << 4) | (1 << 8);

    let match_id = room.match_id;
    let payload = "0,-1,1,2,0,50,100;1,-1,1,0,0,75,125,2,0,-10000";
    let send = format!("M {match_id} SNOWSTACK 1 8 {payload}");
    assert_eq!(command(&mut room, 1, &send, now), "OK\n");
    assert_eq!(command(&mut room, 1, &send, now), "OK\n");
    assert_eq!(command(&mut room, 2, "SYNC", now).matches(&format!("SNOWSTACK 1 1 8 {payload}\n")).count(), 1);
    assert!(!command(&mut room, 3, "SYNC", now).contains("SNOWSTACK 1 1 8"));
    let ack = format!("M {match_id} ACKSNOW 1 1 8");
    assert_eq!(command(&mut room, 2, &ack, now), "OK\n");
    assert!(!command(&mut room, 2, "SYNC", now).contains("SNOWSTACK 1 1 8"));
    assert!(command(&mut room, 1, "SYNC", now).contains("SNOWSENT 1 8"));
    assert!(command(&mut room, 3, "SYNC", now).contains(" SNOWROUTE 2 0\n"));

    // The middle seat leaves after one column was accepted but before the others arrive.
    let late = format!("M {match_id} SNOWSTACK 1 4 {payload}");
    assert_eq!(command(&mut room, 2, &late, now), "OK\n");
    room.leave(2, now);
    assert_eq!(command(&mut room, 1, &late, now), "OK\n");
    assert_eq!(command(&mut room, 1, &send, now), "OK\n");
    for token in [1, 3] {
        let snapshot = command(&mut room, token, "SYNC", now);
        assert!(snapshot.contains(" SNOWROUTE 0 0\n"));
        assert!(!snapshot.contains("SNOWSTACK "));
    }
    // Neither a missing submission nor an unacknowledged delivery may stall the next storm.
    room.run.as_mut().unwrap().lightning_remaining = Duration::ZERO;
    room.tick_stage_weather(now);
    assert_eq!(room.run.as_ref().unwrap().lightning_seq, 2);
    room.run.as_mut().unwrap().lightning_remaining = Duration::ZERO;
    room.tick_stage_weather(now);
    assert_eq!(room.run.as_ref().unwrap().snow_routes, vec![(1, 3)]);
    assert!(command(&mut room, 3, "SYNC", now).contains(" SNOWROUTE 1 0\n"));

    // A lost submission and an unacknowledged column must not hold the lawn forever.
    let run = room.run.as_mut().unwrap();
    run.snow_columns = 0b111;
    run.lightning_remaining = Duration::from_secs(60);
    let upload = format!("M {match_id} SNOWSTACK 2 0 {payload}");
    assert_eq!(command(&mut room, 1, &upload, now), "OK\n");
    assert!(command(&mut room, 3, "SYNC", now).contains("SNOWSTACK 2 1 0 "));
    let step = Duration::from_millis(10);
    room.run.as_mut().unwrap().snow_handoff_elapsed = super::SNOW_HANDOFF_TIMEOUT - step;
    room.tick_stage_weather(now);
    assert_eq!(room.run.as_ref().unwrap().snow_routes, vec![(1, 3)]);
    let now = now + step;
    room.tick_stage_weather(now);
    assert_eq!(command(&mut room, 1, &upload, now), "OK\n");
    for token in [1, 3] {
        let snapshot = command(&mut room, token, "SYNC", now);
        assert!(snapshot.contains(" SNOWROUTE 0 0\n"));
        assert!(!snapshot.contains("SNOWSTACK "));
    }

    // A fresh storm uses a fresh timeout. Completed routes close without waiting.
    for _ in 0..2 {
        room.run.as_mut().unwrap().lightning_remaining = Duration::ZERO;
        room.tick_stage_weather(now);
    }
    let run = room.run.as_mut().unwrap();
    assert_eq!(run.lightning_seq, 3);
    assert_eq!(run.snow_handoff_elapsed, Duration::ZERO);
    run.snow_columns = 0b111;
    for column in 0..3 {
        let send = format!("M {match_id} SNOWSTACK 3 {column} -");
        let ack = format!("M {match_id} ACKSNOW 3 1 {column}");
        assert_eq!(command(&mut room, 1, &send, now), "OK\n");
        assert_eq!(command(&mut room, 3, &ack, now), "OK\n");
    }
    room.tick_stage_weather(now);
    assert!(room.run.as_ref().unwrap().snow_routes.is_empty());
    assert!(command(&mut room, 3, "SYNC", now).contains(" SNOWROUTE 0 0\n"));
}

#[test]
fn final_snow_handoff_rechecks_recorded_clears_without_another_client_report() {
    for completion in ["ack", "timeout", "leave"] {
        let (mut room, now) = room(&["2", "1", "27015", "-", "-"]);
        room.set_stage_mutator_registry(vec![crate::stage_mutator::StageMutatorEntry {
            id: crate::stage::SNOW_SKATING.into(), base_weight: 100.0, min_stage: 2, max_stage: 100, enabled: true,
        }]).unwrap();
        join(&mut room, 2, "snow-two", "snow-id-two", "-", now).unwrap();
        start(&mut room, now, &[2]);
        room.run.as_mut().unwrap().mutators.mutator_miss_streak = 9;
        room.advance_to_next_stage(now);
        room.phase = super::Phase::Playing;
        let run = room.run.as_mut().unwrap();
        run.mutators.active_mutator_id = Some(crate::stage::SNOW_SKATING.into()); // legacy transport fixture
        run.lightning_seq = 1;
        run.snow_ticks = 1;
        run.last_lightning_tick = Some(now);
        run.lightning_remaining = Duration::ZERO;
        room.combat.as_mut().unwrap().report_clear(2, 0).unwrap();
        room.tick_stage_weather(now);
        room.run.as_mut().unwrap().snow_columns = 1;
        let id = room.match_id;
        assert_eq!(command(&mut room, 1, &format!("M {id} SNOWSTACK 1 0 -"), now), "OK\n");
        let status = room.combat.as_mut().unwrap().report_clear(1, 0).unwrap();
        assert_eq!(status, super::MatchStatus::Running);
        match completion {
            "ack" => {
                assert_eq!(command(&mut room, 2, &format!("M {id} ACKSNOW 1 1 0"), now), "OK\n");
                room.tick_stage_weather(now);
            }
            "timeout" => room.tick_stage_weather(now + super::SNOW_HANDOFF_TIMEOUT),
            _ => room.leave(2, now),
        }
        assert!(matches!(room.phase, super::Phase::Finished { result: 'V', .. }), "{completion}");
    }
}

#[test]
fn stage_mutator_is_selected_once_and_reused_by_sync() {
    let (mut room, now) = room(&["2", "1", "27015", "-", "-"]);
    room.set_stage_mutator_registry(vec![crate::stage_mutator::StageMutatorEntry {
        id: "portal".into(), base_weight: 100.0, min_stage: 2, max_stage: 100, enabled: true,
    }]).unwrap();
    join(&mut room, 2, "guest-key", "guest-id", "-", now).unwrap();
    start(&mut room, now, &[2]);

    let mutators = &mut room.run.as_mut().unwrap().mutators;
    assert_eq!(mutators.active_mutator_id(), None);
    mutators.mutator_miss_streak = 9;
    room.advance_to_next_stage(now);

    let weather = (room.run.as_ref().unwrap().weather as u8).to_string();
    for token in [1, 2, 1] {
        let reply = command(&mut room, token, "SYNC", now);
        assert!(reply.lines().any(|l| l.starts_with("STAGE ") && l.split_whitespace().nth(21)==Some(weather.as_str())));
        assert!(
            reply.lines().any(|line| line.starts_with("STAGE ") && line.split_whitespace().nth(14) == Some("portal"))
        );
    }
    let run = room.run.as_ref().unwrap();
    assert_eq!(run.mutators.mutator_miss_streak, 0);
    assert!(run.mutators.last_stage_had_mutator);
    while room.has_next_stage() {
        let mutators = &mut room.run.as_mut().unwrap().mutators;
        mutators.mutator_miss_streak = 9;
        mutators.last_stage_had_mutator = false;
        room.advance_to_next_stage(now);
        assert_eq!(room.run.as_ref().unwrap().mutators.active_mutator_id(), None);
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
            max_stage: 100,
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

pub(super) fn room(settings: &[&str]) -> (RoomState, Instant) {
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
                "486f7374",
                "0",
            ],
            now
        ),
        Ok(())
    );
    (room, now)
}

pub(super) fn join(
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
            "0",
        ],
        now,
    )
}

pub(super) fn command(room: &mut RoomState, token: u64, command: &str, now: Instant) -> String {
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

pub(super) fn start(room: &mut RoomState, now: Instant, guests: &[u64]) {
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
#[cfg(feature = "online-server")]
fn speedrun_primary_departure_never_grants_victory_or_ranking() {
    for enabled in [false, true] {
        for already_clear in [false, true] {
            let (mut r, now) = room(&["2", "0", "27015", "-", "-"]);
            join(&mut r, 2, "guest-key", "guest-id", "-", now).unwrap();
            r.settings.port = None;
            r.speedrun.enabled = enabled;
            r.set_leaderboard(1, Some("test".into()), false);
            start(&mut r, now, &[2]);
            r.run.as_mut().unwrap().stages.truncate(1);
            assert!(r.cloud.binding.is_none());
            assert_eq!(r.speedrun.active.is_some(), enabled);
            if already_clear {
                assert_eq!(command(&mut r, 1, "M 1 CLEAR 0", now), "OK\n");
            }
            assert_eq!(command(&mut r, 2, "LEAVE", now), "LEFT\n");
            assert!(r.speedrun.active.is_none());
            if already_clear {
                assert!(matches!(r.phase, Phase::Finished { result: 'A', .. }));
            } else {
                assert!(r.phase == Phase::Playing);
                assert_eq!(command(&mut r, 1, "M 1 CLEAR 0", now), "OK\n");
                assert!(matches!(r.phase, Phase::Finished { result: 'V', .. }));
            }
            r.return_to_waiting(false, now);
            assert!(r.take_speedrun_submission().is_none());
            assert_eq!(command(&mut r, 1, "START", now), "OK\n");
            assert_eq!(r.speedrun.active.is_some(), enabled);
        }
    }
}

#[test]
#[cfg(feature = "online-server")]
fn departing_coop_partner_does_not_disqualify_the_lawn() {
    let (mut r, now) = room(&["2", "0", "27015", "-", "-"]);
    join(&mut r, 2, "partner-key", "partner-id", "-", now).unwrap();
    for actor in [1, 2] {
        assert_eq!(command(&mut r, actor, "COOP_CAP 1 2", now), "COOP_CAPABLE 1 2\n");
    }
    assert_eq!(command(&mut r, 1, "COOP_INVITE 2 2", now), "OK\n");
    assert_eq!(command(&mut r, 2, "COOP_REPLY 1 1", now), "OK\n");
    r.settings.port = None;
    r.speedrun.enabled = true;
    r.set_leaderboard(1, Some("test".into()), false);
    start(&mut r, now, &[]);
    r.run.as_mut().unwrap().stages.truncate(1);
    r.run.as_mut().unwrap().mutators.active_mutator_id = None;
    assert_eq!(command(&mut r, 2, "LEAVE", now), "LEFT\n");
    assert!(r.speedrun.active.is_some());
    assert_eq!(command(&mut r, 1, "M 1 CLEAR 0", now), "OK\n");
    r.tick(now + Duration::from_secs(10));
    let body = r.take_speedrun_submission().unwrap();
    assert_eq!(body["seat_count"], 1);
    assert_eq!(body["has_coop"], true);
    assert_eq!(body["participants"].as_array().unwrap().len(), 1);
}

#[test]
#[cfg(feature = "online-server")]
fn observer_leave_and_post_clear_reports_preserve_final_victory() {
    let (mut r, now) = room(&["2", "0", "27015", "1", "41", "-"]);
    join(&mut r, 2, "guest-key", "guest-id", "-", now).unwrap();
    watch_room(&mut r, 3, "watch-key", "watch-id", "-", now).unwrap();
    r.settings.port = None;
    r.speedrun.enabled = true;
    r.set_leaderboard(1, Some("test".into()), false);
    start(&mut r, now, &[2]);
    r.run.as_mut().unwrap().stages.truncate(1);
    r.run.as_mut().unwrap().mutators.active_mutator_id = None;
    r.run.as_mut().unwrap().stages[0].map = StageMap::Roof;
    assert_eq!(command(&mut r, 3, "LEAVE", now), "LEFT\n");
    assert!(r.speedrun.active.is_some());
    for (actor, action) in [
        (1, "M 1 STAGE_PLANT_STATS 0 0:3"),
        (1, "M 1 CLEAR 0"),
        (1, "M 1 STAGE_PLANT_STATS 0 0:3 44:4"),
        (2, "M 1 CLEAR 0"),
    ] {
        assert_eq!(command(&mut r, actor, action, now), "OK\n");
    }
    assert!(r.take_speedrun_submission().is_none());
    let later = now + Duration::from_secs(1);
    for _ in 0..2 {
        assert_eq!(command(&mut r, 1, "M 1 STAGE_PLANT_STATS 0 0:3 44:6", later), "OK\n");
    }
    r.tick(now + Duration::from_secs(5));
    let body = r.take_speedrun_submission().unwrap();
    assert_eq!(body["participants"][0]["main_plant_count"], 6);
    assert_eq!(body["rta_ms"], 1);
    assert_eq!(body["mowers_total"], 7);
    assert_eq!(body["mowers_remaining"], 7);
    assert!(r.take_speedrun_submission().is_none());
}

#[test]
#[cfg(feature = "online-server")]
fn full_pool_mowers_use_six_distinct_permanent_slots() {
    let (mut r, now) = room(&["2", "0", "27015", "-", "-"]);
    r.settings.port = None;
    r.speedrun.enabled = true;
    r.set_leaderboard(1, Some("test".into()), false);
    start(&mut r, now, &[]);
    r.run.as_mut().unwrap().mutators.active_mutator_id = Some(FULL_POOL.into());
    assert_eq!(r.run.as_ref().unwrap().current_stage().map, StageMap::Pool);
    let slots: Vec<_> = (0..6).map(|row| crate::stage::row_to_mower_slot(row, true).unwrap()).collect();
    assert_eq!(slots, [0, 1, 5, 6, 3, 4]);
    let mask = slots.iter().fold(0u8, |mask, &slot| mask | (1 << slot));
    assert_eq!(mask, 0x7b);
    assert_eq!(command(&mut r, 1, &format!("M 1 MOWERS {mask}"), now), "OK\n");
    assert_eq!(r.used_mower_rows, mask);
    r.run.as_mut().unwrap().stages.truncate(1);
    r.finish(now, 'V');
    let body = r.speedrun.pending.as_ref().unwrap();
    assert_eq!(body["mowers_total"], 7);
    assert_eq!(body["mowers_remaining"], 1);
    assert_eq!(body["mowers_lost_water"], 2);
    assert_eq!(body["mowers_lost_land"], 4);
}

#[test]
fn mixed_clients_follow_legacy_finish_without_partial_stats() {
    let (mut room, now) = room(&["2", "0", "27015", "-", "-"]);
    join(&mut room, 2, "guest-key", "guest-id", "-", now).unwrap();
    start(&mut room, now, &[2]);
    room.run.as_mut().unwrap().stages.truncate(1);
    let legacy = command(&mut room, 2, "SYNC", now);
    assert!(legacy.contains(" 0 RESULTS ANIM MOWER 0 CARDHEX 0\n"));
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
    room.settings.game_mode = crate::stage::GameMode::Score;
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
    room.settings.game_mode = crate::stage::GameMode::Score;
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
            super::RoomAdmission::Resume { extensions: &[], key: "guest-key" },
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
    room.settings.game_mode = crate::stage::GameMode::Score;
    command(&mut room, 1, "SYNC", now);
    command(&mut room, 2, "SYNC RESULTS ANIM", now);
    room.disconnect(2, now);
    room.admit(3, super::RoomAdmission::Resume { extensions: &[], key: "guest-key" }, now)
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
    room.admit(4, super::RoomAdmission::Resume { extensions: &[], key: "guest-key" }, mid)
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
    assert!(snapshot.contains("RESULTS S 5000\n"));
    assert!(!snapshot.contains("RESULTROW "));

    let next = now + Duration::from_millis(5000);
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
    // Truncating the run makes stage two the boss stage. Only a dead boss permits CLEAR.
    assert_eq!(command(&mut room, 1, "M 2 CLEAR 0 1 5", next), "ERR INVALID\n");
    room.run.as_mut().unwrap().boss.as_mut().unwrap().hp = 0;
    assert_eq!(command(&mut room, 1, "M 2 CLEAR 0 1 5", next), "OK\n");
    assert_eq!(command(&mut room, 3, "M 2 CLEAR 0 1 2", next), "OK\n");
    let snapshot = command(&mut room, 1, "SYNC RESULTS", next);
    assert!(snapshot.contains("RESULTS V 10000\n"));
    assert!(snapshot.contains(
        "RESULTROW 1 486f7374 0 0 0\nRESULTROW 2 4775657374 0 0 0\nRESULTROW 3 4775657374 0 0 0\n"
    ));
}

#[test]
fn explorer_breach_requires_slot_and_three_bit_state() {
    for enabled in [false, true] {
        let (mut room, now) = room(&["2", "1", "27015", "-", "-"]);
        join(&mut room, 2, "guest-key", "guest-id", "-", now).unwrap();
        room.member_mut(1).extensions = vec![0, 0, 0, 0, 0, 0, 123];
        if enabled {
            room.member_mut(2).extensions = room.member(1).extensions.clone();
        }
        start(&mut room, now, &[2]);
        for state in 0..=8 {
            let id = state + 1;
            let body = format!("33 2 450 0 0 0 0 0 {} ELEMENT 0 0 0 0 0 0 0 -1 -1 0 0 0 0 0", state << 16);
            let reply = command(&mut room, 1, &format!("M 1 BREACH {id} {body}"), now);
            if enabled && state < 8 {
                assert_eq!(reply, format!("BREACHED {id}\n"));
                assert!(command(&mut room, 2, "SYNC", now).contains(&format!("ZOMBIE 1 {id} {body}")));
            } else {
                assert_eq!(reply, format!("REJECT {id}\n"));
            }
        }
    }
}

#[test]
fn explorer_blind_box_requires_slot_and_ack_before_clear() {
    for enabled in [false, true] {
        let (mut room, now) = room(&["2", "1", "27015", "-", "-"]);
        join(&mut room, 2, "guest-key", "guest-id", "-", now).unwrap();
        room.member_mut(1).extensions = vec![0, 0, 0, 0, 0, 0, 123];
        if enabled {
            room.member_mut(2).extensions = room.member(1).extensions.clone();
        }
        start(&mut room, now, &[2]);
        let shell = "0 2 50 0 0 0 0 0 0 ELEMENT 0 0 0 0 0 0 0 -1 -1 0 0 0 0 0 BLINDBOX 1 50 0 33";
        let armored = format!("M 1 BREACH 1 {shell} 1 0 0 0");
        assert_eq!(command(&mut room, 1, &armored, now), "REJECT 1\n");
        let breach = format!("M 1 BREACH 2 {shell} 0 0 0 0");
        let reply = command(&mut room, 1, &breach, now);
        if !enabled {
            assert_eq!(reply, "REJECT 2\n");
            continue;
        }
        assert_eq!(reply, "BREACHED 2\n");
        assert_eq!(command(&mut room, 1, &breach, now), "BREACHED 2\n");
        assert!(command(&mut room, 2, "SYNC", now).contains(&format!("ZOMBIE 1 2 {shell} 0 0 0 0")));
        assert_eq!(command(&mut room, 2, "M 1 CLEAR 1", now), "RETRY\n");
        assert_eq!(command(&mut room, 2, "M 1 ACKZ 1 2", now), "OK\n");
        assert_eq!(command(&mut room, 2, "M 1 CLEAR 1", now), "OK\n");
        assert_eq!(command(&mut room, 1, "M 1 CLEAR 1", now), "OK\n");
    }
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
fn room_transfers_each_element_resistance_timer() {
    let (mut room, now) = room(&["2", "2", "27015", "-", "-"]);
    join(&mut room, 2, "guest-key", "guest-id", "-", now).unwrap();
    start(&mut room, now, &[2]);

    let zombie = "0 2 90 0 0 0 0 0 0 ELEMENT 0 0 0 0 0 0 0 -1 -1 0 0 0 0 0 SLOTS 0 0 0 4 3000 10";
    let invalid = format!("M 1 BREACH 1 {zombie} WARD 6001 0 0 1500");
    assert_eq!(command(&mut room, 1, &invalid, now), "REJECT 1\n");

    let valid = format!("{zombie} WARD 1200 0 50 1500 ARMOR 0 0 0 0 0");
    assert_eq!(command(&mut room, 1, &format!("M 1 BREACH 2 {valid}"), now), "BREACHED 2\n");
    assert!(command(&mut room, 2, "SYNC", now).lines().any(|line| line == format!("ZOMBIE 1 2 {valid}")));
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
    assert_two_hop_poison_credit(false);
}

#[test]
fn coop_poison_credit_preserves_the_operator_across_two_relay_hops() {
    assert_two_hop_poison_credit(true);
}

fn assert_two_hop_poison_credit(partner_effect: bool) {
    let (mut room, now) = room(&[if partner_effect { "4" } else { "3" }, "1", "27015", "-", "-"]);
    join(&mut room, 2, "guest-two-key", "guest-two-id", "-", now).unwrap();
    join(&mut room, 3, "guest-three-key", "guest-three-id", "-", now).unwrap();
    if partner_effect {
        join(&mut room, 4, "partner-key", "partner-id", "-", now).unwrap();
        for actor in [1, 4] {
            assert_eq!(command(&mut room, actor, "COOP_CAP 1 2", now), "COOP_CAPABLE 1 2\n");
        }
        assert_eq!(command(&mut room, 1, "COOP_INVITE 4 4", now), "OK\n");
        assert_eq!(command(&mut room, 4, "COOP_REPLY 1 1", now), "OK\n");
    }
    start(&mut room, now, &[2, 3]);

    let flags = if partner_effect { 1_u32 << 30 } else { 0 };
    let first = format!("4 2 38 12 0 0 0 0 {flags} ELEMENT 3 1 10000 250 0 300 90000 20 1 360 0 0 0 0");
    assert_eq!(command(&mut room, 1, &format!("M 1 BREACH 1 {first}"), now), "BREACHED 1\n");
    assert!(command(&mut room, 2, "SYNC", now).contains(&format!("ZOMBIE 1 1 {first}\n")));
    assert_eq!(command(&mut room, 2, "M 1 ACKZ 1 1", now), "OK\n");
    let second = format!("4 2 12 0 0 0 0 0 {flags} ELEMENT 3 1 10000 150 0 300 50000 20 1 333 50 0 0 0");
    assert_eq!(command(&mut room, 2, &format!("M 1 BREACH 1 {second}"), now), "BREACHED 1\n");
    assert!(command(&mut room, 3, "SYNC", now).contains(&format!("ZOMBIE 2 1 {second}\n")));
    assert_eq!(command(&mut room, 3, "M 1 BURNKILL 8 2 1 20 2 1 1", now), "REJECT 8\n");
    for _ in 0..2 {
        assert_eq!(command(&mut room, 3, "M 1 BURNKILL 9 2 1 20 1 1 0", now), "BURNKILLED 9\n");
        assert_eq!(command(&mut room, 3, "M 1 BURNKILL 10 2 1 20 1 0 1", now), "BURNKILLED 10\n");
    }
    assert_eq!(room.member(1).progress.as_ref().unwrap().earned_experience, 40);
    assert_eq!(room.member(3).progress.as_ref().unwrap().earned_experience, 0);
    let credit = if partner_effect { "BURN_CREDIT 1 2 1 20 2\n" } else { "BURN_CREDIT 1 2 1 20\n" };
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
    assert!(command(&mut room, 1, "SYNC", now).contains(" LOADOUT 6 0,1 1,49 0 TROPHY 0 SEAT_MODIFIERS 1 1 0 0\n"));
    assert_eq!(command(&mut room, 3, "PICK 1", now), "OK\n");
    assert!(command(&mut room, 1, "SYNC", now).contains("ROOM P 1 "));
}

#[test]
fn room_service_validates_room_password_and_hides_it_from_guests() {
    let (mut room, now) = room(&["2", "1", "27015", "e688bf", "7077"]);
    assert_eq!(
        room.discovery().as_deref(),
        Some("PVZ_RELAY_ROOM 4 room-id 27015 2 1 1 1 e688bf 486f7374 0 1 0")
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
        assert!(snapshot.contains("MEMBER 1 1 1 0 4 486f7374 "));
        assert!(snapshot.contains("MEMBER 2 2 1 1 0 4775657374 "));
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
    assert!(command(&mut room, 3, "SYNC", now).contains("MEMBER 2 2 1 0 0 4775657374 "));
}

#[test]
fn seat_modifiers_follow_occupied_order_and_match_the_opening_wave_table() {
    let (mut room, now) = room(&["4", "0", "27015", "-", "-"]);
    // Snow uses its own spawn pool. Keep the unit-cost fixture deterministic.
    room.game_config = crate::game_config::GameConfig::parse(br#"{
        "weather_system":{"probabilities":{"clear":1,"rain":0,"acid_rain":0,"light_snow":0,"heavy_snow":0,"fog":0}},
        "waves":{"stages":{"fast":{"1":{"zombiePool":[0]}}}}
    }"#).unwrap().into();
    room.stage_mutator_registry.clear();
    let gradients = ["1 1 0 0", "1.2 1.15 75 0", "1.5 1.35 125 0.08", "2 1.6 200 0.15"];
    let synced = |room: &mut RoomState, seats: &[usize]| {
        let snapshot = command(room, 1, "SYNC", now);
        for (distance, seat) in seats.iter().rev().enumerate() {
            let prefix = format!("MEMBER {seat} ");
            let suffix = format!(" SEAT_MODIFIERS {}", gradients[distance]);
            assert!(snapshot.lines().any(|line| line.starts_with(&prefix) && line.ends_with(&suffix)));
        }
    };

    synced(&mut room, &[1]);
    join(&mut room, 2, "seat-two-key", "seat-two-id", "-", now).unwrap();
    assert_eq!(command(&mut room, 2, "MOVE 4", now), "OK\n");
    synced(&mut room, &[1, 4]);
    join(&mut room, 3, "seat-three-key", "seat-three-id", "-", now).unwrap();
    synced(&mut room, &[1, 2, 4]);
    join(&mut room, 4, "seat-four-key", "seat-four-id", "-", now).unwrap();
    synced(&mut room, &[1, 2, 3, 4]);
    assert_eq!(command(&mut room, 4, "LEAVE", now), "LEFT\n");
    synced(&mut room, &[1, 2, 4]);
    join(&mut room, 5, "last-guest-key", "last-guest-id", "-", now).unwrap();
    assert_eq!(command(&mut room, 1, "SWAP 4 2", now), "OK\n");
    assert_eq!(command(&mut room, 2, "SWAPREPLY 1 1", now), "OK\n");
    let swapped = command(&mut room, 1, "SYNC", now);
    assert!(swapped.lines().any(|line| line.starts_with("MEMBER 1 2 ") && line.ends_with(gradients[3])));
    assert!(swapped.lines().any(|line| line.starts_with("MEMBER 4 1 ") && line.ends_with(gradients[0])));

    for token in [2, 3, 5] {
        assert_eq!(command(&mut room, token, "READY 1", now), "OK\n");
    }
    assert_eq!(command(&mut room, 1, "START", now), "OK\n");
    synced(&mut room, &[1, 2, 3, 4]);
    let front = command(&mut room, 2, "SYNC", now);
    let anchor = command(&mut room, 1, "SYNC", now);
    assert!(front.contains("OPENING_SUN 1 250\n"));
    assert!(anchor.contains("OPENING_SUN 1 50\n"));
    let first_wave_count = |snapshot: &str| {
        snapshot.lines().find_map(|line| line.strip_prefix("WAVE 1 "))
            .unwrap().split(',').count()
    };
    // Round each seat independently: 2 * 0.65 * (2.0 or 1.0).
    assert_eq!((first_wave_count(&front), first_wave_count(&anchor)), (3, 1));
    let front_refresh = command(&mut room, 2, "WAVES 1", now);
    assert!(front.lines().filter(|line| line.starts_with("WAVE ")).eq(
        front_refresh.lines().filter(|line| line.starts_with("WAVE "))
    ));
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
    assert!(snapshot.contains("MEMBER 2 3 1 1 1 4775657374 "));
    assert!(snapshot.contains("MEMBER 3 2 1 0 1 4775657374 "));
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
        "0",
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
    assert!(command(&mut room, 3, "SYNC", now).contains("MEMBER 2 2 1 0 1 4775657374 "));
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
    assert!(command(&mut room, 2, "SYNC", now).contains("room-id - R 36 1 0 0 RESULTS ANIM MOWER 36 CARDHEX 0\n"));
    assert_eq!(command(&mut room, 2, "M 1 MOWERS 72", now), "OK\n");
    assert_eq!(command(&mut room, 2, "LEAVE", now), "LEFT\n");
    assert!(command(&mut room, 1, "SYNC", now).contains("room-id - R 108 1 0 0 RESULTS ANIM MOWER 108 CARDHEX 0\n"));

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
    assert!(command(&mut room, 4, "SYNC", now).contains(" MOWER 3 CARDHEX 0\n"));
    assert_eq!(command(&mut room, 3, "M 1 MOWER_EXIT 1", now), "OK\n");
    assert!(command(&mut room, 3, "SYNC", now).contains(" MOWER 0 CARDHEX 0\n"));

    for _ in 0..2 {
        assert_eq!(command(&mut room, 4, "M 1 MOWER_EXIT 1", now), "OK\n");
    }
    assert!(command(&mut room, 3, "SYNC", now).contains(" MOWER 1 CARDHEX 0\n"));
    assert!(command(&mut room, 4, "SYNC", now).contains(" MOWER 2 CARDHEX 0\n"));
    assert_eq!(command(&mut room, 3, "M 1 MOWER_EXIT 1", now), "OK\n");
    assert!(command(&mut room, 1, "SYNC", now).contains(" MOWER 1 CARDHEX 0\n"));

    assert_eq!(command(&mut room, 1, "M 1 MOWER_EXIT 1", now), "OK\n");
    assert_eq!(command(&mut room, 4, "M 1 MOWERS 3", now), "OK\n");
    assert!(command(&mut room, 1, "SYNC", now).contains(" MOWER 0 CARDHEX 0\n"));
    assert_eq!(command(&mut room, 4, "LEAVE", now), "LEFT\n");
    assert!(command(&mut room, 3, "SYNC", now).contains(" MOWER 2 CARDHEX 0\n"));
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
    assert!(!command(&mut room, 1, "SYNC", now).lines().any(|line| line.starts_with("SUN 1 ")));
    for (seat, id) in [(2, 11), (3, 12)] {
        assert!(command(&mut room, seat, "SYNC", now).contains(&format!("SUN 1 {id} 15\n")));
        assert_eq!(command(&mut room, seat, &format!("M 1 ACKS 1 {id}"), now), "OK\n");
    }
    assert_eq!(command(&mut room, 2, "LEAVE", now), "LEFT\n");
    assert_eq!(command(&mut room, 3, "LEAVE", now), "LEFT\n");
    assert_eq!(command(&mut room, 1, "M 1 COLONYSUN 10", now), "GIFTED 10\n");
    assert!(!command(&mut room, 1, "SYNC", now).lines().any(|line| line.starts_with("SUN 1 ")));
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
fn extension_seed_does_not_reuse_special_or_empty_slots() {
    use super::v4;
    assert!(v4::validate_loadout_preview("6", "0,53", "53,49").is_some());
    assert!(v4::validate_loadout_preview("6", "0,53,75", "53,49,75,49").is_some());
    let full_pool = (0..=48).chain([53, 75, 76, 77, 78, 79, 80, 81]).map(|id| id.to_string()).collect::<Vec<_>>().join(",");
    assert!(v4::validate_loadout_preview("6", &full_pool, "76,49,77,49").is_some());
    for target in [0, 1, 47, 53, 75, 76, 77, 78, 79, 80, 81] {
        let picked = format!("48,{target},{target},49");
        assert!(v4::validate_loadout_preview("6", &full_pool, &picked).is_some());
        assert!(v4::validate_loadout_preview("6", "48", &format!("48,{target}")).is_none());
    }
    for target in [48, 49, 50, 52, 54, 74, 82, 255] {
        assert!(v4::validate_loadout_preview("6", &full_pool, &format!("48,{target}")).is_none());
    }
    for id in [49, 50, 51, 52, 54, 74, 82, 255] {
        assert!(v4::validate_loadout_preview("6", &id.to_string(), &format!("{id},49")).is_none());
    }
    assert!(v4::validate_loadout_preview("6", "0,53", "53,53").is_none());
    let (mut room, now) = room(&["2", "0", "27015", "-", "-"]);
    join(&mut room, 2, "guest-key", "guest-id", "-", now).unwrap();
    room.member_mut(1).extensions = vec![1, 0, 0, 0];
    room.member_mut(2).extensions = vec![1, 0, 0, 0];
    start(&mut room, now, &[2]);
    assert_eq!(command(&mut room, 1, "M 1 CARDREADY", now), "OK\n");
    assert_eq!(command(&mut room, 2, "M 1 CARDREADY", now), "OK\n");
    assert_eq!(command(&mut room, 1, "M 1 GIFTCARD 1 2 53 -1 175", now), "GIFTED 1\n");
    assert!(command(&mut room, 2, "SYNC", now).contains("CARD 1 1 53 -1\n"));
}

#[test]
fn imitater_preview_checks_each_shared_fingerprint_and_ownership() {
    let (mut room, now) = room(&["2", "0", "27015", "-", "-"]);
    room.member_mut(1).extensions = vec![1, 2, 3, 4];
    room.handshake_v4(2, false, "host-secret", &["JOIN", ROOM_HANDSHAKE_VERSION,
        "room-id", "guest-key", "guest-id", "1", "4775657374", "-", "0", "ext=1,9,3"], now).unwrap();
    for (actor, cmd) in [(2, "READY 1"), (1, "START"), (1, "LOAD 1"), (2, "LOAD 1")] {
        assert_eq!(command(&mut room, actor, cmd, now), "OK\n");
    }
    for target in [0, 40, 47, 48, 49, 52, 53, 75, 76, 77, 78, 79, 80, 81] {
        let preview = format!("LOADOUT_PREVIEW 1 6 48,{target} 48,{target}");
        let expected = if matches!(target, 0 | 40 | 47 | 53 | 76) { "OK\n" } else { "ERR INVALID\n" };
        assert_eq!(command(&mut room, 1, &preview, now), expected, "{target}");
    }
    assert_eq!(command(&mut room, 1, "LOADOUT_PREVIEW 1 6 48 48,76", now), "ERR INVALID\n");
}

#[test]
fn imitater_gifts_require_shared_target_and_preserve_both_star_levels() {
    for target in [53, 75, 76, 77, 78, 79, 80, 81] {
        for compatible in [false, true] {
            let (mut room, now) = room(&["2", "0", "27015", "-", "-"]);
            room.member_mut(1).extensions = vec![1, 2, 3, 4, 5, 6, 0, 0, 9, 10];
            let ext = if compatible { "ext=1,2,3,4,5,6,0,0,9,10" } else { "ext=9,8" };
            room.handshake_v4(2, false, "host-secret", &["JOIN", ROOM_HANDSHAKE_VERSION,
                "room-id", "guest-key", "guest-id", "1", "4775657374", "-", "0", ext], now).unwrap();
            start(&mut room, now, &[2]);
            for actor in [1, 2] {
                assert_eq!(command(&mut room, actor, "M 1 CARDREADY HEX", now), "OK\n");
            }
            for (id, gift) in [
                (1, format!("M 1 GIFTCARD 1 2 48 {target} 150 3 2")),
                (2, format!("M 1 GIFTCARDHEX 2 2 48 {target} 150 3 2 33 25 20")),
            ] {
                let result = if compatible { "GIFTED" } else { "REJECT" };
                assert_eq!(command(&mut room, 1, &gift, now), format!("{result} {id}\n"));
            }
            let reply = command(&mut room, 2, "SYNC", now);
            assert_eq!(reply.contains(&format!("CARD 1 1 48 {target} 3 2\n")), compatible);
            assert_eq!(reply.contains(&format!("CARDHEX 1 2 48 {target} 3 2 33 25\n")), compatible);
        }
    }
}

#[test]
fn primal_sunflower_requires_matching_packs() {
    let (mut room, now) = room(&["2", "0", "27015", "-", "-"]);
    room.member_mut(1).extensions = vec![0, 0, 42, 54];
    room.handshake_v4(2, false, "host-secret", &["JOIN", ROOM_HANDSHAKE_VERSION,
        "room-id", "guest-key", "guest-id", "1", "4775657374", "-", "0", "ext=0,0,42"], now).unwrap();
    start(&mut room, now, &[2]);
    assert!(command(&mut room, 2, "SYNC", now).contains("EXTENSIONS 0 0 42\n"));
    for actor in [1, 2] {
        assert_eq!(command(&mut room, actor, "M 1 CARDREADY", now), "OK\n");
    }
    assert_eq!(command(&mut room, 1, "M 1 GIFTCARD 1 2 76 -1 75", now), "GIFTED 1\n");
    assert!(command(&mut room, 2, "SYNC", now).contains("CARD 1 1 76 -1\n"));
}

#[test]
fn primal_pea_requires_matching_packs() {
    let (mut room, now) = room(&["2", "0", "27015", "-", "-"]);
    room.member_mut(1).extensions = vec![0, 0, 0, 54];
    room.handshake_v4(2, false, "host-secret", &["JOIN", ROOM_HANDSHAKE_VERSION,
        "room-id", "guest-key", "guest-id", "1", "4775657374", "-", "0", "ext=0,0,0,54"], now).unwrap();
    start(&mut room, now, &[2]);
    assert!(command(&mut room, 2, "SYNC", now).contains("EXTENSIONS 0 0 0 54\n"));
    for actor in [1, 2] {
        assert_eq!(command(&mut room, actor, "M 1 CARDREADY", now), "OK\n");
    }
    assert_eq!(command(&mut room, 1, "M 1 GIFTCARD 1 2 77 -1 175", now), "GIFTED 1\n");
    assert!(command(&mut room, 2, "SYNC", now).contains("CARD 1 1 77 -1\n"));
    assert_eq!(room.handshake_v4(3, false, "host-secret", &["WATCH", ROOM_HANDSHAKE_VERSION,
        "room-id", "watch-key", "watch-id", "0", "566965776572", "-", "0", "ext=0,0,0"], now), Err("EXTENSIONS"));
}

#[test]
fn bonkchoy_requires_matching_packs() {
    let (mut room, now) = room(&["2", "0", "27015", "-", "-"]);
    room.member_mut(1).extensions = vec![0, 0, 0, 0, 54];
    room.handshake_v4(2, false, "host-secret", &["JOIN", ROOM_HANDSHAKE_VERSION,
        "room-id", "guest-key", "guest-id", "1", "4775657374", "-", "0", "ext=0,0,0,0,54"], now).unwrap();
    start(&mut room, now, &[2]);
    assert!(command(&mut room, 2, "SYNC", now).contains("EXTENSIONS 0 0 0 0 54\n"));
    for actor in [1, 2] {
        assert_eq!(command(&mut room, actor, "M 1 CARDREADY", now), "OK\n");
    }
    assert_eq!(command(&mut room, 1, "M 1 GIFTCARD 1 2 78 -1 150", now), "GIFTED 1\n");
    assert!(command(&mut room, 2, "SYNC", now).contains("CARD 1 1 78 -1\n"));
    assert_eq!(room.handshake_v4(3, false, "host-secret", &["WATCH", ROOM_HANDSHAKE_VERSION,
        "room-id", "watch-key", "watch-id", "0", "566965776572", "-", "0", "ext=0,0,0"], now), Err("EXTENSIONS"));
}

#[test]
fn lightning_reed_requires_matching_packs() {
    let (mut room, now) = room(&["2", "0", "27015", "-", "-"]);
    room.member_mut(1).extensions = vec![0, 0, 0, 0, 0, 54];
    room.handshake_v4(2, false, "host-secret", &["JOIN", ROOM_HANDSHAKE_VERSION,
        "room-id", "guest-key", "guest-id", "1", "4775657374", "-", "0", "ext=0,0,0,0,0,54"], now).unwrap();
    start(&mut room, now, &[2]);
    assert!(command(&mut room, 2, "SYNC", now).contains("EXTENSIONS 0 0 0 0 0 54\n"));
    for actor in [1, 2] {
        assert_eq!(command(&mut room, actor, "M 1 CARDREADY", now), "OK\n");
    }
    assert_eq!(command(&mut room, 1, "M 1 GIFTCARD 1 2 79 -1 125", now), "GIFTED 1\n");
    assert!(command(&mut room, 2, "SYNC", now).contains("CARD 1 1 79 -1\n"));
    assert_eq!(room.handshake_v4(3, false, "host-secret", &["WATCH", ROOM_HANDSHAKE_VERSION,
        "room-id", "watch-key", "watch-id", "0", "566965776572", "-", "0", "ext=0,0,0"], now), Err("EXTENSIONS"));
}

#[test]
fn snapdragon_requires_matching_packs() {
    let (mut room, now) = room(&["2", "0", "27015", "-", "-"]);
    room.member_mut(1).extensions = vec![0, 0, 0, 0, 0, 0, 0, 0, 54];
    room.handshake_v4(2, false, "host-secret", &["JOIN", ROOM_HANDSHAKE_VERSION,
        "room-id", "guest-key", "guest-id", "1", "4775657374", "-", "0", "ext=0,0,0,0,0,0,0,0,54"], now).unwrap();
    start(&mut room, now, &[2]);
    assert!(command(&mut room, 2, "SYNC", now).contains("EXTENSIONS 0 0 0 0 0 0 0 0 54\n"));
    for actor in [1, 2] {
        assert_eq!(command(&mut room, actor, "M 1 CARDREADY", now), "OK\n");
    }
    assert_eq!(command(&mut room, 1, "M 1 GIFTCARD 1 2 80 -1 150", now), "GIFTED 1\n");
    assert!(command(&mut room, 2, "SYNC", now).contains("CARD 1 1 80 -1\n"));
    assert_eq!(room.handshake_v4(3, false, "host-secret", &["WATCH", ROOM_HANDSHAKE_VERSION,
        "room-id", "watch-key", "watch-id", "0", "566965776572", "-", "0", "ext=0,0,0"], now), Err("EXTENSIONS"));
}

#[test]
fn lan_fingerprints_and_version_gate() {
    use super::MAX_EXTENSIONS;
    for n in [0, 1, 2, 4, 6, MAX_EXTENSIONS] {
        let (mut room, now) = room(&["2", "0", "27015", "-", "-"]);
        let values: Vec<_> = (0..n).map(|i| u64::MAX - i as u64).collect();
        let fields = values.iter().map(u64::to_string).collect::<Vec<_>>();
        let ext = format!("ext={}", fields.join(","));
        room.member_mut(1).extensions = values.clone();
        room.handshake_v4(2, false, "host-secret", &["JOIN", ROOM_HANDSHAKE_VERSION,
            "room-id", "guest-key", "guest-id", "1", "4775657374", "-", "0", &ext], now).unwrap();
        assert_eq!(room.shared_extensions(), values);
        start(&mut room, now, &[2]);
        let expected = format!("EXTENSIONS {}", fields.join(" "));
        assert!(command(&mut room, 2, "SYNC", now).lines().any(|s| s == expected.trim_end()));
        if n > 0 {
            let short = format!("ext={}", fields[..n - 1].join(","));
            let dropped_visual_map = crate::stage::is_map_theme_slot(n - 1);
            let watch_res = room.handshake_v4(3, false, "host-secret", &["WATCH", ROOM_HANDSHAKE_VERSION,
                "room-id", "watch-key", "watch-id", "0", "41", "-", "0", &short], now);
            if dropped_visual_map {
                assert!(watch_res.is_ok(), "dropping visual-only map slot {} must not reject WATCH", n - 1);
            } else {
                assert_eq!(watch_res, Err("EXTENSIONS"));
            }
        }
        room.disconnect(2, now);
        if n > 0 {
            assert_eq!(room.handshake_v4(4, false, "host-secret", &["RESUME", ROOM_HANDSHAKE_VERSION,
                "room-id", "guest-key"], now), Err("EXTENSIONS"));
        }
        room.handshake_v4(5, false, "host-secret", &["RESUME", ROOM_HANDSHAKE_VERSION,
            "room-id", "guest-key", &ext], now).unwrap();
    }
    let (mut room, now) = room(&["2", "0", "27015", "-", "-"]);
    let current = ROOM_HANDSHAKE_VERSION.parse::<u32>().unwrap();
    for mode in ["HOST", "JOIN", "WATCH", "RESUME"] {
        for version in [current - 1, current + 1] {
            assert_eq!(room.handshake_v4(2, false, "host-secret",
                &[mode, &version.to_string(), "room-id", "ext=bad"], now), Err("VERSION"));
        }
    }
    let too_many = format!("ext={}", vec!["1"; MAX_EXTENSIONS + 1].join(","));
    for field in [&too_many[..], "ext=1,,2", "ext=-1", "ext=18446744073709551616"] {
        assert_eq!(super::split_extensions(&[field]), Err("INVALID"));
    }
}

#[test]
fn extensions_are_frozen_per_run_and_checked_on_admission() {
    let (mut room, now) = room(&["2", "0", "27015", "-", "-"]);
    room.member_mut(1).extensions = vec![123, 456, 789, 42];
    room.handshake_v4(2, false, "host-secret", &["JOIN", ROOM_HANDSHAKE_VERSION,
        "room-id", "guest-key", "guest-id", "1", "4775657374", "-", "0", "ext=123,789"], now).unwrap();
    assert_eq!(room.shared_extensions(), [123, 0]);
    start(&mut room, now, &[2]);
    assert!(command(&mut room, 2, "SYNC", now).contains("EXTENSIONS 123 0\n"));
    assert_eq!(command(&mut room, 1, "M 1 CARDREADY", now), "OK\n");
    assert_eq!(command(&mut room, 2, "M 1 CARDREADY", now), "OK\n");
    assert_eq!(command(&mut room, 1, "M 1 GIFTCARD 1 2 75 -1 0", now), "REJECT 1\n");
    assert_eq!(room.handshake_v4(3, false, "host-secret", &["WATCH", ROOM_HANDSHAKE_VERSION,
        "room-id", "watch-key", "watch-id", "0", "566965776572", "-", "0", "ext=0,456"], now), Err("EXTENSIONS"));
    room.disconnect(2, now);
    assert_eq!(room.handshake_v4(4, false, "host-secret", &["RESUME", ROOM_HANDSHAKE_VERSION,
        "room-id", "guest-key", "ext=0,0"], now), Err("EXTENSIONS"));
    room.handshake_v4(5, false, "host-secret", &["RESUME", ROOM_HANDSHAKE_VERSION,
        "room-id", "guest-key", "ext=123,456"], now).unwrap();
    assert!(command(&mut room, 5, "SYNC", now).contains("EXTENSIONS 123 0\n"));
}

#[test]
fn missing_explorer_is_allowed_only_for_observers() {
    let (mut room, now) = room(&["2", "0", "27015", "-", "-"]);
    join(&mut room, 2, "guest-key", "guest-id", "-", now).unwrap();
    for seat in 1..=2 {
        room.member_mut(seat).extensions = vec![0, 0, 0, 0, 0, 0, 123];
    }
    start(&mut room, now, &[2]);
    watch_room(&mut room, 3, "watch-key", "watch-id", "-", now).unwrap();
    assert!(command(&mut room, 3, "SYNC", now).contains("EXTENSIONS 0 0 0 0 0 0 123\n"));
    room.disconnect(2, now);
    assert_eq!(room.handshake_v4(4, false, "host-secret", &["RESUME", ROOM_HANDSHAKE_VERSION,
        "room-id", "guest-key", "ext="], now), Err("EXTENSIONS"));
}

#[test]
fn missing_partner_pack_excludes_extensions_from_coop() {
    let (mut room, now) = room(&["2", "0", "27015", "-", "-"]);
    room.member_mut(1).extensions = vec![123, 456, 789, 42, 1, 2, 3];
    join(&mut room, 2, "partner-key", "partner-id", "-", now).unwrap();
    assert!(room.shared_extensions().is_empty());
    for actor in [1, 2] {
        assert_eq!(command(&mut room, actor, "COOP_CAP 1 2", now), "COOP_CAPABLE 1 2\n");
    }
    assert_eq!(command(&mut room, 1, "COOP_INVITE 2 2", now), "OK\n");
    assert_eq!(command(&mut room, 2, "COOP_REPLY 1 1", now), "OK\n");
    assert!(room.shared_extensions().is_empty());
    assert_eq!(command(&mut room, 1, "START", now), "OK\n");
    assert_eq!(command(&mut room, 1, "LOAD 1", now), "OK\n");
    assert!(command(&mut room, 2, "SYNC", now).contains("EXTENSIONS\n"));
    assert_eq!(command(&mut room, 1, "LOADOUT_PREVIEW 1 6 0,53 53,49", now), "ERR INVALID\n");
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
fn room_service_replays_hex_card_and_refunds_net_cost() {
    let (mut room, now) = room(&["3", "0", "27015", "-", "-"]);
    join(&mut room, 2, "guest-key", "guest-id", "-", now).unwrap();
    join(&mut room, 3, "other-key", "other-id", "-", now).unwrap();
    start(&mut room, now, &[2, 3]);
    assert_eq!(command(&mut room, 1, "M 1 CARDREADY HEX", now), "OK\n");
    assert_eq!(command(&mut room, 2, "M 1 CARDREADY", now), "OK\n");
    let gift = "M 1 GIFTCARDHEX 1 2 48 1 150 3 2 33 25 20";
    assert_eq!(command(&mut room, 1, gift, now), "REJECT 1\n");
    assert_eq!(command(&mut room, 2, "M 1 CARDREADY HEX", now), "OK\n");
    for _ in 0..2 {
        assert_eq!(command(&mut room, 1, gift, now), "GIFTED 1\n");
    }
    assert_eq!(
        command(&mut room, 2, "SYNC", now)
            .matches("CARDHEX 1 1 48 1 3 2 33 25\n")
            .count(),
        1
    );
    assert_eq!(command(&mut room, 2, "M 1 ACKS 1 1", now), "OK\n");
    assert_eq!(
        command(&mut room, 1, "M 1 GIFTCARDHEX 2 2 0 -1 150 3 - 33 25 20", now),
        "GIFTED 2\n"
    );
    assert_eq!(command(&mut room, 2, "LEAVE", now), "LEFT\n");
    assert!(command(&mut room, 1, "SYNC", now).contains("REFUND 2 130\n"));
}

#[test]
fn room_service_guest_heartbeat_timeout_pauses_then_aborts_the_battle() {
    let (mut room, now) = room(&["2", "0", "27015", "-", "-"]);
    join(&mut room, 2, "guest-key", "guest-id", "-", now).unwrap();
    start(&mut room, now, &[2]);
    assert_eq!(
        command(&mut room, 1, "PING", now + Duration::from_secs(9)),
        "PONG\n"
    );
    assert!(
        command(&mut room, 1, "SYNC", now + Duration::from_secs(9)).contains("STATE 1 0 R 0 11\n")
    );
    assert!(
        command(&mut room, 1, "SYNC", now + Duration::from_secs(10)).contains("STATE 0 1 R 0 10\n")
    );
    for second in (15..310).step_by(5) {
        assert_eq!(
            command(&mut room, 1, "PING", now + Duration::from_secs(second)),
            "PONG\n"
        );
    }
    // At 40s (10s heartbeat + 30s trigger), vote-kick is offered instead of immediate abort.
    let at_40 = {
        let (mut r2, t0) = self::room(&["2", "0", "27015", "-", "-"]);
        join(&mut r2, 2, "guest-key", "guest-id", "-", t0).unwrap();
        start(&mut r2, t0, &[2]);
        for s in [5, 10, 15, 20, 25, 30, 35, 39] {
            assert_eq!(command(&mut r2, 1, "PING", t0 + Duration::from_secs(s)), "PONG\n");
        }
        command(&mut r2, 1, "SYNC", t0 + Duration::from_secs(40))
    };
    assert!(at_40.contains("ROOM P 1 2 0 27015 "), "{at_40}");
    assert!(at_40.contains("KICK_VOTE 1 2 "), "{at_40}");

    // At 310s (10s heartbeat + 300s single-seat hard cap), match aborts cleanly.
    assert!(
        command(&mut room, 1, "SYNC", now + Duration::from_secs(310))
            .contains("ROOM F 1 2 0 27015 0 1 1 0 0 - room-id - A 0 1 0 0 RESULTS ANIM\n")
    );
    assert_eq!(
        room.handshake_v4(
            3,
            false,
            "host-secret",
            &["RESUME", ROOM_HANDSHAKE_VERSION, "room-id", "guest-key"],
            now + Duration::from_secs(310)
        ),
        Err("SESSION")
    );
    assert_eq!(
        command(&mut room, 1, "M 2 CLEAR 0", now + Duration::from_secs(310)),
        "ERR MATCH\n"
    );
    assert!(
        command(&mut room, 1, "SYNC", now + Duration::from_secs(315))
            .contains("ROOM W 0 2 0 27015 0 1 1 0 0 - room-id - R\n")
    );
    assert_eq!(
        join(
            &mut room,
            3,
            "new-key",
            "new-guest",
            "-",
            now + Duration::from_secs(311)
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
    assert!(command(&mut room, 1, "SYNC", now).contains("MEMBER 4 2 0 0 1 4775657374 "));
    for second in [8, 16, 24] {
        assert_eq!(
            command(&mut room, 1, "PING", now + Duration::from_secs(second)),
            "PONG\n"
        );
    }
    assert_eq!(
        command(&mut room, 1, "CONFIG 3 0 27015 - -", now + Duration::from_secs(29)),
        "ERR CAPACITY\n"
    );
    let expired = now + Duration::from_secs(30);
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

#[test]
fn room_service_rejects_previous_handshake_version_and_accepts_current_version() {
    let (mut room, now) = room(&["2", "0", "27015", "-", "-"]);
    let previous_version = (ROOM_HANDSHAKE_VERSION.parse::<u32>().unwrap() - 1).to_string();
    assert_eq!(
        room.handshake_v4(
            2,
            false,
            "host-secret",
            &["JOIN", &previous_version, "room-id", "guest-key", "guest-id", "1", "4775657374", "-"],
            now
        ),
        Err("VERSION")
    );
    assert!(join(&mut room, 2, "guest-key", "guest-id", "-", now).is_ok());
}

#[test]
fn room_service_charmed_bidirectional_relay_armor_roundtrip_and_skip_offline() {
    let (mut room, now) = room(&["3", "0", "27015", "-", "-"]);
    join(&mut room, 2, "guest-key-2", "guest-id-2", "-", now).unwrap();
    join(&mut room, 3, "guest-key-3", "guest-id-3", "-", now).unwrap();
    start(&mut room, now, &[2, 3]);

    // Multi-armor charmed unit (dual helm + shield + residual hp + enraged=0) relayed UPSTREAM from seat 3 to seat 2.
    let upstream = "M 1 BREACH 1 0 1 180 1250 25 0 0 1200 1 ELEMENT 0 0 0 0 0 0 0 -1 -1 0 0 0 0 0 SLOTS 4 4700 8 3 8200 240 ARMOR 2 1 200 1 0 70 CHARM 1 1 3 0 405 50 25 1375 463 1375 0";
    let invalid_slots = upstream.replace("3 8200 240", "4 8200 240");
    assert_eq!(command(&mut room, 3, &invalid_slots, now), "REJECT 1\n");
    assert_eq!(command(&mut room, 3, upstream, now), "BREACHED 1\n");
    let seat2_sync = command(&mut room, 2, "SYNC", now);
    assert!(seat2_sync.contains(
        "ZOMBIE 3 1 0 1 180 1250 25 0 0 1200 1 ELEMENT 0 0 0 0 0 0 0 -1 -1 0 0 0 0 0 SLOTS 4 4700 8 3 8200 240 ARMOR 2 1 200 1 0 70 CHARM 1 1 3 0 405 50 25 1375 463 1375 0\n"
    ));
    assert_eq!(command(&mut room, 2, "M 1 ACKZ 3 1", now), "OK\n");

    // Seat 1 upstream exit terminates cleanly without defeat.
    let seat1_upstream = "M 1 BREACH 1 0 1 180 0 0 0 0 0 0 ELEMENT 0 0 0 0 0 0 0 -1 -1 0 0 0 0 0 ARMOR 0 0 0 0 0 0 CHARM 1 1 3 0 300 0 0";
    assert_eq!(command(&mut room, 1, seat1_upstream, now), "BREACHED 1\n");
    assert!(command(&mut room, 1, "SYNC", now).contains("STATE 1 0 R "));

    // Charmed left-walking ZOMBIE_DIGGER (kind=17, special_phase=1) relayed DOWNSTREAM from seat 1 to seat 2,
    // and then at anchor seat 3 exits safely without triggering defeat.
    let digger_down = "M 1 BREACH 2 17 2 220 80 0 0 0 0 1 ELEMENT 0 0 0 0 0 0 0 -1 -1 0 0 0 0 0 ARMOR 4 0 0 0 0 0 CHARM 1 0 1 1 300 0 0";
    assert_eq!(command(&mut room, 1, digger_down, now), "BREACHED 2\n");
    assert!(command(&mut room, 2, "SYNC", now).contains("ZOMBIE 1 2 17 2 220 80 0 0 0 0 1 ELEMENT 0 0 0 0 0 0 0 -1 -1 0 0 0 0 0 ARMOR 4 0 0 0 0 CHARM 1 0 1 1 300 0 0\n"));
    assert_eq!(command(&mut room, 2, "M 1 ACKZ 1 2", now), "OK\n");

    let anchor_digger_exit = "M 1 BREACH 2 17 2 220 80 0 0 0 0 1 ELEMENT 0 0 0 0 0 0 0 -1 -1 0 0 0 0 0 ARMOR 4 0 0 0 0 0 CHARM 1 0 1 1 300 0 0";
    assert_eq!(command(&mut room, 3, anchor_digger_exit, now), "BREACHED 2\n");
    assert!(command(&mut room, 3, "SYNC", now).contains("STATE 1 0 R "));

    // Seat 2 leaves: seat 3 UPSTREAM skips inactive seat 2 and delivers directly to seat 1.
    assert_eq!(command(&mut room, 2, "LEAVE", now), "LEFT\n");
    let skip_upstream = "M 1 BREACH 3 5 0 200 0 0 0 0 0 0 ELEMENT 0 0 0 0 0 0 0 -1 -1 0 0 0 0 0 ARMOR 0 0 0 0 1 0 CHARM 1 1 3 0 300 0 0";
    assert_eq!(command(&mut room, 3, skip_upstream, now), "BREACHED 3\n");
    let host_sync = command(&mut room, 1, "SYNC", now);
    assert!(
        host_sync.lines().any(|line| line == "ZOMBIE 3 3 5 0 200 0 0 0 0 0 0 ELEMENT 0 0 0 0 0 0 0 -1 -1 0 0 0 0 0 ARMOR 0 0 0 0 1 CHARM 1 1 3 0 300 0 0"),
        "seat 1 did not receive the upstream charmed zombie: {host_sync}"
    );
}

#[test]
fn room_service_charmed_native_head_and_reinforced_imp_keep_their_armor() {
    let (mut room, now) = room(&["2", "0", "27015", "-", "-"]);
    join(&mut room, 2, "guest-key", "guest-id", "-", now).unwrap();
    start(&mut room, now, &[2]);

    for (sequence, kind, helm, hp, maximum) in [(1, 31, 9, 1900, 2200), (2, 24, 2, 1100, 1100)] {
        let tail = format!("{kind} 1 180 {hp} 0 0 0 0 0 ELEMENT 0 0 0 0 0 0 0 -1 -1 0 0 0 0 0 ARMOR {helm} 0 0 0 0 0 CHARM 1 1 2 0 405 50 25 {maximum} 0 0 0");
        let report = format!("M 1 BREACH {sequence} {tail}");
        assert_eq!(command(&mut room, 2, &report, now), format!("BREACHED {sequence}\n"));
        let delivery = tail.replace(" 0 0 0 0 0 CHARM", " 0 0 0 0 CHARM");
        assert!(command(&mut room, 1, "SYNC", now).contains(&format!("ZOMBIE 2 {sequence} {delivery}\n")));
        assert_eq!(command(&mut room, 1, &format!("M 1 ACKZ 2 {sequence}"), now), "OK\n");
    }
}

#[test]
fn room_service_charmed_yeti_relays_upstream() {
    let (mut room, now) = room(&["2", "0", "27015", "-", "-"]);
    join(&mut room, 2, "guest-key", "guest-id", "-", now).unwrap();
    start(&mut room, now, &[2]);
    let zombie = "19 1 1350 0 0 0 0 0 0 ELEMENT 0 0 0 0 0 0 0 -1 -1 0 0 0 0 0";
    assert_eq!(command(&mut room, 2, &format!("M 1 BREACH 1 {zombie}"), now), "REJECT 1\n");
    let charm = "CHARM 1 1 2 0 2025 50 25";
    assert_eq!(command(&mut room, 2, &format!("M 1 BREACH 1 {zombie} {charm}"), now), "BREACHED 1\n");
    assert!(command(&mut room, 1, "SYNC", now).contains(&format!("ZOMBIE 2 1 {zombie} {charm}\n")));
}

#[test]
fn room_service_derived_pyro_uses_the_charmed_or_poison_origin() {
    let (mut room, now) = room(&["2", "0", "27015", "-", "-"]);
    room.stage_mutator_registry.clear();
    join(&mut room, 2, "guest-key", "guest-id", "-", now).unwrap();
    start(&mut room, now, &[2]);
    room.settings.game_mode = crate::stage::GameMode::Score;
    room.run.as_mut().unwrap().stages.truncate(1);

    let charm = "M 1 BREACH 1 28 1 500 0 0 0 0 0 0 ELEMENT 0 0 0 0 0 0 0 -1 -1 0 0 0 0 0 CHARM 1 1 2 0 500 0 0";
    assert_eq!(command(&mut room, 2, charm, now), "BREACHED 1\n");
    let poison = "M 1 BREACH 1 0 1 190 0 0 0 0 0 0 ELEMENT 3 1 10000 100 0 0 100000 8 1 1000 0 0 0 0";
    assert_eq!(command(&mut room, 1, poison, now), "BREACHED 1\n");
    assert_eq!(command(&mut room, 1, "M 1 PYRODAMAGE 1 2 1 12 2 61 8 1001", now), "RETRY\n");
    assert_eq!(command(&mut room, 1, "M 1 PYRODAMAGE 1 2 1 8 2 15 8 1001", now), "RETRY\n");
    for amount in [12, 12, 8, 19] {
        let damage = format!("M 1 PYRODAMAGE 1 2 1 12 2 {amount} 8 1001");
        assert_eq!(command(&mut room, 1, &damage, now), "OK\n");
    }
    assert_eq!(command(&mut room, 1, "M 1 PYRODAMAGE 1 2 1 12 2 20 8 1002", now), "RETRY\n");
    assert_eq!(command(&mut room, 2, "M 1 PYRODAMAGE 1 1 1 8 1 11 9 1002", now), "OK\n");
    assert_eq!(command(&mut room, 2, "M 1 PYROKILL 10 1 1 8 1 1 1 9 1002 0 0", now), "PYROKILLED 10\n");
    assert_eq!(command(&mut room, 2, "M 1 PYROKILL 11 1 1 8 1 1 1 9 1002 0 0", now), "PYROKILLED 11\n");
    let owner = command(&mut room, 1, "SYNC RESULTS", now);
    assert!(owner.contains(" 0 1 10 "));
    assert_eq!(owner.matches("POISON_CREDIT 1 1 1 1002 8").count(), 1);

    assert_eq!(command(&mut room, 1, "M 1 ACKZ 2 1", now), "OK\n");
    assert_eq!(command(&mut room, 2, "M 1 ACKZ 1 1", now), "OK\n");
    assert_eq!(command(&mut room, 1, "M 1 CLEAR 1 1 0", now), "OK\n");
    assert_eq!(command(&mut room, 2, "M 1 CLEAR 1 1 0", now), "OK\n");
    let report = command(&mut room, 1, "SYNC RESULTS", now);
    assert!(report.contains("RESULTROW 1 486f7374 11 0 0\n"));
    assert!(report.contains("RESULTROW 2 4775657374 19 0 0\n"));
}

#[test]
fn room_service_pyro_damage_counts_without_a_kill_and_replays_independently_of_burn() {
    let (mut room, now) = room(&["2", "0", "27015", "-", "-"]);
    room.stage_mutator_registry.clear();
    join(&mut room, 2, "guest-key", "guest-id", "-", now).unwrap();
    start(&mut room, now, &[2]);
    room.settings.game_mode = crate::stage::GameMode::Score;
    room.run.as_mut().unwrap().stages.truncate(1);
    let breach = "M 1 BREACH 1 0 1 90 0 0 0 0 0 0 ELEMENT 2 1 10000 100 0 0 100000 8 1 1000 0 0 0 0 REACTIONS 0 300 120 0 0 0 0 140 200 40 8 1";
    assert_eq!(command(&mut room, 1, breach, now), "BREACHED 1\n");
    assert!(command(&mut room, 2, "SYNC RESULTS", now).contains("ZOMBIE 1 1 "));
    assert_eq!(command(&mut room, 2, "M 1 ACKZ 1 1", now), "OK\n");
    assert_eq!(command(&mut room, 2, "M 1 BURNDAMAGE 1 1 1 8 1 6", now), "OK\n");
    assert_eq!(command(&mut room, 2, "M 1 PYRODAMAGE 1 1 1 9 1 12", now), "RETRY\n");
    assert_eq!(command(&mut room, 2, "M 1 PYRODAMAGE 1 1 1 8 1 41", now), "RETRY\n");
    for total in [12, 12, 8, 18] {
        assert_eq!(command(&mut room, 2, &format!("M 1 PYRODAMAGE 1 1 1 8 1 {total}"), now), "OK\n");
    }
    assert_eq!(command(&mut room, 1, "M 1 CLEAR 1 1 0", now), "OK\n");
    assert_eq!(command(&mut room, 2, "M 1 CLEAR 1 1 0", now), "OK\n");
    let report = command(&mut room, 1, "SYNC RESULTS", now);
    assert!(report.contains("RESULTROW 1 486f7374 24 0 0\n"));
    assert!(report.contains("RESULTROW 2 4775657374 0 0 0\n"));
}

#[test]
fn room_service_pyro_kill_uses_carried_reaction_and_deduplicates_credit() {
    let (mut room, now) = room(&["2", "0", "27015", "-", "-"]);
    join(&mut room, 2, "guest-key", "guest-id", "-", now).unwrap();
    start(&mut room, now, &[2]);
    let reactions = "REACTIONS 0 300 120 0 0 0 0 140 200 40 8 1";
    let breach = format!("M 1 BREACH 1 0 1 20 0 0 0 0 0 0 ELEMENT 0 0 0 0 0 0 0 -1 -1 0 0 0 0 0 {reactions}");
    assert_eq!(command(&mut room, 1, &breach, now), "BREACHED 1\n");
    assert!(command(&mut room, 2, "SYNC", now).contains(reactions));
    assert_eq!(command(&mut room, 2, "M 1 PYROKILL 2 1 1 9 1 1 1", now), "REJECT 2\n");
    for request in [3, 4] {
        assert_eq!(command(&mut room, 2, &format!("M 1 PYROKILL {request} 1 1 8 1 1 1"), now),
            format!("PYROKILLED {request}\n"));
    }
    let owner = command(&mut room, 1, "SYNC", now);
    assert!(owner.contains(" 0 1 10 "));
    assert_eq!(owner.matches("BURN_CREDIT 1 1 1 8").count(), 1);
}

#[test]
fn room_service_charm_kill_xp_routes_credits_filters_stage_and_drops_offline() {
    let (mut room, now) = room(&["3", "0", "27015", "-", "-"]);
    join(&mut room, 2, "guest-key-2", "guest-id-2", "-", now).unwrap();
    join(&mut room, 3, "guest-key-3", "guest-id-3", "-", now).unwrap();
    start(&mut room, now, &[2, 3]);

    for (seq, kind) in [(40, 34), (41, 35)] {
        let line = format!("M 1 CHARMKILLXP {seq} 1 1 {kind} 0");
        assert_eq!(command(&mut room, 2, &line, now), format!("REJECT {seq}\n"));
    }
    assert_eq!(command(&mut room, 2, "M 1 CHARMKILLXP 42 1 1 bad 0", now), "REJECT 42\n");
    // Wrong stage index is rejected and does not credit XP.
    assert_eq!(
        command(&mut room, 2, "M 1 CHARMKILLXP 1 1 2 4 0", now),
        "REJECT 1\n"
    );
    assert!(command(&mut room, 1, "SYNC", now).contains(" 0 1 0 "));

    // Valid stage_index=1 credits seat 1 (40 XP) and delivers CHARMKILLXP notification; replay is idempotent.
    assert_eq!(
        command(&mut room, 2, "M 1 CHARMKILLXP 2 1 1 4 0", now),
        "CHARMKILLXPED 2\n"
    );
    assert_eq!(
        command(&mut room, 2, "M 1 CHARMKILLXP 2 1 1 4 0", now),
        "CHARMKILLXPED 2\n"
    );
    let seat1_sync = command(&mut room, 1, "SYNC", now);
    assert!(seat1_sync.contains("CHARMKILLXP 2 2 1 40\n"));
    assert!(seat1_sync.contains(" 0 1 40 "));
    assert_eq!(command(&mut room, 1, "M 1 ACKCKX 2 2", now), "OK\n");
    assert!(!command(&mut room, 1, "SYNC", now).contains("CHARMKILLXP "));

    room.run.as_mut().unwrap().yeti_event = Some(crate::stage::YetiEvent { wave_index: 1, target_seat: 2 });
    let yeti_kill = "M 1 CHARMKILLXP 4 1 1 19 0";
    assert_eq!(command(&mut room, 2, yeti_kill, now), "CHARMKILLXPED 4\n");
    assert_eq!(command(&mut room, 2, yeti_kill, now), "CHARMKILLXPED 4\n");
    assert!(command(&mut room, 1, "SYNC", now).contains(" 0 1 140 "));

    // Offline target silently drops without crediting XP.
    room.disconnect(3, now);
    assert_eq!(
        command(&mut room, 2, "M 1 CHARMKILLXP 3 3 1 7 0", now),
        "CHARMKILLXPED 3\n"
    );
    let run = room.run.as_ref().unwrap();
    assert!(run.yeti_killed_this_stage);
    let before_victory = run.pending_yeti_hexes;
    room.finish(now, 'V');
    assert_eq!(room.run.as_ref().unwrap().pending_yeti_hexes, before_victory + 1);
}

#[test]
fn reserve_augment_is_unique_per_quality_across_stages_and_rounds() {
    let (mut room, now) = room(&["2", "1", "27015", "-", "-"]);
    join(&mut room, 2, "guest-key", "guest-id", "-", now).unwrap();
    assert_eq!(command(&mut room, 2, "READY 1", now), "OK\n");
    assert_eq!(command(&mut room, 1, "START", now), "OK\n");
    for id in [1, 2] {
        assert_eq!(command(&mut room, id, "LOAD 1", now), "OK\n");
    }
    let host = room.member_mut(1);
    host.earned_augments.push(super::HeldAugment { tier: 1, id: "reserve".into(), from_transmutation: false });
    host.augments[0].tier = 1;
    for tier in [2, 3, 2] {
        host.augments.push(super::AugmentSlot {
            tier,
            source: super::AugmentSource::StageClear,
            draft: super::AugmentDraft {
                slots: std::array::from_fn(|_| super::HexSlotState::clean(tier)),
                ..Default::default()
            },
        });
    }
    assert_eq!(command(&mut room, 1, "AUGMENT 1 1 1 1 0 0 - reserve", now), "ERR INVALID\n");
    assert_eq!(command(&mut room, 1, "AUGMENT 1 1 1 1 0 0 - transmutation", now), "OK\n");
    assert_eq!(command(&mut room, 1, "AUGMENT 1 1 1 2 0 1 transmutation transmutation 2:reserve", now), "OK\n");
    assert_eq!(command(&mut room, 1, "AUGMENT 1 2 2 1 0 0 - reserve", now), "ERR INVALID\n");
    assert_eq!(command(&mut room, 1, "AUGMENT 1 2 2 1 0 0 - damage", now), "OK\n");
    assert_eq!(command(&mut room, 1, "AUGMENT 1 2 2 2 0 1 damage damage", now), "OK\n");
    assert_eq!(command(&mut room, 1, "AUGMENT 1 3 3 1 0 0 - reserve", now), "OK\n");
    assert_eq!(command(&mut room, 1, "AUGMENT 1 3 3 2 0 1 reserve reserve", now), "OK\n");
    assert_eq!(command(&mut room, 1, "AUGMENT 1 4 2 1 0 0 - reserve", now), "ERR INVALID\n");
    assert_eq!(command(&mut room, 1, "AUGMENT 1 4 2 1 0 0 - transmutation", now), "OK\n");
    assert_eq!(command(&mut room, 1, "AUGMENT 1 4 2 2 0 1 transmutation transmutation 3:reserve", now), "ERR INVALID\n");
}

#[test]
fn boss_zomboss_head_down_cap_interrupt_and_finished_guard() {
    use crate::boss_zomboss::{BossAction, BossState};
    use crate::stage::Difficulty;

    let (mut room, now) = room(&["2", "1", "27015", "-", "-"]);
    join(&mut room, 2, "guest-key", "guest-id", "-", now).unwrap();
    start(&mut room, now, &[2]);
    let mut boss = BossState::new(&room.game_config, Difficulty::Fast, 2);
    let cap = ((u64::from(boss.max_hp) * u64::from(boss.config.max_damage_percent_per_bend)) / 100).max(1) as u32;
    boss.action = BossAction::HeadDown;
    boss.action_seq = 5;
    boss.head_down_action_seq = Some(5);
    boss.head_down_damage = 0;

    let mut rng = rand::rng();
    // Seat 1 hits full bend cap and forces Idle.
    assert!(boss.apply_damage(1, 1, cap + 5000, 5, &mut rng));
    assert_eq!(boss.action, BossAction::Idle);
    assert_eq!(boss.hp, boss.max_hp - cap);
    // Duplicate/stale seq is rejected.
    assert!(!boss.apply_damage(1, 1, 100, 5, &mut rng));
    // Seat 2's in-flight damage from action_seq=5 cannot bypass the 20% bend cap.
    assert!(boss.apply_damage(2, 1, 9000, 5, &mut rng));
    assert_eq!(boss.hp, boss.max_hp - cap);

    // Next HeadDown can be interrupted only with matching action_seq.
    boss.action = BossAction::HeadDown;
    boss.action_seq = 6;
    boss.head_down_action_seq = Some(6);
    boss.head_down_damage = 0;
    boss.action_remaining_ms = 9000;
    assert!(boss.apply_damage(2, 2, 1000, 5, &mut rng));
    assert!(boss.apply_damage(2, 3, 1000, 7, &mut rng));
    assert_eq!(boss.head_down_damage, 0);
    boss.action_col = 1;
    assert!(!boss.interrupt_head(1, 6, 100)); // Plain bend
    boss.action_col = 0;
    boss.phase = 2;
    assert!(!boss.interrupt_head(1, 5, 100));
    boss.action_remaining_ms = 3500;
    assert!(!boss.interrupt_head(1, 6, 100));
    boss.action_remaining_ms = 3501;
    assert!(!boss.interrupt_head(1, 6, 60));
    assert!(!boss.interrupt_head(1, 6, 60)); // Replayed cumulative contribution
    assert!(boss.interrupt_head(2, 6, 155));
    // Scheme B: the ball is cancelled but the head stays down for the remaining window.
    assert_eq!(boss.action, BossAction::HeadDown);
    assert_ne!(boss.action_col, 0);
    assert!(boss.action_remaining_ms >= 6000);

    // Room command routing + Finished phase guard.
    let match_id = room.match_id;
    let initial_hp = boss.hp;
    room.run.as_mut().unwrap().boss = Some(boss);
    let sync = command(&mut room, 1, "SYNC", now);
    assert!(sync.contains(&format!("BOSS {match_id} 1 ")));
    assert!(sync.contains(" BOSS_RAW"));
    assert_eq!(command(&mut room, 1, &format!("M {match_id} BOSS_RAW 6 1000"), now), "OK\n");
    assert_eq!(command(&mut room, 1, &format!("M {match_id} BOSS_DMG 3 100 6"), now), "OK\n");
    assert_eq!(room.run.as_ref().unwrap().boss.as_ref().unwrap().hp, initial_hp - 100);

    room.finish(now, 'D');
    assert_eq!(command(&mut room, 1, &format!("M {match_id} BOSS_DMG 4 5000 6"), now), "OK\n");
    assert_eq!(room.run.as_ref().unwrap().boss.as_ref().unwrap().hp, initial_hp - 100);
}

#[test]
fn boss_background_config_survives_delivery() {
    use crate::{boss_zomboss::BossState, game_config::GameConfig, stage::Difficulty};
    let source = GameConfig::parse(include_bytes!("../game_config.example.json")).unwrap();
    let cfg = GameConfig::parse(source.bytes()).unwrap();
    let mut boss = BossState::new(&cfg, Difficulty::Normal, 1);
    assert_eq!(cfg.value(&["boss_zomboss", "backgroundSpawner", "initialDelaySec"]).unwrap(), 20.0);
    assert_eq!(boss.config.bg_interval_ms, [15000, 9500, 6500]);
    assert_eq!(boss.config.surge_interval_ms, [42000, 28000]);
    assert_eq!(cfg.int(&["boss_zomboss", "backgroundSpawner", "phases", "2", "pool", "5", "weight"], 0, 0, 100), 25);
    let mut rng = rand::rng();
    boss.tick(Duration::from_secs(20), 1, &mut rng);
    assert_eq!((boss.bg_wave_seq, boss.bg_cooldown_ms), (1, 15000));
    boss.phase = 2;
    boss.tick(Duration::from_secs(15), 1, &mut rng);
    assert_eq!((boss.bg_wave_seq, boss.bg_cooldown_ms), (2, 9500));
}

#[test]
fn boss_background_warmup_then_phase_interval() {
    use crate::{boss_zomboss::BossState, game_config::GameConfig, stage::Difficulty};
    let mut rng = rand::rng();
    for (fields, delay) in [("", 20000), (r#""initialDelaySec":2.25"#, 2250),
                            (r#""initialDelaySec":-1"#, 0), (r#""initialDelaySec":0"#, 0)] {
        let json = format!(r#"{{"boss_zomboss":{{"backgroundSpawner":{{{fields}}}}}}}"#);
        let source = GameConfig::parse(json.as_bytes()).unwrap();
        let cfg = GameConfig::parse(source.bytes()).unwrap();
        let mut boss = BossState::new(&cfg, Difficulty::Normal, 1);
        assert_eq!(boss.bg_cooldown_ms, delay);
        if delay > 0 {
            boss.tick(Duration::from_millis(delay - 1), 1, &mut rng);
            assert_eq!(boss.bg_wave_seq, 0);
        }
        boss.tick(Duration::from_millis(1), 1, &mut rng);
        assert_eq!(boss.bg_wave_seq, 1);
        boss.tick(Duration::from_secs(15), 1, &mut rng);
        assert_eq!(boss.bg_wave_seq, 2);
    }
}

#[test]
fn boss_zomboss_receipts_and_phase_transition_trigger_surge() {
    use crate::boss_zomboss::BossState;
    use crate::game_config::GameConfig;
    use crate::stage::Difficulty;

    let mut boss = BossState::new(&GameConfig::empty(), Difficulty::Hard, 2);
    let initial_line = boss.sync_line(42, 1);
    let initial_fields: Vec<_> = initial_line.split_whitespace().collect();
    assert_eq!(initial_fields.len(), 23);
    assert_eq!(boss.bg_surge_seq, 0);

    let mut rng = rand::rng();
    boss.tick(Duration::from_secs(24), 2, &mut rng);
    assert_eq!(boss.bg_wave_seq, 1);
    assert_eq!(boss.bg_cooldown_ms, 11000);
    // Separate bends cross the phase threshold without exceeding the shared cap.
    boss.action = crate::boss_zomboss::BossAction::HeadDown;
    boss.action_seq = 1;
    boss.head_down_action_seq = Some(1);
    let dmg = boss.max_hp / 5;
    assert!(boss.apply_damage(1, 1, dmg, 1, &mut rng));
    assert_eq!(boss.phase, 2);
    assert_eq!(boss.bg_surge_seq, 1);
    boss.action_seq = 2;
    boss.head_down_action_seq = Some(2);
    boss.head_down_damage = 0;
    assert!(boss.apply_damage(1, 2, dmg, 2, &mut rng));
    assert_eq!(boss.phase, 2);
    assert_eq!(boss.bg_surge_seq, 1);
    let updated_line = boss.sync_line(42, 1);
    let updated_fields: Vec<_> = updated_line.split_whitespace().collect();
    assert_eq!(updated_fields.len(), 23);
    assert_eq!(&updated_fields[15..17], &["1", "2"]);
    assert_eq!(updated_fields[17].parse::<u32>().unwrap(), dmg);
    assert_eq!(&updated_fields[18..], &["0", "0", "1", "0", "0"]);
    assert_eq!(boss.bg_surge_cooldown_ms, 42000);
    boss.hp = boss.max_hp / 3;
    boss.action_seq = 3;
    boss.head_down_action_seq = Some(3);
    boss.head_down_damage = 0;
    assert!(boss.apply_damage(1, 3, dmg, 3, &mut rng));
    assert_eq!(boss.phase, 3);
    assert_eq!(boss.bg_surge_cooldown_ms, 28000);
    assert_eq!(boss.phase_ends, [1, 1, 1]);
    let legacy = GameConfig::parse(br#"{"boss_zomboss":{"backgroundSpawner":{"surge":{"periodicIntervalSecInP2P3":27}}}}"#).unwrap();
    assert_eq!(BossState::new(&legacy, Difficulty::Normal, 1).config.surge_interval_ms, [27000, 27000]);
}

#[test]
fn boss_lethal_batch_replay_credits_only_the_killing_seat_once() {
    use crate::boss_zomboss::{BossAction, BossState};
    let (mut room, now) = room(&["2", "1", "27015", "-", "-"]);
    join(&mut room, 2, "guest-key", "guest-id", "-", now).unwrap();
    start(&mut room, now, &[2]);
    let mut boss = BossState::new(&room.game_config, crate::stage::Difficulty::Normal, 2);
    boss.hp = 80;
    boss.phase = 3;
    boss.action = BossAction::HeadDown;
    boss.action_seq = 8;
    boss.head_down_action_seq = Some(8);
    room.run.as_mut().unwrap().boss = Some(boss);
    let id = room.match_id;
    let hit = format!("M {id} BOSS_DMG 1 120 8");
    assert_eq!(command(&mut room, 1, &hit, now), "OK\n");
    assert_eq!(command(&mut room, 1, &hit, now), "OK\n");
    assert_eq!(command(&mut room, 2, &hit, now), "OK\n");
    assert_eq!(command(&mut room, 1, &format!("M {id} KILL 1 25 0"), now), "KILLSKIPPED 1\n");
    let xp = crate::stage::kill_experience(crate::stage::ZOMBIE_BOSS).unwrap();
    assert_eq!(room.member(1).progress.as_ref().unwrap().earned_experience, xp);
    assert_eq!(room.member(2).progress.as_ref().unwrap().earned_experience, 0);
    let boss = room.run.as_ref().unwrap().boss.as_ref().unwrap();
    assert!(boss.sync_line(id, 1).ends_with(" 1 80 1 80 0 0 0"));
    assert!(boss.sync_line(id, 2).ends_with(" 1 0 0 0 0 0 0"));
}

#[test]
fn special_stage_opening_sun_is_split_between_coop_players() {
    for (mutator, total) in [
        (crate::stage::GIANT_TOSS_ARENA, 1000),
        (crate::stage::COLUMN_LIKE_YOU_SEE_EM, 850),
    ] {
        let (mut room, now) = room(&["3", "0", "27015", "-", "-"]);
        room.set_stage_mutator_registry(vec![crate::stage_mutator::StageMutatorEntry {
            id: mutator.into(), base_weight: 100.0, min_stage: 4, max_stage: 100, enabled: true,
        }]).unwrap();
        join(&mut room, 2, "partner-key", "partner-id", "-", now).unwrap();
        join(&mut room, 3, "anchor-key", "anchor-id", "-", now).unwrap();
        for actor in [1, 2] {
            assert_eq!(command(&mut room, actor, "COOP_CAP 1 2", now), "COOP_CAPABLE 1 2\n");
        }
        assert_eq!(command(&mut room, 1, "COOP_INVITE 2 2", now), "OK\n");
        assert_eq!(command(&mut room, 2, "COOP_REPLY 1 1", now), "OK\n");
        start(&mut room, now, &[3]);
        for _ in 1..4 {
            room.run.as_mut().unwrap().mutators.mutator_miss_streak = 2;
            room.advance_to_next_stage(now);
        }

        let expected_coop = format!("COOP_SUN 4 {} 75\n", total / 2);
        let primary = command(&mut room, 1, "SYNC", now);
        assert!(primary.contains(&expected_coop), "{primary}");
        let partner = command(&mut room, 2, "SYNC", now);
        assert!(partner.contains(&expected_coop), "{partner}");
        assert!(!partner.contains("OPENING_SUN"));
        let independent = command(&mut room, 3, "SYNC", now);
        assert!(independent.contains(&format!("OPENING_SUN 4 {total}\n")), "{independent}");
    }
}

#[test]
fn column_opening_sun_adds_bonus_without_overwriting_seat_or_hex_cap() {
    let (mut room, now) = room(&["4", "0", "27015", "-", "-"]);
    room.set_stage_mutator_registry(vec![crate::stage_mutator::StageMutatorEntry {
        id: crate::stage::COLUMN_LIKE_YOU_SEE_EM.into(),
        base_weight: 100.0,
        min_stage: 3,
        max_stage: 100,
        enabled: true,
    }]).unwrap();
    join(&mut room, 2, "p2-key", "p2-id", "-", now).unwrap();
    join(&mut room, 3, "p3-key", "p3-id", "-", now).unwrap();
    join(&mut room, 4, "p4-key", "p4-id", "-", now).unwrap();
    start(&mut room, now, &[2, 3, 4]);
    for _ in 1..3 {
        room.run.as_mut().unwrap().mutators.mutator_miss_streak = 2;
        room.advance_to_next_stage(now);
    }

    let seat1 = command(&mut room, 1, "SYNC", now);
    let anchor = command(&mut room, 4, "SYNC", now);
    // Anchor seat: base(50) + seat(0) + startingSunBonus(800) = 850.
    assert!(anchor.contains("OPENING_SUN 3 850\n"), "{anchor}");
    // 4P seat 1: base(50) + seat(200) + startingSunBonus(800) = 1050.
    // Client then adds min(hex, hexCap(175)): +100 -> 1150, +175 -> 1225.
    assert!(seat1.contains("OPENING_SUN 3 1050\n"), "{seat1}");
    let hex_cap = room.game_config.int(&["openingSun", "hexCap"], 175, 0, 5000);
    assert_eq!(850 + 0_i32.min(hex_cap), 850);
    assert_eq!(1050 + 100_i32.min(hex_cap), 1150);
    assert_eq!(1050 + 250_i32.min(hex_cap), 1225);
}

#[test]
fn coop_pair_uses_one_logical_seat_and_partner_resumes_without_combat_authority() {
    let (mut room, now) = room(&["4", "0", "27015", "-", "-"]);
    // The opening sun assertions assume a regular stage without a startingSun override.
    room.stage_mutator_registry.clear();
    join(&mut room, 2, "partner-key", "partner-id", "-", now).unwrap();
    join(&mut room, 3, "anchor-key", "anchor-id", "-", now).unwrap();
    assert!(!command(&mut room, 3, "SYNC", now).contains("COOP_"));
    for actor in [1, 2] {
        assert_eq!(command(&mut room, actor, "COOP_CAP 1 2", now), "COOP_CAPABLE 1 2\n");
    }
    assert_eq!(command(&mut room, 2, "COOP_CAP 1 1", now), "COOP_CAPABLE 1 1\n");
    assert_eq!(command(&mut room, 1, "COOP_INVITE 2 2", now), "ERR COOP_VERSION\n");
    assert!(command(&mut room, 2, "SYNC", now).contains("COOP_SELF 0 "));
    assert_eq!(command(&mut room, 2, "COOP_CAP 1 2", now), "COOP_CAPABLE 1 2\n");

    let pair = |room: &mut RoomState| {
        assert_eq!(command(room, 1, "COOP_INVITE 2 2", now), "OK\n");
        assert_eq!(command(room, 2, "COOP_REPLY 1 1", now), "OK\n");
    };
    pair(&mut room);
    assert_eq!(room.occupied_seats().collect::<Vec<_>>(), [1, 3]);
    assert_eq!(room.seat_modifiers(1).bonus_sun, 75);
    assert_eq!(room.seat_modifiers(3).bonus_sun, 0);
    assert!(command(&mut room, 2, "SYNC", now).contains("COOP_SELF 2"));
    assert_eq!(command(&mut room, 2, "COOP_LEAVE", now), "OK\n");
    assert_eq!(room.occupied_seats().collect::<Vec<_>>(), [1, 2, 3]);
    assert_eq!(room.seat_modifiers(1).bonus_sun, 125);
    pair(&mut room);

    assert_eq!(command(&mut room, 3, "READY 1", now), "OK\n");
    assert_eq!(command(&mut room, 1, "START", now), "OK\n");
    for input in ["LOAD 1", "PICK 1", "WAVES 1", "M 1 CLEAR 0", "M 1 KILL 1 0"] {
        assert_eq!(command(&mut room, 2, input, now), "ERR COOP_ROLE\n");
    }
    assert!(command(&mut room, 1, "SYNC", now).contains("OPENING_SUN 1 125\n"));
    let snapshot = command(&mut room, 2, "SYNC", now);
    assert!(snapshot.contains("COOP_SUN 1 50 75\n"));
    assert!(!snapshot.contains("WAVE "));
    assert!(!snapshot.contains("STATE "));
    for actor in [1, 3] {
        assert_eq!(command(&mut room, actor, "LOAD 1", now), "OK\n");
    }
    room.member_mut(1).augments[0].tier = 1;
    assert_eq!(command(&mut room, 1, "AUGMENT 1 1 1 1 0 0 - transmutation", now), "OK\n");
    assert_eq!(command(&mut room, 1, "AUGMENT 1 1 1 2 0 1 transmutation transmutation 2:reserve", now), "OK\n");
    let snapshot = command(&mut room, 2, "SYNC", now);
    assert!(snapshot.contains("AUGMENT 1 1 1 1 0 2 0 1 transmutation transmutation 2:reserve SLOTS "));
    assert!(snapshot.contains("HELD_AUGMENTS 1 1 2:1:reserve\n"));
    assert!(!snapshot.contains("AUGMENT 1 3 "));
    skip_empty_augment(&mut room, 3, now);
    for actor in [1, 3] {
        assert_eq!(command(&mut room, actor, "PICK 1", now), "OK\n");
    }
    let snapshot = command(&mut room, 2, "SYNC", now);
    assert!(snapshot.contains("ROOM P 1 "));
    assert!(snapshot.contains("HELD_AUGMENTS 1 1 2:1:reserve\n"));

    room.disconnect(2, now);
    for elapsed in 1..=31 {
        for actor in [1, 3] {
            assert_eq!(command(&mut room, actor, "PING", now + Duration::from_secs(elapsed)), "PONG\n");
        }
    }
    let later = now + Duration::from_secs(31);
    assert!(command(&mut room, 1, "SYNC", later).contains("COOP_SEAT 1 1 2 0 1 "));
    assert_eq!(room.occupied_seats().collect::<Vec<_>>(), [1, 3]);
    room.handshake_v4(4, false, "host-secret", &["RESUME", ROOM_HANDSHAKE_VERSION, "room-id", "partner-key"], later).unwrap();
    assert_eq!(command(&mut room, 4, "COOP_CAP 1 2", later), "COOP_CAPABLE 1 2\n");
    let reply = command(&mut room, 4, "COOP_TICKET C P2 1 1", later);
    let token = reply.split_ascii_whitespace().last().unwrap();
    let _side = room.coop_hub.bind(token, crate::coop::Channel::Control, later).unwrap();
    assert!(command(&mut room, 1, "SYNC", later).contains("COOP_SEAT 1 1 2 1 0 "));
    assert!(command(&mut room, 4, "SYNC", later).contains("HELD_AUGMENTS 1 1 2:1:reserve\n"));
    assert_eq!(command(&mut room, 4, "M 1 CLEAR 0", later), "ERR COOP_ROLE\n");
}

#[test]
fn coop_coin_credit_survives_retries_reconnect_and_stage_change() {
    let (mut room, now) = room(&["2", "0", "27015", "-", "-"]);
    join(&mut room, 2, "partner-key", "partner-id", "-", now).unwrap();
    for player in [1, 2] {
        assert_eq!(command(&mut room, player, "COOP_CAP 1 2", now), "COOP_CAPABLE 1 2\n");
    }
    assert_eq!(command(&mut room, 1, "COOP_INVITE 2 2", now), "OK\n");
    assert_eq!(command(&mut room, 2, "COOP_REPLY 1 1", now), "OK\n");
    start(&mut room, now, &[]);
    let grant = "COOP_COINS 2 4294967297 5";
    let accepted = "COOP_COINS_ACCEPTED 4294967297\n";
    let credit = "COOP_COINS_CREDIT 4294967297 5\n";
    assert_eq!(command(&mut room, 1, "COOP_COINS 3 4294967297 5", now), "ERR COOP_PAIR\n");
    assert_eq!(command(&mut room, 1, "COOP_COINS 2 8589934593 5", now), "ERR INVALID\n");
    assert_eq!(command(&mut room, 1, grant, now), accepted);
    assert_eq!(command(&mut room, 1, grant, now), accepted);
    assert!(!command(&mut room, 1, "SYNC", now).contains("COOP_COINS_CREDIT"));
    assert!(command(&mut room, 2, "SYNC", now).contains(credit));
    assert_eq!(command(&mut room, 1, "COOP_COINS_DRAIN", now), "COOP_COINS_PENDING\n");
    assert_eq!(command(&mut room, 2, "COOP_COINS_DRAIN", now), credit);
    for (batch, amount) in [(4294967298u64, 1), (4294967299, 5)] {
        let mode = if amount == 1 { " SHARED" } else { "" };
        let line = format!("COOP_COINS 2 {batch} {amount}{mode}");
        assert_eq!(command(&mut room, 1, &line, now), format!("COOP_COINS_ACCEPTED {batch}\n"));
        assert_eq!(command(&mut room, 1, &line, now), format!("COOP_COINS_ACCEPTED {batch}\n"));
    }
    room.disconnect(2, now);
    join(&mut room, 3, "partner-key", "partner-id", "-", now).unwrap();
    assert_eq!(command(&mut room, 3, "COOP_CAP 1 2", now), "COOP_CAPABLE 1 2\n");
    assert!(command(&mut room, 3, "SYNC", now).contains(credit));
    for _ in 0..2 {
        assert_eq!(command(&mut room, 3, "COOP_COINS_SAVED 4294967297", now), "OK\n");
    }
    assert_eq!(command(&mut room, 1, grant, now), accepted);
    room.advance_to_next_stage(now);
    let snapshot = command(&mut room, 3, "SYNC", now);
    assert!(!snapshot.contains(credit));
    assert!(snapshot.contains("COOP_COINS_CREDIT 4294967299 6\n"));
    assert_eq!(command(&mut room, 1, "COOP_COINS 2 4294967300 10", now), "COOP_COINS_ACCEPTED 4294967300\n");
    assert_eq!(command(&mut room, 3, "COOP_COINS_SAVED 4294967299", now), "OK\n");
    assert!(command(&mut room, 3, "SYNC", now).contains("COOP_COINS_CREDIT 4294967300 10\n"));
    assert_eq!(command(&mut room, 3, "COOP_COINS_SAVED 4294967300", now), "OK\n");
    assert!(!command(&mut room, 3, "SYNC", now).contains("COOP_COINS_CREDIT"));
    assert_eq!(command(&mut room, 1, "COOP_COINS_DRAIN", now), "COOP_COINS_DRAINED\n");
    assert_eq!(command(&mut room, 3, "LEAVE", now), "LEFT\n");
    assert_eq!(command(&mut room, 1, grant, now), accepted);
    assert!(!command(&mut room, 1, "SYNC", now).contains("COOP_COINS_CREDIT"));
    let shared = "COOP_COINS 2 8589934593 1 SHARED";
    for _ in 0..2 {
        assert_eq!(command(&mut room, 1, shared, now), "COOP_COINS_ACCEPTED 8589934593\n");
    }
    assert!(!command(&mut room, 1, "SYNC", now).contains("COOP_COINS_CREDIT"));
    let late = "COOP_COINS 2 8589934594 1";
    assert_eq!(command(&mut room, 1, late, now), "COOP_COINS_ACCEPTED 8589934594\n");
    assert!(command(&mut room, 1, "SYNC", now).contains("COOP_COINS_CREDIT 8589934594 1\n"));
}

#[test]
fn promoted_observer_partner_returns_to_a_player_seat_after_pairing_again() {
    let (mut room, now) = room(&["2", "0", "27015", "-", "-"]);
    join(&mut room, 2, "player-key", "player-id", "-", now).unwrap();
    room.handshake_v4(3, false, "host-secret", &["WATCH", ROOM_HANDSHAKE_VERSION,
        "room-id", "viewer-key", "viewer-id", "0", "566965776572", "-", "0"], now).unwrap();
    for player in [1, 2, 3] {
        assert_eq!(command(&mut room, player, "COOP_CAP 1 2", now), "COOP_CAPABLE 1 2\n");
    }
    assert_eq!(command(&mut room, 3, "COOP_INVITE 2 2", now), "OK\n");
    assert_eq!(command(&mut room, 2, "COOP_REPLY 1 3", now), "OK\n");
    assert_eq!(command(&mut room, 2, "LEAVE", now), "LEFT\n");
    assert_eq!(room.connection_seat(3), Some(2));
    assert_eq!(command(&mut room, 1, "COOP_INVITE 2 3", now), "OK\n");
    assert_eq!(command(&mut room, 3, "COOP_REPLY 1 1", now), "OK\n");
    assert_eq!(command(&mut room, 3, "COOP_LEAVE", now), "OK\n");
    assert_eq!(room.connection_seat(3), Some(2));
    assert_eq!(room.observer_connection(3), None);
}

#[test]
fn observer_slots_are_separate_and_an_accepted_request_uses_the_players_seat() {
    let (mut room, now) = room(&["4", "0", "27015", "-", "-"]);
    for connection in 2..=4 {
        let key = format!("player-key-{connection}");
        let identity = format!("player-id-{connection}");
        join(&mut room, connection, &key, &identity, "-", now).unwrap();
    }
    for connection in 5..=6 {
        let key = format!("viewer-key-{connection}");
        let identity = format!("viewer-id-{connection}");
        room.handshake_v4(connection, false, "host-secret", &["WATCH", ROOM_HANDSHAKE_VERSION, "room-id", &key, &identity, "0", "566965776572", "-", "0"], now).unwrap();
    }
    assert_eq!(room.handshake_v4(7, false, "host-secret", &["WATCH", ROOM_HANDSHAKE_VERSION, "room-id", "viewer-key-7", "viewer-id-7", "0", "566965776572", "-", "0"], now), Err("WATCH_FULL"));
    for connection in [1, 5] {
        assert_eq!(command(&mut room, connection, "COOP_CAP 1 2", now), "COOP_CAPABLE 1 2\n");
    }
    assert_eq!(command(&mut room, 1, "WATCH_CAP", now), "WATCH_CAPABLE\n");
    let viewer = command(&mut room, 5, "SYNC", now);
    assert!(viewer.contains("WATCH_SELF 1\nWATCH_SEAT 1 5 1 0 "));
    assert!(viewer.contains("WATCH_SEAT 2 6 1 0 "));
    assert_eq!(command(&mut room, 5, "M 1 GIFT 2", now), "ERR WATCH_ROLE\n");
    assert_eq!(command(&mut room, 5, "COOP_INVITE 1 1", now), "OK\n");
    assert!(command(&mut room, 1, "SYNC", now).contains("COOP_SELF 0 0 5\n"));
    assert_eq!(command(&mut room, 1, "COOP_REPLY 1 5", now), "OK\n");
    assert_eq!(room.occupied_seats().collect::<Vec<_>>(), [1, 2, 3, 4]);
    let partner = command(&mut room, 5, "SYNC", now);
    assert!(partner.contains("COOP_SELF 2 0 0\n"));
    assert!(!partner.contains("WATCH_SELF"));
    assert_eq!(command(&mut room, 5, "COOP_LEAVE", now), "OK\n");
    assert!(command(&mut room, 5, "SYNC", now).contains("WATCH_SELF 1\n"));
    assert_eq!(command(&mut room, 6, "LEAVE", now), "LEFT\n");
    assert_eq!(command(&mut room, 4, "WATCH_MOVE 2", now), "OK\n");
    assert!(command(&mut room, 4, "SYNC", now).contains("WATCH_SELF 2\n"));
    assert_eq!(command(&mut room, 4, "WATCH_PLAY 4", now), "OK\n");
    assert!(!command(&mut room, 4, "SYNC", now).contains("WATCH_SELF"));
}

pub(super) fn two_coop_lawns() -> (RoomState, Instant) {
    let (mut room, now) = room(&["4", "0", "27015", "-", "-"]);
    for id in 2..=4 {
        join(&mut room, id, &format!("key-{id}"), &format!("player-{id}"), "-", now).unwrap();
    }
    for id in 1..=4 {
        assert_eq!(command(&mut room, id, "COOP_CAP 1 2", now), "COOP_CAPABLE 1 2\n");
    }
    for (host, guest) in [(1, 2), (3, 4)] {
        assert_eq!(command(&mut room, host, &format!("COOP_INVITE {guest} {guest}"), now), "OK\n");
        assert_eq!(command(&mut room, guest, &format!("COOP_REPLY 1 {host}"), now), "OK\n");
    }
    start(&mut room, now, &[3]);
    (room, now)
}

#[test]
fn coop_partner_receives_finish_status_without_combat_authority() {
    for defeated in [false, true] {
        let (mut room, now) = room(&["3", "0", "27015", "-", "-"]);
        join(&mut room, 2, "partner-key", "partner-id", "-", now).unwrap();
        join(&mut room, 3, "anchor-key", "anchor-id", "-", now).unwrap();
        for actor in [1, 2] {
            assert_eq!(command(&mut room, actor, "COOP_CAP 1 2", now), "COOP_CAPABLE 1 2\n");
        }
        assert_eq!(command(&mut room, 1, "COOP_INVITE 2 2", now), "OK\n");
        assert_eq!(command(&mut room, 2, "COOP_REPLY 1 1", now), "OK\n");
        start(&mut room, now, &[3]);
        for actor in [1, 3] {
            command(&mut room, actor, "SYNC RESULTS ANIM", now);
        }
        room.member_mut(1).progress.as_mut().unwrap().add_kill_experience(10, crate::stage::Difficulty::Fast);
        let snapshot = command(&mut room, 2, "SYNC", now);
        let guest_room = snapshot.lines().find(|line| line.starts_with("ROOM ")).unwrap();
        let gift_seats = room.combat.as_ref().unwrap().card_gift_seats();
        assert!(guest_room.ends_with(&format!(" R 0 1 10 {gift_seats}")), "{guest_room}");
        assert_eq!(room.viewer_member(super::PARTNER_VIEWER_OFFSET).unwrap().connection, Some(2));
        assert_eq!(room.viewer_member(0).unwrap().connection, Some(1));

        let expected = if defeated {
            assert_eq!(
                // Seat 1 relays to the anchor. Only a breach at seat 3 ends the run.
                command(&mut room, 3, "M 1 BREACH 1 4 2 38 12 0 0 0 0 0 ELEMENT 0 0 0 0 0 0 0 -1 -1 0 0 0 0 0", now),
                "BREACHED 1\n"
            );
            "RESULTS P 11000\nDEFEATSCENE 3 4 2\n"
        } else {
            assert_eq!(command(&mut room, 1, "M 1 CLEAR 0 1 0", now), "OK\n");
            assert_eq!(command(&mut room, 3, "M 1 CLEAR 0 1 0", now), "OK\n");
            "RESULTS S 5000\n"
        };
        let snapshot = command(&mut room, 2, "SYNC", now);
        assert!(snapshot.contains(expected), "{snapshot}");
        assert!(!snapshot.contains("RESULTCAP "));
    }
}

#[test]
fn departing_partner_keeps_the_current_board_in_coop_until_transition() {
    let (mut room, now) = room(&["3", "0", "27015", "-", "-"]);
    join(&mut room, 2, "partner-key", "partner-id", "-", now).unwrap();
    join(&mut room, 3, "anchor-key", "anchor-id", "-", now).unwrap();
    for actor in [1, 2] {
        assert_eq!(command(&mut room, actor, "COOP_CAP 1 2", now), "COOP_CAPABLE 1 2\n");
    }
    assert_eq!(command(&mut room, 1, "COOP_INVITE 2 2", now), "OK\n");
    assert_eq!(command(&mut room, 2, "COOP_REPLY 1 1", now), "OK\n");
    start(&mut room, now, &[3]);
    assert_eq!(command(&mut room, 2, "LEAVE", now), "LEFT\n");
    assert!(command(&mut room, 1, "SYNC", now).contains("COOP_SELF 1 "));
    assert!(command(&mut room, 1, "SYNC", now).contains("COOP_SEAT 1 1 2 0 0 "));
    assert!(room.handshake_v4(4, false, "host-secret",
        &["RESUME", ROOM_HANDSHAKE_VERSION, "room-id", "partner-key"], now).is_err());
    for elapsed in 1..=31 {
        for actor in [1, 3] {
            assert_eq!(command(&mut room, actor, "PING", now + Duration::from_secs(elapsed)), "PONG\n");
        }
    }
    let later = now + Duration::from_secs(31);
    assert!(command(&mut room, 1, "SYNC", later).contains("COOP_SEAT 1 1 2 0 1 "));
    room.advance_to_next_stage(later);
    assert!(command(&mut room, 1, "SYNC", later).contains("COOP_SELF 0 "));
}

#[test]
fn coop_primary_leave_aborts_stage_and_keeps_partner_in_room() {
    let (mut room, now) = room(&["3", "0", "27015", "-", "-"]);
    join(&mut room, 2, "primary-key", "primary-id", "-", now).unwrap();
    join(&mut room, 3, "partner-key", "partner-id", "-", now).unwrap();
    for actor in [2, 3] {
        assert_eq!(command(&mut room, actor, "COOP_CAP 1 2", now), "COOP_CAPABLE 1 2\n");
    }
    assert_eq!(command(&mut room, 2, "COOP_INVITE 3 3", now), "OK\n");
    assert_eq!(command(&mut room, 3, "COOP_REPLY 1 2", now), "OK\n");
    start(&mut room, now, &[2]);
    assert_eq!(command(&mut room, 2, "LEAVE", now), "LEFT\n");
    let snapshot = command(&mut room, 3, "SYNC", now);
    assert!(snapshot.contains("COOP_SELF 0 "));
    assert!(snapshot.contains("ROOM W 0"));
    assert!(snapshot.contains("MEMBER 2 3 1 "));
    assert_eq!(command(&mut room, 3, "READY 1", now), "OK\n");
}

#[cfg(feature = "online-server")]
#[test]
fn hosted_stats_keep_one_uuid_and_ignore_retransmitted_offers() {
    let (mut room, now) = room(&["2", "0", "27015", "-", "-"]);
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    room.stats_tx = Some(tx);
    assert_eq!(command(&mut room, 1, "START", now), "OK\n");
    assert_eq!(command(&mut room, 1, "LOAD 1", now), "OK\n");
    let tier = room.member(1).augments[0].tier;
    let first = format!("AUGMENT 1 1 {tier} 1 0 0 - stats haste");
    let pick = format!("AUGMENT 1 1 {tier} 2 0 1 stats stats haste");
    for msg in [&first, &first, &pick, &pick] {
        assert_eq!(command(&mut room, 1, msg, now), "OK\n");
    }
    assert_eq!(command(&mut room, 1, "PICK 1", now), "OK\n");
    let id = room.stats.as_ref().unwrap().id;
    room.finish(now, 'V');
    assert!(rx.try_recv().is_err());
    room.advance_to_next_stage(now);
    room.finish(now, 'D');
    room.return_to_waiting(false, now);
    let event = rx.try_recv().unwrap();
    assert_eq!(event.id, id);
    assert_eq!(id.get_version_num(), 4);
    assert_eq!(event.stages.len(), 2);
    assert_eq!(event.result, "lose");
    assert_eq!(event.choices.len(), 2);
    assert_eq!(event.choices.iter().filter(|h| h.decision.is_some()).count(), 1);
    assert!(rx.try_recv().is_err());
}

#[cfg(feature = "online-server")]
#[test]
fn stats_leave_timeout_and_full_queue_do_not_change_gameplay() {
    for reason in ["abandon", "disconnect", "full"] {
        let (mut room, now) = room(&["2", "0", "27015", "-", "-"]);
        let (tx, rx) = std::sync::mpsc::sync_channel(usize::from(reason != "full"));
        room.stats_tx = Some(tx);
        start(&mut room, now, &[]);
        room.settings.port = None;
        if reason == "disconnect" {
            room.disconnect(1, now);
            assert!(rx.try_recv().is_err());
            room.tick(now + super::ALL_OFFLINE_ABORT + Duration::from_secs(1));
        } else {
            room.leave(1, now);
        }
        if reason == "full" {
            assert!(rx.try_recv().is_err());
        } else {
            assert_eq!(rx.try_recv().unwrap().result, reason);
        }
    }
}

#[test]
fn chat_coop_and_resume() {
    let (mut room, now) = room(&["3", "0", "27015", "-", "-"]);
    join(&mut room, 2, "partner-key", "partner-id", "-", now).unwrap();
    join(&mut room, 3, "guest-key", "guest-id", "-", now).unwrap();
    for c in [1, 2, 3] {
        command(&mut room, c, "CHAT SYNC", now);
    }
    for c in [1, 2] {
        command(&mut room, c, "COOP_CAP 1 2", now);
    }
    command(&mut room, 1, "COOP_INVITE 2 2", now);
    command(&mut room, 2, "COOP_REPLY 1 1", now);
    command(&mut room, 2, "CHAT emoji wave", now);
    command(&mut room, 1, "CHAT text 6869", now);
    for c in [1, 2, 3] {
        let reply = command(&mut room, c, "SYNC", now);
        assert!(reply.contains("(座位1·2P) emoji wave") && reply.contains("Host(座位1·1P) text 6869"));
        assert!(!command(&mut room, c, "SYNC", now).contains("CHAT_MSG"));
    }
    room.disconnect(3, now);
    room.handshake_v4(4, false, "host-secret",
        &["RESUME", ROOM_HANDSHAKE_VERSION, "room-id", "guest-key"], now).unwrap();
    assert_eq!(command(&mut room, 4, "CHAT SYNC", now).matches("CHAT_MSG").count(), 2);
}

#[test]
fn chat_limits_and_history() {
    let (mut room, now) = room(&["2", "0", "27015", "-", "-"]);
    watch_room(&mut room, 3, "obs-key", "obs-id", "-", now).unwrap();
    let mut send = |s, t| room.chat_command(3, &["CHAT", "text", s], now + Duration::from_secs(t)).unwrap();
    assert!(send("61", 0).starts_with("CHAT_OK"));
    assert!(send("62", 1).contains("TEXT 2000"));
    assert!(send("61", 9).contains("DUPLICATE 1000"));
    assert!(send("61", 10).starts_with("CHAT_OK"));
    assert!(room.chat_command(3, &["CHAT", "emoji", "x"], now + Duration::from_secs(10)).unwrap().starts_with("CHAT_OK"));
    assert!(room.chat_command(3, &["CHAT", "emoji", "y"], now + Duration::from_secs(11)).unwrap().contains("EMOJI 4000"));
    for i in 0..9 {
        let cmd = format!("{:02x}", 98+i);
        assert!(room.chat_command(3, &["CHAT", "text", &cmd], now + Duration::from_secs(13+3*i)).unwrap().starts_with("CHAT_OK"));
    }
    assert!(room.chat_command(3, &["CHAT", "emoji", "x"], now + Duration::from_secs(41)).unwrap().contains("WINDOW"));
    for i in 0..50 {
        assert!(room.chat_command(3, &["CHAT", "emoji", "x"], now + Duration::from_secs(120+5*i)).unwrap().starts_with("CHAT_OK"));
    }
    assert_eq!(room.chat_history.len(), 50);
    watch_room(&mut room, 4, "late-key", "late-id", "-", now).unwrap();
    assert_eq!(command(&mut room, 4, "CHAT SYNC", now).matches("CHAT_MSG ").count(), 50);
    assert!(room.chat_command(3, &["CHAT","SYNC"], now).unwrap().contains("CHAT_MSG 13 "));
}

#[test]
fn chat_masks_and_mutes_without_broadcasting_blocked_messages() {
    let (mut room, now) = room(&["2", "0", "27015", "-", "-"]);
    watch_room(&mut room, 3, "obs-key", "obs-id", "-", now).unwrap();
    assert!(command(&mut room, 3, "CHAT text 462e5520434b", now).starts_with("CHAT_OK"));
    for _ in 0..2 {
        assert_eq!(command(&mut room, 3, "CHAT text e4bba3e5bc80e58f91e7a5a8", now),
            "CHAT_REJECTED BLOCKED 0\n");
    }
    assert_eq!(command(&mut room, 3, "CHAT text e4bba3e5bc80e58f91e7a5a8", now),
        "CHAT_REJECTED MUTED 60000\n");
    assert!(command(&mut room, 3, "CHAT emoji a", now).contains("MUTED"));
    let history = command(&mut room, 3, "CHAT SYNC", now);
    assert_eq!(history.matches("CHAT_MSG").count(), 1);
    assert!(history.contains("text 2a2a2a "));
}

fn watch_room(
    state: &mut RoomState,
    token: u64,
    key: &str,
    identity: &str,
    pass: &str,
    now: Instant,
) -> Result<(), &'static str> {
    state.handshake_v4(
        token,
        false,
        "host-secret",
        &[
            "WATCH",
            ROOM_HANDSHAKE_VERSION,
            "room-id",
            key,
            identity,
            "1",
            "5761746368",
            pass,
            "0",
        ],
        now,
    )
}

#[test]
fn solo_capacity_room_starts_and_allows_observer_coop_pairing() {
    let (mut state, now) = room(&["1", "1", "27015", "1", "536f6c6f", "-"]);
    assert_eq!(
        state.discovery().as_deref(),
        Some("PVZ_RELAY_ROOM 4 room-id 27015 1 1 1 0 536f6c6f 486f7374 0 1 0")
    );
    assert!(command(&mut state, 1, "SYNC", now).contains("ALLOW_SPECTATE 1\n"));
    // Observer joins 1-seat room and pairs into 2P co-op with seat 1.
    watch_room(&mut state, 2, "obs-key", "obs-id", "-", now).unwrap();
    assert_eq!(command(&mut state, 1, "COOP_CAP 1 2", now), "COOP_CAPABLE 1 2\n");
    assert_eq!(command(&mut state, 2, "COOP_CAP 1 2", now), "COOP_CAPABLE 1 2\n");
    assert_eq!(command(&mut state, 2, "COOP_INVITE 1 1", now), "OK\n");
    assert_eq!(command(&mut state, 1, "COOP_REPLY 1 2", now), "OK\n");
    assert_eq!(command(&mut state, 1, "START", now), "OK\n");
    let sync = command(&mut state, 1, "SYNC", now);
    assert!(sync.contains("ROOM L 1 1 1 27015 "));
    assert!(sync.contains("SEAT_MODIFIERS 1 1 0 0\n"));

    // Pure solo 1-seat room with spectating disabled starts directly with 1 player.
    let (mut solo, now) = room(&["1", "2", "27015", "0", "536f6c6f", "-"]);
    assert_eq!(
        solo.discovery().as_deref(),
        Some("PVZ_RELAY_ROOM 4 room-id 27015 1 1 2 0 536f6c6f 486f7374 0 0 0")
    );
    assert_eq!(watch_room(&mut solo, 2, "obs-key", "obs-id", "-", now), Err("SPECTATE_DISABLED"));
    assert_eq!(command(&mut solo, 1, "START", now), "OK\n");
    assert!(command(&mut solo, 1, "SYNC", now).contains("ROOM L 1 1 2 27015 "));
}

#[test]
fn disabling_spectate_evicts_observers_but_preserves_players_and_coop_partners() {
    let (mut state, now) = room(&["2", "1", "27015", "1", "4e", "-"]);
    join(&mut state, 2, "guest-key", "guest-id", "-", now).unwrap();
    // Connection 3 joins as observer and pairs as seat 1's 2P co-op partner.
    watch_room(&mut state, 3, "p2-key", "p2-id", "-", now).unwrap();
    assert_eq!(command(&mut state, 1, "COOP_CAP 1 2", now), "COOP_CAPABLE 1 2\n");
    assert_eq!(command(&mut state, 3, "COOP_CAP 1 2", now), "COOP_CAPABLE 1 2\n");
    assert_eq!(command(&mut state, 3, "COOP_INVITE 1 1", now), "OK\n");
    assert_eq!(command(&mut state, 1, "COOP_REPLY 1 3", now), "OK\n");
    // Connection 4 stays in observer seat.
    watch_room(&mut state, 4, "obs-key", "obs-id", "-", now).unwrap();
    assert!(state.observers.iter().any(|o| o.as_ref().is_some_and(|m| m.connection == Some(4))));

    // Host disables spectating via CONFIG.
    assert_eq!(command(&mut state, 1, "CONFIG 2 1 27015 0 4e -", now), "OK\n");
    assert!(state.observers.iter().all(|o| o.is_none()));
    assert_eq!(command(&mut state, 4, "SYNC", now), "ERR SPECTATE_DISABLED\n");
    // Seated 1P, 2P guest, and 2P co-op partner are preserved.
    assert!(command(&mut state, 1, "SYNC", now).contains("ALLOW_SPECTATE 0\n"));
    assert!(command(&mut state, 2, "SYNC", now).contains("ALLOW_SPECTATE 0\n"));
    assert!(command(&mut state, 3, "SYNC", now).contains("ALLOW_SPECTATE 0\n"));
    // New observer join is rejected.
    assert_eq!(watch_room(&mut state, 5, "obs2-key", "obs2-id", "-", now), Err("SPECTATE_DISABLED"));
}

#[cfg(feature = "online-server")]
#[test]
fn cloud_resume_config_locks_capacity_and_difficulty_but_allows_name_password_and_spectate() {
    use crate::room_service::{MemberProfile, RoomAdmission, cloud_save::RunCheckpoint};
    let (mut state, now) = room(&["1", "2", "27015", "1", "4e", "-"]);
    let cp: RunCheckpoint = serde_json::from_str(r#"{
        "schema_version": 1,
        "protocol_version": 30,
        "run_id": "run-1",
        "config_hash": "hash",
        "required_extensions": [],
        "capacity": 1,
        "difficulty": 2,
        "initial_multiplayer": false,
        "stage_index": 2,
        "total_regular_stages": 5,
        "used_mower_rows": 0,
        "augment_tiers": [1, 1, 1, 1, 1, 1],
        "wave_seed": 42,
        "yeti_spawned": 0,
        "yeti_event": null,
        "stage_participants": 1,
        "mutator_miss_streak": 0,
        "last_stage_had_mutator": false,
        "remaining_weights": {},
        "miss_bonus_percent": 25,
        "guarantees_first_mutator": false,
        "has_triggered": false,
        "active_mutator_id": null,
        "active_enemy_hexes": [],
        "enemy_hex_tier": null,
        "enemy_hex_selected": null,
        "results_rows": [],
        "results_enhanced": false,
        "seats": [{
            "seat_index": 0,
            "last_client_uid": "host-uid",
            "last_nickname": "Host",
            "last_avatar_id": 0,
            "coop_partner_uid": null,
            "coop_partner_nickname": null,
            "entry_experience": 100,
            "claimed_level": 2,
            "owned_seeds": [0, 1],
            "transmutation_used": false,
            "base_seed_slots": 6,
            "bonus_slot_index": -1,
            "held_augments": []
        }]
    }"#).unwrap();
    state.cloud.pending_resume = Some(cp);

    watch_room(&mut state, 2, "obs-key", "obs-id", "-", now).unwrap();
    // Changing capacity or difficulty is rejected with SAVE_LOCKED.
    assert_eq!(command(&mut state, 1, "CONFIG 2 2 27015 1 4e -", now), "ERR SAVE_LOCKED\n");
    assert_eq!(command(&mut state, 1, "CONFIG 1 1 27015 1 4e -", now), "ERR SAVE_LOCKED\n");
    // Changing name, password, and allow_spectate succeeds and evicts observers.
    assert_eq!(command(&mut state, 1, "CONFIG 1 2 27015 0 4e6577 7077", now), "OK\n");
    assert!(state.observers.iter().all(|o| o.is_none()));
    assert_eq!(command(&mut state, 2, "SYNC", now), "ERR SPECTATE_DISABLED\n");
    let sync = command(&mut state, 1, "SYNC", now);
    assert!(sync.contains("ALLOW_SPECTATE 0\n"));
    assert!(sync.contains("4e6577 room-id 7077"));
    // Full main seats + allow_spectate == false must NOT auto-downgrade to observer.
    let guest_admission = RoomAdmission::Join {
        profile: MemberProfile {
            key: "guest-key",
            identity: "guest-id",
            avatar: "0",
            name_hex: "4775657374",
            extensions: &[],
            sunflower_trophy: 0,
        },
        password_hex: "7077",
    };
    assert_eq!(state.admit_online(3, guest_admission, None, now), Err("FULL"));
}

#[test]
fn observer_chat_tracks_roles_and_syncs_all_connections() {
    assert_eq!(ROOM_HANDSHAKE_VERSION, "52");
    let (mut state, now) = room(&["2", "1", "27015", "1", "4e", "-"]);
    watch_room(&mut state, 3, "p2-key", "p2-id", "-", now).unwrap();
    watch_room(&mut state, 4, "obs-key", "obs-id", "-", now).unwrap();
    for c in [1, 3, 4] {
        command(&mut state, c, "CHAT SYNC", now);
    }
    command(&mut state, 1, "CHAT text 61", now);
    command(&mut state, 3, "CHAT text 62", now);
    command(&mut state, 4, "CHAT text 63", now);
    for c in [1, 3] {
        command(&mut state, c, "COOP_CAP 1 2", now);
    }
    command(&mut state, 3, "COOP_INVITE 1 1", now);
    command(&mut state, 1, "COOP_REPLY 1 3", now);
    watch_room(&mut state, 5, "new-key", "new-id", "-", now).unwrap();
    command(&mut state, 5, "CHAT SYNC", now);
    command(&mut state, 3, "CHAT emoji wave", now);
    command(&mut state, 4, "CHAT emoji smile", now);
    for c in [1, 3, 4, 5] {
        let reply = command(&mut state, c, "SYNC", now);
        assert!(reply.contains("Watch(座位1·2P) emoji wave") && reply.contains("Watch(观战2) emoji smile"), "{reply}");
        let history = command(&mut state, c, "CHAT SYNC", now);
        assert!(history.contains("Host(座位1) text 61"));
        assert!(history.contains("Watch(观战1) text 62"));
        assert!(history.contains("Watch(观战2) text 63"));
    }
}

#[test]
fn score_mode_gates_lock_difficulty_and_disable_coop() {
    let (mut state, now) = room(&["2", "1", "27015", "1", "4e", "-", "1"]);
    assert_eq!(state.settings.game_mode, crate::stage::GameMode::Score);
    let sync = command(&mut state, 1, "SYNC", now);
    assert!(sync.contains("GAME_MODE 1\n"), "{sync}");
    // Cannot change mode to Race or change difficulty in Score mode.
    assert_eq!(command(&mut state, 1, "CONFIG 2 1 27015 1 4e - 0", now), "ERR INVALID\n");
    assert_eq!(command(&mut state, 1, "CONFIG 2 2 27015 1 4e - 1", now), "ERR INVALID\n");
    // Renaming / changing capacity / toggling spectate still works.
    assert_eq!(command(&mut state, 1, "CONFIG 3 1 27015 1 4e6577 - 1", now), "OK\n");
    // 2P coop is disabled in Score mode.
    assert_eq!(command(&mut state, 1, "COOP_CAP 1 2", now), "ERR COOP_DISABLED\n");
    watch_room(&mut state, 2, "obs-key", "obs-id", "-", now).unwrap();
    assert_eq!(command(&mut state, 2, "COOP_CAP 1 2", now), "ERR COOP_DISABLED\n");
    let obs_sync = command(&mut state, 2, "SYNC", now);
    assert!(obs_sync.contains("GAME_MODE 1\n"), "{obs_sync}");
}

#[test]
fn score_mode_transmutation_locks_slot_pollution_and_reserve_injects_sun_immediately() {
    let (mut state, now) = room(&["1", "1", "27015", "1", "4e", "-", "1"]);
    assert_eq!(command(&mut state, 1, "START", now), "OK\n");
    assert_eq!(command(&mut state, 1, "LOAD 1", now), "OK\n");

    // Force round 1 to Silver with slot 0 carrying a Silver pollution.
    let slot0 = &mut state.member_mut(1).augments[0];
    slot0.tier = 1;
    slot0.draft.slots[0] = crate::hex_corruption::HexSlotState {
        frame_state: crate::hex_corruption::HexSlotFrameState::PollutedNormal,
        next_reroll_guarantee: Default::default(),
        effective_tier: 1,
        promotion_steps: 0,
        pollution_id: Some(crate::hex_corruption::CORRUPT_HP.into()),
        reroll_tier: 0,
    };
    slot0.draft.slots[1] = crate::hex_corruption::HexSlotState::clean(1);
    slot0.draft.slots[2] = crate::hex_corruption::HexSlotState::clean(1);

    let sun_before = state.member(1).stage_sun_budget;
    // Publish initial candidates with transmutation in slot 0 ("production" is banned in Score Mode!).
    assert_eq!(command(&mut state, 1, "AUGMENT 1 1 1 1 0 0 - transmutation haste production", now), "ERR INVALID\n");
    assert_eq!(command(&mut state, 1, "AUGMENT 1 1 1 1 0 0 - transmutation haste damage", now), "OK\n");
    // Select Silver transmutation producing Gold reserve (2:reserve).
    assert_eq!(command(&mut state, 1, "AUGMENT 1 1 1 2 0 1 transmutation transmutation haste damage 2:reserve", now), "OK\n");
    // Only the Silver pollution on the transmutation slot is locked in (no Gold pollution added).
    assert_eq!(
        state.member(1).personal_corruptions,
        vec![crate::hex_corruption::PersonalCorruptionEntry {
            id: crate::hex_corruption::CORRUPT_HP.into(),
            tier: 1,
        }]
    );
    // Gold reserve immediately credits +150 (50 opening + 100 flagSun) to stage_sun_budget!
    assert_eq!(state.member(1).stage_sun_budget, sun_before + 150);
    let sync = command(&mut state, 1, "SYNC", now);
    assert!(sync.contains(&format!("STAGE_SUN 1 {}", sun_before + 150)), "{sync}");
    assert!(sync.contains("PERSONAL_CORRUPTIONS 1 1 15 0 0 0 0 0 0 0 0 0 1:corrupt_hp"), "{sync}");
}

#[test]
fn score_mode_plant_reroll_tiers_inherit_across_stages_while_hex_reroll_resets_per_round() {
    let (mut state, now) = room(&["1", "1", "27015", "1", "4e", "-", "1"]);
    assert_eq!(command(&mut state, 1, "START", now), "OK\n");
    assert_eq!(command(&mut state, 1, "LOAD 1", now), "OK\n");
    state.member_mut(1).stage_sun_budget = 500;

    // Stage 1: reroll plant slot 0 twice (costs 5 then 25 -> 30 spent, tier=2).
    let r1 = command(&mut state, 1, "PLANT_REROLL 1 1 1 0", now);
    assert!(r1.contains("STAGE_SUN 1 495 1 0 0 0\n"), "{r1}");
    let r2 = command(&mut state, 1, "PLANT_REROLL 1 2 1 0", now);
    assert!(r2.contains("STAGE_SUN 1 470 2 0 0 0\n"), "{r2}");

    // Reroll hex round 1 slot 0 once (costs 5 -> 465 left, hex slot reroll_tier=1).
    let slot = &mut state.member_mut(1).augments[0];
    slot.tier = 1;
    slot.draft.slots = std::array::from_fn(|_| crate::hex_corruption::HexSlotState::clean(1));
    assert_eq!(command(&mut state, 1, "AUGMENT 1 1 1 1 0 0 - haste damage power", now), "OK\n");
    let hr = command(&mut state, 1, "AUGMENT_REROLL 1 1 2 0 rapid-fire rapid-fire rapid-fire", now);
    assert!(hr.contains("OK\n") && hr.contains("STAGE_SUN 1 465 2 0 0 0\n"), "{hr}");
    assert_eq!(state.member(1).augments[0].draft.slots[0].reroll_tier, 1);

    // Advance to stage 2: plant_reroll_tiers MUST persist [2, 0, 0], while new stage hex slots reset to 0!
    state.advance_to_next_stage(now);
    assert_eq!(state.member(1).plant_reroll_tiers, [2, 0, 0]);
    assert!(state.member(1).augments.iter().all(|a| a.draft.slots.iter().all(|s| s.reroll_tier == 0)));
    assert_eq!(command(&mut state, 1, "LOAD 2", now), "OK\n");
    state.member_mut(1).stage_sun_budget = 500;
    // Stage 2 plant slot 0 next reroll costs tier 2 = 50 sun (not 5!).
    let r3 = command(&mut state, 2, "PLANT_REROLL 2 1 1 0", now);
    assert!(r3.contains("ERR"), "{r3}");
    let r3 = command(&mut state, 1, "PLANT_REROLL 2 1 1 0", now);
    assert!(r3.contains("STAGE_SUN 2 450 3 0 0 0\n"), "{r3}");

    // Return to waiting resets plant_reroll_tiers back to [0, 0, 0].
    state.return_to_waiting(false, now);
    assert_eq!(state.member(1).plant_reroll_tiers, [0, 0, 0]);
}

#[test]
fn breach_and_zombie_relay_preserve_phex_and_high_armor_without_double_scaling() {
    let (mut state, now) = room(&["2", "1", "27015", "1", "4e", "-", "0"]);
    join(&mut state, 2, "guest-key", "guest-id", "-", now).unwrap();
    assert_eq!(command(&mut state, 2, "READY 1", now), "OK\n");
    assert_eq!(command(&mut state, 1, "START", now), "OK\n");
    assert_eq!(command(&mut state, 1, "LOAD 1", now), "OK\n");
    assert_eq!(command(&mut state, 2, "LOAD 1", now), "OK\n");
    for c in [1u64, 2] {
        let tier = state.member(c as usize).augments[0].tier;
        assert_eq!(command(&mut state, c, &format!("AUGMENT 1 1 {tier} 1 0 0 - haste power production"), now), "OK\n");
        assert_eq!(command(&mut state, c, &format!("AUGMENT 1 1 {tier} 2 0 1 haste haste power production"), now), "OK\n");
        assert_eq!(command(&mut state, c, "PICK 1", now), "OK\n");
    }
    // Seat 1 has stacked personal corruption (+43% HP, +50% armor -> Cone 420 * 1.50 = 630 > base 420)
    // and relays a normal zombie with HEX (incl. 3-bit secondhand_armor_mask) + 8-field PHEX to Seat 2.
    let breach = "M 1 BREACH 1 0 2 386 630 0 0 0 0 0 ELEMENT 0 0 0 0 0 0 0 -1 -1 0 0 0 0 0 ARMOR 1 0 0 0 0 VALUE 200 10 HEX 386 630 0 0 2 1016 120 0 0 0 0 0 5 PHEX 43 50 18 38 22 5 1900 3916";
    assert_eq!(command(&mut state, 1, breach, now), "BREACHED 1\n");
    let seat2_sync = command(&mut state, 2, "SYNC", now);
    assert!(
        seat2_sync.contains("VALUE 200 10 HEX 386 630 0 0 2 1016 120 0 0 0 0 0 5 PHEX 43 50 18 38 22 5 1900 3916\n"),
        "Seat 2 must receive exact carried HEX + PHEX without re-scaling: {seat2_sync}"
    );
    // secondhand_armor_mask > 7 must be rejected.
    let bad_mask = "M 1 BREACH 2 0 2 386 630 0 0 0 0 0 ELEMENT 0 0 0 0 0 0 0 -1 -1 0 0 0 0 0 ARMOR 1 0 0 0 0 VALUE 200 10 HEX 386 630 0 0 2 1016 120 0 0 0 0 0 8 PHEX 43 50 18 38 22 5 1900 3916";
    assert_eq!(command(&mut state, 1, bad_mask, now), "REJECT 2\n");
    // Out-of-range bp (> 10000) in PHEX must be rejected.
    let bad_bp = "M 1 BREACH 3 0 2 386 630 0 0 0 0 0 ELEMENT 0 0 0 0 0 0 0 -1 -1 0 0 0 0 0 ARMOR 1 0 0 0 0 VALUE 200 10 HEX 386 630 0 0 2 1016 120 0 0 0 0 0 0 PHEX 43 50 18 38 22 5 10001 0";
    assert_eq!(command(&mut state, 1, bad_bp, now), "REJECT 3\n");
}

#[test]
fn score_mode_four_step_prep_rush_wave_and_defeat_pending_leaderboard() {
    let now = Instant::now();
    let settings = RoomSettings::hosted_with_mode(2, 1, true, crate::stage::GameMode::Score, "53636f7265", "-").unwrap();
    let mut state = RoomState::new("score-room".into(), settings, now);
    #[cfg(feature = "online-server")]
    {
        state.speedrun.enabled = true;
    }
    state.admit(1, super::RoomAdmission::Host(super::MemberProfile {
        extensions: &[], key: "k1", identity: "id1", avatar: "0", name_hex: "5031", sunflower_trophy: 0,
    }), now).unwrap();
    state.admit(2, super::RoomAdmission::Join {
        profile: super::MemberProfile {
            extensions: &[], key: "k2", identity: "id2", avatar: "0", name_hex: "5032", sunflower_trophy: 0,
        },
        password_hex: "-",
    }, now).unwrap();
    #[cfg(feature = "online-server")]
    {
        state.set_leaderboard(1, Some("lb-tok-1".into()), true);
    }
    assert_eq!(command(&mut state, 2, "READY 1", now), "OK\n");
    assert_eq!(command(&mut state, 1, "START", now), "OK\n");
    assert_eq!(command(&mut state, 1, "SYNC RESULTS ANIM", now).contains("GAME_MODE 1\n"), true);
    assert_eq!(command(&mut state, 2, "SYNC RESULTS ANIM", now).contains("GAME_MODE 1\n"), true);
    assert_eq!(command(&mut state, 1, "LOAD 1", now), "OK\n");
    assert_eq!(command(&mut state, 2, "LOAD 1", now), "OK\n");

    // P1 gives 800 sun, 5 plant picks, 3 hex picks, and bans sunflower (seed 1).
    assert_eq!(state.member(1).stage_sun_budget, 800);
    assert_eq!(state.member(1).plant_picks, 5);
    assert_eq!(state.member(1).augments.len(), 3);
    assert_eq!(command(&mut state, 1, "PLANT_PREVIEW 1 1 1 0 2", now), "ERR INVALID\n");
    assert_eq!(command(&mut state, 1, "PLANT_PREVIEW 1 1 0 2 3", now), "OK\n");

    // Finish all 3 hex rounds for both seats.
    for c in [1u64, 2] {
        for r in 1..=3 {
            let tier = state.member(c as usize).augments[r - 1].tier;
            assert_eq!(command(&mut state, c, &format!("AUGMENT 1 {r} {tier} 1 0 0 - haste power damage"), now), "OK\n");
            assert_eq!(command(&mut state, c, &format!("AUGMENT 1 {r} {tier} 2 0 1 haste haste power damage"), now), "OK\n");
        }
        assert_eq!(command(&mut state, c, "PICK 1", now), "OK\n");
    }

    // Both seats PICK -> transitions to Phase::Prep ('R'), NOT Playing!
    let prep_sync = command(&mut state, 1, "SYNC", now);
    assert!(prep_sync.contains("ROOM R 1 "), "{prep_sync}");
    assert!(prep_sync.contains("PREP 1 0 2 0 0\n"), "{prep_sync}");
    // Cannot UNPICK once in Phase::Prep!
    assert_eq!(command(&mut state, 1, "UNPICK 1", now), "ERR STARTED\n");

    // Seat 1 readies then cancels in Prep, then both ready -> transitions to Playing ('P')!
    assert_eq!(command(&mut state, 1, "PREP_READY 1", now), "OK\n");
    assert!(command(&mut state, 1, "SYNC", now).contains("PREP 1 1 2 1 1\n"));
    assert_eq!(command(&mut state, 1, "PREP_UNREADY 1", now), "OK\n");
    assert!(command(&mut state, 1, "SYNC", now).contains("PREP 1 0 2 0 0\n"));
    assert_eq!(command(&mut state, 1, "PREP_READY 1", now), "OK\n");
    assert!(state.teammate_phase());
    #[cfg(feature = "online-server")]
    assert_eq!(state.spectate_attendance().unwrap().0, 1);
    for seat in [1, 2] {
        assert_eq!(command(&mut state, seat, "M 1 CARDREADY HEX", now), "OK\n");
    }
    assert_eq!(command(&mut state, 2, "M 1 GIFT 71 1", now), "GIFTED 71\n");
    let card = "M 1 GIFTCARDHEX 72 1 0 -1 50 0 - 0 0 50";
    assert_eq!(command(&mut state, 2, card, now), "GIFTED 72\n");
    assert_eq!(command(&mut state, 2, &card.replace("72", "73"), now), "REJECT 73\n");
    let sync = command(&mut state, 1, "SYNC", now);
    assert!(sync.contains("SUN 2 71 100\n") && sync.contains("CARDHEX 2 72 "), "{sync}");
    assert!(state.member(1).prep_ready);
    assert_eq!(state.combat.as_ref().unwrap().gift_refund_amount(crate::room::GiftId { seat: 2, sequence: 72 }), 0);
    for id in [71, 72] {
        assert_eq!(command(&mut state, 1, &format!("M 1 ACKS 2 {id}"), now), "OK\n");
    }
    assert_eq!(command(&mut state, 2, "PREP_READY 1", now), "OK\n");
    assert_eq!(command(&mut state, 2, card, now), "GIFTED 72\n");
    assert_eq!(command(&mut state, 2, &card.replace("72", "74"), now), "REJECT 74\n");
    assert_eq!(command(&mut state, 2, "M 1 GIFTCARD 75 1 0 -1 50", now), "GIFTED 75\n");
    assert_eq!(state.combat.as_ref().unwrap().gift_refund_amount(crate::room::GiftId { seat: 2, sequence: 75 }), 50);
    let later = now + Duration::from_secs(3);
    assert_eq!(command(&mut state, 2, "M 1 GIFT 76 1", later), "GIFTED 76\n");
    assert!(command(&mut state, 1, "SYNC", later).contains("SUN 2 76 80\n"));
    assert!(command(&mut state, 1, "SYNC", now).contains("ROOM P 1 "));

    // Trigger two overlapping Rush-Wave capsules (2.00x + 1.75x => total 2.75x = 275 bp).
    let rush1 = command(&mut state, 1, "M 1 RUSH_WAVE 1 1 9000", now);
    assert!(rush1.starts_with("RUSHED 1 150 200 15000 "), "{rush1}");
    let rush2 = command(&mut state, 1, "M 1 RUSH_WAVE 2 2 6000", now);
    assert!(rush2.starts_with("RUSHED 2 150 175 15000 "), "{rush2}");
    // Kill a 4-value (400 bp) zombie -> 4 * 50 * 2.75 = 550 points.
    assert_eq!(command(&mut state, 1, "M 1 SCORE_KILL 1 400", now), "SCORED_KILL 1\n");
    // Hoarding no longer converts money to score: SCORE_HOARD is still acknowledged but scores 0.
    assert_eq!(command(&mut state, 1, "M 1 SCORE_HOARD 1 2", now), "SCORED_HOARD 1\n");
    // Seat 2 reports a cross-seat charmed zombie kill (400 bp) for Seat 1 -> 4 * 50 * 1.5 * 2.75 = 825 points!
    assert_eq!(command(&mut state, 2, "M 1 CHARMKILLXP 1 1 1 8 0 400", now), "CHARMKILLXPED 1\n");
    assert_eq!(state.member(1).seat_output_score, 550 + 825);

    // Seat 2 triggers last-seat breach defeat -> enters DefeatPending (leaderboard NOT emitted yet!).
    let last_breach = "M 1 BREACH 1 0 2 200 0 0 0 0 0 0 ELEMENT 0 0 0 0 0 0 0 -1 -1 0 0 0 0 0";
    assert_eq!(command(&mut state, 2, last_breach, now), "BREACHED 1\n");
    #[cfg(feature = "online-server")]
    {
        assert!(state.speedrun.pending.is_none(), "Score defeat leaderboard must wait for DefeatPending -> Terminal");
        assert!(state.take_speedrun_submission().is_none());
    }

    // After 1500ms defeat report window + defeat scene (11s), transitions to Terminal and emits leaderboard!
    let after = now + Duration::from_secs(12);
    state.tick(after);
    #[cfg(feature = "online-server")]
    {
        let payload = state.take_speedrun_submission().expect("Score defeat must submit to leaderboard at Terminal");
        assert_eq!(payload["mode"], "score");
        assert_eq!(payload["result"], "defeat");
        assert_eq!(payload["reached_stage"], 1);
        assert_eq!(payload["team_public_score"], 0);
        // Initial 2 seats: (1375 + 0) / 2 rounds to 688
        assert_eq!(payload["normalized_rank_score"], 688);
        assert_eq!(payload["raw_team_total_score"], 1375);
        assert_eq!(payload["participants"][0]["seat_score"], 1375);
        assert_eq!(payload["stages"].as_array().unwrap().len(), 1);
        assert!(payload["stages"][0]["mutator_id"].is_null());
        assert!(payload["stages"][0]["mutator_name"].is_null());
    }
}

#[test]
fn score_mode_p4_endless_victory_awards_7slot_mowers_and_remaining_asset_score() {
    let now = Instant::now();
    let settings = RoomSettings::hosted_with_mode(1, 1, true, crate::stage::GameMode::Score, "5034", "-").unwrap();
    let mut state = RoomState::new("score-p4".into(), settings, now);
    #[cfg(feature = "online-server")]
    {
        state.speedrun.enabled = true;
    }
    state.admit(1, super::RoomAdmission::Host(super::MemberProfile {
        extensions: &[], key: "k1", identity: "id1", avatar: "0", name_hex: "5031", sunflower_trophy: 0,
    }), now).unwrap();
    #[cfg(feature = "online-server")]
    {
        state.set_leaderboard(1, Some("lb-tok-p4".into()), true);
    }
    assert_eq!(command(&mut state, 1, "START", now), "OK\n");
    assert!(command(&mut state, 1, "SYNC RESULTS ANIM", now).contains("GAME_MODE 1\n"));
    assert_eq!(command(&mut state, 1, "LOAD 1", now), "OK\n");

    // Advance cleanly through P1 -> P2 -> P3 -> P4, reporting 2 lost mowers (bit 0 land + bit 5 water).
    let mut t = now;
    for stage in 1..=3usize {
        for r in 1..=state.member(1).augments.len() {
            let tier = state.member(1).augments[r - 1].tier;
            let m = state.match_id;
            assert_eq!(command(&mut state, 1, &format!("AUGMENT {m} {r} {tier} 1 0 0 - haste power damage"), t), "OK\n");
            assert_eq!(command(&mut state, 1, &format!("AUGMENT {m} {r} {tier} 2 0 1 haste haste power damage"), t), "OK\n");
        }
        let m = state.match_id;
        assert_eq!(command(&mut state, 1, &format!("PICK {m}"), t), "OK\n");
        assert_eq!(command(&mut state, 1, &format!("PREP_READY {m}"), t), "OK\n");
        if stage == 1 {
            assert_eq!(command(&mut state, 1, &format!("M {m} MOWERS 33"), t), "OK\n"); // bits 0 and 5 = 2 lost -> 5 remaining
        }
        assert_eq!(command(&mut state, 1, &format!("M {m} RECYCLE {stage} 300 100"), t), "OK\n");
        assert_eq!(command(&mut state, 1, &format!("M {m} CLEAR 0"), t), "OK\n");
        t += Duration::from_secs(4);
        state.tick(t);
        let next_m = state.match_id;
        assert_eq!(command(&mut state, 1, &format!("LOAD {next_m}"), t), "OK\n");
    }

    // Now on P4 (stage_index == 3): complete choosing & prep -> Playing with 150s endless timer!
    let t_p4 = t;
    let m4 = state.match_id;
    assert_eq!(state.run.as_ref().unwrap().stage_index, 3);
    for r in 1..=state.member(1).augments.len() {
        let tier = state.member(1).augments[r - 1].tier;
        assert_eq!(command(&mut state, 1, &format!("AUGMENT {m4} {r} {tier} 1 0 0 - haste power damage"), t_p4), "OK\n");
        assert_eq!(command(&mut state, 1, &format!("AUGMENT {m4} {r} {tier} 2 0 1 haste haste power damage"), t_p4), "OK\n");
    }
    assert_eq!(command(&mut state, 1, &format!("PICK {m4}"), t_p4), "OK\n");
    assert_eq!(command(&mut state, 1, &format!("PREP_READY {m4}"), t_p4), "OK\n");
    let sync_p4 = command(&mut state, 1, "SYNC", t_p4);
    assert!(sync_p4.contains(&format!("ENDLESS {m4} ")), "{sync_p4}");
    assert_eq!(command(&mut state, 1, &format!("M {m4} ENDLESS_BATCH 3"), t_p4), "OK\n");
    assert_eq!(state.member(1).endless_max_batch, 3);
    // Kill a 10-value (1000 bp) Gargantuar -> 10 * 50 = 500 points.
    assert_eq!(command(&mut state, 1, &format!("M {m4} SCORE_KILL 1 1000"), t_p4), "SCORED_KILL 1\n");

    // Advance 150s -> P4 endless timer hits 0 -> Victory!
    for _ in 0..38 {
        t += Duration::from_secs(4);
        let _ = command(&mut state, 1, "PING", t);
        state.tick(t);
    }
    assert!(matches!(state.phase, super::Phase::Finished { result: 'V', .. }));
    // Submission waits for the 10s victory showcase window so late P4 RECYCLE reports are captured!
    #[cfg(feature = "online-server")]
    {
        assert!(state.take_speedrun_submission().is_none());
    }
    // Client reports P4 surviving plant refund (400 sun, worth 0 pts) + remaining sun (600 sun, worth 1 pt/sun => +600 pts)!
    assert_eq!(command(&mut state, 1, &format!("M {m4} RECYCLE 4 400 600"), t), "OK\n");
    // Advance past 10s results showcase -> returns to Waiting and releases finalized submission!
    for _ in 0..3 {
        t += Duration::from_secs(4);
        let _ = command(&mut state, 1, "PING", t);
        state.tick(t);
    }
    // Expected team_public_score: P1(4000) + P2(6000) + P3(10000) + P4(15000) + 5 remaining mowers * 4000 = 55000!
    // Expected seat_output_score: 500 (kill) + 600 (remaining sun * 1) = 1100!
    // Expected raw_team_total_score: 55000 + 1100 = 56100!
    // Expected normalized_rank_score (N=1): 55000 + 1100 = 56100!
    #[cfg(feature = "online-server")]
    {
        let payload = state.take_speedrun_submission().expect("P4 Victory must submit to leaderboard");
        assert_eq!(payload["mode"], "score");
        assert_eq!(payload["result"], "victory");
        assert_eq!(payload["reached_stage"], 4);
        assert_eq!(payload["mowers_remaining"], 5);
        assert_eq!(payload["mowers_total"], 7);
        assert_eq!(payload["team_public_score"], 55_000);
        assert_eq!(payload["raw_team_total_score"], 56_100);
        assert_eq!(payload["normalized_rank_score"], 56_100);
        assert_eq!(payload["participants"][0]["seat_score"], 1_100);
        assert_eq!(payload["stages"].as_array().unwrap().len(), 4);
    }
}

#[test]
fn score_mode_frugal_reroll_preserves_tiers_and_p3_to_p4_blocks_score_exclusives() {
    let (mut state, now) = room(&["1", "1", "27015", "1", "4e", "-", "1"]);
    assert_eq!(command(&mut state, 1, "START", now), "OK\n");
    assert_eq!(command(&mut state, 1, "LOAD 1", now), "OK\n");

    // Force round 1 Silver clean slot and pick score_frugal_reroll directly.
    let slot0 = &mut state.member_mut(1).augments[0];
    slot0.tier = 1;
    slot0.draft.slots = std::array::from_fn(|_| crate::hex_corruption::HexSlotState::clean(1));
    assert_eq!(
        command(&mut state, 1, "AUGMENT 1 1 1 1 0 0 - score_frugal_reroll haste damage", now),
        "OK\n"
    );
    assert_eq!(
        command(&mut state, 1, "AUGMENT 1 1 1 2 0 1 score_frugal_reroll score_frugal_reroll haste damage", now),
        "OK\n"
    );
    // Immediately grants 2 free reroll charges!
    assert_eq!(state.member(1).free_reroll_charges, 2);

    // Zero stage sun budget to prove free reroll succeeds even with 0 sun and does NOT advance plant_reroll_tiers!
    state.member_mut(1).stage_sun_budget = 0;
    let pr1 = command(&mut state, 1, "PLANT_REROLL 1 1 1 0", now);
    assert!(pr1.contains("STAGE_SUN 1 0 0 0 0 1\n"), "{pr1}");
    assert_eq!(state.member(1).plant_reroll_tiers, [0, 0, 0]);
    assert_eq!(state.member(1).free_reroll_charges, 1);

    // Use 2nd free charge on a hex slot -> still 0 sun spent and hex slot reroll_tier stays 0!
    let slot1 = &mut state.member_mut(1).augments[1];
    slot1.tier = 1;
    slot1.draft.slots = std::array::from_fn(|_| crate::hex_corruption::HexSlotState::clean(1));
    assert_eq!(command(&mut state, 1, "AUGMENT 1 2 1 1 0 0 - haste damage power", now), "OK\n");
    let hr = command(&mut state, 1, "AUGMENT_REROLL 1 2 2 0 rapid-fire rapid-fire rapid-fire", now);
    assert!(hr.contains("OK\n") && hr.contains("STAGE_SUN 1 0 0 0 0 0\n"), "{hr}");
    assert_eq!(state.member(1).augments[1].draft.slots[0].reroll_tier, 0);
    assert_eq!(state.member(1).free_reroll_charges, 0);

    // Next plant reroll with 0 sun MUST fail with ERR SUN now that charges are exhausted.
    assert_eq!(command(&mut state, 1, "PLANT_REROLL 1 2 1 0", now), "ERR SUN\n");

    // Pick score_sun_compound in round 3 (Gold) and test 5-step transition ledger P1 -> P2!
    let slot2 = &mut state.member_mut(1).augments[2];
    slot2.tier = 2;
    slot2.draft.slots = std::array::from_fn(|_| crate::hex_corruption::HexSlotState::clean(2));
    // The free reroll can pollute slot 0. Pick untouched slot 1 so the ledger
    // below has exactly the one supply shortage that the fixture injects.
    assert_eq!(command(&mut state, 1, "AUGMENT 1 2 1 3 1 1 damage rapid-fire damage power", now), "OK\n");
    assert_eq!(command(&mut state, 1, "AUGMENT 1 3 2 1 0 0 - score_sun_compound haste power", now), "OK\n");
    assert_eq!(command(&mut state, 1, "AUGMENT 1 3 2 2 0 1 score_sun_compound score_sun_compound haste power", now), "OK\n");
    // Also inject Silver corrupt_supply_shortage (-100) to test step 4 floor/deduction.
    state.member_mut(1).personal_corruptions.push(crate::hex_corruption::PersonalCorruptionEntry {
        id: crate::hex_corruption::CORRUPT_SUPPLY_SHORTAGE.into(),
        tier: 1,
    });
    assert_eq!(command(&mut state, 1, "PICK 1", now), "OK\n");
    assert_eq!(command(&mut state, 1, "PREP_READY 1", now), "OK\n");
    // Report P1 RECYCLE with plant_refund=200 (must be zeroed since no root_recycle held!) and wallet=1500.
    assert_eq!(command(&mut state, 1, "M 1 RECYCLE 1 200 1500", now), "OK\n");
    assert_eq!(command(&mut state, 1, "M 1 CLEAR 0", now), "OK\n");
    let clear_sync = command(&mut state, 1, "SYNC", now);
    // wallet=1500, interest=300 (20% of 1500), plant_refund=0, supply=300 (400-100), reserve=0 => total=2100!
    assert!(clear_sync.contains("SCORE_LEDGER 1 1500 300 0 300 0 2100\n"), "{clear_sync}");

    // Advance P1->P2, P2->P3, P3->P4 (stage_index = 3).
    state.advance_to_next_stage(now + Duration::from_secs(1));
    assert_eq!(state.member(1).stage_sun_budget, 2100);
    assert_eq!(state.member(1).free_reroll_charges, 2, "frugal reroll resets to 2 on P1->P2");

    state.advance_to_next_stage(now + Duration::from_secs(2));
    state.advance_to_next_stage(now + Duration::from_secs(3));
    assert_eq!(state.run.as_ref().unwrap().stage_index, 3);
    assert_eq!(state.member(1).free_reroll_charges, 2, "frugal reroll resets to 2 on P3->P4 too");
    assert_eq!(command(&mut state, 1, "LOAD 4", now + Duration::from_secs(3)), "OK\n");

    // In P3->P4 (stage_index == 3), ALL 5 Score-exclusive hexes MUST be rejected both as candidates and transmutation outputs!
    let p4_slot = &mut state.member_mut(1).augments[0];
    p4_slot.tier = 2;
    p4_slot.draft.slots = std::array::from_fn(|_| crate::hex_corruption::HexSlotState::clean(2));
    assert_eq!(
        command(&mut state, 1, "AUGMENT 4 1 2 1 0 0 - score_rush_horn haste damage", now + Duration::from_secs(3)),
        "ERR INVALID\n"
    );
    assert_eq!(
        command(&mut state, 1, "AUGMENT 4 1 2 1 0 0 - transmutation haste damage", now + Duration::from_secs(3)),
        "OK\n"
    );
    // Transmutation outputting a score-exclusive hex in P3->P4 must also be rejected!
    p4_slot_reset(&mut state, 1, 1);
    assert_eq!(
        command(&mut state, 1, "AUGMENT 4 1 1 1 0 0 - transmutation haste damage", now + Duration::from_secs(3)),
        "OK\n"
    );
    assert_eq!(
        command(&mut state, 1, "AUGMENT 4 1 1 2 0 1 transmutation transmutation haste damage 2:score_rush_horn", now + Duration::from_secs(3)),
        "ERR INVALID\n"
    );
}

fn p4_slot_reset(state: &mut RoomState, seat: usize, tier: u8) {
    let slot = &mut state.member_mut(seat).augments[0];
    slot.tier = tier;
    slot.draft = Default::default();
    slot.draft.slots = std::array::from_fn(|_| crate::hex_corruption::HexSlotState::clean(tier));
}

// Play through P3, including the client's post-CLEAR wallet report. Keep the
// final P3 revision so the first P4 request exercises cache invalidation.
fn score_p4_loading(wallet: i32, hosted: bool) -> (RoomState, Instant, u64) {
    let (mut state, mut now) = if hosted {
        let now = Instant::now();
        let settings = RoomSettings::hosted_with_mode(2, 1, true, crate::stage::GameMode::Score, "4e", "-").unwrap();
        let mut state = RoomState::new("room-id".into(), settings, now);
        state.admit(1, super::RoomAdmission::Host(super::MemberProfile {
            extensions: &[], key: "host-key", identity: "host-id", avatar: "0", name_hex: "486f7374", sunflower_trophy: 0,
        }), now).unwrap();
        (state, now)
    } else {
        room(&["2", "1", "27015", "1", "4e", "-", "1"])
    };
    assert_eq!(command(&mut state, 1, "START", now), "OK\n");
    let initial = command(&mut state, 1, "SYNC RESULTS ANIM 0", now);
    assert!(initial.find("GAME_MODE 1\n").unwrap() < initial.find("OPENING_SUN 1 ").unwrap());
    for stage in 1..=3 {
        assert_eq!(command(&mut state, 1, &format!("LOAD {stage}"), now), "OK\n");
        for i in 0..state.member(1).augments.len() {
            let tier = state.member(1).augments[i].tier;
            let skip = format!("AUGMENT {stage} {} {tier} 1 0 3 -", i + 1);
            assert_eq!(command(&mut state, 1, &skip, now), "OK\n");
        }
        for action in ["PICK", "PREP_READY"] {
            assert_eq!(command(&mut state, 1, &format!("{action} {stage}"), now), "OK\n");
        }
        assert_eq!(command(&mut state, 1, &format!("M {stage} CLEAR 0"), now), "OK\n");
        let clear = command(&mut state, 1, "SYNC RESULTS ANIM", now);
        assert!(clear.contains("RESULTS S 3500\n"), "{clear}");
        let carry = if stage == 3 { wallet } else { 100 };
        let recycle = format!("M {stage} RECYCLE {stage} 0 {carry}");
        assert_eq!(command(&mut state, 1, &recycle, now), "OK\n");
        if stage < 3 {
            now += Duration::from_millis(3500);
        }
    }
    let last = command(&mut state, 1, "SYNC RESULTS ANIM", now);
    assert!(last.contains(&format!("SCORE_LEDGER 3 {wallet} 0 0 400 0 {}\n", (wallet + 400).min(200_000))), "{last}");
    (state, now + Duration::from_millis(3500), parse_sync_rev(&last).unwrap())
}

fn assert_p4_snapshot(text: &str, phase: char, budget: i32) -> u64 {
    let mode = text.find("GAME_MODE 1\n").expect("score mode");
    let opening = text.find(&format!("OPENING_SUN 4 {budget}\n")).expect("opening budget");
    assert!(text.contains(&format!("ROOM {phase} 4 ")) && mode < opening, "{text}");
    if matches!(phase, 'L' | 'C' | 'R') {
        assert!(text.contains(&format!("STAGE_SUN 4 {budget} 0 0 0 0\n")), "{text}");
    }
    assert!(text.contains("STAGE 4 4 4 ") && !text.contains("\nWAVE ") && !text.contains("\nBOSS "), "{text}");
    assert!(text.lines().any(|line| line.starts_with("ENDLESS 4 ") && line.ends_with(" 150000")), "{text}");
    parse_sync_rev(text).unwrap()
}

#[test]
fn score_p4_wire_budgets_and_resume() {
    for (wallet, expected) in [(3600, 4000), (3601, 4001), (3650, 4050), (200_000, 200_000)] {
        for hosted in [false, true] {
            let (mut state, now, rev) = score_p4_loading(wallet, hosted);
            let full = command(&mut state, 1, &format!("SYNC RESULTS ANIM {rev}"), now);
            assert_ne!(assert_p4_snapshot(&full, 'L', expected), rev);
            if !hosted {
                // Run-RelayScoreSunTests.ps1 pipes these exact LAN bytes to RelayClient.
                println!("P4_WIRE {expected}\n{}JOINED room-id\n{full}P4_END", state.game_config.wire());
            }
            state.disconnect(1, now);
            state.admit(2, super::RoomAdmission::Resume { extensions: &[], key: "host-key" }, now).unwrap();
            let resumed = command(&mut state, 2, "SYNC RESULTS ANIM 0", now);
            assert_p4_snapshot(&resumed, 'L', expected);
        }
    }
}

#[test]
fn score_p4_reserve_caps_direct_and_transmuted_budgets() {
    for (wallet, before, after) in [(3500, 3900, 4050), (199_550, 199_950, 200_000)] {
        for (tier, choice, reward) in [(2, "reserve", ""), (1, "transmutation", " 2:reserve")] {
            let (mut state, now, _) = score_p4_loading(wallet, false);
            assert_eq!(command(&mut state, 1, "LOAD 4", now), "OK\n");
            p4_slot_reset(&mut state, 1, tier);
            let offer = format!("AUGMENT 4 1 {tier} 1 0 0 - {choice} haste damage");
            assert_eq!(command(&mut state, 1, &offer, now), "OK\n");
            let rev = assert_p4_snapshot(&command(&mut state, 1, "SYNC", now), 'C', before);
            let pick = format!("AUGMENT 4 1 {tier} 2 0 1 {choice} {choice} haste damage{reward}");
            assert_eq!(command(&mut state, 1, &pick, now), "OK\n");
            assert_eq!(state.member(1).stage_sun_budget, after);
            let full = command(&mut state, 1, &format!("SYNC {rev}"), now);
            assert_ne!(assert_p4_snapshot(&full, 'C', after), rev);
        }
    }
}

#[test]
fn score_p4_phase_changes_and_endless_clock() {
    let (mut state, mut now, mut rev) = score_p4_loading(3650, true);
    for (phase, action) in [('L', ""), ('C', "LOAD 4"), ('R', "PICK 4"), ('P', "PREP_READY 4")] {
        if phase == 'R' {
            let tier = state.member(1).augments[0].tier;
            assert_eq!(command(&mut state, 1, &format!("AUGMENT 4 1 {tier} 1 0 3 -"), now), "OK\n");
        }
        if !action.is_empty() {
            assert_eq!(command(&mut state, 1, action, now), "OK\n");
        }
        let full = command(&mut state, 1, &format!("SYNC RESULTS ANIM {rev}"), now);
        let next = assert_p4_snapshot(&full, phase, 4050);
        assert_ne!(next, rev);
        rev = next;
        now += Duration::from_secs(1);
        let compact = command(&mut state, 1, &format!("SYNC RESULTS ANIM {rev}"), now);
        let remaining = if phase == 'P' { 149_000 } else { 150_000 };
        assert_eq!(compact, format!("SYNC_OK {rev} E {remaining}\n"));
    }
    for _ in 0..37 {
        now += Duration::from_secs(4);
        assert_eq!(command(&mut state, 1, "PING", now), "PONG\n");
    }
    let end = command(&mut state, 1, &format!("SYNC RESULTS ANIM {rev}"), now + Duration::from_secs(1));
    assert!(end.contains("ROOM F 4 ") && end.contains("RESULTS V "), "{end}");
    assert!(end.lines().any(|line| line.starts_with("ENDLESS 4 ") && line.ends_with(" 0")), "{end}");
    assert_ne!(parse_sync_rev(&end).unwrap(), rev);
}

#[test]
fn pact_transmutation_replicates_once_to_both_seats_and_viewer() {
    let now = Instant::now();
    let settings = RoomSettings::hosted_with_mode(2, 1, true, crate::stage::GameMode::Score, "53636f7265", "-").unwrap();
    let mut state = RoomState::new("room-id".into(), settings, now);
    #[cfg(feature = "online-server")]
    {
        state.speedrun.enabled = true;
    }
    state.admit(1, super::RoomAdmission::Host(super::MemberProfile {
        extensions: &[], key: "k1", identity: "id1", avatar: "0", name_hex: "5031", sunflower_trophy: 0,
    }), now).unwrap();
    state.admit(2, super::RoomAdmission::Join {
        profile: super::MemberProfile {
            extensions: &[], key: "k2", identity: "id2", avatar: "0", name_hex: "5032", sunflower_trophy: 0,
        },
        password_hex: "-",
    }, now).unwrap();
    watch_room(&mut state, 3, "obs-key", "obs-id", "-", now).unwrap();
    #[cfg(feature = "online-server")]
    {
        state.set_leaderboard(1, Some("lb-tok-1".into()), true);
    }
    assert_eq!(command(&mut state, 2, "READY 1", now), "OK\n");
    assert_eq!(command(&mut state, 1, "START", now), "OK\n");
    assert_eq!(command(&mut state, 1, "SYNC RESULTS ANIM", now).contains("GAME_MODE 1\n"), true);
    assert_eq!(command(&mut state, 2, "SYNC RESULTS ANIM", now).contains("GAME_MODE 1\n"), true);
    assert_eq!(command(&mut state, 1, "LOAD 1", now), "OK\n");
    assert_eq!(command(&mut state, 2, "LOAD 1", now), "OK\n");


    for c in 1..=3 { command(&mut state,c,"CHAT SYNC",now); }
    let draft=&mut state.member_mut(1).augments[0];
    draft.tier=1;
    draft.draft.slots=std::array::from_fn(|_|crate::hex_corruption::HexSlotState::clean(1));
    draft.draft.slots[0]=crate::hex_corruption::HexSlotState{
        frame_state:crate::hex_corruption::HexSlotFrameState::PactLocked,
        next_reroll_guarantee: Default::default(),
        effective_tier:2,promotion_steps:1,pollution_id:Some("corrupt_hp".into()),reroll_tier:0,
    };
    assert_eq!(command(&mut state,1,"AUGMENT 1 1 1 1 0 0 - transmutation haste damage",now),"OK\n");
    for _ in 0..2 {
        assert_eq!(command(&mut state,1,"AUGMENT 1 1 1 2 0 1 transmutation transmutation haste damage 3:reserve",now),"OK\n");
    }
    assert_eq!(state.run.as_ref().unwrap().team_pact_stats.len(),1);
    for seat in 1..=2 {
        assert!(state.member(seat).personal_corruptions.is_empty());
        assert_eq!(state.corruption_config().resolve(&state.member(seat).personal_corruptions).stats[0],28);
    }
    for c in 1..=3 {
        let reply=command(&mut state,c,"SYNC",now);
        assert_eq!(reply.matches(" pact 2:corrupt_hp ").count(),1,"{reply}");
        assert!(!command(&mut state,c,"SYNC",now).contains(" pact "));
    }
}

#[test]
fn silver_vote_skips_exhausted_pool_without_blocking_draft() {
    let (mut room, now) = room(&["2", "0", "27015", "-", "-"]);
    start(&mut room, now, &[]);
    room.run.as_mut().unwrap().stages = crate::stage::stages_for_difficulty(crate::stage::Difficulty::Fast).to_vec();
    room.advance_to_next_stage(now);
    room.advance_to_next_stage(now);
    assert_eq!(command(&mut room, 1, "LOAD 3", now), "OK\n");
    for slot in &mut room.member_mut(1).augments {
        slot.draft.status = 3;
    }
    for id in crate::hex_corruption::NUMERIC_AFFIXES_COMMON {
        for _ in 0..3 {
            room.member_mut(1).personal_corruptions.push(crate::hex_corruption::PersonalCorruptionEntry { id: id.into(), tier: 3 });
        }
    }
    assert_eq!(command(&mut room, 1, "ENEMY_HEX_READY 3", now), "OK\n");
    assert!(!room.enemy_hex_blocks_pick());
    assert!(command(&mut room,1,"SYNC",now).contains("ENEMY_HEX_NODE 3 0 0"));
}

fn parse_sync_rev(reply: &str) -> Option<u64> {
    reply
        .lines()
        .find_map(|line| line.strip_prefix("SYNC_REV "))
        .and_then(|v| v.parse::<u64>().ok())
}

#[test]
fn sync_rev_short_circuit_and_discrete_change_invalidation() {
    let (mut state, now) = room(&["2", "1", "27015", "1", "4e", "-"]);
    state.handshake_v4(2, false, "host-secret", &["JOIN", ROOM_HANDSHAKE_VERSION, "room-id", "guest-key", "guest-id", "1", "4775657374", "-", "0"], now).unwrap();
    watch_room(&mut state, 3, "obs-key", "obs-id", "-", now).unwrap();
    for c in [1, 2, 3] {
        command(&mut state, c, "CHAT SYNC", now);
    }

    // Legacy no-arg SYNC returns full snapshot + rev=1; follow-up SYNC 1 short-circuits.
    let r1 = command(&mut state, 1, "SYNC", now);
    assert!(r1.contains("ROOM W ") && r1.contains("STATE "));
    let rev1 = parse_sync_rev(&r1).expect("SYNC_REV present");
    assert_eq!(rev1, 1);
    assert_eq!(command(&mut state, 1, &format!("SYNC {rev1}"), now), format!("SYNC_OK {rev1}\n"));

    // SYNC 0 always forces a full snapshot and advances rev.
    let r2 = command(&mut state, 1, "SYNC 0", now);
    assert!(r2.contains("ROOM W "));
    let rev2 = parse_sync_rev(&r2).unwrap();
    assert_eq!(rev2, 2);
    assert_eq!(command(&mut state, 1, &format!("SYNC {rev2}"), now), format!("SYNC_OK {rev2}\n"));

    // Observer also gets SYNC_REV and short-circuits cleanly.
    let obs1 = command(&mut state, 3, "SYNC 0", now);
    assert!(obs1.contains("WATCH_SELF 1") && obs1.ends_with("OK\n"));
    let orev = parse_sync_rev(&obs1).unwrap();
    assert_eq!(command(&mut state, 3, &format!("SYNC {orev}"), now), format!("SYNC_OK {orev}\n"));

    // Discrete state change (READY 1) invalidates cached baseline.
    assert_eq!(command(&mut state, 2, "READY 1", now), "OK\n");
    let r3 = command(&mut state, 1, &format!("SYNC {rev2}"), now);
    assert!(r3.contains("MEMBER 2 ") && r3.contains("ROOM W "));
    let rev3 = parse_sync_rev(&r3).unwrap();
    assert_eq!(rev3, 3);
    assert_eq!(command(&mut state, 1, &format!("SYNC {rev3}"), now), format!("SYNC_OK {rev3}\n"));

    // Chat message is one-shot drained: bypasses short-circuit and is never cached as steady-state.
    assert_eq!(command(&mut state, 2, "CHAT text 6869", now), "CHAT_OK text\n");
    let r_chat = command(&mut state, 1, &format!("SYNC {rev3}"), now);
    assert!(r_chat.contains("CHAT_MSG "), "{r_chat}");
    let rev_chat = parse_sync_rev(&r_chat).unwrap();
    // Next beat after one-shot must rebuild clean steady-state baseline (not short-circuit on rev_chat).
    let r_clean = command(&mut state, 1, &format!("SYNC {rev_chat}"), now);
    assert!(r_clean.contains("ROOM W ") && !r_clean.contains("CHAT_MSG "));
    let rev_clean = parse_sync_rev(&r_clean).unwrap();
    assert_eq!(command(&mut state, 1, &format!("SYNC {rev_clean}"), now), format!("SYNC_OK {rev_clean}\n"));
}

#[test]
fn sync_consecutive_identical_oneshot_events_never_swallowed() {
    let (mut state, now) = room(&["2", "1", "27015", "1", "4e", "-"]);
    state.handshake_v4(2, false, "host-secret", &["JOIN", ROOM_HANDSHAKE_VERSION, "room-id", "guest-key", "guest-id", "1", "4775657374", "-", "0"], now).unwrap();
    assert_eq!(command(&mut state, 2, "READY 1", now), "OK\n");
    assert_eq!(command(&mut state, 1, "START", now), "OK\n");
    for c in [1, 2] {
        assert_eq!(command(&mut state, c, "LOAD 1", now), "OK\n");
    }
    for c in [1, 2] {
        for slot in &mut state.member_mut(c as usize).augments {
            slot.draft.status = 3;
        }
        assert_eq!(command(&mut state, c, "PICK 1", now), "OK\n");
    }

    // Establish clean steady-state short-circuit on seat 2.
    let s0 = command(&mut state, 2, "SYNC RESULTS ANIM 0", now);
    let rev0 = parse_sync_rev(&s0).unwrap();
    assert_eq!(command(&mut state, 2, &format!("SYNC RESULTS ANIM {rev0}"), now), format!("SYNC_OK {rev0}\n"));

    // Beat 1: Seat 1 sends a zombie breach to seat 2.
    let breach1 = command(
        &mut state,
        1,
        "M 1 BREACH 1 4 2 38 12 0 0 0 0 0 ELEMENT 0 0 0 0 0 0 0 -1 -1 0 0 0 0 0",
        now,
    );
    assert_eq!(breach1, "BREACHED 1\n");
    let s1 = command(&mut state, 2, &format!("SYNC RESULTS ANIM {rev0}"), now);
    assert!(s1.contains("ZOMBIE 1 1 4 2 38"), "beat 1 delivery missing: {s1}");
    let rev1 = parse_sync_rev(&s1).unwrap();
    assert_eq!(command(&mut state, 2, "M 1 ACKZ 1 1", now), "OK\n");

    // Beat 2: Seat 1 immediately sends an identical-parameter zombie breach (#2).
    let breach2 = command(
        &mut state,
        1,
        "M 1 BREACH 2 4 2 38 12 0 0 0 0 0 ELEMENT 0 0 0 0 0 0 0 -1 -1 0 0 0 0 0",
        now,
    );
    assert_eq!(breach2, "BREACHED 2\n");
    let s2 = command(&mut state, 2, &format!("SYNC RESULTS ANIM {rev1}"), now);
    assert!(s2.contains("ZOMBIE 1 2 4 2 38"), "beat 2 delivery swallowed: {s2}");
    let rev2 = parse_sync_rev(&s2).unwrap();
    assert_eq!(command(&mut state, 2, "M 1 ACKZ 1 2", now), "OK\n");

    // Beat 3: No pending one-shot -> rebuilds clean steady-state baseline (full snapshot).
    let s3 = command(&mut state, 2, &format!("SYNC RESULTS ANIM {rev2}"), now);
    assert!(s3.contains("ROOM P ") && !s3.contains("ZOMBIE "));
    let rev3 = parse_sync_rev(&s3).unwrap();

    // Beat 4: Enters steady-state short-circuit cleanly.
    assert_eq!(command(&mut state, 2, &format!("SYNC RESULTS ANIM {rev3}"), now), format!("SYNC_OK {rev3}\n"));
}

#[test]
fn sync_dynamic_clocks_short_circuit_and_expiry_invalidates() {
    let now = Instant::now();
    let cfg = crate::game_config::GameConfig::empty();
    let settings = RoomSettings::parse(&["2", "1", "27015", "1", "53636f7265", "-", "1"]).unwrap();
    let mut state = RoomState::with_game_config("score-room".into(), settings, now, cfg);
    state.admit(1, super::RoomAdmission::Host(super::MemberProfile {
        extensions: &[], key: "k1", identity: "id1", avatar: "0", name_hex: "5031", sunflower_trophy: 0,
    }), now).unwrap();
    state.admit(2, super::RoomAdmission::Join {
        profile: super::MemberProfile {
            extensions: &[], key: "k2", identity: "id2", avatar: "0", name_hex: "5032", sunflower_trophy: 0,
        },
        password_hex: "-",
    }, now).unwrap();
    assert_eq!(command(&mut state, 2, "READY 1", now), "OK\n");
    assert_eq!(command(&mut state, 1, "START", now), "OK\n");
    for c in [1, 2] {
        assert_eq!(command(&mut state, c, "LOAD 1", now), "OK\n");
    }
    for c in [1, 2] {
        for slot in &mut state.member_mut(c as usize).augments {
            slot.draft.status = 3;
        }
        assert_eq!(command(&mut state, c, "PICK 1", now), "OK\n");
    }
    for c in [1, 2] {
        assert_eq!(command(&mut state, c, "PREP_READY 1", now), "OK\n");
    }

    // Trigger a 15s rush capsule in Score mode.
    let rush = command(&mut state, 1, "M 1 RUSH_WAVE 1 1 5000", now);
    assert!(rush.starts_with("RUSHED 1 "), "{rush}");

    let s1 = command(&mut state, 1, "SYNC RESULTS ANIM 0", now);
    assert!(s1.contains("RUSH_STATE 1 "), "{s1}");
    let rev1 = parse_sync_rev(&s1).unwrap();

    // 50ms later: capsule remaining_ms ticked down -> still short-circuits with compact `R <ms>`!
    let t2 = now + Duration::from_millis(50);
    let s2 = command(&mut state, 1, &format!("SYNC RESULTS ANIM {rev1}"), t2);
    assert!(s2.starts_with(&format!("SYNC_OK {rev1} R ")), "expected compact R clock: {s2}");
    assert!(s2.len() <= 40, "compact SYNC_OK too large: {s2}");

    // Advance 16s in heartbeat-safe steps so the 15s rush capsule expires without disconnecting.
    for sec in [4u64, 8, 12] {
        let ts = now + Duration::from_secs(sec);
        assert_eq!(command(&mut state, 1, "PING", ts), "PONG\n");
        assert_eq!(command(&mut state, 2, "PING", ts), "PONG\n");
    }
    let t3 = now + Duration::from_secs(16);
    assert_eq!(command(&mut state, 2, "PING", t3), "PONG\n");
    let s3 = command(&mut state, 1, &format!("SYNC RESULTS ANIM {rev1}"), t3);
    assert!(s3.contains("RUSH_STATE 1 100 0\n"), "expected full snapshot on capsule expiry: {s3}");
}

#[test]
fn sync_bandwidth_four_scenarios_benchmark() {
    #[derive(Default)]
    struct BenchRow {
        name: &'static str,
        raw_before: usize,
        raw_after: usize,
        ws_before: usize,
        ws_after: usize,
        hits: usize,
        ticks: usize,
    }

    fn ws_frame_len(text: &str) -> usize {
        serde_json::json!({ "type": "command", "text": text }).to_string().len()
    }

    fn run_loop(
        name: &'static str,
        mut step_before: impl FnMut(usize, Instant) -> String,
        mut step_after: impl FnMut(usize, Instant, u64) -> String,
    ) -> BenchRow {
        let base = Instant::now();
        let mut row = BenchRow { name, ticks: 1200, ..Default::default() };
        let mut rev = 0u64;
        for i in 0..1200 {
            let t = base + Duration::from_millis((i as u64) * 50);
            let full = step_before(i, t);
            row.raw_before += full.len();
            row.ws_before += ws_frame_len(&full);

            let opt = step_after(i, t, rev);
            if opt.starts_with("SYNC_OK ") {
                row.hits += 1;
            } else if let Some(r) = parse_sync_rev(&opt) {
                rev = r;
            }
            row.raw_after += opt.len();
            row.ws_after += ws_frame_len(&opt);
        }
        row
    }

    let make_hosted_2p = |mode: u8, difficulty: u8, now: Instant| -> RoomState {
        let cfg = crate::game_config::GameConfig::empty();
        let mut settings = RoomSettings::hosted(2, difficulty, "42656e6368", "-").unwrap();
        settings.game_mode = if mode == 1 { crate::stage::GameMode::Score } else { crate::stage::GameMode::Race };
        let mut state = RoomState::with_game_config("benchroom00000000000000000000001".into(), settings, now, cfg);
        state.admit(1, super::RoomAdmission::Host(super::MemberProfile {
            extensions: &[], key: "k1", identity: "id1", avatar: "0", name_hex: "506c6179657231", sunflower_trophy: 0,
        }), now).unwrap();
        state.admit(2, super::RoomAdmission::Join {
            profile: super::MemberProfile {
                extensions: &[], key: "k2", identity: "id2", avatar: "1", name_hex: "506c6179657232", sunflower_trophy: 0,
            },
            password_hex: "-",
        }, now).unwrap();
        state
    };

    let enter_playing = |state: &mut RoomState, now: Instant, score_mode: bool| {
        assert_eq!(command(state, 2, "READY 1", now), "OK\n");
        assert_eq!(command(state, 1, "START", now), "OK\n");
        for c in [1, 2] {
            assert_eq!(command(state, c, "LOAD 1", now), "OK\n");
        }
        for c in [1, 2] {
            let _ = command(state, c, "LOADOUT_PREVIEW 1 10 0,1,2,3,4,5,6,7,8,9 0,49,1,49,2,49,3,49,4,49,5,49,6,49,7,49,8,49,9,49", now);
            for slot in &mut state.member_mut(c as usize).augments {
                slot.draft.status = 3;
            }
            assert_eq!(command(state, c, "PICK 1", now), "OK\n");
        }
        if score_mode {
            for c in [1, 2] {
                assert_eq!(command(state, c, "PREP_READY 1", now), "OK\n");
            }
        }
    };

    let t0 = Instant::now();

    // Scenario 1: Waiting room idle
    let mut s1_before = make_hosted_2p(0, 1, t0);
    let mut s1_after = make_hosted_2p(0, 1, t0);
    let r1 = run_loop(
        "1_waiting_idle",
        |_, t| {
            let _ = command(&mut s1_before, 2, "PING", t);
            command(&mut s1_before, 1, "SYNC RESULTS ANIM", t)
        },
        |_, t, rev| {
            let _ = command(&mut s1_after, 2, "PING", t);
            command(&mut s1_after, 1, &format!("SYNC RESULTS ANIM {rev}"), t)
        },
    );

    // Scenario 2: Race mode combat (routine progress/kill report every 3s = 60 ticks)
    let mut s2_before = make_hosted_2p(0, 1, t0);
    let mut s2_after = make_hosted_2p(0, 1, t0);
    enter_playing(&mut s2_before, t0, false);
    enter_playing(&mut s2_after, t0, false);
    let mut k2_b = 0u64;
    let mut k2_a = 0u64;
    let r2 = run_loop(
        "2_race_combat_3s",
        |i, t| {
            let _ = command(&mut s2_before, 2, "PING", t);
            if i > 0 && i % 60 == 0 {
                k2_b += 1;
                let _ = command(&mut s2_before, 1, &format!("M 1 KILL {k2_b} 4"), t);
            }
            command(&mut s2_before, 1, "SYNC RESULTS ANIM", t)
        },
        |i, t, rev| {
            let _ = command(&mut s2_after, 2, "PING", t);
            if i > 0 && i % 60 == 0 {
                k2_a += 1;
                let _ = command(&mut s2_after, 1, &format!("M 1 KILL {k2_a} 4"), t);
            }
            command(&mut s2_after, 1, &format!("SYNC RESULTS ANIM {rev}"), t)
        },
    );

    // Scenario 3: Score mode combat (15s rush timer active + kill score update every 2s = 40 ticks)
    let mut s3_before = make_hosted_2p(1, 1, t0);
    let mut s3_after = make_hosted_2p(1, 1, t0);
    enter_playing(&mut s3_before, t0, true);
    enter_playing(&mut s3_after, t0, true);
    let mut rush3_b = 0u64;
    let mut rush3_a = 0u64;
    let mut sk3_b = 0u64;
    let mut sk3_a = 0u64;
    let r3 = run_loop(
        "3_score_combat_rush_2s",
        |i, t| {
            let _ = command(&mut s3_before, 2, "PING", t);
            if i % 300 == 0 {
                rush3_b += 1;
                let _ = command(&mut s3_before, 1, &format!("M 1 RUSH_WAVE {rush3_b} {rush3_b} 5000"), t);
            }
            if i > 0 && i % 40 == 0 {
                sk3_b += 1;
                let _ = command(&mut s3_before, 1, &format!("M 1 SCORE_KILL {sk3_b} 100"), t);
            }
            command(&mut s3_before, 1, "SYNC RESULTS ANIM", t)
        },
        |i, t, rev| {
            let _ = command(&mut s3_after, 2, "PING", t);
            if i % 300 == 0 {
                rush3_a += 1;
                let _ = command(&mut s3_after, 1, &format!("M 1 RUSH_WAVE {rush3_a} {rush3_a} 5000"), t);
            }
            if i > 0 && i % 40 == 0 {
                sk3_a += 1;
                let _ = command(&mut s3_after, 1, &format!("M 1 SCORE_KILL {sk3_a} 100"), t);
            }
            command(&mut s3_after, 1, &format!("SYNC RESULTS ANIM {rev}"), t)
        },
    );

    // Scenario 4: Zomboss active boss fight (final stage, action_remaining_ms ticking continuously)
    let enter_boss = |state: &mut RoomState, now: Instant| {
        assert_eq!(command(state, 2, "READY 1", now), "OK\n");
        assert_eq!(command(state, 1, "START", now), "OK\n");
        let last_idx = state.run.as_ref().unwrap().stages.len() - 1;
        while state.run.as_ref().unwrap().stage_index < last_idx {
            state.advance_to_next_stage(now);
        }
        let mid = state.match_id;
        for c in [1, 2] {
            assert_eq!(command(state, c, &format!("LOAD {mid}"), now), "OK\n");
        }
        for c in [1, 2] {
            let _ = command(state, c, &format!("LOADOUT_PREVIEW {mid} 10 0,1,2,3,4,5,6,7,8,9 0,49,1,49,2,49,3,49,4,49,5,49,6,49,7,49,8,49,9,49"), now);
            for slot in &mut state.member_mut(c as usize).augments {
                slot.draft.status = 3;
            }
        }
        if state.enemy_hex_blocks_pick() {
            for c in [1, 2] {
                assert_eq!(command(state, c, &format!("ENEMY_HEX_READY {mid}"), now), "OK\n");
            }
            let cand = state.run.as_ref().unwrap().enemy_hex_vote.as_ref().unwrap().candidates[0];
            for c in [1, 2] {
                assert_eq!(command(state, c, &format!("ENEMY_HEX_VOTE_CAST {mid} {cand}"), now), "OK\n");
            }
        }
        for c in [1, 2] {
            assert_eq!(command(state, c, &format!("PICK {mid}"), now), "OK\n");
        }
        assert!(state.run.as_ref().unwrap().boss.is_some(), "boss must be active on final stage");
        mid
    };
    let mut s4_before = make_hosted_2p(0, 0, t0);
    let mut s4_after = make_hosted_2p(0, 0, t0);
    let mid4_b = enter_boss(&mut s4_before, t0);
    let mid4_a = enter_boss(&mut s4_after, t0);
    let mut dmg4_b = 0u64;
    let mut dmg4_a = 0u64;
    let r4 = run_loop(
        "4_boss_zomboss_active",
        |i, t| {
            let _ = command(&mut s4_before, 2, "PING", t);
            if i > 0 && i % 40 == 0 {
                dmg4_b += 1;
                let _ = command(&mut s4_before, 1, &format!("M {mid4_b} BOSS_DMG {dmg4_b} 100 0"), t);
            }
            command(&mut s4_before, 1, "SYNC RESULTS ANIM", t)
        },
        |i, t, rev| {
            let _ = command(&mut s4_after, 2, "PING", t);
            if i > 0 && i % 40 == 0 {
                dmg4_a += 1;
                let _ = command(&mut s4_after, 1, &format!("M {mid4_a} BOSS_DMG {dmg4_a} 100 0"), t);
            }
            command(&mut s4_after, 1, &format!("SYNC RESULTS ANIM {rev}"), t)
        },
    );

    println!("\n=== BATCH 4 /game SYNC BANDWIDTH BENCHMARK (60s @ 20Hz = 1200 SYNCs) ===");
    for r in [&r1, &r2, &r3, &r4] {
        let hit_pct = (r.hits as f64) * 100.0 / (r.ticks as f64);
        let raw_bps_b = (r.raw_before as f64) / 60.0;
        let raw_bps_a = (r.raw_after as f64) / 60.0;
        let ws_bps_b = (r.ws_before as f64) / 60.0;
        let ws_bps_a = (r.ws_after as f64) / 60.0;
        let save_ws = (1.0 - ws_bps_a / ws_bps_b) * 100.0;
        let mbps_120_b = ws_bps_b * 120.0 * 8.0 / 1_000_000.0;
        let mbps_120_a = ws_bps_a * 120.0 * 8.0 / 1_000_000.0;
        println!(
            "BENCH {} | raw_total={}->{} | raw_Bps={:.1}->{:.1} | ws_total={}->{} | ws_Bps={:.1}->{:.1} | avg_ws={:.1}->{:.1} | hits={}/{} ({:.2}%) | save={:.2}% | 120p_Mbps={:.3}->{:.3}",
            r.name,
            r.raw_before, r.raw_after,
            raw_bps_b, raw_bps_a,
            r.ws_before, r.ws_after,
            ws_bps_b, ws_bps_a,
            (r.ws_before as f64) / (r.ticks as f64),
            (r.ws_after as f64) / (r.ticks as f64),
            r.hits, r.ticks, hit_pct, save_ws,
            mbps_120_b, mbps_120_a
        );
        assert!(r.hits > 1000, "{} hit rate too low: {}/{}", r.name, r.hits, r.ticks);
        assert!(r.ws_after * 4 < r.ws_before, "{} did not achieve >=75% reduction", r.name);
    }
}

#[test]
fn sunflower_trophy_lan_v45_lifecycle_and_coop_sync() {
    let now = Instant::now();
    let settings = RoomSettings::parse(&["2", "1", "27015", "-", "-"]).unwrap();
    let mut room = RoomState::new("room-sf".into(), settings, now);

    // Invalid trophy (>= 3) rejected on HOST, JOIN, WATCH
    assert_eq!(
        room.handshake_v4(
            1,
            true,
            "host-secret",
            &["HOST", ROOM_HANDSHAKE_VERSION, "room-sf", "host-secret", "host-key", "host-id", "0", "486f7374", "3"],
            now,
        ),
        Err("INVALID")
    );
    room.handshake_v4(
        1,
        true,
        "host-secret",
        &["HOST", ROOM_HANDSHAKE_VERSION, "room-sf", "host-secret", "host-key", "host-id", "0", "486f7374", "2"],
        now,
    )
    .unwrap();
    assert_eq!(
        room.handshake_v4(
            2,
            false,
            "host-secret",
            &["JOIN", ROOM_HANDSHAKE_VERSION, "room-sf", "guest-key", "guest-id", "1", "4775657374", "-", "3"],
            now,
        ),
        Err("INVALID")
    );
    room.handshake_v4(
        2,
        false,
        "host-secret",
        &["JOIN", ROOM_HANDSHAKE_VERSION, "room-sf", "guest-key", "guest-id", "1", "4775657374", "-", "1"],
        now,
    )
    .unwrap();
    assert_eq!(
        room.handshake_v4(
            3,
            false,
            "host-secret",
            &["WATCH", ROOM_HANDSHAKE_VERSION, "room-sf", "obs-key", "obs-id", "2", "4f6273", "-", "4"],
            now,
        ),
        Err("INVALID")
    );
    room.handshake_v4(
        3,
        false,
        "host-secret",
        &["WATCH", ROOM_HANDSHAKE_VERSION, "room-sf", "obs-key", "obs-id", "2", "4f6273", "-", "2"],
        now,
    )
    .unwrap();

    for c in [1, 2, 3] {
        assert_eq!(command(&mut room, c, "COOP_CAP 1 2", now), "COOP_CAPABLE 1 2\n");
    }
    let sync0 = command(&mut room, 1, "SYNC", now);
    assert!(sync0.contains("MEMBER 1 1 1 0 0 486f7374 TROPHY 2 SEAT_MODIFIERS "), "sync0={sync0}");
    assert!(sync0.contains("MEMBER 2 2 1 0 1 4775657374 TROPHY 1 SEAT_MODIFIERS "), "sync0={sync0}");
    assert!(sync0.contains("COOP_SEAT 1 1 0 0 0 0 - TROPHY 0\n"), "sync0={sync0}");

    // Seat swap preserves sunflower_trophy
    assert_eq!(command(&mut room, 1, "SWAP 2 2", now), "OK\n");
    assert_eq!(command(&mut room, 2, "SWAPREPLY 1 1", now), "OK\n");
    let sync_swapped = command(&mut room, 1, "SYNC", now);
    assert!(sync_swapped.contains("MEMBER 1 2 1 0 1 4775657374 TROPHY 1 SEAT_MODIFIERS "), "swapped={sync_swapped}");
    assert!(sync_swapped.contains("MEMBER 2 1 1 0 0 486f7374 TROPHY 2 SEAT_MODIFIERS "), "swapped={sync_swapped}");

    // Observer (tier 2) requests 2P coop on seat 1 (member 2, tier 1) -> inherits TROPHY 2
    assert_eq!(command(&mut room, 3, "COOP_INVITE 1 2", now), "OK\n");
    assert_eq!(command(&mut room, 2, "COOP_REPLY 1 3", now), "OK\n");
    let sync_coop = command(&mut room, 1, "SYNC", now);
    assert!(sync_coop.contains("COOP_SEAT 1 1 3 1 0 2 4f6273 TROPHY 2\n"), "coop={sync_coop}");

    // Reconnect preserves both member & partner sunflower_trophy
    room.disconnect(3, now);
    room.handshake_v4(4, false, "host-secret", &["RESUME", ROOM_HANDSHAKE_VERSION, "room-sf", "obs-key"], now).unwrap();
    assert_eq!(command(&mut room, 4, "COOP_CAP 1 2", now), "COOP_CAPABLE 1 2\n");
    let sync_resumed = command(&mut room, 1, "SYNC", now);
    assert!(sync_resumed.contains("COOP_SEAT 1 1 3 1 0 2 4f6273 TROPHY 2\n"), "resumed={sync_resumed}");

    // Departed 2P emits TROPHY 0
    room.member_mut(1).partner.as_mut().unwrap().coop_departed = true;
    let sync_dep = command(&mut room, 1, "SYNC", now);
    assert!(sync_dep.contains("COOP_SEAT 1 1 3 1 0 2 4f6273 TROPHY 0\n"), "departed={sync_dep}");

    // Online hosted room (port == None): COOP_SEAT emits TROPHY <0..2> before <qq_tok> <qq_rev> (both with and without QQ avatar)
    let hosted_settings = RoomSettings::hosted(2, 1, "4f6e6c696e65", "-").unwrap();
    let mut online = RoomState::new("online-sf".into(), hosted_settings, now);
    online.admit(1, super::RoomAdmission::Host(super::MemberProfile {
        extensions: &[], key: "hk", identity: "hi", avatar: "0", name_hex: "486f7374", sunflower_trophy: 1,
    }), now).unwrap();
    online.admit(2, super::RoomAdmission::Join {
        profile: super::MemberProfile {
            extensions: &[], key: "pk", identity: "pi", avatar: "1", name_hex: "5032", sunflower_trophy: 2,
        },
        password_hex: "-",
    }, now).unwrap();
    for c in [1, 2] {
        assert_eq!(command(&mut online, c, "COOP_CAP 1 2", now), "COOP_CAPABLE 1 2\n");
    }
    let online_empty_coop = command(&mut online, 1, "SYNC", now);
    assert!(online_empty_coop.contains("COOP_SEAT 1 1 0 0 0 0 - TROPHY 0 - 0\n"), "empty={online_empty_coop}");

    assert_eq!(command(&mut online, 1, "COOP_INVITE 2 2", now), "OK\n");
    assert_eq!(command(&mut online, 2, "COOP_REPLY 1 1", now), "OK\n");
    let online_no_qq = command(&mut online, 1, "SYNC", now);
    assert!(online_no_qq.contains("COOP_SEAT 1 1 2 1 0 1 5032 TROPHY 2 - 0\n"), "no_qq={online_no_qq}");

    let p = online.member_mut(1).partner.as_mut().unwrap();
    p.avatar_token = Some("qqtok123".into());
    p.avatar_rev = 7;
    let online_with_qq = command(&mut online, 1, "SYNC", now);
    assert!(online_with_qq.contains("COOP_SEAT 1 1 2 1 0 1 5032 TROPHY 2 qqtok123 7\n"), "with_qq={online_with_qq}");

    online.member_mut(1).partner.as_mut().unwrap().coop_departed = true;
    let online_dep_qq = command(&mut online, 1, "SYNC", now);
    assert!(online_dep_qq.contains("COOP_SEAT 1 1 2 1 0 1 5032 TROPHY 0 qqtok123 7\n"), "dep_qq={online_dep_qq}");
}

#[cfg(feature = "online-server")]
#[test]
fn online_observer_full_lifecycle_attendance_and_write_rejection() {
    let (mut state, now) = two_coop_lawns();
    // Admit an external observer (connection 88).
    let room_id = state.id.clone();
    state
        .handshake_v4(
            88,
            false,
            "host-secret",
            &["WATCH", ROOM_HANDSHAKE_VERSION, &room_id, "obs-key-88", "obs-id-88", "0", "4f6273", "-", "0"],
            now,
        )
        .unwrap();

    let check_observer_present = |state: &RoomState, expected_match: u64, label: &str| {
        let (mid, players) = state
            .spectate_attendance()
            .unwrap_or_else(|| panic!("spectate_attendance must be Some in {label}"));
        assert_eq!(mid, expected_match, "match_id mismatch in {label}");
        assert_eq!(players[super::PLAYER_SEATS], Some(88), "observer must be present in {label}");
    };

    // Loading -> Choosing -> Prep -> Playing -> StageClear -> Stage 2 Choosing -> Playing
    let m1 = state.match_id;
    state.phase = Phase::Loading {
        remaining: Duration::from_secs(10),
        last_tick: now,
    };
    check_observer_present(&state, m1, "Stage 1 Loading");

    state.phase = Phase::Choosing;
    check_observer_present(&state, m1, "Stage 1 Choosing");
    let sync_c = command(&mut state, 88, "SYNC", now);
    assert!(sync_c.contains("WATCH_SELF 1\n") && sync_c.contains("STAGE ") && sync_c.contains("STATE "), "{sync_c}");
    assert_eq!(command(&mut state, 88, "PICK 1", now), "ERR WATCH_ROLE\n");
    assert_eq!(command(&mut state, 88, "AUGMENT 1 1 1 1 0 1 haste haste power damage", now), "ERR WATCH_ROLE\n");
    assert_eq!(command(&mut state, 88, "ENEMY_HEX_VOTE 1 0", now), "ERR WATCH_ROLE\n");

    state.phase = Phase::Prep;
    check_observer_present(&state, m1, "Stage 1 Prep");
    assert_eq!(command(&mut state, 88, "PREP_READY 1", now), "ERR WATCH_ROLE\n");

    state.phase = Phase::Playing;
    check_observer_present(&state, m1, "Stage 1 Playing");
    assert_eq!(command(&mut state, 88, "M 1 GIFT 1 1", now), "ERR WATCH_ROLE\n");

    state.phase = Phase::Finished {
        until: now + Duration::from_secs(5),
        result: 'V',
    };
    check_observer_present(&state, m1, "Stage 1 StageClear");

    // Cross-stage to Stage 2
    state.match_id += 1;
    let m2 = state.match_id;
    state.phase = Phase::Choosing;
    check_observer_present(&state, m2, "Stage 2 Choosing");

    state.phase = Phase::Playing;
    check_observer_present(&state, m2, "Stage 2 Playing");

    // Only returning to Waiting clears spectate_attendance.
    state.phase = Phase::Waiting;
    state.combat = None;
    assert!(state.spectate_attendance().is_none(), "Waiting must clear spectate_attendance");
}

#[test]
fn flower_discount_rejects_silver_and_accepts_gold_and_prismatic() {
    let (mut room, now) = room(&["2", "1", "27015", "-", "-"]);
    join(&mut room, 2, "guest-key", "guest-id", "-", now).unwrap();
    assert_eq!(command(&mut room, 2, "READY 1", now), "OK\n");
    assert_eq!(command(&mut room, 1, "START", now), "OK\n");
    for id in [1, 2] {
        assert_eq!(command(&mut room, id, "LOAD 1", now), "OK\n");
    }
    let host = room.member_mut(1);
    host.augments[0].tier = 1;
    host.augments[0].draft.slots = std::array::from_fn(|_| super::HexSlotState::clean(1));
    for tier in [2u8, 3, 3] {
        host.augments.push(super::AugmentSlot {
            tier,
            source: super::AugmentSource::StageClear,
            draft: super::AugmentDraft {
                slots: std::array::from_fn(|_| super::HexSlotState::clean(tier)),
                ..Default::default()
            },
        });
    }

    // Tier 1 (Silver): direct candidate and transmutation reward must be rejected.
    assert_eq!(command(&mut room, 1, "AUGMENT 1 1 1 1 0 0 - flower-discount", now), "ERR INVALID\n");
    assert_eq!(command(&mut room, 1, "AUGMENT 1 1 1 1 0 0 - stats haste production", now), "OK\n");
    // Reroll slot rejects flower-discount in tier-1 slot, accepts in tier-2 and tier-3 slots.
    assert_eq!(
        command(&mut room, 1, "AUGMENT_REROLL 1 1 2 0 flower-discount - -", now),
        "ERR INVALID\n"
    );
    let reroll_ok = command(&mut room, 1, "AUGMENT_REROLL 1 1 2 0 reserve flower-discount flower-discount", now);
    assert!(reroll_ok.ends_with("OK\n"), "{reroll_ok}");

    // Tier 2 (Gold): direct candidate and selection accepted.
    assert_eq!(command(&mut room, 1, "AUGMENT 1 2 2 1 0 0 - flower-discount stats", now), "OK\n");
    assert_eq!(command(&mut room, 1, "AUGMENT 1 2 2 2 0 1 flower-discount flower-discount stats", now), "OK\n");

    // Tier 3 (Prismatic): direct candidate and selection accepted.
    assert_eq!(command(&mut room, 1, "AUGMENT 1 3 3 1 0 0 - flower-discount stats", now), "OK\n");
    assert_eq!(command(&mut room, 1, "AUGMENT 1 3 3 2 0 1 flower-discount flower-discount stats", now), "OK\n");

    // Prismatic transmutation: 1:flower-discount rejected, 2:flower-discount and 3:flower-discount accepted.
    assert_eq!(command(&mut room, 1, "AUGMENT 1 4 3 1 0 0 - transmutation", now), "OK\n");
    assert_eq!(
        command(&mut room, 1, "AUGMENT 1 4 3 2 0 1 transmutation transmutation 1:flower-discount", now),
        "ERR INVALID\n"
    );
    assert_eq!(
        command(&mut room, 1, "AUGMENT 1 4 3 2 0 1 transmutation transmutation 2:flower-discount", now),
        "OK\n"
    );

    // Also verify 3:flower-discount transmutation output is accepted on a fresh round.
    room.member_mut(1).augments.push(super::AugmentSlot {
        tier: 3,
        source: super::AugmentSource::StageClear,
        draft: super::AugmentDraft {
            slots: std::array::from_fn(|_| super::HexSlotState::clean(3)),
            ..Default::default()
        },
    });
    assert_eq!(command(&mut room, 1, "AUGMENT 1 5 3 1 0 0 - transmutation", now), "OK\n");
    assert_eq!(
        command(&mut room, 1, "AUGMENT 1 5 3 2 0 1 transmutation transmutation 3:flower-discount", now),
        "OK\n"
    );
}

#[test]
fn imp_and_classic_plain_armor_relay_validation_and_secondhand_mask() {
    let (mut state, now) = room(&["2", "1", "27015", "1", "4e", "-", "0"]);
    join(&mut state, 2, "guest-key", "guest-id", "-", now).unwrap();
    assert_eq!(command(&mut state, 2, "READY 1", now), "OK\n");
    assert_eq!(command(&mut state, 1, "START", now), "OK\n");
    assert_eq!(command(&mut state, 1, "LOAD 1", now), "OK\n");
    assert_eq!(command(&mut state, 2, "LOAD 1", now), "OK\n");
    for c in [1u64, 2] {
        let tier = state.member(c as usize).augments[0].tier;
        assert_eq!(command(&mut state, c, &format!("AUGMENT 1 1 {tier} 1 0 0 - haste power production"), now), "OK\n");
        assert_eq!(command(&mut state, c, &format!("AUGMENT 1 1 {tier} 2 0 1 haste haste power production"), now), "OK\n");
        assert_eq!(command(&mut state, c, "PICK 1", now), "OK\n");
    }

    // 1. ZOMBIE_IMP (kind 24) carrying picked-up Cone (1), Pail (2), and Football (3) with secondhand mask 1.
    for (idx, (helm_type, helm_hp)) in [(1u8, 420u32), (2, 1300), (3, 1700)].into_iter().enumerate() {
        let seq = idx + 1;
        let cmd = format!(
            "M 1 BREACH {seq} 24 2 270 {helm_hp} 0 0 0 0 0 ELEMENT 0 0 0 0 0 0 0 -1 -1 0 0 0 0 0 ARMOR {helm_type} 0 0 0 0 VALUE 100 0 HEX 270 {helm_hp} 0 0 1 {} 10 0 0 0 0 0 1",
            270 + helm_hp
        );
        assert_eq!(command(&mut state, 1, &cmd, now), format!("BREACHED {seq}\n"));
    }
    // Imp with extra helm or 2-class shield must be rejected.
    let imp_extra = "M 1 BREACH 4 24 2 270 420 0 0 0 0 0 ELEMENT 0 0 0 0 0 0 0 -1 -1 0 0 0 0 0 ARMOR 1 1 420 0 0 VALUE 100 0 HEX 270 420 420 0 1 1110 10 0 0 0 0 0 3";
    assert_eq!(command(&mut state, 1, imp_extra, now), "REJECT 4\n");
    let imp_shield = "M 1 BREACH 5 24 2 270 0 0 0 0 1300 0 ELEMENT 0 0 0 0 0 0 0 -1 -1 0 0 0 0 0 ARMOR 0 0 0 1 0 VALUE 100 0 HEX 270 0 0 1300 1 1570 10 0 0 0 0 0 4";
    assert_eq!(command(&mut state, 1, imp_shield, now), "REJECT 5\n");

    // 2. Classic plain zombies (Cone=2, Pail=4, Door=6) carrying layered 2 helms + 1 shield with secondhand mask 7.
    for (idx, kind) in [2u32, 4, 6].into_iter().enumerate() {
        let seq = idx + 6;
        let cmd = format!(
            "M 1 BREACH {seq} {kind} 2 270 420 0 0 0 180 0 ELEMENT 0 0 0 0 0 0 0 -1 -1 0 0 0 0 0 ARMOR 1 3 1700 2 0 VALUE 200 0 HEX 270 420 1700 180 2 2570 20 0 0 0 0 0 7"
        );
        assert_eq!(command(&mut state, 1, &cmd, now), format!("BREACHED {seq}\n"));
    }
    // Ducky Tube (kind 10) carrying a 2-class shield must still be rejected.
    let ducky_shield = "M 1 BREACH 9 10 2 270 420 0 0 0 1300 0 ELEMENT 0 0 0 0 0 0 0 -1 -1 0 0 0 0 0 ARMOR 1 0 0 1 0 VALUE 200 0 HEX 270 420 0 1300 2 1990 20 0 0 0 0 0 5";
    assert_eq!(command(&mut state, 1, ducky_shield, now), "REJECT 9\n");

    // Enraged plain zombies carrying a newspaper shield (shield_type=2, is_enraged=1) must be rejected,
    // while carrying an iron door (shield_type=1, is_enraged=1) remains valid.
    for (idx, kind) in [0u32, 2, 4, 6].into_iter().enumerate() {
        let seq = 20 + idx;
        let bad = format!(
            "M 1 BREACH {seq} {kind} 2 270 0 0 0 0 180 0 ELEMENT 0 0 0 0 0 0 0 -1 -1 0 0 0 0 0 ARMOR 0 0 0 2 1 VALUE 100 0 HEX 270 0 0 180 1 450 10 0 0 0 0 0 4"
        );
        assert_eq!(command(&mut state, 1, &bad, now), format!("REJECT {seq}\n"));
    }
    let enraged_door = "M 1 BREACH 24 0 2 270 0 0 0 0 1300 0 ELEMENT 0 0 0 0 0 0 0 -1 -1 0 0 0 0 0 ARMOR 0 0 0 1 1 VALUE 100 0 HEX 270 0 0 1300 1 1570 10 0 0 0 0 0 4";
    assert_eq!(command(&mut state, 1, enraged_door, now), "BREACHED 24\n");

    let sync = command(&mut state, 2, "SYNC", now);
    assert!(sync.contains("HEX 270 1700 0 0 1 1970 10 0 0 0 0 0 1\n"), "{sync}");
    assert!(sync.contains("HEX 270 420 1700 180 2 2570 20 0 0 0 0 0 7\n"), "{sync}");

    // 3. Upstream charmed zombies (seat 2 -> seat 1, Branch B: CHARM carries armor without HEX).
    // Charmed Imp (kind 24) with picked-up Football helm scaled up to +100% Caliber A cap (hp 2600 / max 3400).
    let charmed_imp = "M 1 BREACH 10 24 2 270 2600 0 0 0 0 0 ELEMENT 0 0 0 0 0 0 0 -1 -1 0 0 0 0 0 ARMOR 3 0 0 0 0 0 CHARM 1 1 2 0 405 50 25 3400 0 0 0";
    assert_eq!(command(&mut state, 2, charmed_imp, now), "BREACHED 10\n");
    // Charmed classic Pail (kind 4) with picked-up dual helm + door shield (+100% cap).
    let charmed_pail = "M 1 BREACH 11 4 2 270 2200 0 0 0 2000 0 ELEMENT 0 0 0 0 0 0 0 -1 -1 0 0 0 0 0 ARMOR 2 3 2600 1 0 0 CHARM 1 1 2 0 405 50 25 2600 3400 2600 0";
    assert_eq!(command(&mut state, 2, charmed_pail, now), "BREACHED 11\n");
    // Charmed Imp carrying illegal extra helm or shield must still be rejected.
    let charmed_imp_bad = "M 1 BREACH 12 24 2 270 420 0 0 0 0 0 ELEMENT 0 0 0 0 0 0 0 -1 -1 0 0 0 0 0 ARMOR 1 1 420 0 0 0 CHARM 1 1 2 0 405 50 25 420 420 0 0";
    assert_eq!(command(&mut state, 2, charmed_imp_bad, now), "REJECT 12\n");

    let upstream_sync = command(&mut state, 1, "SYNC", now);
    assert!(upstream_sync.contains("ZOMBIE 2 10 24 2 270 2600 0 0 0 0 0 ELEMENT 0 0 0 0 0 0 0 -1 -1 0 0 0 0 0 ARMOR 3 0 0 0 0 CHARM 1 1 2 0 405 50 25 3400 0 0 0\n"), "{upstream_sync}");
    assert!(upstream_sync.contains("ZOMBIE 2 11 4 2 270 2200 0 0 0 2000 0 ELEMENT 0 0 0 0 0 0 0 -1 -1 0 0 0 0 0 ARMOR 2 3 2600 1 0 CHARM 1 1 2 0 405 50 25 2600 3400 2600 0\n"), "{upstream_sync}");
}

#[test]
fn column_like_you_see_em_forces_roof_five_rows_in_sync_and_breach() {
    let (mut state, now) = room(&["2", "1", "27015", "1", "4e", "-", "0"]);
    join(&mut state, 2, "guest-key", "guest-id", "-", now).unwrap();
    watch_room(&mut state, 3, "obs-key", "obs-id", "-", now).unwrap();
    assert_eq!(command(&mut state, 2, "READY 1", now), "OK\n");
    assert_eq!(command(&mut state, 1, "START", now), "OK\n");

    // Advance directly to Normal Stage 3 (stage_index = 2), whose base map is 6-row StageMap::Pool,
    // and force the stage mutator registry to deterministically roll `column_like_you_see_em`.
    state.stage_mutator_registry = vec![crate::stage_mutator::StageMutatorEntry {
        id: crate::stage::COLUMN_LIKE_YOU_SEE_EM.into(),
        base_weight: 100.0,
        min_stage: 3,
        max_stage: 100,
        enabled: true,
    }];
    {
        let run = state.run.as_mut().unwrap();
        assert_eq!(run.stages[2].map, crate::stage::StageMap::Pool);
        run.stage_index = 2;
        run.mutators = crate::stage_mutator::StageMutators::new(
            &state.stage_mutator_registry,
            crate::stage::Difficulty::Normal,
        );
        run.mutators.mutator_miss_streak = 2;
    }
    state.prepare_stage(now, false, 12345);
    {
        let run = state.run.as_ref().unwrap();
        assert_eq!(run.mutators.active_mutator_id(), Some(crate::stage::COLUMN_LIKE_YOU_SEE_EM));
        assert_eq!(run.current_stage().map, crate::stage::StageMap::Roof);
        assert_eq!(run.current_stage().map.rows(), 5);
    }

    let match_id = state.match_id;
    assert_eq!(command(&mut state, 1, &format!("LOAD {match_id}"), now), "OK\n");
    assert_eq!(command(&mut state, 2, &format!("LOAD {match_id}"), now), "OK\n");

    // Both player SYNC and observer SYNC must report map=4 (Roof) and rows=5 for Stage 3.
    let expected_stage_prefix = format!("STAGE {match_id} 3 7 4 5 0 2 20 ");
    for conn in [1u64, 2, 3] {
        let sync = command(&mut state, conn, "SYNC", now);
        let stage_line = sync.lines().find(|l| l.starts_with("STAGE ")).expect("STAGE line");
        assert!(
            stage_line.starts_with(&expected_stage_prefix)
                && stage_line.contains(" column_like_you_see_em "),
            "conn={conn} expected Roof/5 column_like_you_see_em STAGE line, got: {stage_line}"
        );
    }

    // Complete choosing phase to enter Playing (skip enemy hex vote for test determinism).
    state.run.as_mut().unwrap().enemy_hex_tier = None;
    for seat in 1..=2 {
        for slot in &mut state.member_mut(seat).augments {
            slot.draft.status = 3;
        }
    }
    assert_eq!(command(&mut state, 1, &format!("PICK {match_id}"), now), "OK\n");
    assert_eq!(command(&mut state, 2, &format!("PICK {match_id}"), now), "OK\n");
    assert!(state.phase == super::Phase::Playing);

    // Rows 0..=4 must BREACH cleanly from Seat 1 to Seat 2; row 5 must be rejected as out-of-bounds.
    for row in 0..5u8 {
        let seq = u64::from(row) + 1;
        let breach = format!(
            "M {match_id} BREACH {seq} 0 {row} 175 0 0 0 0 0 0 ELEMENT 0 0 0 0 0 0 0 -1 -1 0 0 0 0 0 ARMOR 0 0 0 0 0 0"
        );
        assert_eq!(command(&mut state, 1, &breach, now), format!("BREACHED {seq}\n"));
    }
    let bad_row = format!(
        "M {match_id} BREACH 6 0 5 175 0 0 0 0 0 0 ELEMENT 0 0 0 0 0 0 0 -1 -1 0 0 0 0 0 ARMOR 0 0 0 0 0 0"
    );
    assert_eq!(command(&mut state, 1, &bad_row, now), "REJECT 6\n");
}

#[test]
fn upstream_bounced_fire_or_poison_zombie_can_breach_seat_one() {
    let (mut state, now) = room(&["2", "1", "27015", "1", "4e", "-", "0"]);
    join(&mut state, 2, "guest-key", "guest-id", "-", now).unwrap();
    assert_eq!(command(&mut state, 2, "READY 1", now), "OK\n");
    assert_eq!(command(&mut state, 1, "START", now), "OK\n");
    assert_eq!(command(&mut state, 1, "LOAD 1", now), "OK\n");
    assert_eq!(command(&mut state, 2, "LOAD 1", now), "OK\n");
    for c in [1u64, 2] {
        let tier = state.member(c as usize).augments[0].tier;
        assert_eq!(command(&mut state, c, &format!("AUGMENT 1 1 {tier} 1 0 0 - haste power production"), now), "OK\n");
        assert_eq!(command(&mut state, c, &format!("AUGMENT 1 1 {tier} 2 0 1 haste haste power production"), now), "OK\n");
        assert_eq!(command(&mut state, c, "PICK 1", now), "OK\n");
    }

    // Seat 2 applies Fire (kind=2, owner=2) and bounces an Imp upstream to Seat 1 via Umbrella Leaf.
    let bounce_fire = "M 1 BREACH 1 24 2 200 0 0 0 0 0 0 ELEMENT 2 1 10000 200 0 0 1000000 18 2 5000 0 0 0 0 ARMOR 0 0 0 0 0 0 THROW umbrella 5 1 0 0";
    assert_eq!(command(&mut state, 2, bounce_fire, now), "BREACHED 1\n");
    let seat1_sync = command(&mut state, 1, "SYNC", now);
    assert!(seat1_sync.contains("ZOMBIE 2 1 24 "), "{seat1_sync}");
    assert_eq!(command(&mut state, 1, "M 1 ACKZ 2 1", now), "OK\n");

    // Seat 1 now breaches that bounced Imp back downstream while Seat 2's Fire (owner=2) is still active.
    let rebreach_fire = "M 1 BREACH 1 24 2 180 0 0 0 0 0 0 ELEMENT 2 1 10000 150 0 0 750000 18 2 5000 0 0 0 0 ARMOR 0 0 0 0 0 0 THROW none 0 1 0 0";
    assert_eq!(command(&mut state, 1, rebreach_fire, now), "BREACHED 1\n");

    // Same for Poison (kind=3, owner=2) bounced upstream and re-breached from Seat 1.
    let rebreach_poison = "M 1 BREACH 2 24 2 180 0 0 0 0 0 0 ELEMENT 3 1 10000 500 0 0 1000000 8 2 2000 0 0 0 0 ARMOR 0 0 0 0 0 0 THROW none 0 1 0 0";
    assert_eq!(command(&mut state, 1, rebreach_poison, now), "BREACHED 2\n");

    // Out-of-range seat owner (owner=3 in a 2-seat room) must still be rejected.
    let invalid_owner = "M 1 BREACH 3 24 2 180 0 0 0 0 0 0 ELEMENT 2 1 10000 150 0 0 750000 18 3 5000 0 0 0 0 ARMOR 0 0 0 0 0 0";
    assert_eq!(command(&mut state, 1, invalid_owner, now), "REJECT 3\n");

    // Out-of-range ICECAST flat_damage must return REJECT <seq> (never ERR INVALID that jams client pending).
    state.member_mut(1).has_glacial_epoch = true;
    assert_eq!(command(&mut state, 1, "M 1 ICECAST 77 100 99 0", now), "REJECT 77\n");
}

#[test]
fn kick_vote_two_player_pass_ban_sync_ok_and_vacuous_clear() {
    let (mut room, now) = room(&["2", "0", "27015", "-", "-"]);
    join(&mut room, 2, "guest-key", "guest-id", "-", now).unwrap();
    command(&mut room, 1, "CHAT SYNC", now);
    start(&mut room, now, &[2]);

    // Seat 1 clears its lawn first, then Seat 2 disconnects.
    assert_eq!(command(&mut room, 1, "M 1 CLEAR 0", now), "OK\n");
    room.disconnect(2, now);

    // Keep Seat 1 alive past 30s trigger.
    for sec in [5, 10, 15, 20, 25, 30] {
        assert_eq!(command(&mut room, 1, "PING", now + Duration::from_secs(sec)), "PONG\n");
    }
    let full = command(&mut room, 1, "SYNC 0", now + Duration::from_secs(30));
    assert!(full.contains("KICK_VOTE 1 2 2 30000 0 0 1 1 -1\n"), "{full}");
    let rev: u64 = full
        .lines()
        .find_map(|l| l.strip_prefix("SYNC_REV "))
        .and_then(|v| v.parse().ok())
        .expect("SYNC_REV");

    // 5 seconds later, SYNC with known_rev short-circuits to SYNC_OK ... K 25000!
    let short = command(&mut room, 1, &format!("SYNC {rev}"), now + Duration::from_secs(35));
    assert_eq!(short, format!("SYNC_OK {rev} K 25000\n"));

    // Seat 1 votes yes -> immediate pass, vacuous clear finishes as Victory ('V'), NOT Abort ('A')!
    assert_eq!(command(&mut room, 1, "KICK_VOTE_CAST 1 yes", now + Duration::from_secs(35)), "OK\n");
    assert!(matches!(room.phase, super::Phase::Finished { result: 'V', .. }));

    // Evicted Seat 2 receives ERR VOTE_KICKED even well past 30s!
    assert_eq!(
        room.handshake_v4(
            3,
            false,
            "host-secret",
            &["RESUME", ROOM_HANDSHAKE_VERSION, "room-id", "guest-key"],
            now + Duration::from_secs(36)
        ),
        Err("VOTE_KICKED")
    );
    let post = command(&mut room, 1, "SYNC 0", now + Duration::from_secs(36));
    assert!(!post.contains("KICK_VOTE "), "{post}");
    assert!(post.contains("CHAT_MSG ") && post.contains("system kick_vote_pass:2:"), "{post}");

    // Return to waiting room lifts VOTE_KICKED ban.
    room.return_to_waiting(false, now + Duration::from_secs(45));
    assert_eq!(join(&mut room, 4, "guest-key", "guest-id", "-", now + Duration::from_secs(45)), Ok(()));
}

#[test]
fn kick_vote_three_player_majority_reject_cooldown_and_reconnect_cancel() {
    let (mut room, now) = room(&["3", "0", "27015", "-", "-"]);
    join(&mut room, 2, "k2", "i2", "-", now).unwrap();
    join(&mut room, 3, "k3", "i3", "-", now).unwrap();
    watch_room(&mut room, 10, "ko", "io", "-", now).unwrap();
    command(&mut room, 1, "CHAT SYNC", now);
    start(&mut room, now, &[2, 3]);

    room.disconnect(2, now);
    for sec in [5, 10, 15, 20, 25, 30] {
        command(&mut room, 1, "PING", now + Duration::from_secs(sec));
        command(&mut room, 3, "PING", now + Duration::from_secs(sec));
        command(&mut room, 10, "PING", now + Duration::from_secs(sec));
    }
    // Observer cannot vote and is not disconnected.
    assert_eq!(command(&mut room, 10, "KICK_VOTE_CAST 1 yes", now + Duration::from_secs(30)), "ERR WATCH_ROLE\n");
    assert_eq!(command(&mut room, 10, "PING", now + Duration::from_secs(30)), "PONG\n");

    // 2 online 1P voters -> needed = 2. One "no" makes pass impossible -> immediate early reject + 30s cooldown!
    assert_eq!(command(&mut room, 3, "KICK_VOTE_CAST 1 no", now + Duration::from_secs(31)), "OK\n");
    let after_fail = command(&mut room, 1, "SYNC 0", now + Duration::from_secs(31));
    assert!(!after_fail.contains("KICK_VOTE "), "{after_fail}");
    assert!(after_fail.contains("system kick_vote_fail:2:"), "{after_fail}");
    // Idempotent OK after vote ended.
    assert_eq!(command(&mut room, 1, "KICK_VOTE_CAST 1 yes", now + Duration::from_secs(31)), "OK\n");

    // Still in cooldown at +55s; re-triggers at +61s!
    for sec in [36, 41, 46, 51, 56, 61] {
        command(&mut room, 1, "PING", now + Duration::from_secs(sec));
        command(&mut room, 3, "PING", now + Duration::from_secs(sec));
    }
    let retriggered = command(&mut room, 1, "SYNC 0", now + Duration::from_secs(61));
    assert!(retriggered.contains("KICK_VOTE 2 2 2 30000 0 0 2 2 -1\n"), "{retriggered}");

    // Target reconnects mid-vote -> cancels vote immediately and broadcasts notice.
    room.handshake_v4(
        20,
        false,
        "host-secret",
        &["RESUME", ROOM_HANDSHAKE_VERSION, "room-id", "k2"],
        now + Duration::from_secs(62),
    )
    .unwrap();
    let after_resume = command(&mut room, 1, "SYNC 0", now + Duration::from_secs(62));
    assert!(!after_resume.contains("KICK_VOTE "), "{after_resume}");
    assert!(after_resume.contains("system kick_vote_cancel:2:"), "{after_resume}");
    assert!(after_resume.contains("STATE 1 0 R 0 111\n"), "{after_resume}");
}

#[test]
fn kick_vote_loading_pauses_timeout_and_score_prep_preserves_score() {
    // 1) Loading phase pauses LOAD_TIMEOUT while a player is offline and advances to Choosing on eviction.
    let (mut room, now) = room(&["2", "0", "27015", "1", "4e", "-", "1"]);
    join(&mut room, 2, "k2", "i2", "-", now).unwrap();
    assert_eq!(command(&mut room, 2, "READY 1", now), "OK\n");
    assert_eq!(command(&mut room, 1, "START", now), "OK\n");
    assert_eq!(command(&mut room, 1, "LOAD 1", now), "OK\n");
    room.disconnect(2, now);
    for sec in [5, 10, 15, 20, 25, 30, 35, 40] {
        assert_eq!(command(&mut room, 1, "PING", now + Duration::from_secs(sec)), "PONG\n");
    }
    // 40s > 30s LOAD_TIMEOUT, yet room is still in Loading (NOT expired to Waiting)!
    assert!(matches!(room.phase, super::Phase::Loading { .. }));
    assert_eq!(command(&mut room, 1, "KICK_VOTE_CAST 1 yes", now + Duration::from_secs(40)), "OK\n");
    assert!(room.phase == super::Phase::Choosing);

    // 2) Score Mode: evicted seat's score is preserved in raw_total & normalized_rank_score.
    let (mut score_room, t0) = self::room(&["2", "0", "27015", "1", "4e", "-", "1"]);
    join(&mut score_room, 2, "k2", "i2", "-", t0).unwrap();
    assert_eq!(command(&mut score_room, 2, "READY 1", t0), "OK\n");
    assert_eq!(command(&mut score_room, 1, "START", t0), "OK\n");
    assert_eq!(command(&mut score_room, 1, "LOAD 1", t0), "OK\n");
    assert_eq!(command(&mut score_room, 2, "LOAD 1", t0), "OK\n");
    for s in 1..=2 {
        for slot in &mut score_room.member_mut(s).augments {
            slot.draft.status = 3;
        }
        assert_eq!(command(&mut score_room, s as u64, "PICK 1", t0), "OK\n");
    }
    assert!(score_room.phase == super::Phase::Prep);
    score_room.member_mut(2).seat_output_score = 400;
    score_room.member_mut(1).seat_output_score = 600;
    assert_eq!(command(&mut score_room, 1, "PREP_READY 1", t0), "OK\n");
    score_room.disconnect(2, t0);
    for sec in [5, 10, 15, 20, 25, 30] {
        command(&mut score_room, 1, "PING", t0 + Duration::from_secs(sec));
    }
    assert_eq!(command(&mut score_room, 1, "KICK_VOTE_CAST 1 yes", t0 + Duration::from_secs(30)), "OK\n");
    assert!(score_room.phase == super::Phase::Playing);
    let sync = command(&mut score_room, 1, "SYNC 0", t0 + Duration::from_secs(30));
    // raw_total = 600 + 400 = 1000, normalized = (600 + 400) / 2 = 500!
    assert!(sync.contains("SCORE 1 0 500 1000 600 0\n"), "{sync}");
}

#[test]
fn kick_vote_online_host_promote_and_coop_partner_migrate_or_eject() {
    // Case A: allow_spectate=1 -> online 2P of evicted online host migrates seamlessly to observer!
    let (mut room, now) = room(&["3", "0", "27015", "1", "4e", "-", "0"]);
    room.settings.port = None; // online hosted room
    join(&mut room, 2, "p2-key", "p2-id", "-", now).unwrap();
    join(&mut room, 3, "g2-key", "g2-id", "-", now).unwrap();
    for c in [1, 2, 3] {
        assert_eq!(command(&mut room, c, "COOP_CAP 1 2", now), "COOP_CAPABLE 1 2\n");
    }
    assert_eq!(command(&mut room, 1, "COOP_INVITE 2 2", now), "OK\n");
    assert_eq!(command(&mut room, 2, "COOP_REPLY 1 1", now), "OK\n");
    assert_eq!(command(&mut room, 3, "READY 1", now), "OK\n");
    assert_eq!(command(&mut room, 1, "START", now), "OK\n");
    assert_eq!(command(&mut room, 1, "LOAD 1", now), "OK\n");
    assert_eq!(command(&mut room, 3, "LOAD 1", now), "OK\n");
    for c in [1, 3] {
        let seat = room.connection_seat(c).unwrap();
        for slot in &mut room.member_mut(seat).augments {
            slot.draft.status = 3;
        }
        assert_eq!(command(&mut room, c, "PICK 1", now), "OK\n");
    }
    assert!(room.phase == super::Phase::Playing);
    room.member_mut(1).partner.as_mut().unwrap().pending_coin_credit = Some((99, 50));

    // Online host (seat 1) disconnects; 2P (conn 2) & seat 3 (conn 3) stay online.
    room.disconnect(1, now);
    for sec in [5, 10, 15, 20, 25, 30] {
        command(&mut room, 2, "PING", now + Duration::from_secs(sec));
        command(&mut room, 3, "PING", now + Duration::from_secs(sec));
    }
    // 2P cannot vote!
    assert_eq!(command(&mut room, 2, "KICK_VOTE_CAST 1 yes", now + Duration::from_secs(30)), "ERR COOP_ROLE\n");
    // Seat 3 (conn 3) votes yes -> evicts online host, promotes Seat 3 to host, migrates 2P to observer!
    assert_eq!(command(&mut room, 3, "KICK_VOTE_CAST 1 yes", now + Duration::from_secs(30)), "OK\n");
    assert_eq!(room.host_seat(), Some(3));
    let obs_sync = command(&mut room, 2, "SYNC 0", now + Duration::from_secs(30));
    assert!(obs_sync.contains("WATCH_SELF 1\n"), "{obs_sync}");
    assert!(obs_sync.contains("COOP_COINS_CREDIT 99 50\n"), "{obs_sync}");

    // Case B: allow_spectate=0 -> online 2P gets ERR COOP_HOST_KICKED (with pending credit drained).
    let (mut room2, t0) = self::room(&["3", "0", "27015", "0", "4e", "-", "0"]);
    room2.settings.port = None;
    join(&mut room2, 2, "p2-key", "p2-id", "-", t0).unwrap();
    join(&mut room2, 3, "g2-key", "g2-id", "-", t0).unwrap();
    for c in [1, 2, 3] {
        command(&mut room2, c, "COOP_CAP 1 2", t0);
    }
    command(&mut room2, 1, "COOP_INVITE 2 2", t0);
    command(&mut room2, 2, "COOP_REPLY 1 1", t0);
    command(&mut room2, 3, "READY 1", t0);
    command(&mut room2, 1, "START", t0);
    command(&mut room2, 1, "LOAD 1", t0);
    command(&mut room2, 3, "LOAD 1", t0);
    for c in [1, 3] {
        let seat = room2.connection_seat(c).unwrap();
        for slot in &mut room2.member_mut(seat).augments {
            slot.draft.status = 3;
        }
        command(&mut room2, c, "PICK 1", t0);
    }
    room2.member_mut(1).partner.as_mut().unwrap().pending_coin_credit = Some((77, 25));
    room2.disconnect(1, t0);
    for sec in [5, 10, 15, 20, 25, 30] {
        command(&mut room2, 2, "PING", t0 + Duration::from_secs(sec));
        command(&mut room2, 3, "PING", t0 + Duration::from_secs(sec));
    }
    assert_eq!(command(&mut room2, 3, "KICK_VOTE_CAST 1 yes", t0 + Duration::from_secs(30)), "OK\n");
    assert_eq!(room2.revocation_reason(2), Some("COOP_HOST_KICKED"));
    assert_eq!(
        command(&mut room2, 2, "SYNC 0", t0 + Duration::from_secs(30)),
        "COOP_COINS_CREDIT 77 25\nERR COOP_HOST_KICKED\n"
    );
}

#[cfg(feature = "online-server")]
#[test]
fn kick_vote_detaches_cloud_save_and_disqualifies_speedrun() {
    let (mut room, now) = room(&["2", "0", "27015", "1", "4e", "-", "0"]);
    room.settings.port = None;
    room.speedrun.enabled = true;
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    room.cloud.tx = Some(tx);
    room.cloud.binding = Some(super::cloud_save::RoomCloudSaveBinding {
        save_code: "ABCD-EFGH".into(),
        slot_index: 1,
        write_token: "secret-write-token".into(),
        next_snapshot_seq: 1,
        last_failed_snapshot: None,
        retry_available: false,
        finalized: false,
        latest: 0,
    });
    join(&mut room, 2, "k2", "i2", "-", now).unwrap();
    room.set_leaderboard(1, Some("lb-token-1".into()), true);
    command(&mut room, 1, "CHAT SYNC", now);
    start(&mut room, now, &[2]);
    assert!(room.speedrun.active.is_some());

    room.disconnect(2, now);
    for sec in [5, 10, 15, 20, 25, 30] {
        command(&mut room, 1, "PING", now + Duration::from_secs(sec));
    }
    assert_eq!(command(&mut room, 1, "KICK_VOTE_CAST 1 yes", now + Duration::from_secs(30)), "OK\n");
    assert!(room.cloud.binding.is_none());
    assert!(room.speedrun.active.is_none());
    let sync = command(&mut room, 1, "SYNC 0", now + Duration::from_secs(30));
    assert!(sync.contains("system cloud_detached"), "{sync}");
    // Defeat/Victory afterwards must NEVER enqueue a cloud DELETE job!
    room.finish(now + Duration::from_secs(31), 'D');
    assert!(rx.try_recv().is_err());
}

#[test]
fn throw_bounce_skips_sparse_evicted_seat_upstream() {
    let (mut state, now) = room(&["3", "0", "27015", "1", "4e", "-", "0"]);
    join(&mut state, 2, "k2", "i2", "-", now).unwrap();
    join(&mut state, 3, "k3", "i3", "-", now).unwrap();
    start(&mut state, now, &[2, 3]);

    // Evict middle seat 2 via vote-kick.
    state.disconnect(2, now);
    for sec in [5, 10, 15, 20, 25, 30] {
        command(&mut state, 1, "PING", now + Duration::from_secs(sec));
        command(&mut state, 3, "PING", now + Duration::from_secs(sec));
    }
    assert_eq!(command(&mut state, 1, "KICK_VOTE_CAST 1 yes", now + Duration::from_secs(30)), "OK\n");
    assert_eq!(command(&mut state, 3, "KICK_VOTE_CAST 1 yes", now + Duration::from_secs(30)), "OK\n");

    // Seat 3 bounces a zombie upstream -> skips evicted Seat 2 and arrives at Seat 1!
    let bounce = "M 1 BREACH 1 24 2 200 0 0 0 0 0 0 ELEMENT 0 0 0 0 0 0 0 -1 -1 0 0 0 0 0 ARMOR 0 0 0 0 0 0 THROW umbrella 5 1 0 0";
    assert_eq!(command(&mut state, 3, bounce, now + Duration::from_secs(31)), "BREACHED 1\n");
    let seat1_sync = command(&mut state, 1, "SYNC 0", now + Duration::from_secs(31));
    assert!(seat1_sync.contains("ZOMBIE 3 1 24 "), "{seat1_sync}");
}

// Exercise the same D -> F -> W transition for a paired partner and a promoted player.
fn waiting_room_with_partner_debt(promote: bool) -> (RoomState, Instant) {
    let (mut state, now) = room(&["2", "0", "27015", "-", "-"]);
    state.settings.port = None;
    state.coop_enabled = true;
    join(&mut state, 2, "k2", "i2", "-", now).unwrap();
    for id in [1, 2] {
        assert_eq!(command(&mut state, id, "COOP_CAP 1 2", now), "COOP_CAPABLE 1 2\n");
    }
    assert_eq!(command(&mut state, 1, "COOP_INVITE 2 2", now), "OK\n");
    assert_eq!(command(&mut state, 2, "COOP_REPLY 1 1", now), "OK\n");
    join(&mut state, 3, "k3", "i3", "-", now).unwrap();
    start(&mut state, now, &[3]);
    state.disconnect(2, now);
    for (batch, amount) in [(4294967297u64, 25), (4294967298, 40)] {
        let line = format!("COOP_COINS 2 {batch} {amount} SHARED");
        for _ in 0..2 {
            assert_eq!(command(&mut state, 1, &line, now), format!("COOP_COINS_ACCEPTED {batch}\n"));
        }
    }
    let breach = "M 1 BREACH 1 4 0 38 12 0 0 0 0 0 ELEMENT 0 0 0 0 0 0 0 -1 -1 0 0 0 0 0";
    assert_eq!(command(&mut state, 3, breach, now), "BREACHED 1\n");
    let super::Phase::Finished { until, .. } = state.phase else { panic!("expected results") };
    let mut t = now;
    while t < until {
        t = (t + Duration::from_secs(4)).min(until);
        for id in [1, 3] {
            assert_eq!(command(&mut state, id, "PING", t), "PONG\n");
        }
    }
    assert!(matches!(state.phase, super::Phase::Waiting));
    if promote {
        assert_eq!(command(&mut state, 1, "LEAVE", t), "LEFT\n");
        assert_eq!(state.member(1).key, "k2");
        assert_eq!(state.host_seat(), Some(2));
    } else {
        assert_eq!(command(&mut state, 3, "LEAVE", t), "LEFT\n");
    }
    let host = if promote { 3 } else { 1 };
    for seconds in [8, 16, 24, 29, 31] {
        let at = until + Duration::from_secs(seconds);
        assert_eq!(command(&mut state, host, "PING", at), "PONG\n");
        let present = state.seat_matching(|m| m.key == "k2").is_some()
            || state.partner_matching(|m| m.key == "k2").is_some();
        assert_eq!(present, seconds < 30);
    }
    assert!(!state.coop_host_kicked_keys.contains("k2"));
    (state, until + Duration::from_secs(31))
}

fn resume_credit_owner(state: &mut RoomState, conn: u64, now: Instant) -> Result<(), super::RoomError> {
    state.admit(conn, super::RoomAdmission::Resume { key: "k2", extensions: &[] }, now)
}

fn assert_rejoined_credits(state: &mut RoomState, now: Instant) {
    let seat = state.connection_seat(4).expect("ordinary player seat");
    assert!(!state.member(seat).host && state.member(seat).partner.is_none());
    for (batch, amount) in [(4294967297u64, 25), (4294967298, 40)] {
        let sync = command(state, 4, "SYNC 0", now);
        assert!(sync.contains("ROOM W "));
        assert_eq!(sync.lines().filter(|s| s.starts_with("COOP_COINS_CREDIT ")).collect::<Vec<_>>(),
            [format!("COOP_COINS_CREDIT {batch} {amount}")]);
        assert_eq!(command(state, 4, &format!("COOP_COINS_SAVED {batch}"), now), "OK\n");
    }
    state.disconnect(4, now);
    resume_credit_owner(state, 5, now).unwrap();
    assert!(!command(state, 5, "SYNC 0", now).contains("COOP_COINS_CREDIT"));
    assert!(!state.evicted_coin_credits.contains_key("k2"));
}

#[test]
fn waiting_partner_timeout_rejoins_and_settles_once() {
    let (mut state, now) = waiting_room_with_partner_debt(false);
    join(&mut state, 4, "k2", "i2", "-", now).unwrap();
    assert_rejoined_credits(&mut state, now);
}

#[test]
fn waiting_promoted_partner_timeout_resumes_as_new_member() {
    let (mut state, now) = waiting_room_with_partner_debt(true);
    resume_credit_owner(&mut state, 4, now).unwrap();
    assert_rejoined_credits(&mut state, now);
}

pub(super) fn waiting_room_rejecting_credit_owner(started: bool) -> (RoomState, Instant) {
    let (mut state, now) = waiting_room_with_partner_debt(false);
    if started {
        assert_eq!(command(&mut state, 1, "START", now), "OK\n");
    } else {
        join(&mut state, 6, "k6", "i6", "-", now).unwrap();
    }
    (state, now)
}

#[test]
fn waiting_coin_receipt_only_full_and_started() {
    for (started, reason) in [(true, "STARTED"), (false, "FULL")] {
        let (mut state, now) = waiting_room_rejecting_credit_owner(started);
        let reply = format!("COOP_COINS_CREDIT 4294967297 25\nCOOP_COINS_CREDIT 4294967298 40\nERR {reason}\n");
        assert!(super::is_coin_settlement(&reply));
        assert!(!super::is_coin_settlement(&format!("ERR {reason}\n")));
        assert_eq!(resume_credit_owner(&mut state, 4, now), Err(reason));
        assert_eq!(state.revocation_reply(4).as_ref(), Some(&reply));
        assert!(state.connection_seat(4).is_none());
        assert!(!state.acknowledge_evicted_coins(4, "COOP_COINS_SAVED 4294967297"));
        state.disconnect(4, now);
        assert_eq!(join(&mut state, 5, "k2", "i2", "-", now).unwrap_err(), reason);
        assert_eq!(state.revocation_reply(5).as_ref(), Some(&reply));
        assert!(state.acknowledge_evicted_coins(5, "COOP_COINS_SAVED 4294967298"));
        state.disconnect(5, now);
        assert!(!state.coop_host_kicked_keys.contains("k2"));
        assert_eq!(join(&mut state, 7, "k2", "i2", "-", now).unwrap_err(), reason);
        assert!(state.revocation_reply(7).is_none());
        assert!(state.evicted_coin_credits.is_empty());
    }
}

fn rejoined_pair_with_unconfirmed_replay() -> (RoomState, Instant) {
    let (mut state, now) = waiting_room_rejecting_credit_owner(false);
    assert_eq!(resume_credit_owner(&mut state, 4, now), Err("FULL"));
    assert!(state.revocation_reply(4).unwrap().contains("COOP_COINS_CREDIT 4294967298 40"));
    state.disconnect(4, now); // The terminal may have been saved before the ACK was lost.
    assert_eq!(command(&mut state, 6, "LEAVE", now), "LEFT\n");
    resume_credit_owner(&mut state, 5, now).unwrap();
    for id in [1, 5] {
        assert_eq!(command(&mut state, id, "COOP_CAP 1 2", now), "COOP_CAPABLE 1 2\n");
    }
    assert_eq!(command(&mut state, 1, "COOP_INVITE 2 5", now), "OK\n");
    assert_eq!(command(&mut state, 5, "COOP_REPLY 1 1", now), "OK\n");
    assert_eq!(command(&mut state, 1, "START", now), "OK\n");
    (state, now)
}

#[test]
fn waiting_coin_backpressure_blocks_overtaking_until_retry() {
    let (mut state, now) = rejoined_pair_with_unconfirmed_replay();
    let third = "COOP_COINS 5 8589934593 10 SHARED";
    let fourth = "COOP_COINS 5 8589934594 20 SHARED";
    for line in [third, fourth, third] {
        assert_eq!(command(&mut state, 1, line, now), "COOP_COINS_PENDING\n");
    }
    let mut total = 0;
    let mut save = |state: &mut RoomState, batch: u64, amount: u32| {
        let sync = command(state, 5, "SYNC 0", now);
        let credits: Vec<_> = sync.lines().filter(|s| s.starts_with("COOP_COINS_CREDIT ")).collect();
        assert_eq!(credits, [format!("COOP_COINS_CREDIT {batch} {amount}")]);
        total += amount;
        assert_eq!(command(state, 5, &format!("COOP_COINS_SAVED {batch}"), now), "OK\n");
    };
    save(&mut state, 4294967297, 25);
    // The replay slot is now free, but the oldest refused transfer still owns it.
    assert_eq!(command(&mut state, 1, fourth, now), "COOP_COINS_PENDING\n");
    assert!(state.member(1).last_coin_transfer < 8589934593);
    for _ in 0..2 {
        assert_eq!(command(&mut state, 1, third, now), "COOP_COINS_ACCEPTED 8589934593\n");
        assert_eq!(command(&mut state, 1, fourth, now), "COOP_COINS_ACCEPTED 8589934594\n");
    }
    save(&mut state, 4294967298, 40);
    save(&mut state, 8589934594, 30); // both new, never-delivered credits can coalesce
    assert_eq!(total, 95);
    assert!(!command(&mut state, 5, "SYNC 0", now).contains("COOP_COINS_CREDIT"));
}

#[test]
fn waiting_coin_lost_receipt_keeps_replayed_second_batch_immutable() {
    let (mut state, now) = rejoined_pair_with_unconfirmed_replay();
    let transfer = "COOP_COINS 5 8589934593 10 SHARED";
    assert_eq!(command(&mut state, 1, transfer, now), "COOP_COINS_PENDING\n");
    assert!(command(&mut state, 5, "SYNC 0", now).contains("COOP_COINS_CREDIT 4294967297 25"));
    assert_eq!(command(&mut state, 5, "COOP_COINS_SAVED 4294967297", now), "OK\n");
    assert_eq!(command(&mut state, 1, transfer, now), "COOP_COINS_ACCEPTED 8589934593\n");
    assert!(command(&mut state, 5, "SYNC 0", now).contains("COOP_COINS_CREDIT 4294967298 40"));
    assert_eq!(command(&mut state, 5, "COOP_COINS_SAVED 4294967298", now), "OK\n");
    assert!(command(&mut state, 5, "SYNC 0", now).contains("COOP_COINS_CREDIT 8589934593 10"));
}

#[test]
fn waiting_coin_partial_save_survives_second_timeout() {
    let (mut state, now) = waiting_room_with_partner_debt(false);
    resume_credit_owner(&mut state, 4, now).unwrap();
    assert!(command(&mut state, 4, "SYNC 0", now).contains("COOP_COINS_CREDIT 4294967297 25"));
    assert_eq!(command(&mut state, 4, "COOP_COINS_SAVED 4294967297", now), "OK\n");
    state.disconnect(4, now);
    for sec in [8, 16, 24, 31] {
        command(&mut state, 1, "PING", now + Duration::from_secs(sec));
    }
    let later = now + Duration::from_secs(31);
    assert_eq!(state.evicted_coin_credits["k2"].credits, [(4294967298, 40)]);
    resume_credit_owner(&mut state, 5, later).unwrap();
    let sync = command(&mut state, 5, "SYNC 0", later);
    assert!(!sync.contains("COOP_COINS_CREDIT 4294967297"));
    assert!(sync.contains("COOP_COINS_CREDIT 4294967298 40"));
    assert_eq!(command(&mut state, 5, "COOP_COINS_SAVED 4294967298", later), "OK\n");
}

#[test]
fn hosted_finished_host_expires_after_lobby_grace_and_next_game_starts() {
    let (mut state, now) = room(&["2", "0", "27015", "-", "-"]);
    state.settings.port = None;
    join(&mut state, 2, "k2", "i2", "-", now).unwrap();
    start(&mut state, now, &[2]);
    state.finish(now, 'D');
    state.disconnect(1, now);
    let super::Phase::Finished { until, .. } = state.phase else { panic!() };
    for t in [0, 8, 16, 24, 29] {
        command(&mut state, 2, "PING", until + Duration::from_secs(t));
        assert_eq!(state.host_seat(), Some(1));
    }
    assert!(matches!(state.phase, super::Phase::Waiting));
    let expired = until + super::WAITING_RESERVATION;
    state.tick(expired);
    assert_eq!(state.host_seat(), Some(2));
    assert_eq!(command(&mut state, 2, "START", expired), "OK\n");
    assert!(matches!(state.phase, super::Phase::Loading { .. }));
}

#[test]
fn single_offline_limit_precedes_resume_even_without_voters() {
    for (last, resume) in [(299, 300), (299, 301), (240, 300)] {
        let (mut state, now) = room(&["2", "0", "27015", "-", "-"]);
        state.settings.port = None;
        join(&mut state, 2, "k2", "i2", "-", now).unwrap();
        start(&mut state, now, &[2]);
        state.disconnect(1, now);
        for t in (5..=last).step_by(5) {
            command(&mut state, 2, "PING", now + Duration::from_secs(t));
        }
        let drop_at = now + Duration::from_secs(last);
        state.disconnect(2, drop_at);
        state.tick(drop_at);
        assert!(matches!(state.phase, super::Phase::Playing));
        let t = now + Duration::from_secs(resume);
        assert_eq!(state.admit(3, super::RoomAdmission::Resume { key: "host-key", extensions: &[] }, t), Err("SESSION"));
        state.tick(t);
        assert!(matches!(state.phase, super::Phase::Waiting));
        assert!(state.run.is_none() && state.combat.is_none() && state.members.iter().all(Option::is_none));
    }
}

#[test]
fn kick_vote_loading_all_offline_reconnect_does_not_trigger_instant_load_timeout() {
    let (mut state, now) = room(&["2", "0", "27015", "1", "4e", "-", "0"]);
    state.settings.port = None; // hosted path
    join(&mut state, 2, "k2", "i2", "-", now).unwrap();
    assert_eq!(command(&mut state, 2, "READY 1", now), "OK\n");
    assert_eq!(command(&mut state, 1, "START", now), "OK\n");
    assert!(matches!(state.phase, super::Phase::Loading { .. }));

    // Both seats disconnect at t0 + 2s during Loading.
    state.disconnect(1, now + Duration::from_secs(2));
    state.disconnect(2, now + Duration::from_secs(2));

    // Advance to t0 + 40s (> 30s LOAD_TIMEOUT, < 60s ALL_OFFLINE_ABORT) and reconnect both.
    let reconnect = now + Duration::from_secs(40);
    assert_eq!(
        state.handshake_v4(11, false, "host-secret", &["RESUME", ROOM_HANDSHAKE_VERSION, "room-id", "host-key"], reconnect),
        Ok(())
    );
    assert_eq!(
        state.handshake_v4(12, false, "host-secret", &["RESUME", ROOM_HANDSHAKE_VERSION, "room-id", "k2"], reconnect),
        Ok(())
    );

    // SYNC 1s later must remain in Loading (NOT instant LOAD_TIMEOUT).
    let sync = command(&mut state, 11, "SYNC 0", reconnect + Duration::from_secs(1));
    assert!(sync.contains("ROOM L 1 "), "{sync}");
    assert!(matches!(state.phase, super::Phase::Loading { .. }));

    // Completing LOAD transitions cleanly to Choosing.
    assert_eq!(command(&mut state, 11, "LOAD 1", reconnect + Duration::from_secs(2)), "OK\n");
    assert_eq!(command(&mut state, 12, "LOAD 1", reconnect + Duration::from_secs(2)), "OK\n");
    assert!(state.phase == super::Phase::Choosing);
}

#[test]
fn kick_vote_evicted_coop_partner_preserves_pending_and_queued_coin_credits() {
    let (mut state, now) = room(&["2", "0", "27015", "0", "4e", "-", "0"]);
    state.settings.port = None;
    state.coop_enabled = true;
    join(&mut state, 2, "k2", "i2", "-", now).unwrap();
    assert_eq!(command(&mut state, 1, "COOP_CAP 1 2", now), "COOP_CAPABLE 1 2\n");
    assert_eq!(command(&mut state, 2, "COOP_CAP 1 2", now), "COOP_CAPABLE 1 2\n");
    // Pair Seat 2 onto Seat 1 as 2P partner first, freeing Seat 2 for Player 3.
    let seat2_id = state.member(2).id;
    assert_eq!(command(&mut state, 1, &format!("COOP_INVITE 2 {seat2_id}"), now), "OK\n");
    let seat1_id = state.member(1).id;
    assert_eq!(command(&mut state, 2, &format!("COOP_REPLY 1 {seat1_id}"), now), "OK\n");
    join(&mut state, 3, "k3", "i3", "-", now).unwrap();
    start(&mut state, now, &[3]);

    for (batch, amount) in [(4294967297u64, 25), (4294967298, 40)] {
        let line = format!("COOP_COINS {seat2_id} {batch} {amount} SHARED");
        assert_eq!(command(&mut state, 1, &line, now), format!("COOP_COINS_ACCEPTED {batch}\n"));
    }

    // Seat 1 disconnects; Seat 3 votes Seat 1 out at 30s (allow_spectate=0 -> COOP_HOST_KICKED).
    state.disconnect(1, now);
    for sec in [5, 10, 15, 20, 25, 30] {
        command(&mut state, 3, "PING", now + Duration::from_secs(sec));
        command(&mut state, 2, "PING", now + Duration::from_secs(sec));
    }
    assert_eq!(command(&mut state, 3, "KICK_VOTE_CAST 1 yes", now + Duration::from_secs(30)), "OK\n");
    assert_eq!(state.revocation_reason(2), Some("COOP_HOST_KICKED"));
    assert_eq!(
        command(&mut state, 2, "SYNC 0", now + Duration::from_secs(30)),
        "COOP_COINS_CREDIT 4294967297 25\nCOOP_COINS_CREDIT 4294967298 40\nERR COOP_HOST_KICKED\n"
    );
    assert!(!state.acknowledge_evicted_coins(2, "COOP_COINS_SAVED 4294967297"));
    assert!(!state.acknowledge_evicted_coins(3, "COOP_COINS_SAVED 4294967298"));
    assert_eq!(state.evicted_coin_credits(2).len(), 2);
    assert!(state.acknowledge_evicted_coins(2, "COOP_COINS_SAVED 4294967298"));
    assert_eq!(
        command(&mut state, 2, "SYNC 0", now + Duration::from_secs(31)),
        "ERR COOP_HOST_KICKED\n"
    );
}

#[test]
fn puppeteer_race_lifecycle_bounds_clear_guard_and_sync_ok_bypass() {
    let (mut state, now) = room(&["2", "0", "27015", "1", "50", "-", "0"]);
    let cfg = crate::game_config::GameConfig::parse(
        br#"{
            "boss_puppeteer": {
                "enabled": true,
                "bossHp": 10000,
                "puppetHp": 2000
            },
            "stage_mutators": { "enabled": false }
        }"#,
    )
    .unwrap();
    state.game_config = std::sync::Arc::new(cfg);
    state.set_stage_mutator_registry(vec![]).unwrap();
    join(&mut state, 2, "k2", "i2", "-", now).unwrap();
    assert_eq!(command(&mut state, 2, "READY 1", now), "OK\n");
    assert_eq!(command(&mut state, 1, "START", now), "OK\n");

    // Loading / Choosing emits status=0 (scheduled)
    let sync_load = command(&mut state, 1, "SYNC 0", now);
    assert!(
        sync_load.contains("PUPPETEER 1 0 0 1 1 10000 2000\n"),
        "{sync_load}"
    );
    let rev_load = sync_load
        .lines()
        .find_map(|l| l.strip_prefix("SYNC_REV "))
        .unwrap()
        .to_string();

    for seat in [1u64, 2] {
        assert_eq!(command(&mut state, seat, "LOAD 1", now), "OK\n");
    }
    for seat in [1u64, 2] {
        skip_empty_augment(&mut state, seat, now);
        assert_eq!(command(&mut state, seat, "PICK 1", now), "OK\n");
    }

    // Entering Playing transitions status 0 -> 1 and must NOT be swallowed by SYNC_OK
    let sync_play = command(&mut state, 1, &format!("SYNC {rev_load}"), now);
    assert!(!sync_play.starts_with("SYNC_OK "), "{sync_play}");
    assert!(
        sync_play.contains("PUPPETEER 1 0 1 1 1 10000 2000\n"),
        "{sync_play}"
    );
    let rev_play = sync_play
        .lines()
        .find_map(|l| l.strip_prefix("SYNC_REV "))
        .unwrap()
        .to_string();

    // Unchanged state may short-circuit with SYNC_OK
    assert!(
        command(&mut state, 1, &format!("SYNC {rev_play}"), now).starts_with("SYNC_OK ")
    );

    // Seat 1 cannot CLEAR while still owning active Puppeteer
    assert_eq!(command(&mut state, 1, "M 1 CLEAR 0", now), "RETRY\n");

    // Strong bounds validation: out-of-range bossHp / puppetHp / wrong seat rejected without mutating
    assert_eq!(
        command(&mut state, 1, "M 1 PUPPETEER_END 0 1 10001 0", now),
        "ERR INVALID\n"
    );
    assert_eq!(
        command(&mut state, 1, "M 1 PUPPETEER_END 0 1 8000 2001", now),
        "ERR INVALID\n"
    );
    assert_eq!(
        command(&mut state, 2, "M 1 PUPPETEER_END 0 1 8000 1000", now),
        "ERR SEAT\n"
    );
    assert!(
        command(&mut state, 1, "SYNC 0", now).contains("PUPPETEER 1 0 1 1 1 10000 2000\n")
    );

    // Valid handoff 1 -> 2, and SYNC_OK must not swallow rotation
    assert_eq!(
        command(&mut state, 1, "M 1 PUPPETEER_END 0 1 7500 900", now),
        "OK\n"
    );
    // Idempotent retry of generation 1
    assert_eq!(
        command(&mut state, 1, "M 1 PUPPETEER_END 0 1 7500 900", now),
        "OK\n"
    );
    let sync_rot = command(&mut state, 1, &format!("SYNC {rev_play}"), now);
    assert!(!sync_rot.starts_with("SYNC_OK "), "{sync_rot}");
    assert!(
        sync_rot.contains("PUPPETEER 1 0 1 2 2 7500 900\n"),
        "{sync_rot}"
    );

    // Now Seat 1 can CLEAR cleanly while Seat 2 owns Puppeteer
    assert_eq!(command(&mut state, 1, "M 1 CLEAR 0", now), "OK\n");
    assert_eq!(command(&mut state, 2, "M 1 CLEAR 0", now), "RETRY\n");

    // Seat 2 finishes visit (Seat 1 already cleared -> no other uncleared seat -> status=2)
    assert_eq!(
        command(&mut state, 2, "M 1 PUPPETEER_END 0 2 5000 2000", now),
        "OK\n"
    );
    let sync_done = command(&mut state, 2, "SYNC 0", now);
    assert!(
        sync_done.contains("PUPPETEER 1 0 2 0 0 0 0\n"),
        "{sync_done}"
    );
    assert_eq!(command(&mut state, 2, "M 1 CLEAR 0", now), "OK\n");
}

#[test]
fn puppeteer_skips_full_pool_zomboss_and_score_mode_and_hands_off_on_leave() {
    // 1. full_pool mutator skips Puppeteer completely
    let (mut state, now) = room(&["2", "0", "27015", "1", "50", "-", "0"]);
    state.game_config = std::sync::Arc::new(
        crate::game_config::GameConfig::parse(
            br#"{ "boss_puppeteer": { "enabled": true } }"#,
        )
        .unwrap(),
    );
    state.stage_mutator_registry = vec![crate::stage_mutator::StageMutatorEntry {
        id: crate::stage::FULL_POOL.to_string(),
        base_weight: 100.0,
        min_stage: 1,
        max_stage: 10,
        enabled: true,
    }];
    join(&mut state, 2, "k2", "i2", "-", now).unwrap();
    start(&mut state, now, &[2]);
    // Guarantee 100% full_pool trigger on next stage (50% base + 2 * 25% miss bonus = 100%).
    {
        let run = state.run.as_mut().unwrap();
        run.mutators.mutator_miss_streak = 2;
        run.mutators.last_stage_had_mutator = false;
        run.mutators
            .remaining_weights
            .insert(crate::stage::FULL_POOL.to_string(), 100.0);
    }
    state.advance_to_next_stage(now);
    assert_eq!(
        state.run.as_ref().unwrap().mutators.active_mutator_id(),
        Some(crate::stage::FULL_POOL)
    );
    let sync_pool = command(&mut state, 1, "SYNC 0", now);
    assert!(!sync_pool.contains("PUPPETEER "), "{sync_pool}");
    for seat in [1u64, 2] {
        assert_eq!(command(&mut state, seat, "LOAD 2", now), "OK\n");
    }
    for seat in [1u64, 2] {
        for slot in &mut state.member_mut(seat as usize).augments {
            slot.draft.status = 3;
        }
        assert_eq!(command(&mut state, seat, "PICK 2", now), "OK\n");
    }
    assert_eq!(
        command(&mut state, 1, "M 2 PUPPETEER_END 1 1 0 0", now),
        "ERR INVALID\n"
    );

    // 1b. Final Zomboss stage skips Puppeteer completely
    {
        let run = state.run.as_mut().unwrap();
        run.stage_index = run.stages.len() - 2;
    }
    state.advance_to_next_stage(now);
    assert!(state.run.as_ref().unwrap().boss.is_some());
    assert!(state.run.as_ref().unwrap().puppeteer.is_none());
    let sync_boss = command(&mut state, 1, "SYNC 0", now);
    assert!(!sync_boss.contains("PUPPETEER "), "{sync_boss}");

    // 2. Score mode skips Puppeteer completely
    let (mut score_room, now) = room(&["2", "0", "27015", "1", "53", "-", "1"]);
    score_room.game_config = std::sync::Arc::new(
        crate::game_config::GameConfig::parse(
            br#"{ "boss_puppeteer": { "enabled": true } }"#,
        )
        .unwrap(),
    );
    join(&mut score_room, 2, "k2", "i2", "-", now).unwrap();
    assert_eq!(command(&mut score_room, 2, "READY 1", now), "OK\n");
    assert_eq!(command(&mut score_room, 1, "START", now), "OK\n");
    let sync_score = command(&mut score_room, 1, "SYNC 0", now);
    assert!(!sync_score.contains("PUPPETEER "), "{sync_score}");

    // 3. Owning seat leaving hands off Puppeteer to remaining seat
    let (mut handoff_room, now) = room(&["2", "0", "27015", "1", "48", "-", "0"]);
    handoff_room.settings.port = None;
    handoff_room.game_config = std::sync::Arc::new(
        crate::game_config::GameConfig::parse(
            br#"{ "boss_puppeteer": { "enabled": true }, "stage_mutators": { "enabled": false } }"#,
        )
        .unwrap(),
    );
    handoff_room.set_stage_mutator_registry(vec![]).unwrap();
    join(&mut handoff_room, 2, "k2", "i2", "-", now).unwrap();
    start(&mut handoff_room, now, &[2]);
    let sync_first = command(&mut handoff_room, 2, "SYNC 0", now);
    assert!(
        sync_first.contains("PUPPETEER 1 0 1 1 1 13500 2700\n"),
        "{sync_first}"
    );
    assert_eq!(command(&mut handoff_room, 1, "LEAVE", now), "LEFT\n");
    let sync_after = command(&mut handoff_room, 2, "SYNC 0", now);
    assert!(
        sync_after.contains("PUPPETEER 1 0 1 2 2 13500 2700\n"),
        "{sync_after}"
    );
}

#[test]
fn observer_staged_reservation_waiting_30s_and_match_120s() {
    let (mut state, now) = room(&["2", "0", "27015", "-", "-"]);
    state.settings.port = None;
    state.settings.allow_spectate = true;
    join(&mut state, 2, "k2", "i2", "-", now).unwrap();
    let watch_profile = super::MemberProfile {
        extensions: &[],
        key: "obs-k1",
        identity: "obs-i1",
        avatar: "0",
        name_hex: "4f6273",
        sunflower_trophy: 0,
    };
    state
        .admit(
            10,
            super::RoomAdmission::Watch {
                profile: watch_profile,
                password_hex: "-",
            },
            now,
        )
        .unwrap();
    // 1. Waiting phase: observer survives 29s offline, evicted at 30s.
    state.disconnect(10, now);
    for s in [8, 16, 24, 29] {
        let t = now + Duration::from_secs(s);
        assert_eq!(command(&mut state, 1, "PING", t), "PONG\n");
        assert_eq!(command(&mut state, 2, "PING", t), "PONG\n");
    }
    assert!(
        state
            .admit(
                11,
                super::RoomAdmission::Resume {
                    key: "obs-k1",
                    extensions: &[],
                },
                now + Duration::from_secs(29)
            )
            .is_ok()
    );
    let t_disc = now + Duration::from_secs(29);
    state.disconnect(11, t_disc);
    for s in [8, 16, 24, 30] {
        let t = t_disc + Duration::from_secs(s);
        assert_eq!(command(&mut state, 1, "PING", t), "PONG\n");
        assert_eq!(command(&mut state, 2, "PING", t), "PONG\n");
    }
    assert_eq!(
        state.admit(
            12,
            super::RoomAdmission::Resume {
                key: "obs-k1",
                extensions: &[],
            },
            t_disc + Duration::from_secs(30)
        ),
        Err("SESSION")
    );

    // 2. Match phase (Playing): observer survives 60s and 119s offline, evicted at 120s.
    let t_match = t_disc + Duration::from_secs(31);
    start(&mut state, t_match, &[2]);
    state
        .admit(
            13,
            super::RoomAdmission::Watch {
                profile: watch_profile,
                password_hex: "-",
            },
            t_match,
        )
        .unwrap();
    state.disconnect(13, t_match);
    for s in (8..=60).step_by(8) {
        let t = t_match + Duration::from_secs(s);
        assert_eq!(command(&mut state, 1, "PING", t), "PONG\n");
        assert_eq!(command(&mut state, 2, "PING", t), "PONG\n");
    }
    let t_60 = t_match + Duration::from_secs(60);
    assert_eq!(command(&mut state, 1, "PING", t_60), "PONG\n");
    assert_eq!(command(&mut state, 2, "PING", t_60), "PONG\n");
    assert!(
        state
            .admit(
                14,
                super::RoomAdmission::Resume {
                    key: "obs-k1",
                    extensions: &[],
                },
                t_60
            )
            .is_ok()
    );
    state.disconnect(14, t_60);
    for s in (8..=112).step_by(8) {
        let t = t_60 + Duration::from_secs(s);
        assert_eq!(command(&mut state, 1, "PING", t), "PONG\n");
        assert_eq!(command(&mut state, 2, "PING", t), "PONG\n");
    }
    assert_eq!(command(&mut state, 1, "PING", t_60 + Duration::from_secs(119)), "PONG\n");
    assert_eq!(command(&mut state, 2, "PING", t_60 + Duration::from_secs(119)), "PONG\n");
    assert!(state.observer_matching(|m| m.key == "obs-k1").is_some());
    assert_eq!(command(&mut state, 1, "PING", t_60 + Duration::from_secs(120)), "PONG\n");
    assert!(state.observer_matching(|m| m.key == "obs-k1").is_none());
    assert_eq!(
        state.admit(
            15,
            super::RoomAdmission::Resume {
                key: "obs-k1",
                extensions: &[],
            },
            t_60 + Duration::from_secs(120)
        ),
        Err("SESSION")
    );
}

#[test]
fn all_offline_abort_120s_and_loading_reconnect_refreshes_last_tick() {
    let (mut state, now) = room(&["2", "0", "27015", "-", "-"]);
    state.settings.port = None;
    join(&mut state, 2, "k2", "i2", "-", now).unwrap();
    assert_eq!(command(&mut state, 2, "READY 1", now), "OK\n");
    assert_eq!(command(&mut state, 1, "START", now), "OK\n");
    assert!(matches!(state.phase, super::Phase::Loading { .. }));

    // Both players drop in Loading for 90s: room stays in Loading and reconnect does not hit LOAD_TIMEOUT.
    state.disconnect(1, now);
    state.disconnect(2, now);
    for s in (10..=90).step_by(10) {
        state.tick(now + Duration::from_secs(s));
        assert!(matches!(state.phase, super::Phase::Loading { .. }));
    }
    let t_90 = now + Duration::from_secs(90);
    state
        .admit(
            11,
            super::RoomAdmission::Resume {
                key: "host-key",
                extensions: &[],
            },
            t_90,
        )
        .unwrap();
    state
        .admit(
            12,
            super::RoomAdmission::Resume {
                key: "k2",
                extensions: &[],
            },
            t_90,
        )
        .unwrap();
    // Tick 1s later: last_tick was refreshed while offline, so LOAD_TIMEOUT must not fire.
    state.tick(t_90 + Duration::from_secs(1));
    assert!(matches!(state.phase, super::Phase::Loading { .. }));

    // Drop both again: stays alive at 119s, aborts back to Waiting and evicts at 120s.
    let t_drop2 = t_90 + Duration::from_secs(1);
    state.disconnect(11, t_drop2);
    state.disconnect(12, t_drop2);
    state.tick(t_drop2);
    state.tick(t_drop2 + Duration::from_secs(119));
    assert!(matches!(state.phase, super::Phase::Loading { .. }));
    state.tick(t_drop2 + Duration::from_secs(120));
    assert!(matches!(state.phase, super::Phase::Waiting));
    assert!(state.members.iter().all(Option::is_none));
}

#[test]
fn kick_vote_with_10s_heartbeat_and_coop_coin_settlement() {
    let (mut state, now) = room(&["3", "0", "27015", "-", "-"]);
    state.settings.port = None;
    state.settings.allow_spectate = false;
    join(&mut state, 2, "k2", "i2", "-", now).unwrap();
    // Seat 2 takes a co-op partner (connection 3) before starting.
    join(&mut state, 3, "k3", "i3", "-", now).unwrap();
    for id in [2, 3] {
        assert_eq!(command(&mut state, id, "COOP_CAP 1 2", now), "COOP_CAPABLE 1 2\n");
    }
    assert_eq!(command(&mut state, 2, "COOP_INVITE 3 3", now), "OK\n");
    assert_eq!(command(&mut state, 3, "COOP_REPLY 1 2", now), "OK\n");
    start(&mut state, now, &[2]);

    // Queue an unconfirmed co-op coin credit for seat 2's partner.
    assert_eq!(
        command(&mut state, 2, "COOP_COINS 3 4294967297 50 SHARED", now),
        "COOP_COINS_ACCEPTED 4294967297\n"
    );

    // Seat 2 goes silent while seat 1 & partner keep pinging.
    for s in [5, 9] {
        let t = now + Duration::from_secs(s);
        assert_eq!(command(&mut state, 1, "PING", t), "PONG\n");
        assert_eq!(command(&mut state, 3, "PING", t), "PONG\n");
    }
    assert!(state.member(2).online(), "seat 2 must still be online at 9s");

    // At 10s heartbeat timeout, seat 2 transitions offline.
    let t_10 = now + Duration::from_secs(10);
    assert_eq!(command(&mut state, 1, "PING", t_10), "PONG\n");
    assert_eq!(command(&mut state, 3, "PING", t_10), "PONG\n");
    assert!(!state.member(2).online(), "seat 2 must be offline at 10s");

    // Keep seat 1 & partner alive until 10s + 30s = 40s, when kick vote triggers.
    for s in [15, 20, 25, 30, 35, 39] {
        let t = now + Duration::from_secs(s);
        assert_eq!(command(&mut state, 1, "PING", t), "PONG\n");
        assert_eq!(command(&mut state, 3, "PING", t), "PONG\n");
    }
    let t_40 = now + Duration::from_secs(40);
    let sync_40 = command(&mut state, 1, "SYNC 0", t_40);
    assert!(sync_40.contains("KICK_VOTE 1 2 "), "{sync_40}");

    // Seat 1 votes YES -> seat 2 gets VOTE_KICKED, partner gets COOP_COINS_CREDIT before ERR COOP_HOST_KICKED.
    assert_eq!(command(&mut state, 1, "KICK_VOTE_CAST 1 yes", t_40), "OK\n");
    assert_eq!(
        state.admit(
            20,
            super::RoomAdmission::Resume {
                key: "k2",
                extensions: &[],
            },
            t_40
        ),
        Err("VOTE_KICKED")
    );
    let partner_reply = state
        .revocation_reply(3)
        .expect("partner must receive atomic coin settlement + COOP_HOST_KICKED");
    assert!(super::is_live_coin_settlement(&partner_reply), "{partner_reply}");
    assert_eq!(
        partner_reply,
        "COOP_COINS_CREDIT 4294967297 50\nERR COOP_HOST_KICKED\n"
    );
}

#[test]
fn ext_maps_shared_extensions_roll_and_missing_fallback() {
    use crate::stage::{
        assign_stage_map_themes, MapTheme, StageConfig, StageMap, ANCIENT_EGYPT_SLOT, DARK_AGES_SLOT,
    };

    let cfg = std::sync::Arc::new(
        crate::game_config::GameConfig::parse(
            br#"{
                "mapThemes": [
                    { "id": "ancient_egypt", "themeId": 1, "baseMap": "day", "extSlot": 32, "raceWeight": 10000, "scoreWeight": 10000 },
                    { "id": "dark_ages", "themeId": 2, "baseMap": "night", "extSlot": 33, "raceWeight": 10000, "scoreWeight": 10000 }
                ]
            }"#,
        )
        .unwrap(),
    );

    let mut both_maps = vec![0u64; 34];
    both_maps[ANCIENT_EGYPT_SLOT] = 0x1111_2222_3333_4444;
    both_maps[DARK_AGES_SLOT] = 0x5555_6666_7777_8888;

    let mut stages = vec![
        StageConfig { map: StageMap::Day, map_theme: MapTheme::Classic, flags: 2, base: 10.0, step: 1.0, zombie_pool: &[] },
        StageConfig { map: StageMap::Night, map_theme: MapTheme::Classic, flags: 2, base: 10.0, step: 1.0, zombie_pool: &[] },
        StageConfig { map: StageMap::Pool, map_theme: MapTheme::Classic, flags: 2, base: 10.0, step: 1.0, zombie_pool: &[] },
    ];
    assign_stage_map_themes(&mut stages, crate::stage::Difficulty::Normal, &cfg, &both_maps, 12345);
    assert_eq!(stages[0].map_theme, MapTheme::AncientEgypt);
    assert_eq!(stages[1].map_theme, MapTheme::DarkAges);
    assert_eq!(stages[2].map_theme, MapTheme::Classic);

    // Room-level intersection: when seat 2 lacks ext_maps.pak, intersection zeroes slots 32/33 and falls back to Classic without rejecting.
    let now = Instant::now();
    let settings = RoomSettings::parse(&["2", "1", "27015", "1", "4d6170", "-"]).unwrap();
    let mut state = RoomState::with_game_config("map-room".into(), settings, now, cfg.clone());
    state.admit(1, super::RoomAdmission::Host(super::MemberProfile {
        extensions: &both_maps, key: "k1", identity: "id1", avatar: "0", name_hex: "5031", sunflower_trophy: 0,
    }), now).unwrap();
    state.admit(2, super::RoomAdmission::Join {
        profile: super::MemberProfile {
            extensions: &[], key: "k2", identity: "id2", avatar: "0", name_hex: "5032", sunflower_trophy: 0,
        },
        password_hex: "-",
    }, now).unwrap();
    let shared = state.shared_extensions();
    assert_eq!(shared.get(ANCIENT_EGYPT_SLOT).copied().unwrap_or(0), 0);
    assert_eq!(shared.get(DARK_AGES_SLOT).copied().unwrap_or(0), 0);
    assert_eq!(command(&mut state, 2, "READY 1", now), "OK\n");
    assert_eq!(command(&mut state, 1, "START", now), "OK\n");
    for s in &state.run.as_ref().unwrap().stages {
        assert_eq!(s.map_theme, MapTheme::Classic);
    }

    // When both players have matching ext_maps.pak fingerprints, Day/Night stages roll themes cleanly (Score mode).
    let mut state2 = RoomState::with_game_config(
        "map-room-score".into(),
        RoomSettings::parse(&["2", "1", "27015", "1", "4d6170", "-", "1"]).unwrap(),
        now,
        cfg,
    );
    state2.admit(1, super::RoomAdmission::Host(super::MemberProfile {
        extensions: &both_maps, key: "k1", identity: "id1", avatar: "0", name_hex: "5031", sunflower_trophy: 0,
    }), now).unwrap();
    state2.admit(2, super::RoomAdmission::Join {
        profile: super::MemberProfile {
            extensions: &both_maps, key: "k2", identity: "id2", avatar: "0", name_hex: "5032", sunflower_trophy: 0,
        },
        password_hex: "-",
    }, now).unwrap();
    assert_eq!(command(&mut state2, 2, "READY 1", now), "OK\n");
    assert_eq!(command(&mut state2, 1, "START", now), "OK\n");
    let run2 = state2.run.as_ref().unwrap();
    assert!(run2.stages.iter().any(|s| s.map_theme == MapTheme::AncientEgypt || s.map_theme == MapTheme::DarkAges));
}

#[test]
fn ext_maps_visual_slots_optional_for_observer_and_reconnect() {
    use crate::stage::{ANCIENT_EGYPT_SLOT, DARK_AGES_SLOT};

    let mut required = vec![0u64; 34];
    required[0] = 0xAABB_CCDD;
    required[ANCIENT_EGYPT_SLOT] = 0x1111_2222;
    required[DARK_AGES_SLOT] = 0x3333_4444;

    // Client has mandatory unit slot 0, but lacks map slots 32/33 -> allowed for both observer and participant!
    let only_unit = vec![0xAABB_CCDD];
    assert!(super::supports_extensions(&only_unit, &required, false));
    assert!(super::supports_extensions(&only_unit, &required, true));

    // Client has mismatched map fingerprints on 32/33 -> still allowed!
    let mut mismatch_map = vec![0u64; 34];
    mismatch_map[0] = 0xAABB_CCDD;
    mismatch_map[ANCIENT_EGYPT_SLOT] = 0x9999_9999;
    assert!(super::supports_extensions(&mismatch_map, &required, false));
    assert!(super::supports_extensions(&mismatch_map, &required, true));

    // Client missing mandatory unit slot 0 -> still rejected!
    let mut missing_unit = vec![0u64; 34];
    missing_unit[ANCIENT_EGYPT_SLOT] = 0x1111_2222;
    assert!(!super::supports_extensions(&missing_unit, &required, false));
    assert!(!super::supports_extensions(&missing_unit, &required, true));
}

#[test]
fn ext_maps_current_stage_strong_mutator_exclusions() {
    use crate::boss_zomboss::BossState;
    use crate::stage::{
        Difficulty, MapTheme, StageConfig, StageMap, COLUMN_LIKE_YOU_SEE_EM, FULL_POOL,
        LIGHTNING_NIGHT, WATERWAY_TRACKS,
    };

    let (mut state, now) = room(&["2", "1", "27015", "1", "4e", "-"]);
    join(&mut state, 2, "k2", "i2", "-", now).unwrap();
    assert_eq!(command(&mut state, 2, "READY 1", now), "OK\n");
    assert_eq!(command(&mut state, 1, "START", now), "OK\n");
    let boss_cfg = state.game_config.clone();
    {
        let run = state.run.as_mut().unwrap();
        run.stage_index = 0;

        // 1. Normal Day + AncientEgypt -> preserved
        run.stages[0] = StageConfig { map: StageMap::Day, map_theme: MapTheme::AncientEgypt, flags: 2, base: 10.0, step: 1.0, zombie_pool: &[] };
        run.mutators.active_mutator_id = None;
        run.boss = None;
        assert_eq!(run.current_stage().map_theme, MapTheme::AncientEgypt);

        // 2. Boss active -> forced Classic
        run.boss = Some(BossState::new(&boss_cfg, Difficulty::Normal, 2));
        assert_eq!(run.current_stage().map_theme, MapTheme::Classic);
        run.boss = None;

        // 3. FULL_POOL, COLUMN_LIKE_YOU_SEE_EM, WATERWAY_TRACKS -> forced Classic
        for mutator_id in [FULL_POOL, COLUMN_LIKE_YOU_SEE_EM, WATERWAY_TRACKS] {
            run.stages[0].map = StageMap::Day;
            run.stages[0].map_theme = MapTheme::AncientEgypt;
            run.mutators.active_mutator_id = Some(mutator_id.into());
            assert_eq!(run.current_stage().map_theme, MapTheme::Classic, "mutator {mutator_id}");

            run.stages[0].map = StageMap::Night;
            run.stages[0].map_theme = MapTheme::DarkAges;
            run.mutators.active_mutator_id = Some(mutator_id.into());
            assert_eq!(run.current_stage().map_theme, MapTheme::Classic, "dark_ages mutator {mutator_id}");
        }

        // 4. LIGHTNING_NIGHT + AncientEgypt -> forced Classic
        run.stages[0].map = StageMap::Day;
        run.stages[0].map_theme = MapTheme::AncientEgypt;
        run.mutators.active_mutator_id = Some(LIGHTNING_NIGHT.into());
        assert_eq!(run.current_stage().map_theme, MapTheme::Classic);

        // 5. LIGHTNING_NIGHT + DarkAges -> PRESERVED!
        run.stages[0].map = StageMap::Night;
        run.stages[0].map_theme = MapTheme::DarkAges;
        run.mutators.active_mutator_id = Some(LIGHTNING_NIGHT.into());
        assert_eq!(run.current_stage().map_theme, MapTheme::DarkAges);
    }

    // 6. STAGE line includes trailing map_theme (2 for DarkAges)
    let sync = command(&mut state, 1, "SYNC 0", now);
    let stage_line = sync.lines().find(|l| l.starts_with("STAGE ")).expect("STAGE line");
    let tokens: Vec<&str> = stage_line.split_whitespace().collect();
    assert_eq!(tokens.last().copied(), Some("2"), "expected DarkAges=2 at end of STAGE line: {stage_line}");
}

#[cfg(feature = "online-server")]
#[test]
fn score_early_defeat_records_only_reached_stage_in_stats_and_route() {
    let now = Instant::now();
    let settings = RoomSettings::hosted_with_mode(2, 1, true, crate::stage::GameMode::Score, "4e", "-").unwrap();
    let mut state = RoomState::new("early-defeat".into(), settings, now);
    let dir = std::env::temp_dir().join(format!("score-route-{}", uuid::Uuid::new_v4()));
    let path = dir.join("stats.db");
    let (service, drain) = crate::stats::Service::start(&path).unwrap();
    state.stats_tx = Some(service.writer.clone());
    state.speedrun.enabled = true;
    state.admit(1, super::RoomAdmission::Host(super::MemberProfile {
        extensions: &[], key: "k1", identity: "id1", avatar: "0", name_hex: "5031", sunflower_trophy: 0,
    }), now).unwrap();
    state.set_leaderboard(1, Some("test".into()), true);
    assert_eq!(command(&mut state, 1, "START", now), "OK\n");
    let run = state.run.as_ref().unwrap();
    assert_eq!(run.score_plans.len(), 4);
    let map = run.current_stage().map;
    assert_eq!(command(&mut state, 1, "LOAD 1", now), "OK\n");
    for i in 0..state.member(1).augments.len() {
        let tier = state.member(1).augments[i].tier;
        let skip = format!("AUGMENT 1 {} {tier} 1 0 3 -", i + 1);
        assert_eq!(command(&mut state, 1, &skip, now), "OK\n");
    }
    for action in ["PICK 1", "PREP_READY 1"] {
        assert_eq!(command(&mut state, 1, action, now), "OK\n");
    }
    let breach = "M 1 BREACH 1 0 2 200 0 0 0 0 0 0 ELEMENT 0 0 0 0 0 0 0 -1 -1 0 0 0 0 0";
    assert_eq!(command(&mut state, 1, breach, now), "BREACHED 1\n");
    let after = now + Duration::from_secs(12);
    state.tick(after);
    let payload = state.take_speedrun_submission().unwrap();
    assert_eq!(payload["result"], "defeat");
    assert_eq!(payload["reached_stage"], 1);
    let stages = payload["stages"].as_array().unwrap();
    assert_eq!(stages.len(), 1);
    assert_eq!(stages[0]["stage"], 1);
    assert_eq!(stages[0]["terrain_id"], crate::score_mode::terrain_id(map));
    assert_eq!(stages[0]["terrain_short_name"], map.meta().short_name);

    state.return_to_waiting(false, after);
    drop(drain); // Flush the real writer before reading match_stages.
    drop(service);
    let db = rusqlite::Connection::open(&path).unwrap();
    let (count, stage, level): (i64, i64, String) = db.query_row(
        "SELECT count(*), min(stage_index), min(level_id) FROM match_stages WHERE match_id = ?1",
        [payload["match_id"].as_str().unwrap()], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
    ).unwrap();
    assert_eq!((count, stage, level.as_str()), (1, 1, map.meta().id));
    drop(db);
    std::fs::remove_dir_all(dir).unwrap();
}

#[cfg(feature = "online-server")]
#[test]
fn stats_stage_records_ancient_egypt_and_fallbacks() {
    use crate::stage::{FULL_POOL, LIGHTNING_NIGHT, MapTheme, StageConfig, StageMap, WATERWAY_TRACKS};

    let cfg_json = r#"{
        "mapThemes": [{
            "id": "ancient_egypt",
            "themeId": 1,
            "baseMap": "day",
            "extSlot": 32,
            "raceWeight": 100,
            "scoreWeight": 100,
            "raceMinStage": 1,
            "raceMaxStage": 1,
            "raceMaxPerRun": 1,
            "scoreAllowedStages": [1, 2, 3, 4]
        }]
    }"#;
    let forced_cfg = std::sync::Arc::new(crate::game_config::GameConfig::parse(cfg_json.as_bytes()).unwrap());
    let mut full_ext = vec![0u64; 33];
    full_ext[32] = 0x1111_2222;
    let draw = |seed, extensions: &[u64], index| {
        crate::stage::roll_stage_map_theme(
            StageMap::Day, index,
            crate::stage::ThemeDraw::Race { difficulty: crate::stage::Difficulty::Fast, used: &[0; 256] },
            &forced_cfg, extensions, seed,
        )
    };
    // Equal weights. Stage 1 rolls 47 (classic) and 190 (Egypt), respectively.
    assert_eq!(draw(1, &full_ext, 0), MapTheme::Classic);
    assert_eq!(draw(0, &full_ext, 0), MapTheme::AncientEgypt);
    assert_eq!(draw(0, &[], 0), MapTheme::Classic);
    assert_eq!(forced_cfg.map_themes()[0].gates.race_max_stage, Some(1));
    assert_eq!(draw(0, &full_ext, 1), MapTheme::Classic);

    // 1. All seats have slot 32 -> AncientEgypt recorded as "ancient_egypt"
    let now = Instant::now();
    let settings = RoomSettings::hosted(2, 0, "4567797074", "-").unwrap();
    let mut state = RoomState::with_game_config("egypt-ok".into(), settings, now, forced_cfg.clone());
    let (tx, rx) = std::sync::mpsc::sync_channel(4);
    state.stats_tx = Some(tx);
    state.admit(1, super::RoomAdmission::Host(super::MemberProfile {
        extensions: &full_ext, key: "k1", identity: "i1", avatar: "0", name_hex: "5031", sunflower_trophy: 0,
    }), now).unwrap();
    state.admit(2, super::RoomAdmission::Join {
        profile: super::MemberProfile {
            extensions: &full_ext, key: "k2", identity: "i2", avatar: "0", name_hex: "5032", sunflower_trophy: 0,
        },
        password_hex: "-",
    }, now).unwrap();
    assert_eq!(command(&mut state, 2, "READY 1", now), "OK\n");
    assert_eq!(command(&mut state, 1, "START", now), "OK\n");
    // START chooses a random seed. Pin the stage for the independent persistence check.
    let run = state.run.as_mut().unwrap();
    run.stages[0].map_theme = MapTheme::AncientEgypt;
    run.mutators.active_mutator_id = None;
    state.stats.as_mut().unwrap().stages.clear();
    // Also test prepare_stage directly with mutator registry cleared so no random mutator fires
    state.stage_mutator_registry.clear();
    state.prepare_stage(now, true, 42);
    assert_eq!(state.stats.as_ref().unwrap().stages.last().unwrap().level, "ancient_egypt");
    state.finish(now, 'D');
    state.return_to_waiting(false, now);
    let event = rx.try_recv().unwrap();
    assert_eq!(event.stages.last().unwrap().level, "ancient_egypt");

    // 2. Missing slot 32 on seat 2 -> falls back to Classic "day"
    let settings2 = RoomSettings::hosted(2, 0, "4567797074", "-").unwrap();
    let mut state2 = RoomState::with_game_config("egypt-miss".into(), settings2, now, forced_cfg.clone());
    state2.stage_mutator_registry.clear();
    let (tx2, rx2) = std::sync::mpsc::sync_channel(4);
    state2.stats_tx = Some(tx2);
    state2.admit(1, super::RoomAdmission::Host(super::MemberProfile {
        extensions: &full_ext, key: "k1", identity: "i1", avatar: "0", name_hex: "5031", sunflower_trophy: 0,
    }), now).unwrap();
    state2.admit(2, super::RoomAdmission::Join {
        profile: super::MemberProfile {
            extensions: &[], key: "k2", identity: "i2", avatar: "0", name_hex: "5032", sunflower_trophy: 0,
        },
        password_hex: "-",
    }, now).unwrap();
    assert_eq!(command(&mut state2, 2, "READY 1", now), "OK\n");
    assert_eq!(command(&mut state2, 1, "START", now), "OK\n");
    state2.finish(now, 'D');
    state2.return_to_waiting(false, now);
    let event2 = rx2.try_recv().unwrap();
    assert_eq!(event2.stages[0].level, "day");

    // 3. Conflicting mutators on AncientEgypt (LIGHTNING_NIGHT -> "day", FULL_POOL -> "pool", WATERWAY_TRACKS -> "waterway_tracks")
    for (mutator, expected_level) in [
        (LIGHTNING_NIGHT, "day"),
        (FULL_POOL, "pool"),
        (WATERWAY_TRACKS, "waterway_tracks"),
    ] {
        let settings3 = RoomSettings::hosted(2, 0, "4567797074", "-").unwrap();
        let mut state3 = RoomState::with_game_config("egypt-mut".into(), settings3, now, forced_cfg.clone());
        state3.stage_mutator_registry = vec![crate::stage_mutator::StageMutatorEntry {
            id: mutator.to_string(),
            base_weight: 100.0,
            min_stage: 1,
            max_stage: 10,
            enabled: true,
        }];
        let (tx3, _rx3) = std::sync::mpsc::sync_channel(4);
        state3.stats_tx = Some(tx3);
        state3.admit(1, super::RoomAdmission::Host(super::MemberProfile {
            extensions: &full_ext, key: "k1", identity: "i1", avatar: "0", name_hex: "5031", sunflower_trophy: 0,
        }), now).unwrap();
        state3.admit(2, super::RoomAdmission::Join {
            profile: super::MemberProfile {
                extensions: &full_ext, key: "k2", identity: "i2", avatar: "0", name_hex: "5032", sunflower_trophy: 0,
            },
            password_hex: "-",
        }, now).unwrap();
        assert_eq!(command(&mut state3, 2, "READY 1", now), "OK\n");
        assert_eq!(command(&mut state3, 1, "START", now), "OK\n");
        // Force deterministic AncientEgypt + specific active mutator via Score-like plan or direct mutator setup
        {
            let run = state3.run.as_mut().unwrap();
            run.stages[0] = StageConfig { map: StageMap::Day, map_theme: MapTheme::AncientEgypt, flags: 1, base: 2.5, step: 1.5, zombie_pool: &[] };
            run.score_plans = vec![crate::score_mode::ScoreStagePlan {
                map: StageMap::Day,
                map_theme: MapTheme::AncientEgypt,
                mutator_id: Some(mutator.to_string()),
            }];
            state3.settings.game_mode = crate::stage::GameMode::Score;
        }
        state3.prepare_stage(now, true, 99);
        assert_eq!(
            state3.stats.as_ref().unwrap().stages.last().unwrap().level,
            expected_level,
            "mutator {mutator} should fall back to {expected_level}"
        );
    }
}

#[test]
fn race_finish_damage_only_counts_effective_boss_hp_and_resets_next_run() {
    use crate::boss_zomboss::BossAction;

    let (mut room, now) = room(&["2", "0", "27015", "-", "-"]);
    room.stage_mutator_registry.clear();
    join(&mut room, 2, "guest-key", "guest-id", "-", now).unwrap();
    for conn in [1, 2] {
        command(&mut room, conn, "SYNC RESULTS", now);
    }
    start(&mut room, now, &[2]);
    room.run.as_mut().unwrap().stages.truncate(2);

    // Stage 1 (regular): local damage, cross-seat element damage, and confirmed support.
    assert_eq!(command(&mut room, 1, "M 1 DAMAGE 1 15000", now), "OK\n");
    assert_eq!(command(&mut room, 2, "M 1 DAMAGE 1 22000", now), "OK\n");
    room.member_mut(1).has_glacial_epoch = true;
    assert_eq!(command(&mut room, 1, "M 1 ICECAST 5 20 40 1", now), "ICECASTED 5\n");
    assert_eq!(command(&mut room, 2, "M 1 ICEDAMAGE 1 1 5 900", now), "OK\n");
    assert_eq!(command(&mut room, 1, "M 1 GIFT 1 2", now), "GIFTED 1\n");
    for seat in [1, 2] {
        assert_eq!(command(&mut room, seat, "M 1 CARDREADY", now), "OK\n");
    }
    assert_eq!(command(&mut room, 1, "M 1 GIFTCARD 2 2 0 -1 50", now), "GIFTED 2\n");
    let _ = command(&mut room, 2, "SYNC RESULTS", now);
    for id in [1, 2] {
        assert_eq!(command(&mut room, 2, &format!("M 1 ACKS 1 {id}"), now), "OK\n");
    }
    assert_eq!(command(&mut room, 1, "M 1 CLEAR 0 1 18000", now), "OK\n");
    assert_eq!(command(&mut room, 2, "M 1 CLEAR 0 1 25000", now), "OK\n");

    // Advance to Stage 2 (final Zomboss stage).
    let next = now + Duration::from_secs(5);
    assert!(command(&mut room, 1, "SYNC RESULTS", next).contains("ROOM L 2 "));
    for conn in [1, 2] {
        assert_eq!(command(&mut room, conn, "LOAD 2", next), "OK\n");
    }
    for conn in [1, 2] {
        let seat = room.connection_seat(conn).unwrap();
        let tiers: Vec<_> = room.member(seat).augments.iter().map(|slot| slot.tier).collect();
        for (index, tier) in tiers.into_iter().enumerate() {
            assert_eq!(command(&mut room, conn, &format!("AUGMENT 2 {} {tier} 1 0 3 -", index + 1), next), "OK\n");
        }
        assert_eq!(command(&mut room, conn, "PICK 2", next), "OK\n");
    }

    // Background spawner mob damage reported via DAMAGE must NOT enter Race RESULTROW.
    assert_eq!(command(&mut room, 1, "M 2 DAMAGE 1 99999", next), "OK\n");
    assert_eq!(command(&mut room, 2, "M 2 DAMAGE 1 88888", next), "OK\n");

    let (max_hp, cap) = {
        let boss = room.run.as_ref().unwrap().boss.as_ref().unwrap();
        let cap = ((u64::from(boss.max_hp) * u64::from(boss.config.max_damage_percent_per_bend)) / 100).max(1) as u32;
        (boss.max_hp, cap)
    };

    // Bend 1 (P1 -> P2): seat 1 deals cap/2, seat 2 overflows the 20% bend cap; duplicate seq & stale action_seq ignored.
    {
        let boss = room.run.as_mut().unwrap().boss.as_mut().unwrap();
        boss.action = BossAction::HeadDown;
        boss.action_seq = 1;
        boss.head_down_action_seq = Some(1);
        boss.head_down_damage = 0;
    }
    let seat1_b1 = cap / 2;
    let seat2_b1_expected = cap - seat1_b1;
    assert_eq!(command(&mut room, 1, &format!("M 2 BOSS_DMG 1 {seat1_b1} 1"), next), "OK\n");
    // Duplicate seq 1 must not double count.
    assert_eq!(command(&mut room, 1, &format!("M 2 BOSS_DMG 1 {seat1_b1} 1"), next), "OK\n");
    // Overflow beyond 20% bend cap must clamp to seat2_b1_expected.
    assert_eq!(command(&mut room, 2, &format!("M 2 BOSS_DMG 1 {} 1", cap + 50000), next), "OK\n");
    // Stale action_seq after bend ended must contribute 0.
    assert_eq!(command(&mut room, 1, "M 2 BOSS_DMG 2 9000 1", next), "OK\n");

    let mut expected_seat1 = u64::from(seat1_b1);
    let mut expected_seat2 = u64::from(seat2_b1_expected);
    let mut seq1 = 3u64;
    let mut seq2 = 2u64;
    let mut action_seq = 2u64;

    // Drain remaining HP across bends until lethal killing blow (with huge overflow on final hit).
    while !room.run.as_ref().unwrap().boss.as_ref().unwrap().is_dead() {
        let hp_before = room.run.as_ref().unwrap().boss.as_ref().unwrap().hp;
        {
            let boss = room.run.as_mut().unwrap().boss.as_mut().unwrap();
            boss.action = BossAction::HeadDown;
            boss.action_seq = action_seq;
            boss.head_down_action_seq = Some(action_seq);
            boss.head_down_damage = 0;
        }
        if action_seq % 2 == 0 {
            // Alternate seats; send excessive amount to exercise phase-floor and lethal-HP clamping.
            assert_eq!(command(&mut room, 1, &format!("M 2 BOSS_DMG {seq1} {} {action_seq}", cap + 99999), next), "OK\n");
            let hp_after = room.run.as_ref().unwrap().boss.as_ref().unwrap().hp;
            expected_seat1 += u64::from(hp_before - hp_after);
            seq1 += 1;
        } else {
            assert_eq!(command(&mut room, 2, &format!("M 2 BOSS_DMG {seq2} {} {action_seq}", cap + 99999), next), "OK\n");
            let hp_after = room.run.as_ref().unwrap().boss.as_ref().unwrap().hp;
            expected_seat2 += u64::from(hp_before - hp_after);
            seq2 += 1;
        }
        action_seq += 1;
    }
    assert_eq!(expected_seat1 + expected_seat2, u64::from(max_hp));

    // Late hit after boss death contributes 0.
    assert_eq!(command(&mut room, 2, &format!("M 2 BOSS_DMG {seq2} 50000 {action_seq}"), next), "OK\n");

    assert_eq!(command(&mut room, 1, "M 2 CLEAR 0 1 123456", next), "OK\n");
    assert_eq!(command(&mut room, 2, "M 2 CLEAR 0 1 654321", next), "OK\n");
    let snapshot = command(&mut room, 1, "SYNC RESULTS", next);
    assert!(snapshot.contains("RESULTS V 10000\n"), "{snapshot}");
    assert!(
        snapshot.contains(&format!(
            "RESULTROW 1 486f7374 {expected_seat1} 80 1\nRESULTROW 2 4775657374 {expected_seat2} 0 0\n"
        )),
        "{snapshot}"
    );

    // Returning to waiting and starting a new run resets boss damage to 0.
    for conn in [1, 2] {
        assert_eq!(command(&mut room, conn, "PING", next + Duration::from_secs(5)), "PONG\n");
    }
    let reset_at = next + Duration::from_secs(10);
    assert!(command(&mut room, 1, "SYNC RESULTS", reset_at).contains("ROOM W 0 "));
    assert_eq!(command(&mut room, 2, "READY 1", reset_at), "OK\n");
    assert_eq!(command(&mut room, 1, "START", reset_at), "OK\n");
    let rows = &room.run.as_ref().unwrap().results.rows;
    assert_eq!(rows[&1].damage, 0);
    assert_eq!(rows[&2].damage, 0);
}

#[test]
fn race_boss_damage_coop_merges_into_primary_seat_without_extra_row() {
    use crate::boss_zomboss::{BossAction, BossState};
    use crate::stage::Difficulty;

    let (mut room, now) = room(&["2", "0", "27015", "-", "-"]);
    room.stage_mutator_registry.clear();
    join(&mut room, 2, "partner-key", "partner-id", "-", now).unwrap();
    for player in [1, 2] {
        assert_eq!(command(&mut room, player, "COOP_CAP 1 2", now), "COOP_CAPABLE 1 2\n");
    }
    assert_eq!(command(&mut room, 1, "COOP_INVITE 2 2", now), "OK\n");
    assert_eq!(command(&mut room, 2, "COOP_REPLY 1 1", now), "OK\n");
    join(&mut room, 3, "solo-key", "solo-id", "-", now).unwrap();
    for conn in [1, 3] {
        command(&mut room, conn, "SYNC RESULTS", now);
    }
    start(&mut room, now, &[3]);
    room.run.as_mut().unwrap().stages.truncate(1);

    let mut boss = BossState::new(&room.game_config, Difficulty::Fast, 2);
    boss.max_hp = 10_000;
    boss.hp = 10_000;
    boss.phase = 3;
    boss.action = BossAction::HeadDown;
    boss.action_seq = 1;
    boss.head_down_action_seq = Some(1);
    boss.config.max_damage_percent_per_bend = 100;
    room.run.as_mut().unwrap().boss = Some(boss);

    // Seat 1's board sends combined 1P + 2P hits via seat 1's connection.
    assert_eq!(command(&mut room, 1, "M 1 BOSS_DMG 1 3500 1", now), "OK\n");
    assert_eq!(command(&mut room, 1, "M 1 BOSS_DMG 2 2500 1", now), "OK\n");
    // Seat 2 deals finishing blow with overflow.
    assert_eq!(command(&mut room, 3, "M 1 BOSS_DMG 1 9000 1", now), "OK\n");
    assert!(room.run.as_ref().unwrap().boss.as_ref().unwrap().is_dead());

    assert_eq!(command(&mut room, 1, "M 1 CLEAR 0 1 77777", now), "OK\n");
    assert_eq!(command(&mut room, 3, "M 1 CLEAR 0 1 88888", now), "OK\n");

    for viewer in [1, 2, 3] {
        let sync_cmd = if viewer == 2 { "SYNC" } else { "SYNC RESULTS" };
        let snap = command(&mut room, viewer, sync_cmd, now);
        let rows: Vec<_> = snap.lines().filter(|l| l.starts_with("RESULTROW ")).collect();
        assert_eq!(rows.len(), 2, "coop partner must not create a 3rd row: {snap}");
        assert_eq!(rows[0], "RESULTROW 1 486f7374 6000 0 0");
        assert_eq!(rows[1], "RESULTROW 2 4775657374 4000 0 0");
    }
}

#[test]
fn race_defeat_before_boss_is_zero_and_during_boss_preserves_effective_damage() {
    use crate::boss_zomboss::{BossAction, BossState};
    use crate::stage::Difficulty;

    // Case A: Defeat before reaching boss stage -> all seats show 0 damage.
    {
        let (mut room, now) = room(&["2", "0", "27015", "-", "-"]);
        room.stage_mutator_registry.clear();
        join(&mut room, 2, "guest-key", "guest-id", "-", now).unwrap();
        for conn in [1, 2] {
            command(&mut room, conn, "SYNC RESULTS", now);
        }
        start(&mut room, now, &[2]);
        assert!(room.run.as_ref().unwrap().boss.is_none());
        assert_eq!(command(&mut room, 1, "M 1 DAMAGE 1 12000", now), "OK\n");
        assert_eq!(command(&mut room, 2, "M 1 DAMAGE 1 9500", now), "OK\n");
        assert_eq!(
            command(&mut room, 2, "M 1 BREACH 1 4 0 38 12 0 0 0 0 0 ELEMENT 0 0 0 0 0 0 0 -1 -1 0 0 0 0 0", now),
            "BREACHED 1\n"
        );
        assert_eq!(command(&mut room, 1, "M 1 DAMAGEDONE 1 15000", now), "OK\n");
        assert_eq!(command(&mut room, 2, "M 1 DAMAGEDONE 1 11000", now), "OK\n");
        for conn in [1, 2] {
            assert_eq!(command(&mut room, conn, "PING", now + Duration::from_secs(6)), "PONG\n");
        }
        let end = now + Duration::from_secs(11);
        let snap = command(&mut room, 1, "SYNC RESULTS", end);
        assert!(snap.contains("RESULTS D 10000\n"), "{snap}");
        assert!(snap.contains("RESULTROW 1 486f7374 0 0 0\n"), "{snap}");
        assert!(snap.contains("RESULTROW 2 4775657374 0 0 0\n"), "{snap}");
    }

    // Case B: Defeat during boss stage -> preserves exact effective damage dealt before wipe.
    {
        let (mut room, now) = room(&["2", "0", "27015", "-", "-"]);
        room.stage_mutator_registry.clear();
        join(&mut room, 2, "guest-key", "guest-id", "-", now).unwrap();
        for conn in [1, 2] {
            command(&mut room, conn, "SYNC RESULTS", now);
        }
        start(&mut room, now, &[2]);
        let mut boss = BossState::new(&room.game_config, Difficulty::Normal, 2);
        boss.action = BossAction::HeadDown;
        boss.action_seq = 1;
        boss.head_down_action_seq = Some(1);
        boss.head_down_damage = 0;
        let max_hp = boss.max_hp;
        room.run.as_mut().unwrap().boss = Some(boss);

        assert_eq!(command(&mut room, 1, "M 1 DAMAGE 1 50000", now), "OK\n");
        assert_eq!(command(&mut room, 1, "M 1 BOSS_DMG 1 3500 1", now), "OK\n");
        assert_eq!(command(&mut room, 2, "M 1 BOSS_DMG 1 1200 1", now), "OK\n");
        let hp_after_hits = room.run.as_ref().unwrap().boss.as_ref().unwrap().hp;
        assert_eq!(max_hp - hp_after_hits, 4700);

        // Breach defeat on last seat.
        assert_eq!(
            command(&mut room, 2, "M 1 BREACH 1 4 0 38 12 0 0 0 0 0 ELEMENT 0 0 0 0 0 0 0 -1 -1 0 0 0 0 0", now),
            "BREACHED 1\n"
        );
        // Late BOSS_DMG after defeat must be ignored.
        assert_eq!(command(&mut room, 1, "M 1 BOSS_DMG 2 9000 1", now), "OK\n");
        assert_eq!(command(&mut room, 1, "M 1 DAMAGEDONE 1 80000", now), "OK\n");
        assert_eq!(command(&mut room, 2, "M 1 DAMAGEDONE 1 60000", now), "OK\n");

        for conn in [1, 2] {
            assert_eq!(command(&mut room, conn, "PING", now + Duration::from_secs(6)), "PONG\n");
        }
        let end = now + Duration::from_secs(11);
        let snap = command(&mut room, 1, "SYNC RESULTS", end);
        assert!(snap.contains("RESULTS D 10000\n"), "{snap}");
        assert!(snap.contains("RESULTROW 1 486f7374 3500 0 0\n"), "{snap}");
        assert!(snap.contains("RESULTROW 2 4775657374 1200 0 0\n"), "{snap}");
    }
}

#[test]
fn race_sparse_seat_kick_vote_eviction_preserves_boss_damage_without_shifting() {
    use crate::boss_zomboss::BossAction;

    let (mut room, now) = room(&["4", "0", "27015", "-", "-"]);
    room.stage_mutator_registry.clear();
    for (conn, key, id) in [(2, "k2", "i2"), (3, "k3", "i3"), (4, "k4", "i4")] {
        join(&mut room, conn, key, id, "-", now).unwrap();
    }
    for conn in 1..=4 {
        command(&mut room, conn, "SYNC RESULTS", now);
    }
    start(&mut room, now, &[2, 3, 4]);
    room.run.as_mut().unwrap().stages.truncate(2);

    // Stage 1: Seat 2 reports regular damage then disconnects and is vote-evicted before boss stage.
    assert_eq!(command(&mut room, 2, "M 1 DAMAGE 1 5000", now), "OK\n");
    room.disconnect(2, now);
    room.evict_offline_seat(2, now);
    for conn in [1, 3, 4] {
        assert_eq!(command(&mut room, conn, "M 1 CLEAR 0 1 1000", now), "OK\n");
    }

    // Advance to Stage 2 (boss stage) with sparse seats {1, 3, 4}.
    let next = now + Duration::from_secs(5);
    assert!(command(&mut room, 1, "SYNC RESULTS", next).contains("ROOM L 2 "));
    for conn in [1, 3, 4] {
        assert_eq!(command(&mut room, conn, "LOAD 2", next), "OK\n");
    }
    for conn in [1, 3, 4] {
        let seat = room.connection_seat(conn).unwrap();
        let tiers: Vec<_> = room.member(seat).augments.iter().map(|slot| slot.tier).collect();
        for (index, tier) in tiers.into_iter().enumerate() {
            assert_eq!(command(&mut room, conn, &format!("AUGMENT 2 {} {tier} 1 0 3 -", index + 1), next), "OK\n");
        }
        assert_eq!(command(&mut room, conn, "PICK 2", next), "OK\n");
    }

    let max_hp = {
        let boss = room.run.as_mut().unwrap().boss.as_mut().unwrap();
        boss.max_hp = 12_000;
        boss.hp = 12_000;
        boss.phase = 3;
        boss.config.max_damage_percent_per_bend = 100;
        boss.action = BossAction::HeadDown;
        boss.action_seq = 1;
        boss.head_down_action_seq = Some(1);
        boss.head_down_damage = 0;
        boss.max_hp
    };

    // Seat 3 deals 4000 effective boss damage, then disconnects and is evicted mid-boss-fight.
    assert_eq!(command(&mut room, 3, "M 2 BOSS_DMG 1 4000 1", next), "OK\n");
    room.disconnect(3, next);
    room.evict_offline_seat(3, next);

    // Seats 1 and 4 finish the boss (with overflow on seat 4's killing blow).
    assert_eq!(command(&mut room, 1, "M 2 BOSS_DMG 1 5000 1", next), "OK\n");
    assert_eq!(command(&mut room, 4, "M 2 BOSS_DMG 1 9999 1", next), "OK\n");
    assert!(room.run.as_ref().unwrap().boss.as_ref().unwrap().is_dead());
    assert_eq!(command(&mut room, 1, "M 2 CLEAR 0 1 99999", next), "OK\n");
    assert_eq!(command(&mut room, 4, "M 2 CLEAR 0 1 99999", next), "OK\n");

    let snap = command(&mut room, 1, "SYNC RESULTS", next);
    assert!(snap.contains("RESULTS V 10000\n"), "{snap}");
    assert!(snap.contains("RESULTROW 1 486f7374 5000 0 0\n"), "{snap}");
    assert!(snap.contains("RESULTROW 2 4775657374 0 0 0\n"), "{snap}");
    assert!(snap.contains("RESULTROW 3 4775657374 4000 0 0\n"), "{snap}");
    assert!(snap.contains("RESULTROW 4 4775657374 3000 0 0\n"), "{snap}");
    assert_eq!(5000 + 0 + 4000 + 3000, max_hp);
}

#[test]
fn score_mode_finish_damage_regression_preserves_local_and_remote_totals() {
    let (mut room, now) = room(&["3", "1", "27015", "-", "-"]);
    room.stage_mutator_registry.clear();
    join(&mut room, 2, "guest-two-key", "guest-two-id", "-", now).unwrap();
    join(&mut room, 3, "guest-three-key", "guest-three-id", "-", now).unwrap();
    for conn in 1..=3 {
        command(&mut room, conn, "SYNC RESULTS", now);
    }
    start(&mut room, now, &[2, 3]);
    room.settings.game_mode = crate::stage::GameMode::Score;
    room.run.as_mut().unwrap().stages.truncate(1);

    assert_eq!(command(&mut room, 1, "M 1 DAMAGE 1 7", now), "OK\n");
    assert_eq!(command(&mut room, 2, "M 1 DAMAGE 1 8", now), "OK\n");
    room.member_mut(2).has_glacial_epoch = true;
    assert_eq!(command(&mut room, 2, "M 1 ICECAST 9 20 40 1", now), "ICECASTED 9\n");
    assert_eq!(
        command(&mut room, 2, "M 1 BREACH 1 4 2 38 12 0 0 0 0 0 ELEMENT 2 1 10000 250 0 0 90000 20 2 360 0 0 0 0", now),
        "BREACHED 1\n"
    );
    assert_eq!(command(&mut room, 2, "LEAVE", now), "LEFT\n");
    assert!(command(&mut room, 3, "SYNC RESULTS", now).contains("ZOMBIE 2 1 "));
    assert_eq!(command(&mut room, 1, "M 1 ICEDAMAGE 1 2 9 6", now), "OK\n");
    assert_eq!(command(&mut room, 3, "M 1 ACKZ 2 1", now), "OK\n");
    assert_eq!(command(&mut room, 3, "M 1 BURNDAMAGE 1 2 1 20 2 6", now), "OK\n");
    assert_eq!(command(&mut room, 1, "M 1 CLEAR 0 1 14", now), "OK\n");
    assert_eq!(command(&mut room, 3, "M 1 CLEAR 1 1 2", now), "OK\n");

    let snap = command(&mut room, 1, "SYNC RESULTS", now);
    assert!(snap.contains("RESULTS V 10000\n"), "{snap}");
    assert!(
        snap.contains("RESULTROW 1 486f7374 14 0 0\nRESULTROW 2 4775657374 20 0 0\nRESULTROW 3 4775657374 2 0 0\n"),
        "{snap}"
    );
}

#[test]
fn observer_and_coop_2p_accept_sync_results_anim_forms() {
    let (mut state, now) = two_coop_lawns();
    let room_id = state.id.clone();
    state
        .handshake_v4(
            99,
            false,
            "host-secret",
            &["WATCH", super::ROOM_HANDSHAKE_VERSION, &room_id, "obs-sync-k", "obs-sync-id", "0", "4f6273", "-", "0"],
            now,
        )
        .unwrap();

    // Observer (conn 99) and Coop 2P (conn 2) must accept SYNC RESULTS / ANIM / <rev>.
    for conn in [99u64, 2u64] {
        let r1 = command(&mut state, conn, "SYNC RESULTS", now);
        assert!(!r1.starts_with("ERR "), "conn={conn} SYNC RESULTS failed: {r1}");
        let r2 = command(&mut state, conn, "SYNC RESULTS ANIM", now);
        assert!(!r2.starts_with("ERR "), "conn={conn} SYNC RESULTS ANIM failed: {r2}");
        let rev = r2
            .lines()
            .find_map(|l| l.strip_prefix("SYNC_REV "))
            .and_then(|s| s.parse::<u64>().ok())
            .expect("expected SYNC_REV");
        let r3 = command(&mut state, conn, &format!("SYNC RESULTS ANIM {rev}"), now);
        assert!(r3.starts_with("SYNC_OK "), "conn={conn} expected SYNC_OK, got: {r3}");
    }
}

#[test]
fn concurrent_choosing_prismatic_pact_deduplicates_without_truncating_valid_stats() {
    let (mut state, now) = room(&["2", "1", "27015", "-", "-"]);
    join(&mut state, 2, "k2", "i2", "-", now).unwrap();
    assert_eq!(command(&mut state, 2, "READY 1", now), "OK\n");
    assert_eq!(command(&mut state, 1, "START", now), "OK\n");
    assert_eq!(command(&mut state, 1, "LOAD 1", now), "OK\n");
    assert_eq!(command(&mut state, 2, "LOAD 1", now), "OK\n");
    assert!(state.phase == super::Phase::Choosing);

    // Seed both seats with a PactLocked prismatic slot for the same affix (concurrent Choosing).
    for seat in [1usize, 2usize] {
        let slot = &mut state.member_mut(seat).augments[0];
        slot.tier = 3;
        slot.draft.slots[0].frame_state = crate::hex_corruption::HexSlotFrameState::PactLocked;
        slot.draft.slots[0].pollution_id = Some("nano_repair".into());
    }
    assert_eq!(
        command(&mut state, 1, "AUGMENT 1 1 3 1 0 0 - starfruit-starlight pea-rapid-fire sun-shroom-colony-resonance", now),
        "OK\n"
    );
    assert_eq!(
        command(&mut state, 1, "AUGMENT 1 1 3 2 0 1 starfruit-starlight starfruit-starlight pea-rapid-fire sun-shroom-colony-resonance", now),
        "OK\n"
    );
    assert_eq!(
        command(&mut state, 2, "AUGMENT 1 1 3 1 0 0 - starfruit-starlight pea-rapid-fire sun-shroom-colony-resonance", now),
        "OK\n"
    );
    assert_eq!(
        command(&mut state, 2, "AUGMENT 1 1 3 2 0 1 starfruit-starlight starfruit-starlight pea-rapid-fire sun-shroom-colony-resonance", now),
        "OK\n"
    );

    let pacts = &state.run.as_ref().unwrap().team_pact_stats;
    assert_eq!(
        pacts.iter().filter(|e| e.id == "nano_repair").count(),
        1,
        "concurrent prismatic pact pick must not duplicate entry"
    );
    // Add valid personal stat entries + duplicate personal prismatic; wire output must keep stats and dedup prismatic.
    state.member_mut(1).personal_corruptions.push(crate::hex_corruption::PersonalCorruptionEntry {
        id: "nano_repair".into(),
        tier: 3,
    });
    state.member_mut(1).personal_corruptions.push(crate::hex_corruption::PersonalCorruptionEntry {
        id: "corrupt_hp".into(),
        tier: 1,
    });
    let sync = command(&mut state, 1, "SYNC 0", now);
    let line = sync
        .lines()
        .find(|l| l.starts_with("PERSONAL_CORRUPTIONS 1 1 "))
        .expect("PERSONAL_CORRUPTIONS line");
    assert_eq!(line.matches("3:nano_repair").count(), 1, "{line}");
    assert!(line.contains("1:corrupt_hp"), "{line}");
}

#[test]
fn promote_host_falls_back_to_offline_1p_and_preserves_online_2p_and_observer() {
    let (mut state, now) = room(&["3", "0", "27015", "1", "4e", "-", "0"]);
    state.settings.port = None;
    join(&mut state, 2, "p2-key", "p2-id", "-", now).unwrap();
    join(&mut state, 3, "g2-key", "g2-id", "-", now).unwrap();
    let room_id = state.id.clone();
    state
        .handshake_v4(
            99,
            false,
            "host-secret",
            &["WATCH", super::ROOM_HANDSHAKE_VERSION, &room_id, "obs-k", "obs-id", "0", "4f6273", "-", "0"],
            now,
        )
        .unwrap();
    for c in [2u64, 3u64] {
        assert_eq!(command(&mut state, c, "COOP_CAP 1 2", now), "COOP_CAPABLE 1 2\n");
    }
    // Pair seat 3 (1P) with conn 2 (2P partner).
    assert_eq!(command(&mut state, 3, "COOP_INVITE 2 2", now), "OK\n");
    assert_eq!(command(&mut state, 2, "COOP_REPLY 1 3", now), "OK\n");
    assert_eq!(command(&mut state, 3, "READY 1", now), "OK\n");
    assert_eq!(command(&mut state, 1, "START", now), "OK\n");
    assert_eq!(command(&mut state, 1, "LOAD 1", now), "OK\n");
    assert_eq!(command(&mut state, 3, "LOAD 1", now), "OK\n");
    for c in [1u64, 3u64] {
        let s = state.connection_seat(c).unwrap();
        for slot in &mut state.member_mut(s).augments {
            slot.draft.status = 3;
        }
        assert_eq!(command(&mut state, c, "PICK 1", now), "OK\n");
    }
    assert!(state.phase == super::Phase::Playing);
    let partner_seat = state.connection_seat(3).unwrap();
    state.member_mut(partner_seat).partner.as_mut().unwrap().pending_coin_credit = Some((55, 80));

    // Seat 3 (1P) transiently disconnects; then Host (Seat 1) leaves.
    state.disconnect(3, now);
    assert_eq!(command(&mut state, 1, "LEAVE", now), "LEFT\n");
    // Seat 3 (offline 1P) must be promoted so host_seat() is NOT None!
    assert_eq!(state.host_seat(), Some(partner_seat));
    // Online 2P & observer must NOT receive ERR CLOSED!
    let p2_sync = command(&mut state, 2, "SYNC 0", now);
    assert!(!p2_sync.starts_with("ERR "), "2P sync failed: {p2_sync}");
    assert!(p2_sync.contains("COOP_COINS_CREDIT 55 80\n"), "{p2_sync}");
    let obs_sync = command(&mut state, 99, "SYNC 0", now);
    assert!(!obs_sync.starts_with("ERR "), "observer sync failed: {obs_sync}");

    // 120s ALL_OFFLINE_ABORT must still trigger if all 1P seats stay offline.
    for sec in (5..=115).step_by(5) {
        let t = now + Duration::from_secs(sec);
        assert_eq!(command(&mut state, 99, "PING", t), "PONG\n");
        assert!(state.phase == super::Phase::Playing, "should not abort before 120s at {sec}s");
    }
    let t_abort = now + Duration::from_secs(122);
    assert_eq!(command(&mut state, 99, "PING", t_abort), "PONG\n");
    assert!(state.phase == super::Phase::Waiting, "120s all-offline abort must still run");

    // Reconnect takeover: when offline host exists and another 1P reconnects, online 1P takes host.
    let (mut state2, t0) = room(&["3", "0", "27015", "1", "4e", "-", "0"]);
    state2.settings.port = None;
    join(&mut state2, 2, "k2", "i2", "-", t0).unwrap();
    join(&mut state2, 3, "k3", "i3", "-", t0).unwrap();
    start(&mut state2, t0, &[2, 3]);
    state2.disconnect(2, t0);
    state2.disconnect(3, t0);
    assert_eq!(command(&mut state2, 1, "LEAVE", t0), "LEFT\n");
    assert_eq!(state2.host_seat(), Some(2));
    state2
        .admit(30, super::RoomAdmission::Resume { key: "k3", extensions: &[] }, t0 + Duration::from_secs(2))
        .unwrap();
    assert_eq!(state2.host_seat(), Some(3), "reconnecting online 1P must take over from offline host");
}

#[test]
fn score_mode_rush_wave_rejects_paused_and_enforces_capsule_cap() {
    let (mut state, now) = room(&["2", "0", "27015", "1", "4e", "-", "1"]);
    join(&mut state, 2, "k2", "i2", "-", now).unwrap();
    assert_eq!(command(&mut state, 2, "READY 1", now), "OK\n");
    assert_eq!(command(&mut state, 1, "START", now), "OK\n");
    assert_eq!(command(&mut state, 1, "LOAD 1", now), "OK\n");
    assert_eq!(command(&mut state, 2, "LOAD 1", now), "OK\n");
    for c in [1u64, 2u64] {
        let s = state.connection_seat(c).unwrap();
        for slot in &mut state.member_mut(s).augments {
            slot.draft.status = 3;
        }
        assert_eq!(command(&mut state, c, "PICK 1", now), "OK\n");
    }
    assert!(state.phase == super::Phase::Prep);
    assert_eq!(command(&mut state, 1, "PREP_READY 1", now), "OK\n");
    assert_eq!(command(&mut state, 2, "PREP_READY 1", now), "OK\n");
    assert!(state.phase == super::Phase::Playing);

    // Manual pause must reject RUSH_WAVE.
    assert_eq!(command(&mut state, 1, "M 1 PAUSE 1", now), "OK\n");
    assert_eq!(command(&mut state, 1, "M 1 RUSH_WAVE 1 1 5000", now), "REJECT 1\n");
    assert_eq!(command(&mut state, 1, "M 1 PAUSE 0", now), "OK\n");

    // Teammate offline (paused) must reject RUSH_WAVE.
    state.disconnect(2, now);
    assert_eq!(command(&mut state, 1, "M 1 RUSH_WAVE 1 1 5000", now), "REJECT 1\n");
    state
        .admit(20, super::RoomAdmission::Resume { key: "k2", extensions: &[] }, now)
        .unwrap();

    // Up to MAX_RUSH_CAPSULES succeed; (MAX_RUSH_CAPSULES + 1)-th is rejected.
    for seq in 1..=(super::MAX_RUSH_CAPSULES as u64) {
        let reply = command(&mut state, 1, &format!("M 1 RUSH_WAVE {seq} {seq} 5000"), now);
        assert!(reply.starts_with(&format!("RUSHED {seq} ")), "seq={seq} got {reply}");
    }
    let over = super::MAX_RUSH_CAPSULES as u64 + 1;
    assert_eq!(
        command(&mut state, 1, &format!("M 1 RUSH_WAVE {over} {over} 5000"), now),
        format!("REJECT {over}\n")
    );
}

#[test]
fn score_mode_remote_element_yeti_kills_award_public_score_once() {
    for (cmd_name, ok_prefix) in [
        ("BURNKILL", "BURNKILLED"),
        ("POISONKILL", "POISONKILLED"),
        ("PYROKILL", "PYROKILLED"),
    ] {
        let (mut state, now) = room(&["2", "0", "27015", "1", "4e", "-", "1"]);
        join(&mut state, 2, "k2", "i2", "-", now).unwrap();
        assert_eq!(command(&mut state, 2, "READY 1", now), "OK\n");
        assert_eq!(command(&mut state, 1, "START", now), "OK\n");
        assert_eq!(command(&mut state, 1, "LOAD 1", now), "OK\n");
        assert_eq!(command(&mut state, 2, "LOAD 1", now), "OK\n");
        for c in [1u64, 2u64] {
            let s = state.connection_seat(c).unwrap();
            for slot in &mut state.member_mut(s).augments {
                slot.draft.status = 3;
            }
            assert_eq!(command(&mut state, c, "PICK 1", now), "OK\n");
        }
        assert_eq!(command(&mut state, 1, "PREP_READY 1", now), "OK\n");
        assert_eq!(command(&mut state, 2, "PREP_READY 1", now), "OK\n");
        assert!(state.phase == super::Phase::Playing);

        state.run.as_mut().unwrap().yeti_event = Some(super::YetiEvent {
            wave_index: 2,
            target_seat: 1,
        });
        state.run.as_mut().unwrap().yeti_killed_this_stage = false;
        let base_public = state.run.as_ref().unwrap().team_public_score;
        let expected_yeti_score =
            crate::score_mode::ScoreModeConfig::from_game_config(&state.game_config).yeti_kill_score;

        // BURNKILL: breach a charmed Yeti (kind=19) with active fire; POISONKILL/PYROKILL: breach a
        // poisoned Buckethead (kind=4) that kills child target 77 of kind=19 (Yeti) on Seat 2.
        let (breach, expect_zombie) = if cmd_name == "BURNKILL" {
            (
                "M 1 BREACH 1 19 2 100 0 0 0 0 0 0 ELEMENT 2 1 10000 250 0 0 90000 20 1 360 0 0 0 0 CHARM 1 0 1 0 1350 100 100",
                "ZOMBIE 1 1 19 ",
            )
        } else {
            (
                "M 1 BREACH 1 4 2 100 0 0 0 0 0 0 ELEMENT 3 1 10000 250 0 0 90000 20 1 360 0 0 0 0",
                "ZOMBIE 1 1 4 ",
            )
        };
        assert_eq!(command(&mut state, 1, breach, now), "BREACHED 1\n");
        assert!(command(&mut state, 2, "SYNC 0", now).contains(expect_zombie));

        let kill_cmd = match cmd_name {
            "BURNKILL" => "M 1 BURNKILL 1 1 1 20 1 1 0".to_string(),
            "POISONKILL" => "M 1 POISONKILL 1 1 1 77 19 20 1 1 0".to_string(),
            "PYROKILL" => "M 1 PYROKILL 1 1 1 20 1 1 0 1 77 19 0".to_string(),
            _ => unreachable!(),
        };
        assert_eq!(command(&mut state, 2, &kill_cmd, now), format!("{ok_prefix} 1\n"));
        assert_eq!(
            state.run.as_ref().unwrap().team_public_score,
            base_public + expected_yeti_score,
            "{cmd_name} must award yeti_kill_score in Score Mode"
        );
        // Replay must not double-count.
        assert_eq!(command(&mut state, 2, &kill_cmd, now), format!("{ok_prefix} 1\n"));
        assert_eq!(
            state.run.as_ref().unwrap().team_public_score,
            base_public + expected_yeti_score,
            "{cmd_name} replay must not double-count yeti_kill_score"
        );
    }
}

#[test]
fn meteor_shower_alias_disabled_or_zero_weight_blocks_augment_and_reroll() {
    for cfg_json in [
        r#"{"meteorShower":{"enabled":false}}"#,
        r#"{"meteorShower":{"enabled":true,"weight":0}}"#,
    ] {
        let (mut state, now) = room(&["1", "0", "27015", "-", "-"]);
        state.game_config = std::sync::Arc::new(
            crate::game_config::GameConfig::parse(cfg_json.as_bytes()).unwrap(),
        );
        assert_eq!(command(&mut state, 1, "START", now), "OK\n");
        assert_eq!(command(&mut state, 1, "LOAD 1", now), "OK\n");
        assert!(state.phase == super::Phase::Choosing);
        let tier = state.member(1).augments[0].tier;

        // Direct AUGMENT containing family-lobber-meteor-rain must be rejected.
        assert_eq!(
            command(
                &mut state,
                1,
                &format!("AUGMENT 1 1 {tier} 1 0 0 - family-lobber-meteor-rain pea-rapid-fire reserve"),
                now
            ),
            "ERR INVALID\n"
        );
        // Valid initial offer, then AUGMENT_REROLL offering family-lobber-meteor-rain must be rejected.
        assert_eq!(
            command(
                &mut state,
                1,
                &format!("AUGMENT 1 1 {tier} 1 0 0 - pea-rapid-fire reserve starfruit-starlight"),
                now
            ),
            "OK\n"
        );
        assert_eq!(
            command(
                &mut state,
                1,
                "AUGMENT_REROLL 1 1 2 0 family-lobber-meteor-rain - -",
                now
            ),
            "ERR INVALID\n"
        );
    }
}
