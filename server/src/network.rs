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

#[cfg(any(target_os = "linux", target_os = "android"))]
pub(crate) fn enable_tcp_keepalive<S: std::os::fd::AsRawFd>(stream: &S) {
    unsafe extern "C" {
        fn setsockopt(
            socket: i32,
            level: i32,
            option_name: i32,
            option_value: *const core::ffi::c_void,
            option_len: u32,
        ) -> i32;
    }
    const SOL_SOCKET: i32 = 1;
    const SO_KEEPALIVE: i32 = 9;
    const IPPROTO_TCP: i32 = 6;
    const TCP_KEEPIDLE: i32 = 4;
    const TCP_KEEPINTVL: i32 = 5;
    const TCP_KEEPCNT: i32 = 6;
    let fd = stream.as_raw_fd();
    let set = |level: i32, opt: i32, val: i32| {
        let _ = unsafe {
            setsockopt(
                fd,
                level,
                opt,
                (&val as *const i32).cast::<core::ffi::c_void>(),
                core::mem::size_of::<i32>() as u32,
            )
        };
    };
    set(SOL_SOCKET, SO_KEEPALIVE, 1);
    set(IPPROTO_TCP, TCP_KEEPIDLE, 15);
    set(IPPROTO_TCP, TCP_KEEPINTVL, 5);
    set(IPPROTO_TCP, TCP_KEEPCNT, 3);
}

#[cfg(target_os = "windows")]
pub(crate) fn enable_tcp_keepalive<S: std::os::windows::io::AsRawSocket>(stream: &S) {
    #[repr(C)]
    struct TcpKeepalive {
        onoff: u32,
        keepalivetime: u32,
        keepaliveinterval: u32,
    }
    #[link(name = "ws2_32")]
    unsafe extern "system" {
        fn WSAIoctl(
            s: usize,
            dw_io_control_code: u32,
            lpv_in_buffer: *const core::ffi::c_void,
            cb_in_buffer: u32,
            lpv_out_buffer: *mut core::ffi::c_void,
            cb_out_buffer: u32,
            lpcb_bytes_returned: *mut u32,
            lp_overlapped: *mut core::ffi::c_void,
            lp_completion_routine: *mut core::ffi::c_void,
        ) -> i32;
        fn setsockopt(
            s: usize,
            level: i32,
            optname: i32,
            optval: *const core::ffi::c_void,
            optlen: i32,
        ) -> i32;
    }
    const SIO_KEEPALIVE_VALS: u32 = 0x9800_0004;
    const IPPROTO_TCP: i32 = 6;
    const TCP_KEEPCNT: i32 = 16;
    let raw = stream.as_raw_socket() as usize;
    let vals = TcpKeepalive {
        onoff: 1,
        keepalivetime: 15_000,
        keepaliveinterval: 5_000,
    };
    let mut returned: u32 = 0;
    let _ = unsafe {
        WSAIoctl(
            raw,
            SIO_KEEPALIVE_VALS,
            (&vals as *const TcpKeepalive).cast::<core::ffi::c_void>(),
            core::mem::size_of::<TcpKeepalive>() as u32,
            core::ptr::null_mut(),
            0,
            &mut returned,
            core::ptr::null_mut(),
            core::ptr::null_mut(),
        )
    };
    let retries: i32 = 3;
    let _ = unsafe {
        setsockopt(
            raw,
            IPPROTO_TCP,
            TCP_KEEPCNT,
            (&retries as *const i32).cast::<core::ffi::c_void>(),
            core::mem::size_of::<i32>() as i32,
        )
    };
}

#[cfg(not(any(target_os = "linux", target_os = "android", target_os = "windows")))]
pub(crate) fn enable_tcp_keepalive<S>(_stream: &S) {}

fn handle(stream: TcpStream, lobby: &Mutex<Lobby>) -> io::Result<()> {
    stream.set_nodelay(true)?;
    enable_tcp_keepalive(&stream);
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
