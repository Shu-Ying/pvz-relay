#[cfg(feature = "p2p")]
use std::collections::BTreeMap;
#[cfg(feature = "p2p")]
use std::fmt::Write as _;
use std::io::{self, BufReader, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream, UdpSocket};
use std::sync::atomic::{AtomicU64, Ordering};
#[cfg(feature = "p2p")]
use std::sync::mpsc::{Receiver, sync_channel};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

#[cfg(feature = "p2p")]
use pvz_relay::p2p::{Diagnostics, HostControl, HostEvent, HostRoom, PeerStream, start_host};

#[path = "room_service_spectate.rs"]
mod spectate;
use spectate::{SpectateHub, SpectateRoute};

use crate::network::read_frame;

#[cfg(feature = "p2p")]
use super::WAITING_RESERVATION;
use super::{
    HEARTBEAT, Phase, RoomError, RoomSettings, RoomState, closed_reply, error_reply, valid_token,
};

const DISCOVERY_PORT: u16 = 27016;
const IO_POLL: Duration = Duration::from_millis(25);
const SPECTATE_POLL: Duration = Duration::from_millis(2);
const SHUTDOWN_GRACE: Duration = Duration::from_millis(350);
const FRAME_LIMIT: usize = 1024;
#[cfg(feature = "p2p")]
const PUBLIC_HOST_JOIN_TIMEOUT: Duration = Duration::from_secs(45);

struct HostedRoom {
    state: RoomState,
    listener: TcpListener,
    discovery: Option<UdpSocket>,
    spectate: SpectateHub,
    #[cfg(feature = "p2p")]
    public: Option<PublicRoom>,
}

#[cfg(feature = "p2p")]
struct PublicRoom {
    control: HostControl,
    events: Receiver<HostEvent>,
    status: &'static str,
    host_name: String,
    peer_keys: BTreeMap<String, String>,
}

struct Service {
    room: Mutex<Option<HostedRoom>>,
    next_connection: AtomicU64,
    #[cfg(feature = "p2p")]
    diagnostics: Diagnostics,
}

pub fn serve(secret: &str, config: &str) -> io::Result<()> {
    if !valid_token(secret) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid host secret",
        ));
    }
    let service = Arc::new(Service {
        room: Mutex::new(None),
        next_connection: AtomicU64::new(1),
        #[cfg(feature = "p2p")]
        diagnostics: Diagnostics::new(config, "host"),
    });
    let worker = Arc::clone(&service);
    thread::Builder::new().spawn(move || worker.poll())?;

    let mut stdin = io::stdin().lock();
    let mut stdout = io::stdout().lock();
    let mut line = String::new();
    let mut room_number = 0u64;
    while read_frame(&mut stdin, &mut line, FRAME_LIMIT)? {
        let parts: Vec<_> = line.split_ascii_whitespace().collect();
        let response = match parts.as_slice() {
            ["QUIT"] => {
                service.room.lock().unwrap().take();
                thread::sleep(SHUTDOWN_GRACE);
                return Ok(());
            }
            ["PORT", "4", id] => service.port(id).map(|port| format!("PORT {port}\n")),
            ["CREATE", "4", settings @ ..] => {
                room_number += 1;
                service.create(settings, room_id(room_number), secret, config, None)
            }
            ["CREATEWAN", "4", host, settings @ ..] => {
                room_number += 1;
                service.create(settings, room_id(room_number), secret, config, Some(host))
            }
            ["WANSTATUS", "4", id] => service
                .public_status(id)
                .map(|status| format!("{status}\n")),
            ["PORT" | "CREATE" | "CREATEWAN" | "WANSTATUS", version, ..] if *version != "4" => {
                Err("VERSION")
            }
            _ => Err("COMMAND"),
        };
        let reply = response.unwrap_or_else(error_reply);
        stdout.write_all(reply.as_bytes())?;
        stdout.flush()?;
    }
    Ok(())
}

