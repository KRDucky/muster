//! Stored files (Backend 07): streaming bytes into object storage and back
//! out, the instance's upload limits, community storage use, and removing
//! objects whose metadata is gone. What a file belongs to, and who may read
//! it, is decided by the feature that owns it (message attachments in
//! `messages::attachments`).
//!
//! See the storage contract in `docs/backend/ARCHITECTURE.md`: keys are
//! `objects/<id>`, never derived from file names; content types are
//! detected from the bytes; downloads are authorized, `nosniff` and
//! sandboxed, and only images and videos are shown inline.

use std::{ops::Range, time::Duration};

use axum::{
    Router,
    body::Body,
    extract::State,
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
    routing::get,
};
use futures_util::StreamExt;
use opendal::{Operator, Writer};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use sqlx::{PgConnection, PgPool};
use uuid::Uuid;

use crate::{
    AppState,
    api::{ApiError, ApiResult, Json, Path},
    audit,
    auth::{Authenticated, InstanceAdmin},
    permissions::{self, Need, Scope},
};

/// How long an upload may wait for the message that uses it.
const UNATTACHED_TTL_HOURS: i32 = 24;
/// Largest per-file limit an administrator may set: 4 GiB.
const MAX_FILE_LIMIT: i64 = 4 << 30;

pub(crate) fn router() -> Router<AppState> {
    Router::new()
        .route("/api/v1/admin/storage", get(get_limits).put(put_limits))
        .route("/api/v1/communities/{id}/storage", get(community_storage))
}

pub(crate) fn object_key(id: Uuid) -> String {
    format!("objects/{id}")
}

// ---- Limits ----

/// The instance's upload limits, set by its administrators.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Limits {
    /// Per file, in community channels.
    pub max_upload_bytes: i64,
    /// Per file, in direct messages.
    pub max_direct_upload_bytes: i64,
    /// What each community's files may use together; `0` stops uploads.
    pub community_storage_bytes: i64,
}

pub(crate) async fn limits(conn: &mut PgConnection) -> Result<Limits, sqlx::Error> {
    sqlx::query_as(
        "SELECT max_upload_bytes, max_direct_upload_bytes, community_storage_bytes
         FROM instance_settings",
    )
    .fetch_one(conn)
    .await
}

/// Bytes the community's files, emotes and icons use.
pub(crate) async fn used(conn: &mut PgConnection, community: Uuid) -> Result<i64, sqlx::Error> {
    sqlx::query_scalar(
        "SELECT (coalesce((SELECT sum(size_bytes) FROM files WHERE community_id = $1), 0)
               + coalesce((SELECT sum(size_bytes) FROM emotes WHERE community_id = $1), 0)
               + coalesce((SELECT sum(size_bytes) FROM icons WHERE community_id = $1), 0)
                )::bigint",
    )
    .bind(community)
    .fetch_one(conn)
    .await
}

pub(crate) fn storage_full() -> ApiError {
    ApiError::new(
        StatusCode::CONFLICT,
        "storage_full",
        "This community has no storage left for the file",
    )
}

pub(crate) fn too_large(max: i64) -> ApiError {
    ApiError::new(
        StatusCode::PAYLOAD_TOO_LARGE,
        "file_too_large",
        format!("Files may be at most {max} bytes here"),
    )
}

/// `GET /api/v1/admin/storage`.
async fn get_limits(State(state): State<AppState>, _: InstanceAdmin) -> ApiResult<Json<Limits>> {
    let mut conn = state.db.acquire().await?;
    Ok(Json(limits(&mut conn).await?))
}

