CREATE TABLE IF NOT EXISTS hex_transmutations (
 id INTEGER PRIMARY KEY,
 match_id TEXT NOT NULL REFERENCES matches ON DELETE CASCADE,
 source_hex_id TEXT NOT NULL,
 source_tier TEXT NOT NULL CHECK(source_tier IN ('silver','gold','prismatic')),
 target_hex_id TEXT NOT NULL,
 target_tier TEXT NOT NULL CHECK(target_tier IN ('silver','gold','prismatic'))
);
CREATE INDEX IF NOT EXISTS idx_transmutation_match ON hex_transmutations(match_id);

-- Only immutable single-tier definitions can be recovered from v1.
UPDATE match_hex_choices SET tier='gold' WHERE tier IS NULL AND hex_type='player' AND hex_id IN (
 'pea-double-shot',
 'pea-chaos-power',
 'sunflower-grow-toward-the-sun',
 'wallnut-self-repair',
 'potato-blazing-mine',
 'snow-pea-icebreaker',
 'repeater-staggered-volley',
 'sun-shroom-colony-resonance',
 'grave-buster-bone-conversion',
 'ice-shroom-absolute-zero',
 'starfruit-starlight',
 'execute',
 'hoarding',
 'family-pea-burn',
 'family-pea-poison',
 'family-pea-freeze',
 'family-pea-shock',
 'family-lobber-burn',
 'family-lobber-poison',
 'family-lobber-freeze',
 'family-lobber-shock',
 'family-mushroom-burn',
 'family-mushroom-freeze',
 'family-mushroom-shock',
 'wallnut-thorns',
 'critical-rhythm',
 'slow-tempo'
);
UPDATE match_hex_choices SET tier='prismatic' WHERE tier IS NULL AND hex_type='player' AND hex_id IN (
 'snow-pea-frost-rail',
 'repeater-gatling-rehearsal',
 'hypno-shroom-genetic-mutation',
 'ice-shroom-glacial-epoch',
 'tap-dance',
 'final-execution',
 'cob-cannon-compression',
 'chosen-one',
 'bottomless-pocket',
 'family-pea-barrage',
 'family-lobber-meteor-rain',
 'family-mushroom-spore-burst',
 'super-glove'
);
UPDATE match_hex_choices SET tier='silver' WHERE tier IS NULL AND hex_type='player' AND hex_id IN (
 'cherry-cheap-powder',
 'puff-night-raid',
 'lily-pad-water-supply',
 'threepeater-lightweight',
 'tangle-kelp-cheap-weed'
);
