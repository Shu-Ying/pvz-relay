use super::*;
use serde_json::{Value, json};
use std::{
    cmp::Reverse,
    collections::HashMap,
    time::{SystemTime, UNIX_EPOCH},
};

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, PartialEq, Eq)]
pub struct SpeedrunEnemyHex {
    pub hex_id: String,
    pub name: String,
    pub tier: String,
}

fn enemy_hex_name(id: &str) -> &str {
    match id {
        "thick_hide" => "厚皮躯体",
        "reinforced_plating" => "镀层加固",
        "forced_march" => "急行军",
        "razor_bite" => "利齿啃噬",
        "elemental_ward" => "元素抗膜",
        "relay_momentum" => "接力势能",
        "heavy_tenacity" => "重甲韧性",
        "low_hp_frenzy" => "残血狂暴",
        "anti_magnet_rivets" => "防磁铆接",
        "deflective_armor" => "偏转装甲",
        "corrosive_deathrattle" => "腐蚀亡语",
        "emergency_barrier" => "应急力场",
        "jack_death_box" => "亡语盒爆",
        "armor_relay" => "防具接力",
        "damage_cap" => "伤害阈值",
        "unyielding_march" => "不屈行军",
        "nano_repair" => "纳米修补",
        "lethal_relay" => "致命接力",
        "steel_reinforcement" => "钢铁增援",
        "gargantuar_ally_throw" => "残血投掷",
        _ => id,
    }
}

fn speedrun_enemy_hexes(active: &[&str]) -> Vec<SpeedrunEnemyHex> {
    let mut seen = BTreeSet::new();
    let mut ranked = Vec::new();
    for &id in active {
        if id.trim().is_empty() || id.len() > 64 || !seen.insert(id) {
            continue;
        }
        // LEGACY_POOLS is ordered silver to prismatic. Unknown IDs rank as silver.
        let rank = enemy_hex::LEGACY_POOLS
            .iter()
            .position(|pool| pool.contains(&id))
            .unwrap_or(0);
        ranked.push((rank, id));
    }
    ranked.sort_by_key(|&(rank, _)| Reverse(rank));
    ranked
        .into_iter()
        .map(|(rank, id)| SpeedrunEnemyHex {
            hex_id: id.to_owned(),
            name: enemy_hex_name(id).to_owned(),
            tier: ["silver", "gold", "prismatic"][rank].to_owned(),
        })
        .collect()
}

struct MowerSummary {
    remaining: u32,
    total: u32,
    lost: u32,
    lost_land: u32,
    lost_water: u32,
}

fn mower_summary(used_mower_rows: u8) -> MowerSummary {
    // Permanent slots from stage::row_to_mower_slot survive changes of map.
    let mask = used_mower_rows & MAX_MOWER_MASK;
    let lost_land = (mask & 0x1F).count_ones();
    let lost_water = (mask & 0x60).count_ones();
    let lost = lost_land + lost_water;
    let total = MAX_MOWER_MASK.count_ones();
    MowerSummary {
        remaining: total.saturating_sub(lost),
        total,
        lost,
        lost_land,
        lost_water,
    }
}

