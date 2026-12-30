use super::*;
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};
const EXT: [u64; 4] = [u64::MAX, 123, 456, 789];

fn join(r: &mut RoomState, id: u64, uid: String, name: &str, ext: &[u64], now: Instant) {
    let key = format!("player-{id}");
    let profile = MemberProfile {
        extensions: ext,
        key: &key,
        identity: &key,
        avatar: "1",
        name_hex: name,
        sunflower_trophy: 0,
    };
    let a = if id == 1 {
        RoomAdmission::Host(profile)
    } else {
        RoomAdmission::Join {
            profile,
            password_hex: "-",
        }
    };
    r.admit_online(id, a, Some(uid), now).unwrap();
}
fn empty(now: Instant) -> RoomState {
    RoomState::new(
        "test".into(),
        RoomSettings::hosted(4, 3, "41", "-").unwrap(),
        now,
    )
}
fn bind(r: &mut RoomState) -> UnboundedReceiver<Job> {
    let (tx, rx) = unbounded_channel();
    r.cloud.tx = Some(tx);
    r.cloud.binding = Some(RoomCloudSaveBinding {
        save_code: "AAAA-BBBB".into(),
        slot_index: 1,
        write_token: "sample".into(),
        latest: 0,
        next_snapshot_seq: 1,
        last_failed_snapshot: None,
        retry_available: false,
        finalized: false,
    });
    rx
}
fn cmd(r: &mut RoomState, who: u64, line: &str, now: Instant) -> String {
    r.command(who, &line.split_ascii_whitespace().collect::<Vec<_>>(), now)
}
fn uid() -> String {
    Uuid::new_v4().to_string()
}
fn setup(now: Instant) -> (RoomState, UnboundedReceiver<Job>) {
    let mut r = empty(now);
    let rx = bind(&mut r);
    for (id, name) in [(1, "41"), (2, "42"), (3, "43"), (4, "44")] {
        join(&mut r, id, uid(), name, &EXT, now);
    }
    let p = r.members[1].take().unwrap();
    r.member_mut(1).pair_with(p, 0);
    for m in r.members.iter_mut().flatten() {
        m.ready = true;
        m.coop_capable = true;
        m.coop_revision = 2;
        if let Some(p) = m.partner.as_mut() {
            p.coop_capable = true;
            p.coop_revision = 2;
        }
    }
    r.start(now).unwrap();
    (r, rx)
}
fn load(r: &mut RoomState, now: Instant) {
    for id in [1, 3, 4] {
        assert_eq!(cmd(r, id, &format!("LOAD {}", r.match_id), now), "OK\n");
    }
    assert!(r.phase == Phase::Choosing);
}
fn confirm(r: &mut RoomState, id: u64, now: Instant) {
    let run = r.run.as_ref().unwrap();
    let line = format!(
        "LOADOUT_READY {} {} 0,1,53,75,76,77 1 10 10",
        run.cloud.run_id, run.stage_index
    );
    assert_eq!(cmd(r, id, &line, now), "OK\n");
}
fn stage_two(now: Instant) -> (RoomState, UnboundedReceiver<Job>) {
    let (mut r, mut rx) = setup(now);
    load(&mut r, now);
    for m in r.members.iter_mut().flatten() {
        m.augments[0].draft.status = 3;
        m.progress.as_mut().unwrap().earned_experience = Difficulty::Extreme.max_experience();
    }
    for id in [1, 3, 4] {
        let line = format!(
            "LOADOUT_READY {} 0 0,1 0 6 -1",
            r.run.as_ref().unwrap().cloud.run_id
        );
        assert_eq!(cmd(&mut r, id, &line, now), "OK\n");
        assert_eq!(cmd(&mut r, id, "PICK 1", now), "OK\n");
    }
    assert!(rx.try_recv().is_err());
    r.finish(now, 'V');
    assert!(rx.try_recv().is_err());
    r.advance_to_next_stage(now);
    load(&mut r, now);
    for m in r.members.iter_mut().flatten() {
        for a in &mut m.augments {
            a.draft.status = 3;
        }
        let a = &mut m.augments[0];
        a.tier = 3;
        a.draft.status = 1;
        a.draft.selected = "transmutation".into();
        a.draft.rewards = vec![
            (3, "bottomless-pocket".into()),
            (2, ABSOLUTE_ZERO_AUGMENT.into()),
        ];
    }
    r.used_mower_rows = 0b1000101;
    let run = r.run.as_mut().unwrap();
    run.team_pact_stats.push(crate::hex_corruption::PersonalCorruptionEntry {
        id: "corrupt_hp".into(), tier: 3,
    });
    run.results.rows.get_mut(&1).unwrap().damage = 900;
    run.mutators.remaining_weights.remove(LIGHTNING_NIGHT);
    run.mutators.has_triggered = true;
    run.yeti_spawned = 1;
    run.yeti_event = Some(YetiEvent {
        wave_index: 2,
        target_seat: 3,
    });
    r.member_mut(4).connection = None;
    for id in [1, 3, 1] {
        confirm(&mut r, id, now);
    }
    assert!(rx.try_recv().is_err());
    r.member_mut(4).connection = Some(4);
    confirm(&mut r, 4, now);
    confirm(&mut r, 4, now);
    (r, rx)
}
fn take(rx: &mut UnboundedReceiver<Job>) -> Box<FailedSnapshotPayload> {
    let Job::Put { payload, .. } = rx.try_recv().unwrap() else {
        panic!()
    };
    assert!(rx.try_recv().is_err());
    payload
}
pub(crate) fn sample() -> Box<FailedSnapshotPayload> {
    let (_, mut rx) = stage_two(Instant::now());
    take(&mut rx)
}
fn restore(cp: &RunCheckpoint, now: Instant) -> RoomState {
    let bytes = serde_json::to_vec(cp).unwrap();
    assert!(bytes.len() < 65536);
    let mut r = RoomState::from_checkpoint(
        "test".into(),
        empty(now).settings,
        now,
        GameConfig::empty(),
        serde_json::from_slice(&bytes).unwrap(),
        "AAAA-BBBB".into(),
    )
    .unwrap();
    join(
        &mut r,
        1,
        cp.seats[0].last_client_uid.clone(),
        "58",
        &EXT,
        now,
    );
    join(&mut r, 4, uid(), "44", &EXT, now);
    join(&mut r, 3, uid(), "59", &EXT, now);
    assert_eq!(r.connection_seat(4), Some(4));
    assert_eq!(r.connection_seat(3), Some(3));
    assert_eq!(cmd(&mut r, 1, "MOVE 2", now), "ERR SEAT\n");
    assert_eq!(cmd(&mut r, 1, "CONFIG 3 0 41 -", now), "ERR SAVE_LOCKED\n");
    join(
        &mut r,
        2,
        cp.seats[0].coop_partner_uid.clone().unwrap(),
        "42",
        &EXT,
        now,
    );
    for id in [1, 2] {
        assert!(cmd(&mut r, id, "COOP_CAP 1 2", now).starts_with("COOP_CAPABLE"));
    }
    assert_eq!(r.partner_connection_seat(2), Some(1));
    for id in [3, 4] {
        assert_eq!(cmd(&mut r, id, "READY 1", now), "OK\n");
    }
    r
}
fn compare(r: &RoomState, restored: &RoomState) {
    let a = r.run.as_ref().unwrap();
    let b = restored.run.as_ref().unwrap();
    for i in [0, 2, 3] {
        assert_eq!(
            a.seats[i].as_ref().unwrap().waves,
            b.seats[i].as_ref().unwrap().waves
        );
        let m = restored.member(i + 1);
        assert_eq!(held(r.member(i + 1)), m.earned_augments);
        assert!(m.earned_augments.iter().any(|h| h.id == "bottomless-pocket" && h.from_transmutation));
        assert_eq!(m.cloud.loadout.owned_seeds, [0, 1, 53, 75, 76, 77]);
        assert!(m.augments.is_empty() && m.cloud.loadout.transmutation_used && m.has_absolute_zero);
        assert_eq!(
            m.progress.as_ref().unwrap().entry_experience,
            Difficulty::Extreme.max_experience()
        );
        assert_eq!(m.claimed_level, 6);
        assert_eq!(m.plant_picks, 0);
    }
    assert_eq!(b.results.rows[&1].damage, 0);
    assert_eq!(a.yeti_event, b.yeti_event);
    assert_eq!(a.yeti_spawned, b.yeti_spawned);
    assert_eq!(a.mutators.remaining_weights, b.mutators.remaining_weights);
    assert_eq!(a.active_enemy_hexes, b.active_enemy_hexes);
    assert_eq!(a.team_pact_stats,b.team_pact_stats);
    assert_eq!(r.used_mower_rows, restored.used_mower_rows);
    assert_eq!(b.extensions, EXT);
    assert!(b.cloud.stage_snapshot_emitted);
}
#[test]
fn full_roundtrip_holes_auto_pair_and_extension_gate() {
    let now = Instant::now();
    let (r, mut rx) = stage_two(now);
    let p = take(&mut rx);
    assert_eq!(p.snapshot_seq, 1);
    assert_eq!(p.summary.stage_index, 2);
    assert_eq!(p.summary.seats[0].card_slot_limit, 11);
    assert_eq!(p.checkpoint.required_extensions[0], u64::MAX.to_string());
    let mut rr = restore(&p.checkpoint, now);
    let mut restored_jobs = bind(&mut rr);
    rr.member_mut(3).extensions.clear();
    rr.member_mut(1).partner.as_mut().unwrap().extensions[2] = 0;
    assert!(cmd(&mut rr, 1, "START", now).starts_with("ERR EXTENSIONS_MISSING "));
    let sync = cmd(&mut rr, 1, "SYNC", now);
    assert!(
        sync.contains("\"missing_slots\":[2]")
            && sync.contains("\"missing_slots\":[0,1,2,3]")
            && sync.contains("\"is_coop_partner\":true")
    );
    rr.member_mut(3).extensions = EXT.to_vec();
    assert!(cmd(&mut rr, 1, "START", now).starts_with("ERR EXTENSIONS_MISSING "));
    rr.member_mut(1).partner.as_mut().unwrap().extensions = EXT.to_vec();
    // Every new participant owns Explorer; rebuilding must still use the old checkpoint pool.
    for member in rr.members.iter_mut().flatten() {
        member.extensions.resize(7, 123);
        if let Some(partner) = member.partner.as_mut() {
            partner.extensions.resize(7, 123);
        }
    }
    assert!(crate::stage::has_explorer(&rr.shared_extensions()));
    assert_eq!(cmd(&mut rr, 1, "START", now), "OK\n");
    assert!(cmd(&mut rr, 1, "SYNC", now).contains("RESTORE_BUILD 1 "));
    load(&mut rr, now);
    compare(&r, &rr);
    for id in [1, 3, 4] {
        confirm(&mut rr, id, now);
    }
    assert!(restored_jobs.try_recv().is_err());
}
#[test]
fn explorer_checkpoint_requires_matching_partner_and_restores_breach_capability() {
    let now = Instant::now();
    let (_, mut rx) = stage_two(now);
    let mut cp = take(&mut rx).checkpoint;
    cp.required_extensions.extend(["0".to_string(), "0".to_string(), "123".to_string()]);
    let mut rr = restore(&cp, now);
    let _jobs = bind(&mut rr);
    assert!(cmd(&mut rr, 1, "START", now).contains("EXTENSIONS_MISSING"));
    for member in rr.members.iter_mut().flatten() {
        member.extensions.resize(7, 123);
    }
    let partner = rr.member_mut(1).partner.as_mut().unwrap();
    partner.extensions.resize(7, 456);
    assert!(cmd(&mut rr, 1, "START", now).contains("EXTENSIONS_MISSING"));
    rr.member_mut(1).partner.as_mut().unwrap().extensions[6] = 123;
    assert_eq!(cmd(&mut rr, 1, "START", now), "OK\n");
    load(&mut rr, now);
    for id in [1, 3, 4] {
        confirm(&mut rr, id, now);
        assert_eq!(cmd(&mut rr, id, "PICK 1", now), "OK\n");
    }
    assert_eq!(cmd(&mut rr, 1, "M 1 BREACH 1 33 0 450 0 0 0 0 0 0 ELEMENT 0 0 0 0 0 0 0 -1 -1 0 0 0 0 0", now), "BREACHED 1\n");
}

