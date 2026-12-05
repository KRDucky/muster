//! Message attachments: a file is uploaded to a channel first, then sent
//! with a message (`attachmentIds`). Until then only its uploader sees it,
//! and it expires after a day (`files::purge`). Once sent, whoever can read
//! the channel can download it; deleting the message deletes it.
//!
//! Uploading needs the right to post in the channel. Community uploads
//! count against the community's storage quota; uploads in direct messages
//! have their own per-file limit and no quota (Weft decision "Upload limits
//! and storage quotas").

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
    routing::{get, post},
};
use serde::{Deserialize, Serialize};
use sqlx::{PgConnection, Postgres, Transaction};
use uuid::Uuid;

use super::access::Access;
use crate::{
    AppState,
    api::{ApiError, ApiResult, Json, Page, PageQuery},
    auth::Authenticated,
    files, metadata,
    permissions::Need,
    rate_limit::FixedWindow,
};

/// Attachments per message.
pub(super) const MAX_ATTACHMENTS: usize = 10;
/// Uploads one account may start per `UPLOAD_WINDOW`.
const UPLOAD_LIMIT: u32 = 30;
const UPLOAD_WINDOW: Duration = Duration::from_secs(10 * 60);

pub(super) fn router() -> Router<AppState> {
    Router::new()
        .route("/api/v1/channels/{id}/files", post(upload))
        .route("/api/v1/channels/{id}/media", get(gallery))
        .route("/api/v1/files/{id}", get(download))
}

/// `400` unless a media channel post carries at least one upload, and only
/// images and videos (Weft decision "Blogs, rules, welcome and media
/// channels"). Which uploads they are is checked when attaching.
pub(super) async fn ensure_media(conn: &mut PgConnection, ids: &[Uuid]) -> ApiResult<()> {
    let others: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM files WHERE id = ANY($1) AND kind NOT IN ('image', 'video')",
    )
    .bind(ids)
    .fetch_one(conn)
    .await?;
    if ids.is_empty() || others > 0 {
        Err(ApiError::validation([(
            "attachmentIds",
            "Media channels take posts with images or videos only",
        )]))
    } else {
        Ok(())
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct GalleryQuery {
    kind: Option<String>,
    cursor: Option<String>,
    limit: Option<u32>,
}

/// An item of a media channel's gallery: a sent image or video.
#[derive(Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
struct GalleryItem {
    id: Uuid,
    name: String,
    size_bytes: i64,
    kind: String,
    url: String,
    message_id: Uuid,
    /// `null` once the uploader's account is deleted.
    author_id: Option<Uuid>,
    #[serde(with = "time::serde::rfc3339")]
    created_at: time::OffsetDateTime,
}

/// `GET /api/v1/channels/{id}/media?kind=image|video&cursor&limit`: a media
/// channel's sent images and videos, newest first.
async fn gallery(
    State(state): State<AppState>,
    session: Authenticated,
    Path(channel): Path<Uuid>,
    Query(query): Query<GalleryQuery>,
) -> ApiResult<Json<Page<GalleryItem>>> {
    let page = PageQuery {
        cursor: query.cursor,
        limit: query.limit,
    };
    if query
        .kind
        .as_deref()
        .is_some_and(|kind| !matches!(kind, "image" | "video"))
    {
        return Err(ApiError::validation([("kind", "Must be image or video")]));
    }
    let before = page
        .cursor
        .as_deref()
        .map(|cursor| {
            cursor
                .parse::<Uuid>()
                .map_err(|_| ApiError::validation([("cursor", "Invalid cursor")]))
        })
        .transpose()?;
    let mut tx = state.db.begin().await?;
    let access = Access::channel(&mut tx, channel, session.user_id, Need::View).await?;
    if !access.is_media() {
        return Err(ApiError::conflict("Only media channels have a gallery"));
    }
    let items: Vec<GalleryItem> = sqlx::query_as(
        "SELECT f.id, f.name, f.size_bytes, f.kind, '/api/v1/files/' || f.id AS url,
                f.message_id, m.author_id, f.created_at
         FROM files f JOIN messages m ON m.id = f.message_id
         WHERE f.channel_id = $1 AND f.kind IN ('image', 'video')
           AND ($2::text IS NULL OR f.kind = $2)
           AND ($3::uuid IS NULL OR f.id < $3)
         ORDER BY f.id DESC LIMIT $4",
    )
    .bind(channel)
    .bind(query.kind)
    .bind(before)
    .bind(page.fetch_limit())
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(Json(Page::from_rows(items, &page, |item| {
        item.id.to_string()
    })))
}

/// An attachment as clients see it (`Attachment` in
/// `app/src/types/models.ts`).
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Attachment {
    id: Uuid,
    name: String,
    size_bytes: i64,
    kind: String,
    /// Where to download it, with the caller's session.
    url: String,
}

fn allow_upload(user: Uuid) -> bool {
    static LIMITER: OnceLock<Mutex<FixedWindow<Uuid>>> = OnceLock::new();
    LIMITER
        .get_or_init(|| Mutex::new(FixedWindow::new(UPLOAD_LIMIT, UPLOAD_WINDOW)))
        .lock()
        .is_ok_and(|mut limiter| limiter.hit(user))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct UploadQuery {
    name: String,
}

/// Checks that `user` may upload to `channel` now; returns the access and
/// the per-file limit. With `pending` bytes (the declared length, or the
/// stored size), also that the community has room for them.
async fn admit(
    conn: &mut PgConnection,
    channel: Uuid,
    user: Uuid,
    pending: i64,
) -> ApiResult<(Access, i64)> {
    let access = Access::channel(conn, channel, user, Need::Active).await?;
    if !access.may_post()? {
        return Err(ApiError::forbidden());
    }
    access.ensure_open(conn).await?;
    let limits = files::limits(conn).await?;
    let max = match access.community() {
        Some(_) => limits.max_upload_bytes,
        None => limits.max_direct_upload_bytes,
    };
    if pending > max {
        return Err(files::too_large(max));
    }
    if let Some(community) = access.community() {
        let used = files::used(conn, community).await?;
        if used.saturating_add(pending) > limits.community_storage_bytes {
            return Err(files::storage_full());
        }
    }
    Ok((access, max))
}

/// `POST /api/v1/channels/{id}/files?name=`: the request body is the file
/// itself, streamed to storage. `201` with the attachment to send.
async fn upload(
    State(state): State<AppState>,
    session: Authenticated,
    Path(channel): Path<Uuid>,
    Query(query): Query<UploadQuery>,
    headers: HeaderMap,
    body: Body,
) -> ApiResult<(StatusCode, Json<Attachment>)> {
    let name = query.name.trim().to_owned();
    if !metadata::single_line_ok(&name, 255) {
        return Err(ApiError::validation([(
            "name",
            "1 to 255 characters on one line, without control characters",
        )]));
    }
    let claimed = headers
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .map(str::trim)
        .filter(|value| metadata::single_line_ok(value, 127))
        .map(str::to_owned);
    let declared = headers
        .get(header::CONTENT_LENGTH)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse::<i64>().ok())
        .unwrap_or(0);

    // Refuse what cannot fit before reading any of it.
    let mut tx = state.db.begin().await?;
    let (_, max) = admit(&mut tx, channel, session.user_id, declared).await?;
    tx.rollback().await?;
    if !allow_upload(session.user_id) {
        return Err(ApiError::rate_limited());
    }

    let id = Uuid::now_v7();
    let key = files::object_key(id);
    let stored = match files::store(&state.storage, &key, body, max).await {
        Ok(stored) => stored,
        Err(error) => {
            files::abandon(&state.db, &state.storage, id).await;
            return Err(error);
        }
    };
    let recorded = record(
        &state,
        id,
        channel,
        session.user_id,
        &name,
        claimed,
        &stored,
    )
    .await;
    if recorded.is_err() {
        files::abandon(&state.db, &state.storage, id).await;
    }
    Ok((StatusCode::CREATED, Json(recorded?)))
}

/// Records a stored upload, checking access and the quota again now that
/// its size is known. Uploads to one community are serialized here, so two
/// cannot both take its last free bytes.
async fn record(
    state: &AppState,
    id: Uuid,
    channel: Uuid,
    uploader: Uuid,
    name: &str,
    claimed: Option<String>,
    stored: &files::Stored,
) -> ApiResult<Attachment> {
    let mut tx = state.db.begin().await?;
    let community = Access::channel(&mut tx, channel, uploader, Need::Active)
        .await?
        .community();
    if let Some(community) = community {
        files::lock_quota(&mut tx, community).await?;
    }
    admit(&mut tx, channel, uploader, stored.size).await?;
    sqlx::query(
        "INSERT INTO files (id, channel_id, community_id, uploader_id, name, size_bytes,
                            sha256, content_type, claimed_type, kind)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)",
    )
    .bind(id)
    .bind(channel)
    .bind(community)
    .bind(uploader)
    .bind(name)
    .bind(stored.size)
    .bind(&stored.sha256)
    .bind(stored.content_type)
    .bind(claimed)
    .bind(stored.kind)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(Attachment {
        id,
        name: name.to_owned(),
        size_bytes: stored.size,
        kind: stored.kind.to_owned(),
        url: format!("/api/v1/files/{id}"),
    })
}

