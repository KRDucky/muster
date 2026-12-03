//! Self-service registration: the instance's registration policy, invites
//! and applications.
//!
//! | Policy        | Without an invite              | With a valid invite |
//! | ------------- | ------------------------------ | ------------------- |
//! | `closed`      | refused (admins create accounts) | refused           |
//! | `invite`      | refused                        | active account      |
//! | `application` | `pending` account, admin approves | active account   |
//! | `open`        | active account                 | active account      |

use axum::{
    Router,
    extract::State,
    http::StatusCode,
    routing::{delete, get, post},
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use sqlx::{PgPool, Postgres, Transaction};
use time::OffsetDateTime;
use uuid::Uuid;

use crate::{
    AppState,
    api::{ApiError, ApiResult, ClientIp, Json, Page, PageQuery, Path, Query},
    audit,
    auth::{InstanceAdmin, allow_registration, hash_password, password_problem},
    users::validate::{profile_problems, username_problem},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, sqlx::Type)]
#[serde(rename_all = "lowercase")]
#[sqlx(type_name = "text", rename_all = "lowercase")]
pub enum Policy {
    Open,
    Invite,
    Application,
    Closed,
}

impl Policy {
    fn as_str(self) -> &'static str {
        match self {
            Self::Open => "open",
            Self::Invite => "invite",
            Self::Application => "application",
            Self::Closed => "closed",
        }
    }
}

pub async fn policy(db: &PgPool) -> Result<Policy, sqlx::Error> {
    sqlx::query_scalar("SELECT registration_policy FROM instance_settings")
        .fetch_one(db)
        .await
}

pub(crate) fn router() -> Router<AppState> {
    Router::new()
        .route("/api/v1/auth/register", post(register))
        .route(
            "/api/v1/admin/registration",
            get(get_policy).put(set_policy),
        )
        .route(
            "/api/v1/admin/invites",
            get(list_invites).post(create_invite),
        )
        .route("/api/v1/admin/invites/{id}", delete(revoke_invite))
}

fn code_hash(code: &str) -> Vec<u8> {
    Sha256::digest(code.as_bytes()).to_vec()
}

/// Uses one invite if it is valid, inside the caller's transaction, so a
/// registration that fails afterwards does not use it up.
async fn consume_invite(
    tx: &mut Transaction<'_, Postgres>,
    code: &str,
) -> Result<Option<Uuid>, sqlx::Error> {
    let code = code.trim().to_ascii_lowercase();
    if code.len() != 32 || !code.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Ok(None);
    }
    sqlx::query_scalar(
        "UPDATE instance_invites SET uses = uses + 1
         WHERE code_hash = $1 AND revoked_at IS NULL AND expires_at > now() AND uses < max_uses
         RETURNING id",
    )
    .bind(code_hash(&code))
    .fetch_optional(&mut **tx)
    .await
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Register {
    username: String,
    display_name: String,
    email: Option<String>,
    password: String,
    invite_code: Option<String>,
    /// Shown to administrators when the account needs approval.
    message: Option<String>,
}

#[derive(Serialize)]
struct Registered {
    id: Uuid,
    /// `active`: sign in now. `pending`: an administrator must approve first.
    status: &'static str,
}

fn registration_closed() -> ApiError {
    ApiError::new(
        StatusCode::FORBIDDEN,
        "registration_closed",
        "This server does not accept new registrations",
    )
}

