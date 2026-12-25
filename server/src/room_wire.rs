use std::{fmt::Write as _, time::Instant};

use crate::room::{ArmorState, BlindBoxState, BounceSource, Outcome, ThrownZombie, BreachId, CharmArmor, CharmStats, ElementReactions, ElementSlot, ElementState, GiftId, MatchStatus, Pause, RelayDirection, Room, SeatId, Zombie};

/// LAN 42 / online 40. Only the draft reply carries the preview.
pub(crate) fn append_draft_slot(reply: &mut String, slot: &crate::hex_corruption::HexSlotState) {
    write!(reply, " {}:{}:{}:{}:{}:{}",
        slot.frame_state.as_u8(), slot.effective_tier, slot.promotion_steps, slot.reroll_tier,
        slot.pollution_id.as_deref().unwrap_or("-"), slot.next_reroll_guarantee as u8)
        .expect("string writer");
}

#[derive(Clone, Copy)]
pub(crate) enum CombatWire {
    Room,
    Prototype,
}

pub(crate) fn append_deliveries(room: &mut Room, seat: SeatId, reply: &mut String, wire: CombatWire) {
    if let Ok(deliveries) = room.pending(seat) {
        for (id, zombie) in deliveries.into_iter().take(32) {
            write!(reply, "ZOMBIE {} {} {} {} {} {} {}", id.seat, id.sequence, zombie.kind,
                zombie.row, zombie.body_hp, zombie.helmet_hp, zombie.chilled_ticks)
                .expect("string writer");
            match wire {
                CombatWire::Room => {
                    let element = zombie.element;
                    write!(reply, " 0 0 {} {} ELEMENT {} {} {} {} {} {} {} {} {} {} {} {} {} {}",
                        zombie.shield_hp, zombie.flags, element.kind, element.state,
                        element.gauge_bp, element.ticks, element.decay_ticks, element.poison_extended_ticks,
                        element.dot_remaining_scaled, element.trigger_plant, element.owner, element.dot_rate_scaled,
                        element.dot_carry_scaled, element.frostbite, element.corrosion_ticks, element.mist_slow_ticks)
                        .expect("string writer");
                    let [first, second] = zombie.element_slots;
                    if first.kind != 0 || second.kind != 0 {
                        write!(reply, " SLOTS {} {} {} {} {} {}", first.kind, first.gauge_bp, first.age,
                            second.kind, second.gauge_bp, second.age).expect("string writer");
                    }
                    if let Some(reactions) = zombie.reactions {
                        reply.push_str(" REACTIONS");
                        for timer in reactions.timers {
                            write!(reply, " {timer}").expect("string writer");
                        }
                        write!(reply, " {} {} {}", reactions.pyro_accumulator, reactions.pyro_source, reactions.pyro_owner)
                            .expect("string writer");
                        if reactions.shock_cd_ticks > 0 {
                            write!(reply, " {}", reactions.shock_cd_ticks).expect("string writer");
                        }
                    }
                    if zombie.element_resistance_ticks.iter().any(|&ticks| ticks > 0) {
                        reply.push_str(" WARD");
                        for ticks in zombie.element_resistance_ticks {
                            write!(reply, " {ticks}").expect("string writer");
                        }
                    }
                }
                CombatWire::Prototype if zombie.shield_hp != 0 || zombie.flags != 0 || zombie.armor.is_some() => {
                    write!(reply, " {} {} {} {}", zombie.freeze_meter_bp, zombie.freeze_immune_ticks,
                        zombie.shield_hp, zombie.flags).expect("string writer");
                }
                CombatWire::Prototype if zombie.freeze_meter_bp != 0 || zombie.freeze_immune_ticks != 0 => {
                    write!(reply, " {} {}", zombie.freeze_meter_bp, zombie.freeze_immune_ticks)
                        .expect("string writer");
                }
                CombatWire::Prototype => {}
            }
            if let Some(armor) = zombie.armor {
                write!(reply, " ARMOR {} {} {} {} {}", armor.helm_type, armor.extra_helm_type,
                    armor.extra_helm_hp, armor.shield_type, u8::from(armor.is_enraged))
                    .expect("string writer");
                if let Some(bp) = armor.initial_score_bp {
                    write!(reply, " VALUE {bp}").expect("string writer");
                }
                if armor.initial_score_bp.is_some() || armor.initial_armor_experience > 0 || armor.enemy_hex.is_some() {
                    write!(reply, " {}", armor.initial_armor_experience).expect("string writer");
                }
                if let Some(hex) = armor.enemy_hex.filter(|_| matches!(wire, CombatWire::Room)) {
                    write!(reply, " HEX {} {} {} {} {} {} {} {} {} {} {} {} {}",
                        hex.body_max, hex.helm_max, hex.extra_max, hex.shield_max,
                        hex.initial_points, hex.initial_max, hex.age, u8::from(hex.barrier_triggered),
                        hex.barrier_hp, hex.barrier_ticks, u8::from(hex.lethal_buffed), hex.repair_ticks,
                        hex.secondhand_armor_mask)
                        .expect("string writer");
                }
            }
            if let Some(phex) = zombie
                .personal_corruption
                .filter(|p| !p.is_empty() && matches!(wire, CombatWire::Room))
            {
                write!(
                    reply,
                    " PHEX {} {} {} {} {} {} {} {}",
                    phex.hp_bonus_pct,
                    phex.armor_bonus_pct,
                    phex.speed_bonus_pct,
                    phex.bite_bonus_pct,
                    phex.elem_resist_pct,
                    phex.prismatic_mask,
                    phex.global_dr_bp,
                    phex.explosive_resist_bp
                )
                .expect("string writer");
            }
            if let Some(bb) = zombie.blind_box {
                write!(reply, " BLINDBOX 1 {} {} {} {} {} {} {}",
                    bb.shell_hp, u8::from(bb.is_sun_egg), bb.real_kind,
                    bb.real_helm, bb.real_extra_helm, bb.real_shield, bb.real_body_max)
                    .expect("string writer");
            }
            if let Some(stats) = zombie.charm_stats {
                write!(
                    reply,
                    " CHARM 1 {} {} {} {} {} {}",
                    zombie.relay_direction as u8,
                    zombie.charm_owner_seat,
                    zombie.special_phase,
                    stats.body_max,
                    stats.health_percent,
                    stats.damage_percent
                )
                .expect("string writer");
                if let Some(armor) = stats.armor {
                    write!(reply, " {} {} {} {}", armor.helm_max, armor.extra_max, armor.shield_max, u8::from(armor.relay_armor))
                        .expect("string writer");
                }
            }
            if matches!(wire, CombatWire::Room) && zombie.thrown != ThrownZombie::default() {
                let thrown = zombie.thrown;
                write!(reply, " THROW {} {} {} {} {}", thrown.source.as_str(), thrown.column,
                    u8::from(thrown.bounced), thrown.ally_throws, thrown.cooldown_ticks).expect("string writer");
            }
            reply.push('\n');
        }
    }
    if let Ok(deliveries) = room.pending_sun(seat) {
        for drop in deliveries {
            if let Some(card) = drop.card {
                if let Some(chosen) = card.chosen {
                    let imitater_stars = card.imitater_stars.map_or_else(|| "-".to_owned(), |stars| stars.to_string());
                    reply.push_str(&format!("CARDHEX {} {} {} {} {} {} {} {}\n",
                        drop.id.seat, drop.id.sequence, card.seed, card.imitater, card.stars.unwrap_or(0), imitater_stars, card.slot_damage, chosen));
                    continue;
                }
                match (card.stars, card.imitater_stars) {
                    (Some(stars), Some(imitater_stars)) => reply.push_str(&format!(
                        "CARD {} {} {} {} {} {}\n",
                        drop.id.seat, drop.id.sequence, card.seed, card.imitater, stars, imitater_stars
                    )),
                    (Some(stars), None) => reply.push_str(&format!(
                        "CARD {} {} {} {} {}\n",
                        drop.id.seat, drop.id.sequence, card.seed, card.imitater, stars
                    )),
                    (None, _) => reply.push_str(&format!(
                        "CARD {} {} {} {}\n",
                        drop.id.seat, drop.id.sequence, card.seed, card.imitater
                    )),
                }
            } else {
                reply.push_str(&format!(
                    "SUN {} {} {}\n",
                    drop.id.seat, drop.id.sequence, drop.amount
                ));
            }
        }
    }
    if let Ok(refunds) = room.pending_sun_refunds(seat) {
        for id in refunds.iter().take(32) {
            reply.push_str(&format!(
                "REFUND {} {}\n",
                id.sequence,
                room.gift_refund_amount(*id)
            ));
        }
    }
}

