mod account;
pub(crate) mod address_bans;
pub mod address_tags;
mod api;
mod extract;
mod limits;
mod password;
mod sessions;
mod two_factor;

pub use extract::{Authenticated, BearerToken, InstanceAdmin, people_only};
pub use password::{hash_password, password_problem, verify_password};
pub use sessions::{
    MAX_ACTIVE_SESSIONS, Principal, SESSION_SECONDS, is_well_formed_token, issue_session,
    issue_session_in, purge_stale_sessions, resolve_session, revoke_all_sessions, revoke_session,
    run_session_cleanup,
};

pub(crate) use account::reauthenticate;
pub(crate) use api::{
    LoginResponse, account_router, account_usable, dummy_hash, router, second_factor, signed_in_tx,
};
/// Takes one of the shared password-hashing slots. Exposed for tests that
/// must show a request does not hash.
#[doc(hidden)]
pub use limits::try_hash_slot;
pub(crate) use limits::{allow_credential_attempt, allow_invite_preview, allow_registration};
pub(crate) use two_factor::remove_all as remove_two_factor;
