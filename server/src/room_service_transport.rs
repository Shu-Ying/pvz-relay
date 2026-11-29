use std::io::{self, BufReader, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream, UdpSocket};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::network::read_frame;

use super::{
    HEARTBEAT, Phase, RoomError, RoomSettings, RoomState, closed_reply, error_reply, valid_token,
};

const DISCOVERY_PORT: u16 = 27016;
const IO_POLL: Duration = Duration::from_millis(25);
const SHUTDOWN_GRACE: Duration = Duration::from_millis(350);
const FRAME_LIMIT: usize = 1024;

struct HostedRoom {
    state: RoomState,
    listener: TcpListener,
    discovery: UdpSocket,
}

struct Service {
    room: Mutex<Option<HostedRoom>>,
    next_connection: AtomicU64,
}

pub fn serve(secret: &str) -> io::Result<()> {
    if !valid_token(secret) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid host secret",
        ));
    }
    let service = Arc::new(Service {
        room: Mutex::new(None),
        next_connection: AtomicU64::new(1),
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
                service.create(settings, room_id(room_number), secret)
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
    fn create(&self, settings: &[&str], id: String, secret: &str) -> Result<String, RoomError> {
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
        let listener = bind_listener(settings.port)?;
        let reply = format!("CREATED {id}\n");
        *current = Some(HostedRoom {
            state: RoomState::new(id, secret.into(), settings, Instant::now()),
            listener,
            discovery,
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

    fn poll(self: Arc<Self>) {
        loop {
            let accepted = {
                let mut current = self.room.lock().unwrap();
                if let Some(room) = current.as_mut() {
                    room.state.tick(Instant::now());
                    if room.state.phase == Phase::Closed {
                        *current = None;
                        Vec::new()
                    } else {
                        room.answer_discovery();
                        room.accept_connections()
                    }
                } else {
                    Vec::new()
                }
            };
            for connection in accepted {
                let service = Arc::clone(&self);
                let token = self.next_connection.fetch_add(1, Ordering::Relaxed);
                let _ = thread::Builder::new().spawn(move || service.handle(connection, token));
            }
            thread::sleep(IO_POLL);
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
                Some(room) => room
                    .state
                    .handshake(token, route.local, &parts, Instant::now()),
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
                        Some(room) => room.state.command(token, &parts, Instant::now(), |port| {
                            room.listener = bind_listener(port)?;
                            Ok(())
                        }),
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

struct ConnectionRoute {
    room_id: String,
    tcp_port: Option<u16>,
    local: bool,
}

struct AcceptedConnection {
    room_id: String,
    port: u16,
    stream: TcpStream,
    peer: SocketAddr,
}

impl HostedRoom {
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
                port: self.state.settings.port,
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