/// `PUT /api/v1/admin/storage`: replaces all three limits. Existing files
/// stay when a limit shrinks; it applies to new uploads.
async fn put_limits(
    State(state): State<AppState>,
    InstanceAdmin(actor): InstanceAdmin,
    Json(input): Json<Limits>,
) -> ApiResult<Json<Limits>> {
    let mut problems = Vec::new();
    let file_limit = "From 1 byte to 4 GiB";
    if !(1..=MAX_FILE_LIMIT).contains(&input.max_upload_bytes) {
        problems.push(("maxUploadBytes", file_limit));
    }
    if !(1..=MAX_FILE_LIMIT).contains(&input.max_direct_upload_bytes) {
        problems.push(("maxDirectUploadBytes", file_limit));
    }
    if input.community_storage_bytes < 0 {
        problems.push(("communityStorageBytes", "Must not be negative"));
    }
    if !problems.is_empty() {
        return Err(ApiError::validation(problems));
    }
    let mut tx = state.db.begin().await?;
    sqlx::query(
        "UPDATE instance_settings SET max_upload_bytes = $1, max_direct_upload_bytes = $2,
         community_storage_bytes = $3, updated_at = now()",
    )
    .bind(input.max_upload_bytes)
    .bind(input.max_direct_upload_bytes)
    .bind(input.community_storage_bytes)
    .execute(&mut *tx)
    .await?;
    audit::record(&mut tx, actor, state.instance_id, "instance.storage.update").await?;
    tx.commit().await?;
    Ok(Json(input))
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct CommunityStorage {
    used_bytes: i64,
    quota_bytes: i64,
    max_upload_bytes: i64,
}

/// `GET /api/v1/communities/{id}/storage`: for members, so clients can say
/// how much room is left before uploading.
async fn community_storage(
    State(state): State<AppState>,
    session: Authenticated,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<CommunityStorage>> {
    let mut tx = state.db.begin().await?;
    permissions::check_in_shared(&mut tx, id, session.user_id, Scope::Community, Need::View)
        .await?;
    let limits = limits(&mut tx).await?;
    let used_bytes = used(&mut tx, id).await?;
    tx.commit().await?;
    Ok(Json(CommunityStorage {
        used_bytes,
        quota_bytes: limits.community_storage_bytes,
        max_upload_bytes: limits.max_upload_bytes,
    }))
}

// ---- Storing ----

/// What `store` learned about the bytes it stored.
#[derive(Debug, PartialEq)]
pub(crate) struct Stored {
    pub size: i64,
    pub sha256: Vec<u8>,
    pub content_type: &'static str,
    pub kind: &'static str,
}

/// Streams `body` into storage at `key`, at most `max` bytes, with bounded
/// memory. On any failure nothing is left in storage.
pub(crate) async fn store(
    storage: &Operator,
    key: &str,
    body: Body,
    max: i64,
) -> ApiResult<Stored> {
    let mut writer = storage.writer(key).await.map_err(ApiError::internal)?;
    let copied = copy(&mut writer, body, max).await;
    let closed = match copied {
        Ok(stored) => writer
            .close()
            .await
            .map(|_| stored)
            .map_err(ApiError::internal),
        Err(error) => {
            let _ = writer.abort().await;
            Err(error)
        }
    };
    if closed.is_err() {
        discard(storage, key).await;
    }
    closed
}

async fn copy(writer: &mut Writer, body: Body, max: i64) -> ApiResult<Stored> {
    let mut stream = body.into_data_stream();
    let mut hasher = Sha256::new();
    let mut head = Vec::with_capacity(HEAD);
    let mut size: i64 = 0;
    while let Some(chunk) = stream.next().await {
        let chunk = chunk
            .map_err(|_| ApiError::invalid_request("The upload ended before it was complete"))?;
        size = size.saturating_add(i64::try_from(chunk.len()).unwrap_or(i64::MAX));
        if size > max {
            return Err(too_large(max));
        }
        if head.len() < HEAD {
            let take = (HEAD - head.len()).min(chunk.len());
            head.extend_from_slice(&chunk[..take]);
        }
        hasher.update(&chunk);
        writer.write(chunk).await.map_err(ApiError::internal)?;
    }
    if size == 0 {
        return Err(ApiError::validation([("body", "The file is empty")]));
    }
    let (content_type, kind) = sniff(&head);
    Ok(Stored {
        size,
        sha256: hasher.finalize().to_vec(),
        content_type,
        kind,
    })
}

/// Serializes quota decisions for one community, so two uploads cannot both
/// take its last free bytes. Call inside the transaction that records the
/// upload, before `used`.
pub(crate) async fn lock_quota(
    conn: &mut PgConnection,
    community: Uuid,
) -> Result<(), sqlx::Error> {
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended('files:' || $1::text, 0))")
        .bind(community)
        .execute(conn)
        .await?;
    Ok(())
}

/// Removes the object of a file that was never recorded: queued first, so
/// the cleanup task retries if this removal fails.
pub(crate) async fn abandon(db: &PgPool, storage: &Operator, id: Uuid) {
    let queued = sqlx::query("INSERT INTO file_deletions (id) VALUES ($1) ON CONFLICT DO NOTHING")
        .bind(id)
        .execute(db)
        .await;
    if let Err(error) = queued {
        tracing::warn!(%error, %id, "could not queue an abandoned upload for deletion");
    }
    discard(storage, &object_key(id)).await;
}

/// Removes an object, logging rather than failing.
pub(crate) async fn discard(storage: &Operator, key: &str) {
    if let Err(error) = storage.delete(key).await {
        tracing::warn!(%error, key, "could not delete a stored object");
    }
}

/// Bytes `sniff` looks at.
const HEAD: usize = 12;

/// `ftyp` major brands that are not video: HEIF/HEIC/AVIF and AVC-coded HEIF
/// still images and image sequences, Canon raw and JPEG XL. 3GP (`3g..`) is refused too; it
/// rarely plays. Every other ISO media brand (MP4, QuickTime, M4A, M4B, F4V,
/// ...) plays in a video element.
const IMAGE_BRANDS: [[u8; 4]; 18] = [
    *b"heic", *b"heix", *b"hevc", *b"hevx", *b"heim", *b"heis", *b"hevm", *b"hevs", *b"mif1",
    *b"mif2", *b"msf1", *b"avif", *b"avis", *b"avio", *b"avci", *b"avcs", *b"crx ", *b"jxl ",
];

/// The content type and kind of a file, from its first bytes. Only formats
/// clients may show inline are recognized; everything else is a download.
/// SVG and HTML are deliberately never recognized: they can carry script.
fn sniff(head: &[u8]) -> (&'static str, &'static str) {
    match head {
        [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, ..] => ("image/png", "image"),
        [0xFF, 0xD8, 0xFF, ..] => ("image/jpeg", "image"),
        [b'G', b'I', b'F', b'8', b'7' | b'9', b'a', ..] => ("image/gif", "image"),
        [
            b'R',
            b'I',
            b'F',
            b'F',
            _,
            _,
            _,
            _,
            b'W',
            b'E',
            b'B',
            b'P',
            ..,
        ] => ("image/webp", "image"),
        // An `ftyp` box names its brand: media unless an image or 3GP.
        [_, _, _, _, b'f', b't', b'y', b'p', a, b, c, d, ..]
            if !IMAGE_BRANDS.contains(&[*a, *b, *c, *d]) && [*a, *b] != *b"3g" =>
        {
            ("video/mp4", "video")
        }
        [0x1A, 0x45, 0xDF, 0xA3, ..] => ("video/webm", "video"),
        _ => ("application/octet-stream", "file"),
    }
}

// ---- Serving ----

/// A stored file's response: the whole file, or the one byte range asked
/// for (`206`), for media seeking.
pub(crate) async fn serve(
    storage: &Operator,
    id: Uuid,
    size: i64,
    content_type: &str,
    name: &str,
    headers: &HeaderMap,
) -> ApiResult<Response> {
    let size = u64::try_from(size).map_err(ApiError::internal)?;
    let requested = headers
        .get(header::RANGE)
        .and_then(|value| value.to_str().ok())
        .map(|value| byte_range(value, size));
    let (status, range) = match requested {
        Some(Err(())) => {
            let mut response = StatusCode::RANGE_NOT_SATISFIABLE.into_response();
            response.headers_mut().insert(
                header::CONTENT_RANGE,
                header_value(&format!("bytes */{size}"))?,
            );
            return Ok(response);
        }
        Some(Ok(Some(range))) => (StatusCode::PARTIAL_CONTENT, range),
        Some(Ok(None)) | None => (StatusCode::OK, 0..size),
    };
    let stream = storage
        .reader(&object_key(id))
        .await
        .map_err(ApiError::internal)?
        .into_bytes_stream(range.clone())
        .await
        .map_err(ApiError::internal)?;
    let mut response = (status, Body::from_stream(stream)).into_response();
    let out = response.headers_mut();
    let inline = content_type != "application/octet-stream";
    out.insert(header::CONTENT_TYPE, header_value(content_type)?);
    out.insert(
        header::CONTENT_DISPOSITION,
        header_value(&disposition(inline, name))?,
    );
    out.insert(
        header::CONTENT_LENGTH,
        header_value(&(range.end - range.start).to_string())?,
    );
    out.insert(header::ACCEPT_RANGES, HeaderValue::from_static("bytes"));
    out.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    out.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static("default-src 'none'; sandbox"),
    );
    out.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, max-age=3600"),
    );
    if status == StatusCode::PARTIAL_CONTENT {
        out.insert(
            header::CONTENT_RANGE,
            header_value(&format!("bytes {}-{}/{size}", range.start, range.end - 1))?,
        );
    }
    Ok(response)
}

