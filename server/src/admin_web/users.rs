use axum::{extract::State, http::StatusCode};
use serde::{Deserialize, Serialize};
use sqlx::{Postgres, Transaction};
use time::OffsetDateTime;
use uuid::Uuid;

use crate::{
    AppState,
    api::{ApiError, ApiResult, Json, Page, PageQuery, Path, Query},
    auth::{InstanceAdmin, password_problem, revoke_all_sessions},
};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct CreateAccount {
    username: String,
    display_name: String,
    email: Option<String>,
    password: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct UpdateAccount {
    display_name: String,
    email: Option<String>,
    status: String,
}

#[derive(Deserialize)]
pub(super) struct ResetPassword {
    password: String,
}

#[derive(Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub(super) struct Account {
    id: Uuid,
    username: String,
    display_name: String,
    email: Option<String>,
    status: String,
    is_instance_admin: bool,
}

#[derive(Serialize)]
pub(super) struct Created {
    id: Uuid,
}

#[derive(Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub(super) struct AuditEntry {
    id: Uuid,
    actor_id: Uuid,
    target_id: Uuid,
    action: String,
    #[serde(with = "time::serde::rfc3339")]
    created_at: OffsetDateTime,
}

fn profile_problems(name: &str, email: Option<&str>) -> Vec<(&'static str, &'static str)> {
    let mut problems = Vec::new();
    if !(1..=80).contains(&name.trim().chars().count()) {
        problems.push(("displayName", "Must be 1 to 80 characters"));
    }
    if email.is_some_and(|value| {
        !(3..=254).contains(&value.len())
            || !value.contains('@')
            || value.chars().any(char::is_whitespace)
    }) {
        problems.push(("email", "Must be a valid email address"));
    }
    problems
}

fn reject(problems: Vec<(&'static str, &'static str)>) -> ApiResult<()> {
    if problems.is_empty() {
        Ok(())
    } else {
        Err(ApiError::validation(problems))
    }
}

fn write_error(error: sqlx::Error) -> ApiError {
    if matches!(&error, sqlx::Error::Database(db) if db.is_unique_violation()) {
        ApiError::conflict("Username or email already exists")
    } else {
        ApiError::internal(error)
    }
}