#[test]
fn steel_vote_after_confirm_matches_rebuilt_waves() {
    let now = Instant::now();
    let (mut r, mut rx) = stage_two(now);
    take(&mut rx);
    r.run.as_mut().unwrap().stage_index = 9; // Extreme stage 10, first tier-three node
    r.prepare_stage(now, false, 437);
    load(&mut r, now);
    for m in r.members.iter_mut().flatten() {
        for a in &mut m.augments {
            a.draft.status = 3;
        }
        m.enemy_hex_ready = true;
    }
    let votes = r
        .members
        .iter()
        .flatten()
        .flat_map(|m| std::iter::once(m).chain(m.partner.as_deref()))
        .map(|m| (m.id, 0))
        .collect();
    r.run.as_mut().unwrap().enemy_hex_vote = Some(enemy_hex::EnemyHexVote {
        tier: 3,
        candidates: ["steel_reinforcement", "nano_repair"],
        votes,
        deadline: now,
        selected: None,
    });
    for id in [1, 3, 4] {
        r.confirm_loadout(
            id,
            &r.run.as_ref().unwrap().cloud.run_id.clone(),
            9,
            r.member(id).cloud.loadout.clone(),
        )
        .unwrap();
    }
    assert!(rx.try_recv().is_err());
    r.tick_enemy_hex(now);
    let p = take(&mut rx);
    assert_eq!(
        p.checkpoint.enemy_hex_selected.as_deref(),
        Some("steel_reinforcement")
    );
    let mut rr = restore(&p.checkpoint, now);
    rr.start_resumed_run(now).unwrap();
    load(&mut rr, now);
    compare(&r, &rr);
    assert!(!rr.enemy_hex_blocks_pick());
    assert_eq!(cmd(&mut rr, 1, "PICK 1", now), "OK\n");

    // Next stage generates already-reinforced waves before limiting the payload.
    r.advance_to_next_stage(now);
    load(&mut r, now);
    for m in r.members.iter_mut().flatten() {
        for slot in &mut m.augments {
            slot.draft.status = 3;
        }
    }
    for id in [1, 3, 4] {
        confirm(&mut r, id, now);
    }
    let later = take(&mut rx);
    assert!(later.checkpoint.enemy_hex_selected.is_none());
    let mut restored = restore(&later.checkpoint, now);
    restored.start_resumed_run(now).unwrap();
    compare(&r, &restored);
}
#[test]
fn resumed_victory_then_fresh_run_in_the_same_room() {
    let now = Instant::now();
    let mut r = restore(&sample().checkpoint, now);
    r.speedrun.enabled = true;
    r.set_leaderboard(1, Some("test".into()), false);
    for resumed in [true, false] {
        if !resumed {
            for id in [3, 4] {
                assert_eq!(cmd(&mut r, id, "READY 1", now), "OK\n");
            }
        }
        assert_eq!(cmd(&mut r, 1, "START", now), "OK\n");
        assert_eq!(r.speedrun.active.is_some(), !resumed);
        assert_eq!(r.run.as_ref().unwrap().stage_index, usize::from(resumed));
        loop {
            r.phase = Phase::Choosing;
            for m in r.members.iter_mut().flatten() {
                m.picked = true;
            }
            r.begin_pending_battle(now);
            r.finish(now, 'V');
            if !r.has_next_stage() {
                break;
            }
            r.advance_to_next_stage(now);
        }
        assert!(r.take_speedrun_submission().is_none());
        r.return_to_waiting(false, now);
        assert_eq!(r.take_speedrun_submission().is_some(), !resumed);
        assert!(r.take_speedrun_submission().is_none());
    }
}

