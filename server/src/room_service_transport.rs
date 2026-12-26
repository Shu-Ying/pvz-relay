use std::fs::File;
use std::io::{self, BufReader, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream, UdpSocket};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

#[path = "room_service_spectate.rs"]
mod spectate;
use spectate::SpectateHub;

use crate::{game_config::{GameConfig, MAX_BYTES}, network::read_frame};

use super::v4::{closed_reply, error_reply};
use super::{HEARTBEAT, Phase, RoomError, RoomSettings, RoomState, valid_token};

const DISCOVERY_PORT: u16 = 27016;
const IO_POLL: Duration = Duration::from_millis(25);
const SPECTATE_POLL: Duration = Duration::from_millis(2);
const SHUTDOWN_GRACE: Duration = Duration::from_millis(350);
const FRAME_LIMIT: usize = 1024;
const MAX_LOG_BYTES: u64 = 512 * 1024;

struct HostedRoom {
    state: RoomState,
    host_secret: String,
    listener: TcpListener,
    discovery: UdpSocket,
    spectate: SpectateHub,
}

struct Service {
    room: Mutex<Option<HostedRoom>>,
    next_connection: AtomicU64,
}

pub fn serve(secret: &str, log_location: &Path) -> io::Result<()> {
    if !valid_token(secret) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid host secret",
        ));
    }
    let config = std::env::current_exe()?.with_file_name("pvz-relay-server.json");
    if config.try_exists()? {
        super::chat::configure(&std::fs::read(&config)?, config.parent().unwrap())?;
    }
    let service = Arc::new(Service {
        room: Mutex::new(None),
        next_connection: AtomicU64::new(1),
    });
    let worker = Arc::clone(&service);
    let log = log_location.with_file_name("relay-network.log");
    thread::Builder::new().spawn(move || worker.poll(log))?;

    let mut stdin = io::stdin().lock();
    let mut stdout = io::stdout().lock();
    let mut line = String::new();
    let mut room_number = 0u64;
    let mut pending_config = None;
    let config_path = crate::game_config::config_path()?;
    let mut local_config = GameConfig::empty();
    while read_frame(&mut stdin, &mut line, FRAME_LIMIT)? {
        let parts: Vec<_> = line.split_ascii_whitespace().collect();
        let response = match parts.as_slice() {
            ["GAMECFG", hash, len] => {
                match read_host_config(&mut stdin, hash, len) {
                    Ok(config) => { pending_config = Some(Arc::new(config)); continue; }
                    Err(error) => return Err(error),
                }
            }
            ["QUIT"] => {
                service.room.lock().unwrap().take();
                thread::sleep(SHUTDOWN_GRACE);
                return Ok(());
            }
            ["PORT", "4", id] => service.port(id).map(|port| format!("PORT {port}\n")),
            ["CREATE", "4", settings @ ..] => {
                room_number += 1;
                let config = pending_config.take().unwrap_or_else(|| {
                    match GameConfig::from_file(&config_path) {
                        Ok(config) => local_config = Arc::new(config),
                        Err(error) if error.kind() == io::ErrorKind::NotFound => local_config = GameConfig::empty(),
                        Err(_) => {}
                    }
                    Arc::clone(&local_config)
                });
                service.create(settings, room_id(room_number), secret, config)
            }
            ["PORT" | "CREATE", version, ..] if *version != "4" => Err("VERSION"),
            _ => Err("COMMAND"),
        };
        let reply = response.unwrap_or_else(error_reply);
        stdout.write_all(reply.as_bytes())?;
        stdout.flush()?;
    }
    Ok(())
}

impl Service {
    fn create(&self, settings: &[&str], id: String, secret: &str, config: Arc<GameConfig>) -> Result<String, RoomError> {
        let settings = RoomSettings::parse(settings)?;
        let mut current = self.room.lock().unwrap();
        if let Some(room) = current.as_mut() {
            room.state.tick(Instant::now());
            if room.state.phase != Phase::Closed {
                return Err("HOST_BUSY");
            }
            *current = None;
        }
        let discovery =
            UdpSocket::bind((Ipv4Addr::UNSPECIFIED, DISCOVERY_PORT)).map_err(|_| "HOST_BUSY")?;
        discovery.set_nonblocking(true).map_err(|_| "HOST_BUSY")?;
        let listener = bind_listener(settings.port.expect("local room port"))?;
        let spectate = SpectateHub::new();
        let reply = format!("CREATED {id}\n");
        let state = RoomState::with_game_config(id, settings, Instant::now(), config);
        *current = Some(HostedRoom {
            state,
            host_secret: secret.into(),
            listener,
            discovery,
            spectate,
        });
        Ok(reply)
    }

