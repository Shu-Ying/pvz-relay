mod db;
mod model;
pub(crate) mod names;
mod queries;
#[cfg(test)]
mod tests;
pub(crate) use model::MatchStatsEvent;
pub(crate) use queries::{CategoryFilter, Endpoint, ModeFilter, Query};
use std::{
    collections::HashMap,
    path::Path,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
        mpsc::{self, SyncSender},
    },
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use tokio::sync::oneshot;
pub type Sender = SyncSender<Box<MatchStatsEvent>>;
type Request = (Query, String, oneshot::Sender<Arc<str>>);
// Never block a room lock on stderr, even when the database is unavailable.
static DROPPED: AtomicU64 = AtomicU64::new(0);
pub fn report_drop() {
    DROPPED.fetch_add(1, Ordering::Relaxed);
}

type Key = (Endpoint, Option<u8>, bool, ModeFilter, String);
#[derive(Clone)]
enum Cached {
    Raw(Arc<str>),
    Hexes(Arc<serde_json::Value>),
    Levels(Arc<serde_json::Value>),
}
impl Cached {
    fn materialize(&self, q: &Query) -> Arc<str> {
        match self {
            Self::Raw(body) => body.clone(),
            Self::Hexes(base) => queries::filter_hexes(base, q.min),
            Self::Levels(base) => queries::filter_levels(base, q.category),
        }
    }
}
#[derive(Default)]
struct Cache(Mutex<HashMap<Key, (Instant, Cached)>>);
impl Cache {
    fn get(&self, key: &Key) -> Option<Cached> {
        let guard = self.0.lock().ok()?;
        let (at, value) = guard.get(key)?;
        (at.elapsed() < Duration::from_secs(60)).then(|| value.clone())
    }
    fn insert(&self, key: Key, body: Cached) {
        let Ok(mut cache) = self.0.lock() else { return };
        cache.retain(|_, (at, _)| at.elapsed() < Duration::from_secs(60));
        if cache.len() >= 128
            && let Some(oldest) = cache
                .iter()
                .min_by_key(|(_, v)| v.0)
                .map(|(k, _)| k.clone())
        {
            cache.remove(&oldest);
        }
        cache.insert(key, (Instant::now(), body));
    }
}
pub struct Service {
    cache: Arc<Cache>,
    pub writer: Sender,
    read: SyncSender<Request>,
}
pub struct Drain {
    stop: mpsc::Sender<()>,
    done: mpsc::Receiver<()>,
}
impl Drop for Drain {
    fn drop(&mut self) {
        let _ = self.stop.send(());
        let _ = self.done.recv_timeout(Duration::from_secs(4));
    }
}
fn unix() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
}
pub(crate) fn version() -> String {
    crate::online_server::release_version().unwrap_or_else(|| env!("CARGO_PKG_VERSION").into())
}
impl Service {
    pub fn start(path: &Path) -> Result<(Self, Drain), String> {
        if path.as_os_str().is_empty() {
            return Err("empty database path".into());
        }
        if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("create database directory: {e}"))?;
        }
        let mut writer = db::open(path).map_err(|e| format!("initialize database: {e}"))?;
        let mut reader = db::reader(path).map_err(|e| format!("open read-only connection: {e}"))?;
        let (tx, rx) = mpsc::sync_channel::<Box<MatchStatsEvent>>(256);
        let (stop, shutdown) = mpsc::channel();
        let (complete, done) = mpsc::channel();
        thread::Builder::new()
            .name("stats-write".into())
            .spawn(move || {
                loop {
                    let dropped = DROPPED.swap(0, Ordering::Relaxed);
                    if dropped > 0 {
                        eprintln!("WARN stats events dropped: {dropped}");
                    }
                    let event = if shutdown.try_recv().is_ok() {
                        for e in rx.try_iter().take(256) {
                            if let Err(err) = db::write(&mut writer, &e) {
                                eprintln!("WARN stats write failed: {err}");
                            }
                        }
                        break;
                    } else {
                        match rx.recv_timeout(Duration::from_millis(100)) {
                            Ok(e) => e,
                            Err(mpsc::RecvTimeoutError::Timeout) => continue,
                            Err(_) => break,
                        }
                    };
                    if let Err(err) = db::write(&mut writer, &event) {
                        eprintln!("WARN stats write failed: {err}");
                    }
                }
                let _ = complete.send(());
            })
            .map_err(|e| format!("spawn stats writer: {e}"))?;
        let cache = Arc::new(Cache::default());
        let worker_cache = cache.clone();
        let (read, requests) = mpsc::sync_channel::<Request>(16);
        thread::Builder::new()
            .name("stats-read".into())
            .spawn(move || {
                for (q, hash, reply) in requests {
                    if reply.is_closed() {
                        continue;
                    }

                    let key = (q.endpoint, q.days, q.current, q.mode, hash);
                    if let Some(entry) = worker_cache.get(&key) {
                        let _ = reply.send(entry.materialize(&q));
                        continue;
                    }
                    let db_query = match q.endpoint {
                        Endpoint::Hexes => Query { min: 0, ..q },
                        Endpoint::Levels => Query {
                            category: CategoryFilter::All,
                            ..q
                        },
                        _ => q,
                    };
                    match queries::run(&mut reader, db_query, &key.4, unix()) {
                        Ok(value) => {
                            let entry = match q.endpoint {
                                Endpoint::Hexes => Cached::Hexes(Arc::new(value)),
                                Endpoint::Levels => Cached::Levels(Arc::new(value)),
                                _ => Cached::Raw(value.to_string().into()),
                            };
                            let body = entry.materialize(&q);
                            worker_cache.insert(key, entry);
                            let _ = reply.send(body);
                        }
                        Err(err) => eprintln!("WARN stats query failed: {err}"),
                    }
                }
            })
            .map_err(|e| format!("spawn stats reader: {e}"))?;
        Ok((
            Self {
                writer: tx,
                read,
                cache,
            },
            Drain { stop, done },
        ))
    }
    pub async fn query(&self, q: Query, hash: String) -> Option<Arc<str>> {
        let key = (q.endpoint, q.days, q.current, q.mode, hash.clone());
        if let Some(entry) = self.cache.get(&key) {
            return Some(entry.materialize(&q));
        }
        let (tx, rx) = oneshot::channel();
        self.read.try_send((q, hash, tx)).ok()?;
        tokio::time::timeout(Duration::from_secs(4), rx)
            .await
            .ok()?
            .ok()
    }
}
