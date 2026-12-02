//! In-memory rate limits for credential checks. Single-process by design
//! (see docs/backend/ARCHITECTURE.md); counts reset on restart.
//!
//! There is deliberately no global cap: one would let a single attacker lock
//! every user out. CPU is protected instead by `try_hash_slot`, which bounds
//! concurrent password hashing.

use std::{
    collections::HashMap,
    hash::Hash,
    net::IpAddr,
    sync::{Mutex, OnceLock},
    time::{Duration, Instant},
};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

/// Credential attempts per client per minute (login and password change).
const CLIENT_LIMIT: u32 = 10;
const CLIENT_WINDOW: Duration = Duration::from_secs(60);

/// Failed credential checks per account per 15 minutes, whatever the client.
/// Slows credential stuffing spread across many addresses. A third party can
/// use it to delay one account's sign-in for at most a window; that is the
/// accepted trade-off against unbounded guessing.
const ACCOUNT_FAILURE_LIMIT: u32 = 20;
const ACCOUNT_WINDOW: Duration = Duration::from_secs(15 * 60);

/// Self-service registrations per client per hour. Each one costs a password
/// hash and creates a row, so the budget is small.
const REGISTRATION_LIMIT: u32 = 5;
const REGISTRATION_WINDOW: Duration = Duration::from_secs(60 * 60);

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

fn with<K>(
    lock: &'static OnceLock<Mutex<FixedWindow<K>>>,
    limit: u32,
    window: Duration,
    f: impl FnOnce(&mut FixedWindow<K>) -> bool,
) -> bool
where
    K: Hash + Eq + Send + 'static,
{
    lock.get_or_init(|| Mutex::new(FixedWindow::new(limit, window)))
        .lock()
        .is_ok_and(|mut limiter| f(&mut limiter))
}

/// Counts one credential attempt from `client`; `false` means refuse it.
pub fn allow_credential_attempt(client: IpAddr) -> bool {
    static LIMITER: OnceLock<Mutex<FixedWindow<IpAddr>>> = OnceLock::new();
    with(&LIMITER, CLIENT_LIMIT, CLIENT_WINDOW, |limiter| {
        limiter.hit(client_bucket(client))
    })
}

/// Counts one registration attempt from `client`; `false` means refuse it.
pub fn allow_registration(client: IpAddr) -> bool {
    static LIMITER: OnceLock<Mutex<FixedWindow<IpAddr>>> = OnceLock::new();
    with(
        &LIMITER,
        REGISTRATION_LIMIT,
        REGISTRATION_WINDOW,
        |limiter| limiter.hit(client_bucket(client)),
    )
}

static ACCOUNT_FAILURES: OnceLock<Mutex<FixedWindow<String>>> = OnceLock::new();

/// Whether `account` (a normalized username) may attempt another credential check.
pub fn account_may_attempt(account: &str) -> bool {
    with(
        &ACCOUNT_FAILURES,
        ACCOUNT_FAILURE_LIMIT,
        ACCOUNT_WINDOW,
        |limiter| limiter.allows(&account.to_owned()),
    )
}

/// Records a failed credential check against `account`.
pub fn record_account_failure(account: &str) {
    with(
        &ACCOUNT_FAILURES,
        ACCOUNT_FAILURE_LIMIT,
        ACCOUNT_WINDOW,
        |limiter| limiter.hit(account.to_owned()),
    );
}

pub fn try_hash_slot() -> Option<OwnedSemaphorePermit> {
    static SLOTS: OnceLock<std::sync::Arc<Semaphore>> = OnceLock::new();
    SLOTS
        .get_or_init(|| std::sync::Arc::new(Semaphore::new(4)))
        .clone()
        .try_acquire_owned()
        .ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn limit_and_window_reset() {
        let mut limiter = FixedWindow::new(3, CLIENT_WINDOW);
        for _ in 0..3 {
            assert!(limiter.allows(&"a"));
            assert!(limiter.hit("a"));
        }
        assert!(!limiter.allows(&"a"));
        assert!(!limiter.hit("a"));
        assert!(limiter.hit("b"), "keys are independent");
        limiter.started -= CLIENT_WINDOW;
        assert!(limiter.hit("a"), "a new window starts fresh");
    }

    #[test]
    fn key_table_is_bounded() {
        let mut limiter = FixedWindow::new(1, CLIENT_WINDOW);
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