async fn register(
    State(state): State<AppState>,
    ClientIp(client): ClientIp,
    Json(input): Json<Register>,
) -> ApiResult<(StatusCode, Json<Registered>)> {
    if policy(&state.db).await? == Policy::Closed {
        return Err(registration_closed());
    }
    if !allow_registration(client) {
        return Err(ApiError::rate_limited());
    }
    let username = input.username.trim().to_ascii_lowercase();
    let email = input
        .email
        .as_deref()
        .map(str::trim)
        .filter(|email| !email.is_empty());
    let invite_code = input
        .invite_code
        .as_deref()
        .map(str::trim)
        .filter(|code| !code.is_empty());
    let message = input.message.as_deref().unwrap_or("").trim();
    let mut problems = profile_problems(&input.display_name, email);
    if let Some(problem) = username_problem(&username) {
        problems.push(("username", problem));
    }
    if let Some(problem) = password_problem(&input.password) {
        problems.push(("password", problem));
    }
    if message.chars().count() > 2000 {
        problems.push(("message", "Must be at most 2000 characters"));
    }
    if !problems.is_empty() {
        return Err(ApiError::validation(problems));
    }
    let hash = hash_password(input.password)
        .await
        .map_err(|_| ApiError::unavailable("Server is busy; try again shortly"))?;

    let mut tx = state.db.begin().await?;
    // Re-read under a share lock: a policy change waits for this registration.
    let policy: Policy =
        sqlx::query_scalar("SELECT registration_policy FROM instance_settings FOR SHARE")
            .fetch_one(&mut *tx)
            .await?;
    let invite_id = match (policy, invite_code) {
        (Policy::Closed, _) => return Err(registration_closed()),
        (Policy::Invite, None) => {
            return Err(ApiError::validation([(
                "inviteCode",
                "An invite code is required",
            )]));
        }
        (_, None) => None,
        (_, Some(code)) => Some(consume_invite(&mut tx, code).await?.ok_or_else(|| {
            ApiError::validation([("inviteCode", "Invalid, expired or already used up")])
        })?),
    };
    let status = if invite_id.is_some() || policy == Policy::Open {
        "active"
    } else {
        "pending"
    };
    let id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO users (id, username, display_name, email, status, invite_id)
         VALUES ($1, $2, $3, $4, $5, $6)",
    )
    .bind(id)
    .bind(&username)
    .bind(input.display_name.trim())
    .bind(email)
    .bind(status)
    .bind(invite_id)
    .execute(&mut *tx)
    .await
    .map_err(|error| match &error {
        sqlx::Error::Database(db) if db.is_unique_violation() => {
            ApiError::conflict("Username or email already exists")
        }
        _ => ApiError::internal(error),
    })?;
    sqlx::query("INSERT INTO user_credentials (user_id, password_hash) VALUES ($1, $2)")
        .bind(id)
        .bind(hash)
        .execute(&mut *tx)
        .await?;
    if status == "pending" {
        sqlx::query("INSERT INTO registration_applications (user_id, message) VALUES ($1, $2)")
            .bind(id)
            .bind(message)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    Ok((StatusCode::CREATED, Json(Registered { id, status })))
}

#[derive(Serialize, Deserialize)]
struct PolicyBody {
    policy: Policy,
}

async fn get_policy(
    State(state): State<AppState>,
    _: InstanceAdmin,
) -> ApiResult<Json<PolicyBody>> {
    Ok(Json(PolicyBody {
        policy: policy(&state.db).await?,
    }))
}

async fn set_policy(
    State(state): State<AppState>,
    InstanceAdmin(actor): InstanceAdmin,
    Json(input): Json<PolicyBody>,
) -> ApiResult<Json<PolicyBody>> {
    let mut tx = state.db.begin().await?;
    sqlx::query("UPDATE instance_settings SET registration_policy = $1, updated_at = now()")
        .bind(input.policy)
        .execute(&mut *tx)
        .await?;
    let action = format!("instance.registration.{}", input.policy.as_str());
    audit::record(&mut tx, actor, state.instance_id, &action).await?;
    tx.commit().await?;
    Ok(Json(input))
}

#[derive(Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
struct Invite {
    id: Uuid,
    note: String,
    max_uses: i32,
    uses: i32,
    created_by: Option<Uuid>,
    #[serde(with = "time::serde::rfc3339")]
    created_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339")]
    expires_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339::option")]
    revoked_at: Option<OffsetDateTime>,
    /// Not revoked, not expired and not used up.
    usable: bool,
}

/// Columns for `Invite`, as a macro so queries stay compile-time strings.
macro_rules! invite_columns {
    () => {
        "id, note, max_uses, uses, created_by, created_at, expires_at, revoked_at,
         (revoked_at IS NULL AND expires_at > now() AND uses < max_uses) AS usable"
    };
}

