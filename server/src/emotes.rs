//! Custom emotes (Backend 07): a community's small images, written `:name:`
//! in messages. Members see and download them; `emotes.manage` adds,
//! renames and deletes them. Their bytes are stored like files (`files`)
//! and count against the community's storage quota.

use std::{
    sync::{Mutex, OnceLock},
    time::Duration,
};

use axum::{
    Router,
    body::Body,
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode, header},
    response::Response,
    routing::get,
};
use serde::{Deserialize, Serialize};
use sqlx::PgConnection;
use time::OffsetDateTime;
use uuid::Uuid;

use crate::{
    AppState,
    api::{ApiError, ApiResult, Json},
    auth::Authenticated,
    communities, files,
    permissions::{self, Need, Permission, Scope},
    rate_limit::FixedWindow,
};

/// Largest emote image, in bytes (also never above the instance's per-file
/// limit).
const MAX_EMOTE_BYTES: i64 = 256 * 1024;
/// Emotes per community.
const MAX_EMOTES: i64 = 200;
/// Emote uploads one account may start per `UPLOAD_WINDOW`.
const UPLOAD_LIMIT: u32 = 30;
const UPLOAD_WINDOW: Duration = Duration::from_secs(10 * 60);

pub(crate) fn router() -> Router<AppState> {
    Router::new()
        .route("/api/v1/communities/{id}/emotes", get(list).post(create))
        .route(
            "/api/v1/emotes/{id}",
            get(image).patch(rename).delete(remove),
        )
}

#[derive(Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
struct Emote {
    id: Uuid,
    community_id: Uuid,
    name: String,
    /// The image, downloaded with the caller's session.
    url: String,
    /// A GIF, which may move.
    animated: bool,
    #[serde(with = "time::serde::rfc3339")]
    created_at: OffsetDateTime,
}

/// The columns of `Emote` for emotes `e`.
macro_rules! emote_columns {
    () => {
        "e.id, e.community_id, e.name, '/api/v1/emotes/' || e.id AS url,
         e.content_type = 'image/gif' AS animated, e.created_at"
    };
}

fn name_problem(name: &str) -> Option<&'static str> {
    let ok = (2..=32).contains(&name.len())
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_');
    (!ok).then_some("2 to 32 letters, digits or underscores")
}

fn name_taken() -> ApiError {
    ApiError::conflict("This community already has an emote with that name")
}

fn allow_upload(user: Uuid) -> bool {
    static LIMITER: OnceLock<Mutex<FixedWindow<Uuid>>> = OnceLock::new();
    LIMITER
        .get_or_init(|| Mutex::new(FixedWindow::new(UPLOAD_LIMIT, UPLOAD_WINDOW)))
        .lock()
        .is_ok_and(|mut limiter| limiter.hit(user))
}

