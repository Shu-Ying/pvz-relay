use super::{MatchStatsEvent, version};
use rusqlite::{Connection, OpenFlags, Result, params};
use std::path::Path;

pub const CURRENT_SCHEMA_VERSION: i64 = 2;
pub const TIERS: [&str; 3] = ["silver", "gold", "prismatic"];
fn tier(q: u8) -> &'static str {
    TIERS[usize::from(q) - 1]
}

pub fn open(path: &Path) -> Result<Connection> {
    let mut c = Connection::open(path)?;
    c.execute_batch("PRAGMA busy_timeout=3000;PRAGMA journal_mode=WAL;PRAGMA synchronous=NORMAL;PRAGMA foreign_keys=ON;")?;
    let tx = c.transaction()?;
    let exists: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='schema_version')",
        [],
        |r| r.get(0),
    )?;
    let version = if exists {
        tx.query_row(
            "SELECT coalesce(max(version),0) FROM schema_version",
            [],
            |r| r.get::<_, i64>(0),
        )?
    } else {
        tx.execute_batch(include_str!("schema.sql"))?;
        1
    };
    match version {
        1 => {
            let has_tier: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM pragma_table_info('match_hex_choices') WHERE name='tier')",
                [], |r| r.get(0),
            )?;
            if !has_tier {
                tx.execute_batch("ALTER TABLE match_hex_choices ADD COLUMN tier TEXT CHECK(tier IN ('silver','gold','prismatic'))")?;
            }
            tx.execute_batch(include_str!("v2.sql"))?;
            tx.execute(
                "UPDATE schema_version SET version=? WHERE version=1",
                [CURRENT_SCHEMA_VERSION],
            )?;
        }
        CURRENT_SCHEMA_VERSION => (),
        _ => return Err(rusqlite::Error::InvalidQuery),
    }
    tx.commit()?;
    Ok(c)
}
pub fn reader(path: &Path) -> Result<Connection> {
    let c = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    c.execute_batch("PRAGMA busy_timeout=3000;PRAGMA synchronous=NORMAL;PRAGMA foreign_keys=ON;PRAGMA query_only=ON;")?;
    Ok(c)
}
pub fn write(c: &mut Connection, e: &MatchStatsEvent) -> Result<()> {
    let tx = c.transaction()?;
    let id = e.id.to_string();
    let last = e.stages.last().ok_or(rusqlite::Error::InvalidQuery)?;
    let mode = if e.is_score_mode {
        "score_roguelike"
    } else if e.coop > 0 {
        "coop_roguelike"
    } else {
        "relay_roguelike"
    };
    tx.execute(
        "INSERT INTO matches(match_id,started_at,ended_at,duration_sec,server_version,
            config_hash,mode,level_id,player_count,difficulty,coop_count,result,killer_zombie,mowers_used)
         VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?,?)",
        params![id,e.started,e.ended,e.duration,version(),e.hash,mode,last.level,
                e.seats.iter().flatten().count(),e.difficulty,e.coop,e.result,last.killer,e.mowers],
    )?;
    for (i, s) in e.stages.iter().enumerate() {
        tx.execute(
            "INSERT INTO match_stages(match_id,stage_index,level_id,duration_sec,result,killer_zombie) VALUES(?,?,?,?,?,?)",
            params![id,i+1,s.level,s.duration,s.result,s.killer],
        )?;
    }
    {
        let mut stmt = tx.prepare(
            "INSERT INTO match_hex_choices(match_id,stage,stage_index,hex_type,hex_id,was_picked,decision_ms,tier)
             VALUES(?,?,?,?,?,?,?,?)"
        )?;
        for h in &e.choices {
            stmt.execute(params![
                id,
                h.round,
                h.stage,
                if h.enemy { "enemy" } else { "player" },
                if h.enemy {
                    h.id.to_owned()
                } else {
                    super::names::key(h.id, tier(h.tier))
                },
                h.decision.is_some(),
                h.decision,
                (!h.enemy).then(|| tier(h.tier))
            ])?;
        }
    }
    for &(source, target, perk) in &e.outputs {
        tx.execute("INSERT INTO hex_transmutations(match_id,source_hex_id,source_tier,target_hex_id,target_tier) VALUES(?,?,?,?,?)",
            params![id,super::names::key("transmutation",tier(source)),tier(source),super::names::key(perk,tier(target)),tier(target)])?;
    }
    for (i, s) in e.seats.iter().enumerate() {
        if let Some(s) = s {
            tx.execute(
                "INSERT INTO match_seat_stats(match_id,seat_index,leaked_zombies,sun_sent,cards_sent)
                 VALUES(?,?,?,?,?)",
                params![id, i, s.leaks, s.sun, s.cards],
            )?;
        }
    }
    tx.commit()
}