    fn port(&self, id: &str) -> Result<u16, RoomError> {
        let mut current = self.room.lock().unwrap();
        current
            .as_mut()
            .ok_or("CLOSED")?
            .state
            .control_port(id, Instant::now())
    }

    fn poll(self: Arc<Self>, log_path: PathBuf) {
        let mut log: Option<File> = None;
        loop {
            let mut pending_spectate = false;
            let mut spectate_report = None;
            let accepted = {
                let mut current = self.room.lock().unwrap();
                if let Some(room) = current.as_mut() {
                    let now = Instant::now();
                    room.state.tick(now);
                    if room.state.phase == Phase::Closed {
                        *current = None;
                        Vec::new()
                    } else {
                        room.answer_discovery();
                        (pending_spectate, spectate_report) = room.spectate.poll(&room.state, now);
                        room.accept_connections()
                    }
                } else {
                    Vec::new()
                }
            };
            if let Some(stats) = spectate_report {
                // The game appends parse diagnostics to the same log between host reports.
                if log.is_none() {
                    log = File::options().create(true).append(true).open(&log_path).ok();
                }
                if let Some(file) = log.as_mut() {
                    if file.metadata().is_ok_and(|info| info.len() >= MAX_LOG_BYTES) {
                        let _ = File::create(&log_path);
                    }
                    let timestamp = SystemTime::now()
                        .duration_since(UNIX_EPOCH)
                        .unwrap_or_default()
                        .as_millis();
                    let _ = writeln!(
                        file,
                        "{timestamp} role=host pid={} spectate_room lan_rx_bytes={} lan_tx_bytes={}",
                        std::process::id(),
                        stats.rx,
                        stats.tx
                    );
                }
            }
            for connection in accepted {
                let service = Arc::clone(&self);
                let token = self.next_connection.fetch_add(1, Ordering::Relaxed);
                let _ = thread::Builder::new().spawn(move || service.handle(connection, token));
            }
            thread::sleep(if pending_spectate {
                SPECTATE_POLL
            } else {
                IO_POLL
            });
        }
    }

    fn handle(&self, socket: AcceptedConnection, token: u64) -> io::Result<()> {
        socket.stream.set_nonblocking(false)?;
        socket.stream.set_nodelay(true)?;
        crate::network::enable_tcp_keepalive(&socket.stream);
        socket.stream.set_read_timeout(Some(HEARTBEAT))?;
        socket
            .stream
            .set_write_timeout(Some(Duration::from_secs(2)))?;
        let route = ConnectionRoute {
            room_id: socket.room_id,
            tcp_port: socket.port,
            local: socket.peer.ip().is_loopback(),
            peer_ip: socket.peer.ip(),
        };
        self.serve_connection(route, token, BufReader::new(socket.stream))
    }

    fn wait_coin_receipt(&self, id: &str, token: u64, input: &mut BufReader<TcpStream>, deadline: Instant) -> io::Result<()> {
        // Earlier pipelined commands are no longer authorized. Never hold the room lock over I/O.
        let mut reader = crate::network::deadline_reader(input, deadline);
        let mut line = String::new();
        for _ in 0..128 {
            if Instant::now() >= deadline || !read_frame(&mut reader, &mut line, FRAME_LIMIT)? {
                break;
            }
            let mut current = self.room.lock().unwrap();
            let Some(room) = current.as_mut().filter(|r| r.state.id == id) else { break };
            if Instant::now() >= deadline {
                return Err(io::ErrorKind::TimedOut.into());
            }
            if room.state.acknowledge_evicted_coins(token, &line) {
                break;
            }
        }
        Ok(())
    }

