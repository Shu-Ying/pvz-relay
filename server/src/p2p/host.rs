use std::{
    collections::HashMap,
    io,
    sync::{Arc, mpsc::SyncSender},
    thread,
    time::Duration,
};

use serde::{Deserialize, Serialize};
use tokio::{
    sync::{Notify, Semaphore, mpsc, oneshot, watch},
    time::{Instant, interval_at, sleep, sleep_until, timeout},
};

use crate::relay_diagnostics::diagnostic_tag;

use super::{
    config::Config,
    diagnostics::Diagnostics,
    rtc::{PathPeer, start_paths},
    signal::{ATTEMPT_TIMEOUT, Event, Request, Routed, Signal, SignalError},
    stream::PeerStream,
    worker_runtime,
};

const HEARTBEAT: Duration = Duration::from_secs(15);
const MAX_IDLE: Duration = Duration::from_secs(40);
const MAX_ATTEMPTS: usize = 16;
const MAX_PATHS: usize = 32;
const CLOSE_GRACE: Duration = Duration::from_millis(350);

#[derive(Clone, Deserialize, Eq, PartialEq, Serialize)]
pub struct HostRoom {
    pub room_id: String,
    pub name: String,
    pub host: String,
    pub occupied: u8,
    pub capacity: u8,
    pub has_password: bool,
    pub joinable: bool,
    #[serde(skip)]
    pub resume_keys: Vec<String>,
}

pub enum HostEvent {
    Registered,
    Unavailable,
    Connection {
        stream: PeerStream,
        peer_key: String,
    },
}

pub struct HostControl {
    room: watch::Sender<HostRoom>,
    _stop: oneshot::Sender<()>,
}

impl HostControl {
    pub fn update(&self, room: HostRoom) {
        self.room.send_if_modified(|current| {
            if current.room_id != room.room_id || *current == room {
                return false;
            }
            *current = room;
            true
        });
    }
}

pub fn start_host(
    config_path: &str,
    room: HostRoom,
    owner_key: String,
    events: SyncSender<HostEvent>,
) -> io::Result<HostControl> {
    let log = Diagnostics::new(config_path, "host");
    let config = Config::load(config_path, log.clone()).inspect_err(|error| {
        log.write(format_args!("config_failed kind={:?}", error.kind()));
    })?;
    log.write(format_args!(
        "host_start build={:016x} paths={:?}",
        diagnostic_tag(&config.app_version),
        config.paths()
    ));
    let runtime = worker_runtime().inspect_err(|error| {
        log.write(format_args!("runtime_failed kind={:?}", error.kind()));
    })?;
    let (room, updates) = watch::channel(room);
    let (stop, stopped) = oneshot::channel();
    thread::Builder::new()
        .name("pvz-p2p-host".to_owned())
        .spawn(move || {
            runtime.block_on(run_host(config, updates, owner_key, events, stopped));
            runtime.shutdown_background();
        })
        .inspect_err(|error| {
            log.write(format_args!(
                "runtime_thread_failed kind={:?}",
                error.kind()
            ))
        })?;
    Ok(HostControl { room, _stop: stop })
}

async fn run_host(
    config: Config,
    mut updates: watch::Receiver<HostRoom>,
    owner_key: String,
    events: SyncSender<HostEvent>,
    mut stop: oneshot::Receiver<()>,
) {
    let mut status = None;
    let mut delay = Duration::from_secs(1);
    let path_budget = Arc::new(Semaphore::new(MAX_PATHS));
    loop {
        let snapshot = updates.borrow_and_update().clone();
        config.log.write(format_args!("register_start"));
        let session = tokio::select! {
            _ = &mut stop => return,
            result = register(&config, &snapshot, &owner_key) => result,
        };
        if let Err(error) = &session {
            config.log.write(format_args!(
                "register_failed reason={}",
                error.diagnostic()
            ));
        }
        if let Ok(mut signal) = session {
            config.log.write(format_args!("register_ok"));
            publish_status(&events, &mut status, true);
            delay = Duration::from_secs(1);
            let room_id = &snapshot.room_id;
            let outcome = tokio::select! {
                biased;
                _ = &mut stop => {
                    let _ = timeout(CLOSE_GRACE, signal.send(&Request::CloseRoom { room_id })).await;
                    return;
                }
                outcome = publish_room(&mut signal, &config, &events, &mut updates, room_id, &path_budget) => outcome,
            };
            if outcome.is_ok() {
                let _ = timeout(CLOSE_GRACE, signal.send(&Request::CloseRoom { room_id })).await;
                return;
            }
            if let Err(error) = outcome {
                config.log.write(format_args!(
                    "registration_lost reason={}",
                    error.diagnostic()
                ));
            }
        }
        publish_status(&events, &mut status, false);
        tokio::select! {
            _ = &mut stop => return,
            _ = sleep(delay) => {}
        }
        delay = (delay * 2).min(Duration::from_secs(8));
    }
}

fn publish_status(events: &SyncSender<HostEvent>, status: &mut Option<bool>, available: bool) {
    if *status == Some(available) {
        return;
    }
    let event = if available {
        HostEvent::Registered
    } else {
        HostEvent::Unavailable
    };
    if events.try_send(event).is_ok() {
        *status = Some(available);
    }
}