fn header_value(value: &str) -> ApiResult<HeaderValue> {
    HeaderValue::from_str(value).map_err(ApiError::internal)
}

/// The one range of a `Range` header, as a half-open byte range of a file of
/// `size` bytes. `Ok(None)` serves the whole file (several ranges, or a
/// header we do not understand, which RFC 9110 lets servers ignore);
/// `Err` is `416`.
fn byte_range(value: &str, size: u64) -> Result<Option<Range<u64>>, ()> {
    let Some(spec) = value.trim().strip_prefix("bytes=") else {
        return Ok(None);
    };
    if spec.contains(',') {
        return Ok(None);
    }
    let Some((first, last)) = spec.trim().split_once('-') else {
        return Ok(None);
    };
    let range = match (first.trim(), last.trim()) {
        ("", "") => return Ok(None),
        ("", suffix) => {
            let Ok(suffix) = suffix.parse::<u64>() else {
                return Ok(None);
            };
            if suffix == 0 {
                return Err(());
            }
            size.saturating_sub(suffix)..size
        }
        (first, last) => {
            let Ok(first) = first.parse::<u64>() else {
                return Ok(None);
            };
            let end = if last.is_empty() {
                size
            } else {
                let Ok(last) = last.parse::<u64>() else {
                    return Ok(None);
                };
                if last < first {
                    return Ok(None);
                }
                last.saturating_add(1).min(size)
            };
            first..end
        }
    };
    if range.start >= size || range.is_empty() {
        return Err(());
    }
    Ok(Some(range))
}