#[derive(Default)]
pub(crate) struct Tracker {
    // Only set for fresh public rooms with a configured upstream.
    pub(crate) enabled: bool,
    pub(super) active: Option<Run>,
    pub(crate) pending: Option<Value>,
}
type Counts = HashMap<i32, u32>;
pub(super) struct Run {
    start: Instant,
    combat_start: Option<Instant>,
    combat_ms: u64,
    has_coop: bool,
    counts: HashMap<(usize, usize), Counts>,
    // Freeze the compact seat numbers at victory, before players can leave.
    final_seats: HashMap<usize, usize>,
}
impl Run {
    fn new(now: Instant, has_coop: bool) -> Self {
        Self {
            start: now,
            combat_start: None,
            combat_ms: 0,
            has_coop,
            counts: HashMap::new(),
            final_seats: HashMap::new(),
        }
    }
    pub(super) fn begin_combat(&mut self, now: Instant) {
        self.combat_start.get_or_insert(now);
    }
    fn stop(&mut self, now: Instant) -> (u64, u64) {
        if let Some(t) = self.combat_start.take() {
            self.combat_ms += now.saturating_duration_since(t).as_millis() as u64;
        }
        let rta = (now.saturating_duration_since(self.start).as_millis() as u64).max(1);
        (rta, self.combat_ms.min(rta))
    }
    fn top(&self, seat: usize) -> Option<(i32, u32)> {
        let mut totals = Counts::new();
        for (&(s, _), entries) in &self.counts {
            if s != seat {
                continue;
            }
            for (&id, &count) in entries {
                if id != 48 && count > 0 {
                    *totals.entry(id).or_default() += count;
                }
            }
        }
        totals.into_iter().max_by_key(|&(id, count)| {
            let support = matches!(
                id,
                1 | 41 | 9 | 76 | 38 | 45 | 16 | 33 | 35 | 25 | 11 | 31 | 37 | 3 | 23 | 30 | 36
            );
            (!support, count, Reverse(id))
        })
    }
}
fn plant_name(id: i32) -> String {
    const NAMES: [&str; 49] = [
        "豌豆射手",
        "向日葵",
        "樱桃炸弹",
        "坚果墙",
        "土豆地雷",
        "寒冰射手",
        "大嘴花",
        "双发射手",
        "小喷菇",
        "阳光菇",
        "大喷菇",
        "墓碑吞噬者",
        "魅惑菇",
        "胆小菇",
        "寒冰菇",
        "毁灭菇",
        "睡莲",
        "窝瓜",
        "三线射手",
        "缠绕海草",
        "火爆辣椒",
        "地刺",
        "火炬树桩",
        "高坚果",
        "海蘑菇",
        "路灯花",
        "仙人掌",
        "三叶草",
        "裂荚射手",
        "杨桃",
        "南瓜头",
        "磁力菇",
        "卷心菜投手",
        "花盆",
        "玉米投手",
        "咖啡豆",
        "大蒜",
        "叶子保护伞",
        "金盏花",
        "西瓜投手",
        "机枪射手",
        "双子向日葵",
        "忧郁菇",
        "香蒲",
        "冰西瓜",
        "吸金磁",
        "地刺王",
        "玉米加农炮",
        "模仿者",
    ];
    match id {
        0..=48 => NAMES[id as usize],
        53 => "回旋镖射手",
        75 => "冰山莴苣",
        76 => "原始向日葵",
        77 => "原始豌豆射手",
        78 => "菜问",
        79 => "闪电芦苇",
        80 => "火龙草",
        81 => "太阳鼠尾草",
        _ => return format!("植物#{id}"),
    }
    .into()
}

fn participant(
    seat: usize,
    role: &str,
    m: &Member,
    owner: &Member,
    top: Option<(i32, u32)>,
    hex_cfg: &crate::hex_corruption::HexCorruptionConfig,
    is_score_mode: bool,
) -> Value {
    let bound = m.leaderboard_token.is_some();
    let top = top.filter(|_| bound);
    let nickname = bound.then(|| {
        let bytes = m
            .name
            .as_bytes()
            .as_chunks::<2>()
            .0
            .iter()
            .filter_map(|p| Some(hex_nibble(p[0]).ok()? * 16 + hex_nibble(p[1]).ok()?))
            .collect::<Vec<_>>();
        String::from_utf8_lossy(&bytes).into_owned()
    });
    let hexes: Vec<_> = cloud_save::held(owner)
        .into_iter()
        .filter(|_| bound)
        .map(|h| {
            let (id, name) = crate::stats::names::perk(&h.id).unwrap_or((&h.id, &h.id));
            let tier = match h.tier {
                1 => "silver",
                2 => "gold",
                _ => "prismatic",
            };
            json!({
                "hex_id": id, "name": name, "tier": tier,
                "from_transmutation": h.from_transmutation
            })
        })
        .collect();
    let snap = hex_cfg.aggregate_snapshot(&owner.personal_corruptions);
    let sun_penalty = hex_cfg.opening_sun_penalty(&owner.personal_corruptions);
    let supply_shortage = hex_cfg.supply_shortage_penalty(&owner.personal_corruptions);
    let entries: Vec<_> = owner
        .personal_corruptions
        .iter()
        .map(|entry| {
            let tier = match entry.tier {
                1 => "silver",
                2 => "gold",
                _ => "prismatic",
            };
            json!({ "id": entry.id, "tier": tier })
        })
        .collect();
    let personal_corruptions = json!({
        "hp_bonus_pct": snap.hp_bonus_pct,
        "armor_bonus_pct": snap.armor_bonus_pct,
        "speed_bonus_pct": snap.speed_bonus_pct,
        "bite_bonus_pct": snap.bite_bonus_pct,
        "elem_resist_pct": snap.elem_resist_pct,
        "prismatic_mask": snap.prismatic_mask,
        "global_dr_bp": snap.global_dr_bp,
        "explosive_resist_bp": snap.explosive_resist_bp,
        "opening_sun_penalty": sun_penalty,
        "supply_shortage_penalty": supply_shortage,
        "count": entries.len(),
        "entries": entries
    });
    let mut obj = json!({
        "seat_index": seat, "role": role, "is_bound": bound,
        "leaderboard_token": m.leaderboard_token,
        "nickname": nickname, "show_qq_avatar": bound && m.show_qq_avatar,
        "main_plant_id": top.map(|v| v.0),
        "main_plant_name": top.map(|v| plant_name(v.0)),
        "main_plant_count": top.map(|v| v.1),
        "hexes": hexes,
        "personal_corruptions": personal_corruptions
    });
    if is_score_mode {
        obj["seat_score"] = json!(owner.seat_output_score);
    }
    obj
}