#[test]
fn terminal_events_and_readonly_stats() {
    let now = Instant::now();
    let p = sample();
    for (result, last, reason) in [
        ('A', false, None),
        ('V', false, None),
        ('V', true, Some("victory")),
        ('D', false, Some("defeat")),
    ] {
        let mut r = restore(&p.checkpoint, now);
        let mut jobs = bind(&mut r);
        r.start_resumed_run(now).unwrap();
        if last {
            r.run.as_mut().unwrap().stage_index = 11;
        }
        r.finish(now, result);
        if let Some(reason) = reason {
            let Job::Delete(e) = jobs.try_recv().unwrap() else {
                panic!()
            };
            assert_eq!(e.reason, reason);
            let b = r.cloud.binding.as_ref().unwrap();
            assert!(b.finalized && b.write_token.is_empty() && !b.retry_available);
            assert!(r.retry_cloud(true).is_err());
        }
        assert!(jobs.try_recv().is_err());
    }
    let mut r = restore(&p.checkpoint, now);
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    r.stats_tx = Some(tx);
    let (send, mut jobs) = unbounded_channel();
    r.cloud.tx = Some(send);
    r.start_resumed_run(now).unwrap();
    r.finish(now, 'D');
    assert!(jobs.try_recv().is_err() && rx.try_recv().is_err() && r.stats.is_none());
    let (mut first, mut rx) = setup(now);
    first.return_to_waiting(false, now);
    assert!(rx.try_recv().is_err());
}

#[test]
fn second_stage_sync_preserves_cloud_fields_and_queues_one_put() {
    let now = Instant::now();
    let mut r = empty(now);
    let mut jobs = bind(&mut r);
    join(&mut r, 1, uid(), "41", &[], now);
    r.member_mut(1).ready = true;
    first_win(&mut r, now);
    assert!(matches!(jobs.try_recv(), Ok(Job::Put { .. })));
    assert!(jobs.try_recv().is_err());
}

pub(crate) fn first_win(room: &mut RoomState, now: Instant) {
    room.start(now).unwrap();
    assert_eq!(cmd(room, 1, "LOAD 1", now), "OK\n");
    let id = room.run.as_ref().unwrap().cloud.run_id.clone();
    assert_eq!(
        cmd(room, 1, &format!("LOADOUT_READY {id} 0 0,1 0 6 -1"), now),
        "ERR READY\n"
    );
    room.member_mut(1).augments[0].draft.status = 3;
    assert_eq!(
        cmd(room, 1, &format!("LOADOUT_READY {id} 0 0,1 0 6 -1"), now),
        "OK\n"
    );
    assert_eq!(cmd(room, 1, "PICK 1", now), "OK\n");
    room.finish(now, 'V');
    room.advance_to_next_stage(now);
    assert_eq!(cmd(room, 1, "LOAD 2", now), "OK\n");
    for a in &mut room.member_mut(1).augments {
        a.draft.status = 3;
    }
    // Mirror the chooser: only fields after ROOM survive snapshot replacement.
    let sync = cmd(room, 1, "SYNC", now);
    let fields = sync.lines().skip_while(|l| !l.starts_with("ROOM ")).collect::<Vec<_>>();
    assert!(fields.iter().any(|l| l.starts_with("CLOUD_SAVE_SLOT ")));
    let run = fields.iter().find_map(|l| l.strip_prefix("CLOUD_RUN ")).unwrap();
    assert_eq!(run, format!("{id} 1"));
    assert_eq!(
        cmd(room, 1, &format!("LOADOUT_READY {run} 0,1 0 6 -1"), now),
        "OK\n"
    );
}
pub(crate) fn defeat(r: &mut RoomState) {
    r.phase = Phase::Playing;
    r.finish(Instant::now(), 'D');
}