async fn register(
    config: &Config,
    room: &HostRoom,
    owner_key: &str,
) -> Result<Signal, SignalError> {
    let mut signal = Signal::open(config).await?;
    signal
        .send(&Request::Register {
            room,
            owner_key,
            resume_keys: &room.resume_keys,
        })
        .await?;
    match signal.recv_timeout().await? {
        Event::Registered(room_id) if room_id == room.room_id => Ok(signal),
        Event::Error { code, .. } => Err(SignalError::Server(code)),
        _ => Err(SignalError::Transport),
    }
}

struct Pending {
    peers: Vec<PathPeer>,
    peer_key: String,
    expires: Instant,
}

async fn publish_room(
    signal: &mut Signal,
    config: &Config,
    events: &SyncSender<HostEvent>,
    updates: &mut watch::Receiver<HostRoom>,
    room_id: &str,
    path_budget: &Arc<Semaphore>,
) -> Result<(), SignalError> {
    let activity = Arc::new(Notify::new());
    let (output, mut outgoing) = mpsc::channel::<Routed>(256);
    let mut pending: HashMap<String, Pending> = HashMap::new();
    let mut heartbeat = interval_at(Instant::now() + HEARTBEAT, HEARTBEAT);
    let mut last_seen = Instant::now();

    loop {
        let expires = pending.values().map(|attempt| attempt.expires).min();
        tokio::select! {
            _ = activity.notified() => {
                hand_off_connections(&mut pending, events, &config.log);
            }
            _ = sleep_until(expires.unwrap_or_else(Instant::now)), if expires.is_some() => {
                hand_off_connections(&mut pending, events, &config.log);
            }
            changed = updates.changed() => {
                if changed.is_err() {
                    return Ok(());
                }
                let room = updates.borrow_and_update().clone();
                signal.send(&Request::Heartbeat { room_id, room: &room, resume_keys: &room.resume_keys }).await?;
            }
            _ = heartbeat.tick() => {
                if last_seen.elapsed() > MAX_IDLE {
                    return Err(SignalError::Transport);
                }
                hand_off_connections(&mut pending, events, &config.log);
                let room = updates.borrow_and_update().clone();
                signal.send(&Request::Heartbeat { room_id, room: &room, resume_keys: &room.resume_keys }).await?;
                signal.ping().await?;
            }
            outgoing = outgoing.recv() => {
                let Some(outgoing) = outgoing else { return Err(SignalError::Transport); };
                if pending.contains_key(&outgoing.attempt_id) {
                    signal.send(&outgoing).await?;
                }
            }
            event = signal.recv() => {
                last_seen = Instant::now();
                match event? {
                    Event::JoinRequested { room_id: found_room, attempt_id, peer_key, paths, ice_servers }
                        if found_room == room_id && pending.len() < MAX_ATTEMPTS
                            && !pending.contains_key(&attempt_id) =>
                    {
                        config.log.write(format_args!("join_received attempt={:016x} paths={paths:?} assigned_servers={}", diagnostic_tag(&attempt_id), ice_servers.len()));
                        let peers = start_paths(config, &ice_servers, &paths, &attempt_id, false, &output, &activity, path_budget);
                        if peers.is_empty() {
                            config.log.write(format_args!("join_no_paths attempt={:016x}", diagnostic_tag(&attempt_id)));
                            signal.send(&Request::Cancel { attempt_id: &attempt_id }).await?;
                        } else {
                            pending.insert(attempt_id, Pending { peers, peer_key, expires: Instant::now() + ATTEMPT_TIMEOUT });
                        }
                    }
                    Event::Routed(message) => {
                        if let Some(peer) = pending.get(&message.attempt_id)
                            .and_then(|pending| pending.peers.iter().find(|peer| peer.path == message.path))
                        {
                            peer.signal(message.negotiation);
                        }
                    }
                    Event::Cancel(attempt_id) | Event::Error { attempt_id: Some(attempt_id), .. } => {
                        hand_off_connections(&mut pending, events, &config.log);
                        if pending.remove(&attempt_id).is_some() {
                            config.log.write(format_args!("join_canceled attempt={:016x}", diagnostic_tag(&attempt_id)));
                        }
                    }
                    Event::Error { code, attempt_id: None } => return Err(SignalError::Server(code)),
                    _ => {}
                }
            }
        }
    }
}

fn hand_off_connections(
    pending: &mut HashMap<String, Pending>,
    events: &SyncSender<HostEvent>,
    log: &Diagnostics,
) {
    pending.retain(|attempt_id, attempt| {
        if let Some(winner) = attempt.peers.iter().position(|peer| {
            let (open, received, closed) = peer.status();
            open && received && !closed
        }) {
            let peer = attempt.peers.swap_remove(winner);
            let path = peer.path;
            let delivered = events
                .try_send(HostEvent::Connection {
                    stream: peer.stream,
                    peer_key: std::mem::take(&mut attempt.peer_key),
                })
                .is_ok();
            log.write(format_args!(
                "join_handoff attempt={:016x} path={path:?} delivered={delivered}",
                diagnostic_tag(attempt_id)
            ));
            return false;
        }
        attempt.peers.retain(|peer| !peer.status().2);
        let dropped = attempt.peers.is_empty();
        let expired = Instant::now() >= attempt.expires;
        if dropped || expired {
            log.write(format_args!(
                "join_unavailable attempt={:016x} all_paths_closed={dropped} expired={expired}",
                diagnostic_tag(attempt_id)
            ));
        }
        !dropped && !expired
    });
}
