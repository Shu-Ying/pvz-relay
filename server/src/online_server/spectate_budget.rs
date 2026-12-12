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

pub(super) struct GlobalBudget {
    bucket: Bucket,
    waiting: BTreeSet<(bool, Instant, u64)>,
    active: BTreeMap<u64, (bool, Instant, Instant)>,
}

impl GlobalBudget {
    pub fn new(rate: u64, burst: usize, now: Instant) -> Self {
        Self {
            bucket: Bucket::new(rate, burst, now),
            waiting: BTreeSet::new(),
            active: BTreeMap::new(),
        }
    }

    fn remove(&mut self, id: u64) {
        if let Some((spectator, entered, _)) = self.active.remove(&id) {
            self.waiting.remove(&(spectator, entered, id));
        }
    }

    fn try_take(&mut self, id: u64, bytes: usize, now: Instant, spectator: bool) -> bool {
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
            true
        } else {
            false
        }
    }
}

pub(super) struct ViewerBudget {
    id: u64,
    local: Bucket,
    global: Option<Arc<Mutex<GlobalBudget>>>,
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
            global: (global.lock().unwrap().bucket.rate != 0).then_some(Arc::clone(&global)),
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
        let allowed = self.global.as_ref().is_none_or(|global| {
            global.lock().unwrap().try_take(self.id, bytes, now, self.spectator)
        });
        self.queued = !allowed;
        if allowed {
            self.local.take(bytes);
        }
        allowed
    }

    pub fn clear_wait(&mut self) {
        if self.queued {
            if let Some(global) = &self.global {
                global.lock().unwrap().remove(self.id);
            }
            self.queued = false;
        }
    }
}

impl Drop for ViewerBudget {
    fn drop(&mut self) {
        self.clear_wait();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