/// Newest first. The cursor is the id of the last invite returned.
async fn list_invites(
    State(state): State<AppState>,
    _: InstanceAdmin,
    Query(page): Query<PageQuery>,
) -> ApiResult<Json<Page<Invite>>> {
    let cursor = page
        .cursor
        .as_deref()
        .map(Uuid::parse_str)
        .transpose()
        .map_err(|_| ApiError::invalid_request("Invalid cursor"))?;
    let invites = sqlx::query_as::<_, Invite>(concat!(
        "SELECT ",
        invite_columns!(),
        " FROM instance_invites
         WHERE $1::uuid IS NULL
            OR (created_at, id) < (SELECT created_at, id FROM instance_invites WHERE id = $1)
         ORDER BY created_at DESC, id DESC LIMIT $2"
    ))
    .bind(cursor)
    .bind(page.fetch_limit())
    .fetch_all(&state.db)
    .await?;
    Ok(Json(Page::from_rows(invites, &page, |invite| {
        invite.id.to_string()
    })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct NewInvite {
    note: Option<String>,
    max_uses: Option<i32>,
    expires_in_hours: Option<i32>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct CreatedInvite {
    /// Shown once; only its hash is stored.
    code: String,
    #[serde(flatten)]
    invite: Invite,
}

async fn create_invite(
    State(state): State<AppState>,
    InstanceAdmin(actor): InstanceAdmin,
    Json(input): Json<NewInvite>,
) -> ApiResult<(StatusCode, Json<CreatedInvite>)> {
    let note = input.note.as_deref().unwrap_or("").trim();
    let max_uses = input.max_uses.unwrap_or(1);
    let hours = input.expires_in_hours.unwrap_or(7 * 24);
    let mut problems = Vec::new();
    if note.chars().count() > 200 {
        problems.push(("note", "Must be at most 200 characters"));
    }
    if !(1..=1000).contains(&max_uses) {
        problems.push(("maxUses", "Must be between 1 and 1000"));
    }
    if !(1..=30 * 24).contains(&hours) {
        problems.push(("expiresInHours", "Must be between 1 and 720"));
    }
    if !problems.is_empty() {
        return Err(ApiError::validation(problems));
    }
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).map_err(|error| ApiError::internal(error.to_string()))?;
    let code = hex::encode(bytes);
    let id = Uuid::now_v7();
    let mut tx = state.db.begin().await?;
    let invite = sqlx::query_as::<_, Invite>(concat!(
        "INSERT INTO instance_invites (id, code_hash, created_by, note, max_uses, expires_at)
         VALUES ($1, $2, $3, $4, $5, now() + make_interval(hours => $6))
         RETURNING ",
        invite_columns!()
    ))
    .bind(id)
    .bind(code_hash(&code))
    .bind(actor)
    .bind(note)
    .bind(max_uses)
    .bind(hours)
    .fetch_one(&mut *tx)
    .await?;
    audit::record(&mut tx, actor, id, "invite.create").await?;
    tx.commit().await?;
    Ok((StatusCode::CREATED, Json(CreatedInvite { code, invite })))
}

/// Revokes an invite. Accounts already created with it are unaffected.
async fn revoke_invite(
    State(state): State<AppState>,
    InstanceAdmin(actor): InstanceAdmin,
    Path(id): Path<Uuid>,
) -> ApiResult<StatusCode> {
    let mut tx = state.db.begin().await?;
    let found = sqlx::query(
        "UPDATE instance_invites SET revoked_at = coalesce(revoked_at, now()) WHERE id = $1",
    )
    .bind(id)
    .execute(&mut *tx)
    .await?;
    if found.rows_affected() == 0 {
        return Err(ApiError::not_found());
    }
    audit::record(&mut tx, actor, id, "invite.revoke").await?;
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wire_names_match_published_metadata_rules() {
        for policy in [
            Policy::Open,
            Policy::Invite,
            Policy::Application,
            Policy::Closed,
        ] {
            let wire = serde_json::to_value(policy).unwrap();
            assert!(crate::metadata::REGISTRATION_POLICIES.contains(&wire.as_str().unwrap()));
        }
    }
}