/// `GET /api/v1/files/{id}`: for whoever can read the message it was sent
/// with, or its uploader before then. Supports one `Range`.
async fn download(
    State(state): State<AppState>,
    session: Authenticated,
    Path(id): Path<Uuid>,
    headers: HeaderMap,
) -> ApiResult<Response> {
    let mut tx = state.db.begin().await?;
    let (channel, message, uploader, name, size, content_type): (
        Uuid,
        Option<Uuid>,
        Option<Uuid>,
        String,
        i64,
        String,
    ) = sqlx::query_as(
        "SELECT channel_id, message_id, uploader_id, name, size_bytes, content_type
         FROM files WHERE id = $1",
    )
    .bind(id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(ApiError::not_found)?;
    if message.is_none() && uploader != Some(session.user_id) {
        return Err(ApiError::not_found());
    }
    Access::channel(&mut tx, channel, session.user_id, Need::View).await?;
    tx.commit().await?;
    files::serve(&state.storage, id, size, &content_type, &name, &headers).await
}

/// Attaches the author's unsent uploads `ids` in `channel` to `message`,
/// in that order; `400` unless every one of them is such an upload.
pub(super) async fn attach(
    tx: &mut Transaction<'_, Postgres>,
    message: Uuid,
    channel: Uuid,
    author: Uuid,
    ids: &[Uuid],
) -> ApiResult<()> {
    if ids.is_empty() {
        return Ok(());
    }
    let attached = sqlx::query(
        "UPDATE files SET message_id = $1, position = array_position($2, id)
         WHERE id = ANY($2) AND channel_id = $3 AND uploader_id = $4 AND message_id IS NULL",
    )
    .bind(message)
    .bind(ids)
    .bind(channel)
    .bind(author)
    .execute(&mut **tx)
    .await?
    .rows_affected();
    if usize::try_from(attached).ok() == Some(ids.len()) {
        Ok(())
    } else {
        Err(ApiError::validation([(
            "attachmentIds",
            "Must be your unsent uploads to this channel",
        )]))
    }
}
