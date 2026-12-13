use std::{
    collections::{BTreeMap, BTreeSet},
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

pub(super) struct GlobalBudget {
    pairs: PairLoad,
    limits: [usize; 2],
    pub pair_rate: u64,
    spectators: Bucket,
    minimum_burst: usize,
    bucket: Bucket,
    waiting: BTreeSet<(bool, Instant, u64)>,
    active: BTreeMap<u64, (bool, Instant, Instant)>,
}

impl GlobalBudget {
    pub fn new(rate: u64, burst: usize, now: Instant) -> Self {
        Self {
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
        if spectator && !self.spectators.allows(bytes, now) {
            self.remove(id);
            return false;
        }
        while let Some(&(_, _, first)) = self.waiting.first() {
            if now.saturating_duration_since(self.active[&first].2) < Duration::from_millis(250) {
                break;
            }
            self.remove(first);
        }
        if let Some((_, _, last_poll)) = self.active.get_mut(&id) {
            *last_poll = now;
        } else {
            self.active.insert(id, (spectator, now, now));
            self.waiting.insert((spectator, now, id));
        }
        if self.waiting.first().is_some_and(|&(_, _, first)| first == id)
            && self.bucket.allows(bytes, now)
        {
            self.remove(id);
            self.bucket.take(bytes);
            if spectator { self.spectators.take(bytes); }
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
        if !self.spectator {
            self.global.lock().unwrap().pairs.seen.remove(&self.id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
            // 30 pairs at 10 kB plus spectators at 90 kB per tick.
            for id in 31..=33 {
                assert!(g.try_take(id, 30_000, at, true));
            }
            assert!(!g.try_take(34, 30_000, at, true));
        }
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