#[test]
fn malformed_checkpoint_and_confirmation_are_rejected() {
    let mut cp = sample().checkpoint;
    let cfg = GameConfig::empty();
    for field in [
        "schema_version",
        "protocol_version",
        "run_id",
        "stage_index",
        "used_mower_rows",
        "required_extensions",
        "augment_tiers",
    ] {
        let mut data = json!(cp);
        data[field] = match field {
            "required_extensions" => json!(["18446744073709551616"]),
            "used_mower_rows" => json!(128),
            "run_id" => json!("broken"),
            "augment_tiers" => json!([1, 1, 1, 1, 1, 2]),
            _ => json!(0),
        };
        assert!(
            serde_json::from_value::<RunCheckpoint>(data)
                .unwrap()
                .validate(&cfg)
                .is_err()
        );
    }
    cp.seats[0].build.base_seed_slots = 6;
    assert!(cp.validate(&cfg).is_err());
    cp.seats[0].build.base_seed_slots = 10;
    cp.seats[0].build.bonus_slot_index = 9;
    assert!(cp.validate(&cfg).is_err());
    let now = Instant::now();
    let (mut r, mut rx) = setup(now);
    load(&mut r, now);
    let id = r.run.as_ref().unwrap().cloud.run_id.clone();
    r.member_mut(1).augments[0].draft.status = 3;
    for args in [
        "0 0,0 0 6 -1",
        "0 999 0 6 -1",
        "1 1,2 0 6 -1",
        "0 1,2 0 6 6",
    ] {
        assert!(cmd(&mut r, 1, &format!("LOADOUT_READY {id} {args}"), now).starts_with("ERR "));
    }
    assert!(cmd(&mut r, 2, &format!("LOADOUT_READY {id} 0 0 0 6 -1"), now).starts_with("ERR "));
    assert!(rx.try_recv().is_err());
}
#[test]
fn summary_uses_physical_mower_slots() {
    let mut cp = sample().checkpoint;
    cp.used_mower_rows = 0b1100100;
    cp.mutators.active_mutator_id = Some(FULL_POOL.into());
    let pool = cp.summary(&GameConfig::empty());
    assert_eq!((pool.mowers_remaining, pool.mowers_total), (4, 6));
    cp.mutators.active_mutator_id = Some(COLUMN_LIKE_YOU_SEE_EM.into());
    let roof = cp.summary(&GameConfig::empty());
    assert_eq!((roof.mowers_remaining, roof.mowers_total), (4, 5));
}

