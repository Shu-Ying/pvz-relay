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
    e.offer(t, 0, 1, &["stats", "haste", "unregistered"], None, 2);
    e.offer(t, 0, 1, &["stats", "production", "unregistered"], None, 2);
    e.offer(
        t + Duration::from_secs(3),
        0,
        1,
        &["stats", "production", "unregistered"],
        Some("stats"),
        2,
    );
    if result == "win" {
        e.offer(
            t + Duration::from_secs(1),
            1,
            1,
            &["stats"],
            Some("stats"),
            2,
        );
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
        mode: super::ModeFilter::Race,
        category: super::CategoryFilter::All,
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
    let key = (Endpoint::Hexes, Some(7), true, ModeFilter::Race, "abcd1234".to_owned());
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
    let filtered: serde_json::Value = serde_json::from_str(&hit.materialize(&query(Endpoint::Hexes))).unwrap();
    assert_eq!(filtered["min_offers"], 3);
    assert_eq!(filtered["filtered_low_sample_count"], 1);
    assert_eq!(filtered["items"].as_array().unwrap().len(), 1);
    assert!(
        cache
            .get(&(Endpoint::Hexes, Some(7), true, ModeFilter::Race, "abcd1235".into()))
            .is_none()
    );
    assert!(
        cache
            .get(&(Endpoint::Hexes, Some(30), true, ModeFilter::Race, "abcd1234".into()))
            .is_none()
    );
    assert!(
        cache
            .get(&(Endpoint::Hexes, Some(7), true, ModeFilter::Score, "abcd1234".into()))
            .is_none()
    );
    assert!(
        cache
            .get(&(Endpoint::Hexes, Some(7), true, ModeFilter::Relay, "abcd1234".into()))
            .is_none()
    );
    assert!(
        cache
            .get(&(Endpoint::Hexes, Some(7), true, ModeFilter::Coop, "abcd1234".into()))
            .is_none()
    );
    let lv_key = (Endpoint::Levels, Some(7), true, ModeFilter::Relay, "abcd1234".to_owned());
    let lv_base = serde_json::json!({
        "window_days": 7,
        "config_scope": "current",
        "config_hash": "abcd1234",
        "mode": "relay",
        "category": "all",
        "cached_at": 1,
        "items": [
            {"mode": "relay_roguelike", "level_id": "day", "category": "classic"},
            {"mode": "relay_roguelike", "level_id": "ancient_egypt", "category": "expansion"}
        ]
    });
    cache.insert(lv_key.clone(), Cached::Levels(Arc::new(lv_base)));
    let lv_hit = cache.get(&lv_key).unwrap();
    let exp_only: serde_json::Value = serde_json::from_str(&lv_hit.materialize(&Query {
        mode: ModeFilter::Relay,
        category: CategoryFilter::Expansion,
        ..query(Endpoint::Levels)
    })).unwrap();
    assert_eq!(exp_only["category"], "expansion");
    assert_eq!(exp_only["items"].as_array().unwrap().len(), 1);
    assert_eq!(exp_only["items"][0]["level_id"], "ancient_egypt");
    let cls_only: serde_json::Value = serde_json::from_str(&lv_hit.materialize(&Query {
        mode: ModeFilter::Relay,
        category: CategoryFilter::Classic,
        ..query(Endpoint::Levels)
    })).unwrap();
    assert_eq!(cls_only["category"], "classic");
    assert_eq!(cls_only["items"].as_array().unwrap().len(), 1);
    assert_eq!(cls_only["items"][0]["level_id"], "day");
    assert!(
        cache
            .get(&(Endpoint::Levels, Some(7), true, ModeFilter::Coop, "abcd1234".into()))
            .is_none()
    );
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
            let (canonical, name) =
                names::perk(id).unwrap_or_else(|| panic!("missing stats name for {id}"));
            assert_eq!(canonical, id.as_str());
            assert!(!name.trim().is_empty(), "empty stats name for {id}");
        }
    }
}