/// `Content-Disposition` with the display name as an RFC 8187 `filename*`,
/// so no name can break out of the header.
fn disposition(inline: bool, name: &str) -> String {
    let mut encoded = String::with_capacity(name.len());
    for byte in name.bytes() {
        if byte.is_ascii_alphanumeric() || b"!#$&+-.^_`|~".contains(&byte) {
            encoded.push(char::from(byte));
        } else {
            encoded.push_str(&format!("%{byte:02X}"));
        }
    }
    let kind = if inline { "inline" } else { "attachment" };
    format!("{kind}; filename*=UTF-8''{encoded}")
}

// ---- Cleanup ----

/// Expires uploads no message used within a day, then removes the objects
/// of every deleted file. Deletions that fail stay queued for next time.
pub async fn purge(db: &PgPool, storage: &Operator) -> Result<(), sqlx::Error> {
    sqlx::query(
        "DELETE FROM files WHERE message_id IS NULL
         AND created_at < now() - make_interval(hours => $1)",
    )
    .bind(UNATTACHED_TTL_HOURS)
    .execute(db)
    .await?;
    loop {
        let queued: Vec<Uuid> =
            sqlx::query_scalar("SELECT id FROM file_deletions ORDER BY queued_at LIMIT 100")
                .fetch_all(db)
                .await?;
        if queued.is_empty() {
            return Ok(());
        }
        let mut done = Vec::with_capacity(queued.len());
        for id in &queued {
            match storage.delete(&object_key(*id)).await {
                Ok(()) => done.push(*id),
                Err(error) => tracing::warn!(%error, %id, "could not delete a stored object"),
            }
        }
        sqlx::query("DELETE FROM file_deletions WHERE id = ANY($1)")
            .bind(&done)
            .execute(db)
            .await?;
        if done.len() < queued.len() {
            return Ok(());
        }
    }
}

