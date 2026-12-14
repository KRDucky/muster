//! Two-factor authentication: TOTP (RFC 6238; SHA-1, 6 digits, 30-second
//! steps, one step of clock skew) and single-use recovery codes.
//!
//! Enrolment is two steps: `setup` creates a pending secret, `enable`
//! confirms it with a correct code and the current password. Enabling,
//! disabling and regenerating recovery codes all re-check the password, so a
//! stolen session cannot enrol its own device and lock the owner out.
//!
//! Wherever a second factor is asked for, one `code` field accepts either a
//! 6-digit TOTP code or a recovery code. A TOTP code is accepted at most once:
//! the highest time step used is stored, and older or equal steps are refused.

use axum::{
    Router,
    extract::State,
    http::StatusCode,
    routing::{get, post},
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use sqlx::{PgConnection, Postgres, Transaction};
use std::time::{SystemTime, UNIX_EPOCH};
use totp_rs::{Builder, Secret, Totp};
use uuid::Uuid;

use super::{
    Authenticated,
    account::{Reauthenticated, reauthenticate},
    limits::account_attempt,
    revoke_all_sessions,
};
use crate::{
    AppState,
    api::{ApiError, ApiResult, ClientIp, Json},
};

const ISSUER: &str = "Muster";
const RECOVERY_CODE_COUNT: usize = 10;

pub(super) fn router() -> Router<AppState> {
    Router::new()
        .route("/api/v1/auth/2fa", get(status))
        .route("/api/v1/auth/2fa/totp/setup", post(setup))
        .route("/api/v1/auth/2fa/totp/enable", post(enable))
        .route("/api/v1/auth/2fa/disable", post(disable))
        .route("/api/v1/auth/2fa/recovery-codes", post(regenerate))
}

fn totp(secret: Vec<u8>, username: &str) -> ApiResult<Totp> {
    Builder::new()
        .with_secret(secret)
        .with_issuer(Some(ISSUER))
        .with_account_name(username)
        .build()
        .map_err(|error| ApiError::internal(error.to_string()))
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs())
}

fn sha256(value: &str) -> Vec<u8> {
    Sha256::digest(value.as_bytes()).to_vec()
}

enum Code {
    Totp(String),
    /// SHA-256 of the normalized recovery code.
    Recovery(Vec<u8>),
    Malformed,
}

/// Accepts codes as people type them: spaces, dashes and case are ignored.
fn classify(input: &str) -> Code {
    let compact: String = input
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '-')
        .collect::<String>()
        .to_ascii_lowercase();
    if compact.len() == 6 && compact.bytes().all(|b| b.is_ascii_digit()) {
        Code::Totp(compact)
    } else if compact.len() == 20 && compact.bytes().all(|b| b.is_ascii_hexdigit()) {
        Code::Recovery(sha256(&compact))
    } else {
        Code::Malformed
    }
}

/// Whether the account has confirmed TOTP enrolment.
pub(crate) async fn is_enabled(conn: &mut PgConnection, user_id: Uuid) -> ApiResult<bool> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM user_totp WHERE user_id = $1 AND enabled_at IS NOT NULL)",
    )
    .bind(user_id)
    .fetch_one(conn)
    .await?)
}

/// Checks a second-factor code inside the caller's transaction and marks it
/// used. `pending` checks a TOTP code against an unconfirmed enrolment
/// instead; recovery codes are never accepted for that.
pub(crate) async fn verify(
    tx: &mut Transaction<'_, Postgres>,
    user_id: Uuid,
    input: &str,
    pending: bool,
) -> ApiResult<bool> {
    let code = classify(input);
    // What can never match is refused without waiting for the account.
    if matches!(code, Code::Malformed) || (pending && matches!(code, Code::Recovery(_))) {
        return Ok(false);
    }
    // Lock order: the account, then its TOTP row, as every sign-in path
    // takes them; the other order can deadlock with key or Steam sign-in.
    sqlx::query("SELECT 1 FROM users WHERE id = $1 FOR UPDATE")
        .bind(user_id)
        .execute(&mut **tx)
        .await?;
    match code {
        Code::Totp(code) => {
            let row: Option<(Vec<u8>, Option<i64>, String)> = sqlx::query_as(
                "SELECT t.secret, t.last_used_step, u.username
                 FROM user_totp t JOIN users u ON u.id = t.user_id
                 WHERE t.user_id = $1 AND (t.enabled_at IS NULL) = $2
                 FOR UPDATE OF t",
            )
            .bind(user_id)
            .bind(pending)
            .fetch_optional(&mut **tx)
            .await?;
            let Some((secret, last_used, username)) = row else {
                return Ok(false);
            };
            let Some(step) = totp(secret, &username)?.check(&code, unix_now()) else {
                return Ok(false);
            };
            let step = i64::try_from(step).map_err(ApiError::internal)?;
            if last_used.is_some_and(|last| step <= last) {
                return Ok(false);
            }
            sqlx::query("UPDATE user_totp SET last_used_step = $2 WHERE user_id = $1")
                .bind(user_id)
                .bind(step)
                .execute(&mut **tx)
                .await?;
            Ok(true)
        }
        Code::Recovery(hash) if !pending => {
            let used = sqlx::query(
                "UPDATE user_recovery_codes SET used_at = now()
                 WHERE user_id = $1 AND code_hash = $2 AND used_at IS NULL",
            )
            .bind(user_id)
            .bind(hash)
            .execute(&mut **tx)
            .await?;
            Ok(used.rows_affected() == 1)
        }
        _ => Ok(false),
    }
}

