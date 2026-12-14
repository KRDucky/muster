//! In-memory fixed-window rate limiting, shared by the instance server and
//! the discovery indexer. Single-process by design (see
//! docs/backend/ARCHITECTURE.md); counts reset on restart.

use std::{
    collections::HashMap,
    hash::Hash,
    net::IpAddr,
    sync::{Mutex, MutexGuard, OnceLock, PoisonError},
    time::{Duration, Instant},
};

/// Keys tracked at once. When full, new keys are refused until older
/// windows end: memory stays bounded (a few MB) even under a flood of
/// addresses.
const MAX_KEYS: usize = 100_000;

/// When the table is full, expired keys are swept at most this often, so a
/// flood of new keys costs one full scan per gap rather than one per request.
const FULL_SWEEP_GAP: Duration = Duration::from_secs(1);

/// Fixed-window counter per key. Each key's window starts at its first
/// event, so a key's count never resets partway through a burst because
/// some other key's window ended.
pub struct FixedWindow<K> {
    limit: u32,
    window: Duration,
    /// When expired keys were last dropped.
    swept: Instant,
    /// Per key: when its window started, and its count in it.
    counts: HashMap<K, (Instant, u32)>,
}

impl<K: Hash + Eq> FixedWindow<K> {
    /// Only through `Limiter`, which shares it safely.
    fn new(limit: u32, window: Duration) -> Self {
        Self {
            limit,
            window,
            swept: Instant::now(),
            counts: HashMap::new(),
        }
    }

    /// Drops keys whose window ended, at most once per window (or, when the
    /// table is full, once per `FULL_SWEEP_GAP`), so memory stays
    /// proportional to recent keys.
    fn sweep(&mut self, full: bool) {
        let every = if full {
            self.window.min(FULL_SWEEP_GAP)
        } else {
            self.window
        };
        if self.swept.elapsed() >= every {
            let window = self.window;
            self.counts
                .retain(|_, (started, _)| started.elapsed() < window);
            self.swept = Instant::now();
        }
    }

    /// The count of `key` in its current window.
    fn count(&self, key: &K) -> u32 {
        match self.counts.get(key) {
            Some((started, count)) if started.elapsed() < self.window => *count,
            _ => 0,
        }
    }

    /// Whether `key` is still under its limit, without counting anything.
    pub fn allows(&mut self, key: &K) -> bool {
        self.count(key) < self.limit
    }

    /// Counts one event for `key`. Returns `false`, counting nothing, when the
    /// key is at its limit or a new key would exceed `MAX_KEYS`.
    pub fn hit(&mut self, key: K) -> bool {
        self.take(key).is_some()
    }

    /// `hit`, returning when the window the event was counted in started:
    /// what `refund` needs.
    pub fn take(&mut self, key: K) -> Option<Instant> {
        self.sweep(false);
        if !self.counts.contains_key(&key) && self.counts.len() >= MAX_KEYS {
            self.sweep(true);
            if self.counts.len() >= MAX_KEYS {
                return None;
            }
        }
        let count = self.count(&key);
        if count >= self.limit {
            return None;
        }
        let window = self.window;
        let entry = self.counts.entry(key).or_insert((Instant::now(), 0));
        // Only an ended window restarts: a refund down to zero keeps it.
        if entry.0.elapsed() >= window {
            *entry = (Instant::now(), 0);
        }
        entry.1 += 1;
        Some(entry.0)
    }

    /// Takes back one event `take` counted for `key` in the window that
    /// started at `window`.
    pub fn refund(&mut self, key: &K, window: Instant) {
        if self.count(key) > 0
            && let Some((started, count)) = self.counts.get_mut(key)
            && *started == window
        {
            *count -= 1;
        }
    }
}

/// A `FixedWindow` shared by every request, made on first use: the one way
/// to hold one, as `static LIMITER: Limiter<Uuid> = Limiter::new(..)`.
/// A panic while it was locked leaves its counts valid, so a poisoned lock
/// is used rather than refusing (or panicking) until restart.
pub struct Limiter<K> {
    limit: u32,
    window: Duration,
    window_counts: OnceLock<Mutex<FixedWindow<K>>>,
}

impl<K: Hash + Eq> Limiter<K> {
    pub const fn new(limit: u32, window: Duration) -> Self {
        Self {
            limit,
            window,
            window_counts: OnceLock::new(),
        }
    }

    pub fn lock(&self) -> MutexGuard<'_, FixedWindow<K>> {
        self.window_counts
            .get_or_init(|| Mutex::new(FixedWindow::new(self.limit, self.window)))
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// Counts one event for `key`; `false`, counting nothing, at the limit.
    pub fn hit(&self, key: K) -> bool {
        self.lock().hit(key)
    }

    /// Whether `key` is still under the limit, counting nothing.
    pub fn allows(&self, key: &K) -> bool {
        self.lock().allows(key)
    }
}

