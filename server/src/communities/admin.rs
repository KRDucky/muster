//! What an instance administrator may do to communities, and nothing more:
//! list them (metadata only), suspend and restore them, delete them, and
//! transfer their ownership. Each action is recorded in the instance audit
//! log and, while the community exists, in its own audit log, so members can
//! see that the instance acted. Instance administrators get no community
//! permissions; see `permissions`.

use axum::{
    Router,
    extract::State,
    http::StatusCode,
    routing::{delete, get, post},
};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use uuid::Uuid;

use super::{bans, record};
use crate::{
    AppState,
    api::{ApiError, ApiResult, Json, Page, PageQuery, Path, Query, key_cursor, parse_key_cursor},
    audit,
    auth::InstanceAdmin,
};

pub(super) fn router() -> Router<AppState> {
    Router::new()
        .route("/api/v1/admin/communities", get(list))
        .route("/api/v1/admin/communities/{id}", delete(remove))
        .route("/api/v1/admin/communities/{id}/suspend", post(suspend))
        .route("/api/v1/admin/communities/{id}/restore", post(restore))
        .route("/api/v1/admin/communities/{id}/owner", post(transfer))
}

#[derive(Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
struct AdminCommunity {
    id: Uuid,
    name: String,
    tag: String,
    owner_id: Uuid,
    owner_username: String,
    status: String,
    member_count: i64,
    #[serde(with = "time::serde::rfc3339")]
    created_at: OffsetDateTime,
    #[serde(skip)]
    sort_key: String,
}

/// `GET /api/v1/admin/communities`: every community by name, metadata only.
async fn list(
    State(state): State<AppState>,
    _: InstanceAdmin,
    Query(page): Query<PageQuery>,
) -> ApiResult<Json<Page<AdminCommunity>>> {
    let (after_key, after_id) = page
        .cursor
        .as_deref()
        .map(parse_key_cursor)
        .transpose()?
        .unzip();
    let rows: Vec<AdminCommunity> = sqlx::query_as(
        "SELECT c.id, c.name, c.tag, c.owner_id, u.username AS owner_username, c.status,
                c.created_at, lower(c.name) AS sort_key,
                (SELECT count(*) FROM community_members m WHERE m.community_id = c.id) AS member_count
         FROM communities c JOIN users u ON u.id = c.owner_id
         WHERE $1::text IS NULL OR (lower(c.name), c.id) > ($1, $2::uuid)
         ORDER BY lower(c.name), c.id
         LIMIT $3",
    )
    .bind(after_key)
    .bind(after_id)
    .bind(page.fetch_limit())
    .fetch_all(&state.db)
    .await?;
    Ok(Json(Page::from_rows(rows, &page, |community| {
        key_cursor(&community.sort_key, community.id)
    })))
}

async fn set_status(
    state: AppState,
    actor: uuid::Uuid,
    id: Uuid,
    status: &str,
    action: &'static str,
) -> ApiResult<StatusCode> {
    let mut tx = state.db.begin().await?;
    let found = sqlx::query("UPDATE communities SET status = $2, updated_at = now() WHERE id = $1")
        .bind(id)
        .bind(status)
        .execute(&mut *tx)
        .await?;
    if found.rows_affected() == 0 {
        return Err(ApiError::not_found());
    }
    audit::record(&mut tx, actor, id, action).await?;
    record(&mut tx, id, actor, action, None).await?;
    tx.commit().await?;
    crate::voice::nudge(&state);
    Ok(StatusCode::NO_CONTENT)
}

/// `POST /api/v1/admin/communities/{id}/suspend`: members can still see the
/// community and leave it, but nobody can change anything or join.
async fn suspend(
    State(state): State<AppState>,
    InstanceAdmin(actor): InstanceAdmin,
    Path(id): Path<Uuid>,
) -> ApiResult<StatusCode> {
    set_status(state, actor, id, "suspended", "community.suspend").await
}

async fn restore(
    State(state): State<AppState>,
    InstanceAdmin(actor): InstanceAdmin,
    Path(id): Path<Uuid>,
) -> ApiResult<StatusCode> {
    set_status(state, actor, id, "active", "community.restore").await
}

/// `DELETE /api/v1/admin/communities/{id}`: deletes the community and
/// everything in it.
async fn remove(
    State(state): State<AppState>,
    InstanceAdmin(actor): InstanceAdmin,
    Path(id): Path<Uuid>,
) -> ApiResult<StatusCode> {
    let mut tx = state.db.begin().await?;
    let found = sqlx::query("DELETE FROM communities WHERE id = $1")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    if found.rows_affected() == 0 {
        return Err(ApiError::not_found());
    }
    audit::record(&mut tx, actor, id, "community.delete").await?;
    tx.commit().await?;
    crate::voice::nudge(&state);
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct NewOwner {
    user_id: Uuid,
}

/// `POST /api/v1/admin/communities/{id}/owner`: hands the community to any
/// active account, for example when the owner's account is gone. The new
/// owner becomes a member if they were not one.
async fn transfer(
    State(state): State<AppState>,
    InstanceAdmin(actor): InstanceAdmin,
    Path(id): Path<Uuid>,
    Json(input): Json<NewOwner>,
) -> ApiResult<StatusCode> {
    let mut tx = state.db.begin().await?;
    let exists: Option<Uuid> =
        sqlx::query_scalar("SELECT id FROM communities WHERE id = $1 FOR UPDATE")
            .bind(id)
            .fetch_optional(&mut *tx)
            .await?;
    exists.ok_or_else(ApiError::not_found)?;
    let active: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM users
                        WHERE id = $1 AND status = 'active' AND bot_owner_id IS NULL)",
    )
    .bind(input.user_id)
    .fetch_one(&mut *tx)
    .await?;
    if !active {
        return Err(ApiError::validation([(
            "userId",
            "Must be an active account, not a bot",
        )]));
    }
    if bans::is_banned(&mut tx, id, input.user_id).await? {
        return Err(ApiError::validation([(
            "userId",
            "Is banned from this community; lift the ban first",
        )]));
    }
    sqlx::query(
        "INSERT INTO community_members (community_id, user_id) VALUES ($1, $2)
         ON CONFLICT DO NOTHING",
    )
    .bind(id)
    .bind(input.user_id)
    .execute(&mut *tx)
    .await?;
    sqlx::query("UPDATE communities SET owner_id = $2, updated_at = now() WHERE id = $1")
        .bind(id)
        .bind(input.user_id)
        .execute(&mut *tx)
        .await?;
    audit::record(&mut tx, actor, id, "community.owner.transfer").await?;
    record(&mut tx, id, actor, "owner.transfer", Some(input.user_id)).await?;
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}
