use super::Rooms;
use crate::stats::{CategoryFilter, Endpoint, ModeFilter, Query};
use ring::{
    digest::{SHA256, digest},
    hmac,
};
use std::{
    collections::HashMap,
    net::IpAddr,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use subtle::ConstantTimeEq;

pub(super) struct Gate {
    token: Option<ring::digest::Digest>,
    auth_window: Mutex<Window>,
    unauth_window: Mutex<Window>,
}
struct Window {
    start: Instant,
    key: hmac::Key,
    counts: HashMap<[u8; 32], u8>,
}
impl Window {
    fn new() -> Self {
        Self {
            start: Instant::now(),
            key: hmac::Key::new(hmac::HMAC_SHA256, &rand::random::<[u8; 32]>()),
            counts: HashMap::new(),
        }
    }
    fn allow(&mut self, ip: IpAddr) -> bool {
        if self.start.elapsed() >= Duration::from_secs(60) {
            *self = Self::new();
        }
        let tag = match ip.to_canonical() {
            IpAddr::V4(a) => hmac::sign(&self.key, &a.octets()),
            IpAddr::V6(a) => hmac::sign(&self.key, &a.octets()[..8]),
        };
        let mut key = [0; 32];
        key.copy_from_slice(tag.as_ref());
        if self.counts.len() >= 8192 && !self.counts.contains_key(&key) {
            return false;
        }
        let n = self.counts.entry(key).or_default();
        if *n >= 60 {
            return false;
        }
        *n += 1;
        true
    }
}
impl Gate {
    pub fn new(token: &[u8]) -> Self {
        Self {
            token: (!token.is_empty()).then(|| digest(&SHA256, token)),
            auth_window: Mutex::new(Window::new()),
            unauth_window: Mutex::new(Window::new()),
        }
    }
    fn check(&self, ip: IpAddr, headers: &[u8]) -> Result<Query, &'static str> {
        let mut fields = [httparse::EMPTY_HEADER; 64];
        let mut req = httparse::Request::new(&mut fields);
        if !req.parse(headers).map_err(|_| BAD)?.is_complete() {
            return Err(BAD);
        }
        if let Some(expected) = &self.token {
            let mut tokens = req
                .headers
                .iter()
                .filter(|h| h.name.eq_ignore_ascii_case("X-Stats-Token"));
            let valid = tokens.next().is_some_and(|h| {
                tokens.next().is_none()
                    && bool::from(expected.as_ref().ct_eq(digest(&SHA256, h.value).as_ref()))
            });
            if !valid {
                if !self.unauth_window.lock().map_err(|_| BUSY)?.allow(ip) {
                    return Err("429 Too Many Requests");
                }
                return Err("401 Unauthorized");
            }
            if !self.auth_window.lock().map_err(|_| BUSY)?.allow(ip) {
                return Err("429 Too Many Requests");
            }
        } else if !self.unauth_window.lock().map_err(|_| BUSY)?.allow(ip) {
            return Err("429 Too Many Requests");
        }
        if req.method != Some("GET") {
            return Err("405 Method Not Allowed");
        }
        parse(req.path.ok_or(BAD)?)
    }
}
const BAD: &str = "400 Bad Request";
const BUSY: &str = "503 Service Unavailable";
fn parse(target: &str) -> Result<Query, &'static str> {
    let (path, raw) = target.split_once('?').unwrap_or((target, ""));
    let endpoint = match path {
        "/api/stats/overview" => Endpoint::Overview,
        "/api/stats/levels" => Endpoint::Levels,
        "/api/stats/hexes" => Endpoint::Hexes,
        "/api/stats/meta" => Endpoint::Meta,
        _ => return Err("404 Not Found"),
    };
    let mut q = Query {
        endpoint,
        days: Some(7),
        current: true,
        min: 10,
        mode: ModeFilter::Race,
        category: CategoryFilter::All,
    };
    let mut seen = 0;
    for pair in raw.split('&').filter(|p| !p.is_empty()) {
        let (k, v) = pair.split_once('=').ok_or(BAD)?;
        let flag = match k {
            "days" => {
                q.days = match v {
                    "7" => Some(7),
                    "30" => Some(30),
                    "all" => None,
                    _ => return Err(BAD),
                };
                1
            }
            "config" => {
                q.current = match v {
                    "current" => true,
                    "all" => false,
                    _ => return Err(BAD),
                };
                2
            }
            "min_offers" if endpoint == Endpoint::Hexes => {
                q.min = v
                    .parse()
                    .ok()
                    .filter(|n| (1..=10000).contains(n))
                    .ok_or(BAD)?;
                4
            }
            "mode" if endpoint != Endpoint::Meta => {
                q.mode = match v {
                    "race" => ModeFilter::Race,
                    "relay" => ModeFilter::Relay,
                    "coop" => ModeFilter::Coop,
                    "score" => ModeFilter::Score,
                    "all" => ModeFilter::All,
                    _ => return Err(BAD),
                };
                8
            }
            "category" if endpoint == Endpoint::Levels => {
                q.category = match v {
                    "all" => CategoryFilter::All,
                    "classic" => CategoryFilter::Classic,
                    "expansion" => CategoryFilter::Expansion,
                    _ => return Err(BAD),
                };
                16
            }
            _ => return Err(BAD),
        };
        if seen & flag != 0 {
            return Err(BAD);
        }
        seen |= flag;
    }
    if endpoint == Endpoint::Meta {
        q.days = None;
        q.current = true;
    }
    Ok(q)
}
pub(super) async fn handle(
    rooms: &Rooms,
    ip: IpAddr,
    headers: &[u8],
) -> Result<Arc<str>, &'static str> {
    let q = rooms.gate.check(ip, headers)?;
    let service = rooms.stats.as_ref().ok_or(BUSY)?;
    let hash = if q.current {
        rooms.config.current_hash()
    } else {
        String::new()
    };
    service.query(q, hash).await.ok_or(BUSY)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn access_and_query_contract() {
        let gate = Gate::new(b"token");
        let ip = IpAddr::from([127, 0, 0, 1]);
        let check = |method: &str, token: &str| {
            gate.check(
                ip,
                format!("{method} /api/stats/overview HTTP/1.1\r\nx-stats-token: {token}\r\n\r\n")
                    .as_bytes(),
            )
        };
        assert_eq!(check("GET", "bad"), Err("401 Unauthorized"));
        assert_eq!(check("POST", "token"), Err("405 Method Not Allowed"));
        for _ in 1..60 {
            assert!(check("GET", "token").is_ok());
        }
        assert_eq!(check("GET", "token"), Err("429 Too Many Requests"));
        let separate = Gate::new(b"token");
        for _ in 0..60 {
            assert_eq!(
                separate.check(ip, b"GET /api/stats/overview HTTP/1.1\r\nx-stats-token: bad\r\n\r\n"),
                Err("401 Unauthorized")
            );
        }
        assert_eq!(
            separate.check(ip, b"GET /api/stats/overview HTTP/1.1\r\nx-stats-token: bad\r\n\r\n"),
            Err("429 Too Many Requests")
        );
        assert!(
            separate
                .check(ip, b"GET /api/stats/overview HTTP/1.1\r\nx-stats-token: token\r\n\r\n")
                .is_ok()
        );
        assert!(
            Gate::new(b"")
                .check(ip, b"GET /api/stats/meta HTTP/1.1\r\n\r\n")
                .is_ok()
        );
        for p in [
            "overview?days=0",
            "levels?config=bad",
            "overview?days=7&days=7",
            "hexes?min_offers=0",
            "meta?match_id=x",
            "levels?category=bad",
            "levels?category=classic&category=expansion",
            "overview?category=classic",
            "hexes?category=expansion",
            "meta?category=all",
            "levels?mode=invalid",
            "download",
            "matches",
        ] {
            assert!(parse(&format!("/api/stats/{p}")).is_err(), "expected error for {p}");
        }
        assert_eq!(
            parse("/api/stats/hexes?days=all&config=all&min_offers=2").unwrap(),
            Query {
                endpoint: Endpoint::Hexes,
                days: None,
                current: false,
                min: 2,
                mode: ModeFilter::Race,
                category: CategoryFilter::All,
            }
        );
        assert_eq!(
            parse("/api/stats/overview?mode=score").unwrap().mode,
            ModeFilter::Score
        );
        assert_eq!(
            parse("/api/stats/overview?mode=relay").unwrap().mode,
            ModeFilter::Relay
        );
        assert_eq!(
            parse("/api/stats/overview?mode=coop").unwrap().mode,
            ModeFilter::Coop
        );
        assert_eq!(
            parse("/api/stats/levels?mode=all").unwrap().mode,
            ModeFilter::All
        );
        let q_cls = parse("/api/stats/levels?mode=relay&category=classic").unwrap();
        assert_eq!(q_cls.mode, ModeFilter::Relay);
        assert_eq!(q_cls.category, CategoryFilter::Classic);
        let q_exp = parse("/api/stats/levels?mode=coop&category=expansion").unwrap();
        assert_eq!(q_exp.mode, ModeFilter::Coop);
        assert_eq!(q_exp.category, CategoryFilter::Expansion);
        assert_eq!(
            parse("/api/stats/levels?category=all").unwrap().category,
            CategoryFilter::All
        );
    }
}
