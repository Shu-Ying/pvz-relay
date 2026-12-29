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
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ModeFilter {
    #[default]
    Race,
    Relay,
    Coop,
    Score,
    All,
}

impl ModeFilter {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Race => "race",
            Self::Relay => "relay",
            Self::Coop => "coop",
            Self::Score => "score",
            Self::All => "all",
        }
    }

    pub fn sql_code(self) -> &'static str {
        self.as_str()
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum CategoryFilter {
    #[default]
    All,
    Classic,
    Expansion,
}

impl CategoryFilter {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Classic => "classic",
            Self::Expansion => "expansion",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Query {
    pub endpoint: Endpoint,
    pub days: Option<u8>,
    pub current: bool,
    pub min: u32,
    pub mode: ModeFilter,
    pub category: CategoryFilter,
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
    let mode_filter = q.mode.sql_code();
    let args = params![since, cfg, mode_filter];
    let mut v = json!({
        "window_days": q.days,
        "config_scope": if q.current {"current"} else {"all"},
        "config_hash": cfg,
        "mode": q.mode.as_str(),
        "cached_at": now,
    });
    match q.endpoint {
        Endpoint::Meta => {
            let (date, count) = tx.query_row(
                "SELECT db_since,(SELECT count(*) FROM matches) FROM schema_version WHERE version=2",
                [], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)),
            )?;
            v = json!({
                "plant_names": names::EXTENSION_PLANTS.iter().copied().collect::<std::collections::BTreeMap<_, _>>(),
                "db_since": date, "schema_version": super::db::CURRENT_SCHEMA_VERSION, "server_version": version(),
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
                   FROM matches
                  WHERE ended_at>=?1 AND (?2 IS NULL OR config_hash=?2)
                    AND (?3='all' OR (?3='score' AND mode='score_roguelike') OR (?3='race' AND mode!='score_roguelike') OR (?3='relay' AND mode='relay_roguelike') OR (?3='coop' AND mode='coop_roguelike'))"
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
                    AND (?3='all' OR (?3='score' AND mode='score_roguelike') OR (?3='race' AND mode!='score_roguelike') OR (?3='relay' AND mode='relay_roguelike') OR (?3='coop' AND mode='coop_roguelike'))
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
            // Direct picks and rewards share a carry set, but only choices are offers.
            let mut stmt = tx.prepare(
                "WITH events AS (
                    SELECT match_id,hex_id,tier,1 AS offered,was_picked AS picked,decision_ms
                    FROM match_hex_choices WHERE hex_type='player'
                    UNION ALL
                    SELECT match_id,target_hex_id,target_tier,0,0,NULL FROM hex_transmutations
                 )
                 SELECT hex_id,tier,sum(offered),sum(picked),
                    count(DISTINCT match_id) FILTER (WHERE picked OR NOT offered),
                    count(DISTINCT match_id) FILTER (WHERE (picked OR NOT offered) AND result='win'),
                    CAST(round(avg(decision_ms) FILTER (WHERE picked)) AS INTEGER),
                    sum(1-offered),
                    count(DISTINCT match_id) FILTER (WHERE NOT offered),
                    count(DISTINCT match_id) FILTER (WHERE NOT offered AND result='win')
                 FROM events JOIN matches USING(match_id)
                 WHERE ended_at>=?1 AND (?2 IS NULL OR config_hash=?2)
                   AND (?3='all' OR (?3='score' AND mode='score_roguelike') OR (?3='race' AND mode!='score_roguelike') OR (?3='relay' AND mode='relay_roguelike') OR (?3='coop' AND mode='coop_roguelike'))
                 GROUP BY hex_id,tier ORDER BY 3 DESC,1,2",
            )?;
            let mut rows = stmt.query(args)?;
            let mut items = vec![];
            let mut tiers = super::db::TIERS.map(|tier| {
                json!({
                    "hex_id":names::key("transmutation",tier),"name":"质变","tier":tier,
                    "is_transmutation":true,"offers":0,"picks":0,"pick_rate":0.0,
                    "carry_matches":0,"carry_wins":0,"carry_win_rate":null
                })
            });
            let mut outputs = vec![];
            let (mut triggers, mut total, mut filtered) = (0i64, 0i64, 0);
            let mut legacy = 0i64;
            while let Some(r) = rows.next()? {
                let id: String = r.get(0)?;
                let offers: i64 = r.get(2)?;
                let Some(tier) = r.get::<_, Option<String>>(1)? else {
                    legacy += offers;
                    continue;
                };
                let source = id == names::key("transmutation", &tier);
                let base = if source {
                    "transmutation"
                } else {
                    id.strip_suffix(&format!("_{tier}")).unwrap_or(&id)
                };
                let name = names::perk(base).map_or(base, |p| p.1);
                let picks = r.get(3)?;
                let held = r.get(4)?;
                let wins = r.get(5)?;
                let win_rate = (held > 0).then(|| rate(wins, held));
                let item = json!({
                    "hex_id":id,"tier":tier,"name":name,"is_transmutation":source,
                    "offers":offers,"picks":picks,"pick_rate":rate(picks,offers),
                    "carry_matches":held,"carry_wins":wins,"carry_win_rate":win_rate,
                    "win_rate_when_picked":win_rate,"avg_decision_ms":r.get::<_,Option<i64>>(6)?
                });
                if source {
                    triggers += picks;
                    let idx = super::db::TIERS
                        .iter()
                        .position(|t| *t == tier)
                        .ok_or(rusqlite::Error::InvalidQuery)?;
                    tiers[idx] = item;
                    continue;
                }
                let count: i64 = r.get(7)?;
                if count > 0 {
                    total += count;
                    let matches = r.get(8)?;
                    let wins = r.get(9)?;
                    let output = json!({
                        "hex_id":id,"tier":tier,"name":name,"is_transmutation":false,"count":count,
                        "carry_matches":matches,"carry_wins":wins,"carry_win_rate":rate(wins,matches)
                    });
                    outputs.push((count, matches, wins, id.clone(), output));
                }
                if offers < i64::from(q.min) {
                    filtered += 1;
                } else {
                    items.push(item);
                }
            }
            outputs.sort_by(|a, b| {
                b.0.cmp(&a.0)
                    .then_with(|| {
                        (i128::from(b.2) * i128::from(a.1))
                            .cmp(&(i128::from(a.2) * i128::from(b.1)))
                    })
                    .then_with(|| a.3.cmp(&b.3))
            });
            let top: Vec<_> = outputs
                .into_iter()
                .take(10)
                .map(|(n, _, _, _, mut item)| {
                    item["share"] = json!(rate(n, total));
                    item
                })
                .collect();
            v["transmutation"] = json!({"total_triggers":triggers,"total_outputs":total,"by_tier":tiers,"top_outputs":top});
            v["legacy_unclassified_offers"] = json!(legacy);
            v["min_offers"] = json!(q.min);
            v["filtered_count"] = json!(filtered);
            v["filtered_low_sample_count"] = json!(filtered);
            v["items"] = json!(items);
        }
        Endpoint::Levels => {
            let mut stmt = tx.prepare(
                "WITH stages AS (
                    SELECT m.mode,s.* FROM matches m JOIN match_stages s USING(match_id)
                    WHERE ended_at>=?1 AND (?2 IS NULL OR config_hash=?2)
                      AND (?3='all' OR (?3='score' AND m.mode='score_roguelike') OR (?3='race' AND m.mode!='score_roguelike') OR (?3='relay' AND m.mode='relay_roguelike') OR (?3='coop' AND m.mode='coop_roguelike'))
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
                    let meta = crate::stage::map_meta_by_id(&id);
                    let name = names::level(&id);
                    let short_name = meta.map_or(id.as_str(), |m| m.short_name);
                    let category = meta.map_or("classic", |m| m.category.as_str());
                    let n = r.get(2)?;
                    Ok(json!({
                        "mode": r.get::<_, String>(0)?,
                        "level_id": id,
                        "name": name,
                        "short_name": short_name,
                        "category": category,
                        "matches": n,
                        "win_rate": rate(r.get(3)?, n),
                        "avg_win_duration_sec": r.get::<_, Option<i64>>(4)?,
                        "top_fail_wave": r.get::<_, Option<i64>>(5)?
                    }))
                })?
                .collect::<Result<Vec<_>>>()?;
            let items = match q.category {
                CategoryFilter::All => items,
                CategoryFilter::Classic | CategoryFilter::Expansion => {
                    let want = q.category.as_str();
                    items
                        .into_iter()
                        .filter(|item| item.get("category").and_then(Value::as_str) == Some(want))
                        .collect()
                }
            };
            v["category"] = json!(q.category.as_str());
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
    out["filtered_count"] = json!(filtered);
    out["filtered_low_sample_count"] = json!(filtered);
    out.to_string().into()
}

pub fn filter_levels(base: &Value, category: CategoryFilter) -> std::sync::Arc<str> {
    let mut out = base.clone();
    if category != CategoryFilter::All {
        let want = category.as_str();
        if let Some(items) = out.get_mut("items").and_then(Value::as_array_mut) {
            items.retain(|item| item.get("category").and_then(Value::as_str) == Some(want));
        }
    }
    out["category"] = json!(category.as_str());
    out.to_string().into()
}