async fn audit(
    tx: &mut Transaction<'_, Postgres>,
    actor: Uuid,
    target: Uuid,
    action: &str,
) -> ApiResult<()> {
    sqlx::query(
        "INSERT INTO admin_audit (id, actor_id, target_id, action) VALUES ($1, $2, $3, $4)",
    )
    .bind(Uuid::now_v7())
    .bind(actor)
    .bind(target)
    .bind(action)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// Accounts ordered by username. The cursor is the last username returned.
pub(super) async fn list(
    State(state): State<AppState>,
    _: InstanceAdmin,
    Query(page): Query<PageQuery>,
) -> ApiResult<Json<Page<Account>>> {
    let rows = sqlx::query_as::<_, Account>(
        "SELECT id, username, display_name, email, status, is_instance_admin
         FROM users WHERE $1::text IS NULL OR username > $1
         ORDER BY username LIMIT $2",
    )
    .bind(page.cursor.as_deref())
    .bind(page.fetch_limit())
    .fetch_all(&state.db)
    .await?;
    Ok(Json(Page::from_rows(rows, &page, |account| {
        account.username.clone()
    })))
}

pub(super) async fn create(
    State(state): State<AppState>,
    InstanceAdmin(actor): InstanceAdmin,
    Json(input): Json<CreateAccount>,
) -> ApiResult<(StatusCode, Json<Created>)> {
    let username = input.username.trim().to_ascii_lowercase();
    let mut problems = profile_problems(&input.display_name, input.email.as_deref());
    if !(3..=32).contains(&username.len())
        || !username
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
    {
        problems.push(("username", "Must be 3 to 32 letters, digits or underscores"));
    }
    if let Some(problem) = password_problem(&input.password) {
        problems.push(("password", problem));
    }
    reject(problems)?;
    let hash = crate::auth::hash_password(input.password)
        .await
        .map_err(|_| ApiError::unavailable("Server is busy; try again shortly"))?;
    let id = Uuid::now_v7();
    let mut tx = state.db.begin().await?;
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
        .await?;
    audit(&mut tx, actor, id, "account.create").await?;
    tx.commit().await?;
    Ok((StatusCode::CREATED, Json(Created { id })))
}

pub(super) async fn update(
    State(state): State<AppState>,
    InstanceAdmin(actor): InstanceAdmin,
    Path(id): Path<Uuid>,
    Json(input): Json<UpdateAccount>,
) -> ApiResult<StatusCode> {
    let mut problems = profile_problems(&input.display_name, input.email.as_deref());
    if !matches!(input.status.as_str(), "active" | "suspended" | "disabled") {
        problems.push(("status", "Must be active, suspended or disabled"));
    }
    reject(problems)?;
    let mut tx = state.db.begin().await?;
    let (admin, old_status): (bool, String) =
        sqlx::query_as("SELECT is_instance_admin, status FROM users WHERE id = $1 FOR UPDATE")
            .bind(id)
            .fetch_optional(&mut *tx)
            .await?
            .ok_or_else(ApiError::not_found)?;
    if admin && input.status != "active" {
        return Err(admin_protected());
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
        revoke_all_sessions(&mut tx, id, None).await?;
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
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

pub(super) async fn revoke(
    State(state): State<AppState>,
    InstanceAdmin(actor): InstanceAdmin,
    Path(id): Path<Uuid>,
) -> ApiResult<StatusCode> {
    let mut tx = state.db.begin().await?;
    sqlx::query_scalar::<_, Uuid>("SELECT id FROM users WHERE id = $1 FOR UPDATE")
        .bind(id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(ApiError::not_found)?;
    revoke_all_sessions(&mut tx, id, None).await?;
    audit(&mut tx, actor, id, "account.sessions.revoke").await?;
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

fn admin_protected() -> ApiError {
    ApiError::new(
        StatusCode::FORBIDDEN,
        "admin_protected",
        "Administrator accounts cannot be suspended, disabled or reset by another administrator",
    )
}

/// Sets a new password for a member who cannot sign in, and signs out all of
/// their sessions. Administrators change their own password through
/// `/api/v1/auth/password`, which requires the current one, so a stolen admin
/// session cannot take over another administrator.
pub(super) async fn reset_password(
    State(state): State<AppState>,
    InstanceAdmin(actor): InstanceAdmin,
    Path(id): Path<Uuid>,
    Json(input): Json<ResetPassword>,
) -> ApiResult<StatusCode> {
    if let Some(problem) = password_problem(&input.password) {
        return Err(ApiError::validation([("password", problem)]));
    }
    let hash = crate::auth::hash_password(input.password)
        .await
        .map_err(|_| ApiError::unavailable("Server is busy; try again shortly"))?;
    let mut tx = state.db.begin().await?;
    let admin: bool =
        sqlx::query_scalar("SELECT is_instance_admin FROM users WHERE id = $1 FOR UPDATE")
            .bind(id)
            .fetch_optional(&mut *tx)
            .await?
            .ok_or_else(ApiError::not_found)?;
    if admin {
        return Err(admin_protected());
    }
    sqlx::query(
        "INSERT INTO user_credentials (user_id, password_hash) VALUES ($1, $2)
         ON CONFLICT (user_id)
         DO UPDATE SET password_hash = EXCLUDED.password_hash, updated_at = now()",
    )
    .bind(id)
    .bind(hash)
    .execute(&mut *tx)
    .await?;
    revoke_all_sessions(&mut tx, id, None).await?;
    audit(&mut tx, actor, id, "account.password.reset").await?;
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Newest first. The cursor is the id of the last entry returned.
pub(super) async fn audit_log(
    State(state): State<AppState>,
    _: InstanceAdmin,
    Query(page): Query<PageQuery>,
) -> ApiResult<Json<Page<AuditEntry>>> {
    let cursor = page
        .cursor
        .as_deref()
        .map(Uuid::parse_str)
        .transpose()
        .map_err(|_| ApiError::invalid_request("Invalid cursor"))?;
    let entries = sqlx::query_as::<_, AuditEntry>(
        "SELECT id, actor_id, target_id, action, created_at FROM admin_audit
         WHERE $1::uuid IS NULL
            OR (created_at, id) < (SELECT created_at, id FROM admin_audit WHERE id = $1)
         ORDER BY created_at DESC, id DESC LIMIT $2",
    )
    .bind(cursor)
    .bind(page.fetch_limit())
    .fetch_all(&state.db)
    .await?;
    Ok(Json(Page::from_rows(entries, &page, |entry| {
        entry.id.to_string()
    })))
}
