use crate::room::{BreachId, GiftId, MatchStatus, Pause, Room, SUN_GIFT_COST, SeatId, Zombie};

pub(crate) fn append_deliveries(room: &mut Room, seat: SeatId, reply: &mut String) {
    if let Ok(deliveries) = room.pending(seat) {
        for (id, zombie) in deliveries.into_iter().take(32) {
            if zombie.freeze_meter_bp == 0 && zombie.freeze_immune_ticks == 0 {
                reply.push_str(&format!(
                    "ZOMBIE {} {} {} {} {} {} {}\n",
                    id.seat,
                    id.sequence,
                    zombie.kind,
                    zombie.row,
                    zombie.body_hp,
                    zombie.helmet_hp,
                    zombie.chilled_ticks
                ));
            } else {
                reply.push_str(&format!(
                    "ZOMBIE {} {} {} {} {} {} {} {} {}\n",
                    id.seat,
                    id.sequence,
                    zombie.kind,
                    zombie.row,
                    zombie.body_hp,
                    zombie.helmet_hp,
                    zombie.chilled_ticks,
                    zombie.freeze_meter_bp,
                    zombie.freeze_immune_ticks
                ));
            }
        }
    }
    if let Ok(deliveries) = room.pending_sun(seat) {
        for drop in deliveries {
            reply.push_str(&format!(
                "SUN {} {} {}\n",
                drop.id.seat, drop.id.sequence, drop.amount
            ));
        }
    }
    if let Ok(refunds) = room.pending_sun_refunds(seat) {
        for id in refunds.iter().take(32) {
            reply.push_str(&format!("REFUND {} {SUN_GIFT_COST}\n", id.sequence));
        }
    }
}

pub(crate) fn combat_command(
    room: &mut Room,
    seat: SeatId,
    parts: &[&str],
    reconnect_hold: bool,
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
        ["BREACH", id, kind, row, body, helmet, chill]
        | ["BREACH", id, kind, row, body, helmet, chill, _, _] => {
            let sequence = id.parse().ok()?;
            let (freeze_meter_bp, freeze_immune_ticks) = if parts.len() == 9 {
                (parts[7].parse().ok()?, parts[8].parse().ok()?)
            } else {
                (0, 0)
            };
            let zombie = Zombie {
                kind: kind.parse().ok()?,
                row: row.parse().ok()?,
                body_hp: body.parse().ok()?,
                helmet_hp: helmet.parse().ok()?,
                chilled_ticks: chill.parse().ok()?,
                freeze_meter_bp,
                freeze_immune_ticks,
            };
            let id = BreachId { seat, sequence };
            if reconnect_hold && !room.has_breach_receipt(id) {
                return Some(format!("REJECT {sequence}\n"));
            }
            return Some(match room.report_breach(id, zombie) {
                Ok(outcome) => {
                    log(format!("Seat {seat}: breach {sequence}, {outcome:?}"));
                    format!("BREACHED {sequence}\n")
                }
                Err(_) => format!("REJECT {sequence}\n"),
            });
        }
        ["GIFT", id, to] => {
            let sequence = id.parse().ok()?;
            return Some(
                match room.gift_sun(GiftId { seat, sequence }, to.parse().ok()?) {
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