/// `GET /api/v1/communities/{id}/emotes`: every emote, by name.
async fn list(
    State(state): State<AppState>,
    session: Authenticated,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Vec<Emote>>> {
    let mut tx = state.db.begin().await?;
    permissions::check_in_shared(&mut tx, id, session.user_id, Scope::Community, Need::View)
        .await?;
    let emotes = sqlx::query_as(concat!(
        "SELECT ",
        emote_columns!(),
        " FROM emotes e WHERE e.community_id = $1 ORDER BY lower(e.name)"
    ))
    .bind(id)
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(Json(emotes))
}

/// Checks that `user` may add an emote of `pending` bytes named `name` to
/// `community` now; returns the size limit.
async fn admit(
    conn: &mut PgConnection,
    community: Uuid,
    user: Uuid,
    name: &str,
    pending: i64,
) -> ApiResult<i64> {
    permissions::check_in_shared(
        conn,
        community,
        user,
        Scope::Community,
        Need::Permission(Permission::EmotesManage),
    )
    .await?;
    let limits = files::limits(conn).await?;
    let max = MAX_EMOTE_BYTES.min(limits.max_upload_bytes);
    if pending > max {
        return Err(files::too_large(max));
    }
    let (count, taken): (i64, bool) = sqlx::query_as(
        "SELECT count(*), coalesce(bool_or(lower(name) = lower($2)), false)
         FROM emotes WHERE community_id = $1",
    )
    .bind(community)
    .bind(name)
    .fetch_one(&mut *conn)
    .await?;
    if taken {
        return Err(name_taken());
    }
    if count >= MAX_EMOTES {
        return Err(ApiError::conflict(
            "This community has the most emotes it may have",
        ));
    }
    let used = files::used(conn, community).await?;
    if used.saturating_add(pending) > limits.community_storage_bytes {
        return Err(files::storage_full());
    }
    Ok(max)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct NewEmote {
    name: String,
}

/// `POST /api/v1/communities/{id}/emotes?name=`: the request body is the
/// image (PNG, JPEG, GIF or WebP). `201` with the emote.
async fn create(
    State(state): State<AppState>,
    session: Authenticated,
    Path(community): Path<Uuid>,
    Query(query): Query<NewEmote>,
    headers: HeaderMap,
    body: Body,
) -> ApiResult<(StatusCode, Json<Emote>)> {
    let name = query.name;
    if let Some(problem) = name_problem(&name) {
        return Err(ApiError::validation([("name", problem)]));
    }
    let declared = headers
        .get(header::CONTENT_LENGTH)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse::<i64>().ok())
        .unwrap_or(0);
    let mut tx = state.db.begin().await?;
    let max = admit(&mut tx, community, session.user_id, &name, declared).await?;
    tx.rollback().await?;
    if !allow_upload(session.user_id) {
        return Err(ApiError::rate_limited());
    }

    let id = Uuid::now_v7();
    let stored = match files::store(&state.storage, &files::object_key(id), body, max).await {
        Ok(stored) if stored.kind == "image" => stored,
        Ok(_) => {
            files::abandon(&state.db, &state.storage, id).await;
            return Err(ApiError::validation([(
                "body",
                "Emotes must be PNG, JPEG, GIF or WebP images",
            )]));
        }
        Err(error) => {
            files::abandon(&state.db, &state.storage, id).await;
            return Err(error);
        }
    };
    let recorded = record(&state, id, community, session.user_id, &name, &stored).await;
    if recorded.is_err() {
        files::abandon(&state.db, &state.storage, id).await;
    }
    let emote = recorded?;
    Ok((StatusCode::CREATED, Json(emote)))
}

/// Records a stored emote, checking permission, name, count and quota again
/// now that its size is known.
async fn record(
    state: &AppState,
    id: Uuid,
    community: Uuid,
    creator: Uuid,
    name: &str,
    stored: &files::Stored,
) -> ApiResult<Emote> {
    let mut tx = state.db.begin().await?;
    files::lock_quota(&mut tx, community).await?;
    admit(&mut tx, community, creator, name, stored.size).await?;
    let inserted = sqlx::query(
        "INSERT INTO emotes (id, community_id, name, creator_id, size_bytes, sha256, content_type)
         VALUES ($1, $2, $3, $4, $5, $6, $7)",
    )
    .bind(id)
    .bind(community)
    .bind(name)
    .bind(creator)
    .bind(stored.size)
    .bind(&stored.sha256)
    .bind(stored.content_type)
    .execute(&mut *tx)
    .await;
    match inserted {
        Err(sqlx::Error::Database(db)) if db.is_unique_violation() => return Err(name_taken()),
        other => other?,
    };
    communities::record(&mut tx, community, creator, "emote.create", Some(id)).await?;
    let emote = load(&mut tx, id).await?;
    tx.commit().await?;
    Ok(emote)
}

async fn load(conn: &mut PgConnection, id: Uuid) -> ApiResult<Emote> {
    sqlx::query_as(concat!(
        "SELECT ",
        emote_columns!(),
        " FROM emotes e WHERE e.id = $1"
    ))
    .bind(id)
    .fetch_optional(conn)
    .await?
    .ok_or_else(ApiError::not_found)
}

/// The community of emote `id`; `404` if there is none.
async fn community_of(conn: &mut PgConnection, id: Uuid) -> ApiResult<Uuid> {
    sqlx::query_scalar("SELECT community_id FROM emotes WHERE id = $1")
        .bind(id)
        .fetch_optional(conn)
        .await?
        .ok_or_else(ApiError::not_found)
}

/// `GET /api/v1/emotes/{id}`: the image, for members of its community.
async fn image(
    State(state): State<AppState>,
    session: Authenticated,
    Path(id): Path<Uuid>,
    headers: HeaderMap,
) -> ApiResult<Response> {
    let mut tx = state.db.begin().await?;
    let community = community_of(&mut tx, id).await?;
    permissions::check_in_shared(
        &mut tx,
        community,
        session.user_id,
        Scope::Community,
        Need::View,
    )
    .await?;
    let (name, size, content_type): (String, i64, String) =
        sqlx::query_as("SELECT name, size_bytes, content_type FROM emotes WHERE id = $1")
            .bind(id)
            .fetch_one(&mut *tx)
            .await?;
    tx.commit().await?;
    files::serve(&state.storage, id, size, &content_type, &name, &headers).await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Rename {
    name: String,
}

/// `PATCH /api/v1/emotes/{id}` `{ name }`: `emotes.manage`.
async fn rename(
    State(state): State<AppState>,
    session: Authenticated,
    Path(id): Path<Uuid>,
    Json(input): Json<Rename>,
) -> ApiResult<Json<Emote>> {
    if let Some(problem) = name_problem(&input.name) {
        return Err(ApiError::validation([("name", problem)]));
    }
    let mut tx = state.db.begin().await?;
    let community = community_of(&mut tx, id).await?;
    permissions::check_in_shared(
        &mut tx,
        community,
        session.user_id,
        Scope::Community,
        Need::Permission(Permission::EmotesManage),
    )
    .await?;
    let renamed = sqlx::query("UPDATE emotes SET name = $2 WHERE id = $1")
        .bind(id)
        .bind(&input.name)
        .execute(&mut *tx)
        .await;
    match renamed {
        Err(sqlx::Error::Database(db)) if db.is_unique_violation() => return Err(name_taken()),
        other => other?,
    };
    communities::record(
        &mut tx,
        community,
        session.user_id,
        "emote.rename",
        Some(id),
    )
    .await?;
    let emote = load(&mut tx, id).await?;
    tx.commit().await?;
    Ok(Json(emote))
}

/// `DELETE /api/v1/emotes/{id}`: `emotes.manage`. Its image is removed by
/// the file cleanup.
async fn remove(
    State(state): State<AppState>,
    session: Authenticated,
    Path(id): Path<Uuid>,
) -> ApiResult<StatusCode> {
    let mut tx = state.db.begin().await?;
    let community = community_of(&mut tx, id).await?;
    permissions::check_in_shared(
        &mut tx,
        community,
        session.user_id,
        Scope::Community,
        Need::Permission(Permission::EmotesManage),
    )
    .await?;
    sqlx::query("DELETE FROM emotes WHERE id = $1")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    communities::record(
        &mut tx,
        community,
        session.user_id,
        "emote.delete",
        Some(id),
    )
    .await?;
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use super::name_problem;

    #[test]
    fn names_are_what_clients_parse_between_colons() {
        for ok in ["o7", "gg", "salute_2", &"x".repeat(32)] {
            assert_eq!(name_problem(ok), None, "{ok}");
        }
        for bad in [
            "x",
            "",
            "has space",
            "colon:",
            "dash-ed",
            "é7",
            &"x".repeat(33),
        ] {
            assert!(name_problem(bad).is_some(), "{bad}");
        }
    }
}
