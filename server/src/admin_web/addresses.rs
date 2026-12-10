//! Sign-in addresses for instance administrators, as tags only. No route here
//! returns an address: administrators match accounts by tag and sign out
//! everyone on a tag.

use axum::extract::State;
use serde::Serialize;
use sqlx::types::Json as SqlJson;
use time::OffsetDateTime;
use uuid::Uuid;

use crate::{
    AppState,
    api::{ApiError, ApiResult, Json, Path},
    auth::{Authenticated, InstanceAdmin, address_tags},
};

/// Most addresses `list_shared` returns, and most accounts shown per address.
const LIMIT: i64 = 100;

#[derive(Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct AccountRef {
    id: Uuid,
    username: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct AdminSession {
    id: Uuid,
    #[serde(with = "time::serde::rfc3339")]
    created_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339")]
    last_used_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339")]
    expires_at: OffsetDateTime,
    user_agent: Option<String>,
    address_tag: Option<String>,
    network_tag: Option<String>,
    family: Option<&'static str>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct UserAddress {
    tag: String,
    network_tag: String,
    family: &'static str,
    /// The user's active sessions on this address.
    sessions: i64,
    #[serde(with = "time::serde::rfc3339")]
    last_used_at: OffsetDateTime,
    /// Other accounts with a session on this address still on record.
    other_accounts: Vec<AccountRef>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct UserSessions {
    sessions: Vec<AdminSession>,
    addresses: Vec<UserAddress>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct SharedAddress {
    tag: String,
    network_tag: String,
    family: &'static str,
    active_sessions: i64,
    #[serde(with = "time::serde::rfc3339")]
    last_used_at: OffsetDateTime,
    accounts: Vec<AccountRef>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct TagAccount {
    id: Uuid,
    username: String,
    active_sessions: i64,
    #[serde(with = "time::serde::rfc3339")]
    last_used_at: OffsetDateTime,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct TagLookup {
    tag: String,
    /// `address` for one address, `network` for a /24 or /64.
    kind: &'static str,
    family: &'static str,
    /// Across every matching account, not only those listed.
    active_sessions: i64,
    account_count: i64,
    /// The most recently active, at most 100.
    accounts: Vec<TagAccount>,
}

#[derive(Serialize)]
pub(super) struct Revoked {
    revoked: u64,
}

fn family(code: i32) -> &'static str {
    if code == 6 { "IPv6" } else { "IPv4" }
}

fn tag_param(text: &str) -> ApiResult<address_tags::Tag> {
    address_tags::parse(text).ok_or_else(|| ApiError::invalid_request("Not an address tag"))
}

/// `GET /api/v1/admin/users/{id}/sessions`: the account's active sessions and
/// the addresses they use, each with the other accounts seen on it.
pub(super) async fn user_sessions(
    State(state): State<AppState>,
    _: InstanceAdmin,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<UserSessions>> {
    let exists: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM users WHERE id = $1)")
        .bind(id)
        .fetch_one(&state.db)
        .await?;
    if !exists {
        return Err(ApiError::not_found());
    }
    type SessionRow = (
        Uuid,
        OffsetDateTime,
        OffsetDateTime,
        OffsetDateTime,
        Option<String>,
        Option<Vec<u8>>,
        Option<Vec<u8>>,
        Option<i32>,
    );
    let rows: Vec<SessionRow> = sqlx::query_as(
        "SELECT id, created_at, last_used_at, expires_at, user_agent, address_tag, network_tag,
                address_family(ip_address)
         FROM user_sessions
         WHERE user_id = $1 AND revoked_at IS NULL AND expires_at > now()
         ORDER BY last_used_at DESC, id DESC",
    )
    .bind(id)
    .fetch_all(&state.db)
    .await?;
    let sessions = rows
        .into_iter()
        .map(
            |(id, created_at, last_used_at, expires_at, user_agent, address, network, fam)| {
                AdminSession {
                    id,
                    created_at,
                    last_used_at,
                    expires_at,
                    user_agent,
                    address_tag: address.as_deref().map(address_tags::format),
                    network_tag: network.as_deref().map(address_tags::format),
                    family: address.as_ref().and(fam).map(family),
                }
            },
        )
        .collect();

    type AddressRow = (
        Vec<u8>,
        Vec<u8>,
        i32,
        i64,
        OffsetDateTime,
        SqlJson<Vec<AccountRef>>,
    );
    let rows: Vec<AddressRow> = sqlx::query_as(
        "SELECT s.address_tag, (array_agg(s.network_tag))[1], COALESCE(max(address_family(s.ip_address)), 4),
                count(*), max(s.last_used_at),
                COALESCE((
                    SELECT jsonb_agg(jsonb_build_object('id', o.id, 'username', o.username)
                                     ORDER BY o.username)
                    FROM (SELECT DISTINCT u.id, u.username
                          FROM user_sessions x JOIN users u ON u.id = x.user_id
                          WHERE x.address_tag = s.address_tag AND x.user_id <> $1
                          ORDER BY u.username LIMIT $2) o
                ), '[]'::jsonb)
         FROM user_sessions s
         WHERE s.user_id = $1 AND s.address_tag IS NOT NULL
           AND s.revoked_at IS NULL AND s.expires_at > now()
         GROUP BY s.address_tag
         ORDER BY max(s.last_used_at) DESC",
    )
    .bind(id)
    .bind(LIMIT)
    .fetch_all(&state.db)
    .await?;
    let addresses = rows
        .into_iter()
        .map(
            |(tag, network, fam, sessions, last_used_at, SqlJson(others))| UserAddress {
                tag: address_tags::format(&tag),
                network_tag: address_tags::format(&network),
                family: family(fam),
                sessions,
                last_used_at,
                other_accounts: others,
            },
        )
        .collect();
    Ok(Json(UserSessions {
        sessions,
        addresses,
    }))
}

/// `GET /api/v1/admin/addresses`: addresses that more than one account
/// signed in from, most recently used first, at most `LIMIT`.
pub(super) async fn list_shared(
    State(state): State<AppState>,
    _: InstanceAdmin,
) -> ApiResult<Json<Vec<SharedAddress>>> {
    type Row = (
        Vec<u8>,
        Vec<u8>,
        i32,
        i64,
        OffsetDateTime,
        SqlJson<Vec<AccountRef>>,
    );
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT s.address_tag, (array_agg(s.network_tag))[1], COALESCE(max(address_family(s.ip_address)), 4),
                count(*) FILTER (WHERE s.revoked_at IS NULL AND s.expires_at > now()),
                max(s.last_used_at),
                COALESCE((
                    SELECT jsonb_agg(jsonb_build_object('id', o.id, 'username', o.username)
                                     ORDER BY o.username)
                    FROM (SELECT DISTINCT u.id, u.username
                          FROM user_sessions x JOIN users u ON u.id = x.user_id
                          WHERE x.address_tag = s.address_tag
                          ORDER BY u.username LIMIT $1) o
                ), '[]'::jsonb)
         FROM user_sessions s
         WHERE s.address_tag IS NOT NULL
         GROUP BY s.address_tag
         HAVING count(DISTINCT s.user_id) > 1
         ORDER BY max(s.last_used_at) DESC
         LIMIT $1",
    )
    .bind(LIMIT)
    .fetch_all(&state.db)
    .await?;
    Ok(Json(
        rows.into_iter()
            .map(
                |(tag, network, fam, active_sessions, last_used_at, SqlJson(accounts))| {
                    SharedAddress {
                        tag: address_tags::format(&tag),
                        network_tag: address_tags::format(&network),
                        family: family(fam),
                        active_sessions,
                        last_used_at,
                        accounts,
                    }
                },
            )
            .collect(),
    ))
}

/// `GET /api/v1/admin/addresses/{tag}`: the accounts seen on an address or
/// network tag. `404` when no session on record has it.
pub(super) async fn lookup(
    State(state): State<AppState>,
    _: InstanceAdmin,
    Path(tag): Path<String>,
) -> ApiResult<Json<TagLookup>> {
    let tag = tag_param(&tag)?;
    // Totals cover every matching session; only the account list is bounded.
    let (sessions, active_sessions, account_count, exact, fam): (i64, i64, i64, Option<bool>, i32) =
        sqlx::query_as(
            "SELECT count(*),
                    count(*) FILTER (WHERE revoked_at IS NULL AND expires_at > now()),
                    count(DISTINCT user_id), bool_or(address_tag = $1),
                    COALESCE(max(address_family(ip_address)), 4)
             FROM user_sessions
             WHERE address_tag = $1 OR network_tag = $1",
        )
        .bind(&tag[..])
        .fetch_one(&state.db)
        .await?;
    if sessions == 0 {
        return Err(ApiError::not_found());
    }
    let rows: Vec<(Uuid, String, i64, OffsetDateTime)> = sqlx::query_as(
        "SELECT u.id, u.username,
                count(*) FILTER (WHERE s.revoked_at IS NULL AND s.expires_at > now()),
                max(s.last_used_at)
         FROM user_sessions s JOIN users u ON u.id = s.user_id
         WHERE s.address_tag = $1 OR s.network_tag = $1
         GROUP BY u.id, u.username
         ORDER BY max(s.last_used_at) DESC, u.id
         LIMIT $2",
    )
    .bind(&tag[..])
    .bind(LIMIT)
    .fetch_all(&state.db)
    .await?;
    Ok(Json(TagLookup {
        tag: address_tags::format(&tag),
        kind: if exact.unwrap_or(false) {
            "address"
        } else {
            "network"
        },
        family: family(fam),
        active_sessions,
        account_count,
        accounts: rows
            .into_iter()
            .map(|(id, username, active_sessions, last_used_at)| TagAccount {
                id,
                username,
                active_sessions,
                last_used_at,
            })
            .collect(),
    }))
}

/// `POST /api/v1/admin/addresses/{tag}/sessions/revoke`: signs out every
/// active session on an address or network tag, except the caller's own, and
/// audits `address.sessions.revoke` once per account signed out.
pub(super) async fn revoke(
    State(state): State<AppState>,
    session: Authenticated,
    Path(tag): Path<String>,
) -> ApiResult<Json<Revoked>> {
    if !session.is_instance_admin {
        return Err(ApiError::forbidden());
    }
    let tag = tag_param(&tag)?;
    let mut tx = state.db.begin().await?;
    let users: Vec<Uuid> = sqlx::query_scalar(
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
    let mut accounts = users;
    accounts.sort_unstable();
    accounts.dedup();
    for account in accounts {
        crate::audit::record(&mut tx, session.user_id, account, "address.sessions.revoke").await?;
    }
    tx.commit().await?;
    Ok(Json(Revoked { revoked }))
}