    fn serve_connection(
        &self,
        route: ConnectionRoute,
        token: u64,
        mut connection: BufReader<TcpStream>,
    ) -> io::Result<()> {
        let mut line = String::new();
        if !read_frame(&mut connection, &mut line, FRAME_LIMIT + 21 * super::MAX_EXTENSIONS)? {
            return Ok(());
        }
        let parts: Vec<_> = line.split_ascii_whitespace().collect();
        if let ["COOP_BIND", "1", "1", ticket] = parts.as_slice() {
            let session = self.room.lock().unwrap().as_ref()
                .filter(|room| room.state.id == route.room_id && room.state.settings.port == Some(route.tcp_port))
                .and_then(|room| room.state.coop_hub.bind(ticket, crate::coop::Channel::Control, Instant::now()));
            return match session {
                Some(session) => serve_coop_control(connection, session),
                None => Ok(()),
            };
        }
        let joined = {
            let mut current = self.room.lock().unwrap();
            match current.as_mut().filter(|room| {
                room.state.id == route.room_id && room.state.settings.port == Some(route.tcp_port)
            }) {
                Some(room) => match room.handshake(&route, token, &parts) {
                    Ok(()) => Ok(Ok(room.state.game_config.clone())),
                    Err(_) if !room.state.evicted_coin_credits(token).is_empty() =>
                        Ok(Err(room.state.revocation_reply(token).expect("revoked claim"))),
                    Err(error) => Err(error),
                },
                None => Err("CLOSED"),
            }
        };
        let config = match joined {
            Ok(config) => config,
            Err(error) => return connection.get_mut().write_all(error_reply(error).as_bytes()),
        };
        let result = (|| {
            let config = match config {
                Ok(config) => config,
                Err(reply) => {
                    connection.get_mut().write_all(reply.as_bytes())?;
                    return self.wait_coin_receipt(&route.room_id, token, &mut connection, Instant::now() + HEARTBEAT);
                }
            };
            connection.get_mut().write_all(config.wire().as_bytes())?;
            connection
                .get_mut()
                .write_all(format!("JOINED {}\n", route.room_id).as_bytes())?;
            while read_frame(&mut connection, &mut line, FRAME_LIMIT)? {
                let parts: Vec<_> = line.split_ascii_whitespace().collect();
                let response = {
                    let mut current = self.room.lock().unwrap();
                    match current
                        .as_mut()
                        .filter(|room| room.state.id == route.room_id)
                    {
                        Some(room) => {
                            let now = Instant::now();
                            if parts.first() == Some(&"SPECTATE") {
                                room.spectate
                                    .command(&mut room.state, token, route.peer_ip, &parts, now)
                                    .unwrap_or_else(|error| match error {
                                        "COOP_HOST_KICKED" => room.state.revocation_reply(token)
                                            .unwrap_or_else(|| error_reply(error)),
                                        "KICKED" | "VOTE_KICKED" | "SPECTATE_DISABLED" | "SESSION" => error_reply(error),
                                        _ => "SPECTATE - 0 0\n".into(),
                                    })
                            } else {
                                let response = room.state.command(token, &parts, now);
                                if response.starts_with("COOP_TICKET F ") {
                                    match room.spectate.port() {
                                        Some(port) => format!("{} {port}\n", response.trim_end()),
                                        None => error_reply("COOP_DISABLED"),
                                    }
                                } else {
                                    response
                                }
                            }
                        }
                        None => closed_reply(&parts).unwrap_or("ERR CLOSED\n").to_owned(),
                    }
                };
                connection.get_mut().write_all(response.as_bytes())?;
                if super::is_live_coin_settlement(&response) {
                    return self.wait_coin_receipt(&route.room_id, token, &mut connection, Instant::now() + HEARTBEAT);
                }
                if matches!(
                    response.as_str(),
                    "LEFT\n" | "CLOSED\n" | "ERR CLOSED\n" | "ERR KICKED\n" | "ERR VOTE_KICKED\n" | "ERR COOP_HOST_KICKED\n" | "ERR SESSION\n" | "ERR SPECTATE_DISABLED\n"
                ) || response.ends_with("ERR COOP_HOST_KICKED\n") {
                    break;
                }
            }
            Ok(())
        })();
        if let Some(room) = self
            .room
            .lock()
            .unwrap()
            .as_mut()
            .filter(|room| room.state.id == route.room_id)
        {
            room.state.disconnect(token, Instant::now());
        }
        result
    }
}

