//! In-memory fixed-window rate limiting, shared by the instance server and
//! the discovery indexer. Single-process by design (see
//! docs/backend/ARCHITECTURE.md); counts reset on restart.

use std::{
    collections::HashMap,
    hash::Hash,
    net::IpAddr,
    time::{Duration, Instant},
};

/// Keys tracked per window. When full, new keys are refused until the window
/// resets: memory stays bounded (a few MB) even under a flood of addresses.
const MAX_KEYS: usize = 100_000;

/// Fixed-window counter per key.
pub struct FixedWindow<K> {
    limit: u32,
    window: Duration,
    started: Instant,
    counts: HashMap<K, u32>,
}

impl<K: Hash + Eq> FixedWindow<K> {
    pub fn new(limit: u32, window: Duration) -> Self {
        Self {
            limit,
            window,
            started: Instant::now(),
            counts: HashMap::new(),
        }
    }

    fn roll(&mut self) {
        if self.started.elapsed() >= self.window {
            self.started = Instant::now();
            self.counts.clear();
        }
    }

    /// Whether `key` is still under its limit, without counting anything.
    pub fn allows(&mut self, key: &K) -> bool {
        self.roll();
        self.counts.get(key).is_none_or(|count| *count < self.limit)
    }

    /// Counts one event for `key`. Returns `false`, counting nothing, when the
    /// key is at its limit or a new key would exceed `MAX_KEYS`.
    pub fn hit(&mut self, key: K) -> bool {
        self.roll();
        if !self.counts.contains_key(&key) && self.counts.len() >= MAX_KEYS {
            return false;
        }
        let count = self.counts.entry(key).or_default();
        if *count >= self.limit {
            return false;
        }
        *count += 1;
        true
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
        limiter.started -= WINDOW;
        assert!(limiter.hit("a"), "a new window starts fresh");
    }

    #[test]
    fn key_table_is_bounded() {
        let mut limiter = FixedWindow::new(1, WINDOW);
        for key in 0..MAX_KEYS {
            assert!(limiter.hit(key));
        }
        assert!(!limiter.hit(MAX_KEYS), "new keys refused when full");
        assert_eq!(limiter.counts.len(), MAX_KEYS);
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
