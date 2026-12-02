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
    // A stolen session must not become an unlimited password-guessing oracle.
    if !allow_credential_attempt(client) {
        return Err(ApiError::rate_limited());
    }
    let busy = || ApiError::unavailable("Server is busy; try again shortly");
    let (username, old_hash): (String, String) = sqlx::query_as(
        "SELECT u.username, c.password_hash
         FROM users u JOIN user_credentials c ON c.user_id = u.id WHERE u.id = $1",
    )
    .bind(session.user_id)
    .fetch_optional(&state.db)
    .await?
    .ok_or_else(ApiError::unauthorized)?;
    // Shares the login failure budget, so a session cannot extend guessing.
    if !account_may_attempt(&username) {
        return Err(ApiError::rate_limited());
    }
    let permit = try_hash_slot().ok_or_else(busy)?;
    let verified = verify_with_slot(input.current_password, old_hash.clone(), permit)
        .await
        .map_err(ApiError::internal)?;
    if !verified {
        record_account_failure(&username);
        return Err(ApiError::validation([(
            "currentPassword",
            "Incorrect password",
        )]));
    }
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