fn serve_coop_control(mut stream: BufReader<TcpStream>, session: crate::coop::Session) -> io::Result<()> {
    stream.get_mut().set_read_timeout(Some(Duration::from_millis(12)))?;
    stream.get_mut().set_write_timeout(Some(Duration::from_millis(1500)))?;
    let mut hello = vec![crate::coop::VERSION];
    hello.extend(crate::coop::CAPABILITIES.to_le_bytes());
    hello.extend(session.generation.to_le_bytes());
    stream.get_mut().write_all(&hello)?;
    let mut pending = Vec::new();
    let mut buffer = [0; crate::coop::MAX_CONTROL + 4];
    let mut last_input = Instant::now();
    let mut rate_start = last_input;
    let mut count = 0;
    while session.is_current() && last_input.elapsed() < Duration::from_secs(15) {
        for _ in 0..8 {
            let Some(data) = session.poll_control() else { break };
            stream.get_mut().write_all(&(data.len() as u32).to_le_bytes())?;
            stream.get_mut().write_all(&data)?;
        }
        match stream.read(&mut buffer) {
            Ok(0) => break,
            Ok(size) => {
                pending.extend_from_slice(&buffer[..size]);
                last_input = Instant::now();
            }
            Err(error) if matches!(error.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut) => continue,
            Err(error) => return Err(error),
        }
        let now = Instant::now();
        if now.duration_since(rate_start) >= Duration::from_secs(1) {
            rate_start = now;
            count = 0;
        }
        let mut consumed = 0;
        while let Some(header) = pending.get(consumed..consumed + 4) {
            let length = u32::from_le_bytes(header.try_into().unwrap()) as usize;
            if length > crate::coop::MAX_CONTROL {
                return Ok(());
            }
            let Some(data) = pending.get(consumed + 4..consumed + 4 + length) else { break };
            count += 1;
            if count > 128 || (length != 0 && !session.send_control(data)) {
                return Ok(());
            }
            consumed += 4 + length;
        }
        pending.drain(..consumed);
    }
    Ok(())
}

#[cfg(test)]
#[test]
fn lan_coin_receipt_deadline_bounds_slow_partial_frame() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let mut sender = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
    let (stream, _) = listener.accept().unwrap();
    stream.set_read_timeout(Some(HEARTBEAT)).unwrap();
    let mut input = BufReader::new(stream);
    let service = Service { next_connection: AtomicU64::new(1), room: Mutex::new(None) };
    sender.write_all(b"COOP_COINS_").unwrap();
    let writer = thread::spawn(move || {
        for byte in b"SAVED 4294967298" {
            thread::sleep(Duration::from_millis(70));
            if sender.write_all(&[*byte]).is_err() { break; }
        }
    });
    let start = Instant::now();
    let result = service.wait_coin_receipt("room-id", 1, &mut input, start + Duration::from_millis(280));
    let elapsed = start.elapsed();
    drop(input);
    writer.join().unwrap();
    assert_eq!(result.unwrap_err().kind(), io::ErrorKind::TimedOut);
    assert!((Duration::from_millis(240)..Duration::from_millis(850)).contains(&elapsed), "{elapsed:?}");
}

#[cfg(test)]
#[test]
fn waiting_coin_client_round_trip() {
    for (started, reason) in [(false, "FULL"), (true, "STARTED")] {
        let (mut state, _) = super::tests::waiting_room_rejecting_credit_owner(started);
        // Expiry is hosted-only. Route the resulting room through the real TCP service.
        state.settings.port = Some(27015);
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        listener.set_nonblocking(true).unwrap();
        let service = Service {
            next_connection: AtomicU64::new(10),
            room: Mutex::new(Some(HostedRoom {
                state, host_secret: "secret".into(), listener: listener.try_clone().unwrap(),
                discovery: UdpSocket::bind("127.0.0.1:0").unwrap(), spectate: SpectateHub::new(),
            })),
        };
        let client = thread::spawn(move || {
            // The Windows release test runner links the real game client before this test.
            #[cfg(windows)]
            if std::env::var_os("PVZ_RUN_COIN_CLIENT").is_some() {
                let exe = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("../build/windows/RelaySyncV2Tests.exe");
                let status = std::process::Command::new(exe)
                    .args(["--coin-settlement", &addr.port().to_string(), reason]).status().unwrap();
                assert!(status.success(), "{reason}: {status}");
                return;
            }
            let reply = format!("COOP_COINS_CREDIT 4294967297 25\nCOOP_COINS_CREDIT 4294967298 40\nERR {reason}\n");
            for saved in [false, true] {
                let mut socket = TcpStream::connect(addr).unwrap();
                socket.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
                writeln!(socket, "RESUME {} room-id k2", super::ROOM_HANDSHAKE_VERSION).unwrap();
                let mut bytes = vec![0; reply.len()];
                socket.read_exact(&mut bytes).unwrap();
                assert_eq!(bytes, reply.as_bytes());
                if saved {
                    writeln!(socket, "COOP_COINS_SAVED 4294967298").unwrap();
                }
            }
            // No outstanding balance: preserve the ordinary one-line refusal.
            let mut socket = TcpStream::connect(addr).unwrap();
            socket.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
            writeln!(socket, "JOIN {} room-id k2 i2 0 5032 - 0", super::ROOM_HANDSHAKE_VERSION).unwrap();
            let mut plain = String::new();
            socket.read_to_string(&mut plain).unwrap();
            assert_eq!(plain, format!("ERR {reason}\n"));
        });
        for token in [10, 11, 12] {
            let deadline = Instant::now() + Duration::from_secs(15);
            let (stream, peer) = loop {
                match listener.accept() {
                    Ok(pair) => break pair,
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock && Instant::now() < deadline =>
                        thread::sleep(Duration::from_millis(2)),
                    Err(e) => panic!("{reason} attempt {token}: {e}"),
                }
            };
            service.handle(AcceptedConnection {
                room_id: "room-id".into(), port: 27015, peer, stream,
            }, token).unwrap();
            let guard = service.room.lock().unwrap();
            let state = &guard.as_ref().unwrap().state;
            assert!(state.coin_claims.is_empty());
            if token == 10 {
                assert_eq!(state.evicted_coin_credits["k2"].credits, [(4294967297, 25), (4294967298, 40)]);
            } else {
                assert!(state.evicted_coin_credits.is_empty());
            }
        }
        client.join().unwrap();
    }
}