fn split_personal_corruption<'a, 'b>(
    tail: &'a [&'b str],
    wire: CombatWire,
) -> Option<(&'a [&'b str], Option<crate::hex_corruption::PersonalCorruptionSnapshot>)> {
    let Some(index) = tail.iter().position(|&field| field == "PHEX") else {
        return Some((tail, None));
    };
    if !matches!(wire, CombatWire::Room) {
        return None;
    }
    let (prefix, fields) = tail.split_at(index);
    let ["PHEX", hp, armor, speed, bite, elem, mask, global_dr_bp, explosive_resist_bp] = fields else {
        return None;
    };
    Some((
        prefix,
        Some(crate::hex_corruption::PersonalCorruptionSnapshot {
            hp_bonus_pct: hp.parse().ok()?,
            armor_bonus_pct: armor.parse().ok()?,
            speed_bonus_pct: speed.parse().ok()?,
            bite_bonus_pct: bite.parse().ok()?,
            elem_resist_pct: elem.parse().ok()?,
            prismatic_mask: mask.parse().ok()?,
            global_dr_bp: global_dr_bp.parse().ok()?,
            explosive_resist_bp: explosive_resist_bp.parse().ok()?,
        }),
    ))
}

fn split_blind_box<'a, 'b>(tail: &'a [&'b str]) -> Option<(&'a [&'b str], Option<BlindBoxState>)> {
    let Some(index) = tail.iter().position(|&field| field == "BLINDBOX") else {
        return Some((tail, None));
    };
    let (prefix, fields) = tail.split_at(index);
    let ["BLINDBOX", "1", shell_hp, is_sun_egg @ ("0" | "1"), real_kind, real_helm, real_extra_helm, real_shield, real_body_max] = fields else {
        return None;
    };
    Some((prefix, Some(BlindBoxState {
        shell_hp: shell_hp.parse().ok()?,
        is_sun_egg: *is_sun_egg == "1",
        real_kind: real_kind.parse().ok()?,
        real_helm: real_helm.parse().ok()?,
        real_extra_helm: real_extra_helm.parse().ok()?,
        real_shield: real_shield.parse().ok()?,
        real_body_max: real_body_max.parse().ok()?,
    })))
}