/// Groups addresses the way they are allocated: one IPv4 address, or one
/// IPv6 /64, which a single subscriber normally controls entirely.
pub fn client_bucket(ip: IpAddr) -> IpAddr {
    match ip.to_canonical() {
        IpAddr::V6(v6) => {
            let mut octets = v6.octets();
            octets[8..].fill(0);
            IpAddr::from(octets)
        }
        v4 => v4,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WINDOW: Duration = Duration::from_secs(60);

    /// A refund takes back only an event of the window it was taken in:
    /// once that window has ended, the next window's count is left alone.
    #[test]
    fn a_refund_never_reaches_into_a_newer_window() {
        let mut limiter = FixedWindow::new(1, Duration::from_millis(50));
        let old = limiter.take(1).unwrap();
        std::thread::sleep(Duration::from_millis(60));
        let new = limiter.take(1).expect("a new window");
        assert_ne!(old, new);
        limiter.refund(&1, old);
        assert!(!limiter.hit(1), "the new window's event still counts");
        limiter.refund(&1, new);
        assert!(
            limiter.hit(1),
            "an event of the current window is given back"
        );
    }

    /// Refunding a key down to zero keeps its window: the next event counts
    /// in that same window, so the key is free again when it ends.
    #[test]
    fn a_refund_to_zero_keeps_the_window() {
        let mut limiter = FixedWindow::new(1, WINDOW);
        let window = limiter.take(1).unwrap();
        limiter.refund(&1, window);
        assert_eq!(limiter.take(1), Some(window), "counted in the same window");
        limiter.counts.get_mut(&1).unwrap().0 -= WINDOW;
        assert!(limiter.hit(1), "free again once that window ended");
    }

    /// A panic while a limiter is locked must not refuse (or panic) every
    /// later request: its counts are still used.
    #[test]
    fn a_poisoned_limiter_still_counts() {
        static LIMITER: Limiter<u32> = Limiter::new(2, WINDOW);
        assert!(LIMITER.hit(1));
        std::thread::spawn(|| {
            let _held = LIMITER.lock();
            panic!("poisoning the limiter");
        })
        .join()
        .unwrap_err();
        assert!(LIMITER.window_counts.get().unwrap().is_poisoned());
        assert!(LIMITER.allows(&1));
        assert!(LIMITER.hit(1));
        assert!(!LIMITER.hit(1), "the count from before the panic is kept");
        assert!(LIMITER.hit(2));
    }

    #[test]
    fn limit_and_window_reset() {
        let mut limiter = FixedWindow::new(3, WINDOW);
        for _ in 0..3 {
            assert!(limiter.allows(&"a"));
            assert!(limiter.hit("a"));
        }
        assert!(!limiter.allows(&"a"));
        assert!(!limiter.hit("a"));
        assert!(limiter.hit("b"), "keys are independent");
        limiter.counts.get_mut("a").unwrap().0 -= WINDOW;
        assert!(limiter.hit("a"), "a new window starts fresh");
        assert!(limiter.hit("a") && limiter.hit("a"));
        assert!(!limiter.hit("a"), "and is limited like the first");
    }

    #[test]
    fn each_key_has_its_own_window() {
        let mut limiter = FixedWindow::new(2, WINDOW);
        assert!(limiter.hit("a"));
        // An older key's window ending does not reset a newer key's count.
        limiter.counts.get_mut("a").unwrap().0 -= WINDOW / 2;
        assert!(limiter.hit("b"));
        assert!(limiter.hit("b"));
        limiter.counts.get_mut("a").unwrap().0 -= WINDOW / 2;
        limiter.swept -= WINDOW;
        assert!(!limiter.hit("b"), "b is still in its window");
        assert!(limiter.hit("a"), "a's window ended");
        assert!(!limiter.counts.is_empty());
    }

    #[test]
    fn key_table_is_bounded() {
        let mut limiter = FixedWindow::new(1, WINDOW);
        for key in 0..MAX_KEYS {
            assert!(limiter.hit(key));
        }
        assert!(!limiter.hit(MAX_KEYS), "new keys refused when full");
        assert_eq!(limiter.counts.len(), MAX_KEYS);
        for (started, _) in limiter.counts.values_mut() {
            *started -= WINDOW;
        }
        // A flood of new keys must not scan the full table on every miss.
        assert!(!limiter.hit(MAX_KEYS), "no second full scan within the gap");
        limiter.swept -= FULL_SWEEP_GAP;
        assert!(limiter.hit(MAX_KEYS), "ended windows make room");
        assert_eq!(limiter.counts.len(), 1);
    }

    #[test]
    fn ipv6_is_grouped_by_64_and_mapped_ipv4_is_ipv4() {
        let a: IpAddr = "2001:db8:1:2:aaaa::1".parse().unwrap();
        let b: IpAddr = "2001:db8:1:2:bbbb::2".parse().unwrap();
        let c: IpAddr = "2001:db8:1:3::1".parse().unwrap();
        assert_eq!(client_bucket(a), client_bucket(b));
        assert_ne!(client_bucket(a), client_bucket(c));
        let mapped: IpAddr = "::ffff:192.0.2.7".parse().unwrap();
        assert_eq!(
            client_bucket(mapped),
            "192.0.2.7".parse::<IpAddr>().unwrap()
        );
    }
}