#[cfg(test)]
#[test]
fn lan_coin_settlement_first_command_and_offline_resume() {
    use super::tests::{command, join, room, start};
    use std::io::BufRead;
    const TERMINAL: &str = "COOP_COINS_CREDIT 4294967297 25\nCOOP_COINS_CREDIT 4294967298 40\nERR COOP_HOST_KICKED\n";
    for first in ["SYNC 0", "PING", "SPECTATE 4 1 1 1", ""] {
        let (mut state, now) = room(&["3", "0", "27015", "0", "4e", "-", "0"]);
        state.coop_enabled = true;
        join(&mut state, 2, "k2", "i2", "-", now).unwrap();
        join(&mut state, 3, "k3", "i3", "-", now).unwrap();
        for id in [2, 3] {
            assert_eq!(command(&mut state, id, "COOP_CAP 1 2", now), "COOP_CAPABLE 1 2\n");
        }
        assert_eq!(command(&mut state, 2, "COOP_INVITE 3 3", now), "OK\n");
        assert_eq!(command(&mut state, 3, "COOP_REPLY 1 2", now), "OK\n");
        start(&mut state, now, &[2]);
        state.disconnect(3, now);
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let service = Arc::new(Service {
            next_connection: AtomicU64::new(10),
            room: Mutex::new(Some(HostedRoom {
                state, host_secret: "secret".into(), listener,
                discovery: UdpSocket::bind("127.0.0.1:0").unwrap(), spectate: SpectateHub::new(),
            })),
        });
        let connect = |token| {
            let mut socket = TcpStream::connect(addr).unwrap();
            socket.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
            let (stream, peer) = service.room.lock().unwrap().as_ref().unwrap().listener.accept().unwrap();
            let worker = service.clone();
            let task = thread::spawn(move || worker.handle(AcceptedConnection {
                room_id: "room-id".into(), port: 27015, peer, stream,
            }, token));
            writeln!(socket, "RESUME {} room-id k3", super::ROOM_HANDSHAKE_VERSION).unwrap();
            (BufReader::new(socket), task)
        };
        let mut live = (!first.is_empty()).then(|| connect(10));
        if let Some((input, _)) = live.as_mut() {
            let mut line = String::new();
            loop {
                line.clear();
                assert!(input.read_line(&mut line).unwrap() > 0);
                if line == "JOINED room-id\n" { break }
            }
        }
        {
            let mut guard = service.room.lock().unwrap();
            let state = &mut guard.as_mut().unwrap().state;
            for (batch, amount) in [(4294967297u64, 25), (4294967298, 40)] {
                let line = format!("COOP_COINS 3 {batch} {amount} SHARED");
                for _ in 0..2 {
                    assert_eq!(command(state, 2, &line, now), format!("COOP_COINS_ACCEPTED {batch}\n"));
                }
            }
            state.disconnect(2, now);
            for sec in [5, 10, 15, 20, 25, 30] {
                let t = now + Duration::from_secs(sec);
                command(state, 1, "PING", t);
                if live.is_some() { command(state, 10, "PING", t); }
            }
            let vote = now + Duration::from_secs(30);
            assert_eq!(command(state, 1, "KICK_VOTE_CAST 1 yes", vote), "OK\n");
            if live.is_none() { state.return_to_waiting(false, vote); }
        }
        let (mut input, task) = live.unwrap_or_else(|| connect(11));
        if !first.is_empty() { writeln!(input.get_mut(), "{first}").unwrap(); }
        let mut bytes = vec![0; TERMINAL.len()];
        input.read_exact(&mut bytes).unwrap();
        assert_eq!(bytes, TERMINAL.as_bytes(), "{first}");
        drop(input); // connection lost before SAVED
        task.join().unwrap().unwrap();
        let (mut input, task) = connect(12);
        input.read_exact(&mut bytes).unwrap();
        assert_eq!(bytes, TERMINAL.as_bytes());
        writeln!(input.get_mut(), "COOP_COINS_SAVED 4294967298").unwrap();
        task.join().unwrap().unwrap();
        let guard = service.room.lock().unwrap();
        let state = &guard.as_ref().unwrap().state;
        assert!(state.evicted_coin_credits.is_empty());
        assert!(state.coin_claims.is_empty());
        assert!(state.partner_connection_seat(12).is_none());
    }
}

