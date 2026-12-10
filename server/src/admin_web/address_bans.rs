//! Address bans for instance administrators. A ban names an address or
//! network tag (see `addresses`), never an address: while it is active,
//! sign-in and registration from that address or network are refused.

use axum::{extract::State, http::StatusCode};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use uuid::Uuid;

use crate::{
    AppState,
    api::{ApiError, ApiResult, ClientIp, Json, Path},
    auth::{Authenticated, InstanceAdmin, address_bans, address_tags},
};

/// Most bans `list` returns: active first, then the most recent.
const LIMIT: i64 = 200;

macro_rules! ban_select {
    () => {
        "SELECT b.id, b.tag, b.scope, b.family, b.reason, b.created_at,
        b.expires_at, b.lifted_at, b.hits, b.last_hit_at,
        c.id AS created_by_id, c.username AS created_by_username,
        l.id AS lifted_by_id, l.username AS lifted_by_username,
        (b.lifted_at IS NULL AND (b.expires_at IS NULL OR b.expires_at > now())) AS active
    FROM address_bans b
    LEFT JOIN users c ON c.id = b.created_by
    LEFT JOIN users l ON l.id = b.lifted_by"
    };
}

#[derive(sqlx::FromRow)]
struct BanRow {
    id: Uuid,
    tag: Vec<u8>,
    scope: String,
    family: i32,
    reason: String,
    created_at: OffsetDateTime,
    expires_at: Option<OffsetDateTime>,
    lifted_at: Option<OffsetDateTime>,
    hits: i64,
    last_hit_at: Option<OffsetDateTime>,
    created_by_id: Option<Uuid>,
    created_by_username: Option<String>,
    lifted_by_id: Option<Uuid>,
    lifted_by_username: Option<String>,
    active: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Admin {
    id: Uuid,
    username: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct AddressBan {
    id: Uuid,
    tag: String,
    /// `address` or `network` (a /24 or /64).
    scope: String,
    family: &'static str,
    reason: String,
    /// `null` once that administrator's account is deleted.
    created_by: Option<Admin>,
    #[serde(with = "time::serde::rfc3339")]
    created_at: OffsetDateTime,
    /// `null`: until lifted.
    #[serde(with = "time::serde::rfc3339::option")]
    expires_at: Option<OffsetDateTime>,
    #[serde(with = "time::serde::rfc3339::option")]
    lifted_at: Option<OffsetDateTime>,
    lifted_by: Option<Admin>,
    /// Sign-ins and registrations refused.
    hits: i64,
    #[serde(with = "time::serde::rfc3339::option")]
    last_hit_at: Option<OffsetDateTime>,
    active: bool,
}

fn admin(id: Option<Uuid>, username: Option<String>) -> Option<Admin> {
    Some(Admin {
        id: id?,
        username: username?,
    })
}

impl From<BanRow> for AddressBan {
    fn from(row: BanRow) -> Self {
        Self {
            id: row.id,
            tag: address_tags::format(&row.tag),
            scope: row.scope,
            family: if row.family == 6 { "IPv6" } else { "IPv4" },
            reason: row.reason,
            created_by: admin(row.created_by_id, row.created_by_username),
            created_at: row.created_at,
            expires_at: row.expires_at,
            lifted_at: row.lifted_at,
            lifted_by: admin(row.lifted_by_id, row.lifted_by_username),
            hits: row.hits,
            last_hit_at: row.last_hit_at,
            active: row.active,
        }
    }
}

async fn fetch(conn: &mut sqlx::PgConnection, id: Uuid) -> ApiResult<AddressBan> {
    let row = sqlx::query_as::<_, BanRow>(concat!(ban_select!(), " WHERE b.id = $1"))
        .bind(id)
        .fetch_optional(conn)
        .await?
        .ok_or_else(ApiError::not_found)?;
    Ok(row.into())
}

/// `GET /api/v1/admin/address-bans`: active bans first, then lifted and
/// expired ones, most recent first.
pub(super) async fn list(
    State(state): State<AppState>,
    _: InstanceAdmin,
) -> ApiResult<Json<Vec<AddressBan>>> {
    let rows = sqlx::query_as::<_, BanRow>(concat!(
        ban_select!(),
        " ORDER BY active DESC, b.created_at DESC, b.id LIMIT $1"
    ))
    .bind(LIMIT)
    .fetch_all(&state.db)
    .await?;
    Ok(Json(rows.into_iter().map(AddressBan::from).collect()))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct NewBan {
    tag: String,
    reason: String,
    /// Omitted or `null`: until lifted.
    expires_in_hours: Option<i32>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct CreatedBan {
    #[serde(flatten)]
    ban: AddressBan,
    /// Sessions signed out by the ban.
    revoked: u64,
}

/// `POST /api/v1/admin/address-bans`: bans an address or network tag and
/// signs out its active sessions, except the caller's own. Whether it is an
/// address or a network ban follows from the tag, which a session on record
/// must have.
pub(super) async fn create(
    State(state): State<AppState>,
    session: Authenticated,
    ClientIp(client): ClientIp,
    Json(input): Json<NewBan>,
) -> ApiResult<(StatusCode, Json<CreatedBan>)> {
    if !session.is_instance_admin {
        return Err(ApiError::forbidden());
    }
    let tag = address_tags::parse(&input.tag);
    let reason = input.reason.trim();
    let mut problems = Vec::new();
    if tag.is_none() {
        problems.push(("tag", "Not an address tag"));
    }
    if reason.is_empty() || reason.chars().count() > 500 {
        problems.push(("reason", "Must be between 1 and 500 characters"));
    }
    if input
        .expires_in_hours
        .is_some_and(|hours| !(1..=365 * 24).contains(&hours))
    {
        problems.push(("expiresInHours", "Must be between 1 and 8760"));
    }
    let Some(tag) = tag.filter(|_| problems.is_empty()) else {
        return Err(ApiError::validation(problems));
    };

    let mut tx = state.db.begin().await?;
    // Sign-ins in flight finish first; new ones wait for this ban.
    let key = address_bans::key_for_ban(&mut tx)
        .await
        .map_err(ApiError::internal)?;
    let own = address_tags::tags(&key, client);
    if tag == own.address || tag == own.network {
        return Err(ApiError::conflict(
            "This ban would cover the address you are using",
        ));
    }
    let (sessions, is_address, family): (i64, Option<bool>, i32) = sqlx::query_as(
        "SELECT count(*), bool_or(address_tag = $1),
                COALESCE(max(address_family(ip_address)), 4)
         FROM user_sessions WHERE address_tag = $1 OR network_tag = $1",
    )
    .bind(&tag[..])
    .fetch_one(&mut *tx)
    .await?;
    if sessions == 0 {
        return Err(ApiError::not_found());
    }
    let scope = if is_address == Some(true) {
        "address"
    } else {
        "network"
    };
    let already: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM address_bans
                        WHERE tag = $1 AND lifted_at IS NULL
                          AND (expires_at IS NULL OR expires_at > now()))",
    )
    .bind(&tag[..])
    .fetch_one(&mut *tx)
    .await?;
    if already {
        return Err(ApiError::conflict("This tag is already banned"));
    }
    let id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO address_bans (id, tag, scope, family, reason, created_by, expires_at)
         VALUES ($1, $2, $3, $4, $5, $6, now() + make_interval(hours => $7))",
    )
    .bind(id)
    .bind(&tag[..])
    .bind(scope)
    .bind(family)
    .bind(reason)
    .bind(session.user_id)
    .bind(input.expires_in_hours)
    .execute(&mut *tx)
    .await?;
    crate::audit::record(&mut tx, session.user_id, id, "address.ban").await?;
    let mut users: Vec<Uuid> = sqlx::query_scalar(
        "UPDATE user_sessions SET revoked_at = now()
         WHERE (address_tag = $1 OR network_tag = $1)
           AND revoked_at IS NULL AND expires_at > now() AND id <> $2
         RETURNING user_id",
    )
    .bind(&tag[..])
    .bind(session.session_id)
    .fetch_all(&mut *tx)
    .await?;
    let revoked = users.len() as u64;
    users.sort_unstable();
    users.dedup();
    for user in users {
        crate::audit::record(&mut tx, session.user_id, user, "address.sessions.revoke").await?;
    }
    let ban = fetch(&mut tx, id).await?;
    tx.commit().await?;
    Ok((StatusCode::CREATED, Json(CreatedBan { ban, revoked })))
}

/// `POST /api/v1/admin/address-bans/{id}/lift`: ends a ban now. Lifting a
/// lifted ban changes nothing.
pub(super) async fn lift(
    State(state): State<AppState>,
    InstanceAdmin(actor): InstanceAdmin,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<AddressBan>> {
    let mut tx = state.db.begin().await?;
    let lifted = sqlx::query(
        "UPDATE address_bans SET lifted_at = now(), lifted_by = $2
         WHERE id = $1 AND lifted_at IS NULL",
    )
    .bind(id)
    .bind(actor)
    .execute(&mut *tx)
    .await?;
    if lifted.rows_affected() == 1 {
        crate::audit::record(&mut tx, actor, id, "address.unban").await?;
    }
    let ban = fetch(&mut tx, id).await?;
    tx.commit().await?;
    Ok(Json(ban))
}
