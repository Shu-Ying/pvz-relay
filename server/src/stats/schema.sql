CREATE TABLE IF NOT EXISTS schema_version (
 version INTEGER PRIMARY KEY, db_since TEXT NOT NULL
);
INSERT OR IGNORE INTO schema_version VALUES (1,date('now'));
CREATE TABLE IF NOT EXISTS matches (
 match_id TEXT PRIMARY KEY NOT NULL,
 started_at INTEGER NOT NULL, ended_at INTEGER NOT NULL, duration_sec INTEGER NOT NULL,
 server_version TEXT NOT NULL, client_version TEXT, config_hash TEXT NOT NULL,
 mode TEXT NOT NULL, level_id TEXT NOT NULL, player_count INTEGER NOT NULL CHECK(player_count BETWEEN 1 AND 4),
 difficulty INTEGER NOT NULL, coop_count INTEGER NOT NULL,
 result TEXT NOT NULL CHECK(result IN ('win','lose','abandon','disconnect','error')),
 end_wave INTEGER, killer_zombie TEXT, mowers_used INTEGER, remaining_sun INTEGER, rtt_bucket TEXT
);
CREATE TABLE IF NOT EXISTS match_stages (
 match_id TEXT NOT NULL REFERENCES matches ON DELETE CASCADE, stage_index INTEGER NOT NULL,
 level_id TEXT NOT NULL, duration_sec INTEGER NOT NULL, result TEXT NOT NULL,
 end_wave INTEGER, killer_zombie TEXT, PRIMARY KEY(match_id,stage_index)
);
CREATE TABLE IF NOT EXISTS match_hex_choices (
 id INTEGER PRIMARY KEY AUTOINCREMENT, match_id TEXT NOT NULL REFERENCES matches ON DELETE CASCADE,
 stage INTEGER NOT NULL, stage_index INTEGER NOT NULL, hex_type TEXT NOT NULL, hex_id TEXT NOT NULL,
 was_picked INTEGER NOT NULL CHECK(was_picked IN (0,1)), decision_ms INTEGER
);
CREATE TABLE IF NOT EXISTS match_plant_stats (
 id INTEGER PRIMARY KEY AUTOINCREMENT, match_id TEXT NOT NULL REFERENCES matches ON DELETE CASCADE,
 plant_id TEXT NOT NULL, planted_count INTEGER NOT NULL DEFAULT 0, shoveled_count INTEGER NOT NULL DEFAULT 0, max_star INTEGER
);
CREATE TABLE IF NOT EXISTS match_seat_stats (
 id INTEGER PRIMARY KEY AUTOINCREMENT, match_id TEXT NOT NULL REFERENCES matches ON DELETE CASCADE,
 seat_index INTEGER NOT NULL CHECK(seat_index BETWEEN 0 AND 3),
 leaked_zombies INTEGER DEFAULT 0, sun_sent INTEGER DEFAULT 0, cards_sent INTEGER DEFAULT 0
);
CREATE INDEX IF NOT EXISTS idx_matches_ended_cfg ON matches(ended_at,config_hash);
CREATE INDEX IF NOT EXISTS idx_matches_cfg_ended ON matches(config_hash,ended_at);
CREATE INDEX IF NOT EXISTS idx_hex_match ON match_hex_choices(match_id);
CREATE INDEX IF NOT EXISTS idx_hex_id ON match_hex_choices(hex_id);
