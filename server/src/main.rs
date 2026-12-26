use std::collections::{BTreeMap, BTreeSet};

use pvz_relay::{
    network,
    room::{BUCKETHEAD_ZOMBIE, BreachId, Error, GiftId, MAX_SUN, Pause, Room, SunDrop, Zombie},
    room_service,
};

const SUN_FADE_START_TICKS: u64 = 750;
const SUN_FADE_TICKS: u64 = 15;

struct SunCoin {
    value: u32,
    expires_at: Option<u64>,
}

#[derive(Default)]
struct SimulatedLawn {
    sun: u32,
    ticks: u64,
    drops: BTreeMap<GiftId, SunCoin>,
    spawned: BTreeSet<GiftId>,
}

impl SimulatedLawn {
    fn spawn_sun(&mut self, drop: SunDrop) {
        if self.spawned.insert(drop.id) {
            self.drops.insert(
                drop.id,
                SunCoin {
                    value: drop.amount,
                    expires_at: None,
                },
            );
        }
    }

    fn land_sun(&mut self, id: GiftId) {
        if let Some(coin) = self.drops.get_mut(&id) {
            coin.expires_at
                .get_or_insert(self.ticks + SUN_FADE_START_TICKS + SUN_FADE_TICKS);
        }
    }

    fn advance(&mut self, ticks: u64, paused: bool) {
        if paused {
            return;
        }
        self.ticks += ticks;
        self.drops
            .retain(|_, coin| coin.expires_at.is_none_or(|deadline| self.ticks < deadline));
    }

    fn pick_up_sun(&mut self, id: GiftId, paused: bool) -> Option<u32> {
        if paused {
            return None;
        }
        let coin = self.drops.remove(&id)?;
        self.sun = (self.sun + coin.value).min(MAX_SUN);
        Some(self.sun)
    }
}

fn breach(seat: usize, sequence: u64) -> BreachId {
    BreachId { seat, sequence }
}

fn sample_zombie() -> Zombie {
    Zombie {
        kind: BUCKETHEAD_ZOMBIE,
        row: 2,
        body_hp: 38,
        helmet_hp: 12,
        armor: None,
        chilled_ticks: 90,
        freeze_meter_bp: 0,
        freeze_immune_ticks: 0,
        shield_hp: 0,
        flags: 0,
        element: Default::default(),
        mind_controlled: false,
        relay_direction: Default::default(),
        charm_owner_seat: -1,
        special_phase: 0,
        charm_stats: None,
        element_slots: Default::default(),
        element_resistance_ticks: Default::default(),
        reactions: None,
        blind_box: None,
        personal_corruption: None,
        thrown: Default::default(),
    }
}