fn split_charm<'a, 'b>(
    tail: &'a [&'b str],
) -> Option<(&'a [&'b str], RelayDirection, i8, u8, Option<CharmStats>)> {
    let Some(index) = tail.iter().position(|&field| field == "CHARM") else {
        return Some((tail, RelayDirection::Downstream, -1, 0, None));
    };
    let (prefix, charm) = tail.split_at(index);
    let ["CHARM", "1", direction, owner_seat, special_phase, body_max, health_percent, damage_percent, armor @ ..] = charm else {
        return None;
    };
    let relay_direction = match *direction {
        "0" => RelayDirection::Downstream,
        "1" => RelayDirection::Upstream,
        _ => return None,
    };
    let armor = match armor {
        [] => None,
        [helm_max, extra_max, shield_max, relay_armor @ ("0" | "1")] => Some(CharmArmor {
            helm_max: helm_max.parse().ok()?,
            extra_max: extra_max.parse().ok()?,
            shield_max: shield_max.parse().ok()?,
            relay_armor: *relay_armor == "1",
        }),
        _ => return None,
    };
    Some((
        prefix,
        relay_direction,
        owner_seat.parse().ok()?,
        special_phase.parse().ok()?,
        Some(CharmStats {
            body_max: body_max.parse().ok()?,
            health_percent: health_percent.parse().ok()?,
            damage_percent: damage_percent.parse().ok()?,
            armor,
        }),
    ))
}

fn split_element_slots<'a, 'b>(tail: &'a [&'b str]) -> Option<(&'a [&'b str], [ElementSlot; 2])> {
    let Some(index) = tail.iter().position(|&field| field == "SLOTS") else {
        return Some((tail, [ElementSlot::default(); 2]));
    };
    let (prefix, fields) = tail.split_at(index);
    let ["SLOTS", first_kind, first_gauge, first_age, second_kind, second_gauge, second_age] = fields else {
        return None;
    };
    Some((prefix, [
        ElementSlot { kind: first_kind.parse().ok()?, gauge_bp: first_gauge.parse().ok()?, age: first_age.parse().ok()? },
        ElementSlot { kind: second_kind.parse().ok()?, gauge_bp: second_gauge.parse().ok()?, age: second_age.parse().ok()? },
    ]))
}

