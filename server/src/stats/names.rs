pub fn level(id: &str) -> &str {
    crate::stage::map_meta_by_id(id).map_or(id, |m| m.name)
}

pub fn key(id: &str, tier: &str) -> String {
    match id {
        "transmutation" => format!("transmute_{tier}"),
        "stats" | "production" | "haste" | "intensity" | "reserve" | "slot-machine"
        | "double_magazine" | "flower-discount" => format!("{id}_{tier}"),
        _ => id.to_owned(),
    }
}

pub fn perk(id: &str) -> Option<(&'static str, &'static str)> {
    Some(match id {
        "family-pea-burn" => ("family-pea-burn", "豌豆家族·灼烧"),
        "family-pea-poison" => ("family-pea-poison", "豌豆家族·中毒"),
        "family-pea-freeze" => ("family-pea-freeze", "豌豆家族·冰冻"),
        "family-pea-shock" => ("family-pea-shock", "豌豆家族·感电"),
        "family-pea-barrage" => ("family-pea-barrage", "掠地冲击"),
        "family-lobber-burn" => ("family-lobber-burn", "投手家族·灼烧"),
        "family-lobber-poison" => ("family-lobber-poison", "投手家族·中毒"),
        "family-lobber-freeze" => ("family-lobber-freeze", "投手家族·冰冻"),
        "family-lobber-shock" => ("family-lobber-shock", "投手家族·感电"),
        "family-lobber-meteor-rain" => ("family-lobber-meteor-rain", "投手家族·陨石雨"),
        "family-mushroom-burn" => ("family-mushroom-burn", "蘑菇家族·灼烧"),
        "family-mushroom-freeze" => ("family-mushroom-freeze", "蘑菇家族·冰冻"),
        "family-mushroom-shock" => ("family-mushroom-shock", "蘑菇家族·感电"),
        "family-mushroom-spore-burst" => ("family-mushroom-spore-burst", "蘑菇家族·孢子爆发"),
        "stats" => ("stats", "数值"),
        "production" => ("production", "产出"),
        "haste" => ("haste", "急速"),
        "intensity" => ("intensity", "强度"),
        "pea-double-shot" => ("pea-double-shot", "双发快射"),
        "pea-chaos-power" => ("pea-chaos-power", "混元动力"),
        "sunflower-grow-toward-the-sun" => ("sunflower-grow-toward-the-sun", "向阳而生"),
        "wallnut-self-repair" => ("wallnut-self-repair", "自我修复"),
        "wallnut-thorns" => ("wallnut-thorns", "荆棘之甲"),
        "super-glove" => ("super-glove", "超能手套"),
        "bottomless-pocket" => ("bottomless-pocket", "万能口袋"),
        "potato-blazing-mine" => ("potato-blazing-mine", "烈焰地雷"),
        "snow-pea-icebreaker" => ("snow-pea-icebreaker", "破冰穿甲"),
        "snow-pea-frost-rail" => ("snow-pea-frost-rail", "冰梭霜轨"),
        "repeater-staggered-volley" => ("repeater-staggered-volley", "错峰齐射"),
        "repeater-gatling-rehearsal" => ("repeater-gatling-rehearsal", "机枪预演"),
        "cherry-cheap-powder" => ("cherry-cheap-powder", "廉价火药"),
        "cattail-magic" => ("cattail-magic", "神奇猫咪"),
        "flower-discount" => ("flower-discount", "妙手开花"),
        "bonk-master" => ("bonk-master", "功夫大师"),
        "puff-night-raid" => ("puff-night-raid", "夜间突袭"),
        "sun-shroom-colony-resonance" => ("sun-shroom-colony-resonance", "菌落共鸣"),
        "grave-buster-bone-conversion" => ("grave-buster-bone-conversion", "骸骨转化"),
        "hypno-shroom-genetic-mutation" => ("hypno-shroom-genetic-mutation", "基因突变"),
        "ice-shroom-absolute-zero" => ("ice-shroom-absolute-zero", "绝对零度"),
        "ice-shroom-glacial-epoch" => ("ice-shroom-glacial-epoch", "冰川纪元"),
        "lily-pad-water-supply" => ("lily-pad-water-supply", "水上补给"),
        "threepeater-lightweight" => ("threepeater-lightweight", "轻量化改造"),
        "tangle-kelp-cheap-weed" => ("tangle-kelp-cheap-weed", "廉价水草"),
        "starfruit-starlight" => ("starfruit-starlight", "星星点灯"),
        "execute" => ("execute", "斩杀"),
        "tap-dance" => ("tap-dance", "踢踏舞"),
        "hoarding" => ("hoarding", "敛财"),
        "final-execution" => ("final-execution", "终焉处刑"),
        "cob-cannon-compression" => ("cob-cannon-compression", "压缩"),
        "chosen-one" => ("chosen-one", "天选之人"),
        "reserve" => ("reserve", "储备"),
        "double_magazine" => ("double_magazine", "双倍弹匣"),
        "slot-machine" => ("slot-machine", "老虎机"),
        "critical-rhythm" => ("critical-rhythm", "暴击律动"),
        "slow-tempo" => ("slow-tempo", "慢节奏"),
        "transmutation" => ("transmutation", "质变"),
        "score_root_recycle_silver" => ("score_root_recycle_silver", "根系回收·银"),
        "score_root_recycle_gold" => ("score_root_recycle_gold", "根系回收·金"),
        "score_sun_compound" => ("score_sun_compound", "阳光复利"),
        "score_rush_horn" => ("score_rush_horn", "激进号角"),
        "score_frugal_reroll" => ("score_frugal_reroll", "精打细算"),
        _ => return None,
    })
}