impl RoomState {
    pub(crate) fn set_leaderboard(&mut self, connection: u64, token: Option<String>, want: bool) {
        for m in self.members.iter_mut().chain(&mut self.observers).flatten() {
            let target = if m.connection == Some(connection) {
                m
            } else if let Some(p) = m
                .partner
                .as_mut()
                .filter(|p| p.connection == Some(connection))
            {
                p
            } else {
                continue;
            };
            target.show_qq_avatar = want && token.is_some();
            target.leaderboard_token = token;
            break;
        }
    }
    pub(super) fn start_speedrun(&mut self, now: Instant) {
        self.speedrun.active = None;
        if self.speedrun.enabled
            && self.settings.port.is_none()
            && self.cloud.pending_resume.is_none()
        {
            self.speedrun.active = Some(Run::new(
                now,
                self.members
                    .iter()
                    .flatten()
                    .any(|m| m.partner.as_ref().is_some_and(|p| !p.coop_departed)),
            ));
        }
    }
    pub(super) fn record_plants(
        &mut self,
        seat: SeatId,
        stage: &str,
        entries: &[&str],
    ) -> Result<String, RoomError> {
        let index = stage.parse::<usize>().map_err(|_| "INVALID")?;
        if self.settings.port.is_some()
            || entries.len() > 128
            || self.run.as_ref().is_none_or(|r| r.stage_index != index)
        {
            return Err("INVALID");
        }
        if matches!(
            self.phase,
            Phase::Playing | Phase::Finished { result: 'V', .. }
        ) && let Some(run) = &mut self.speedrun.active
        {
            let mut counts = Counts::new();
            for e in entries {
                let (id, n) = e.split_once(':').ok_or("INVALID")?;
                let id = id.parse::<i32>().map_err(|_| "INVALID")?;
                let n = n.parse::<u32>().map_err(|_| "INVALID")?;
                if id >= 0 && id != 48 && n > 0 {
                    counts.insert(id, n.min(9999));
                }
            }
            run.counts.insert((seat - 1, index), counts);
            if let Some(&number) = run.final_seats.get(&(seat - 1))
                && let Some(payload) = &mut self.speedrun.pending
                && let Some(players) = payload["participants"].as_array_mut()
            {
                let top = run.top(seat - 1);
                for player in players {
                    if player["seat_index"] == number && player["is_bound"] == true {
                        player["main_plant_id"] = json!(top.map(|v| v.0));
                        player["main_plant_name"] = json!(top.map(|v| plant_name(v.0)));
                        player["main_plant_count"] = json!(top.map(|v| v.1));
                    }
                }
            }
        }
        Ok("OK\n".into())
    }
    pub(crate) fn take_speedrun_submission(&mut self) -> Option<Value> {
        // Let every lawn flush its post-CLEAR / post-Defeat counts during the results window.
        if matches!(self.phase, Phase::Finished { result: 'V', .. }) && !self.is_empty() {
            return None;
        }
        if matches!(
            self.run.as_ref().and_then(|r| r.results.finish),
            Some(super::FinishReport::DefeatPending { .. })
        ) && !self.is_empty()
        {
            return None;
        }
        self.speedrun.pending.take()
    }