fn split_throw<'a, 'b>(tail: &'a [&'b str], wire: CombatWire) -> Option<(&'a [&'b str], ThrownZombie)> {
    let Some(index) = tail.iter().position(|&field| field == "THROW") else {
        return Some((tail, ThrownZombie::default()));
    };
    if !matches!(wire, CombatWire::Room) {
        return None;
    }
    let (prefix, suffix) = tail.split_at(index);
    let ["THROW", source, column, bounced, count, cooldown] = suffix else { return None };
    let thrown = ThrownZombie {
        source: match *source {
            "none" => BounceSource::None,
            "umbrella" => BounceSource::Umbrella,
            "blover" => BounceSource::Blover,
            _ => return None,
        },
        column: column.parse().ok()?,
        bounced: match *bounced { "0" => false, "1" => true, _ => return None },
        ally_throws: count.parse().ok()?,
        cooldown_ticks: cooldown.parse().ok()?,
    };
    Some((prefix, thrown))
}

fn split_element_resistance<'a, 'b>(
    tail: &'a [&'b str],
    wire: CombatWire,
) -> Option<(&'a [&'b str], [u16; 4])> {
    let Some(index) = tail.iter().position(|&field| field == "WARD") else {
        return Some((tail, [0; 4]));
    };
    if !matches!(wire, CombatWire::Room) {
        return None;
    }
    let (prefix, fields) = tail.split_at(index);
    let ["WARD", ice, fire, poison, shock] = fields else {
        return None;
    };
    Some((prefix, [ice.parse().ok()?, fire.parse().ok()?, poison.parse().ok()?, shock.parse().ok()?]))
}

fn split_reactions<'a, 'b>(tail: &'a [&'b str]) -> Option<(&'a [&'b str], Option<ElementReactions>)> {
    let Some(index) = tail.iter().position(|&field| field == "REACTIONS") else {
        return Some((tail, None));
    };
    let (prefix, fields) = tail.split_at(index);
    let ["REACTIONS", timers @ .., pyro_accumulator, pyro_source, pyro_owner] = fields.get(..13)? else {
        return None;
    };
    let shock_cd_ticks = match fields.get(13..) {
        Some([]) => 0,
        Some([value]) => value.parse().ok()?,
        _ => return None,
    };
    let mut parsed_timers = [0; 9];
    for (parsed, field) in parsed_timers.iter_mut().zip(timers) {
        *parsed = field.parse().ok()?;
    }
    Some((prefix, Some(ElementReactions {
        timers: parsed_timers,
        shock_cd_ticks,
        pyro_accumulator: pyro_accumulator.parse().ok()?,
        pyro_source: pyro_source.parse().ok()?,
        pyro_owner: pyro_owner.parse().ok()?,
    })))
}

