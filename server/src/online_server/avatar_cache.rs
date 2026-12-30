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
    max_negative_entries: usize,
    max_bytes: usize,
    ttl: Duration,
    state: Mutex<CacheState>,
    limiter: Mutex<IpLimiter>,
}

struct InFlightGuard<'a> {
    cache: &'a AvatarCache,
    token: String,
    tx: Option<broadcast::Sender<SingleflightOutcome>>,
}

impl Drop for InFlightGuard<'_> {
    fn drop(&mut self) {
        if let Some(tx) = self.tx.take() {
            let mut state = self.cache.state.lock().unwrap_or_else(|e| e.into_inner());
            state.in_flight.remove(&self.token);
            drop(state);
            let _ = tx.send(SingleflightOutcome::BadGateway);
        }
    }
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
        let max_entries = max_entries.max(1);
        let max_negative_entries = max_entries.saturating_mul(4).clamp(16, 4096);
        Self {
            max_entries,
            max_negative_entries,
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

    fn insert_negative(&self, state: &mut CacheState, token: String, status: u16, now: Instant) {
        state.negative.retain(|_, entry| now < entry.expires_at);
        if !state.negative.contains_key(&token) {
            while state.negative.len() >= self.max_negative_entries {
                let Some(victim) = state
                    .negative
                    .iter()
                    .min_by_key(|(_, entry)| entry.expires_at)
                    .map(|(k, _)| k.clone())
                else {
                    break;
                };
                state.negative.remove(&victim);
            }
        }
        state.negative.insert(
            token,
            NegativeEntry {
                status,
                expires_at: now + NEGATIVE_TTL,
            },
        );
    }

    pub fn evict(&self, token: &str) {
        let now = Instant::now();
        let mut state = self.state.lock().unwrap();
        if let Some(removed) = state.positive.remove(token) {
            state.total_bytes = state.total_bytes.saturating_sub(removed.bytes.len());
        }
        self.insert_negative(&mut state, token.to_owned(), 403, now);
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

        let mut guard = InFlightGuard {
            cache: self,
            token: token.to_owned(),
            tx: leader_tx,
        };
        let upstream = client.fetch_avatar(token, None).await;
        let finish_now = Instant::now();
        let (outcome, completed_tx) = {
            let mut state = self.state.lock().unwrap();
            state.in_flight.remove(token);
            let completed_tx = guard.tx.take();
            // If an explicit eviction happened while we were fetching, honour the eviction!
            let evicted_during_fetch = state
                .negative
                .get(token)
                .is_some_and(|n| n.status == 403 && finish_now < n.expires_at);
            let outcome = if evicted_during_fetch {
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
                        self.insert_negative(&mut state, token.to_owned(), 403, finish_now);
                        SingleflightOutcome::Forbidden
                    }
                    AvatarUpstreamResult::NotFound => {
                        self.insert_negative(&mut state, token.to_owned(), 404, finish_now);
                        SingleflightOutcome::NotFound
                    }
                    AvatarUpstreamResult::NotModified | AvatarUpstreamResult::BadGateway => {
                        SingleflightOutcome::BadGateway
                    }
                }
            };
            (outcome, completed_tx)
        };
        if let Some(tx) = completed_tx {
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

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::TcpListener,
        sync::Notify,
        time::timeout,
    };

    #[tokio::test]
    async fn cancelled_singleflight_leader_cleans_in_flight_and_wakes_waiters() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let first_req_arrived = Arc::new(Notify::new());
        let first_req_arrived_bg = Arc::clone(&first_req_arrived);
        let upstream = tokio::spawn(async move {
            // Request 1: stall until client cancels.
            let (mut sock1, _) = listener.accept().await.unwrap();
            let mut buf = [0u8; 256];
            let _ = sock1.read(&mut buf).await;
            first_req_arrived_bg.notify_one();
            tokio::time::sleep(Duration::from_secs(5)).await;
            drop(sock1);
        });

        let client = Client::new(
            true,
            Some(format!("http://{addr}")),
            Some("test-token".into()),
            5_000,
        )
        .unwrap();
        let cache = Arc::new(AvatarCache::new(4, 4096, Duration::from_secs(60)));

        const TOK: &str = "tok_cancel_0123456789abcdef";
        // Leader starts and is cancelled mid-flight; waiter subscribes before cancellation.
        let leader_cache = Arc::clone(&cache);
        let leader_client = client.clone();
        let leader = tokio::spawn(async move {
            leader_cache.get_or_fetch(&leader_client, TOK, None).await
        });
        timeout(Duration::from_secs(2), first_req_arrived.notified())
            .await
            .expect("leader request must reach mock upstream");

        let waiter_cache = Arc::clone(&cache);
        let waiter_client = client.clone();
        let waiter = tokio::spawn(async move {
            waiter_cache.get_or_fetch(&waiter_client, TOK, None).await
        });
        tokio::time::sleep(Duration::from_millis(20)).await;

        // Abort leader -> Drop guard must remove in_flight and wake waiter with BadGateway.
        leader.abort();
        let _ = leader.await;
        let waiter_res = timeout(Duration::from_secs(1), waiter)
            .await
            .expect("waiter must not deadlock after leader cancellation")
            .unwrap();
        assert!(matches!(waiter_res, AvatarServeResult::BadGateway));
        assert!(
            !cache.state.lock().unwrap().in_flight.contains_key(TOK),
            "in_flight entry must be removed on Drop"
        );
        upstream.abort();

        // Subsequent request against a healthy upstream succeeds immediately.
        let listener2 = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr2 = listener2.local_addr().unwrap();
        let png = b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR";
        let upstream2 = tokio::spawn(async move {
            let (mut sock, _) = listener2.accept().await.unwrap();
            let mut buf = [0u8; 512];
            let _ = sock.read(&mut buf).await;
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: image/png\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                png.len()
            );
            sock.write_all(resp.as_bytes()).await.unwrap();
            sock.write_all(png).await.unwrap();
        });
        let client2 = Client::new(
            true,
            Some(format!("http://{addr2}")),
            Some("test-token".into()),
            2_000,
        )
        .unwrap();
        let recovered = timeout(
            Duration::from_secs(2),
            cache.get_or_fetch(&client2, TOK, None),
        )
        .await
        .expect("follow-up fetch must not hang");
        assert!(matches!(recovered, AvatarServeResult::Ok { .. }));
        let _ = upstream2.await;
    }

    #[test]
    fn negative_cache_sweeps_expired_and_enforces_capacity_cap() {
        let cache = AvatarCache::new(4, 4096, Duration::from_secs(60));
        assert_eq!(cache.max_negative_entries, 16);
        let now = Instant::now();
        let mut state = cache.state.lock().unwrap();
        // Insert an already-expired entry.
        state.negative.insert(
            "expired_tok".into(),
            NegativeEntry {
                status: 404,
                expires_at: now - Duration::from_secs(1),
            },
        );
        // Insert more than max_negative_entries distinct tokens with increasing timestamps.
        for i in 0..24u64 {
            cache.insert_negative(
                &mut state,
                format!("tok_{i}"),
                404,
                now + Duration::from_millis(i),
            );
        }
        assert!(!state.negative.contains_key("expired_tok"));
        assert_eq!(state.negative.len(), cache.max_negative_entries);
        // Earliest-expiring tokens (0..8) were evicted; latest 16 (8..24) remain.
        for i in 0..8u64 {
            assert!(!state.negative.contains_key(&format!("tok_{i}")));
        }
        for i in 8..24u64 {
            assert!(state.negative.contains_key(&format!("tok_{i}")));
        }
    }
}
