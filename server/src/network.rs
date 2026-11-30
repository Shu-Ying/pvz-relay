use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{SocketAddrV4, TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use crate::room::{BreachId, GiftId, MatchStatus, Pause, Room, SUN_GIFT_COST, SeatId, Zombie};

struct Session {
    key: String,
    connected: bool,
}

struct Lobby {
    room: Room,
    sessions: Vec<Option<Session>>,
}

pub fn listen(address: &str, seats: usize) -> io::Result<()> {
    let address: SocketAddrV4 = address.parse().map_err(|_| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "expected an IPv4 address and port",
        )
    })?;
    let listener = TcpListener::bind(address)?;
    println!("Relay listening on {}", listener.local_addr()?);
    serve(listener, seats)
}

pub fn serve(listener: TcpListener, seats: usize) -> io::Result<()> {
    if !(2..=3).contains(&seats) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "expected 2 or 3 seats",
        ));
    }
    let mut room = Room::new(&[5; 3][..seats]).expect("day lawns");
    for seat in 1..=seats {
        room.set_online(seat, false).expect("known seat");
    }
    let lobby = Arc::new(Mutex::new(Lobby {
        room,
        sessions: (0..seats).map(|_| None).collect(),
    }));
    for stream in listener.incoming() {
        let stream = stream?;
        let lobby = Arc::clone(&lobby);
        thread::spawn(move || {
            if let Err(error) = handle(stream, &lobby) {
                eprintln!("Relay connection: {error}");
            }
        });
    }
    Ok(())
}

pub fn read_frame(reader: &mut impl BufRead, line: &mut String, limit: usize) -> io::Result<bool> {
    line.clear();
    if reader.by_ref().take((limit + 1) as u64).read_line(line)? == 0 {
        return Ok(false);
    }
    if line.len() > limit || !line.ends_with('\n') {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "invalid relay frame",
        ));
    }
    Ok(true)
}

fn handle(stream: TcpStream, lobby: &Mutex<Lobby>) -> io::Result<()> {
    stream.set_nodelay(true)?;
    stream.set_read_timeout(Some(Duration::from_secs(15)))?;
    stream.set_write_timeout(Some(Duration::from_secs(3)))?;
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    if !read_frame(&mut reader, &mut line, 256)? {
        return Ok(());
    }
    let parts: Vec<_> = line.split_ascii_whitespace().collect();
    let seat = match parts.as_slice() {
        [mode @ ("JOIN" | "RESUME"), "3", seat, key] => {
            lobby.lock().unwrap().join(seat, key, *mode == "RESUME")
        }
        _ => None,
    };
    let Some(seat) = seat else {
        return reader.get_mut().write_all(b"ERR JOIN\n");
    };

    let result = (|| {
        reader.get_mut().write_all(b"JOINED\n")?;
        while read_frame(&mut reader, &mut line, 256)? {
            let parts: Vec<_> = line.split_ascii_whitespace().collect();
            let reply = lobby.lock().unwrap().command(seat, &parts);
            reader.get_mut().write_all(reply.as_bytes())?;
        }
        Ok(())
    })();
    let mut lobby = lobby.lock().unwrap();
    if let Some(session) = &mut lobby.sessions[seat - 1] {
        session.connected = false;
    }
    lobby.room.set_online(seat, false).expect("known seat");
    println!("Seat {seat} disconnected.");
    result
}

impl Lobby {
    fn join(&mut self, seat: &str, key: &str, resume: bool) -> Option<SeatId> {
        let seat = seat
            .parse::<SeatId>()
            .ok()
            .filter(|seat| (1..=self.sessions.len()).contains(seat))?;
        if key.is_empty()
            || key.len() > 64
            || !key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        {
            return None;
        }
        let slot = &mut self.sessions[seat - 1];
        if resume && slot.is_none() {
            return None;
        }
        if slot
            .as_ref()
            .is_some_and(|session| session.connected || session.key != key)
        {
            return None;
        }
        *slot = Some(Session {
            key: key.to_owned(),
            connected: true,
        });
        self.room.set_online(seat, true).expect("known seat");
        println!("Seat {seat} connected.");
        Some(seat)
    }

    fn command(&mut self, seat: SeatId, parts: &[&str]) -> String {
        self.try_command(seat, parts)
            .unwrap_or_else(|| "ERR COMMAND\n".to_owned())
    }

    fn try_command(&mut self, seat: SeatId, parts: &[&str]) -> Option<String> {
        let room = &mut self.room;
        let reply = match *parts {
            ["SYNC"] => {
                let mut reply = String::new();
                append_deliveries(room, seat, &mut reply);
                let roster: String = self
                    .sessions
                    .iter()
                    .map(|slot| {
                        if slot.as_ref().is_some_and(|session| session.connected) {
                            '1'
                        } else {
                            '0'
                        }
                    })
                    .collect();
                let ready = !roster.contains('0');
                let status = match room.status() {
                    MatchStatus::Running => "R",
                    MatchStatus::Victory => "V",
                    MatchStatus::Defeat => "D",
                };
                reply.push_str(&format!(
                    "STATE {} {} {status} {} {roster}\n",
                    u8::from(ready),
                    u8::from(room.is_paused()),
                    room.board_revision(seat).ok()?
                ));
                reply
            }
            _ => return combat_command(room, seat, parts, false, |line| println!("{line}")),
        };
        Some(reply)
    }
}

pub fn append_deliveries(room: &mut Room, seat: SeatId, reply: &mut String) {
    if let Ok(deliveries) = room.pending(seat) {
        for (id, zombie) in deliveries.into_iter().take(32) {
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

pub fn combat_command(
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
        ["BREACH", id, kind, row, body, helmet, chill] => {
            let sequence = id.parse().ok()?;
            let zombie = Zombie {
                kind: kind.parse().ok()?,
                row: row.parse().ok()?,
                body_hp: body.parse().ok()?,
                helmet_hp: helmet.parse().ok()?,
                chilled_ticks: chill.parse().ok()?,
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
