use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{SocketAddrV4, TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use crate::room::{MatchStatus, Room, SeatId};
use crate::room_wire::{CombatWire, append_deliveries, combat_command};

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

// Keep the existing buffered bytes (including pipelined commands). Each
// blocking read gets only the time remaining for the whole receipt exchange.
pub(crate) fn deadline_reader(
    input: &mut BufReader<TcpStream>,
    deadline: Instant,
) -> impl BufRead + '_ {
    struct TimedInput<'a> {
        input: &'a mut BufReader<TcpStream>,
        deadline: Instant,
    }
    impl Read for TimedInput<'_> {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            let remaining = self.deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Err(io::ErrorKind::TimedOut.into());
            }
            self.input.get_ref().set_read_timeout(Some(remaining))?;
            match self.input.read(buf) {
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => Err(io::ErrorKind::TimedOut.into()),
                result => result,
            }
        }
    }
    BufReader::new(TimedInput { input, deadline })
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
                append_deliveries(room, seat, &mut reply, CombatWire::Prototype);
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
            _ => return combat_command(room, seat, parts, false, std::time::Instant::now(), CombatWire::Prototype, |line| println!("{line}")),
        };
        Some(reply)
    }
}
