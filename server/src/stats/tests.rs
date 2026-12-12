use super::*;
use std::path::PathBuf;
fn path() -> PathBuf {
    std::env::temp_dir()
        .join(format!("stats-{}", uuid::Uuid::new_v4()))
        .join("stats.db")
}
fn sample(result: &'static str, hash: &str, age: i64) -> Box<MatchStatsEvent> {
    let t = Instant::now();
    let mut e = MatchStatsEvent::new(t, hash, 1, 0, [true, true, false, false]);
    e.stage(t, "day");
    e.offer(t, 0, 1, &["stats", "haste", "unregistered"], None);
    e.offer(t, 0, 1, &["stats", "production", "unregistered"], None);
    e.offer(
        t + Duration::from_secs(3),
        0,
        1,
        &["stats", "production", "unregistered"],
        Some("stats"),
    );
    if result == "win" {
        e.offer(t + Duration::from_secs(1), 1, 1, &["stats"], Some("stats"));
    }
    e.end_stage(t + Duration::from_secs(50), "win", None);
    e.stage(t + Duration::from_secs(50), "night");
    e.finish(t + Duration::from_secs(200), result, None);
    e.ended -= age;
    e.started = e.ended - 200;
    if result == "lose" {
        e.stages[1].killer = Some("zamboni");
    }
    Box::new(e)
}
fn query(endpoint: Endpoint) -> Query {
    Query {
        endpoint,
        days: Some(7),
        current: true,
        min: 3,
    }
}

#[test]
fn schema_atomic_wal_and_parallel_reader() {
    let path = path();
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let mut c = db::open(&path).unwrap();
    let mut r = db::reader(&path).unwrap();
    assert_eq!(
        c.query_row("PRAGMA journal_mode", [], |r| r.get::<_, String>(0))
            .unwrap(),
        "wal"
    );
    for (p, n) in [
        ("synchronous", 1),
        ("foreign_keys", 1),
        ("busy_timeout", 3000),
    ] {
        assert_eq!(
            c.query_row(&format!("PRAGMA {p}"), [], |r| r.get::<_, i64>(0))
                .unwrap(),
            n
        );
    }
    let count = |c: &rusqlite::Connection| {
        c.query_row("SELECT count(*) FROM matches", [], |r| r.get::<_, i64>(0))
            .unwrap()
    };
    let tx = r.transaction().unwrap();
    assert_eq!(count(&tx), 0);
    let mut c = thread::spawn(move || {
        let e = sample("win", "12345678", 0);
        db::write(&mut c, &e).unwrap();
        assert!(db::write(&mut c, &e).is_err());
        c
    })
    .join()
    .unwrap();
    assert_eq!(count(&tx), 0);
    tx.commit().unwrap();
    assert_eq!(count(&r), 1);
    assert!(r.execute("DELETE FROM matches", []).is_err());
    c.execute_batch("CREATE TRIGGER reject BEFORE INSERT ON match_seat_stats BEGIN SELECT RAISE(ABORT,'test'); END;").unwrap();
    assert!(db::write(&mut c, &sample("lose", "12345678", 0)).is_err());
    assert_eq!(count(&r), 1);
    drop(c);
    drop(r);
    let c = db::open(&path).unwrap();
    assert_eq!(count(&c), 1);
    c.execute_batch("UPDATE schema_version SET version=99")
        .unwrap();
    drop(c);
    assert!(db::open(&path).is_err());
    std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
}

