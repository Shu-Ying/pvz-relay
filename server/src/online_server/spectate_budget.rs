use std::{
    collections::{VecDeque, BTreeMap, BTreeSet},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

const NANOS_PER_SECOND: u128 = 1_000_000_000;

pub(super) struct Bucket {
    rate: u64,
    capacity: u128,
    credit: u128,
    updated: Instant,
}

impl Bucket {
    pub fn new(rate: u64, burst: usize, now: Instant) -> Self {
        let capacity = burst as u128 * NANOS_PER_SECOND;
        Self {
            rate,
            capacity,
            credit: capacity,
            updated: now,
        }
    }

    pub fn allows(&mut self, bytes: usize, now: Instant) -> bool {
        if self.rate == 0 {
            return true;
        }
        let elapsed = now.saturating_duration_since(self.updated).as_nanos();
        self.credit = self.capacity.min(
            self.credit
                .saturating_add(elapsed.saturating_mul(self.rate.into())),
        );
        self.updated = self.updated.max(now);
        self.credit >= bytes as u128 * NANOS_PER_SECOND
    }

    pub fn take(&mut self, bytes: usize) {
        if self.rate != 0 {
            self.credit -= bytes as u128 * NANOS_PER_SECOND;
        }
    }
}

// Only P2 sockets that actually receive fresh, paired frames vote on upload cadence.
#[derive(Default)]
struct PairLoad {
    seen: BTreeMap<u64, Instant>,
    tier: usize,
    recovery: Option<Instant>,
}

impl PairLoad {
    fn adjust(&mut self, limits: [usize; 2], now: Instant) {
        let count = self.seen.len();
        let required = limits.iter().filter(|&&limit| count > limit).count();
        if required >= self.tier {
            self.tier = required;
            self.recovery = None;
        } else if count <= limits[self.tier - 1].saturating_sub(2) {
            let since = *self.recovery.get_or_insert(now);
            if now.saturating_duration_since(since) >= Duration::from_secs(10) {
                self.tier -= 1;
                self.recovery = None;
            }
        } else {
            self.recovery = None;
        }
    }
}

pub(super) fn spectator_intervals(max_fps: u32) -> [u16; 3] {
    let fps = max_fps.max(1) as f64;
    let base = (1000.0 / fps).round() as u16;
    // At <= 5 FPS the lower bound can exceed the cap. The separate FPS
    // ceiling still applies on the publisher, so never invert clamp bounds.
    let first = ((1000.0 / (fps * 0.75)).round() as u16)
        .clamp(base.saturating_add(1).min(200), 200);
    let second = ((1000.0 / (fps * 0.50)).round() as u16)
        .clamp(first.saturating_add(1).min(250), 250);
    [base, first, second]
}

pub(super) struct GlobalBudget {
    usage: VecDeque<(Instant, usize)>,
    soft_used_bytes: usize,
    hint_limit: u64,
    hint_tier: usize,
    intervals: [u16; 3],
    recovery: Option<Instant>,
    last_grant: BTreeMap<u64, Instant>,
    pairs: PairLoad,
    limits: [usize; 2],
    pub pair_rate: u64,
    spectators: Bucket,
    minimum_burst: usize,
    bucket: Bucket,
    waiting: BTreeSet<(bool, Option<Instant>, u64)>,
    active: BTreeMap<u64, (bool, Option<Instant>, Instant)>,
}

impl GlobalBudget {
    pub fn new(rate: u64, burst: usize, now: Instant) -> Self {
        Self {
            usage: VecDeque::new(),
            soft_used_bytes: 0,
            hint_limit: rate,
            hint_tier: 0,
            intervals: spectator_intervals(60),
            recovery: None,
            last_grant: BTreeMap::new(),
            pairs: PairLoad::default(),
            limits: [12, 30],
            pair_rate: 0,
            spectators: Bucket::new(0, burst, now),
            minimum_burst: burst,
            bucket: Bucket::new(rate, burst, now),
            waiting: BTreeSet::new(),
            active: BTreeMap::new(),
        }
    }

    pub fn configure(&mut self, settings: &super::Settings, now: Instant) {
        self.limits = settings.pair_thresholds;
        self.pair_rate = settings.coop_pair_rate.unwrap_or(0);
        self.hint_limit = match settings.spectator_soft_rate {
            0 => settings.frame_budget_rate,
            rate => rate,
        };
        if let Some(limits) = settings.spectate {
            self.intervals = spectator_intervals(limits.publisher_fps);
            self.minimum_burst = (limits.max_frame_bytes() + super::spectate::FRAME_HEADER)
                .max(if settings.coop_pair_rate.is_some() { crate::coop::MAX_FRAME + 4 } else { 0 });
        }
        let soft = if settings.frame_budget_rate == 0 { 0 } else { settings.spectator_soft_rate };
        // Aligned 8 ms timers can deliver a whole 30 Hz cohort in a single wake.
        // A one-frame burst for the entire server would strand most of its credit.
        for (bucket, rate) in [(&mut self.bucket, settings.frame_budget_rate), (&mut self.spectators, soft)] {
            let burst = self.minimum_burst.max((rate / 30).min(4_000_000) as usize);
            if bucket.rate != rate || bucket.capacity != burst as u128 * NANOS_PER_SECOND {
                *bucket = Bucket::new(rate, burst, now);
            }
        }
        self.pairs.adjust(self.limits, now);
    }

    pub fn active_pair(&mut self, id: u64, now: Instant) {
        if self.pairs.seen.insert(id, now).is_none() {
            self.pairs.adjust(self.limits, now);
        }
    }

    pub fn sweep_pairs(&mut self, now: Instant) {
        self.pairs.seen.retain(|_, last| now.saturating_duration_since(*last) < Duration::from_secs(1));
        self.pairs.adjust(self.limits, now);
    }

    pub fn spacing(&self) -> u16 {
        [17, 33, 50][self.pairs.tier]
    }

    pub fn max_packet_bytes(&self, spectator: bool) -> usize {
        let mut cap = usize::MAX;
        if self.bucket.rate != 0 {
            cap = cap.min((self.bucket.capacity / NANOS_PER_SECOND) as usize);
        }
        if spectator && self.spectators.rate != 0 {
            cap = cap.min((self.spectators.capacity / NANOS_PER_SECOND) as usize);
        }
        cap
    }

    // Account completed writes, not reservations or superseded frames.
    pub fn delivered(&mut self, bytes: usize, now: Instant) {
        self.usage.push_back((now, bytes));
        self.soft_used_bytes += bytes;
    }

    pub fn spectator_spacing(&mut self, now: Instant) -> u16 {
        while self.usage.front().is_some_and(|&(at, _)| now.saturating_duration_since(at) >= Duration::from_secs(1)) {
            self.soft_used_bytes -= self.usage.pop_front().unwrap().1;
        }
        let limit = self.hint_limit;
        if limit == 0 {
            self.hint_tier = 0;
            self.recovery = None;
            return self.intervals[0];
        }
        let util = self.soft_used_bytes as f64 / limit as f64;
        let needed = if util >= 0.95 { 2 } else if util >= 0.85 { 1 } else { 0 };
        if needed > self.hint_tier {
            self.hint_tier = needed;
            self.recovery = None;
        } else if (self.hint_tier == 2 && util <= 0.80) || (self.hint_tier == 1 && util <= 0.70) {
            if now.saturating_duration_since(*self.recovery.get_or_insert(now)) >= Duration::from_secs(10) {
                self.hint_tier -= 1;
                self.recovery = Some(now);
            }
        } else {
            self.recovery = None;
        }
        self.intervals[self.hint_tier]
    }

    fn remove(&mut self, id: u64) {
        if let Some((spectator, entered, _)) = self.active.remove(&id) {
            self.waiting.remove(&(spectator, entered, id));
        }
    }

    fn try_take(&mut self, id: u64, bytes: usize, now: Instant, spectator: bool) -> bool {
        if self.bucket.rate == 0 {
            self.remove(id);
            return true;
        }
        while let Some(&(_, _, first)) = self.waiting.first() {
            let (ordinary, _, last_poll) = self.active[&first];
            let expiry = Duration::from_millis(if ordinary { 80 } else { 250 });
            if now.saturating_duration_since(last_poll) < expiry {
                break;
            }
            self.remove(first);
        }
        if let Some((_, _, last_poll)) = self.active.get_mut(&id) {
            *last_poll = now;
        } else {
            let rank = if spectator { self.last_grant.get(&id).copied() } else { Some(now) };
            self.active.insert(id, (spectator, rank, now));
            self.waiting.insert((spectator, rank, id));
        }
        if self.waiting.first().is_some_and(|&(_, _, first)| first == id)
            && (!spectator || self.spectators.allows(bytes, now))
            && self.bucket.allows(bytes, now)
        {
            self.remove(id);
            self.bucket.take(bytes);
            if spectator {
                self.last_grant.insert(id, now);
                self.spectators.take(bytes);
            }
            true
        } else {
            false
        }
    }
}

pub(super) struct ViewerBudget {
    id: u64,
    local: Bucket,
    global: Arc<Mutex<GlobalBudget>>,
    queued: bool,
    spectator: bool,
}

impl ViewerBudget {
    pub fn new(
        id: u64,
        rate: u64,
        burst: usize,
        global: Arc<Mutex<GlobalBudget>>,
        now: Instant,
    ) -> Self {
        Self {
            id,
            local: Bucket::new(rate, burst, now),
            global,
            queued: false,
            spectator: true,
        }
    }

    pub fn coop(id: u64, rate: u64, burst: usize, global: Arc<Mutex<GlobalBudget>>, now: Instant) -> Self {
        let mut budget = Self::new(id, rate, burst, global, now);
        budget.spectator = false;
        budget
    }

    pub fn try_take(&mut self, bytes: usize, now: Instant) -> bool {
        if !self.local.allows(bytes, now) {
            self.clear_wait();
            return false;
        }
        let allowed = self.global.lock().unwrap().try_take(self.id, bytes, now, self.spectator);
        self.queued = !allowed;
        if allowed {
            self.local.take(bytes);
        }
        allowed
    }

    pub fn reconfigure(&mut self, rate: u64, burst: usize) {
        self.clear_wait();
        self.local = Bucket::new(rate, burst, Instant::now());
    }

    pub fn clear_wait(&mut self) {
        if self.queued {
            self.global.lock().unwrap().remove(self.id);
            self.queued = false;
        }
    }
}

impl Drop for ViewerBudget {
    fn drop(&mut self) {
        self.clear_wait();
        if self.spectator {
            self.global.lock().unwrap().last_grant.remove(&self.id);
        } else {
            self.global.lock().unwrap().pairs.seen.remove(&self.id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spectator_hysteresis_and_expiry() {
        let t = Instant::now();
        let mut g = GlobalBudget::new(1000, 100, t);
        assert_eq!(g.spectator_spacing(t), 17);
        g.delivered(850, t);
        assert_eq!(g.spectator_spacing(t), 22);
        g.delivered(100, t);
        assert_eq!(g.spectator_spacing(t), 33);
        for (s, expected) in [(1,33),(10,33),(11,22),(20,22),(21,17)] {
            assert_eq!(g.spectator_spacing(t + Duration::from_secs(s)), expected);
        }
        assert!(g.try_take(1, 100, t, true));
        assert!(!g.try_take(2, 100, t, true));
        assert!(!g.try_take(3, 1, t + Duration::from_millis(79), true));
        assert!(g.try_take(3, 1, t + Duration::from_millis(80), true));
    }

    #[test]
    fn soft_pressure_tracks_live_fps_and_recovers_one_tier_per_ten_seconds() {
        let config = |fps| super::super::Settings::parse(format!(
            r#"{{"spectate_enabled":true,"spectate_soft_bytes_per_sec":100000,"spectate_publish_max_fps":{fps}}}"#
        ).as_bytes()).unwrap();
        let t = Instant::now();
        for (fps, [base, first, second]) in [(60, [17, 22, 33]), (30, [33, 44, 67])] {
            let mut g = GlobalBudget::new(0, 100, t);
            g.configure(&config(fps), t);
            assert_eq!(g.spectator_spacing(t), base);
            g.delivered(85_000, t);
            assert_eq!(g.spectator_spacing(t), first);
            g.delivered(10_000, t);
            assert_eq!(g.spectator_spacing(t), second);
            for s in 1..=21 {
                let at = t + Duration::from_secs(s);
                g.delivered(if s <= 11 { 80_000 } else { 70_000 }, at);
                let expected = if s < 11 { second } else if s < 21 { first } else { base };
                assert_eq!(g.spectator_spacing(at), expected);
            }
        }
        let mut g = GlobalBudget::new(0, 100, t);
        g.configure(&config(60), t);
        g.delivered(95_000, t);
        assert_eq!(g.spectator_spacing(t), 33);
        let start = t + Duration::from_secs(1);
        assert_eq!(g.spectator_spacing(start), 33);
        g.configure(&config(30), start + Duration::from_secs(5));
        assert_eq!(g.spectator_spacing(start + Duration::from_secs(5)), 67);
        assert_eq!(g.spectator_spacing(start + Duration::from_secs(10)), 44);
        assert_eq!(spectator_intervals(0), [1000, 200, 250]);
    }

    #[test]
    fn soft_hint_works_without_global_bucket() {
        let t = Instant::now();
        let mut g = GlobalBudget::new(0, 100, t);
        let settings = super::super::Settings::parse(br#"{"spectate_soft_bytes_per_sec":100000}"#).unwrap();
        g.configure(&settings, t);
        g.delivered(95000, t);
        assert_eq!(g.spectator_spacing(t), 33);
        g.configure(&super::super::Settings::parse(b"{}").unwrap(), t);
        assert_eq!(g.spectator_spacing(t), 17);
    }

    #[test]
    fn last_grant_precedes_retry_order() {
        let now = Instant::now();
        let at = |ms| now + Duration::from_millis(ms);
        let mut g = GlobalBudget::new(1000, 10, now);
        assert!(g.try_take(9, 10, at(0), true));
        assert!(g.try_take(1, 10, at(10), true));
        assert!(!g.try_take(1, 10, at(11), true));
        assert!(!g.try_take(9, 10, at(12), true));
        assert!(!g.try_take(1, 10, at(20), true));
        assert!(g.try_take(9, 10, at(20), true));
        assert!(g.try_take(1, 10, at(30), true));
    }

    #[test]
    fn production_cohort_fits_and_can_revert_to_unlimited() {
        let settings = super::super::Settings::parse(include_bytes!("../../../deploy/pvz-relay-server.json")).unwrap();
        let now = Instant::now();
        let mut g = GlobalBudget::new(0, crate::coop::MAX_FRAME + 4, now);
        g.configure(&settings, now);
        assert_eq!(g.pair_rate, 500_000);
        for tick in 0..300 {
            let at = now + Duration::from_millis(33 * tick);
            for id in 1..=30 {
                g.active_pair(id, at);
                assert!(g.try_take(id, 10_000, at, false));
            }
            // 344 kB / 33 ms fits 85 Mbps. Each viewer also stays below 350 kB/s.
            for id in 31..=34 {
                assert!(g.try_take(id, 11_000, at, true));
            }
        }
        assert!(!g.try_take(35, 30_000, now + Duration::from_millis(33 * 299), true));
        assert_eq!(g.spacing(), 33);
        g.configure(&super::super::Settings::parse(b"{}").unwrap(), now);
        assert_eq!(g.pair_rate, 0);
        for _ in 0..100 { assert!(g.try_take(34, 30_000, now, true)); }
    }

    #[test]
    fn pair_load_hysteresis_and_reservation() {
        let now = Instant::now();
        let mut g = GlobalBudget::new(1000, 100, now);
        for id in 1..=12 { g.active_pair(id, now); }
        assert_eq!(g.spacing(), 17);
        g.active_pair(13, now);
        assert_eq!(g.spacing(), 33);
        for id in 14..=31 { g.active_pair(id, now); }
        assert_eq!(g.spacing(), 50);
        g.pairs.seen.retain(|&id, _| id <= 29);
        g.pairs.adjust(g.limits, now);
        assert!(g.pairs.recovery.is_none());
        g.pairs.seen.remove(&29);
        g.pairs.adjust(g.limits, now);
        g.pairs.adjust(g.limits, now + Duration::from_secs(9));
        assert_eq!(g.spacing(), 50);
        g.pairs.adjust(g.limits, now + Duration::from_secs(10));
        assert_eq!(g.spacing(), 33);
        g.sweep_pairs(now + Duration::from_secs(11));
        g.sweep_pairs(now + Duration::from_secs(21));
        assert_eq!(g.spacing(), 17);
        g.spectators.rate = 100;
        assert!(g.try_take(1, 100, now, true));
        let refill = now + Duration::from_millis(100);
        assert!(!g.try_take(1, 100, refill, true));
        assert!(g.try_take(2, 100, refill, false));
    }

    #[test]
    fn waiting_viewers_across_rooms_take_turns_using_global_credit() {
        let now = Instant::now();
        let global = Arc::new(Mutex::new(GlobalBudget::new(1000, 100, now)));
        let mut first = ViewerBudget::new(1, 2000, 100, global.clone(), now);
        let mut second = ViewerBudget::new(2, 2000, 100, global, now);
        assert!(first.try_take(100, now));
        assert!(!second.try_take(100, now));
        assert!(!second.try_take(100, now + Duration::from_millis(60)));
        let refill = now + Duration::from_millis(100);
        assert!(!first.try_take(100, refill));
        assert!(second.try_take(100, refill));
        assert!(first.try_take(100, refill + Duration::from_millis(100)));
    }

    #[test]
    fn co_op_frames_take_shared_credit_before_waiting_spectators() {
        let now = Instant::now();
        let global = Arc::new(Mutex::new(GlobalBudget::new(1024 * 1024, 1024, now)));
        let mut spectator = ViewerBudget::new(1, 1024 * 1024, 1024, global.clone(), now);
        let mut partner = ViewerBudget::coop(2, 96 * 1024, 1024, global, now);
        assert!(spectator.try_take(1024, now));
        assert!(!spectator.try_take(1024, now + Duration::from_micros(10)));
        assert!(!partner.try_take(1024, now + Duration::from_micros(20)));
        let refunded = now + Duration::from_millis(1);
        assert!(!spectator.try_take(1024, refunded));
        assert!(partner.try_take(1024, refunded));
        assert!(spectator.try_take(1024, refunded + Duration::from_millis(1)));
    }

    #[test]
    fn zero_budget_does_not_consume_credit_or_queue_viewers() {
        let now = Instant::now();
        let global = Arc::new(Mutex::new(GlobalBudget::new(0, 100, now)));
        let mut spectator = ViewerBudget::new(1, 0, 100, global.clone(), now);
        let mut partner = ViewerBudget::coop(2, 0, 100, global.clone(), now);
        for _ in 0..60 {
            assert!(spectator.try_take(32956, now));
            assert!(partner.try_take(32956, now));
        }
        assert!(global.lock().unwrap().waiting.is_empty());
    }

    #[test]
    fn one_viewer_never_borrows_from_a_faster_global_bucket() {
        let now = Instant::now();
        let global = Arc::new(Mutex::new(GlobalBudget::new(10000, 100, now)));
        let mut viewer = ViewerBudget::new(1, 1000, 100, global, now);
        assert!(viewer.try_take(100, now));
        assert!(!viewer.try_take(100, now + Duration::from_millis(99)));
        assert!(viewer.try_take(100, now + Duration::from_millis(100)));
    }
}
