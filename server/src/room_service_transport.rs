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
                Some(room) => room.handshake(&route, token, &parts).map(|()| room.state.game_config.clone()),
                None => Err("CLOSED"),
            }
        };
        let config = match joined {
            Ok(config) => config,
            Err(error) => return connection.get_mut().write_all(error_reply(error).as_bytes()),
        };
        let result = (|| {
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
                                        "KICKED" | "VOTE_KICKED" | "COOP_HOST_KICKED" | "SPECTATE_DISABLED" | "SESSION" => error_reply(error),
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