#[test]
fn aggregate_distinct_picks_filters_and_waves() {
    use Endpoint::*;
    let mut c = db::open(Path::new(":memory:")).unwrap();
    let hash = "12345678";
    let now = unix();
    let empty = queries::run(&mut c, query(Overview), hash, now).unwrap();
    assert!(empty["avg_win_duration_sec"].is_null());
    for (result, cfg, age) in [
        ("win", hash, 0),
        ("lose", hash, 0),
        ("disconnect", hash, 9 * 86400),
        ("abandon", "other", 0),
    ] {
        let e = sample(result, cfg, age);
        assert!(!e.choices.iter().any(|h| h.id == "unregistered"));
        db::write(&mut c, &e).unwrap();
    }
    c.execute_batch("UPDATE match_stages SET end_wave=16 WHERE result='lose'")
        .unwrap();
    let mut get = |q| queries::run(&mut c, q, hash, now).unwrap();
    let o = get(query(Overview));
    assert_eq!(o["total_matches"], 2);
    assert_eq!(o["win_rate"], 0.5);
    assert_eq!(o["avg_win_duration_sec"], 200);
    assert_eq!(o["top_killer_zombies"][0]["name"], "冰车僵尸");
    let h = get(query(Hexes));
    assert_eq!(h["filtered_low_sample_count"], 2);
    let stats = &h["items"][0];
    assert_eq!(stats["offers"], 3);
    assert_eq!(stats["picks"], 3);
    assert_eq!(stats["win_rate_when_picked"], 0.5);
    assert_eq!(stats["avg_decision_ms"], 2000);
    let levels = get(query(Levels));
    assert_eq!(levels["items"][0]["win_rate"], 1.0);
    assert_eq!(levels["items"][1]["top_fail_wave"], 16);
    assert_eq!(get(query(Meta))["total_matches_all_time"], 4);
    let all = get(Query {
        days: None,
        current: false,
        ..query(Overview)
    });
    assert_eq!(all["abandon_rate"], 0.25);
    assert_eq!(all["disconnect_rate"], 0.25);
    assert_eq!(
        get(Query {
            days: Some(30),
            ..query(Overview)
        })["total_matches"],
        3
    );
}

#[tokio::test]
async fn bounded_background_writer_and_cached_read() {
    use Endpoint::*;
    let path = path();
    let (service, drain) = Service::start(&path).unwrap();
    let hash = "12345678";
    let first = service.query(query(Overview), hash.into()).await.unwrap();
    service.writer.try_send(sample("win", hash, 0)).unwrap();
    drop(drain);
    let cached = service.query(query(Overview), hash.into()).await.unwrap();
    assert!(Arc::ptr_eq(&first, &cached));
    let body = service.query(query(Meta), hash.into()).await.unwrap();
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&body).unwrap()["total_matches_all_time"],
        1
    );
    drop(service);
    for _ in 0..50 {
        if std::fs::remove_dir_all(path.parent().unwrap()).is_ok() {
            return;
        }
        thread::sleep(Duration::from_millis(10));
    }
    panic!("stats reader did not close")
}

#[test]
fn cache_expiry_and_dimension_isolation() {
    let cache = Cache::default();
    let key = (Endpoint::Hexes, Some(7), true, "abcd1234".to_owned());
    let base = serde_json::json!({
        "window_days": 7,
        "config_scope": "current",
        "config_hash": "abcd1234",
        "cached_at": 1,
        "min_offers": 0,
        "filtered_low_sample_count": 0,
        "items": [
            {"hex_id": "stats", "offers": 5},
            {"hex_id": "haste", "offers": 2}
        ]
    });
    cache.insert(key.clone(), Cached::Hexes(Arc::new(base)));
    let hit = cache.get(&key).unwrap();
    let filtered: serde_json::Value = serde_json::from_str(&hit.materialize(3)).unwrap();
    assert_eq!(filtered["min_offers"], 3);
    assert_eq!(filtered["filtered_low_sample_count"], 1);
    assert_eq!(filtered["items"].as_array().unwrap().len(), 1);
    assert!(cache.get(&(Endpoint::Hexes, Some(7), true, "abcd1235".into())).is_none());
    assert!(cache.get(&(Endpoint::Hexes, Some(30), true, "abcd1234".into())).is_none());
    cache.0.lock().unwrap().get_mut(&key).unwrap().0 -= Duration::from_secs(61);
    assert!(cache.get(&key).is_none());
}

#[test]
fn every_configured_perk_has_a_stats_name() {
    for config in [
        include_str!("../../game_config.json"),
        include_str!("../../game_config.example.json"),
    ] {
        let root: serde_json::Value = serde_json::from_str(config).unwrap();
        for id in root["perks"].as_object().unwrap().keys() {
            let (canonical, name) = names::perk(id).unwrap_or_else(|| panic!("missing stats name for {id}"));
            assert_eq!(canonical, id.as_str());
            assert!(!name.trim().is_empty(), "empty stats name for {id}");
        }
    }
}
