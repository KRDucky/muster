//! In-memory rate limits for credential checks. Single-process by design
//! (see docs/backend/ARCHITECTURE.md); counts reset on restart.
//!
//! There is deliberately no global cap: one would let a single attacker lock
//! every user out. CPU is protected instead by `try_hash_slot`, which bounds
//! concurrent password hashing.

use std::{
    net::IpAddr,
    sync::OnceLock,
    time::{Duration, Instant},
};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

use crate::rate_limit::{Limiter, client_bucket};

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

/// Counts one credential attempt from `client`; `false` means refuse it.
pub fn allow_credential_attempt(client: IpAddr) -> bool {
    static LIMITER: Limiter<IpAddr> = Limiter::new(CLIENT_LIMIT, CLIENT_WINDOW);
    LIMITER.hit(client_bucket(client))
}

/// Counts one registration attempt from `client`; `false` means refuse it.
pub fn allow_registration(client: IpAddr) -> bool {
    static LIMITER: Limiter<IpAddr> = Limiter::new(REGISTRATION_LIMIT, REGISTRATION_WINDOW);
    LIMITER.hit(client_bucket(client))
}

static ACCOUNT_FAILURES: Limiter<String> = Limiter::new(ACCOUNT_FAILURE_LIMIT, ACCOUNT_WINDOW);

/// One credential check against an account (a normalized username),
/// counted as a failure before the password or code is checked, so checks
/// in flight at once can never pass the limit. Only `passed` gives the
/// count back: a check that ends any other way (a failure, an error, a
/// panic) stays counted.
#[must_use]
pub struct AccountAttempt {
    account: String,
    window: Instant,
}

/// Starts a credential check against `account`; `None` means refuse it.
pub fn account_attempt(account: &str) -> Option<AccountAttempt> {
    // One count per account however its name is typed.
    let account = account.to_ascii_lowercase();
    let window = ACCOUNT_FAILURES.take(account.clone())?;
    Some(AccountAttempt { account, window })
}

impl AccountAttempt {
    /// The check passed: its count is given back.
    pub fn passed(self) {
        ACCOUNT_FAILURES.refund(&self.account, self.window);
    }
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
    static LIMITER: Limiter<IpAddr> = Limiter::new(CLIENT_LIMIT, CLIENT_WINDOW);
    LIMITER.hit(client_bucket(client))
}

#[cfg(test)]
mod account_tests {
    use super::*;

    /// Checks in flight at once must not pass the account's failure limit:
    /// each one counts before its password or code is checked.
    #[test]
    fn parallel_checks_never_pass_the_account_limit() {
        let account = "parallel-checks-test";
        let in_flight: Vec<_> = (0..25).filter_map(|_| account_attempt(account)).collect();
        let passed = in_flight.len();
        assert!(
            passed <= ACCOUNT_FAILURE_LIMIT as usize,
            "{passed} checks passed"
        );
        drop(in_flight);
        assert!(
            account_attempt(account).is_none(),
            "the checks stay counted"
        );
    }

    /// A check that ends without passing (a failure, an error, a panic)
    /// stays counted: the limit fails closed.
    #[test]
    fn a_check_that_never_passed_stays_counted() {
        let account = "unpassed-checks-test";
        for _ in 0..ACCOUNT_FAILURE_LIMIT {
            drop(account_attempt(account).expect("under the limit"));
        }
        assert!(
            account_attempt(account).is_none(),
            "checks that ended without passing stay counted"
        );
    }
}
