//! Custom icons (design 2026-12-12 "Group strip and custom icons"): a
//! community's icon and each group's, set by those who manage them
//! (`community.manage` for the community, `channels.manage` in the group for
//! a group) and seen by members. Stored like emotes: the server detects the
//! image type, the bytes count against the community's storage, and a
//! replaced or removed icon's bytes are queued for deletion by the trigger.

use std::{
    sync::{Mutex, OnceLock},
    time::Duration,
};

use axum::{
    body::Body,
    extract::State,
    http::{HeaderMap, StatusCode, header},
    response::Response,
};
use serde::Serialize;
use sqlx::PgConnection;
use uuid::Uuid;

use super::record;
use crate::{
    AppState,
    api::{ApiError, ApiResult, Json, Path},
    auth::Authenticated,
    files,
    permissions::{self, Need, Permission, Scope},
    rate_limit::FixedWindow,
};

/// The largest icon accepted: the emote limit.
const MAX_ICON_BYTES: i64 = 256 * 1024;
/// Icon uploads one account may start per `UPLOAD_WINDOW` (as for emotes).
const UPLOAD_LIMIT: u32 = 30;
const UPLOAD_WINDOW: Duration = Duration::from_secs(10 * 60);

fn allow_upload(user: Uuid) -> bool {
    static LIMITER: OnceLock<Mutex<FixedWindow<Uuid>>> = OnceLock::new();
    LIMITER
        .get_or_init(|| Mutex::new(FixedWindow::new(UPLOAD_LIMIT, UPLOAD_WINDOW)))
        .lock()
        .is_ok_and(|mut limiter| limiter.hit(user))
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Set {
    icon_id: Uuid,
}

/// Whose icon: the community's, or one of its groups'.
#[derive(Clone, Copy)]
struct Owner {
    community: Uuid,
    group: Option<Uuid>,
}

impl Owner {
    fn audit(self, removed: bool) -> &'static str {
        match (self.group.is_some(), removed) {
            (false, false) => "community.icon.update",
            (false, true) => "community.icon.remove",
            (true, false) => "group.icon.update",
            (true, true) => "group.icon.remove",
        }
    }
}

/// Checks who may change the icon, and that the group exists. Takes the
/// community lock, so it comes before touching any icon row (the order group
/// and community deletion lock in).
async fn authorize(conn: &mut PgConnection, owner: Owner, user: Uuid) -> ApiResult<()> {
    match owner.group {
        None => {
            permissions::check_in_shared(
                conn,
                owner.community,
                user,
                Scope::Community,
                Need::Permission(Permission::CommunityManage),
            )
            .await?;
        }
        Some(group) => {
            permissions::check_in_shared(
                conn,
                owner.community,
                user,
                Scope::Group(group),
                Need::Permission(Permission::ChannelsManage),
            )
            // A group that does not exist is not_found there.
            .await?;
        }
    }
    Ok(())
}

/// That `pending` more bytes fit once `freed` bytes go; returns the size limit.
async fn room(
    conn: &mut PgConnection,
    community: Uuid,
    pending: i64,
    freed: i64,
) -> ApiResult<i64> {
    let limits = files::limits(conn).await?;
    let max = MAX_ICON_BYTES.min(limits.max_upload_bytes);
    if pending > max {
        return Err(files::too_large(max));
    }
    let used = files::used(conn, community).await?.saturating_sub(freed);
    if used.saturating_add(pending) > limits.community_storage_bytes {
        return Err(files::storage_full());
    }
    Ok(max)
}

async fn set(
    state: &AppState,
    owner: Owner,
    user: Uuid,
    headers: &HeaderMap,
    body: Body,
) -> ApiResult<Json<Set>> {
    let declared = headers
        .get(header::CONTENT_LENGTH)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse::<i64>().ok())
        .unwrap_or(0);
    let mut tx = state.db.begin().await?;
    authorize(&mut tx, owner, user).await?;
    // The icon being replaced goes, so its bytes do not count against the new one.
    let current: i64 = sqlx::query_scalar(
        "SELECT COALESCE(sum(size_bytes), 0)::bigint FROM icons
         WHERE community_id = $1 AND group_id IS NOT DISTINCT FROM $2",
    )
    .bind(owner.community)
    .bind(owner.group)
    .fetch_one(&mut *tx)
    .await?;
    let max = room(&mut tx, owner.community, declared, current).await?;
    tx.rollback().await?;
    if !allow_upload(user) {
        return Err(ApiError::rate_limited());
    }

    let id = Uuid::now_v7();
    let stored = match files::store(&state.storage, &files::object_key(id), body, max).await {
        Ok(stored) if stored.kind == "image" => stored,
        Ok(_) => {
            files::abandon(&state.db, &state.storage, id).await;
            return Err(ApiError::validation([(
                "body",
                "Icons must be PNG, JPEG, GIF or WebP images",
            )]));
        }
        Err(error) => {
            files::abandon(&state.db, &state.storage, id).await;
            return Err(error);
        }
    };
    let recorded = replace(state, owner, user, id, &stored).await;
    if recorded.is_err() {
        files::abandon(&state.db, &state.storage, id).await;
    }
    recorded?;
    Ok(Json(Set { icon_id: id }))
}