#[test]
fn migrate_real_v1_and_reopen() {
    let path = path();
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let c = rusqlite::Connection::open(&path).unwrap();
    c.execute_batch(include_str!("schema.sql")).unwrap();
    c.execute_batch("UPDATE schema_version SET db_since='2024-01-01';
        INSERT INTO matches(match_id,started_at,ended_at,duration_sec,server_version,config_hash,mode,level_id,player_count,difficulty,coop_count,result)
        VALUES('legacy',1,101,100,'old','12345678','relay_roguelike','day',1,1,0,'win');
        INSERT INTO match_hex_choices(match_id,stage,stage_index,hex_type,hex_id,was_picked,decision_ms)
        VALUES('legacy',1,1,'player','haste',1,500),('legacy',1,1,'player','critical-rhythm',0,NULL);").unwrap();
    drop(c);
    for _ in 0..2 {
        let mut c = db::open(&path).unwrap();
        let n: i64 = c
            .query_row(
                "SELECT count(*) FROM schema_version WHERE version=2 AND db_since='2024-01-01'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(n, 1);
        let n:i64=c.query_row("SELECT count(*) FROM matches JOIN match_hex_choices USING(match_id)
            WHERE match_id='legacy' AND result='win' AND duration_sec=100 AND
            ((hex_id='haste' AND was_picked=1 AND decision_ms=500 AND tier IS NULL)
            OR (hex_id='critical-rhythm' AND was_picked=0 AND decision_ms IS NULL AND tier='gold'))",[],|r|r.get(0)).unwrap();
        assert_eq!(n, 2);
        let v = queries::run(
            &mut c,
            Query {
                min: 0,
                days: None,
                ..query(Endpoint::Hexes)
            },
            "12345678",
            101,
        )
        .unwrap();
        assert_eq!(v["legacy_unclassified_offers"], 1);
        assert_eq!(v["items"][0]["offers"], 1);
    }
    std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
}

#[test]
fn transmutation_outputs_are_carries_only() {
    let mut c = db::open(Path::new(":memory:")).unwrap();
    let q = Query {
        min: 0,
        ..query(Endpoint::Hexes)
    };
    let hash = "12345678";
    let empty = queries::run(&mut c, q, hash, unix()).unwrap();
    let t = &empty["transmutation"];
    assert_eq!(t["total_triggers"], 0);
    assert_eq!(t["total_outputs"], 0);
    assert_eq!(t["top_outputs"], serde_json::json!([]));
    let now = Instant::now();
    for (cfg, age) in [(hash, 0), ("other", 0), (hash, 9 * 86400)] {
        let mut e = MatchStatsEvent::new(now, cfg, 1, 0, [true, true, false, false]);
        e.stage(now, "day");
        for tier in 1..=3 {
            e.offer(now, 0, usize::from(tier), &["haste"], Some("haste"), tier);
        }
        e.offer(now, 0, 4, &["transmutation"], Some("transmutation"), 3);
        e.output(3, 2, "haste");
        e.output(3, 2, "critical-rhythm");
        e.offer(now, 1, 1, &["transmutation"], Some("transmutation"), 1);
        e.output(1, 2, "haste");
        e.finish(now, "win", None);
        e.ended -= age;
        db::write(&mut c, &e).unwrap();
    }
    let v = queries::run(&mut c, q, hash, unix()).unwrap();
    let items = v["items"].as_array().unwrap();
    assert_eq!(items.len(), 4);
    assert!(items.iter().all(|x| x["is_transmutation"] == false));
    for tier in db::TIERS {
        let h = items
            .iter()
            .find(|x| x["hex_id"] == format!("haste_{tier}"))
            .unwrap();
        assert_eq!(h["name"], "急速");
        for k in ["offers", "picks", "carry_matches", "carry_wins"] {
            assert_eq!(h[k], 1);
        }
    }
    let output = items
        .iter()
        .find(|x| x["hex_id"] == "critical-rhythm")
        .unwrap();
    assert_eq!(output["offers"], 0);
    assert_eq!(output["picks"], 0);
    assert_eq!(output["carry_wins"], 1);
    let t = &v["transmutation"];
    assert_eq!(t["total_triggers"], 2);
    assert_eq!(t["total_outputs"], 3);
    for (i, tier) in db::TIERS.iter().enumerate() {
        let h = &t["by_tier"][i];
        assert_eq!(h["tier"], *tier);
        assert_eq!(h["is_transmutation"], true);
        for k in ["offers", "picks", "carry_matches", "carry_wins"] {
            assert_eq!(h[k], i64::from(i != 1));
        }
    }
    let top = &t["top_outputs"][0];
    assert_eq!(top["hex_id"], "haste_gold");
    assert_eq!(top["count"], 2);
    assert_eq!(top["share"], 0.6667);
    assert_eq!(top["carry_matches"], 1);
    assert_eq!(top["carry_wins"], 1);
    let filtered: serde_json::Value = serde_json::from_str(&queries::filter_hexes(&v, 2)).unwrap();
    assert_eq!(filtered["filtered_count"], 4);
    assert_eq!(&filtered["transmutation"], t);
    let all = queries::run(
        &mut c,
        Query {
            current: false,
            ..q
        },
        hash,
        unix(),
    )
    .unwrap();
    assert_eq!(all["transmutation"]["total_outputs"], 6);
}

#[test]
fn score_mode_stats_are_isolated_from_default_race_queries() {
    let p = path();
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    let mut c = db::open(&p).unwrap();
    let hash = "deadbeef";
    let now = unix();
    let race = sample("win", hash, 0);
    let mut score = sample("lose", hash, 0);
    score.is_score_mode = true;
    db::write(&mut c, &race).unwrap();
    db::write(&mut c, &score).unwrap();

    // Default Race mode query excludes score_roguelike
    let race_ov = queries::run(&mut c, query(Endpoint::Overview), hash, now).unwrap();
    assert_eq!(race_ov["total_matches"], 1);
    assert_eq!(race_ov["win_count"], 1);

    // Explicit mode=score returns only score_roguelike
    let score_ov = queries::run(
        &mut c,
        Query { mode: ModeFilter::Score, ..query(Endpoint::Overview) },
        hash,
        now,
    ).unwrap();
    assert_eq!(score_ov["total_matches"], 1);
    assert_eq!(score_ov["win_count"], 0);

    // Explicit mode=all combines both
    let all_ov = queries::run(
        &mut c,
        Query { mode: ModeFilter::All, ..query(Endpoint::Overview) },
        hash,
        now,
    ).unwrap();
    assert_eq!(all_ov["total_matches"], 2);
}

#[test]
fn flower_discount_stats_names_and_legacy_silver_history() {
    assert_eq!(names::perk("flower-discount"), Some(("flower-discount", "妙手开花")));
    assert_eq!(names::key("flower-discount", "silver"), "flower-discount_silver");
    assert_eq!(names::key("flower-discount", "gold"), "flower-discount_gold");
    assert_eq!(names::key("flower-discount", "prismatic"), "flower-discount_prismatic");
    assert_eq!(names::key("flower-discount", "1"), "flower-discount_1");

    let mut c = db::open(Path::new(":memory:")).unwrap();
    let hash = "12345678";
    let now_instant = Instant::now();
    let mut e = MatchStatsEvent::new(now_instant, hash, 1, 0, [true, false, false, false]);
    e.stage(now_instant, "day");
    e.offer(now_instant, 0, 1, &["flower-discount"], Some("flower-discount"), 2);
    e.offer(now_instant, 0, 2, &["flower-discount"], Some("flower-discount"), 3);
    e.finish(now_instant + Duration::from_secs(60), "win", None);
    let match_id = e.id.to_string();
    db::write(&mut c, &e).unwrap();

    // Inject historical silver records (both tier-name and numeric suffix forms) to confirm query compatibility.
    c.execute(
        "INSERT INTO match_hex_choices(match_id,stage,stage_index,hex_type,hex_id,was_picked,decision_ms,tier)
         VALUES(?1,3,1,'player','flower-discount_silver',1,500,'silver'),
               (?1,4,1,'player','flower-discount_1',1,500,'silver')",
        rusqlite::params![match_id],
    )
    .unwrap();

    let v = queries::run(
        &mut c,
        Query { min: 0, ..query(Endpoint::Hexes) },
        hash,
        unix(),
    )
    .unwrap();
    let items = v["items"].as_array().unwrap();
    let find = |hex_id: &str| items.iter().find(|x| x["hex_id"] == hex_id).unwrap();
    assert_eq!(find("flower-discount_gold")["name"], "妙手开花");
    assert_eq!(find("flower-discount_prismatic")["name"], "妙手开花");
    assert_eq!(find("flower-discount_silver")["name"], "妙手开花");
    assert_eq!(find("flower-discount_1")["offers"], 1);
}

#[tokio::test]
async fn cached_hexes_and_levels_isolate_modes_and_filters() {
    use CategoryFilter::{All, Classic, Expansion};
    use ModeFilter::{Coop, Relay};
    let path = path();
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let hash = "cafebabe";
    let t = Instant::now();
    {
        let mut db = db::open(&path).unwrap();
        for (coop, id, base, theme) in [
            (0, "family-pea-burn", "day", "ancient_egypt"),
            (1, "family-pea-freeze", "night", "dark_ages"),
        ] {
            let mut e = MatchStatsEvent::new(t, hash, 1, coop, [true, true, false, false]);
            e.stage(t, base);
            e.offer(t, 0, 1, &[id], Some(id), 2);
            e.end_stage(t, "win", None);
            e.stage(t, theme);
            e.finish(t, "win", None);
            db::write(&mut db, &e).unwrap();
        }
    }
    let (service, drain) = Service::start(&path).unwrap();
    for (mode, min) in [(Relay, 2), (Coop, 1), (Relay, 1), (Coop, 2), (Coop, 1)] {
        let q = Query { mode, min, ..query(Endpoint::Hexes) };
        let body = service.query(q, hash.into()).await.unwrap();
        let json: serde_json::Value = serde_json::from_str(&body).unwrap();
        let items = json["items"].as_array().unwrap();
        assert_eq!(items.len(), usize::from(min == 1));
        if min == 1 {
            assert_eq!(items[0]["hex_id"], if mode == Relay { "family-pea-burn" } else { "family-pea-freeze" });
            assert_eq!(items[0]["picks"], 1);
            assert_eq!(items[0]["carry_matches"], 1);
        }
    }
    for (mode, order, base, theme) in [
        (Relay, [Classic, Expansion, All], "day", "ancient_egypt"),
        (Coop, [All, Expansion, Classic], "night", "dark_ages"),
    ] {
        for category in order {
            let q = Query { mode, category, ..query(Endpoint::Levels) };
            let body = service.query(q, hash.into()).await.unwrap();
            let json: serde_json::Value = serde_json::from_str(&body).unwrap();
            assert_eq!(json["category"], category.as_str());
            let items = json["items"].as_array().unwrap();
            assert_eq!(items.len(), if category == All { 2 } else { 1 });
            assert_eq!(items.iter().any(|v| v["level_id"] == base), category != Expansion);
            assert_eq!(items.iter().any(|v| v["level_id"] == theme), category != Classic);
        }
    }
    drop(drain);
    drop(service);
    std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
}

#[tokio::test]
async fn levels_map_meta_expansion_modes_categories_and_unknown_fallback() {
    let p = path();
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    let hash = "cafebabe";
    let now_i = Instant::now();

    let make_event = |coop_count: usize, is_score: bool, levels: &[&'static str]| -> Box<MatchStatsEvent> {
        let mut e = MatchStatsEvent::new(now_i, hash, 1, coop_count, [true, true, false, false]);
        e.is_score_mode = is_score;
        for (idx, &lv) in levels.iter().enumerate() {
            e.stage(now_i + Duration::from_secs((idx as u64) * 30), lv);
            if idx + 1 < levels.len() {
                e.end_stage(now_i + Duration::from_secs(((idx + 1) as u64) * 30), "win", None);
            }
        }
        e.finish(now_i + Duration::from_secs((levels.len() as u64) * 30), "win", None);
        Box::new(e)
    };

    {
        let mut c = db::open(&p).unwrap();
        db::write(&mut c, &make_event(0, false, &["day", "ancient_egypt", "legacy_custom"])).unwrap();
        db::write(&mut c, &make_event(1, false, &["night", "dark_ages"])).unwrap();
        db::write(&mut c, &make_event(0, true, &["ancient_egypt", "roof"])).unwrap();

        let now = unix();
        // 1. Default race mode (relay + coop, excludes score)
        let race = queries::run(&mut c, query(Endpoint::Levels), hash, now).unwrap();
        assert_eq!(race["category"], "all");
        let items = race["items"].as_array().unwrap();
        assert_eq!(items.len(), 5);
        let find = |mode: &str, id: &str| {
            items
                .iter()
                .find(|x| x["mode"] == mode && x["level_id"] == id)
                .unwrap_or_else(|| panic!("missing ({mode}, {id}) in {items:?}"))
        };
        let egypt = find("relay_roguelike", "ancient_egypt");
        assert_eq!(egypt["name"], "神秘埃及");
        assert_eq!(egypt["short_name"], "埃及");
        assert_eq!(egypt["category"], "expansion");

        let dark = find("coop_roguelike", "dark_ages");
        assert_eq!(dark["name"], "黑暗时代");
        assert_eq!(dark["short_name"], "黑暗");
        assert_eq!(dark["category"], "expansion");

        let legacy = find("relay_roguelike", "legacy_custom");
        assert_eq!(legacy["name"], "legacy_custom");
        assert_eq!(legacy["short_name"], "legacy_custom");
        assert_eq!(legacy["category"], "classic");

        // 2. Relay vs Coop isolation on Levels & Overview
        let relay = queries::run(&mut c, Query { mode: ModeFilter::Relay, ..query(Endpoint::Levels) }, hash, now).unwrap();
        assert!(relay["items"].as_array().unwrap().iter().all(|x| x["mode"] == "relay_roguelike"));
        assert_eq!(relay["items"].as_array().unwrap().len(), 3);
        let coop = queries::run(&mut c, Query { mode: ModeFilter::Coop, ..query(Endpoint::Levels) }, hash, now).unwrap();
        assert!(coop["items"].as_array().unwrap().iter().all(|x| x["mode"] == "coop_roguelike"));
        assert_eq!(coop["items"].as_array().unwrap().len(), 2);
        let score = queries::run(&mut c, Query { mode: ModeFilter::Score, ..query(Endpoint::Levels) }, hash, now).unwrap();
        assert!(score["items"].as_array().unwrap().iter().all(|x| x["mode"] == "score_roguelike"));
        assert_eq!(score["items"].as_array().unwrap().len(), 2);
        let all = queries::run(&mut c, Query { mode: ModeFilter::All, ..query(Endpoint::Levels) }, hash, now).unwrap();
        assert_eq!(all["items"].as_array().unwrap().len(), 7);

        let relay_ov = queries::run(&mut c, Query { mode: ModeFilter::Relay, ..query(Endpoint::Overview) }, hash, now).unwrap();
        assert_eq!(relay_ov["total_matches"], 1);
        let coop_ov = queries::run(&mut c, Query { mode: ModeFilter::Coop, ..query(Endpoint::Overview) }, hash, now).unwrap();
        assert_eq!(coop_ov["total_matches"], 1);

        // 3. Direct CategoryFilter on queries::run
        let exp = queries::run(&mut c, Query { category: CategoryFilter::Expansion, ..query(Endpoint::Levels) }, hash, now).unwrap();
        assert_eq!(exp["category"], "expansion");
        assert_eq!(exp["items"].as_array().unwrap().len(), 2);
        let cls = queries::run(&mut c, Query { category: CategoryFilter::Classic, ..query(Endpoint::Levels) }, hash, now).unwrap();
        assert_eq!(cls["category"], "classic");
        assert_eq!(cls["items"].as_array().unwrap().len(), 3);
    }

    // 4. Service cached in-memory CategoryFilter filtering
    let (service, drain) = Service::start(&p).unwrap();
    let exp_body = service
        .query(
            Query {
                mode: ModeFilter::All,
                category: CategoryFilter::Expansion,
                ..query(Endpoint::Levels)
            },
            hash.into(),
        )
        .await
        .unwrap();
    let exp_json: serde_json::Value = serde_json::from_str(&exp_body).unwrap();
    assert_eq!(exp_json["category"], "expansion");
    assert_eq!(exp_json["items"].as_array().unwrap().len(), 3);

    let cls_body = service
        .query(
            Query {
                mode: ModeFilter::All,
                category: CategoryFilter::Classic,
                ..query(Endpoint::Levels)
            },
            hash.into(),
        )
        .await
        .unwrap();
    let cls_json: serde_json::Value = serde_json::from_str(&cls_body).unwrap();
    assert_eq!(cls_json["category"], "classic");
    assert_eq!(cls_json["items"].as_array().unwrap().len(), 4);

    drop(drain);
    drop(service);
    for _ in 0..50 {
        if std::fs::remove_dir_all(p.parent().unwrap()).is_ok() {
            return;
        }
        thread::sleep(Duration::from_millis(10));
    }
    panic!("stats reader did not close")
}
