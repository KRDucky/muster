use axum::{
    Router,
    extract::State,
    http::{HeaderMap, StatusCode, header},
    routing::{get, post},
};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::{
    Authenticated, BearerToken, SESSION_SECONDS, account, hash_password, issue_session,
    limits::{
        account_may_attempt, allow_credential_attempt, record_account_failure, try_hash_slot,
    },
    password::verify_with_slot,
    revoke_session, two_factor,
};
use crate::{
    AppState,
    api::{ApiError, ApiResult, ClientIp, Json},
};

pub(crate) fn router() -> Router<AppState> {
    Router::new()
        .route("/api/v1/auth/login", post(login))
        .route("/api/v1/auth/logout", post(logout))
        .route("/api/v1/auth/me", get(me))
        .merge(account::router())
        .merge(two_factor::router())
}

pub(crate) async fn dummy_hash() -> anyhow::Result<String> {
    let mut bytes = [0; 32];
    getrandom::fill(&mut bytes).map_err(|error| anyhow::anyhow!("{error}"))?;
    hash_password(hex::encode(bytes)).await
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct LoginRequest {
    username: String,
    password: String,
    /// Required once two-factor authentication is enabled: a 6-digit TOTP
    /// code or a recovery code.
    two_factor_code: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct LoginResponse {
    access_token: String,
    token_type: &'static str,
    expires_in: u32,
}

#[derive(Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
struct CurrentUser {
    id: Uuid,
    username: String,
    display_name: String,
    is_instance_admin: bool,
}

fn invalid_credentials() -> ApiError {
    ApiError::new(
        StatusCode::UNAUTHORIZED,
        "invalid_credentials",
        "Invalid username or password",
    )
}

async fn login(
    State(state): State<AppState>,
    ClientIp(client): ClientIp,
    headers: HeaderMap,
    Json(input): Json<LoginRequest>,
) -> ApiResult<Json<LoginResponse>> {
    if !allow_credential_attempt(client) {
        return Err(ApiError::rate_limited());
    }
    let username = input.username.trim().to_ascii_lowercase();
    if username.len() > 32 || input.password.len() > 1024 {
        return Err(invalid_credentials());
    }
    if !account_may_attempt(&username) {
        return Err(ApiError::rate_limited());
    }
    let permit = try_hash_slot()
        .ok_or_else(|| ApiError::unavailable("Server is busy; try again shortly"))?;
    // Pending accounts are looked up so a correct password can be told it
    // awaits approval; suspended and disabled ones look like unknown accounts.
    let account = sqlx::query_as::<_, (Uuid, String, bool)>(
        "SELECT u.id, c.password_hash, u.status = 'pending' FROM users u
         JOIN user_credentials c ON c.user_id = u.id
         WHERE u.username = $1 AND u.status IN ('active', 'pending')",
    )
    .bind(&username)
    .fetch_optional(&state.db)
    .await?;
    let hash = account
        .as_ref()
        .map(|(_, hash, _)| hash.clone())
        .unwrap_or_else(|| state.dummy_hash.to_string());
    let verified = verify_with_slot(input.password, hash, permit)
        .await
        .map_err(ApiError::internal)?;
    let Some((id, _, pending)) = account.filter(|_| verified) else {
        record_account_failure(&username);
        return Err(invalid_credentials());
    };
    if pending {
        return Err(ApiError::new(
            StatusCode::FORBIDDEN,
            "account_pending",
            "This account is waiting for an administrator to approve it",
        ));
    }
    let mut tx = state.db.begin().await?;
    if two_factor::is_enabled(&mut tx, id).await? {
        // Only reached with the correct password, so these codes reveal
        // nothing to someone guessing passwords.
        let Some(code) = input.two_factor_code.as_deref() else {
            return Err(ApiError::new(
                StatusCode::UNAUTHORIZED,
                "second_factor_required",
                "Enter the code from your authenticator app or a recovery code",
            ));
        };
        if !two_factor::verify(&mut tx, id, code, false).await? {
            record_account_failure(&username);
            return Err(ApiError::new(
                StatusCode::UNAUTHORIZED,
                "invalid_second_factor",
                "Incorrect or already used code",
            ));
        }
    }
    tx.commit().await?;
    let user_agent = headers
        .get(header::USER_AGENT)
        .and_then(|value| value.to_str().ok());
    let token = issue_session(&state.db, id, user_agent, Some(client))
        .await
        .map_err(ApiError::internal)?;
    Ok(Json(LoginResponse {
        access_token: token,
        token_type: "Bearer",
        expires_in: SESSION_SECONDS,
    }))
}

/// Revokes the presented session. Idempotent: an unknown token is not an error.
async fn logout(
    State(state): State<AppState>,
    BearerToken(token): BearerToken,
) -> ApiResult<StatusCode> {
    revoke_session(&state.db, &token)
        .await
        .map_err(ApiError::internal)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn me(State(state): State<AppState>, session: Authenticated) -> ApiResult<Json<CurrentUser>> {
    let user = sqlx::query_as::<_, CurrentUser>(
        "SELECT id, username, display_name, is_instance_admin
         FROM users WHERE id = $1 AND status = 'active'",
    )
    .bind(session.user_id)
    .fetch_optional(&state.db)
    .await?
    .ok_or_else(ApiError::unauthorized)?;
    Ok(Json(user))
}