/// Swaps in a stored icon, checking permission and quota again now that its
/// size is known (the old icon's bytes no longer count).
async fn replace(
    state: &AppState,
    owner: Owner,
    user: Uuid,
    id: Uuid,
    stored: &files::Stored,
) -> ApiResult<()> {
    let mut tx = state.db.begin().await?;
    files::lock_quota(&mut tx, owner.community).await?;
    authorize(&mut tx, owner, user).await?;
    sqlx::query("DELETE FROM icons WHERE community_id = $1 AND group_id IS NOT DISTINCT FROM $2")
        .bind(owner.community)
        .bind(owner.group)
        .execute(&mut *tx)
        .await?;
    room(&mut tx, owner.community, stored.size, 0).await?;
    let inserted = sqlx::query(
        "INSERT INTO icons (id, community_id, group_id, size_bytes, sha256, content_type)
         VALUES ($1, $2, $3, $4, $5, $6)",
    )
    .bind(id)
    .bind(owner.community)
    .bind(owner.group)
    .bind(stored.size)
    .bind(&stored.sha256)
    .bind(stored.content_type)
    .execute(&mut *tx)
    .await;
    match inserted {
        Err(sqlx::Error::Database(db)) if db.is_unique_violation() => {
            return Err(ApiError::conflict(
                "The icon changed at the same time; try again",
            ));
        }
        other => other?,
    };
    record(
        &mut tx,
        owner.community,
        user,
        owner.audit(false),
        owner.group,
    )
    .await?;
    tx.commit().await?;
    Ok(())
}

async fn remove(state: &AppState, owner: Owner, user: Uuid) -> ApiResult<StatusCode> {
    let mut tx = state.db.begin().await?;
    // Removing frees space: no quota check, but the same lock as replacing.
    files::lock_quota(&mut tx, owner.community).await?;
    authorize(&mut tx, owner, user).await?;
    let removed = sqlx::query(
        "DELETE FROM icons WHERE community_id = $1 AND group_id IS NOT DISTINCT FROM $2",
    )
    .bind(owner.community)
    .bind(owner.group)
    .execute(&mut *tx)
    .await?
    .rows_affected();
    if removed == 0 {
        return Err(ApiError::not_found());
    }
    record(
        &mut tx,
        owner.community,
        user,
        owner.audit(true),
        owner.group,
    )
    .await?;
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

/// `PUT /api/v1/communities/{id}/icon`: the body is the image. `{ iconId }`.
pub(super) async fn set_community(
    State(state): State<AppState>,
    user: Authenticated,
    Path(id): Path<Uuid>,
    headers: HeaderMap,
    body: Body,
) -> ApiResult<Json<Set>> {
    set(
        &state,
        Owner {
            community: id,
            group: None,
        },
        user.user_id,
        &headers,
        body,
    )
    .await
}

/// `DELETE /api/v1/communities/{id}/icon`.
pub(super) async fn remove_community(
    State(state): State<AppState>,
    user: Authenticated,
    Path(id): Path<Uuid>,
) -> ApiResult<StatusCode> {
    remove(
        &state,
        Owner {
            community: id,
            group: None,
        },
        user.user_id,
    )
    .await
}

/// `PUT /api/v1/communities/{id}/groups/{group_id}/icon`.
pub(super) async fn set_group(
    State(state): State<AppState>,
    user: Authenticated,
    Path((id, group)): Path<(Uuid, Uuid)>,
    headers: HeaderMap,
    body: Body,
) -> ApiResult<Json<Set>> {
    set(
        &state,
        Owner {
            community: id,
            group: Some(group),
        },
        user.user_id,
        &headers,
        body,
    )
    .await
}

/// `DELETE /api/v1/communities/{id}/groups/{group_id}/icon`.
pub(super) async fn remove_group(
    State(state): State<AppState>,
    user: Authenticated,
    Path((id, group)): Path<(Uuid, Uuid)>,
) -> ApiResult<StatusCode> {
    remove(
        &state,
        Owner {
            community: id,
            group: Some(group),
        },
        user.user_id,
    )
    .await
}

/// `GET /api/v1/icons/{id}`: the image, for whoever can see its community.
pub(super) async fn image(
    State(state): State<AppState>,
    user: Authenticated,
    Path(id): Path<Uuid>,
    headers: HeaderMap,
) -> ApiResult<Response> {
    let mut tx = state.db.begin().await?;
    let (community, size, content_type): (Uuid, i64, String) =
        sqlx::query_as("SELECT community_id, size_bytes, content_type FROM icons WHERE id = $1")
            .bind(id)
            .fetch_optional(&mut *tx)
            .await?
            .ok_or_else(ApiError::not_found)?;
    permissions::check_in_shared(
        &mut tx,
        community,
        user.user_id,
        Scope::Community,
        Need::View,
    )
    .await?;
    tx.commit().await?;
    files::serve(&state.storage, id, size, &content_type, "icon", &headers).await
}