fn main() -> Result<(), Error> {
    let arguments: Vec<_> = std::env::args().skip(1).collect();
    if !arguments.is_empty() {
        let arguments: Vec<_> = arguments.iter().map(String::as_str).collect();
        let (address, seats) = match arguments.as_slice() {
            ["--room-service", secret] | ["--room-service", secret, _] => {
                let log = arguments.get(2).copied().unwrap_or("relay-network.log");
                if let Err(error) = room_service::serve(secret, std::path::Path::new(log)) {
                    eprintln!("Relay room service: {error}");
                    std::process::exit(1);
                }
                return Ok(());
            }
            ["--listen", address] => (*address, 2),
            ["--listen", address, "--seats", "2"] => (*address, 2),
            ["--listen", address, "--seats", "3"] => (*address, 3),
            _ => {
                eprintln!(
                    "Usage: pvz-relay-prototype [--listen IPv4:port [--seats 2|3] | --room-service secret [log-location]]"
                );
                std::process::exit(2);
            }
        };
        if let Err(error) = network::listen(address, seats) {
            eprintln!("Relay server: {error}");
            std::process::exit(1);
        }
        return Ok(());
    }
    let mut room = Room::new(&[5, 5])?;
    let zombie = sample_zombie();
    let id = breach(1, 1);

    room.set_online(2, false)?;
    let first = room.report_breach(id, zombie.clone())?;
    let retry = room.report_breach(id, zombie.clone())?;
    println!("座位 2 离线时的路由 {first:?}，发送方重试 {retry:?}");
    room.set_online(2, true)?;
    println!("座位 2 重连，待应用 {} 条转移", room.pending(2)?.len());
    room.acknowledge(2, id)?;
    println!("确认应用后，待应用 {} 条转移", room.pending(2)?.len());

    room.set_pause(1, Pause::Manual, true)?;
    println!("座位 1 发起手动暂停，全局暂停 {}", room.is_paused());
    room.set_pause(1, Pause::LevelUp, true)?;
    room.set_pause(1, Pause::Manual, false)?;
    println!("解除手动暂停后仍暂停 {}", room.is_paused());
    room.set_pause(1, Pause::LevelUp, false)?;
    println!("完成选卡后仍暂停 {}", room.is_paused());

    let gift = GiftId {
        seat: 1,
        sequence: 1,
    };
    room.gift_sun(gift, 2)?;
    let mut lawn = SimulatedLawn::default();
    for drop in room.pending_sun(2)? {
        lawn.spawn_sun(drop);
        room.acknowledge_sun_spawn(2, drop.id)?;
        println!(
            "座位 2 草坪出现一枚 {} 点阳光，拾取前余额 {}",
            drop.amount, lawn.sun
        );
        lawn.land_sun(gift);
        lawn.advance(1, room.is_paused());
        if let Some(balance) = lawn.pick_up_sun(gift, room.is_paused()) {
            println!("座位 2 拾取后余额 {balance}");
        }
    }

    room.report_clear(2, room.board_revision(2)?)?;
    let later = breach(1, 2);
    let relay_again = room.report_breach(later, zombie)?;
    let revision_1 = room.board_revision(1)?;
    let revision_2 = room.board_revision(2)?;
    let status = room.report_clear(1, revision_1)?;
    println!("座位 1 继续作战并再次转移 {relay_again:?}，当前对局 {status:?}");
    room.acknowledge(2, later)?;
    let status = room.report_clear(2, revision_2)?;
    println!("座位 2 处理完转入的僵尸并重新清场，全队结果 {status:?}");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use pvz_relay::room::{MatchStatus, Outcome};

    #[test]
    fn bounced_zombie_rerolls_once_and_does_not_skip_an_empty_upstream_seat() {
        use pvz_relay::room::{BounceSource, ThrownZombie};

        let mut room = Room::new(&[5, 5, 6]).unwrap();
        let mut zombie = sample_zombie();
        zombie.row = 5;
        zombie.thrown = ThrownZombie {
            source: BounceSource::Umbrella,
            column: 5,
            bounced: true,
            ..Default::default()
        };
        let id = breach(3, 1);
        assert_eq!(room.report_breach(id, zombie.clone()), Ok(Outcome::Relayed { to: 2 }));
        let first_row = room.pending(2).unwrap()[0].1.row;
        assert!(first_row < 5);
        assert_eq!(room.report_breach(id, zombie.clone()), Ok(Outcome::Relayed { to: 2 }));
        let deliveries = room.pending(2).unwrap();
        assert_eq!(deliveries.len(), 1);
        assert_eq!(deliveries[0].1.row, first_row);
        assert_eq!(deliveries[0].1.thrown, zombie.thrown);
        assert_eq!(room.report_breach(id, Zombie { row: 4, ..zombie.clone() }), Err(Error::BreachIdReused));

        room.remove_seat(2).unwrap();
        assert_eq!(room.report_breach(breach(3, 2), zombie.clone()), Ok(Outcome::Relayed { to: 1 }));
        assert_eq!(room.pending(1).unwrap().len(), 1);
        assert_eq!(room.report_breach(breach(1, 1), Zombie { row: 0, ..zombie }), Ok(Outcome::Exited));
        assert_eq!(room.status(), MatchStatus::Running);
    }

    #[test]
    fn offline_seat_remains_the_target_and_replays_until_acknowledged() {
        let mut room = Room::new(&[5, 5, 5]).unwrap();
        let id = breach(1, 1);
        let zombie = sample_zombie();
        room.set_online(2, false).unwrap();
        for _ in 0..2 {
            assert_eq!(
                room.report_breach(id, zombie.clone()),
                Ok(Outcome::Relayed { to: 2 })
            );
        }
        assert!(room.pending(3).unwrap().is_empty());
        room.set_online(2, true).unwrap();
        assert_eq!(room.pending(2), Ok(vec![(id, &zombie)]));
        room.set_online(2, false).unwrap();
        room.set_online(2, true).unwrap();
        assert_eq!(room.pending(2), Ok(vec![(id, &zombie)]));
        assert_eq!(room.acknowledge(3, id), Err(Error::UnknownDelivery));
        room.acknowledge(2, id).unwrap();
        room.acknowledge(2, id).unwrap();
        assert_eq!(
            room.report_breach(id, zombie.clone()),
            Ok(Outcome::Relayed { to: 2 })
        );
        assert!(room.pending(2).unwrap().is_empty());
        let changed = Zombie {
            body_hp: 1,
            ..zombie
        };
        assert_eq!(room.report_breach(id, changed), Err(Error::BreachIdReused));
    }

    #[test]
    fn a_breached_seat_can_send_and_still_receive_another_seats_zombie() {
        let mut room = Room::new(&[5, 5, 5]).unwrap();
        let zombie = sample_zombie();
        assert_eq!(
            room.report_breach(breach(2, 1), zombie.clone()),
            Ok(Outcome::Relayed { to: 3 })
        );
        assert_eq!(
            room.report_breach(breach(1, 1), zombie.clone()),
            Ok(Outcome::Relayed { to: 2 })
        );
        assert_eq!(room.pending(2), Ok(vec![(breach(1, 1), &zombie)]));
    }

    #[test]
    fn unsettled_incoming_relays_do_not_prevent_a_seat_from_relaying_its_zombies() {
        let mut room = Room::new(&[5, 5, 5]).unwrap();
        let zombie = sample_zombie();
        let first = breach(1, 1);
        room.report_breach(first, zombie.clone()).unwrap();
        assert_eq!(
            room.report_breach(breach(2, 1), zombie.clone()),
            Ok(Outcome::Relayed { to: 3 })
        );
        assert_eq!(room.pending(2), Ok(vec![(first, &zombie)]));
        room.acknowledge(2, first).unwrap();
        assert_eq!(
            room.report_breach(breach(2, 1), zombie),
            Ok(Outcome::Relayed { to: 3 })
        );
    }

    #[test]
    fn the_last_seat_decides_defeat_and_its_report_can_be_retried() {
        let mut room = Room::new(&[5, 5]).unwrap();
        let zombie = sample_zombie();
        let id = breach(2, 1);
        assert_eq!(room.report_breach(id, zombie.clone()), Ok(Outcome::Defeat));
        assert_eq!(room.report_breach(id, zombie.clone()), Ok(Outcome::Defeat));
        assert_eq!(
            room.report_breach(breach(1, 1), zombie),
            Err(Error::MatchEnded)
        );
        assert_eq!(room.pending(1), Err(Error::MatchEnded));
    }

    #[test]
    fn a_missing_destination_row_rejects_the_relay_before_any_state_change() {
        let mut room = Room::new(&[6, 5]).unwrap();
        let id = breach(1, 1);
        let zombie = Zombie {
            row: 5,
            ..sample_zombie()
        };
        assert_eq!(
            room.report_breach(id, zombie.clone()),
            Err(Error::IncompatibleRow { to: 2, row: 5 })
        );
        assert!(room.pending(2).unwrap().is_empty());
        assert_eq!(
            room.report_breach(id, Zombie { row: 4, ..zombie }),
            Ok(Outcome::Relayed { to: 2 })
        );
    }

    #[test]
    fn an_unsupported_zombie_leaves_the_delivery_queue_unchanged() {
        let mut room = Room::new(&[5, 5]).unwrap();
        let bungee = Zombie {
            kind: 20, // ZOMBIE_BUNGEE cannot breach the left line
            ..sample_zombie()
        };
        assert_eq!(
            room.report_breach(breach(1, 1), bungee),
            Err(Error::InvalidZombie)
        );
        assert!(room.pending(2).unwrap().is_empty());
    }

    #[test]
    fn pause_reasons_and_seats_hold_and_release_independently() {
        let mut room = Room::new(&[5, 5]).unwrap();
        assert!(!room.is_paused());
        room.set_pause(1, Pause::Manual, true).unwrap();
        assert!(room.is_paused());
        room.set_pause(1, Pause::LevelUp, true).unwrap();
        room.set_pause(2, Pause::Manual, true).unwrap();
        room.set_pause(1, Pause::Manual, false).unwrap();
        room.set_pause(1, Pause::Manual, false).unwrap();
        assert!(room.is_paused());
        room.set_online(2, false).unwrap();
        assert!(room.is_paused());
        room.set_pause(1, Pause::LevelUp, false).unwrap();
        assert!(!room.is_paused());
        room.set_online(2, true).unwrap();
        assert!(!room.is_paused());
    }

    #[test]
    fn victory_waits_for_pending_relays_and_a_fresh_clear_report() {
        let mut room = Room::new(&[5, 5]).unwrap();
        let old_revision = room.board_revision(2).unwrap();
        assert_eq!(room.report_clear(2, old_revision), Ok(MatchStatus::Running));
        let id = breach(1, 1);
        room.report_breach(id, sample_zombie()).unwrap();
        assert_eq!(room.report_clear(1, 0), Err(Error::StaleClear));
        assert_eq!(
            room.report_clear(1, room.board_revision(1).unwrap()),
            Ok(MatchStatus::Running)
        );
        let current_revision = room.board_revision(2).unwrap();
        assert_eq!(
            room.report_clear(2, current_revision),
            Err(Error::PendingRelays)
        );
        room.acknowledge(2, id).unwrap();
        assert_eq!(room.report_clear(2, old_revision), Err(Error::StaleClear));
        assert_eq!(
            room.report_clear(2, current_revision),
            Ok(MatchStatus::Victory)
        );
        assert_eq!(
            room.report_breach(breach(2, 1), sample_zombie()),
            Err(Error::MatchEnded)
        );
    }

    #[test]
    fn gifted_sun_spawns_once_and_only_pickup_increases_the_balance() {
        let mut room = Room::new(&[5, 5, 5]).unwrap();
        let id = GiftId {
            seat: 1,
            sequence: 1,
        };
        let mut lawn = SimulatedLawn {
            sun: 25,
            ..SimulatedLawn::default()
        };
        let drop = room.gift_sun(id, 2).unwrap();
        assert_eq!(drop.amount, 80);
        assert!(room.pending_sun(3).unwrap().is_empty());
        assert_eq!(room.gift_sun(id, 2), Ok(drop));
        assert_eq!(room.gift_sun(id, 3), Err(Error::GiftIdReused));
        assert_eq!(room.pending_sun(2), Ok(vec![drop]));
        assert_eq!(
            room.acknowledge_sun_spawn(1, id),
            Err(Error::UnknownDelivery)
        );
        lawn.spawn_sun(drop);
        lawn.spawn_sun(drop);
        room.acknowledge_sun_spawn(2, id).unwrap();
        assert_eq!(room.gift_sun(id, 2), Ok(drop));
        assert!(room.pending_sun(2).unwrap().is_empty());
        assert_eq!(lawn.drops.len(), 1);
        assert_eq!(lawn.sun, 25);
        assert_eq!(lawn.pick_up_sun(id, true), None);
        assert_eq!(lawn.pick_up_sun(id, false), Some(105));
        lawn.spawn_sun(drop);
        assert_eq!(lawn.pick_up_sun(id, false), None);
        assert_eq!(lawn.sun, 105);
    }

    #[test]
    fn gifts_reject_self_unknown_and_offline_seats_but_replay_a_prior_receipt() {
        let mut room = Room::new(&[5, 5]).unwrap();
        let id = GiftId {
            seat: 1,
            sequence: 1,
        };
        assert_eq!(room.gift_sun(id, 1), Err(Error::InvalidGift));
        assert_eq!(room.gift_sun(id, 3), Err(Error::UnknownSeat));
        room.set_online(2, false).unwrap();
        assert_eq!(room.gift_sun(id, 2), Err(Error::GiftPaused));
        room.set_online(2, true).unwrap();
        assert!(room.pending_sun(2).unwrap().is_empty());
        assert_eq!(room.gift_sun(id, 2), Err(Error::GiftPaused));
        let id = GiftId {
            seat: 1,
            sequence: 2,
        };
        let accepted = room.gift_sun(id, 2).unwrap();
        room.set_online(2, false).unwrap();
        assert_eq!(room.gift_sun(id, 2), Ok(accepted));
    }

    #[test]
    fn pause_and_departure_only_refund_gifts_not_yet_offered() {
        let mut room = Room::new(&[5, 5, 5]).unwrap();
        let offered = GiftId {
            seat: 1,
            sequence: 1,
        };
        let held = GiftId {
            seat: 1,
            sequence: 2,
        };
        let rejected = GiftId {
            seat: 1,
            sequence: 3,
        };
        let now = std::time::Instant::now();
        let offered_drop = room.gift_sun_at(offered, 2, now).unwrap();
        assert_eq!(room.pending_sun(2), Ok(vec![offered_drop]));
        let held_drop = room
            .gift_sun_at(held, 2, now + std::time::Duration::from_secs(3))
            .unwrap();
        room.set_pause(1, Pause::Manual, true).unwrap();
        assert!(room.pending_sun(2).unwrap().is_empty());
        assert_eq!(room.gift_sun(held, 2), Ok(held_drop));
        assert_eq!(room.gift_sun(rejected, 2), Err(Error::GiftPaused));

        room.set_online(1, false).unwrap();
        room.remove_seat(2).unwrap();
        room.set_online(1, true).unwrap();
        assert_eq!(room.gift_sun(rejected, 2), Err(Error::GiftPaused));
        assert_eq!(room.pending_sun_refunds(1).unwrap(), &[held]);
        assert_eq!(
            room.acknowledge_sun_refund(offered),
            Err(Error::UnknownDelivery)
        );
        assert_eq!(room.acknowledge_sun_refund(held), Ok(()));
        assert_eq!(room.acknowledge_sun_refund(held), Ok(()));
        assert!(room.pending_sun_refunds(1).unwrap().is_empty());
        assert_eq!(room.gift_sun(held, 2), Ok(held_drop));
    }

    #[test]
    fn sun_expires_after_landing_and_expiration_pauses_with_the_lawn() {
        let mut room = Room::new(&[5, 5]).unwrap();
        let id = GiftId {
            seat: 1,
            sequence: 1,
        };
        let drop = room.gift_sun(id, 2).unwrap();
        let mut lawn = SimulatedLawn::default();
        lawn.spawn_sun(drop);
        let lifetime = SUN_FADE_START_TICKS + SUN_FADE_TICKS;
        lawn.advance(lifetime, false);
        assert_eq!(lawn.drops.len(), 1);

        lawn.land_sun(id);
        lawn.advance(lifetime - 1, false);
        lawn.advance(lifetime, true);
        assert_eq!(lawn.drops.len(), 1);
        lawn.advance(1, false);
        assert_eq!(lawn.pick_up_sun(id, false), None);
        lawn.spawn_sun(drop);
        assert!(lawn.drops.is_empty());
        assert_eq!(lawn.sun, 0);
    }

    #[test]
    fn overflow_is_discarded_only_when_a_coin_is_picked_up() {
        let mut room = Room::new(&[5, 5]).unwrap();
        let id = GiftId {
            seat: 1,
            sequence: 1,
        };
        let mut lawn = SimulatedLawn {
            sun: MAX_SUN - 10,
            ..SimulatedLawn::default()
        };
        lawn.spawn_sun(room.gift_sun(id, 2).unwrap());
        assert_eq!(lawn.sun, MAX_SUN - 10);
        assert_eq!(lawn.pick_up_sun(id, false), Some(MAX_SUN));
        assert!(lawn.drops.is_empty());
    }
}