/// Runs `purge` hourly.
pub async fn run_cleanup(db: PgPool, storage: Operator) {
    let mut interval = tokio::time::interval(Duration::from_secs(60 * 60));
    loop {
        interval.tick().await;
        if let Err(error) = purge(&db, &storage).await {
            tracing::warn!(%error, "file cleanup failed");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sniffs_only_formats_safe_to_show() {
        assert_eq!(sniff(b"\x89PNG\r\n\x1a\n...."), ("image/png", "image"));
        assert_eq!(sniff(b"\xFF\xD8\xFF\xE0"), ("image/jpeg", "image"));
        assert_eq!(sniff(b"GIF89a"), ("image/gif", "image"));
        assert_eq!(sniff(b"GIF87a"), ("image/gif", "image"));
        assert_eq!(sniff(b"RIFF\0\0\0\0WEBPVP8 "), ("image/webp", "image"));
        assert_eq!(sniff(b"\0\0\0\x18ftypmp42"), ("video/mp4", "video"));
        assert_eq!(sniff(b"\0\0\0\x20ftypisom"), ("video/mp4", "video"));
        // iPhone H.264 MOV and M4A audio play in a video element.
        assert_eq!(sniff(b"\0\0\0\x14ftypqt  "), ("video/mp4", "video"));
        assert_eq!(sniff(b"\0\0\0\x1cftypM4A "), ("video/mp4", "video"));
        // Any other ISO media brand is still media.
        assert_eq!(sniff(b"\0\0\0\x1cftypiso3"), ("video/mp4", "video"));
        assert_eq!(sniff(b"\0\0\0\x1cftypM4B "), ("video/mp4", "video"));
        assert_eq!(sniff(b"\0\0\0\x1cftypf4v "), ("video/mp4", "video"));
        assert_eq!(sniff(b"\x1A\x45\xDF\xA3"), ("video/webm", "video"));
        for other in [
            &b"<svg xmlns='http://www.w3.org/2000/svg'>"[..],
            b"<!DOCTYPE html>",
            b"RIFF\0\0\0\0WAVE",
            b"GIF8",
            b"",
            // HEIC/HEIF/AVIF photos are images browsers may not show, and
            // 3GP rarely plays.
            b"\0\0\0\x18ftypheic",
            b"\0\0\0\x18ftypmif1",
            b"\0\0\0\x1cftypavif",
            b"\0\0\0\x18ftyp3gp4",
            b"\0\0\0\x18ftyp3g2a",
            b"\0\0\0\x18ftypheix",
            b"\0\0\0\x18ftypmsf1",
            b"\0\0\0\x18ftypavis",
            b"\0\0\0\x18ftypcrx ",
            b"\0\0\0\x18ftypavci",
            b"\0\0\0\x18ftypavcs",
            b"\0\0\0\x18ftyp",
        ] {
            assert_eq!(sniff(other), ("application/octet-stream", "file"));
        }
    }

    #[test]
    fn ranges_follow_rfc_9110() {
        assert_eq!(byte_range("bytes=0-99", 1000), Ok(Some(0..100)));
        assert_eq!(byte_range("bytes=900-", 1000), Ok(Some(900..1000)));
        assert_eq!(byte_range("bytes=900-5000", 1000), Ok(Some(900..1000)));
        assert_eq!(byte_range("bytes=-100", 1000), Ok(Some(900..1000)));
        assert_eq!(byte_range("bytes=-5000", 1000), Ok(Some(0..1000)));
        assert_eq!(byte_range("bytes=999-999", 1000), Ok(Some(999..1000)));
        assert_eq!(byte_range("bytes=1000-", 1000), Err(()));
        assert_eq!(byte_range("bytes=-0", 1000), Err(()));
        // Ignored: the whole file is sent.
        assert_eq!(byte_range("bytes=0-1,5-6", 1000), Ok(None));
        assert_eq!(byte_range("items=0-1", 1000), Ok(None));
        assert_eq!(byte_range("bytes=5-1", 1000), Ok(None));
        assert_eq!(byte_range("bytes=x-1", 1000), Ok(None));
        assert_eq!(byte_range("bytes=-", 1000), Ok(None));
    }

    #[tokio::test]
    async fn store_stops_at_the_limit_and_leaves_nothing() {
        let root = std::env::temp_dir().join(format!("muster-files-{}", Uuid::now_v7()));
        std::fs::create_dir_all(&root).unwrap();
        let storage =
            Operator::new(opendal::services::Fs::default().root(root.to_str().unwrap())).unwrap();
        let error = store(&storage, "objects/big", Body::from(vec![0u8; 11]), 10)
            .await
            .unwrap_err();
        assert_eq!(error.code(), "file_too_large");
        assert!(!storage.exists("objects/big").await.unwrap());
        let stored = store(&storage, "objects/ok", Body::from(b"GIF89a".to_vec()), 10)
            .await
            .unwrap();
        assert_eq!((stored.size, stored.kind), (6, "image"));
        assert_eq!(
            storage.read("objects/ok").await.unwrap().to_vec(),
            b"GIF89a"
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn dispositions_cannot_break_the_header() {
        assert_eq!(
            disposition(true, "clip 1.mp4"),
            "inline; filename*=UTF-8''clip%201.mp4"
        );
        assert_eq!(
            disposition(false, "a\";\r\nb/../é"),
            "attachment; filename*=UTF-8''a%22%3B%0D%0Ab%2F..%2F%C3%A9"
        );
    }
}