impl Service {
    fn create(
        &self,
        settings: &[&str],
        id: String,
        secret: &str,
        _config: &str,
        public: Option<&str>,
    ) -> Result<String, RoomError> {
        let settings = RoomSettings::parse(settings)?;
        #[cfg(not(feature = "p2p"))]
        if public.is_some() {
            return Err("SIGNAL");
        }
        let mut current = self.room.lock().unwrap();
        if let Some(room) = current.as_mut() {
            room.state.tick(Instant::now());
            if room.state.phase != Phase::Closed {
                return Err("HOST_BUSY");
            }
            *current = None;
        }
        let discovery = if public.is_none() {
            let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, DISCOVERY_PORT))
                .map_err(|_| "HOST_BUSY")?;
            socket.set_nonblocking(true).map_err(|_| "HOST_BUSY")?;
            Some(socket)
        } else {
            None
        };
        let listener = bind_listener(settings.port, discovery.is_none())?;
        let spectate = SpectateHub::new(discovery.is_none());
        #[cfg(feature = "p2p")]
        let owner_key = public.map(|_| format!("{:032x}", rand::random::<u128>()));
        #[cfg(feature = "p2p")]
        let id = owner_key.as_deref().map(public_room_id).unwrap_or(id);
        let reply = format!("CREATED {id}\n");
        let now = Instant::now();
        let state = RoomState::new(id, secret.into(), settings, now);
        #[cfg(feature = "p2p")]
        let state = if public.is_some() {
            RoomState {
                // Registration can wait for WebSocket, hello and register before the host joins.
                host_deadline: now + PUBLIC_HOST_JOIN_TIMEOUT,
                ..state
            }
        } else {
            state
        };
        #[cfg(feature = "p2p")]
        let public = if let Some((host, owner_key)) = public.zip(owner_key) {
            super::validate_hex(host, super::MAX_NAME_BYTES, true)?;
            let host_name = decode_hex_text(host).ok_or("INVALID")?;
            let (events_tx, events) = sync_channel(16);
            let control = start_host(
                _config,
                public_info(&state, &host_name, Vec::new()),
                owner_key,
                events_tx,
            )
            .map_err(|_| "SIGNAL")?;
            Some(PublicRoom {
                control,
                events,
                status: "PENDING",
                host_name,
                peer_keys: BTreeMap::new(),
            })
        } else {
            None
        };
        *current = Some(HostedRoom {
            state,
            listener,
            discovery,
            spectate,
            #[cfg(feature = "p2p")]
            public,
        });
        Ok(reply)
    }

    fn public_status(&self, id: &str) -> Result<&'static str, RoomError> {
        #[cfg(feature = "p2p")]
        {
            let current = self.room.lock().unwrap();
            let room = current
                .as_ref()
                .filter(|room| room.state.id == id)
                .ok_or("CLOSED")?;
            return room
                .public
                .as_ref()
                .map(|public| public.status)
                .ok_or("SIGNAL");
        }
        #[cfg(not(feature = "p2p"))]
        {
            let _ = id;
            Err("SIGNAL")
        }
    }

    fn port(&self, id: &str) -> Result<u16, RoomError> {
        let mut current = self.room.lock().unwrap();
        current
            .as_mut()
            .ok_or("CLOSED")?
            .state
            .control_port(id, Instant::now())
    }

    fn poll(self: Arc<Self>) {
        loop {
            #[cfg(feature = "p2p")]
            let mut peers = Vec::new();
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
                        #[cfg(feature = "p2p")]
                        if let Some(public) = &mut room.public {
                            public.peer_keys.retain(|_, key| {
                                room.state
                                    .members
                                    .iter()
                                    .flatten()
                                    .any(|member| &member.key == key)
                            });
                            let resume_keys = public.peer_keys.keys().cloned().collect();
                            public.control.update(public_info(
                                &room.state,
                                &public.host_name,
                                resume_keys,
                            ));
                            for event in public.events.try_iter() {
                                match event {
                                    HostEvent::Registered => {
                                        public.status = "REGISTERED";
                                        room.state.host_deadline = room
                                            .state
                                            .host_deadline
                                            .max(Instant::now() + WAITING_RESERVATION);
                                    }
                                    HostEvent::Unavailable => public.status = "UNAVAILABLE",
                                    HostEvent::Connection { stream, peer_key } => {
                                        peers.push((room.state.id.clone(), stream, peer_key))
                                    }
                                }
                            }
                        }
                        room.answer_discovery();
                        (pending_spectate, spectate_report) = room.spectate.poll(&room.state, now);
                        room.accept_connections()
                    }
                } else {
                    Vec::new()
                }
            };
            if let Some(stats) = spectate_report {
                let event = format!(
                    "spectate_room direct_rx_bytes={} turn_rx_bytes={} direct_tx_bytes={} turn_tx_bytes={}",
                    stats.direct_rx, stats.turn_rx, stats.direct_tx, stats.turn_tx
                );
                #[cfg(feature = "p2p")]
                self.diagnostics.write(format_args!("{event}"));
                #[cfg(not(feature = "p2p"))]
                eprintln!("{event}");
            }
            for connection in accepted {
                let service = Arc::clone(&self);
                let token = self.next_connection.fetch_add(1, Ordering::Relaxed);
                let _ = thread::Builder::new().spawn(move || service.handle(connection, token));
            }
            #[cfg(feature = "p2p")]
            for (room_id, stream, peer_key) in peers {
                let service = Arc::clone(&self);
                let token = self.next_connection.fetch_add(1, Ordering::Relaxed);
                let route = ConnectionRoute {
                    room_id,
                    tcp_port: None,
                    local: false,
                    peer_key: Some(peer_key),
                    spectate: SpectateRoute::Peer(stream.spectate()),
                };
                let _ = thread::Builder::new().spawn(move || {
                    service.serve_connection(
                        route,
                        token,
                        PeerRoomConnection(BufReader::new(stream)),
                    )
                });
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
            tcp_port: Some(socket.port),
            local: socket.peer.ip().is_loopback(),
            spectate: SpectateRoute::Lan(socket.peer.ip()),
            #[cfg(feature = "p2p")]
            peer_key: None,
        };
        self.serve_connection(
            route,
            token,
            TcpRoomConnection(BufReader::new(socket.stream)),
        )
    }

    fn serve_connection(
        &self,
        route: ConnectionRoute,
        token: u64,
        mut connection: impl RoomConnection,
    ) -> io::Result<()> {
        let mut line = String::new();
        if !connection.read_line(&mut line)? {
            return Ok(());
        }
        let parts: Vec<_> = line.split_ascii_whitespace().collect();
        let joined = {
            let mut current = self.room.lock().unwrap();
            match current.as_mut().filter(|room| {
                room.state.id == route.room_id
                    && route
                        .tcp_port
                        .is_none_or(|port| room.state.settings.port == port)
            }) {
                Some(room) => room.handshake(&route, token, &parts),
                None => Err("CLOSED"),
            }
        };
        if let Err(error) = joined {
            return connection.send_reply(&error_reply(error));
        }
        let result = (|| {
            connection.send_reply(&format!("JOINED {}\n", route.room_id))?;
            while connection.read_line(&mut line)? {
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
                                    .command(&mut room.state, token, &route.spectate, &parts, now)
                                    .unwrap_or_else(|error| match error {
                                        "KICKED" | "SESSION" => error_reply(error),
                                        _ => "SPECTATE - 0 0\n".into(),
                                    })
                            } else {
                                room.state.command(token, &parts, now)
                            }
                        }
                        None => closed_reply(&parts).unwrap_or("ERR CLOSED\n").to_owned(),
                    }
                };
                connection.send_reply(&response)?;
                if matches!(
                    response.as_str(),
                    "LEFT\n" | "CLOSED\n" | "ERR CLOSED\n" | "ERR KICKED\n" | "ERR SESSION\n"
                ) {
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

trait RoomConnection {
    fn read_line(&mut self, line: &mut String) -> io::Result<bool>;
    fn send_reply(&mut self, reply: &str) -> io::Result<()>;
}

struct TcpRoomConnection(BufReader<TcpStream>);

impl RoomConnection for TcpRoomConnection {
    fn read_line(&mut self, line: &mut String) -> io::Result<bool> {
        read_frame(&mut self.0, line, FRAME_LIMIT)
    }

    fn send_reply(&mut self, reply: &str) -> io::Result<()> {
        self.0.get_mut().write_all(reply.as_bytes())
    }
}

#[cfg(feature = "p2p")]
struct PeerRoomConnection(BufReader<PeerStream>);

#[cfg(feature = "p2p")]
impl RoomConnection for PeerRoomConnection {
    fn read_line(&mut self, line: &mut String) -> io::Result<bool> {
        read_frame(&mut self.0, line, FRAME_LIMIT)
    }

    fn send_reply(&mut self, reply: &str) -> io::Result<()> {
        self.0.get_mut().write_all(reply.as_bytes())
    }
}

struct ConnectionRoute {
    room_id: String,
    tcp_port: Option<u16>,
    local: bool,
    spectate: SpectateRoute,
    #[cfg(feature = "p2p")]
    peer_key: Option<String>,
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
        #[cfg(feature = "p2p")]
        if let (Some(public), Some(peer_key)) = (&mut self.public, &route.peer_key) {
            let [mode @ ("JOIN" | "RESUME"), _, _, key, ..] = parts else {
                return Err("COMMAND");
            };
            let bound = public.peer_keys.get(peer_key).map(String::as_str);
            if (*mode == "RESUME" || bound.is_some()) && bound != Some(*key) {
                return Err("SESSION");
            }
            self.state
                .handshake(connection, false, parts, Instant::now())?;
            public.peer_keys.insert(peer_key.clone(), (*key).into());
            return Ok(());
        }
        self.state
            .handshake(connection, route.local, parts, Instant::now())
    }

    fn answer_discovery(&self) {
        let Some(discovery) = &self.discovery else {
            return;
        };
        let mut datagram = [0; FRAME_LIMIT];
        let mut response = None;
        for _ in 0..16 {
            let Ok((bytes, reply_to)) = discovery.recv_from(&mut datagram) else {
                break;
            };
            if std::str::from_utf8(&datagram[..bytes])
                .is_ok_and(|request| request.trim_ascii() == "PVZ_RELAY_DISCOVER 4")
            {
                if response.is_none() {
                    response = self.state.discovery();
                }
                if let Some(response) = response.as_ref() {
                    let _ = discovery.send_to(response.as_bytes(), reply_to);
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
                port: self.state.settings.port,
                stream,
                peer,
            });
        }
        accepted
    }
}