struct ConnectionRoute {
    room_id: String,
    tcp_port: u16,
    local: bool,
    peer_ip: std::net::IpAddr,
}

struct AcceptedConnection {
    room_id: String,
    port: u16,
    stream: TcpStream,
    peer: SocketAddr,
}

impl HostedRoom {
    fn handshake(
        &mut self,
        route: &ConnectionRoute,
        connection: u64,
        parts: &[&str],
    ) -> Result<(), RoomError> {
        self.state.handshake_v4(
            connection,
            route.local,
            &self.host_secret,
            parts,
            Instant::now(),
        )
    }

    fn answer_discovery(&self) {
        let mut datagram = [0; FRAME_LIMIT];
        let mut response = None;
        for _ in 0..16 {
            let Ok((bytes, reply_to)) = self.discovery.recv_from(&mut datagram) else {
                break;
            };
            if std::str::from_utf8(&datagram[..bytes])
                .is_ok_and(|request| request.trim_ascii() == "PVZ_RELAY_DISCOVER 4")
            {
                if response.is_none() {
                    response = self.state.discovery();
                }
                if let Some(response) = response.as_ref() {
                    let _ = self.discovery.send_to(response.as_bytes(), reply_to);
                }
            }
        }
    }

    fn accept_connections(&self) -> Vec<AcceptedConnection> {
        let mut accepted = Vec::new();
        for _ in 0..16 {
            let Ok((stream, peer)) = self.listener.accept() else {
                break;
            };
            accepted.push(AcceptedConnection {
                room_id: self.state.id.clone(),
                port: self.state.settings.port.expect("local room port"),
                stream,
                peer,
            });
        }
        accepted
    }
}

fn bind_listener(port: u16) -> Result<TcpListener, RoomError> {
    let listener = TcpListener::bind((Ipv4Addr::UNSPECIFIED, port)).map_err(|_| "PORT")?;
    listener.set_nonblocking(true).map_err(|_| "PORT")?;
    Ok(listener)
}

fn room_id(number: u64) -> String {
    let time = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    format!("{:x}-{:x}-{number:x}", time.as_nanos(), std::process::id())
}


fn read_host_config(reader: &mut impl io::BufRead, hash: &str, len: &str) -> io::Result<GameConfig> {
    let invalid = || io::Error::new(io::ErrorKind::InvalidData, "invalid LAN game config");
    let len = len.parse::<usize>().ok().filter(|len| (2..=MAX_BYTES).contains(len)).ok_or_else(invalid)?;
    let mut json = Vec::with_capacity(len);
    let mut line = String::new();
    while json.len() < len && read_frame(reader, &mut line, FRAME_LIMIT)? {
        let data = line.strip_prefix("GAMECFG_DATA ").ok_or_else(invalid)?;
        if data.is_empty() || data.len() % 2 != 0 || json.len() + data.len() / 2 > len {
            return Err(invalid());
        }
        for pair in data.as_bytes().chunks_exact(2) {
            let high = super::hex_nibble(pair[0]).map_err(|_| invalid())?;
            let low = super::hex_nibble(pair[1]).map_err(|_| invalid())?;
            json.push((high << 4) | low);
        }
    }
    let config = GameConfig::parse(&json)?;
    if json.len() != len || config.hash() != hash || config.bytes() != json {
        return Err(invalid());
    }
    Ok(config)
}
