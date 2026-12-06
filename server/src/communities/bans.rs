//! Community bans. `members.ban` bans an account the moderator outranks (or
//! one that is not a member), removing it from the community; a banned
//! account cannot join with an invite until the ban is lifted. Nobody can
//! ban the owner or themselves.

use axum::{extract::State, http::StatusCode};
use serde::{Deserialize, Serialize};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};
use uuid::Uuid;

use super::{members::require_actionable, record};
use crate::{
    AppState,
    api::{ApiError, ApiResult, Json, Page, PageQuery, Path, Query, key_cursor, parse_key_cursor},
    auth::Authenticated,
    metadata,
    permissions::{self, Need, Permission},
};

#[derive(Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub(super) struct Ban {
    user_id: Uuid,
    username: String,
    reason: String,
    banned_by: Option<Uuid>,
    #[serde(with = "time::serde::rfc3339")]
    created_at: OffsetDateTime,
}

/// `GET /api/v1/communities/{id}/bans`: newest first; needs `members.ban`.
/// The cursor carries the last ban's time and account, so lifting that ban
/// meanwhile does not end the listing.
pub(super) async fn list(
    State(state): State<AppState>,
    user: Authenticated,
    Path(id): Path<Uuid>,
    Query(page): Query<PageQuery>,
) -> ApiResult<Json<Page<Ban>>> {
    let after = page
        .cursor
        .as_deref()
        .map(parse_key_cursor)
        .transpose()?
        .map(|(at, user)| {
            OffsetDateTime::parse(&at, &Rfc3339)
                .map(|at| (at, user))
                .map_err(|_| ApiError::invalid_request("Invalid cursor"))
        })
        .transpose()?;
    let (after_at, after_user) = after.unzip();
    let mut conn = state.db.acquire().await?;
    permissions::check(
        &mut conn,
        id,
        user.user_id,
        Need::Permission(Permission::MembersBan),
    )
    .await?;
    let bans: Vec<Ban> = sqlx::query_as(
        "SELECT b.user_id, u.username, b.reason, b.banned_by, b.created_at
         FROM community_bans b JOIN users u ON u.id = b.user_id
         WHERE b.community_id = $1
           AND ($2::timestamptz IS NULL OR (b.created_at, b.user_id) < ($2, $3::uuid))
         ORDER BY b.created_at DESC, b.user_id DESC
         LIMIT $4",
    )
    .bind(id)
    .bind(after_at)
    .bind(after_user)
    .bind(page.fetch_limit())
    .fetch_all(&mut *conn)
    .await?;
    Ok(Json(Page::from_rows(bans, &page, |ban| {
        key_cursor(
            &ban.created_at.format(&Rfc3339).unwrap_or_default(),
            ban.user_id,
        )
    })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct NewBan {
    user_id: Uuid,
    #[serde(default)]
    reason: String,
}

/// `POST /api/v1/communities/{id}/bans`: bans and removes the account.
/// Banning again replaces the reason.
pub(super) async fn create(
    State(state): State<AppState>,
    user: Authenticated,
    Path(id): Path<Uuid>,
    Json(input): Json<NewBan>,
) -> ApiResult<StatusCode> {
    let reason = input.reason.trim().to_owned();
    if !metadata::multi_line_ok(&reason, 200) {
        return Err(ApiError::validation([(
            "reason",
            "Must be at most 200 characters",
        )]));
    }
    if input.user_id == user.user_id {
        return Err(ApiError::validation([(
            "userId",
            "You cannot ban yourself",
        )]));
    }
    let mut tx = state.db.begin().await?;
    let me = permissions::check(
        &mut tx,
        id,
        user.user_id,
        Need::Permission(Permission::MembersBan),
    )
    .await?;
    let member: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM community_members WHERE community_id = $1 AND user_id = $2)",
    )
    .bind(id)
    .bind(input.user_id)
    .fetch_one(&mut *tx)
    .await?;
    if member {
        // Members need a lower rank; the owner never has one.
        require_actionable(&mut tx, &me, input.user_id).await?;
    } else {
        let exists: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM users WHERE id = $1)")
            .bind(input.user_id)
            .fetch_one(&mut *tx)
            .await?;
        if !exists {
            return Err(ApiError::not_found());
        }
    }
    sqlx::query(
        "INSERT INTO community_bans (community_id, user_id, banned_by, reason)
         VALUES ($1, $2, $3, $4)
         ON CONFLICT (community_id, user_id)
         DO UPDATE SET reason = EXCLUDED.reason, banned_by = EXCLUDED.banned_by",
    )
    .bind(id)
    .bind(input.user_id)
    .bind(user.user_id)
    .bind(&reason)
    .execute(&mut *tx)
    .await?;
    let removed =
        sqlx::query("DELETE FROM community_members WHERE community_id = $1 AND user_id = $2")
            .bind(id)
            .bind(input.user_id)
            .execute(&mut *tx)
            .await?
            .rows_affected()
            > 0;
    record(&mut tx, id, user.user_id, "member.ban", Some(input.user_id)).await?;
    if removed {
        crate::webhooks::outbox::member(
            &mut tx,
            state.instance_id,
            id,
            input.user_id,
            "member.left",
            ("reason", "banned"),
        )
        .await?;
    }
    tx.commit().await?;
    crate::voice::nudge(&state);
    Ok(StatusCode::NO_CONTENT)
}

/// `DELETE /api/v1/communities/{id}/bans/{user_id}`: lifts a ban. The
/// account may then rejoin with an invite.
pub(super) async fn remove(
    State(state): State<AppState>,
    user: Authenticated,
    Path((id, target)): Path<(Uuid, Uuid)>,
) -> ApiResult<StatusCode> {
    let mut tx = state.db.begin().await?;
    permissions::check(
        &mut tx,
        id,
        user.user_id,
        Need::Permission(Permission::MembersBan),
    )
    .await?;
    let lifted = sqlx::query("DELETE FROM community_bans WHERE community_id = $1 AND user_id = $2")
        .bind(id)
        .bind(target)
        .execute(&mut *tx)
        .await?;
    if lifted.rows_affected() == 0 {
        return Err(ApiError::not_found());
    }
    record(&mut tx, id, user.user_id, "member.unban", Some(target)).await?;
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Whether `user` is banned from `community`.
pub(crate) async fn is_banned(
    conn: &mut sqlx::PgConnection,
    community: Uuid,
    user: Uuid,
) -> Result<bool, sqlx::Error> {
    sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM community_bans WHERE community_id = $1 AND user_id = $2)",
    )
    .bind(community)
    .bind(user)
    .fetch_one(conn)
    .await
}

pub(crate) fn banned() -> ApiError {
    ApiError::new(
        StatusCode::FORBIDDEN,
        "banned",
        "You are banned from this community",
    )
}
