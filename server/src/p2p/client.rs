use std::{
    ffi::{CStr, c_char},
    fmt::Write,
    ptr, slice,
    sync::{Arc, Mutex, Once},
    thread,
    time::Duration,
};

use tokio::{
    runtime::Handle,
    sync::{Notify, OwnedSemaphorePermit, Semaphore, mpsc, oneshot},
    time::{Instant, sleep_until, timeout},
};

use crate::relay_diagnostics::diagnostic_tag;
use crate::spectate_wire::MAX_DATAGRAM;

use super::{
    config::{Config, Path},
    diagnostics::Diagnostics,
    rtc::{PathPeer, start_paths},
    signal::{ATTEMPT_TIMEOUT, Event, Request, Routed, Signal, SignalError},
    stream::{BUFFER_CAPACITY, PeerStream, Pipe},
    worker_runtime,
};

const MAX_PEERS: usize = 8;
const LIST_TIMEOUT: Duration = Duration::from_secs(8);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(12);
const DIRECT_PREFERENCE: Duration = Duration::from_secs(2);
const ERROR_VERSION: u8 = 1;
const ERROR_UNAVAILABLE: u8 = 2;
const ERROR_STARTED: u8 = 3;
const ERROR_BUSY: u8 = 4;
const ERROR_TRANSPORT: u8 = 5;
const ERROR_TURN_CONFIG: u8 = 6;
const ERROR_FULL: u8 = 7;

enum RoomList {
    Idle,
    Loading,
    Ready(Result<Vec<u8>, SignalError>),
}

pub struct Client {
    config: Arc<Config>,
    runtime: Handle,
    rooms: Arc<Mutex<RoomList>>,
    last_list_status: Arc<Mutex<Option<String>>>,
    peer_key: String,
    peer_limit: Arc<Semaphore>,
    _stop: oneshot::Sender<()>,
}

enum PeerPhase {
    Connecting(Vec<u8>),
    Active(Path, PeerStream),
    Failed(u8),
}

pub struct Peer {
    state: Arc<Mutex<PeerPhase>>,
    _stop: oneshot::Sender<()>,
    _permit: OwnedSemaphorePermit,
}

