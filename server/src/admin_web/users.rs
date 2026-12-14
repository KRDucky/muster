use axum::{extract::State, http::StatusCode};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use uuid::Uuid;

use crate::{
    AppState,
    api::{ApiError, ApiResult, Json, Page, PageQuery, Path, Query},
    auth::{InstanceAdmin, password_problem, remove_two_factor, revoke_all_sessions},
    users::validate::{profile_problems, username_problem},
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
    two_factor_enabled: bool,
    /// What the applicant wrote, for accounts that registered by application.
    application_message: Option<String>,
}

#[derive(Deserialize)]
pub(super) struct StatusFilter {
    status: Option<String>,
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

/// Accounts ordered by username, optionally only those with one `status`
/// (`?status=pending` lists applications). The cursor is the last username.
pub(super) async fn list(
    State(state): State<AppState>,
    _: InstanceAdmin,
    Query(page): Query<PageQuery>,
    Query(filter): Query<StatusFilter>,
) -> ApiResult<Json<Page<Account>>> {
    if filter
        .status
        .as_deref()
        .is_some_and(|status| !matches!(status, "pending" | "active" | "suspended" | "disabled"))
    {
        return Err(ApiError::invalid_request(
            "status must be pending, active, suspended or disabled",
        ));
    }
    let rows = sqlx::query_as::<_, Account>(
        "SELECT u.id, u.username, u.display_name, u.email, u.status, u.is_instance_admin,
                t.enabled_at IS NOT NULL AS two_factor_enabled,
                a.message AS application_message
         FROM users u
         LEFT JOIN registration_applications a ON a.user_id = u.id
         LEFT JOIN user_totp t ON t.user_id = u.id
         WHERE ($1::text IS NULL OR u.username > $1) AND ($3::text IS NULL OR u.status = $3)
         ORDER BY u.username LIMIT $2",
    )
    .bind(page.cursor.as_deref())
    .bind(page.fetch_limit())
    .bind(filter.status)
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
    if let Some(problem) = username_problem(&username) {
        problems.push(("username", problem));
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
    crate::audit::record(&mut tx, actor, id, "account.create").await?;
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
    if !matches!(
        input.status.as_str(),
        "pending" | "active" | "suspended" | "disabled"
    ) {
        problems.push(("status", "Must be pending, active, suspended or disabled"));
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
    // An application is approved or refused; nothing returns to pending.
    if input.status == "pending" && old_status != "pending" {
        return Err(ApiError::validation([(
            "status",
            "Only accounts awaiting approval can stay pending",
        )]));
    }
    // Approving also admits to the community: only `approve` does that.
    if old_status == "pending" && input.status != "pending" {
        return Err(ApiError::validation([("status", "Use Approve or Deny")]));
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
        crate::audit::record(
            &mut tx,
            actor,
            id,
            &format!("account.status.{}", input.status),
        )
        .await?;
    } else {
        crate::audit::record(&mut tx, actor, id, "account.update").await?;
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
    crate::audit::record(&mut tx, actor, id, "account.sessions.revoke").await?;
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

/// Removes two-factor authentication from a member who lost their device and
/// recovery codes, and signs out all of their sessions. Refused for
/// administrators, who keep their own recovery codes.
pub(super) async fn reset_two_factor(
    State(state): State<AppState>,
    InstanceAdmin(actor): InstanceAdmin,
    Path(id): Path<Uuid>,
) -> ApiResult<StatusCode> {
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
    remove_two_factor(&mut tx, id).await?;
    revoke_all_sessions(&mut tx, id, None).await?;
    crate::audit::record(&mut tx, actor, id, "account.2fa.reset").await?;
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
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
    crate::audit::record(&mut tx, actor, id, "account.password.reset").await?;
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

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Decided {
    status: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    joined_community_id: Option<Uuid>,
}

/// Locks a pending account for a decision: `404` if unknown, `409` if it is
/// not awaiting approval.
async fn lock_pending(conn: &mut sqlx::PgConnection, id: Uuid) -> ApiResult<()> {
    let status: String = sqlx::query_scalar("SELECT status FROM users WHERE id = $1 FOR UPDATE")
        .bind(id)
        .fetch_optional(&mut *conn)
        .await?
        .ok_or_else(ApiError::not_found)?;
    if status != "pending" {
        return Err(ApiError::conflict("This account is not awaiting approval"));
    }
    Ok(())
}

/// `POST /api/v1/admin/users/{id}/approve`: activates a pending account and,
/// when the server has exactly one active community, makes them a member of
/// it (one approval: vetting happens at joining the community).
pub(super) async fn approve(
    State(state): State<AppState>,
    InstanceAdmin(actor): InstanceAdmin,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Decided>> {
    let mut tx = state.db.begin().await?;
    lock_pending(&mut tx, id).await?;
    sqlx::query("UPDATE users SET status = 'active', updated_at = now() WHERE id = $1")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    crate::audit::record(&mut tx, actor, id, "account.status.active").await?;
    let communities: Vec<Uuid> = sqlx::query_scalar(
        "SELECT id FROM communities WHERE status = 'active' AND deleting_at IS NULL LIMIT 2",
    )
    .fetch_all(&mut *tx)
    .await?;
    let mut joined_community_id = None;
    if let [community] = communities[..] {
        // Same lock as every join: the community row first.
        let still: Option<Uuid> = sqlx::query_scalar(
            "SELECT id FROM communities WHERE id = $1 AND status = 'active'
             AND deleting_at IS NULL FOR UPDATE",
        )
        .bind(community)
        .fetch_optional(&mut *tx)
        .await?;
        if still.is_some() && !crate::communities::bans::is_banned(&mut tx, community, id).await? {
            crate::communities::invites::admit(
                &mut tx,
                state.instance_id,
                community,
                None,
                id,
                "approval",
            )
            .await?;
            joined_community_id = Some(community);
        }
    }
    tx.commit().await?;
    Ok(Json(Decided {
        status: "active",
        joined_community_id,
    }))
}

/// `POST /api/v1/admin/users/{id}/deny`: refuses a pending account by
/// disabling it.
pub(super) async fn deny(
    State(state): State<AppState>,
    InstanceAdmin(actor): InstanceAdmin,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Decided>> {
    let mut tx = state.db.begin().await?;
    lock_pending(&mut tx, id).await?;
    sqlx::query("UPDATE users SET status = 'disabled', updated_at = now() WHERE id = $1")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    crate::audit::record(&mut tx, actor, id, "account.status.disabled").await?;
    tx.commit().await?;
    Ok(Json(Decided {
        status: "disabled",
        joined_community_id: None,
    }))
}
