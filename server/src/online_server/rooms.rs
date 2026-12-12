use std::{
    collections::{BTreeMap, btree_map::Entry},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use tokio::sync::oneshot;

use crate::room_service::{
    HostedListing, MemberProfile, RoomAdmission, RoomError, RoomSettings, RoomState,
};

use super::spectate::{Attendance, Hub};

type RoomHandle = Arc<Mutex<HostedRoom>>;

pub(super) struct Rooms {
    pub stats: Option<crate::stats::Service>,
    pub gate: super::stats_http::Gate,
    pub maintenance_event: tokio::sync::watch::Sender<Option<(String, usize)>>,
    pub online: std::sync::atomic::AtomicUsize,
    rooms: Mutex<BTreeMap<String, RoomHandle>>,
    pub config: super::game_config::Store,
    max_rooms: usize,
    coop_enabled: bool,
    empty_ttl: Duration,
}

pub(super) struct Membership {
    room: RoomHandle,
    connection: u64,
    pub revoked: oneshot::Receiver<()>,
}

struct HostedRoom {
    state: RoomState,
    spectate: Arc<Hub>,
    connections: BTreeMap<u64, oneshot::Sender<()>>,
    empty_since: Option<Instant>,
    retired: bool,
}

impl Rooms {
    pub fn new(max_rooms: usize, empty_ttl: Duration) -> Self {
        Self {
            maintenance_event: tokio::sync::watch::channel(None).0,
            stats: None,
            gate: super::stats_http::Gate::new(std::env::var_os("PVZ_STATS_TOKEN").unwrap_or_default().as_encoded_bytes()),
            online: Default::default(),
            rooms: Mutex::default(),
            config: Default::default(),
            max_rooms,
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
        (!room.retired && room.state.coop_enabled).then(|| room.state.coop_hub.clone())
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

    pub fn create(
        &self,
        connection: u64,
        settings: RoomSettings,
        host: MemberProfile<'_>,
        now: Instant,
    ) -> Result<(String, Membership), RoomError> {
        let room_id = format!("{:032x}", rand::random::<u128>());
        let mut state = RoomState::with_game_config(room_id.clone(), settings, now, self.config.latest());
        state.coop_enabled = self.coop_enabled;
        state.stats_tx = self.stats.as_ref().map(|s| s.writer.clone());
        state.admit(connection, RoomAdmission::Host(host), now)?;
        let (sender, revoked) = oneshot::channel();
        let room = Arc::new(Mutex::new(HostedRoom {
            state,
            spectate: Arc::new(Hub::new()),
            connections: BTreeMap::from([(connection, sender)]),
            empty_since: None,
            retired: false,
        }));
        let mut rooms = self.rooms.lock().unwrap();
        if rooms.len() >= self.max_rooms {
            return Err("SERVER_FULL");
        }
        let Entry::Vacant(slot) = rooms.entry(room_id.clone()) else {
            return Err("RETRY");
        };
        slot.insert(Arc::clone(&room));
        Ok((
            room_id,
            Membership {
                room,
                connection,
                revoked,
            },
        ))
    }

    pub fn attach(
        &self,
        room_id: &str,
        connection: u64,
        admission: RoomAdmission<'_>,
        now: Instant,
    ) -> Result<Membership, RoomError> {
        let room = self
            .rooms
            .lock()
            .unwrap()
            .get(room_id)
            .cloned()
            .ok_or("NOT_FOUND")?;
        let revoked = {
            let mut entry = room.lock().unwrap();
            if entry.retired {
                return Err("NOT_FOUND");
            }
            let result = entry.state.admit(connection, admission, now);
            entry.update(now);
            result?;
            let (sender, receiver) = oneshot::channel();
            entry.connections.insert(connection, sender);
            receiver
        };
        Ok(Membership {
            room,
            connection,
            revoked,
        })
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
        }
    }
}

impl Membership {
    pub fn config_hash(&self) -> String {
        self.room.lock().unwrap().state.game_config.hash().to_owned()
    }

    pub fn coop_ticket(&self, seat: usize, role: crate::coop::Role, channel: crate::coop::Channel, match_id: u64, now: Instant) -> Result<String, RoomError> {
        self.room.lock().unwrap().state.coop_ticket(self.connection, seat, role, channel, match_id, now)
    }

    pub fn spectate_hub(&self) -> Arc<Hub> {
        Arc::clone(&self.room.lock().unwrap().spectate)
    }

    pub fn command(&self, parts: &[&str], now: Instant) -> String {
        let mut room = self.room.lock().unwrap();
        let text = room.state.command(self.connection, parts, now);
        room.update(now);
        text
    }
}

impl Drop for Membership {
    fn drop(&mut self) {
        let mut room = self.room.lock().unwrap();
        let now = Instant::now();
        room.state.disconnect(self.connection, now);
        room.update(now);
    }
}

impl HostedRoom {
    fn update(&mut self, now: Instant) {
        self.connections
            .retain(|connection, _| self.state.is_attached(*connection));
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
