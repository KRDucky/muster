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
use sqlx::{PgPool, Postgres, Transaction};
use time::OffsetDateTime;
use uuid::Uuid;

use crate::{
    AppState,
    api::{ApiError, ApiResult, ClientIp, Json, Page, PageQuery, Path, Query},
    audit,
    auth::{InstanceAdmin, allow_registration, hash_password, password_problem},
    invite_code,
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

/// The invite a registration used.
#[derive(Clone, Copy)]
enum Used {
    None,
    Instance(Uuid),
    /// Locked, not yet used: `admit` uses it once the account exists.
    Community {
        community: Uuid,
        invite: Uuid,
    },
}

/// Looks `code` up as a server invite (and uses it), then as a community
/// invite (and locks it), inside the caller's transaction, so a
/// registration that fails afterwards uses neither. `None` if neither is
/// usable.
async fn use_invite(
    tx: &mut Transaction<'_, Postgres>,
    code: &str,
) -> Result<Option<Used>, sqlx::Error> {
    if let Some(id) = consume_invite(tx, code).await? {
        return Ok(Some(Used::Instance(id)));
    }
    let Some(hash) = invite_code::hash(code) else {
        return Ok(None);
    };
    Ok(crate::communities::invites::lock_usable_invite(tx, &hash)
        .await?
        .map(|(community, invite)| Used::Community { community, invite }))
}

/// Uses one invite if it is valid, inside the caller's transaction, so a
/// registration that fails afterwards does not use it up.
async fn consume_invite(
    tx: &mut Transaction<'_, Postgres>,
    code: &str,
) -> Result<Option<Uuid>, sqlx::Error> {
    let Some(hash) = invite_code::hash(code) else {
        return Ok(None);
    };
    sqlx::query_scalar(
        "UPDATE instance_invites SET uses = uses + 1
         WHERE code_hash = $1 AND revoked_at IS NULL AND expires_at > now() AND uses < max_uses
         RETURNING id",
    )
    .bind(hash)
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
#[serde(rename_all = "camelCase")]
pub(crate) struct Registered {
    pub(crate) id: Uuid,
    /// `active`: sign in now. `pending`: an administrator must approve first.
    pub(crate) status: &'static str,
    /// The community a community invite made the account a member of.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) joined_community_id: Option<Uuid>,
}

pub(crate) fn registration_closed() -> ApiError {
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
    let account = NewAccount::new(
        &input.username,
        &input.display_name,
        input.email.as_deref(),
        input.invite_code.as_deref(),
        input.message.as_deref(),
    );
    let mut problems = account.problems();
    if let Some(problem) = password_problem(&input.password) {
        problems.push(("password", problem));
    }
    if !problems.is_empty() {
        return Err(ApiError::validation(problems));
    }
    let hash = hash_password(input.password)
        .await
        .map_err(|_| ApiError::unavailable("Server is busy; try again shortly"))?;

    let mut tx = state.db.begin().await?;
    let registered = create_account(
        &mut tx,
        &state.db,
        state.instance_id,
        client,
        &account,
        Some(&hash),
    )
    .await?;
    tx.commit().await?;
    Ok((StatusCode::CREATED, Json(registered)))
}

/// A self-service registration, trimmed but not yet validated.
pub(crate) struct NewAccount<'a> {
    username: String,
    display_name: &'a str,
    email: Option<&'a str>,
    invite_code: Option<&'a str>,
    message: &'a str,
}

impl<'a> NewAccount<'a> {
    pub(crate) fn new(
        username: &str,
        display_name: &'a str,
        email: Option<&'a str>,
        invite_code: Option<&'a str>,
        message: Option<&'a str>,
    ) -> Self {
        Self {
            username: username.trim().to_ascii_lowercase(),
            display_name: display_name.trim(),
            email: email.map(str::trim).filter(|email| !email.is_empty()),
            invite_code: invite_code.map(str::trim).filter(|code| !code.is_empty()),
            message: message.unwrap_or("").trim(),
        }
    }

    pub(crate) fn problems(&self) -> Vec<(&'static str, &'static str)> {
        let mut problems = profile_problems(self.display_name, self.email);
        if let Some(problem) = username_problem(&self.username) {
            problems.push(("username", problem));
        }
        if self.message.chars().count() > 2000 {
            problems.push(("message", "Must be at most 2000 characters"));
        }
        problems
    }
}

/// Creates a validated account under the current policy, inside the caller's
/// transaction. `password_hash` is `None` for accounts that sign in another
/// way (Steam). An invite is only used up if the transaction commits.
/// Refused from a banned address or network.
pub(crate) async fn create_account(
    tx: &mut Transaction<'_, Postgres>,
    db: &PgPool,
    instance_id: Uuid,
    client: std::net::IpAddr,
    account: &NewAccount<'_>,
    password_hash: Option<&str>,
) -> ApiResult<Registered> {
    crate::auth::address_bans::refuse_banned(tx, db, client).await?;
    // Re-read under a share lock: a policy change waits for this registration.
    let policy: Policy =
        sqlx::query_scalar("SELECT registration_policy FROM instance_settings FOR SHARE")
            .fetch_one(&mut **tx)
            .await?;
    let invite = match (policy, account.invite_code) {
        (Policy::Closed, _) => return Err(registration_closed()),
        (Policy::Invite, None) => {
            return Err(ApiError::validation([(
                "inviteCode",
                "An invite code is required",
            )]));
        }
        (_, None) => Used::None,
        (_, Some(code)) => use_invite(tx, code).await?.ok_or_else(|| {
            ApiError::validation([("inviteCode", "Invalid, expired or already used up")])
        })?,
    };
    let (invite_id, community_invite) = match invite {
        Used::None => (None, None),
        Used::Instance(id) => (Some(id), None),
        Used::Community { community, invite } => (None, Some((community, invite))),
    };
    let status = if !matches!(invite, Used::None) || policy == Policy::Open {
        "active"
    } else {
        "pending"
    };
    let id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO users (id, username, display_name, email, status, invite_id,
                            community_invite_id)
         VALUES ($1, $2, $3, $4, $5, $6, $7)",
    )
    .bind(id)
    .bind(&account.username)
    .bind(account.display_name)
    .bind(account.email)
    .bind(status)
    .bind(invite_id)
    .bind(community_invite.map(|(_, invite)| invite))
    .execute(&mut **tx)
    .await
    .map_err(|error| match &error {
        sqlx::Error::Database(db) if db.is_unique_violation() => {
            ApiError::conflict("Username or email already exists")
        }
        _ => ApiError::internal(error),
    })?;
    if let Some(hash) = password_hash {
        sqlx::query("INSERT INTO user_credentials (user_id, password_hash) VALUES ($1, $2)")
            .bind(id)
            .bind(hash)
            .execute(&mut **tx)
            .await?;
    }
    if status == "pending" {
        sqlx::query("INSERT INTO registration_applications (user_id, message) VALUES ($1, $2)")
            .bind(id)
            .bind(account.message)
            .execute(&mut **tx)
            .await?;
    }
    if let Some((community, invite)) = community_invite {
        crate::communities::invites::admit(tx, instance_id, community, Some(invite), id, "invite")
            .await?;
    }
    Ok(Registered {
        id,
        status,
        joined_community_id: community_invite.map(|(community, _)| community),
    })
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
    let (code, code_hash) = invite_code::generate()?;
    let id = Uuid::now_v7();
    let mut tx = state.db.begin().await?;
    let invite = sqlx::query_as::<_, Invite>(concat!(
        "INSERT INTO instance_invites (id, code_hash, created_by, note, max_uses, expires_at)
         VALUES ($1, $2, $3, $4, $5, now() + make_interval(hours => $6))
         RETURNING ",
        invite_columns!()
    ))
    .bind(id)
    .bind(code_hash)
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
