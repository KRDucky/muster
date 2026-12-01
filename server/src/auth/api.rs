use axum::{
    Json, Router,
    extract::{ConnectInfo, DefaultBodyLimit, State},
    http::{HeaderMap, StatusCode, header},
    response::Response,
    routing::{get, post},
};
use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use std::{net::SocketAddr, sync::Arc};
use uuid::Uuid;

use super::{
    hash_password, issue_session,
    limits::{allow_login, try_hash_slot},
    password::verify_with_slot,
    resolve_session, revoke_session,
};

#[derive(Clone)]
struct AuthState {
    pool: PgPool,
    dummy_hash: Arc<str>,
}

pub async fn router(pool: PgPool) -> anyhow::Result<Router> {
    let dummy_hash = hash_password(hex::encode(random_bytes()?)).await?;
    let state = AuthState {
        pool,
        dummy_hash: dummy_hash.into(),
    };
    Ok(Router::new()
        .route("/api/v1/auth/login", post(login))
        .route("/api/v1/auth/logout", post(logout))
        .route("/api/v1/auth/me", get(me))
        .layer(DefaultBodyLimit::max(8192))
        .layer(axum::middleware::from_fn(no_store))
        .with_state(state))
}

fn random_bytes() -> anyhow::Result<[u8; 32]> {
    let mut bytes = [0; 32];
    getrandom::fill(&mut bytes).map_err(|error| anyhow::anyhow!("{error}"))?;
    Ok(bytes)
}

async fn no_store(request: axum::extract::Request, next: axum::middleware::Next) -> Response {
    let mut response = next.run(request).await;
    response.headers_mut().insert(
        header::CACHE_CONTROL,
        axum::http::HeaderValue::from_static("no-store"),
    );
    response
}

#[derive(Deserialize)]
struct LoginRequest {
    username: String,
    password: String,
}

#[derive(Serialize)]
struct LoginResponse {
    access_token: String,
    token_type: &'static str,
    expires_in: u32,
}

#[derive(Serialize, sqlx::FromRow)]
struct CurrentUser {
    id: Uuid,
    username: String,
    display_name: String,
    is_instance_admin: bool,
}

fn internal(error: impl std::fmt::Display) -> StatusCode {
    tracing::error!(%error, "Authentication operation failed");
    StatusCode::INTERNAL_SERVER_ERROR
}

async fn login(
    State(state): State<AuthState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    Json(input): Json<LoginRequest>,
) -> Result<Json<LoginResponse>, StatusCode> {
    if !allow_login(peer.ip()) {
        return Err(StatusCode::TOO_MANY_REQUESTS);
    }
    let username = input.username.trim().to_ascii_lowercase();
    if username.len() > 32 || input.password.len() > 1024 {
        return Err(StatusCode::UNAUTHORIZED);
    }
    let permit = try_hash_slot().ok_or(StatusCode::SERVICE_UNAVAILABLE)?;
    let account = sqlx::query_as::<_, (Uuid, String)>(
        "SELECT u.id, c.password_hash FROM users u
         JOIN user_credentials c ON c.user_id = u.id
         WHERE u.username = $1 AND u.status = 'active'",
    )
    .bind(username)
    .fetch_optional(&state.pool)
    .await
    .map_err(internal)?;
    let hash = account
        .as_ref()
        .map(|(_, hash)| hash.clone())
        .unwrap_or_else(|| state.dummy_hash.to_string());
    let verified = verify_with_slot(input.password, hash, permit)
        .await
        .map_err(internal)?;
    let Some((id, _)) = account.filter(|_| verified) else {
        return Err(StatusCode::UNAUTHORIZED);
    };
    let token = issue_session(&state.pool, id).await.map_err(internal)?;
    Ok(Json(LoginResponse {
        access_token: token,
        token_type: "Bearer",
        expires_in: 604800,
    }))
}

fn bearer(headers: &HeaderMap) -> Result<&str, StatusCode> {
    let value = headers
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .ok_or(StatusCode::UNAUTHORIZED)?;
    let (scheme, token) = value.split_once(' ').ok_or(StatusCode::UNAUTHORIZED)?;
    if !scheme.eq_ignore_ascii_case("Bearer")
        || token.len() != 64
        || !token.bytes().all(|byte| byte.is_ascii_hexdigit())
    {
        return Err(StatusCode::UNAUTHORIZED);
    }
    Ok(token)
}

async fn logout(
    State(state): State<AuthState>,
    headers: HeaderMap,
) -> Result<StatusCode, StatusCode> {
    let token = bearer(&headers)?;
    revoke_session(&state.pool, token).await.map_err(internal)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn me(
    State(state): State<AuthState>,
    headers: HeaderMap,
) -> Result<Json<CurrentUser>, StatusCode> {
    let id = resolve_session(&state.pool, bearer(&headers)?)
        .await
        .map_err(internal)?
        .ok_or(StatusCode::UNAUTHORIZED)?;
    let user = sqlx::query_as::<_, CurrentUser>(
        "SELECT id, username, display_name, is_instance_admin
         FROM users WHERE id = $1 AND status = 'active'",
    )
    .bind(id)
    .fetch_optional(&state.pool)
    .await
    .map_err(internal)?
    .ok_or(StatusCode::UNAUTHORIZED)?;
    Ok(Json(user))
}