impl Drop for Peer {
    fn drop(&mut self) {
        let mut state = self.state.lock().unwrap();
        *state = PeerPhase::Failed(ERROR_TRANSPORT);
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pvz_p2p_open(config_path: *const c_char) -> *mut Client {
    static OPEN_FAILURE: Once = Once::new();
    // The caller owns the NUL-terminated path for the duration of this call.
    let Some(path) = (unsafe { c_string(config_path) }) else {
        return ptr::null_mut();
    };
    let log = Diagnostics::new(path, std::env::consts::OS);
    let Ok(config) = Config::load(path, log.clone()).inspect_err(|error| {
        OPEN_FAILURE.call_once(|| log.write(format_args!("config_failed kind={:?}", error.kind())));
    }) else {
        return ptr::null_mut();
    };
    let Ok(runtime) = worker_runtime().inspect_err(|error| {
        OPEN_FAILURE
            .call_once(|| log.write(format_args!("runtime_failed kind={:?}", error.kind())));
    }) else {
        return ptr::null_mut();
    };
    let handle = runtime.handle().clone();
    let (stop, stopped) = oneshot::channel::<()>();
    if thread::Builder::new()
        .name("pvz-p2p-client".to_owned())
        .spawn(move || {
            let _ = runtime.block_on(stopped);
            runtime.shutdown_background();
        })
        .is_err()
    {
        OPEN_FAILURE.call_once(|| log.write(format_args!("runtime_thread_failed")));
        return ptr::null_mut();
    }
    log.write(format_args!(
        "client_start build={:016x} paths={:?}",
        diagnostic_tag(&config.app_version),
        config.paths()
    ));
    Box::into_raw(Box::new(Client {
        config: Arc::new(config),
        runtime: handle,
        rooms: Arc::new(Mutex::new(RoomList::Idle)),
        last_list_status: Arc::new(Mutex::new(None)),
        peer_key: random_key(),
        peer_limit: Arc::new(Semaphore::new(MAX_PEERS)),
        _stop: stop,
    }))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pvz_p2p_close(client: *mut Client) {
    if !client.is_null() {
        // The caller relinquishes its unique Client handle exactly once.
        drop(unsafe { Box::from_raw(client) });
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pvz_p2p_list(client: *mut Client) -> bool {
    let Some(client) = (unsafe { client.as_ref() }) else {
        return false;
    };
    let mut rooms = client.rooms.lock().unwrap();
    if !matches!(*rooms, RoomList::Idle) {
        return false;
    }
    *rooms = RoomList::Loading;
    drop(rooms);
    let rooms = client.rooms.clone();
    let last_list_status = client.last_list_status.clone();
    let config = client.config.clone();
    client.runtime.spawn(async move {
        let result = timeout(LIST_TIMEOUT, load_rooms(&config))
            .await
            .unwrap_or_else(|_| Err(SignalError::Stage("room_list_timeout".to_owned())));
        let status = match &result {
            Ok(rows) => format!(
                "rooms_ok count={}",
                if rows.as_slice() == b"\n" {
                    0
                } else {
                    rows.iter().filter(|byte| **byte == b'\n').count()
                }
            ),
            Err(error) => format!("rooms_failed reason={}", error.diagnostic()),
        };
        {
            let mut last = last_list_status.lock().unwrap();
            if last.as_ref() != Some(&status) {
                config.log.write(format_args!("{status}"));
                *last = Some(status);
            }
        }
        *rooms.lock().unwrap() = RoomList::Ready(result);
    });
    true
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pvz_p2p_poll_rooms(
    client: *mut Client,
    buffer: *mut u8,
    len: usize,
) -> isize {
    let Some(client) = (unsafe { client.as_ref() }) else {
        return -1;
    };
    let mut state = client.rooms.lock().unwrap();
    if !matches!(*state, RoomList::Ready(_)) {
        return 0;
    }
    match std::mem::replace(&mut *state, RoomList::Idle) {
        RoomList::Ready(Ok(rooms)) if !buffer.is_null() && rooms.len() <= len => {
            // The caller provides unique storage for at least len bytes.
            unsafe { ptr::copy_nonoverlapping(rooms.as_ptr(), buffer, rooms.len()) };
            rooms.len() as isize
        }
        _ => -1,
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pvz_p2p_connect(
    client: *mut Client,
    room_id: *const c_char,
    resume: bool,
) -> *mut Peer {
    let (Some(client), Some(room_id)) = (unsafe { client.as_ref() }, unsafe { c_string(room_id) })
    else {
        return ptr::null_mut();
    };
    if !valid_room_id(room_id) {
        return ptr::null_mut();
    }
    let Ok(permit) = client.peer_limit.clone().try_acquire_owned() else {
        return ptr::null_mut();
    };
    let state = Arc::new(Mutex::new(PeerPhase::Connecting(Vec::new())));
    let (stop, stopped) = oneshot::channel::<()>();
    let config = client.config.clone();
    let peer_key = client.peer_key.clone();
    let room_id = room_id.to_owned();
    let attempt_id = random_key();
    let attempt = diagnostic_tag(&attempt_id);
    let lifetime = ConnectGuard(state.clone());
    client.runtime.spawn(async move {
        let task_state = &lifetime.0;
        let started = Instant::now();
        config.log.write(format_args!("join_start attempt={attempt:016x} resume={resume}"));
        tokio::select! {
            _ = stopped => {
                config.log.write(format_args!("join_stopped attempt={attempt:016x} elapsed_ms={}", started.elapsed().as_millis()));
            }
            result = timeout(CONNECT_TIMEOUT, connect(&config, &room_id, &attempt_id, &peer_key, resume, task_state)) => {
                if result.is_err() {
                    config.log.write(format_args!("join_total_timeout attempt={attempt:016x}"));
                }
                if let Err(code) = result.unwrap_or(Err(ERROR_TRANSPORT)) {
                    config.log.write(format_args!("join_failed attempt={attempt:016x} code={code} elapsed_ms={}", started.elapsed().as_millis()));
                    let mut phase = task_state.lock().unwrap();
                    if matches!(*phase, PeerPhase::Connecting(_)) {
                        *phase = PeerPhase::Failed(code);
                    }
                }
            }
        }
        drop(lifetime);
    });
    Box::into_raw(Box::new(Peer {
        state,
        _stop: stop,
        _permit: permit,
    }))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pvz_p2p_peer_free(peer: *mut Peer) {
    if !peer.is_null() {
        // The caller relinquishes its unique Peer handle exactly once.
        drop(unsafe { Box::from_raw(peer) });
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pvz_p2p_peer_poll(peer: *mut Peer, buffer: *mut u8, len: usize) -> isize {
    let Some(peer) = (unsafe { peer.as_ref() }) else {
        return -1;
    };
    if buffer.is_null() || len == 0 || len > isize::MAX as usize {
        return -1;
    }
    let output = unsafe { slice::from_raw_parts_mut(buffer, len) };
    match &*peer.state.lock().unwrap() {
        PeerPhase::Connecting(_) => 0,
        PeerPhase::Active(_, stream) => stream.poll(output),
        PeerPhase::Failed(_) => -1,
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pvz_p2p_peer_send(peer: *mut Peer, data: *const u8, len: usize) -> bool {
    let Some(peer) = (unsafe { peer.as_ref() }) else {
        return false;
    };
    if len > BUFFER_CAPACITY || (len != 0 && data.is_null()) {
        return false;
    }
    let input = if len == 0 {
        &[]
    } else {
        unsafe { slice::from_raw_parts(data, len) }
    };
    match &mut *peer.state.lock().unwrap() {
        PeerPhase::Connecting(queued) if input.len() <= BUFFER_CAPACITY - queued.len() => {
            queued.extend_from_slice(input);
            true
        }
        PeerPhase::Active(_, stream) => stream.send(input),
        _ => false,
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pvz_p2p_peer_capacity(peer: *mut Peer) -> usize {
    let Some(peer) = (unsafe { peer.as_ref() }) else {
        return 0;
    };
    match &*peer.state.lock().unwrap() {
        PeerPhase::Connecting(queued) => BUFFER_CAPACITY - queued.len(),
        PeerPhase::Active(_, stream) => stream.capacity(),
        PeerPhase::Failed(_) => 0,
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pvz_p2p_peer_spectate_send(
    peer: *mut Peer,
    data: *const u8,
    len: usize,
) -> bool {
    let Some(peer) = (unsafe { peer.as_ref() }) else {
        return false;
    };
    if data.is_null() || len == 0 || len > MAX_DATAGRAM {
        return false;
    }
    let input = unsafe { slice::from_raw_parts(data, len) };
    match &*peer.state.lock().unwrap() {
        PeerPhase::Active(_, stream) => stream.spectate().send(input),
        _ => false,
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pvz_p2p_peer_spectate_poll(
    peer: *mut Peer,
    buffer: *mut u8,
    len: usize,
) -> isize {
    let Some(peer) = (unsafe { peer.as_ref() }) else {
        return -1;
    };
    if buffer.is_null() || len < MAX_DATAGRAM || len > isize::MAX as usize {
        return -1;
    }
    let output = unsafe { slice::from_raw_parts_mut(buffer, len) };
    match &*peer.state.lock().unwrap() {
        PeerPhase::Connecting(_) => 0,
        PeerPhase::Active(_, stream) => stream.spectate().receive(output),
        PeerPhase::Failed(_) => -1,
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pvz_p2p_peer_path(peer: *mut Peer) -> u8 {
    let Some(peer) = (unsafe { peer.as_ref() }) else {
        return 0;
    };
    match &*peer.state.lock().unwrap() {
        PeerPhase::Active(Path::Direct, _) => 1,
        PeerPhase::Active(Path::Relay, _) => 2,
        _ => 0,
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pvz_p2p_peer_error(peer: *mut Peer) -> u8 {
    let Some(peer) = (unsafe { peer.as_ref() }) else {
        return ERROR_TRANSPORT;
    };
    match &*peer.state.lock().unwrap() {
        PeerPhase::Failed(code) => *code,
        PeerPhase::Active(_, stream) if stream.0.status().2 => ERROR_TRANSPORT,
        _ => 0,
    }
}

unsafe fn c_string<'a>(string: *const c_char) -> Option<&'a str> {
    if string.is_null() {
        return None;
    }
    unsafe { CStr::from_ptr(string) }.to_str().ok()
}

fn valid_room_id(room_id: &str) -> bool {
    !room_id.is_empty()
        && room_id.len() <= 64
        && room_id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"-_.".contains(&byte))
}

fn random_key() -> String {
    format!("{:032x}", rand::random::<u128>())
}

async fn load_rooms(config: &Config) -> Result<Vec<u8>, SignalError> {
    let mut signal = Signal::open(config).await?;
    signal.send(&Request::ListRooms).await?;
    let rooms = match signal.recv_timeout().await? {
        Event::Rooms(rooms) => rooms,
        Event::Error { code, .. } => return Err(SignalError::Server(code)),
        _ => return Err(SignalError::Transport),
    };
    let mut listing = String::new();
    for listed in rooms {
        let room = &listed.room;
        if listed.compatible(config) && valid_room_id(&room.room_id) {
            let _ = writeln!(
                listing,
                "{} {} {} {} {} {}",
                room.room_id,
                room.capacity,
                room.occupied,
                u8::from(room.has_password),
                hex_field(&room.name),
                hex_field(&room.host),
            );
        }
    }
    if listing.is_empty() {
        listing.push('\n');
    }
    Ok(listing.into_bytes())
}

fn hex_field(field: &str) -> String {
    if field.is_empty() {
        return "-".to_owned();
    }
    let mut hex = String::with_capacity(field.len() * 2);
    for byte in field.bytes() {
        let _ = write!(hex, "{byte:02x}");
    }
    hex
}

struct ConnectGuard(Arc<Mutex<PeerPhase>>);

impl Drop for ConnectGuard {
    fn drop(&mut self) {
        let mut phase = self.0.lock().unwrap();
        if matches!(*phase, PeerPhase::Connecting(_)) {
            *phase = PeerPhase::Failed(ERROR_TRANSPORT);
        }
    }
}

async fn connect(
    config: &Config,
    room_id: &str,
    attempt_id: &str,
    peer_key: &str,
    resume: bool,
    state: &Mutex<PeerPhase>,
) -> Result<(), u8> {
    let attempt = diagnostic_tag(attempt_id);
    let report_signal_error = |error: SignalError| {
        config.log.write(format_args!(
            "join_signal_failed attempt={attempt:016x} reason={}",
            error.diagnostic()
        ));
        error_code(error)
    };
    let mut signal = Signal::open(config).await.map_err(report_signal_error)?;
    config
        .log
        .write(format_args!("join_signal_connected attempt={attempt:016x}"));
    signal
        .send(&Request::Join {
            room_id,
            attempt_id,
            resume,
            peer_key,
            paths: config.paths(),
        })
        .await
        .map_err(report_signal_error)?;
    let (paths, ice_servers) = match signal.recv_timeout().await.map_err(report_signal_error)? {
        Event::JoinReady {
            room_id: actual_room,
            attempt_id: actual_attempt,
            paths,
            ice_servers,
        } if actual_room == room_id && actual_attempt == attempt_id => (paths, ice_servers),
        Event::Error { code, .. } => return Err(report_signal_error(SignalError::Server(code))),
        _ => return Err(ERROR_TRANSPORT),
    };
    config.log.write(format_args!(
        "join_signal_ready attempt={attempt:016x} paths={paths:?} assigned_servers={}",
        ice_servers.len()
    ));
    let activity = Arc::new(Notify::new());
    let (output, mut outgoing) = mpsc::channel::<Routed>(256);
    let path_budget = Arc::new(Semaphore::new(paths.len().min(2)));
    let mut peers = start_paths(
        config,
        &ice_servers,
        &paths,
        attempt_id,
        true,
        &output,
        &activity,
        &path_budget,
    );
    if peers.is_empty() {
        config
            .log
            .write(format_args!("join_no_paths attempt={attempt:016x}"));
        return Err(if config.paths() == [Path::Relay] {
            ERROR_TURN_CONFIG
        } else {
            ERROR_TRANSPORT
        });
    }
    let start = Instant::now();
    let direct_deadline = start + DIRECT_PREFERENCE;
    let deadline = start + ATTEMPT_TIMEOUT;
    let pipe = loop {
        peers.retain(|peer| !peer.status().2);
        if peers.is_empty() {
            config
                .log
                .write(format_args!("join_all_paths_closed attempt={attempt:016x}"));
            return Err(ERROR_TRANSPORT);
        }
        let prefer_direct = Instant::now() < direct_deadline;
        if let Some(index) = winning_path(&peers, prefer_direct) {
            let winner = peers.swap_remove(index);
            config.log.write(format_args!(
                "join_path_ready attempt={attempt:016x} path={:?} elapsed_ms={}",
                winner.path,
                start.elapsed().as_millis()
            ));
            let pipe = winner.stream.0.clone();
            let mut phase = state.lock().unwrap();
            if let PeerPhase::Connecting(queued) = &*phase {
                if !queued.is_empty() && !winner.stream.send(queued) {
                    return Err(ERROR_TRANSPORT);
                }
                *phase = PeerPhase::Active(winner.path, winner.stream);
            } else {
                return Ok(());
            }
            break pipe;
        }
        tokio::select! {
            _ = activity.notified() => {}
            _ = sleep_until(direct_deadline), if prefer_direct => {}
            _ = sleep_until(deadline) => {
                config.log.write(format_args!("join_ice_timeout attempt={attempt:016x}"));
                return Err(ERROR_TRANSPORT);
            }
            outgoing = outgoing.recv() => {
                let Some(message) = outgoing else { return Err(ERROR_TRANSPORT); };
                signal.send(&message).await.map_err(report_signal_error)?;
            }
            event = signal.recv() => {
                match event.map_err(report_signal_error)? {
                    Event::Routed(message) if message.attempt_id == attempt_id => {
                        if let Some(peer) = peers.iter().find(|peer| peer.path == message.path) {
                            peer.signal(message.negotiation);
                        }
                    }
                    Event::Cancel(id) if id == attempt_id => {
                        config.log.write(format_args!("join_canceled_by_signal attempt={attempt:016x}"));
                        return Err(ERROR_UNAVAILABLE);
                    }
                    Event::Error { code, attempt_id: id } if id.as_deref().is_none_or(|id| id == attempt_id) =>
                        return Err(report_signal_error(SignalError::Server(code))),
                    _ => {}
                }
            }
        }
    };
    drop(peers);
    let result = keep_signaling_until_v4_reply(signal, &pipe, &activity, deadline).await;
    config.log.write(format_args!(
        "join_first_game_reply attempt={attempt:016x} result={result}"
    ));
    Ok(())
}

fn winning_path(peers: &[PathPeer], prefer_direct: bool) -> Option<usize> {
    let direct = peers.iter().position(|peer| peer.path == Path::Direct);
    let relay = peers
        .iter()
        .position(|peer| peer.path == Path::Relay && peer.status().0);
    let direct_ready = direct.filter(|&index| peers[index].status().0);
    if prefer_direct && direct.is_some() {
        return direct_ready;
    }
    relay.or(direct_ready)
}

async fn keep_signaling_until_v4_reply(
    mut signal: Signal,
    pipe: &Pipe,
    activity: &Notify,
    deadline: Instant,
) -> &'static str {
    loop {
        let (_, received, closed) = pipe.status();
        if received {
            return "received";
        }
        if closed {
            return "channel_closed";
        }
        tokio::select! {
            _ = activity.notified() => {}
            _ = sleep_until(deadline) => return "timeout",
            result = signal.recv() => {
                if result.is_err() {
                    return "signaling_closed";
                }
            }
        }
    }
}

fn error_code(error: SignalError) -> u8 {
    match error {
        SignalError::Server(code) => match code.as_str() {
            "VERSION" => ERROR_VERSION,
            "NOT_FOUND" | "OFFLINE" => ERROR_UNAVAILABLE,
            "STARTED" => ERROR_STARTED,
            "BUSY" | "RATE_LIMIT" => ERROR_BUSY,
            "TURN_CONFIG" => ERROR_TURN_CONFIG,
            "FULL" => ERROR_FULL,
            _ => ERROR_TRANSPORT,
        },
        SignalError::Transport | SignalError::Stage(_) => ERROR_TRANSPORT,
    }
}