    pub(super) fn refresh_score_submission_totals(&mut self) {
        if self.settings.game_mode != crate::stage::GameMode::Score {
            return;
        }
        let Some(payload) = &mut self.speedrun.pending else {
            return;
        };
        let Some(state) = &self.run else {
            return;
        };
        let mut seat_scores: Vec<i64> = self
            .members
            .iter()
            .flatten()
            .map(|m| m.seat_output_score)
            .collect();
        if state.departed_seat_score_sum > 0 {
            seat_scores.push(state.departed_seat_score_sum);
        }
        let raw_total: i64 = state
            .team_public_score
            .saturating_add(seat_scores.iter().copied().fold(0i64, i64::saturating_add));
        let normalized = crate::score_mode::normalized_rank_score(
            state.team_public_score,
            &seat_scores,
            state.initial_seat_count,
        );
        payload["team_public_score"] = json!(state.team_public_score);
        payload["raw_team_total_score"] = json!(raw_total);
        payload["normalized_rank_score"] = json!(normalized);
        if let Some(players) = payload["participants"].as_array_mut() {
            let mut seat_idx = 0usize;
            for m in self.members.iter().flatten() {
                for player in players.iter_mut() {
                    if player["seat_index"] == seat_idx {
                        player["seat_score"] = json!(m.seat_output_score);
                    }
                }
                seat_idx += 1;
            }
        }
    }

    pub(super) fn finish_speedrun_stage(&mut self, now: Instant, result: char) {
        let Some(mut run) = self.speedrun.active.take() else {
            return;
        };
        let (rta, combat) = run.stop(now);
        let is_score_mode = self.settings.game_mode == crate::stage::GameMode::Score;
        if result != 'V' && !(is_score_mode && result == 'D') {
            return;
        }
        if result == 'V' && self.has_next_stage() {
            self.speedrun.active = Some(run);
            return;
        }
        let Some(difficulty) = Difficulty::from_u8(self.settings.difficulty) else {
            return;
        };
        let hex_cfg = crate::hex_corruption::HexCorruptionConfig::from_game_config(&self.game_config);
        let mut participants = vec![];
        let mut seats = 0;
        let mut bound = false;
        let mut seat_scores = Vec::new();
        for (index, m) in self.members.iter().enumerate() {
            let Some(m) = m else { continue };
            run.final_seats.insert(index, seats);
            let top = run.top(index);
            bound |= m.leaderboard_token.is_some();
            seat_scores.push(m.seat_output_score);
            participants.push(participant(seats, "main", m, m, top, &hex_cfg, is_score_mode));
            if !is_score_mode
                && let Some(p) = m.partner.as_deref().filter(|p| !p.coop_departed)
            {
                run.has_coop = true;
                bound |= p.leaderboard_token.is_some();
                participants.push(participant(seats, "coop_p2", p, m, top, &hex_cfg, is_score_mode));
            }
            seats += 1;
        }
        if !bound {
            return;
        }
        let Some(state) = &self.run else { return };
        let id = state
            .stats_match_id
            .or_else(|| self.stats.as_ref().map(|s| s.id))
            .unwrap_or_else(uuid::Uuid::new_v4);
        let mowers = mower_summary(self.used_mower_rows);
        let reached_stage = state.stage_index + 1;
        let result_str = if result == 'V' { "victory" } else { "defeat" };
        let raw_total: i64 = state
            .team_public_score
            .saturating_add(seat_scores.iter().copied().fold(0i64, i64::saturating_add));
        let normalized = crate::score_mode::normalized_rank_score(
            state.team_public_score,
            &seat_scores,
            state.initial_seat_count,
        );
        let stages_json: Vec<Value> = if is_score_mode {
            build_score_stages_json(&state.score_plans, reached_stage)
        } else {
            Vec::new()
        };
        let mut payload = json!({
            "match_id": id.to_string(),
            "mode": self.settings.game_mode.config_key(),
            "result": result_str,
            "reached_stage": reached_stage,
            "difficulty": difficulty.config_key(),
            "config_hash": self.game_config.hash().chars().take(8).collect::<String>(),
            "server_version": crate::stats::version(),
            "seat_count": seats,
            "has_coop": run.has_coop,
            "rta_ms": rta,
            "combat_ms": combat,
            "mowers_remaining": mowers.remaining,
            "mowers_total": mowers.total,
            "mowers_lost": mowers.lost,
            "mowers_lost_land": mowers.lost_land,
            "mowers_lost_water": mowers.lost_water,
            "completed_at": SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs(),
            "enemy_hexes": speedrun_enemy_hexes(&state.active_enemy_hexes),
            "participants": participants
        });
        if is_score_mode {
            payload["normalized_rank_score"] = json!(normalized);
            payload["raw_team_total_score"] = json!(raw_total);
            payload["team_public_score"] = json!(state.team_public_score);
            payload["stages"] = json!(stages_json);
        }
        self.speedrun.pending = Some(payload);
        self.speedrun.active = Some(run);
    }
}

