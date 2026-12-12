//! In-memory rate limits for credential checks. Single-process by design
//! (see docs/backend/ARCHITECTURE.md); counts reset on restart.
//!
//! There is deliberately no global cap: one would let a single attacker lock
//! every user out. CPU is protected instead by `try_hash_slot`, which bounds
//! concurrent password hashing.

use std::{
    hash::Hash,
    net::IpAddr,
    sync::{Mutex, OnceLock},
    time::Duration,
};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

use crate::rate_limit::{FixedWindow, client_bucket};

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

/// Public invite previews per client: like sign-in attempts, in a bucket of
/// their own so previews never use up a client's sign-in attempts.
pub fn allow_invite_preview(client: IpAddr) -> bool {
    static LIMITER: OnceLock<Mutex<FixedWindow<IpAddr>>> = OnceLock::new();
    with(&LIMITER, CLIENT_LIMIT, CLIENT_WINDOW, |limiter| {
        limiter.hit(client_bucket(client))
    })
}