#[test]
fn legacy_held_augments_default_to_direct() {
    let mut data = json!(sample().checkpoint);
    let mut count = 0;
    for seat in data["seats"].as_array_mut().unwrap() {
        for held in seat["held_augments"].as_array_mut().unwrap() {
            *held = json!([held["tier"], held["id"]]);
            count += 1;
        }
    }
    assert!(count > 0);
    let cp: RunCheckpoint = serde_json::from_value(data).unwrap();
    cp.validate(&GameConfig::empty()).unwrap();
    assert!(cp.seats.iter().flat_map(|s| &s.held_augments).all(|h| !h.from_transmutation));
    let direct: HeldAugment = serde_json::from_str(r#"{"tier":2,"id":"haste"}"#).unwrap();
    assert!(!direct.from_transmutation);
}

#[test]
fn rollback_loading_timeout_and_choosing_leave_then_commit_at_playing() {
    let now = Instant::now();
    let cp = sample().checkpoint;
    let mut r = restore(&cp, now);
    let mut jobs = bind(&mut r);
    assert_eq!(cmd(&mut r, 1, "START", now), "OK\n");
    assert!(!cmd(&mut r, 1, "SYNC", now).contains("ROOM_STATE "));
    let now = now + LOAD_TIMEOUT;
    // Keep all sockets alive while withholding LOAD.
    for member in r.members.iter_mut().flatten() {
        member.last_traffic = now;
        if let Some(p) = &mut member.partner {
            p.last_traffic = now;
        }
    }
    r.tick(now);
    assert!(r.phase == Phase::Waiting);
    assert_eq!(json!(r.cloud.pending_resume), json!(cp));
    for round in 0..2 {
        for id in [3, 4] {
            assert_eq!(cmd(&mut r, id, "READY 1", now), "OK\n");
        }
        assert_eq!(cmd(&mut r, 1, "START", now), "OK\n");
        assert_eq!(r.run.as_ref().unwrap().stage_index, cp.stage_index);
        load(&mut r, now);
        assert_eq!(json!(r.cloud.pending_resume), json!(cp));
        if round == 0 {
            assert_eq!(cmd(&mut r, 3, "LEAVE", now), "LEFT\n");
            assert!(r.phase == Phase::Waiting);
            assert!(cmd(&mut r, 1, "SYNC", now).contains("ROOM_STATE "));
            join(&mut r, 3, uid(), "43", &EXT, now);
        }
    }
    for id in [1, 3, 4] {
        let pick = format!("PICK {}", r.match_id);
        assert_eq!(cmd(&mut r, id, &pick, now), "OK\n");
    }
    assert!(r.phase == Phase::Playing && r.cloud.pending_resume.is_none());
    assert!(r.cloud.binding.is_some() && jobs.try_recv().is_err());
}

#[test]
fn fresh_start_never_reuses_resume_destination() {
    let now = Instant::now();
    for next_stage in [false, true] {
        let mut r = restore(&sample().checkpoint, now);
        let mut jobs = bind(&mut r);
        r.cloud.pending_resume = None;
        assert_eq!(cmd(&mut r, 1, "START", now), "OK\n");
        assert!(r.cloud.binding.is_none());
        assert!(r.run.as_ref().unwrap().cloud.run_id.is_empty());
        if next_stage {
            r.advance_to_next_stage(now);
            load(&mut r, now);
            r.try_build_stage_checkpoint();
        } else {
            defeat(&mut r);
        }
        assert!(jobs.try_recv().is_err());
    }
}

#[test]
fn partner_first_and_full_room_join_without_spectating() {
    let now = Instant::now();
    for first in [true, false] {
        let mut cp = sample().checkpoint;
        cp.capacity = 3;
        cp.seats[2].seat_index = 1;
        cp.results_rows.iter_mut().find(|r| r.seat_index == 3).unwrap().seat_index = 1;
        let guest = cp.seats[0].coop_partner_uid.clone().unwrap();
        let owner = cp.seats[0].last_client_uid.clone();
        let mut r = RoomState::from_checkpoint(
            "test".into(), empty(now).settings, now, GameConfig::empty(), cp, "AAAA-BBBB".into(),
        ).unwrap();
        r.settings.allow_spectate = false;
        join(&mut r, 1, uid(), "43", &EXT, now);
        join(&mut r, 4, uid(), "44", &EXT, now);
        if first {
            join(&mut r, 2, guest, "58", &EXT, now);
            assert_eq!(r.connection_seat(2), Some(1));
            join(&mut r, 3, owner, "59", &EXT, now);
        } else {
            join(&mut r, 3, owner, "59", &EXT, now);
            assert_eq!(r.occupied_seats().count(), 3);
            join(&mut r, 2, uid(), "42", &EXT, now);
        }
        for id in [2, 3] {
            assert!(cmd(&mut r, id, "COOP_CAP 1 2", now).starts_with("COOP_CAPABLE"));
        }
        assert_eq!(r.connection_seat(3), Some(1));
        assert_eq!(r.partner_connection_seat(2), Some(1));
        assert!(r.observers.iter().all(Option::is_none));
        assert_eq!(cmd(&mut r, 3, "LEAVE", now), "LEFT\n");
        join(&mut r, 5, uid(), "41", &EXT, now);
        assert_eq!(r.connection_seat(5), Some(1));
        assert_eq!(r.partner_connection_seat(2), Some(1));
    }
}

#[test]
fn explicit_watch_never_pairs_a_returning_partner() {
    let now = Instant::now();
    let cp = sample().checkpoint;
    let mut r = RoomState::from_checkpoint(
        "test".into(), empty(now).settings, now, GameConfig::empty(), cp.clone(), "AAAA-BBBB".into(),
    ).unwrap();
    join(&mut r, 1, cp.seats[0].last_client_uid.clone(), "41", &EXT, now);
    let profile = MemberProfile {
        extensions: &EXT, key: "player-2", identity: "player-2", avatar: "1", name_hex: "42", sunflower_trophy: 0,
    };
    r.admit_online(2, RoomAdmission::Watch { profile, password_hex: "-" },
        cp.seats[0].coop_partner_uid.clone(), now).unwrap();
    for id in [1, 2] {
        assert!(cmd(&mut r, id, "COOP_CAP 1 2", now).starts_with("COOP_CAPABLE"));
    }
    assert!(r.observer_connection(2).is_some() && r.member(1).partner.is_none());
}

#[test]
fn skipped_ballot_unblocks_once_and_restores_without_vote() {
    let now = Instant::now();
    let (mut r, mut jobs) = stage_two(now);
    take(&mut jobs);
    r.run.as_mut().unwrap().stage_index = 2;
    r.prepare_stage(now, false, 437);
    load(&mut r, now);
    // Exhaust the candidate pool through the same exclusion filter used by voting.
    r.run.as_mut().unwrap().active_enemy_hexes = enemy_hex::POOLS[0].to_vec();
    for m in r.members.iter_mut().flatten() {
        for a in &mut m.augments {
            a.draft.status = 3;
        }
        m.enemy_hex_ready = false;
    }
    for id in [1, 1, 3, 4] {
        confirm(&mut r, id, now);
    }
    assert!(jobs.try_recv().is_err());
    for m in r.members.iter_mut().flatten() {
        m.enemy_hex_ready = true;
    }
    r.tick_enemy_hex(now);
    confirm(&mut r, 4, now);
    let p = take(&mut jobs);
    assert!(p.checkpoint.enemy_hex_tier.is_none());
    for id in [1, 3, 4] {
        let pick = format!("PICK {}", r.match_id);
        assert_eq!(cmd(&mut r, id, &pick, now), "OK\n");
    }
    assert!(r.phase == Phase::Playing);
    confirm(&mut r, 4, now);
    assert!(jobs.try_recv().is_err());
    let mut rr = restore(&p.checkpoint, now);
    rr.start_resumed_run(now).unwrap();
    load(&mut rr, now);
    assert!(!rr.enemy_hex_blocks_pick());
}

#[test]
fn legacy_cloud_checkpoint_with_retired_relay_hexes_and_bit4_resumes_cleanly() {
    let now = Instant::now();
    let mut cp = sample().checkpoint;
    let mut v = serde_json::to_value(&cp).unwrap();
    v["active_enemy_hexes"] = json!(["relay_momentum", "lethal_relay"]);
    v["team_pact_mask"] = json!((1u8 << 4) | (1u8 << 5));
    cp = serde_json::from_value(v).unwrap();
    cp.validate(&GameConfig::empty()).unwrap();
    let mut rr = restore(&cp, now);
    rr.start_resumed_run(now).unwrap();
    let restored_run = rr.run.as_ref().unwrap();
    assert!(restored_run.active_enemy_hexes.contains(&"relay_momentum"));
    assert!(restored_run.active_enemy_hexes.contains(&"lethal_relay"));
    // Bit 5 must still map to steel_reinforcement (no bit shift!).
    assert!(restored_run.team_pact_stats.iter().any(|e| e.id == "steel_reinforcement"));

    // Also verify enemy_hex_selected validation accepts retired relay hexes for their legacy tiers.
    assert!(enemy_hex::LEGACY_POOLS[0].contains(&"relay_momentum"));
    assert!(enemy_hex::LEGACY_POOLS[2].contains(&"lethal_relay"));
    let mut v_sel = serde_json::to_value(&cp).unwrap();
    v_sel["stage_index"] = json!(2);
    v_sel["active_enemy_hexes"] = json!(["lethal_relay", "relay_momentum"]);
    v_sel["enemy_hex_tier"] = json!(1);
    v_sel["enemy_hex_selected"] = json!("relay_momentum");
    let cp_sel: RunCheckpoint = serde_json::from_value(v_sel).unwrap();
    cp_sel.validate(&GameConfig::empty()).unwrap();

    // Verify armor_relay gold enemy hex validates and restores cleanly in checkpoints.
    let mut v_ar = serde_json::to_value(&cp).unwrap();
    v_ar["active_enemy_hexes"] = json!(["armor_relay"]);
    let cp_ar: RunCheckpoint = serde_json::from_value(v_ar).unwrap();
    cp_ar.validate(&GameConfig::empty()).unwrap();
    let mut rr_ar = restore(&cp_ar, now);
    rr_ar.start_resumed_run(now).unwrap();
    assert!(rr_ar.run.as_ref().unwrap().active_enemy_hexes.contains(&"armor_relay"));
}

#[test]
fn resumed_room_state_and_restore_build_survive_heavy_four_seat_payload() {
    let now = Instant::now();
    let cfg = GameConfig::empty();

    // Case 1: 2-seat Stage 3 checkpoint with 5 hexes + 2 personal corruptions per seat.
    let mut cp2 = sample().checkpoint;
    cp2.capacity = 2;
    cp2.stage_participants = 2;
    cp2.stage_index = 2;
    cp2.yeti_event = None;
    cp2.seats.truncate(2);
    cp2.results_rows = (0..2)
        .map(|idx| SavedResultRow {
            seat_index: idx,
            name: format!("{:02x}", b'A' + idx as u8),
            opted_in: true,
            damage: 500,
            sun: 250,
            cards: 10,
        })
        .collect();
    let stage3_hexes = [
        "damage",
        "haste",
        "sun-boost",
        "extra-sun-producer",
        "double_magazine",
    ];
    for (idx, seat) in cp2.seats.iter_mut().enumerate() {
        seat.seat_index = idx;
        seat.coop_partner_uid = None;
        seat.coop_partner_nickname = None;
        seat.build.bonus_slot_index = -1;
        seat.held_augments = stage3_hexes
            .iter()
            .map(|id| HeldAugment {
                tier: 2,
                id: (*id).into(),
                from_transmutation: false,
            })
            .collect();
        seat.personal_corruptions = vec![
            crate::hex_corruption::PersonalCorruptionEntry {
                id: crate::hex_corruption::CORRUPT_HP.into(),
                tier: 1,
            },
            crate::hex_corruption::PersonalCorruptionEntry {
                id: crate::hex_corruption::CORRUPT_ARMOR.into(),
                tier: 2,
            },
        ];
    }
    cp2.validate(&cfg).unwrap();
    // Full summary for pvz_ops PUT retains personal_corruptions.
    let full_summary2 = cp2.summary(&cfg);
    assert_eq!(full_summary2.seats[0].personal_corruptions.len(), 2);

    let mut r2 = RoomState::from_checkpoint(
        "room2".into(),
        empty(now).settings,
        now,
        cfg.clone(),
        cp2.clone(),
        "STG3-2P00".into(),
    )
    .unwrap();
    for (i, s) in cp2.seats.iter().enumerate() {
        join(&mut r2, (i + 1) as u64, s.last_client_uid.clone(), "57464246", &EXT, now);
    }
    let sync2 = cmd(&mut r2, 1, "SYNC", now);
    let rs_line2 = sync2.lines().find(|l| l.starts_with("ROOM_STATE ")).expect("ROOM_STATE line");
    assert!(
        !rs_line2.contains("personal_corruptions"),
        "ROOM_STATE preview must omit unused personal_corruptions: {rs_line2}"
    );
    let parsed2: serde_json::Value = serde_json::from_str(&rs_line2["ROOM_STATE ".len()..]).unwrap();
    assert_eq!(parsed2["is_resumed_room"], true);
    assert_eq!(parsed2["save_seat_preview"].as_array().unwrap().len(), 2);
    assert_eq!(parsed2["save_seat_preview"][0]["core_hexes"].as_array().unwrap().len(), 5);
    assert!(rs_line2.len() < 65536);

    // Case 2: Heavy 4-seat Stage 6 checkpoint (10 hexes + 40 unlocked plants + corruptions per seat).
    let mut cp4 = sample().checkpoint;
    cp4.capacity = 4;
    cp4.stage_participants = 4;
    cp4.stage_index = 5;
    cp4.yeti_event = None;
    let heavy_hexes = [
        "damage",
        "haste",
        "power",
        "sun-boost",
        "extra-sun-producer",
        "double_magazine",
        "flower-discount",
        "cattail-magic",
        "rapid-fire",
        "bonk-master",
    ];
    let forty_seeds: Vec<i32> = (0..40).collect();
    let template_seat = cp4.seats[0].clone();
    cp4.seats = (0..4)
        .map(|idx| {
            let mut s = template_seat.clone();
            s.seat_index = idx;
            s.last_client_uid = uid();
            s.last_nickname = format!("HeavyPlayer{idx}");
            s.coop_partner_uid = None;
            s.coop_partner_nickname = None;
            s.build.owned_seeds = forty_seeds.clone();
            s.build.base_seed_slots = 10;
            s.build.bonus_slot_index = -1;
            s.held_augments = heavy_hexes
                .iter()
                .map(|id| HeldAugment {
                    tier: 2,
                    id: (*id).into(),
                    from_transmutation: false,
                })
                .collect();
            s.personal_corruptions = vec![crate::hex_corruption::PersonalCorruptionEntry {
                id: crate::hex_corruption::CORRUPT_HP.into(),
                tier: 2,
            }];
            s
        })
        .collect();
    cp4.results_rows = (0..4)
        .map(|idx| SavedResultRow {
            seat_index: idx,
            name: format!("{:02x}", b'A' + idx as u8),
            opted_in: true,
            damage: 1000,
            sun: 500,
            cards: 20,
        })
        .collect();
    cp4.validate(&cfg).unwrap();

    let mut r4 = RoomState::from_checkpoint(
        "room4".into(),
        empty(now).settings,
        now,
        cfg.clone(),
        cp4.clone(),
        "HVY4-STG6".into(),
    )
    .unwrap();
    for (i, s) in cp4.seats.iter().enumerate() {
        join(&mut r4, (i + 1) as u64, s.last_client_uid.clone(), "41", &EXT, now);
    }
    let sync4 = cmd(&mut r4, 1, "SYNC", now);
    let rs_line4 = sync4.lines().find(|l| l.starts_with("ROOM_STATE ")).expect("ROOM_STATE line");
    assert!(
        rs_line4.len() > 1024 && rs_line4.len() < 65536,
        "4-seat heavy ROOM_STATE should exercise >1024B and stay <64KiB, len={}",
        rs_line4.len()
    );
    assert!(!rs_line4.contains("personal_corruptions"));
    let parsed4: serde_json::Value = serde_json::from_str(&rs_line4["ROOM_STATE ".len()..]).unwrap();
    assert_eq!(parsed4["save_seat_preview"].as_array().unwrap().len(), 4);

    // Mark non-host seats ready, start resumed run, and verify RESTORE_BUILD round-trip for heavy seat.
    for id in 2..=4u64 {
        assert_eq!(cmd(&mut r4, id, "READY 1", now), "OK\n");
    }
    r4.start_resumed_run(now).unwrap();
    let restore_sync = cmd(&mut r4, 1, "SYNC", now);
    let rb_line = restore_sync
        .lines()
        .find(|l| l.starts_with("RESTORE_BUILD 1 "))
        .expect("RESTORE_BUILD line");
    assert!(rb_line.len() < 65536, "RESTORE_BUILD len={}", rb_line.len());
    let rb_val: serde_json::Value = serde_json::from_str(&rb_line["RESTORE_BUILD 1 ".len()..]).unwrap();
    assert_eq!(rb_val["owned_seeds"].as_array().unwrap().len(), 40);
    assert_eq!(rb_val["held_augments"].as_array().unwrap().len(), 10);
    assert_eq!(rb_val["skip_stage_rewards"], true);
}

#[test]
fn ext_maps_cloud_save_optional_slots_and_legacy_checkpoint_compat() {
    use crate::stage::{MapTheme, ANCIENT_EGYPT_SLOT, DARK_AGES_SLOT};

    let now = Instant::now();
    let cfg = GameConfig::empty();

    // Build required_extensions with mandatory unit slots (0..4) + visual-only map slots 32/33.
    let mut required = vec![0u64; 34];
    for (i, &v) in EXT.iter().enumerate() {
        required[i] = v;
    }
    required[ANCIENT_EGYPT_SLOT] = 0x1234_5678;
    required[DARK_AGES_SLOT] = 0x9ABC_DEF0;
    let required_strings: Vec<String> = required.iter().map(u64::to_string).collect();

    // 1. Legacy checkpoint JSON without `stage_map_themes` deserializes & validates cleanly as Classic.
    let mut cp = sample().checkpoint;
    cp.required_extensions = required_strings;
    let mut val = serde_json::to_value(&cp).unwrap();
    val.as_object_mut().unwrap().remove("stage_map_themes");
    let legacy: RunCheckpoint = serde_json::from_value(val).unwrap();
    assert!(legacy.stage_map_themes.is_empty());
    legacy.validate(&cfg).unwrap();

    // 2. Resuming with participants who have EXT (slots 0..3) but lack map slots 32/33:
    //    missing() returns empty and start_resumed_run succeeds (no ERR EXTENSIONS_MISSING).
    let mut r = RoomState::from_checkpoint(
        "legacy-room".into(),
        empty(now).settings,
        now,
        cfg.clone(),
        legacy.clone(),
        "LGCY-MAPS".into(),
    )
    .unwrap();
    for (i, s) in legacy.seats.iter().enumerate() {
        join(&mut r, (i + 1) as u64, s.last_client_uid.clone(), "41", &EXT, now);
    }
    assert!(r.missing(&required).is_empty());
    // Missing mandatory unit slot 0 is still reported by missing().
    let mut r_missing_unit = RoomState::from_checkpoint(
        "missing-unit-room".into(),
        empty(now).settings,
        now,
        cfg.clone(),
        legacy.clone(),
        "MISS-UNIT".into(),
    )
    .unwrap();
    for (i, s) in legacy.seats.iter().enumerate() {
        join(&mut r_missing_unit, (i + 1) as u64, s.last_client_uid.clone(), "41", &[], now);
    }
    assert!(!r_missing_unit.missing(&required).is_empty());

    for id in 2..=(legacy.seats.len() as u64) {
        assert_eq!(cmd(&mut r, id, "READY 1", now), "OK\n");
    }
    r.start_resumed_run(now).unwrap();
    for st in &r.run.as_ref().unwrap().stages {
        assert_eq!(st.map_theme, MapTheme::Classic);
    }

    // 3. Checkpoint with explicit stage_map_themes restores them cleanly.
    let mut cp_themed = sample().checkpoint;
    let d = crate::stage::Difficulty::from_u8(cp_themed.difficulty).unwrap();
    let expected_stages = crate::stage::build_configured_run_stages(d, &cfg);
    cp_themed.stage_map_themes = expected_stages
        .iter()
        .map(|s| match s.map {
            crate::stage::StageMap::Day => MapTheme::AncientEgypt as u8,
            crate::stage::StageMap::Night => MapTheme::DarkAges as u8,
            _ => MapTheme::Classic as u8,
        })
        .collect();
    cp_themed.validate(&cfg).unwrap();
    let mut r_themed = restore(&cp_themed, now);
    // Historical stage 1 Egypt must survive even when new runs exclude it.
    r_themed.game_config = std::sync::Arc::new(
        GameConfig::parse(include_bytes!("../game_config.json")).unwrap(),
    );
    r_themed.start_resumed_run(now).unwrap();
    assert_eq!(r_themed.run.as_ref().unwrap().stages[0].map_theme, MapTheme::AncientEgypt);
    let restored_stages = &r_themed.run.as_ref().unwrap().stages;
    for (st, &expected_theme) in restored_stages.iter().zip(&cp_themed.stage_map_themes) {
        assert_eq!(st.map_theme as u8, expected_theme);
    }
}

#[test]
fn weather_resume_and_legacy_pool_migration() {
    use crate::weather::Weather;
    let now = Instant::now();
    for (id, expected) in [(None, Weather::Rain), (Some("acid_rain"), Weather::AcidRain), (Some("snow_skating"), Weather::HeavySnow)] {
        let mut cp = sample().checkpoint;
        cp.weather = Weather::Rain;
        cp.mutators.active_mutator_id = id.map(str::to_owned);
        cp.mutators.remaining_weights.insert(if id == Some("acid_rain") {"snow_skating"} else {"acid_rain"}.into(), 50.);
        let mut val = serde_json::to_value(&cp).unwrap();
        if id.is_some() { val.as_object_mut().unwrap().remove("weather"); }
        let legacy = serde_json::from_value(val).unwrap();
        let mut r = restore(&legacy, now);
        r.start_resumed_run(now).unwrap();
        let run = r.run.unwrap();
        assert_eq!(run.weather, expected);
        assert_eq!(run.mutators.active_mutator_id(), None);
        assert!(!run.mutators.remaining_weights.keys().any(|k| crate::weather::retired(k)));
    }
}

#[test]
fn race_cloud_save_resume_into_boss_stage_zeroes_prior_damage_and_counts_only_boss() {
    use crate::boss_zomboss::BossAction;

    let now = Instant::now();
    let mut cp = sample().checkpoint;
    cp.stage_index = cp.total_regular_stages - 1;
    cp.yeti_event = None;
    cp.results_enhanced = true;
    for row in &mut cp.results_rows {
        row.damage = 12_345 + (row.seat_index as u64) * 1_000;
        row.sun = 160;
        row.cards = 2;
    }

    let mut r = restore(&cp, now);
    r.start_resumed_run(now).unwrap();

    // Pre-boss historical damage from the checkpoint must be zeroed in Race mode, while support totals survive.
    {
        let run = r.run.as_ref().unwrap();
        assert!(run.boss.is_some());
        for seat in [1, 3, 4] {
            assert_eq!(run.results.rows[&seat].damage, 0);
            assert_eq!(run.results.rows[&seat].sun, 160);
            assert_eq!(run.results.rows[&seat].cards, 2);
        }
    }

    // Enter combat on the resumed final boss stage.
    for id in [1, 3, 4] {
        assert_eq!(cmd(&mut r, id, "LOAD 1", now), "OK\n");
    }
    for id in [1, 3, 4] {
        assert_eq!(cmd(&mut r, id, "PICK 1", now), "OK\n");
    }
    assert!(r.phase == super::Phase::Playing);

    let max_hp = {
        let boss = r.run.as_mut().unwrap().boss.as_mut().unwrap();
        boss.max_hp = 9_000;
        boss.hp = 9_000;
        boss.phase = 3;
        boss.config.max_damage_percent_per_bend = 100;
        boss.action = BossAction::HeadDown;
        boss.action_seq = 1;
        boss.head_down_action_seq = Some(1);
        boss.head_down_damage = 0;
        boss.max_hp
    };

    // Normal zombie DAMAGE must be ignored; only BOSS_DMG effective HP counts.
    assert_eq!(cmd(&mut r, 1, "M 1 DAMAGE 1 50000", now), "OK\n");
    assert_eq!(cmd(&mut r, 1, "M 1 BOSS_DMG 1 4000 1", now), "OK\n");
    assert_eq!(cmd(&mut r, 3, "M 1 BOSS_DMG 1 3000 1", now), "OK\n");
    assert_eq!(cmd(&mut r, 4, "M 1 BOSS_DMG 1 5000 1", now), "OK\n");
    assert!(r.run.as_ref().unwrap().boss.as_ref().unwrap().is_dead());

    for id in [1, 3, 4] {
        assert_eq!(cmd(&mut r, id, "M 1 CLEAR 0 1 99999", now), "OK\n");
    }
    let snap = cmd(&mut r, 1, "SYNC RESULTS", now);
    assert!(snap.contains("RESULTS V 10000\n"), "{snap}");
    assert!(snap.contains("RESULTROW 1 "), "{snap}");
    assert!(snap.contains(" 4000 160 2\n"), "{snap}");
    assert!(snap.contains(" 3000 160 2\n"), "{snap}");
    assert!(snap.contains(" 2000 160 2\n"), "{snap}");
    assert_eq!(4000 + 3000 + 2000, max_hp);
}

#[test]
fn resumed_loading_eviction_detaches_binding_but_preserves_restore_build() {
    let now = Instant::now();
    let cp = sample().checkpoint;
    let mut r = restore(&cp, now);
    let mut jobs = bind(&mut r);
    for id in [3, 4] {
        assert_eq!(cmd(&mut r, id, "READY 1", now), "OK\n");
    }
    assert_eq!(cmd(&mut r, 1, "START", now), "OK\n");
    assert!(matches!(r.phase, super::Phase::Loading { .. }));
    let expected_run_id = r.run.as_ref().unwrap().cloud.run_id.clone();
    assert!(!expected_run_id.is_empty());

    // Seat 4 disconnects during Loading and is vote-kicked by surviving online seats 1 & 3.
    r.disconnect(4, now);
    for sec in [5, 10, 15, 20, 25, 30] {
        let t = now + Duration::from_secs(sec);
        assert_eq!(cmd(&mut r, 1, "PING", t), "PONG\n");
        assert_eq!(cmd(&mut r, 3, "PING", t), "PONG\n");
    }
    let t_kick = now + Duration::from_secs(30);
    assert_eq!(cmd(&mut r, 1, "KICK_VOTE_CAST 1 yes", t_kick), "OK\n");
    assert_eq!(cmd(&mut r, 3, "KICK_VOTE_CAST 1 yes", t_kick), "OK\n");
    assert!(r.cloud.binding.is_none(), "eviction must detach cloud write binding");
    assert_eq!(
        r.run.as_ref().unwrap().cloud.run_id,
        expected_run_id,
        "Loading eviction must preserve run_id for restored build delivery"
    );

    // Surviving seats finish Loading -> enter Choosing and still receive CLOUD_RUN + RESTORE_BUILD.
    for id in [1, 3] {
        assert_eq!(cmd(&mut r, id, "LOAD 1", t_kick), "OK\n");
    }
    assert!(r.phase == super::Phase::Choosing);
    let sync1 = cmd(&mut r, 1, "SYNC 0", t_kick);
    assert!(sync1.contains(&format!("CLOUD_RUN {expected_run_id} {}", cp.stage_index)), "{sync1}");
    assert!(sync1.contains("RESTORE_BUILD 1 "), "{sync1}");

    // Entering Playing clears detached run_id and never emits any cloud save job.
    for id in [1, 3] {
        assert_eq!(cmd(&mut r, id, "PICK 1", t_kick), "OK\n");
    }
    assert!(r.phase == super::Phase::Playing);
    assert!(r.run.as_ref().unwrap().cloud.run_id.is_empty());
    assert!(jobs.try_recv().is_err());
}
