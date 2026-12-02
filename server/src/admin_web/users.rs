use super::{AdminState, internal, require_admin};
use axum::{
    Json,
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
};
use serde::{Deserialize, Serialize};
use sqlx::{Postgres, Transaction};
use time::OffsetDateTime;
use uuid::Uuid;

#[derive(Deserialize)]
pub(super) struct CreateAccount {
    username: String,
    display_name: String,
    email: Option<String>,
    password: String,
}

#[derive(Deserialize)]
pub(super) struct UpdateAccount {
    display_name: String,
    email: Option<String>,
    status: String,
}

#[derive(Serialize, sqlx::FromRow)]
pub(super) struct AuditEntry {
    id: Uuid,
    actor_id: Uuid,
    target_id: Uuid,
    action: String,
    created_at: OffsetDateTime,
}

fn validate_profile(name: &str, email: Option<&str>) -> Result<(), StatusCode> {
    if !(1..=80).contains(&name.trim().chars().count())
        || email.is_some_and(|value| {
            !(3..=254).contains(&value.len())
                || !value.contains('@')
                || value.chars().any(char::is_whitespace)
        })
    {
        return Err(StatusCode::BAD_REQUEST);
    }
    Ok(())
}

fn write_error(error: sqlx::Error) -> StatusCode {
    if matches!(&error, sqlx::Error::Database(db) if db.is_unique_violation()) {
        StatusCode::CONFLICT
    } else {
        internal(error)
    }
}

async fn audit(
    tx: &mut Transaction<'_, Postgres>,
    actor: Uuid,
    target: Uuid,
    action: &str,
) -> Result<(), StatusCode> {
    sqlx::query(
        "INSERT INTO admin_audit (id, actor_id, target_id, action) VALUES ($1, $2, $3, $4)",
    )
    .bind(Uuid::now_v7())
    .bind(actor)
    .bind(target)
    .bind(action)
    .execute(&mut **tx)
    .await
    .map_err(internal)?;
    Ok(())
}

async fn revoke_all(tx: &mut Transaction<'_, Postgres>, id: Uuid) -> Result<(), StatusCode> {
    sqlx::query(
        "UPDATE user_sessions SET revoked_at = now() WHERE user_id = $1 AND revoked_at IS NULL",
    )
    .bind(id)
    .execute(&mut **tx)
    .await
    .map_err(internal)?;
    Ok(())
}

pub(super) async fn create(
    State(state): State<AdminState>,
    headers: HeaderMap,
    Json(input): Json<CreateAccount>,
) -> Result<(StatusCode, Json<Uuid>), StatusCode> {
    let actor = require_admin(&state.pool, &headers).await?;
    let username = input.username.trim().to_ascii_lowercase();
    validate_profile(&input.display_name, input.email.as_deref())?;
    if !(3..=32).contains(&username.len())
        || !username
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
        || input.password.chars().count() < 15
        || input.password.len() > 1024
    {
        return Err(StatusCode::BAD_REQUEST);
    }
    let hash = muster_server::auth::hash_password(input.password)
        .await
        .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
    let id = Uuid::now_v7();
    let mut tx = state.pool.begin().await.map_err(internal)?;
    sqlx::query("INSERT INTO users (id, username, display_name, email) VALUES ($1, $2, $3, $4)")
        .bind(id)
        .bind(username)
        .bind(input.display_name.trim())
        .bind(input.email)
        .execute(&mut *tx)
        .await
        .map_err(write_error)?;
    sqlx::query("INSERT INTO user_credentials (user_id, password_hash) VALUES ($1, $2)")
        .bind(id)
        .bind(hash)
        .execute(&mut *tx)
        .await
        .map_err(internal)?;
    audit(&mut tx, actor, id, "account.create").await?;
    tx.commit().await.map_err(internal)?;
    Ok((StatusCode::CREATED, Json(id)))
}

pub(super) async fn update(
    State(state): State<AdminState>,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
    Json(input): Json<UpdateAccount>,
) -> Result<StatusCode, StatusCode> {
    let actor = require_admin(&state.pool, &headers).await?;
    validate_profile(&input.display_name, input.email.as_deref())?;
    if !matches!(input.status.as_str(), "active" | "suspended" | "disabled") {
        return Err(StatusCode::BAD_REQUEST);
    }
    let mut tx = state.pool.begin().await.map_err(internal)?;
    let (admin, old_status): (bool, String) =
        sqlx::query_as("SELECT is_instance_admin, status FROM users WHERE id = $1 FOR UPDATE")
            .bind(id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(internal)?
            .ok_or(StatusCode::NOT_FOUND)?;
    if admin && input.status != "active" {
        return Err(StatusCode::FORBIDDEN);
    }
    sqlx::query(
        "UPDATE users SET display_name = $2, email = $3, status = $4, updated_at = now()
         WHERE id = $1",
    )
    .bind(id)
    .bind(input.display_name.trim())
    .bind(input.email)
    .bind(&input.status)
    .execute(&mut *tx)
    .await
    .map_err(write_error)?;
    if old_status != input.status {
        revoke_all(&mut tx, id).await?;
        audit(
            &mut tx,
            actor,
            id,
            &format!("account.status.{}", input.status),
        )
        .await?;
    } else {
        audit(&mut tx, actor, id, "account.update").await?;
    }
    tx.commit().await.map_err(internal)?;
    Ok(StatusCode::NO_CONTENT)
}

pub(super) async fn revoke(
    State(state): State<AdminState>,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
) -> Result<StatusCode, StatusCode> {
    let actor = require_admin(&state.pool, &headers).await?;
    let mut tx = state.pool.begin().await.map_err(internal)?;
    sqlx::query_scalar::<_, Uuid>("SELECT id FROM users WHERE id = $1 FOR UPDATE")
        .bind(id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(internal)?
        .ok_or(StatusCode::NOT_FOUND)?;
    revoke_all(&mut tx, id).await?;
    audit(&mut tx, actor, id, "account.sessions.revoke").await?;
    tx.commit().await.map_err(internal)?;
    Ok(StatusCode::NO_CONTENT)
}

pub(super) async fn audit_log(
    State(state): State<AdminState>,
    headers: HeaderMap,
) -> Result<Json<Vec<AuditEntry>>, StatusCode> {
    require_admin(&state.pool, &headers).await?;
    let entries = sqlx::query_as::<_, AuditEntry>(
        "SELECT id, actor_id, target_id, action, created_at FROM admin_audit
         ORDER BY created_at DESC, id DESC LIMIT 100",
    )
    .fetch_all(&state.pool)
    .await
    .map_err(internal)?;
    Ok(Json(entries))
}