fn build_score_stages_json(
    plans: &[crate::score_mode::ScoreStagePlan],
    reached_stage: usize,
) -> Vec<Value> {
    plans
        .iter()
        .take(reached_stage)
        .enumerate()
        .map(|(i, plan)| {
            let mid = plan.mutator_id.as_deref();
            let (effective_map, effective_theme) = crate::stage::resolve_effective_map_theme(
                plan.map,
                plan.map_theme,
                mid,
                false,
            );
            let (terrain_id, terrain_name, terrain_short_name) =
                if let Some(meta) = effective_theme.meta() {
                    (meta.id, meta.name, meta.short_name)
                } else {
                    (
                        crate::score_mode::terrain_id(effective_map),
                        crate::score_mode::terrain_name(effective_map),
                        effective_map.meta().short_name,
                    )
                };
            json!({
                "stage": i + 1,
                "terrain_id": terrain_id,
                "terrain_name": terrain_name,
                "terrain_short_name": terrain_short_name,
                "mutator_id": mid,
                "mutator_name": mid.map(crate::score_mode::mutator_name),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_registered_enemy_hex_matches_chinese_resources() {
        let zh: Value =
            serde_json::from_str(include_str!("../../config/relay-zh-CN.json")).unwrap();
        let mut ids = BTreeSet::new();
        for (pool, tier) in enemy_hex::LEGACY_POOLS.iter().zip(["silver", "gold", "prismatic"]) {
            for &id in *pool {
                assert!(ids.insert(id), "duplicate enemy hex: {id}");
                let entries = speedrun_enemy_hexes(&[id]);
                assert_eq!(entries.len(), 1, "{id}");
                let entry = &entries[0];
                assert_eq!(entry.hex_id, id);
                assert_eq!(entry.tier, tier, "{id}");
                assert_ne!(entry.name, id);
                assert!(
                    entry.name.chars().any(|c| ('一'..='鿿').contains(&c)),
                    "{id}"
                );
                let key = format!("RELAY_ENEMY_HEX_{}", id.to_ascii_uppercase());
                assert_eq!(zh[key], entry.name, "{id}");
            }
        }
        // Active roll pools exclude retired relay hexes and include armor_relay in gold (5/8/5 = 18).
        assert_eq!(
            enemy_hex::POOLS.iter().map(|p| p.len()).collect::<Vec<_>>(),
            vec![5, 8, 5]
        );
        assert!(enemy_hex::POOLS[1].contains(&"armor_relay"));
        for pool in enemy_hex::POOLS {
            assert!(!pool.contains(&"relay_momentum"));
            assert!(!pool.contains(&"lethal_relay"));
        }
    }

    #[test]
    fn enemy_hexes_keep_first_occurrence_and_activation_order_within_tier() {
        let entries = speedrun_enemy_hexes(&[
            "thick_hide",
            "unyielding_march",
            "heavy_tenacity",
            "forced_march",
            "thick_hide",
            "damage_cap",
            "corrosive_deathrattle",
            "heavy_tenacity",
        ]);
        let ids: Vec<_> = entries.iter().map(|entry| entry.hex_id.as_str()).collect();
        assert_eq!(
            ids,
            [
                "unyielding_march",
                "damage_cap",
                "heavy_tenacity",
                "corrosive_deathrattle",
                "thick_hide",
                "forced_march",
            ]
        );
        assert_eq!(
            json!(speedrun_enemy_hexes(&["", "unknown_hex", &"x".repeat(65)])),
            json!([{"hex_id":"unknown_hex", "name":"unknown_hex", "tier":"silver"}])
        );
    }

    #[test]
    fn submit_only_contains_active_enemy_hexes() {
        let now = Instant::now();
        let mut r = RoomState::new(
            "test".into(),
            RoomSettings::hosted(1, 1, "41", "-").unwrap(),
            now,
        );
        r.speedrun.enabled = true;
        add_ready_members(&mut r, now);
        r.start(now).unwrap();
        r.set_leaderboard(1, Some("test".into()), false);
        let run = r.run.as_mut().unwrap();
        run.stage_index = run.stages.len() - 1;
        run.enemy_hex_vote = Some(enemy_hex::EnemyHexVote {
            tier: 2,
            candidates: ["heavy_tenacity", "low_hp_frenzy"],
            votes: BTreeMap::new(),
            deadline: now,
            selected: None,
        });
        r.finish_speedrun_stage(now, 'V');
        let body = r.speedrun.pending.unwrap().to_string();
        let payload: Value = serde_json::from_str(&body).unwrap();
        assert_eq!(payload["enemy_hexes"], json!([]));
    }

    fn add_ready_members(r: &mut RoomState, now: Instant) {
        for (i, member) in r.members.iter_mut().enumerate() {
            let key = format!("key-{i}");
            *member = Some(
                prepare_member(
                    MemberProfile {
                        extensions: &[],
                        key: &key,
                        identity: &key,
                        avatar: "0",
                        name_hex: "41",
                        sunflower_trophy: 0,
                    },
                    i == 0,
                    i as u64 + 1,
                    now,
                )
                .unwrap(),
            );
            member.as_mut().unwrap().ready = true;
        }
    }

    #[test]
    fn permanent_mower_slots_ignore_unused_high_bit() {
        for (mask, land, water, lost, remaining) in [
            (0x00, 0, 0, 0, 7),
            (0x60, 0, 2, 2, 5),
            (0x25, 2, 1, 3, 4),
            (0x80, 0, 0, 0, 7),
            (0x1F, 5, 0, 5, 2),
            (0xFF, 5, 2, 7, 0),
        ] {
            let m = mower_summary(mask);
            assert_eq!(
                (m.lost_land, m.lost_water, m.lost, m.remaining, m.total),
                (land, water, lost, remaining, 7),
                "mask={mask:#04x}"
            );
        }
    }

    #[test]
    fn ranking_and_clocks() {
        let now = Instant::now();
        let mut run = Run::new(now, false);
        assert_eq!(run.top(0), None);
        run.counts.insert((0, 0), HashMap::from([(48, 100)]));
        assert_eq!(run.top(0), None);
        run.counts.insert(
            (0, 0),
            HashMap::from([(1, 20), (16, 30), (3, 40), (48, 100)]),
        );
        assert_eq!(run.top(0), Some((3, 40)));
        run.counts.insert((0, 1), HashMap::from([(2, 3), (0, 3)]));
        assert_eq!(run.top(0), Some((0, 3)));
        run.begin_combat(now + Duration::from_secs(2));
        assert_eq!(run.stop(now + Duration::from_secs(5)), (5000, 3000));
        run.begin_combat(now + Duration::from_secs(8));
        assert_eq!(run.stop(now + Duration::from_secs(9)), (9000, 4000));
    }

    #[test]
    fn admission_and_redaction() {
        let now = Instant::now();
        let settings = RoomSettings::hosted(2, 1, "41", "-").unwrap();
        let mut r = RoomState::new("test".into(), settings, now);
        r.speedrun.enabled = true;
        r.settings.port = Some(27015);
        r.start_speedrun(now);
        assert!(r.speedrun.active.is_none());
        r.settings.port = None;
        r.cloud.pending_resume = Some(cloud_save::tests::sample().checkpoint);
        r.start_speedrun(now);
        assert!(r.speedrun.active.is_none());
        r.cloud.pending_resume = None;
        add_ready_members(&mut r, now);
        r.start(now).unwrap();
        r.run.as_mut().unwrap().stages.truncate(2);
        r.phase = Phase::Choosing;
        for m in r.members.iter_mut().flatten() {
            m.picked = true;
        }
        r.begin_pending_battle(now);
        assert!(r.speedrun.active.as_ref().unwrap().combat_start.is_some());
        for _ in 0..2 {
            let id = r.match_id.to_string();
            assert_eq!(
                r.command(
                    1,
                    &["M", &id, "STAGE_PLANT_STATS", "0", "44:5", "48:10"],
                    now
                ),
                "OK\n"
            );
        }
        r.finish_speedrun_stage(now, 'V');
        r.run.as_mut().unwrap().stage_index = 1;
        r.record_plants(1, "1", &["44:4"]).unwrap();
        assert_eq!(r.speedrun.active.as_ref().unwrap().top(0), Some((44, 9)));
        r.finish_speedrun_stage(now, 'V');
        assert!(r.speedrun.pending.is_none());
        r.start_speedrun(now);
        r.set_leaderboard(1, Some("test".into()), true);
        r.record_plants(1, "1", &["44:4"]).unwrap();
        r.record_plants(2, "1", &["2:1"]).unwrap();
        let mut guest = r.members[1].take().unwrap();
        guest.connection = Some(3);
        let mut partner = prepare_member(
            MemberProfile {
                extensions: &[],
                key: "pair",
                identity: "pair",
                avatar: "0",
                name_hex: "42",
                sunflower_trophy: 0,
            },
            false,
            2,
            now,
        )
        .unwrap();
        partner.leaderboard_token = Some("partner".into());
        r.members[1] = Some(guest);
        r.member_mut(1).partner = Some(Box::new(partner));
        r.member_mut(1).earned_augments.push(HeldAugment {
            id: "starfruit-starlight".into(),
            tier: 2,
            from_transmutation: true,
        });
        // Current-stage clear reward, level-up reward and transmutation output.
        for (tier, id) in [(1, "production"), (2, "haste"), (1, "transmutation")] {
            r.member_mut(1).augments.push(AugmentSlot {
                tier,
                source: AugmentSource::StageClear,
                draft: AugmentDraft {
                    selected: id.into(),
                    status: 1,
                    rewards: if id == "transmutation" {
                        vec![(3, "intensity".into()), (2, "reserve".into())]
                    } else {
                        vec![]
                    },
                    ..Default::default()
                },
            });
        }
        // Both pool mowers were lost before reaching the five-row roof.
        r.run.as_mut().unwrap().stages[1].map = StageMap::Roof;
        r.used_mower_rows = 0x60;
        r.run.as_mut().unwrap().active_enemy_hexes =
            vec!["thick_hide", "corrosive_deathrattle", "unyielding_march"];
        r.finish_speedrun_stage(now, 'V');
        let body = r.speedrun.pending.unwrap().to_string();
        let payload: Value = serde_json::from_str(&body).unwrap();
        let keys: BTreeSet<_> = payload
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(
            keys,
            BTreeSet::from([
                "match_id",
                "mode",
                "result",
                "reached_stage",
                "difficulty",
                "config_hash",
                "server_version",
                "seat_count",
                "has_coop",
                "rta_ms",
                "combat_ms",
                "mowers_remaining",
                "mowers_total",
                "mowers_lost",
                "mowers_lost_land",
                "mowers_lost_water",
                "completed_at",
                "participants",
                "enemy_hexes",
            ])
        );
        assert_eq!(payload["mode"], "race");
        assert_eq!(payload["result"], "victory");
        assert_eq!(payload["reached_stage"], 2);
        assert!(payload["participants"][0]["personal_corruptions"].is_object());
        assert_eq!(
            payload["enemy_hexes"],
            json!([
                {"hex_id":"unyielding_march","name":"不屈行军","tier":"prismatic"},
                {"hex_id":"corrosive_deathrattle","name":"腐蚀亡语","tier":"gold"},
                {"hex_id":"thick_hide","name":"厚皮躯体","tier":"silver"}
            ])
        );
        assert_eq!(payload["has_coop"], true);
        assert_eq!(payload["participants"][1]["role"], "coop_p2");
        assert_eq!(payload["participants"][1]["main_plant_count"], 4);
        let main = &payload["participants"][0]["hexes"];
        assert_eq!(main, &payload["participants"][1]["hexes"]);
        assert_eq!(main.as_array().unwrap().len(), 5);
        for (i, (id, tier, converted)) in [
            ("production", "silver", false),
            ("haste", "gold", false),
            ("intensity", "prismatic", true),
            ("reserve", "gold", true),
        ]
        .into_iter()
        .enumerate()
        {
            assert_eq!(main[i + 1]["hex_id"], id);
            assert_eq!(main[i + 1]["tier"], tier);
            assert_eq!(main[i + 1]["from_transmutation"], converted);
        }
        assert_eq!(
            payload["participants"][1]["hexes"][0],
            json!({"hex_id":"starfruit-starlight","name":"星星点灯","tier":"gold","from_transmutation":true})
        );
        assert_eq!(payload["mowers_total"], 7);
        assert_eq!(payload["mowers_remaining"], 5);
        assert_eq!(payload["mowers_lost"], 2);
        assert_eq!(payload["mowers_lost_land"], 0);
        assert_eq!(payload["mowers_lost_water"], 2);
        assert_eq!(
            payload["mowers_lost"],
            payload["mowers_lost_land"].as_u64().unwrap()
                + payload["mowers_lost_water"].as_u64().unwrap()
        );
        assert_eq!(payload["participants"][0]["nickname"], "A");
        assert_eq!(payload["participants"][0]["main_plant_name"], "冰西瓜");
        assert_eq!(
            payload["participants"][2],
            json!({
                "seat_index": 1,
                "role": "main",
                "is_bound": false,
                "nickname": null,
                "leaderboard_token": null,
                "main_plant_name": null,
                "main_plant_id": null,
                "main_plant_count": null,
                "hexes": [],
                "show_qq_avatar": false,
                "personal_corruptions": {
                    "hp_bonus_pct": 0,
                    "armor_bonus_pct": 0,
                    "speed_bonus_pct": 0,
                    "bite_bonus_pct": 0,
                    "elem_resist_pct": 0,
                    "prismatic_mask": 0,
                    "global_dr_bp": 0,
                    "explosive_resist_bp": 0,
                    "opening_sun_penalty": 0,
                    "supply_shortage_penalty": 0,
                    "count": 0,
                    "entries": []
                }
            })
        );
    }

    #[test]
    fn score_stages_emit_effective_map_theme_and_short_name() {
        use crate::score_mode::ScoreStagePlan;
        use crate::stage::{FULL_POOL, LIGHTNING_NIGHT, MapTheme, StageMap, WATERWAY_TRACKS};

        let plans = vec![
            ScoreStagePlan {
                map: StageMap::Day,
                map_theme: MapTheme::Classic,
                mutator_id: None,
            },
            ScoreStagePlan {
                map: StageMap::Day,
                map_theme: MapTheme::AncientEgypt,
                mutator_id: None,
            },
            ScoreStagePlan {
                map: StageMap::Day,
                map_theme: MapTheme::AncientEgypt,
                mutator_id: Some(LIGHTNING_NIGHT.to_string()),
            },
            ScoreStagePlan {
                map: StageMap::Day,
                map_theme: MapTheme::AncientEgypt,
                mutator_id: Some(FULL_POOL.to_string()),
            },
        ];
        let stages = build_score_stages_json(&plans, 4);
        assert_eq!(stages.len(), 4);
        assert_eq!(
            stages[0],
            json!({
                "stage": 1,
                "terrain_id": "day",
                "terrain_name": "前院白天",
                "terrain_short_name": "昼",
                "mutator_id": null,
                "mutator_name": null,
            })
        );
        assert_eq!(
            stages[1],
            json!({
                "stage": 2,
                "terrain_id": "ancient_egypt",
                "terrain_name": "神秘埃及",
                "terrain_short_name": "埃及",
                "mutator_id": null,
                "mutator_name": null,
            })
        );
        assert_eq!(
            stages[2],
            json!({
                "stage": 3,
                "terrain_id": "day",
                "terrain_name": "前院白天",
                "terrain_short_name": "昼",
                "mutator_id": LIGHTNING_NIGHT,
                "mutator_name": "雷电之夜",
            })
        );
        assert_eq!(
            stages[3],
            json!({
                "stage": 4,
                "terrain_id": "pool",
                "terrain_name": "泳池",
                "terrain_short_name": "泳",
                "mutator_id": FULL_POOL,
                "mutator_name": "全水路泳池",
            })
        );

        let extra_plans = vec![
            ScoreStagePlan {
                map: StageMap::Fog,
                map_theme: MapTheme::Classic,
                mutator_id: None,
            },
            ScoreStagePlan {
                map: StageMap::Night,
                map_theme: MapTheme::DarkAges,
                mutator_id: None,
            },
            ScoreStagePlan {
                map: StageMap::Day,
                map_theme: MapTheme::AncientEgypt,
                mutator_id: Some(WATERWAY_TRACKS.to_string()),
            },
        ];
        let extra = build_score_stages_json(&extra_plans, 3);
        assert_eq!(extra[0]["terrain_id"], "fog");
        assert_eq!(extra[0]["terrain_name"], "浓雾");
        assert_eq!(extra[0]["terrain_short_name"], "雾");
        assert_eq!(extra[1]["terrain_id"], "dark_ages");
        assert_eq!(extra[1]["terrain_name"], "黑暗时代");
        assert_eq!(extra[1]["terrain_short_name"], "黑暗");
        assert_eq!(extra[2]["terrain_id"], "day");
        assert_eq!(extra[2]["terrain_short_name"], "昼");
    }
}
