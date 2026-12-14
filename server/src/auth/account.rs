//! Self-service account security: the caller's own sessions and password.

use axum::{
    Router,
    extract::State,
    http::StatusCode,
    routing::{delete, get, post},
};
use serde::Deserialize;
use uuid::Uuid;

use super::{
    Authenticated, Principal, hash_password,
    limits::{
        account_may_attempt, allow_credential_attempt, record_account_failure, try_hash_slot,
    },
    password::{password_problem, verify_with_slot},
    revoke_all_sessions,
    sessions::{SessionInfo, list_sessions, revoke_own_session},
};
use crate::{
    AppState,
    api::{ApiError, ApiResult, ClientIp, Json, Page, Path},
};

pub(super) fn router() -> Router<AppState> {
    Router::new()
        .route("/api/v1/auth/sessions", get(sessions))
        .route("/api/v1/auth/sessions/{id}", delete(revoke))
        .route("/api/v1/auth/sessions/revoke-others", post(revoke_others))
        .route("/api/v1/auth/password", post(change_password))
}

fn principal(session: &Authenticated) -> Principal {
    Principal {
        user_id: session.user_id,
        session_id: session.session_id,
        is_instance_admin: session.is_instance_admin,
        is_bot: session.is_bot,
    }
}

/// The caller's active sessions, most recently used first. At most
/// `MAX_ACTIVE_SESSIONS`, so always a single page.
async fn sessions(
    State(state): State<AppState>,
    session: Authenticated,
) -> ApiResult<Json<Page<SessionInfo>>> {
    let items = list_sessions(&state.db, &principal(&session)).await?;
    Ok(Json(Page {
        items,
        next_cursor: None,
    }))
}

/// Signs out one of the caller's sessions, including the current one.
/// Another account's session id is indistinguishable from a missing one.
async fn revoke(
    State(state): State<AppState>,
    session: Authenticated,
    Path(id): Path<Uuid>,
) -> ApiResult<StatusCode> {
    if revoke_own_session(&state.db, session.user_id, id).await? {
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err(ApiError::not_found())
    }
}

async fn revoke_others(
    State(state): State<AppState>,
    session: Authenticated,
) -> ApiResult<StatusCode> {
    let mut tx = state.db.begin().await?;
    revoke_all_sessions(&mut tx, session.user_id, Some(session.session_id)).await?;
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ChangePassword {
    current_password: String,
    new_password: String,
}

pub(super) fn busy() -> ApiError {
    ApiError::unavailable("Server is busy; try again shortly")
}

/// The caller's account, after re-checking its current password.
pub(crate) struct Reauthenticated {
    pub username: String,
    pub password_hash: String,
}

/// Re-checks the caller's password before a security-sensitive change.
/// Shares login's rate limits and per-account failure budget, so a stolen
/// session cannot become an unlimited password-guessing oracle. A wrong
/// password is `validation_failed` on `currentPassword`, not `401`, which
/// would make clients sign out.
pub(crate) async fn reauthenticate(
    state: &AppState,
    client: std::net::IpAddr,
    user_id: Uuid,
    password: String,
) -> ApiResult<Reauthenticated> {
    if !allow_credential_attempt(client) {
        return Err(ApiError::rate_limited());
    }
    let (username, password_hash): (String, String) = sqlx::query_as(
        "SELECT u.username, c.password_hash
         FROM users u JOIN user_credentials c ON c.user_id = u.id WHERE u.id = $1",
    )
    .bind(user_id)
    .fetch_optional(&state.db)
    .await?
    // Steam- or key-only: a field error too, not a 401 that signs out.
    .ok_or_else(|| ApiError::validation([("currentPassword", "This account has no password")]))?;
    if !account_may_attempt(&username) {
        return Err(ApiError::rate_limited());
    }
    let permit = try_hash_slot().ok_or_else(busy)?;
    let verified = verify_with_slot(password, password_hash.clone(), permit)
        .await
        .map_err(ApiError::internal)?;
    if !verified {
        record_account_failure(&username);
        return Err(ApiError::validation([(
            "currentPassword",
            "Incorrect password",
        )]));
    }
    Ok(Reauthenticated {
        username,
        password_hash,
    })
}

/// Changes the caller's password after re-checking the current one, then
/// signs out every other session. The current session stays valid.
async fn change_password(
    State(state): State<AppState>,
    ClientIp(client): ClientIp,
    session: Authenticated,
    Json(input): Json<ChangePassword>,
) -> ApiResult<StatusCode> {
    if let Some(problem) = password_problem(&input.new_password) {
        return Err(ApiError::validation([("newPassword", problem)]));
    }
    let Reauthenticated {
        password_hash: old_hash,
        ..
    } = reauthenticate(&state, client, session.user_id, input.current_password).await?;
    let new_hash = hash_password(input.new_password)
        .await
        .map_err(|_| busy())?;

    let mut tx = state.db.begin().await?;
    let active: Option<bool> =
        sqlx::query_scalar("SELECT status = 'active' FROM users WHERE id = $1 FOR UPDATE")
            .bind(session.user_id)
            .fetch_optional(&mut *tx)
            .await?;
    if active != Some(true) {
        return Err(ApiError::unauthorized());
    }
    // Compare-and-set: if the password changed since we verified it, the
    // caller proved knowledge of a password that is no longer current.
    let updated = sqlx::query(
        "UPDATE user_credentials SET password_hash = $2, updated_at = now()
         WHERE user_id = $1 AND password_hash = $3",
    )
    .bind(session.user_id)
    .bind(new_hash)
    .bind(old_hash)
    .execute(&mut *tx)
    .await?;
    if updated.rows_affected() != 1 {
        return Err(ApiError::conflict(
            "The password was changed by another request; try again",
        ));
    }
    revoke_all_sessions(&mut tx, session.user_id, Some(session.session_id)).await?;
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}
