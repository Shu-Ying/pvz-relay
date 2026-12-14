use super::{names, version};
use rusqlite::{Connection, Result, params};
use serde_json::{Value, json};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Endpoint {
    Overview,
    Hexes,
    Levels,
    Meta,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Query {
    pub endpoint: Endpoint,
    pub days: Option<u8>,
    pub current: bool,
    pub min: u32,
}

fn rate(n: i64, d: i64) -> f64 {
    if d == 0 {
        0.0
    } else {
        (10000. * n as f64 / d as f64).round() / 10000.
    }
}
pub fn run(c: &mut Connection, q: Query, hash: &str, now: i64) -> Result<Value> {
    let tx = c.transaction()?;
    let since = q.days.map_or(0, |d| now - i64::from(d) * 86400);
    let cfg = q.current.then_some(hash);
    let args = params![since, cfg];
    let mut v = json!({
        "window_days": q.days,
        "config_scope": if q.current {"current"} else {"all"},
        "config_hash": cfg,
        "cached_at": now,
    });
    match q.endpoint {
        Endpoint::Meta => {
            let (date, count) = tx.query_row(
                "SELECT db_since,(SELECT count(*) FROM matches) FROM schema_version WHERE version=1",
                [], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)),
            )?;
            v = json!({
                "plant_names": names::EXTENSION_PLANTS.iter().copied().collect::<std::collections::BTreeMap<_, _>>(),
                "db_since": date, "schema_version": 1, "server_version": version(),
                "current_config_hash": hash, "total_matches_all_time": count, "cached_at": now,
                "collected_fields": [
                    "匿名对局及各关结果与时长", "模式、难度、关卡、开局席位与合作席位数",
                    "海克斯展示、选择与决策耗时", "致死僵尸与小推车消耗（有数据时）",
                    "匿名席位漏怪、阳光与卡片赠送", "服务端版本与配置哈希"
                ],
                "excluded_fields": [
                    "IP 地址、端口与地理位置", "玩家昵称与账号信息",
                    "设备码与硬件指纹", "聊天记录、房间标识与密码"
                ],
                "purpose": "仅用于关卡难度、海克斯与植物平衡性优化，数据通过群机器人公开透明展示。"
            });
        }
        Endpoint::Overview => {
            let mut stmt = tx.prepare(
                "SELECT count(*), count(*) FILTER (WHERE result='win'),
                        count(*) FILTER (WHERE result='abandon'),
                        count(*) FILTER (WHERE result='disconnect'),
                        CAST(round(avg(duration_sec) FILTER (WHERE result='win' AND duration_sec>=10)) AS INTEGER),
                        count(*) FILTER (WHERE player_count=1), count(*) FILTER (WHERE player_count=2),
                        count(*) FILTER (WHERE player_count=3), count(*) FILTER (WHERE player_count=4)
                   FROM matches WHERE ended_at>=?1 AND (?2 IS NULL OR config_hash=?2)"
            )?;
            let mut rows = stmt.query(args)?;
            let row = rows.next()?.ok_or(rusqlite::Error::QueryReturnedNoRows)?;
            let num = |i: usize| row.get::<_, i64>(i);
            let n = num(0)?;
            let w = num(1)?;
            v["total_matches"] = json!(n);
            v["win_count"] = json!(w);
            v["win_rate"] = json!(rate(w, n));
            v["abandon_rate"] = json!(rate(num(2)?, n));
            v["disconnect_rate"] = json!(rate(num(3)?, n));
            v["avg_win_duration_sec"] = json!(row.get::<_, Option<i64>>(4)?);
            v["player_count_dist"] = json!({"1":num(5)?,"2":num(6)?,"3":num(7)?,"4":num(8)?});
            let mut stmt = tx.prepare(
                "SELECT killer_zombie, count(*) FROM matches
                  WHERE ended_at>=?1 AND (?2 IS NULL OR config_hash=?2)
                    AND result='lose' AND killer_zombie IS NOT NULL
                  GROUP BY killer_zombie ORDER BY 2 DESC,1 LIMIT 10",
            )?;
            let items = stmt
                .query_map(args, |r| {
                    let id: String = r.get(0)?;
                    let name = names::ZOMBIES
                        .iter()
                        .find(|z| z.0 == id)
                        .map_or(id.as_str(), |z| z.1);
                    Ok(json!({"zombie_id":id,"name":name,"kills":r.get::<_,i64>(1)?}))
                })?
                .collect::<Result<Vec<_>>>()?;
            v["top_killer_zombies"] = json!(items);
        }
        Endpoint::Hexes => {
            // Offer counts include refreshes. Win rate counts each run only once.
            let mut stmt = tx.prepare(
                "SELECT hex_id, count(*), sum(was_picked),
                        count(DISTINCT m.match_id) FILTER (WHERE was_picked=1),
                        count(DISTINCT m.match_id) FILTER (WHERE was_picked=1 AND result='win'),
                        CAST(round(avg(decision_ms) FILTER (WHERE was_picked=1)) AS INTEGER)
                   FROM matches m JOIN match_hex_choices USING(match_id)
                  WHERE ended_at>=?1 AND (?2 IS NULL OR config_hash=?2) AND hex_type='player'
                  GROUP BY hex_id ORDER BY 2 DESC,1",
            )?;
            let mut rows = stmt.query(args)?;
            let mut filtered = 0;
            let mut items = vec![];
            while let Some(r) = rows.next()? {
                let offers: i64 = r.get(1)?;
                if offers < i64::from(q.min) {
                    filtered += 1;
                    continue;
                }
                let id: String = r.get(0)?;
                let name = names::perk(&id).map_or(id.as_str(), |p| p.1);
                let picks = r.get(2)?;
                let held: i64 = r.get(3)?;
                let wins = r.get(4)?;
                items.push(json!({
                    "hex_id": id, "name": name, "offers": offers, "picks": picks,
                    "pick_rate": rate(picks,offers),
                    "win_rate_when_picked": (held>0).then(||rate(wins,held)),
                    "avg_decision_ms": r.get::<_,Option<i64>>(5)?
                }));
            }
            v["min_offers"] = json!(q.min);
            v["filtered_low_sample_count"] = json!(filtered);
            v["items"] = json!(items);
        }
        Endpoint::Levels => {
            let mut stmt = tx.prepare(
                "WITH stages AS (
                    SELECT m.mode,s.* FROM matches m JOIN match_stages s USING(match_id)
                    WHERE ended_at>=?1 AND (?2 IS NULL OR config_hash=?2)
                 ), failures AS (
                    SELECT mode, level_id, end_wave,
                           row_number() OVER(PARTITION BY mode,level_id ORDER BY count(*) DESC,end_wave) AS rank
                      FROM stages WHERE result='lose' AND end_wave IS NOT NULL
                     GROUP BY mode,level_id,end_wave
                 )
                 SELECT s.mode, s.level_id, count(*), sum(result='win'),
                        CAST(round(avg(duration_sec) FILTER(WHERE result='win' AND duration_sec>=10)) AS INTEGER),
                        f.end_wave
                   FROM stages s LEFT JOIN failures f
                     ON s.mode=f.mode AND s.level_id=f.level_id AND f.rank=1
                  GROUP BY s.mode,s.level_id ORDER BY 1,2"
            )?;
            let items = stmt
                .query_map(args, |r| {
                    let id: String = r.get(1)?;
                    let name = match id.as_str() {
                        "day" => "白天",
                        "night" => "黑夜",
                        "pool" => "白天泳池",
                        "night_pool" => "黑夜泳池",
                        "roof" => "屋顶",
                        "boss" => "僵王挑战",
                        "waterway_tracks" => "移花接水",
                        other => other,
                    };
                    let n = r.get(2)?;
                    Ok(json!({
                        "mode": r.get::<_,String>(0)?, "level_id": id, "name": name, "matches": n,
                        "win_rate": rate(r.get(3)?,n),
                        "avg_win_duration_sec": r.get::<_,Option<i64>>(4)?,
                        "top_fail_wave": r.get::<_,Option<i64>>(5)?
                    }))
                })?
                .collect::<Result<Vec<_>>>()?;
            v["items"] = json!(items);
        }
    }
    Ok(v)
}

pub fn filter_hexes(base: &Value, min_offers: u32) -> std::sync::Arc<str> {
    let mut out = base.clone();
    let threshold = i64::from(min_offers);
    let mut filtered = 0u64;
    if let Some(items) = out.get_mut("items").and_then(Value::as_array_mut) {
        let total = items.len();
        items.retain(|item| item.get("offers").and_then(Value::as_i64).unwrap_or(0) >= threshold);
        filtered = (total - items.len()) as u64;
    }
    out["min_offers"] = json!(min_offers);
    out["filtered_low_sample_count"] = json!(filtered);
    out.to_string().into()
}