pub fn enemy(id: &str) -> Option<&'static str> {
    [
        "thick_hide",
        "reinforced_plating",
        "forced_march",
        "razor_bite",
        "elemental_ward",
        "relay_momentum",
        "heavy_tenacity",
        "low_hp_frenzy",
        "anti_magnet_rivets",
        "deflective_armor",
        "corrosive_deathrattle",
        "emergency_barrier",
        "jack_death_box",
        "armor_relay",
        "damage_cap",
        "unyielding_march",
        "nano_repair",
        "lethal_relay",
        "steel_reinforcement",
        "gargantuar_ally_throw",
    ]
    .into_iter()
    .find(|s| *s == id)
}
pub const ZOMBIES: [(&str, &str); 37] = [
    ("normal", "普通僵尸"),
    ("flag", "旗帜僵尸"),
    ("traffic_cone", "路障僵尸"),
    ("polevaulter", "撑杆跳僵尸"),
    ("pail", "铁桶僵尸"),
    ("newspaper", "读报僵尸"),
    ("door", "铁栅门僵尸"),
    ("football", "橄榄球僵尸"),
    ("dancer", "舞王僵尸"),
    ("backup_dancer", "伴舞僵尸"),
    ("ducky_tube", "鸭子救生圈僵尸"),
    ("snorkel", "潜水僵尸"),
    ("zamboni", "冰车僵尸"),
    ("bobsled", "雪橇僵尸小队"),
    ("dolphin_rider", "海豚骑士僵尸"),
    ("jack_in_the_box", "小丑僵尸"),
    ("balloon", "气球僵尸"),
    ("digger", "矿工僵尸"),
    ("pogo", "跳跳僵尸"),
    ("yeti", "雪人僵尸"),
    ("bungee", "蹦极僵尸"),
    ("ladder", "梯子僵尸"),
    ("catapult", "投石车僵尸"),
    ("gargantuar", "伽刚特尔"),
    ("imp", "小鬼僵尸"),
    ("boss", "僵王博士"),
    ("", "-"),
    ("wallnut_head", "坚果僵尸"),
    ("jalapeno_head", "辣椒僵尸"),
    ("", "-"),
    ("", "-"),
    ("tallnut_head", "高坚果僵尸"),
    ("redeye_gargantuar", "红眼巨人僵尸"),
    ("explorer", "火把僵尸"),
    ("puppeteer", "提线傀儡师"),
    ("puppet", "提线木偶"),
    ("tomb_raiser", "死神僵尸"),
];

pub(super) const EXTENSION_PLANTS: &[(&str, &str)] = &[
    ("bloomerang", "回旋镖射手"),
    ("iceberg_lettuce", "冰山莴苣"),
    ("primal_sunflower", "原始向日葵"),
    ("primal_peashooter", "原始豌豆射手"),
    ("bonkchoy", "菜问"),
    ("lightning_reed", "闪电芦苇"),
    ("snapdragon", "火龙草"),
    ("solar_sage", "太阳鼠尾草"),
];


#[test]
fn explorer_defeat_name_is_stable() {
    assert_eq!(ZOMBIES[crate::stage::ZOMBIE_EXPLORER as usize], ("explorer", "火把僵尸"));
    assert_eq!(ZOMBIES[crate::stage::ZOMBIE_TOMB_RAISER as usize], ("tomb_raiser", "死神僵尸"));
}
