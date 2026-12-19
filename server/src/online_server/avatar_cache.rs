use std::{
    collections::HashMap,
    net::IpAddr,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use ring::hmac;
use tokio::sync::broadcast;

use super::cloud_save_client::{AvatarUpstreamResult, Client};

const NEGATIVE_TTL: Duration = Duration::from_secs(60);
const RATE_LIMIT_REFILL_PER_SEC: f64 = 15.0;
const RATE_LIMIT_BURST: f64 = 30.0;
const MAX_RATE_BUCKETS: usize = 8192;

#[derive(Clone)]
pub(super) enum AvatarServeResult {
    Ok {
        bytes: Arc<[u8]>,
        etag: Option<String>,
    },
    NotModified {
        etag: Option<String>,
    },
    Forbidden,
    NotFound,
    BadGateway,
}

#[derive(Clone)]
enum SingleflightOutcome {
    Ok {
        bytes: Arc<[u8]>,
        etag: Option<String>,
    },
    Forbidden,
    NotFound,
    BadGateway,
}

struct PositiveEntry {
    bytes: Arc<[u8]>,
    etag: Option<String>,
    expires_at: Instant,
    last_used: u64,
}

struct NegativeEntry {
    status: u16,
    expires_at: Instant,
}

struct CacheState {
    positive: HashMap<String, PositiveEntry>,
    negative: HashMap<String, NegativeEntry>,
    total_bytes: usize,
    tick: u64,
    in_flight: HashMap<String, broadcast::Sender<SingleflightOutcome>>,
}

struct RateBucket {
    tokens: f64,
    last_refill: Instant,
}

struct IpLimiter {
    key: hmac::Key,
    buckets: HashMap<[u8; 32], RateBucket>,
    last_sweep: Instant,
}

impl IpLimiter {
    fn new() -> Self {
        Self {
            key: hmac::Key::new(hmac::HMAC_SHA256, &rand::random::<[u8; 32]>()),
            buckets: HashMap::new(),
            last_sweep: Instant::now(),
        }
    }

    fn allow(&mut self, ip: IpAddr, now: Instant) -> bool {
        if now.duration_since(self.last_sweep) >= Duration::from_secs(60) {
            self.buckets
                .retain(|_, b| now.duration_since(b.last_refill) < Duration::from_secs(120));
            self.last_sweep = now;
        }
        let tag = match ip.to_canonical() {
            IpAddr::V4(a) => hmac::sign(&self.key, &a.octets()),
            IpAddr::V6(a) => hmac::sign(&self.key, &a.octets()[..8]),
        };
        let mut key = [0u8; 32];
        key.copy_from_slice(tag.as_ref());
        if self.buckets.len() >= MAX_RATE_BUCKETS && !self.buckets.contains_key(&key) {
            return false;
        }
        let bucket = self.buckets.entry(key).or_insert(RateBucket {
            tokens: RATE_LIMIT_BURST,
            last_refill: now,
        });
        let elapsed = now.duration_since(bucket.last_refill).as_secs_f64();
        bucket.tokens = (bucket.tokens + elapsed * RATE_LIMIT_REFILL_PER_SEC).min(RATE_LIMIT_BURST);
        bucket.last_refill = now;
        if bucket.tokens < 1.0 {
            return false;
        }
        bucket.tokens -= 1.0;
        true
    }
}

pub(super) struct AvatarCache {
    max_entries: usize,
    max_bytes: usize,
    ttl: Duration,
    state: Mutex<CacheState>,
    limiter: Mutex<IpLimiter>,
}

fn etag_matches(if_none_match: Option<&str>, etag: Option<&str>) -> bool {
    let (Some(inm), Some(current)) = (if_none_match, etag) else {
        return false;
    };
    fn normalize(tag: &str) -> &str {
        let t = tag.trim();
        let t = t.strip_prefix("W/").unwrap_or(t);
        t.strip_prefix('"')
            .and_then(|s| s.strip_suffix('"'))
            .unwrap_or(t)
    }
    let current_norm = normalize(current);
    inm.split(',').any(|part| {
        let trimmed = part.trim();
        trimmed == "*" || normalize(trimmed) == current_norm
    })
}

impl AvatarCache {
    pub fn new(max_entries: usize, max_bytes: usize, ttl: Duration) -> Self {
        Self {
            max_entries: max_entries.max(1),
            max_bytes: max_bytes.max(1),
            ttl,
            state: Mutex::new(CacheState {
                positive: HashMap::new(),
                negative: HashMap::new(),
                total_bytes: 0,
                tick: 0,
                in_flight: HashMap::new(),
            }),
            limiter: Mutex::new(IpLimiter::new()),
        }
    }

    pub fn allow_ip(&self, ip: IpAddr) -> bool {
        self.limiter
            .lock()
            .map(|mut l| l.allow(ip, Instant::now()))
            .unwrap_or(false)
    }

    pub fn evict(&self, token: &str) {
        let now = Instant::now();
        let mut state = self.state.lock().unwrap();
        if let Some(removed) = state.positive.remove(token) {
            state.total_bytes = state.total_bytes.saturating_sub(removed.bytes.len());
        }
        state.negative.insert(
            token.to_owned(),
            NegativeEntry {
                status: 403,
                expires_at: now + NEGATIVE_TTL,
            },
        );
    }

    fn insert_positive(&self, state: &mut CacheState, token: String, bytes: Arc<[u8]>, etag: Option<String>, now: Instant) {
        if let Some(old) = state.positive.remove(&token) {
            state.total_bytes = state.total_bytes.saturating_sub(old.bytes.len());
        }
        state.negative.remove(&token);
        let len = bytes.len();
        if len > self.max_bytes {
            return;
        }
        // Purge expired entries first.
        let expired: Vec<String> = state
            .positive
            .iter()
            .filter(|(_, e)| now >= e.expires_at)
            .map(|(k, _)| k.clone())
            .collect();
        for k in expired {
            if let Some(old) = state.positive.remove(&k) {
                state.total_bytes = state.total_bytes.saturating_sub(old.bytes.len());
            }
        }
        // Evict LRU entries until both entry count and byte limits fit.
        while (state.positive.len() >= self.max_entries || state.total_bytes + len > self.max_bytes)
            && !state.positive.is_empty()
        {
            let Some(victim) = state
                .positive
                .iter()
                .min_by_key(|(_, e)| e.last_used)
                .map(|(k, _)| k.clone())
            else {
                break;
            };
            if let Some(old) = state.positive.remove(&victim) {
                state.total_bytes = state.total_bytes.saturating_sub(old.bytes.len());
            }
        }
        state.tick = state.tick.wrapping_add(1);
        let tick = state.tick;
        state.total_bytes += len;
        state.positive.insert(
            token,
            PositiveEntry {
                bytes,
                etag,
                expires_at: now + self.ttl,
                last_used: tick,
            },
        );
    }

    pub async fn get_or_fetch(
        &self,
        client: &Client,
        token: &str,
        if_none_match: Option<&str>,
    ) -> AvatarServeResult {
        let now = Instant::now();
        let mut rx_opt = None;
        let leader_tx;
        {
            let mut state = self.state.lock().unwrap();
            if let Some(neg) = state.negative.get(token) {
                if now < neg.expires_at {
                    return if neg.status == 403 {
                        AvatarServeResult::Forbidden
                    } else {
                        AvatarServeResult::NotFound
                    };
                }
                state.negative.remove(token);
            }
            if let Some(entry) = state.positive.get(token) {
                if now < entry.expires_at {
                    let bytes = Arc::clone(&entry.bytes);
                    let etag = entry.etag.clone();
                    state.tick = state.tick.wrapping_add(1);
                    let tick = state.tick;
                    if let Some(e) = state.positive.get_mut(token) {
                        e.last_used = tick;
                    }
                    if etag_matches(if_none_match, etag.as_deref()) {
                        return AvatarServeResult::NotModified { etag };
                    }
                    return AvatarServeResult::Ok { bytes, etag };
                }
                if let Some(old) = state.positive.remove(token) {
                    state.total_bytes = state.total_bytes.saturating_sub(old.bytes.len());
                }
            }
            if let Some(tx) = state.in_flight.get(token) {
                rx_opt = Some(tx.subscribe());
                leader_tx = None;
            } else {
                let (tx, _) = broadcast::channel(1);
                state.in_flight.insert(token.to_owned(), tx.clone());
                leader_tx = Some(tx);
            }
        }

        if let Some(mut rx) = rx_opt {
            return match rx.recv().await {
                Ok(SingleflightOutcome::Ok { bytes, etag }) => {
                    if etag_matches(if_none_match, etag.as_deref()) {
                        AvatarServeResult::NotModified { etag }
                    } else {
                        AvatarServeResult::Ok { bytes, etag }
                    }
                }
                Ok(SingleflightOutcome::Forbidden) => AvatarServeResult::Forbidden,
                Ok(SingleflightOutcome::NotFound) => AvatarServeResult::NotFound,
                Ok(SingleflightOutcome::BadGateway) | Err(_) => AvatarServeResult::BadGateway,
            };
        }

        let upstream = client.fetch_avatar(token, None).await;
        let finish_now = Instant::now();
        let outcome = {
            let mut state = self.state.lock().unwrap();
            state.in_flight.remove(token);
            // If an explicit eviction happened while we were fetching, honour the eviction!
            let evicted_during_fetch = state
                .negative
                .get(token)
                .is_some_and(|n| n.status == 403 && finish_now < n.expires_at);
            if evicted_during_fetch {
                SingleflightOutcome::Forbidden
            } else {
                match upstream {
                    AvatarUpstreamResult::Ok { bytes, etag } => {
                        let bytes: Arc<[u8]> = bytes.into();
                        self.insert_positive(
                            &mut state,
                            token.to_owned(),
                            Arc::clone(&bytes),
                            etag.clone(),
                            finish_now,
                        );
                        SingleflightOutcome::Ok { bytes, etag }
                    }
                    AvatarUpstreamResult::Forbidden => {
                        state.negative.insert(
                            token.to_owned(),
                            NegativeEntry {
                                status: 403,
                                expires_at: finish_now + NEGATIVE_TTL,
                            },
                        );
                        SingleflightOutcome::Forbidden
                    }
                    AvatarUpstreamResult::NotFound => {
                        state.negative.insert(
                            token.to_owned(),
                            NegativeEntry {
                                status: 404,
                                expires_at: finish_now + NEGATIVE_TTL,
                            },
                        );
                        SingleflightOutcome::NotFound
                    }
                    AvatarUpstreamResult::NotModified | AvatarUpstreamResult::BadGateway => {
                        SingleflightOutcome::BadGateway
                    }
                }
            }
        };
        if let Some(tx) = leader_tx {
            let _ = tx.send(outcome.clone());
        }
        match outcome {
            SingleflightOutcome::Ok { bytes, etag } => {
                if etag_matches(if_none_match, etag.as_deref()) {
                    AvatarServeResult::NotModified { etag }
                } else {
                    AvatarServeResult::Ok { bytes, etag }
                }
            }
            SingleflightOutcome::Forbidden => AvatarServeResult::Forbidden,
            SingleflightOutcome::NotFound => AvatarServeResult::NotFound,
            SingleflightOutcome::BadGateway => AvatarServeResult::BadGateway,
        }
    }
}