fn bind_listener(port: u16, local_only: bool) -> Result<TcpListener, RoomError> {
    let address = if local_only {
        Ipv4Addr::LOCALHOST
    } else {
        Ipv4Addr::UNSPECIFIED
    };
    let listener = TcpListener::bind((address, port)).map_err(|_| "PORT")?;
    listener.set_nonblocking(true).map_err(|_| "PORT")?;
    Ok(listener)
}

#[cfg(feature = "p2p")]
fn public_info(room: &RoomState, host_name: &str, resume_keys: Vec<String>) -> HostRoom {
    let occupied = room.members.iter().flatten().count();
    let host_online = room
        .host_seat()
        .is_some_and(|seat| room.member(seat).online());
    HostRoom {
        room_id: room.id.clone(),
        name: decode_hex_text(&room.settings.name).unwrap_or_default(),
        host: host_name.into(),
        occupied: occupied as u8,
        capacity: room.settings.capacity as u8,
        has_password: room.settings.locked() != 0,
        joinable: host_online && room.phase == Phase::Waiting && occupied < room.settings.capacity,
        resume_keys,
    }
}

#[cfg(feature = "p2p")]
fn decode_hex_text(text: &str) -> Option<String> {
    if text == "-" {
        return Some(String::new());
    }
    let pairs = text.as_bytes().chunks_exact(2);
    if !pairs.remainder().is_empty() {
        return None;
    }
    let bytes = pairs
        .map(|pair| {
            Some((super::hex_nibble(pair[0]).ok()? << 4) | super::hex_nibble(pair[1]).ok()?)
        })
        .collect::<Option<Vec<_>>>()?;
    String::from_utf8(bytes).ok()
}

fn room_id(number: u64) -> String {
    let time = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    format!("{:x}-{:x}-{number:x}", time.as_nanos(), std::process::id())
}

#[cfg(feature = "p2p")]
fn public_room_id(owner_key: &str) -> String {
    let hash = ring::digest::digest(&ring::digest::SHA256, owner_key.as_bytes());
    let mut id = String::with_capacity(32);
    for byte in &hash.as_ref()[..16] {
        let _ = write!(id, "{byte:02x}");
    }
    id
}
