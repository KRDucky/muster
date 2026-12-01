use std::{
    collections::HashMap,
    net::IpAddr,
    sync::{Mutex, OnceLock},
    time::{Duration, Instant},
};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

const WINDOW: Duration = Duration::from_secs(60);
const PER_IP_LIMIT: u32 = 10;
const GLOBAL_LIMIT: u32 = 120;
const MAX_PEERS: usize = 4096;

pub struct LoginLimits {
    window: Instant,
    total: u32,
    peers: HashMap<IpAddr, u32>,
}

impl Default for LoginLimits {
    fn default() -> Self {
        Self {
            window: Instant::now(),
            total: 0,
            peers: HashMap::new(),
        }
    }
}

impl LoginLimits {
    pub fn allow(&mut self, peer: IpAddr) -> bool {
        if self.window.elapsed() >= WINDOW {
            *self = Self::default();
        }
        if self.total >= GLOBAL_LIMIT {
            return false;
        }
        if !self.peers.contains_key(&peer) && self.peers.len() >= MAX_PEERS {
            return false;
        }
        let attempts = self.peers.entry(peer).or_default();
        if *attempts >= PER_IP_LIMIT {
            return false;
        }
        *attempts += 1;
        self.total += 1;
        true
    }
}

pub fn allow_login(peer: IpAddr) -> bool {
    static LIMITS: OnceLock<Mutex<LoginLimits>> = OnceLock::new();
    LIMITS
        .get_or_init(|| Mutex::new(LoginLimits::default()))
        .lock()
        .is_ok_and(|mut limits| limits.allow(peer))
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
    fn peer_limit_and_window_reset() {
        let mut limits = LoginLimits::default();
        let peer = "127.0.0.1".parse().unwrap();
        for _ in 0..PER_IP_LIMIT {
            assert!(limits.allow(peer));
        }
        assert!(!limits.allow(peer));
        limits.window -= WINDOW;
        assert!(limits.allow(peer));
    }

    #[test]
    fn global_limit() {
        let mut limits = LoginLimits::default();
        for index in 0..GLOBAL_LIMIT {
            let peer = IpAddr::from([192, 0, 2, index as u8]);
            assert!(limits.allow(peer));
        }
        assert!(!limits.allow(IpAddr::from([192, 0, 2, 250])));
    }
}