fn split_armor<'a, 'b>(tail: &'a [&'b str]) -> Option<(&'a [&'b str], Option<ArmorState>)> {
    let Some(index) = tail.iter().position(|&field| field == "ARMOR") else {
        return Some((tail, None));
    };
    let (prefix, armor) = tail.split_at(index);
    let ["ARMOR", helm, extra, extra_hp, shield, enraged, bonus @ ..] = armor else {
        return None;
    };
    let flag = |value: &str| match value {
        "0" => Some(false),
        "1" => Some(true),
        _ => None,
    };
    let (initial_score_bp, bonus) = match bonus {
        ["VALUE", bp, rest @ ..] => {
            let value = bp.parse::<u16>().ok()?;
            if value > 15_000 || rest.is_empty() { return None; }
            (Some(value), rest)
        }
        _ => (None, bonus),
    };
    let (initial_armor_experience, enemy_hex) = match bonus {
        [] => (0, None),
        [xp] => (xp.parse().ok()?, None),
        [xp, "HEX", body_max, helm_max, extra_max, shield_max, initial_points, initial_max, age,
            barrier_triggered, barrier_hp, barrier_ticks, lethal_buffed, repair_ticks, secondhand_armor_mask] => (
            xp.parse().ok()?, Some(crate::room::EnemyHexCarry {
                body_max: body_max.parse().ok()?,
                helm_max: helm_max.parse().ok()?,
                extra_max: extra_max.parse().ok()?,
                shield_max: shield_max.parse().ok()?,
                initial_points: initial_points.parse().ok()?,
                initial_max: initial_max.parse().ok()?,
                age: age.parse().ok()?,
                barrier_triggered: flag(barrier_triggered)?,
                barrier_hp: barrier_hp.parse().ok()?,
                barrier_ticks: barrier_ticks.parse().ok()?,
                lethal_buffed: flag(lethal_buffed)?,
                repair_ticks: repair_ticks.parse().ok()?,
                secondhand_armor_mask: secondhand_armor_mask.parse().ok()?,
            }),
        ),
        _ => return None,
    };
    Some((prefix, Some(ArmorState {
        helm_type: helm.parse().ok()?,
        extra_helm_type: extra.parse().ok()?,
        extra_helm_hp: extra_hp.parse().ok()?,
        shield_type: shield.parse().ok()?,
        is_enraged: match *enraged {
            "0" => false,
            "1" => true,
            _ => return None,
        },
        initial_armor_experience,
        initial_score_bp,
        enemy_hex,
    })))
}

fn parse_breach_tail(tail: &[&str], wire: CombatWire) -> Option<(u16, u32, u32, u32, ElementState)> {
    match (wire, tail) {
        (CombatWire::Room, ["0", "0", shield_hp, flags, "ELEMENT", kind, state, gauge_bp,
            ticks, decay_ticks, poison_extended_ticks, dot_remaining_scaled, trigger_plant,
            owner, dot_rate_scaled, dot_carry_scaled, frostbite, corrosion_ticks, mist_slow_ticks]) => {
            Some((0, 0, shield_hp.parse().ok()?, flags.parse().ok()?, ElementState {
                kind: kind.parse().ok()?,
                state: state.parse().ok()?,
                gauge_bp: gauge_bp.parse().ok()?,
                ticks: ticks.parse().ok()?,
                decay_ticks: decay_ticks.parse().ok()?,
                poison_extended_ticks: poison_extended_ticks.parse().ok()?,
                dot_remaining_scaled: dot_remaining_scaled.parse().ok()?,
                trigger_plant: trigger_plant.parse().ok()?,
                owner: owner.parse().ok()?,
                dot_rate_scaled: dot_rate_scaled.parse().ok()?,
                dot_carry_scaled: dot_carry_scaled.parse().ok()?,
                frostbite: frostbite.parse().ok()?,
                corrosion_ticks: corrosion_ticks.parse().ok()?,
                mist_slow_ticks: mist_slow_ticks.parse().ok()?,
            }))
        }
        (CombatWire::Prototype, []) => Some((0, 0, 0, 0, ElementState::default())),
        (CombatWire::Prototype, [meter, immune]) => {
            Some((meter.parse().ok()?, immune.parse().ok()?, 0, 0, ElementState::default()))
        }
        (CombatWire::Prototype, [meter, immune, shield, flags]) => Some((
            meter.parse().ok()?, immune.parse().ok()?, shield.parse().ok()?, flags.parse().ok()?,
            ElementState::default(),
        )),
        _ => None,
    }
}

