use std::{
    collections::{BTreeMap, btree_map::Entry},
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

use tokio::sync::oneshot;

use crate::room_service::{
    HostedListing, MemberProfile, RoomAdmission, RoomError, RoomSettings, RoomState,
};

use super::cloud_save_client::{Client, Creation, Identity};
use crate::room_service::cloud_save::Job;
use super::spectate::{Attendance, Hub};

type RoomHandle = Arc<Mutex<HostedRoom>>;

pub(super) struct Rooms {
    pub cloud: Option<Client>,
    speedrun: Option<Client>,
    pub stats: Option<crate::stats::Service>,
    pub gate: super::stats_http::Gate,
    pub maintenance_event: tokio::sync::watch::Sender<Option<(String, usize)>>,
    pub online: std::sync::atomic::AtomicUsize,
    rooms: Mutex<BTreeMap<String, RoomHandle>>,
    pub config: super::game_config::Store,
    max_rooms: AtomicUsize,
    coop_enabled: bool,
    empty_ttl: Duration,
}

pub(super) struct Revocation {
    pub code: RoomError,
    pub coin_credits: Vec<(u64, u32)>,
}

pub(super) struct Membership {
    room: RoomHandle,
    connection: u64,
    pub revoked: oneshot::Receiver<Option<Revocation>>,
}

struct HostedRoom {
    state: RoomState,
    speedrun: Option<Client>,
    spectate: Arc<Hub>,
    connections: BTreeMap<u64, oneshot::Sender<Option<Revocation>>>,
    empty_since: Option<Instant>,
    retired: bool,
}

impl Rooms {
    pub fn new(max_rooms: usize, empty_ttl: Duration) -> Self {
        Self {
            cloud: None,
            speedrun: None,
            maintenance_event: tokio::sync::watch::channel(None).0,
            stats: None,
            gate: super::stats_http::Gate::new(std::env::var_os("PVZ_STATS_TOKEN").unwrap_or_default().as_encoded_bytes()),
            online: Default::default(),
            rooms: Mutex::default(),
            config: Default::default(),
            max_rooms: AtomicUsize::new(max_rooms),
            coop_enabled: true,
            empty_ttl,
        }
    }

    pub fn with_stats(mut self, stats: Option<crate::stats::Service>) -> Self {
        self.stats = stats;
        self
    }

    pub fn with_coop(mut self, enabled: bool) -> Self {
        self.coop_enabled = enabled;
        self
    }

    pub fn coop_hub(&self, id: &str) -> Option<crate::coop::Hub> {
        let room = self.rooms.lock().unwrap().get(id)?.clone();
        let room = room.lock().unwrap();
        (!room.retired && room.state.effective_coop_enabled()).then(|| room.state.coop_hub.clone())
    }

    pub fn spectate_hub(&self, id: &str) -> Option<Arc<Hub>> {
        let room = self.rooms.lock().unwrap().get(id)?.clone();
        let room = room.lock().unwrap();
        (!room.retired).then(|| Arc::clone(&room.spectate))
    }

    pub fn with_game_config(mut self, path: std::path::PathBuf) -> Self {
        self.config = super::game_config::Store::new(path);
        self
    }

    pub fn game_config(&self, id: &str) -> Option<Arc<crate::game_config::GameConfig>> {
        let room = self.rooms.lock().unwrap().get(id)?.clone();
        let room = room.lock().unwrap();
        (!room.retired).then(|| room.state.game_config.clone())
    }

    pub fn max_rooms(&self) -> usize {
        self.max_rooms.load(Ordering::Relaxed)
    }

    pub fn set_max_rooms(&self, max_rooms: usize) -> usize {
        self.max_rooms.swap(max_rooms, Ordering::AcqRel)
    }

    pub fn check_capacity(&self) -> Result<(), RoomError> {
        if self.rooms.lock().unwrap().len() >= self.max_rooms() {
            Err("SERVER_FULL")
        } else {
            Ok(())
        }
    }
    pub fn with_speedrun(mut self, client: Option<Client>) -> Self {
        self.speedrun = client;
        self
    }

    pub fn with_cloud(mut self, client: Option<Client>) -> Self {
        self.cloud = client;
        self
    }
    #[cfg(test)]
    pub fn create(
        &self,
        connection: u64,
        settings: RoomSettings,
        host: MemberProfile<'_>,
        now: Instant,
    ) -> Result<(String, Membership), RoomError> {
        self.create_online(connection, settings, host, now, Creation::default())
    }
    pub fn create_online(
        &self,
        connection: u64,
        settings: RoomSettings,
        host: MemberProfile<'_>,
        now: Instant,
        creation: Creation,
    ) -> Result<(String, Membership), RoomError> {
        let room_id = format!("{:032x}", rand::random::<u128>());
        let config = creation.config.unwrap_or_else(|| self.config.latest());
        let mut state = if let Some((code, cp)) = creation.resume {
            RoomState::from_checkpoint(room_id.clone(), settings, now, config, cp, code)?
        } else {
            let mut fresh = RoomState::with_game_config(room_id.clone(), settings, now, config);
            fresh.stats_tx = self.stats.as_ref().map(|s| s.writer.clone());
            fresh
        };
        state.speedrun.enabled = self.speedrun.is_some();
        state.coop_enabled = self.coop_enabled;
        state.cloud.binding = creation.binding;
        state.admit_online(connection, RoomAdmission::Host(host), creation.uid, now)?;
        state.apply_identity(connection, creation.identity);
        let worker = if state.cloud.binding.is_some() {
            let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
            state.cloud.tx = Some(tx);
            Some((self.cloud.clone().ok_or("CLOUD_SAVE_DISABLED")?, rx))
        } else {
            None
        };
        let (sender, revoked) = oneshot::channel();
        let room = Arc::new(Mutex::new(HostedRoom {
            state,
            speedrun: self.speedrun.clone(),
            spectate: Arc::new(Hub::new()),
            connections: BTreeMap::from([(connection, sender)]),
            empty_since: None,
            retired: false,
        }));
        let mut rooms = self.rooms.lock().unwrap();
        if rooms.len() >= self.max_rooms() {
            return Err("SERVER_FULL");
        }
        let Entry::Vacant(slot) = rooms.entry(room_id.clone()) else {
            return Err("RETRY");
        };
        slot.insert(Arc::clone(&room));
        drop(rooms);
        if let Some((client, rx)) = worker {
            tokio::spawn(cloud_worker(Arc::downgrade(&room), client, rx));
        }
        Ok((
            room_id,
            Membership {
                room,
                connection,
                revoked,
            },
        ))
    }

    #[cfg(test)]
    pub fn attach(
        &self,
        room_id: &str,
        connection: u64,
        admission: RoomAdmission<'_>,
        now: Instant,
    ) -> Result<Membership, RoomError> {
        self.attach_online(room_id, connection, admission, now, None, Default::default())
    }
    pub fn attach_online(
        &self,
        room_id: &str,
        connection: u64,
        admission: RoomAdmission<'_>,
        now: Instant,
        uid: Option<String>,
        identity: Identity,
    ) -> Result<Membership, RoomError> {
        let room = self
            .rooms
            .lock()
            .unwrap()
            .get(room_id)
            .cloned()
            .ok_or("NOT_FOUND")?;
        let is_resume = matches!(admission, RoomAdmission::Resume { .. });
        let revoked = {
            let mut entry = room.lock().unwrap();
            if entry.retired {
                return Err("NOT_FOUND");
            }
            let result = entry.state.admit_online(connection, admission, uid, now);
            if result.is_ok() && !is_resume {
                entry.state.apply_identity(connection, identity);
            }
            if let Err(error) = result
                && entry.state.evicted_coin_credits(connection).is_empty()
            {
                publish(entry, now);
                return Err(error);
            }
            let (sender, receiver) = oneshot::channel();
            entry.connections.insert(connection, sender);
            publish(entry, now);
            receiver
        };
        Ok(Membership {
            room,
            connection,
            revoked,
        })
    }

    pub fn evict_avatar_token(&self, token: &str) -> usize {
        let rooms: Vec<_> = self.rooms.lock().unwrap().values().cloned().collect();
        let mut cleared = 0;
        for room in rooms {
            let mut entry = room.lock().unwrap();
            if !entry.retired {
                cleared += entry.state.clear_avatar_token(token);
            }
        }
        cleared
    }

    pub fn active_count(&self) -> usize {
        let rooms: Vec<_> = self.rooms.lock().unwrap().values().cloned().collect();
        rooms.iter().filter(|room| !room.lock().unwrap().connections.is_empty()).count()
    }

    pub fn list(&self) -> Vec<HostedListing> {
        let rooms: Vec<_> = self.rooms.lock().unwrap().values().cloned().collect();
        rooms
            .into_iter()
            .filter_map(|room| room.lock().unwrap().state.listing())
            .collect()
    }

    pub fn sweep(&self, now: Instant) {
        let rooms: Vec<_> = self
            .rooms
            .lock()
            .unwrap()
            .iter()
            .map(|(id, room)| (id.clone(), Arc::clone(room)))
            .collect();
        for (id, room) in rooms {
            let mut entry = room.lock().unwrap();
            entry.state.tick(now);
            entry.update(now);
            if entry
                .empty_since
                .is_some_and(|since| now >= since + self.empty_ttl)
            {
                entry.state.end_stats(now, "disconnect");
                entry.retired = true;
                let mut rooms = self.rooms.lock().unwrap();
                if rooms
                    .get(&id)
                    .is_some_and(|current| Arc::ptr_eq(current, &room))
                {
                    rooms.remove(&id);
                }
            }
            submit_after_unlock(entry);
        }
    }
}

impl Membership {
    #[cfg(test)]
    pub(super) fn speedrun_enabled(&self) -> bool {
        self.room.lock().unwrap().state.speedrun.enabled
    }

    pub(super) fn settlement_reply(&self) -> Option<String> {
        // A concurrent join can take ownership of the balance, but the refused
        // connection still must not receive JOINED.
        self.room.lock().unwrap().state.revocation_reply(self.connection)
    }

    pub(super) fn acknowledge_coins(&self, line: &str) -> bool {
        self.room.lock().unwrap().state.acknowledge_evicted_coins(self.connection, line)
    }

    pub fn config_hash(&self) -> String {
        self.room.lock().unwrap().state.game_config.hash().to_owned()
    }

    pub fn coop_ticket(&self, seat: usize, role: crate::coop::Role, channel: crate::coop::Channel, match_id: u64, now: Instant) -> Result<String, RoomError> {
        self.room.lock().unwrap().state.coop_ticket(self.connection, seat, role, channel, match_id, now)
    }

    pub fn spectate_hub(&self) -> Arc<Hub> {
        Arc::clone(&self.room.lock().unwrap().spectate)
    }

    pub fn log_info(&self) -> (String, &'static str) {
        let room = self.room.lock().unwrap();
        (room.state.room_id().to_owned(), room.state.connection_role(self.connection))
    }

    pub fn command(&self, parts: &[&str], now: Instant) -> String {
        let mut room = self.room.lock().unwrap();
        let text = room.state.command(self.connection, parts, now);
        publish(room, now);
        text
    }

    pub fn command_avatar(&self, avatar: &str, identity: Identity, now: Instant) -> String {
        let mut room = self.room.lock().unwrap();
        let text = room.state.set_avatar_with_qq(self.connection, avatar, identity.avatar, now);
        if text == "OK\n" {
            room.state.set_leaderboard(self.connection, identity.token, identity.want);
        }
        publish(room, now);
        text
    }
}

impl Drop for Membership {
    fn drop(&mut self) {
        let mut room = self.room.lock().unwrap();
        let now = Instant::now();
        room.state.disconnect(self.connection, now);
        publish(room, now);
    }
}

fn publish(mut room: std::sync::MutexGuard<'_, HostedRoom>, now: Instant) {
    room.update(now);
    submit_after_unlock(room);
}

fn submit_after_unlock(mut room: std::sync::MutexGuard<'_, HostedRoom>) {
    if let Some(payload) = room.state.take_speedrun_submission() {
        let client = room.speedrun.clone();
        drop(room);
        if let Some(client) = client {
            tokio::spawn(async move { client.submit(payload).await });
        }
    }
}

impl RoomState {
    fn apply_identity(&mut self, connection: u64, identity: Identity) {
        self.set_connection_qq_avatar(connection, identity.avatar);
        self.set_leaderboard(connection, identity.token, identity.want);
    }
}

impl HostedRoom {
    fn update(&mut self, now: Instant) {
        let detached: Vec<u64> = self
            .connections
            .keys()
            .copied()
            .filter(|connection| !self.state.is_attached(*connection))
            .collect();
        for connection in detached {
            if let Some(sender) = self.connections.remove(&connection) {
                let revocation = self.state.revocation_reason(connection).map(|code| {
                    let coin_credits = self.state.evicted_coin_credits(connection).to_vec();
                    Revocation { code, coin_credits }
                });
                let _ = sender.send(revocation);
            }
        }
        if self.state.is_empty() {
            self.empty_since.get_or_insert(now);
        } else {
            self.empty_since = None;
        }
        let (match_id, players) = self.state.spectate_attendance().unwrap_or_default();
        self.spectate
            .set_attendance(Attendance { match_id, players });
    }
}

// DELETE must not wait behind a slow PUT. Only the latest in-flight sequence may publish a result.
async fn cloud_worker(
    room: std::sync::Weak<Mutex<HostedRoom>>,
    client: Client,
    mut rx: tokio::sync::mpsc::UnboundedReceiver<Job>,
) {
    while let Some(job) = rx.recv().await {
        match job {
            Job::Put {
                code,
                token,
                payload,
            } => {
                let room = room.clone();
                let client = client.clone();
                tokio::spawn(async move {
                    let seq = payload.snapshot_seq;
                    if let Some(room) = room.upgrade()
                        && room
                            .lock()
                            .unwrap()
                            .state
                            .cloud
                            .binding
                            .as_ref()
                            .is_none_or(|b| {
                                b.finalized || b.latest != seq || b.write_token.is_empty()
                            })
                    {
                        eprintln!("[cloud] PUT skipped seq={seq}: stale snapshot or inactive binding");
                        return;
                    }
                    eprintln!("[cloud] PUT begin seq={seq}");
                    let result = client.put(&code, &token, &payload).await;
                    eprintln!("[cloud] PUT end seq={seq} result={result:?}");
                    let Some(handle) = room.upgrade() else { return };
                    let mut guard = handle.lock().unwrap();
                    let cloud = &mut guard.state.cloud;
                    let Some(b) = cloud.binding.as_mut() else {
                        return;
                    };
                    if b.finalized || b.latest != seq {
                        return;
                    }
                    cloud.status = Some(match result {
                        Ok(()) => {
                            b.next_snapshot_seq = b.next_snapshot_seq.max(seq + 1);
                            b.last_failed_snapshot = None;
                            b.retry_available = false;
                            format!("CLOUD_SAVE_STATUS saved {code}")
                        }
                        Err(reason) => {
                            match reason {
                                "CLOUD_SAVE_NOT_FOUND"
                                | "CLOUD_SAVE_FORBIDDEN"
                                | "CLOUD_SAVE_INVALID_KEY" => {
                                    b.write_token.clear();
                                    eprintln!("warning: cloud binding invalidated");
                                }
                                "CLOUD_SAVE_CONFLICT" => {
                                    eprintln!("warning: cloud snapshot conflict");
                                }
                                _ => {
                                    b.retry_available = true;
                                    b.last_failed_snapshot = Some(payload);
                                }
                            }
                            format!("CLOUD_SAVE_STATUS failed {code} {reason}")
                        }
                    });
                });
            }
            Job::Delete(event) => {
                let status = match client.delete(&event).await {
                    Ok(()) => format!(
                        "CLOUD_SAVE_STATUS {} {}",
                        if event.reason == "defeat" {
                            "wiped_on_defeat"
                        } else {
                            "cleared_on_victory"
                        },
                        event.save_code
                    ),
                    Err(reason) => format!("CLOUD_SAVE_STATUS failed {} {reason}", event.save_code),
                };
                if let Some(handle) = room.upgrade() {
                    handle.lock().unwrap().state.cloud.status = Some(status);
                }
                break;
            }
        }
    }
}

#[cfg(test)]
#[path = "cloud_http_tests.rs"]
mod cloud_http_tests;