/// Replaces the account's recovery codes; returns them for showing once.
async fn new_recovery_codes(
    tx: &mut Transaction<'_, Postgres>,
    user_id: Uuid,
) -> ApiResult<Vec<String>> {
    sqlx::query("DELETE FROM user_recovery_codes WHERE user_id = $1")
        .bind(user_id)
        .execute(&mut **tx)
        .await?;
    let mut codes = Vec::with_capacity(RECOVERY_CODE_COUNT);
    for _ in 0..RECOVERY_CODE_COUNT {
        let mut bytes = [0u8; 10];
        getrandom::fill(&mut bytes).map_err(|error| ApiError::internal(error.to_string()))?;
        let code = hex::encode(bytes);
        sqlx::query("INSERT INTO user_recovery_codes (id, user_id, code_hash) VALUES ($1, $2, $3)")
            .bind(Uuid::now_v7())
            .bind(user_id)
            .bind(sha256(&code))
            .execute(&mut **tx)
            .await?;
        let groups: Vec<&str> = (0..4).map(|i| &code[i * 5..i * 5 + 5]).collect();
        codes.push(groups.join("-"));
    }
    Ok(codes)
}

fn incorrect_code() -> ApiError {
    ApiError::validation([("code", "Incorrect or already used code")])
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Status {
    totp_enabled: bool,
    recovery_codes_remaining: i64,
}

async fn status(State(state): State<AppState>, session: Authenticated) -> ApiResult<Json<Status>> {
    let (totp_enabled, recovery_codes_remaining) = sqlx::query_as(
        "SELECT
             EXISTS (SELECT 1 FROM user_totp WHERE user_id = $1 AND enabled_at IS NOT NULL),
             (SELECT count(*) FROM user_recovery_codes WHERE user_id = $1 AND used_at IS NULL)",
    )
    .bind(session.user_id)
    .fetch_one(&state.db)
    .await?;
    Ok(Json(Status {
        totp_enabled,
        recovery_codes_remaining,
    }))
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Setup {
    /// Base32, for typing into an authenticator app.
    secret: String,
    /// `otpauth://` URI, for a QR code.
    otpauth_uri: String,
}

fn already_enabled() -> ApiError {
    ApiError::conflict("Two-factor authentication is already enabled")
}

/// Starts (or restarts) enrolment with a fresh secret. Nothing changes for
/// sign-in until `enable` confirms it.
async fn setup(State(state): State<AppState>, session: Authenticated) -> ApiResult<Json<Setup>> {
    let mut secret = vec![0u8; 20];
    getrandom::fill(&mut secret).map_err(|error| ApiError::internal(error.to_string()))?;
    let username: String = sqlx::query_scalar("SELECT username FROM users WHERE id = $1")
        .bind(session.user_id)
        .fetch_one(&state.db)
        .await?;
    let stored = sqlx::query(
        "INSERT INTO user_totp (user_id, secret) VALUES ($1, $2)
         ON CONFLICT (user_id) DO UPDATE
             SET secret = EXCLUDED.secret, last_used_step = NULL, created_at = now()
             WHERE user_totp.enabled_at IS NULL",
    )
    .bind(session.user_id)
    .bind(&secret)
    .execute(&state.db)
    .await?;
    if stored.rows_affected() != 1 {
        return Err(already_enabled());
    }
    let encoded = Secret::from(secret.clone()).to_base32();
    let otpauth_uri = totp(secret, &username)?
        .to_url()
        .map_err(|error| ApiError::internal(error.to_string()))?;
    Ok(Json(Setup {
        secret: encoded,
        otpauth_uri,
    }))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Confirm {
    current_password: String,
    code: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct RecoveryCodes {
    /// Shown once; only hashes are stored.
    recovery_codes: Vec<String>,
}

/// Confirms enrolment, issues recovery codes and signs out every other
/// session, since none of them passed the second factor.
async fn enable(
    State(state): State<AppState>,
    ClientIp(client): ClientIp,
    session: Authenticated,
    Json(input): Json<Confirm>,
) -> ApiResult<Json<RecoveryCodes>> {
    let Reauthenticated { username, .. } =
        reauthenticate(&state, client, session.user_id, input.current_password).await?;
    let mut tx = state.db.begin().await?;
    if is_enabled(&mut tx, session.user_id).await? {
        return Err(already_enabled());
    }
    let attempt = account_attempt(&username).ok_or_else(ApiError::rate_limited)?;
    if !verify(&mut tx, session.user_id, &input.code, true).await? {
        attempt.failed();
        return Err(incorrect_code());
    }
    sqlx::query("UPDATE user_totp SET enabled_at = now() WHERE user_id = $1")
        .bind(session.user_id)
        .execute(&mut *tx)
        .await?;
    let recovery_codes = new_recovery_codes(&mut tx, session.user_id).await?;
    revoke_all_sessions(&mut tx, session.user_id, Some(session.session_id)).await?;
    tx.commit().await?;
    Ok(Json(RecoveryCodes { recovery_codes }))
}

fn not_enabled() -> ApiError {
    ApiError::conflict("Two-factor authentication is not enabled")
}

async fn disable(
    State(state): State<AppState>,
    ClientIp(client): ClientIp,
    session: Authenticated,
    Json(input): Json<Confirm>,
) -> ApiResult<StatusCode> {
    let Reauthenticated { username, .. } =
        reauthenticate(&state, client, session.user_id, input.current_password).await?;
    let mut tx = state.db.begin().await?;
    if !is_enabled(&mut tx, session.user_id).await? {
        return Err(not_enabled());
    }
    let attempt = account_attempt(&username).ok_or_else(ApiError::rate_limited)?;
    if !verify(&mut tx, session.user_id, &input.code, false).await? {
        attempt.failed();
        return Err(incorrect_code());
    }
    remove_all(&mut tx, session.user_id).await?;
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn regenerate(
    State(state): State<AppState>,
    ClientIp(client): ClientIp,
    session: Authenticated,
    Json(input): Json<Confirm>,
) -> ApiResult<Json<RecoveryCodes>> {
    let Reauthenticated { username, .. } =
        reauthenticate(&state, client, session.user_id, input.current_password).await?;
    let mut tx = state.db.begin().await?;
    if !is_enabled(&mut tx, session.user_id).await? {
        return Err(not_enabled());
    }
    let attempt = account_attempt(&username).ok_or_else(ApiError::rate_limited)?;
    if !verify(&mut tx, session.user_id, &input.code, false).await? {
        attempt.failed();
        return Err(incorrect_code());
    }
    let recovery_codes = new_recovery_codes(&mut tx, session.user_id).await?;
    tx.commit().await?;
    Ok(Json(RecoveryCodes { recovery_codes }))
}

/// Removes TOTP enrolment and recovery codes. Used by `disable` and by the
/// administrator reset for members who lost their device.
pub(crate) async fn remove_all(
    tx: &mut Transaction<'_, Postgres>,
    user_id: Uuid,
) -> Result<(), sqlx::Error> {
    sqlx::query("DELETE FROM user_recovery_codes WHERE user_id = $1")
        .bind(user_id)
        .execute(&mut **tx)
        .await?;
    sqlx::query("DELETE FROM user_totp WHERE user_id = $1")
        .bind(user_id)
        .execute(&mut **tx)
        .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_are_classified_as_typed() {
        assert!(matches!(classify("123 456"), Code::Totp(code) if code == "123456"));
        assert!(matches!(
            classify("0a1b2-C3D4E-5f6a7-B8C9D"),
            Code::Recovery(_)
        ));
        let typed = classify("0A1B2 c3d4e 5F6A7 b8c9d");
        let canonical = classify("0a1b2c3d4e5f6a7b8c9d");
        assert!(matches!((typed, canonical), (Code::Recovery(a), Code::Recovery(b)) if a == b));
        for bad in ["", "12345", "1234567", "abcdef", "zzzzz-zzzzz-zzzzz-zzzzz"] {
            assert!(matches!(classify(bad), Code::Malformed), "{bad}");
        }
    }

    #[test]
    fn totp_matches_rfc_6238_reference_vector() {
        // RFC 6238 appendix B, SHA-1, T = 59 s: 94287082 (8 digits); 6 digits: 287082.
        let secret = b"12345678901234567890".to_vec();
        let totp = totp(secret, "rfc").unwrap();
        assert_eq!(totp.check("287082", 59), Some(1));
        assert_eq!(totp.check("287083", 59), None);
    }
}