pub(crate) fn combat_command(
    room: &mut Room,
    seat: SeatId,
    parts: &[&str],
    reconnect_hold: bool,
    now: Instant,
    wire: CombatWire,
    log: impl Fn(String),
) -> Option<String> {
    let reply = match *parts {
        ["PAUSE", held @ ("0" | "1")] => {
            if room.status() != MatchStatus::Running {
                return Some("OK\n".to_owned());
            }
            room.set_pause(seat, Pause::Manual, held == "1").ok()?;
            log(format!("Seat {seat}: global pause {}", room.is_paused()));
            "OK\n"
        }
        ["BREACH", id, kind, row, body, helmet, chill, ref tail @ ..] => {
            let sequence = id.parse().ok()?;
            let Some((tail, thrown)) = split_throw(tail, wire) else {
                return Some(format!("REJECT {sequence}\n"));
            };
            let Some((tail, relay_direction, charm_owner_seat, special_phase, charm_stats)) = split_charm(tail) else {
                return Some(format!("REJECT {sequence}\n"));
            };
            let Some((tail, blind_box)) = split_blind_box(tail) else {
                return Some(format!("REJECT {sequence}\n"));
            };
            let Some((tail, personal_corruption)) = split_personal_corruption(tail, wire) else {
                return Some(format!("REJECT {sequence}\n"));
            };
            let Some((tail, armor)) = split_armor(tail) else {
                return Some(format!("REJECT {sequence}\n"));
            };
            let Some((tail, element_resistance_ticks)) = split_element_resistance(tail, wire) else {
                return Some(format!("REJECT {sequence}\n"));
            };
            let Some((tail, reactions)) = split_reactions(tail) else {
                return Some(format!("REJECT {sequence}\n"));
            };
            let Some((tail, element_slots)) = split_element_slots(tail) else {
                return Some(format!("REJECT {sequence}\n"));
            };
            let Some((freeze_meter_bp, freeze_immune_ticks, shield_hp, flags, element)) = parse_breach_tail(tail, wire) else {
                return Some(format!("REJECT {sequence}\n"));
            };
            let zombie = Zombie {
                kind: kind.parse().ok()?,
                row: row.parse().ok()?,
                body_hp: body.parse().ok()?,
                helmet_hp: helmet.parse().ok()?,
                armor,
                chilled_ticks: chill.parse().ok()?,
                freeze_meter_bp,
                freeze_immune_ticks,
                shield_hp,
                flags,
                element,
                mind_controlled: charm_stats.is_some(),
                relay_direction,
                charm_owner_seat,
                special_phase,
                charm_stats,
                element_slots,
                element_resistance_ticks,
                reactions,
                blind_box,
                personal_corruption,
                thrown,
            };
            let id = BreachId { seat, sequence };
            if reconnect_hold && !room.has_breach_receipt(id) {
                return Some(format!("REJECT {sequence}\n"));
            }
            return Some(match room.report_breach(id, zombie) {
                Ok(outcome) => {
                    log(format!("Seat {seat}: breach {sequence}, {outcome:?}"));
                    if thrown.source != BounceSource::None && outcome == Outcome::Exited {
                        format!("BOUNCE_EXITED {sequence}\n")
                    } else {
                        format!("BREACHED {sequence}\n")
                    }
                }
                Err(_) => format!("REJECT {sequence}\n"),
            });
        }
        ["GIFT", id, to] => {
            let sequence = id.parse().ok()?;
            return Some(
                match room.gift_sun_at(GiftId { seat, sequence }, to.parse().ok()?, now) {
                    Ok(drop) => {
                        log(format!(
                            "Seat {seat} sent {} sun to seat {}",
                            drop.amount, drop.to
                        ));
                        format!("GIFTED {sequence}\n")
                    }
                    Err(_) => format!("REJECT {sequence}\n"),
                },
            );
        }
        ["ACKZ", from, id] => {
            room.acknowledge(
                seat,
                BreachId {
                    seat: from.parse().ok()?,
                    sequence: id.parse().ok()?,
                },
            )
            .ok()?;
            log(format!("Seat {seat} applied zombie {from}/{id}."));
            "OK\n"
        }
        ["ACKS", from, id] => {
            let was_running = room.status() == MatchStatus::Running;
            room.acknowledge_sun_spawn(
                seat,
                GiftId {
                    seat: from.parse().ok()?,
                    sequence: id.parse().ok()?,
                },
            )
            .ok()?;
            log(format!("Seat {seat} spawned sun {from}/{id}."));
            if was_running && room.status() == MatchStatus::Victory {
                log("Team victory.".to_owned());
            }
            "OK\n"
        }
        ["ACKR", id] => {
            room.acknowledge_sun_refund(GiftId {
                seat,
                sequence: id.parse().ok()?,
            })
            .ok()?;
            "OK\n"
        }
        ["CLEAR", revision] => {
            let revision = revision.parse().ok()?;
            if reconnect_hold {
                return Some("RETRY\n".into());
            }
            match room.report_clear(seat, revision) {
                Ok(MatchStatus::Victory) => {
                    log("Team victory.".to_owned());
                    "OK\n"
                }
                Ok(_) => "OK\n",
                Err(_) => "RETRY\n",
            }
        }
        _ => return None,
    };
    Some(reply.to_owned())
}
