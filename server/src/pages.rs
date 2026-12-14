//! Channel pages (Backend 07): the one Markdown page a `welcome` or `rules`
//! channel shows, and members' acceptance of the rules.
//!
//! Who may do what (Weft decision "Blogs, rules, welcome and media
//! channels"): whoever can view the channel reads its page; `channels.manage`
//! edits it. Accepting the rules is recorded only (who accepted which
//! revision), for moderators to see; it blocks nothing.
//!
//! Saving is optimistic, as for documents: a save names the revision it was
//! based on (`0` for a page never written) and is refused with `409
//! revision_conflict` if someone saved since.

use axum::{
    Router,
    extract::State,
    http::StatusCode,
    routing::{get, post},
};
use serde::{Deserialize, Serialize};
use sqlx::PgConnection;
use time::OffsetDateTime;
use uuid::Uuid;

use crate::{
    AppState,
    api::{ApiError, ApiResult, Json, Page, PageQuery, Path, Query},
    auth::Authenticated,
    documents::Space,
    metadata,
    permissions::{Need, Permission},
};

/// Channel types with a page.
const PAGE_CHANNELS: &[&str] = &["welcome", "rules"];
/// Longest page, in characters.
const MAX_MARKDOWN: usize = 100_000;

pub(crate) fn router() -> Router<AppState> {
    Router::new()
        .route("/api/v1/channels/{id}/page", get(show).put(save))
        .route("/api/v1/channels/{id}/page/accept", post(accept))
        .route("/api/v1/channels/{id}/page/acceptances", get(acceptances))
}

/// A channel's page (`DocumentContent` in `app/src/types/models.ts`, with
/// the channel's id).
#[derive(Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
struct Content {
    /// The channel.
    id: Uuid,
    markdown: String,
    /// `0` until the page is first saved.
    revision: i32,
    #[serde(with = "time::serde::rfc3339::option")]
    updated_at: Option<OffsetDateTime>,
    /// Rules channels: the revision the caller last accepted, if any.
    #[serde(skip_serializing_if = "Option::is_none")]
    accepted_revision: Option<Option<i32>>,
}

/// The page of `channel`, as `viewer` sees it.
async fn load(conn: &mut PgConnection, space: &Space, viewer: Uuid) -> ApiResult<Content> {
    let (markdown, revision, updated_at): (String, i32, Option<OffsetDateTime>) = sqlx::query_as(
        "SELECT coalesce(p.markdown, ''), coalesce(p.revision, 0), p.updated_at
             FROM (SELECT $1::uuid AS id) c
             LEFT JOIN channel_pages p ON p.channel_id = c.id",
    )
    .bind(space.channel)
    .fetch_one(&mut *conn)
    .await?;
    let accepted_revision = if space.kind == "rules" {
        Some(
            sqlx::query_scalar(
                "SELECT revision FROM rule_acceptances WHERE channel_id = $1 AND user_id = $2",
            )
            .bind(space.channel)
            .bind(viewer)
            .fetch_optional(&mut *conn)
            .await?,
        )
    } else {
        None
    };
    Ok(Content {
        id: space.channel,
        markdown,
        revision,
        updated_at,
        accepted_revision,
    })
}

/// `GET /api/v1/channels/{id}/page`.
async fn show(
    State(state): State<AppState>,
    session: Authenticated,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Content>> {
    let mut tx = state.db.begin().await?;
    let space = Space::open(&mut tx, id, session.user_id, Need::View, PAGE_CHANNELS).await?;
    let content = load(&mut tx, &space, session.user_id).await?;
    tx.commit().await?;
    Ok(Json(content))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Save {
    markdown: String,
    base_revision: i32,
}

fn revision_conflict(current: i32) -> ApiError {
    ApiError::new(
        StatusCode::CONFLICT,
        "revision_conflict",
        format!("The page changed since; it is now at revision {current}"),
    )
}

/// The page's current revision, locked for a change (`0` if never saved).
/// Lock order: community, then the channel's page lock.
async fn lock(conn: &mut PgConnection, channel: Uuid) -> Result<i32, sqlx::Error> {
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended('page:' || $1::text, 0))")
        .bind(channel)
        .execute(&mut *conn)
        .await?;
    Ok(
        sqlx::query_scalar("SELECT revision FROM channel_pages WHERE channel_id = $1")
            .bind(channel)
            .fetch_optional(conn)
            .await?
            .unwrap_or(0),
    )
}

/// `PUT /api/v1/channels/{id}/page` `{ markdown, baseRevision }`:
/// `channels.manage`. `409 revision_conflict` unless `baseRevision` is the
/// current revision.
async fn save(
    State(state): State<AppState>,
    session: Authenticated,
    Path(id): Path<Uuid>,
    Json(input): Json<Save>,
) -> ApiResult<Json<Content>> {
    if !metadata::multi_line_ok(&input.markdown, MAX_MARKDOWN) {
        return Err(ApiError::validation([(
            "markdown",
            "At most 100000 characters, without control characters",
        )]));
    }
    let mut tx = state.db.begin().await?;
    let space = Space::open(&mut tx, id, session.user_id, Need::Active, PAGE_CHANNELS).await?;
    if !space.membership.has(Permission::ChannelsManage) {
        return Err(ApiError::forbidden());
    }
    space.ensure_open(&mut tx).await?;
    let current = lock(&mut tx, id).await?;
    if input.base_revision != current {
        return Err(revision_conflict(current));
    }
    sqlx::query(
        "INSERT INTO channel_pages (channel_id, markdown, revision, editor_id)
         VALUES ($1, $2, $3, $4)
         ON CONFLICT (channel_id) DO UPDATE
         SET markdown = $2, revision = $3, editor_id = $4, updated_at = now()",
    )
    .bind(id)
    .bind(&input.markdown)
    .bind(current + 1)
    .bind(session.user_id)
    .execute(&mut *tx)
    .await?;
    let content = load(&mut tx, &space, session.user_id).await?;
    tx.commit().await?;
    Ok(Json(content))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Accept {
    /// The revision the member read.
    revision: i32,
}

/// `POST /api/v1/channels/{id}/page/accept` `{ revision }`: rules channels.
/// Records that the caller accepted the rules at `revision`, which must be
/// the current one (`409 revision_conflict` if they changed since it was
/// read). Accepting it again changes nothing. Blocks nothing; moderators
/// can list acceptances. Archived
/// channels refuse it, like every change there.
async fn accept(
    State(state): State<AppState>,
    session: Authenticated,
    Path(id): Path<Uuid>,
    Json(input): Json<Accept>,
) -> ApiResult<Json<Content>> {
    let mut tx = state.db.begin().await?;
    let space = Space::open(&mut tx, id, session.user_id, Need::Active, &["rules"]).await?;
    space.ensure_open(&mut tx).await?;
    let current = lock(&mut tx, id).await?;
    if current == 0 {
        return Err(ApiError::conflict("There are no rules to accept yet"));
    }
    if input.revision != current {
        return Err(revision_conflict(current));
    }
    // Accepting the revision already accepted changes nothing and is not
    // an event, so it cannot re-run automations.
    let accepted = sqlx::query(
        "INSERT INTO rule_acceptances (channel_id, user_id, revision) VALUES ($1, $2, $3)
         ON CONFLICT (channel_id, user_id) DO UPDATE SET revision = $3, accepted_at = now()
         WHERE rule_acceptances.revision IS DISTINCT FROM EXCLUDED.revision",
    )
    .bind(id)
    .bind(session.user_id)
    .bind(current)
    .execute(&mut *tx)
    .await?;
    if accepted.rows_affected() == 0 {
        let content = load(&mut tx, &space, session.user_id).await?;
        tx.commit().await?;
        return Ok(Json(content));
    }
    let username: Option<String> = sqlx::query_scalar("SELECT username FROM users WHERE id = $1")
        .bind(session.user_id)
        .fetch_optional(&mut *tx)
        .await?;
    crate::webhooks::outbox::emit(
        &mut tx,
        state.instance_id,
        space.membership.community_id,
        "rules.accepted",
        crate::webhooks::outbox::Resource {
            kind: "member",
            id: session.user_id,
        },
        serde_json::json!({
            "userId": session.user_id,
            "username": username,
            "channelId": id,
            "revision": current,
        }),
        None,
    )
    .await?;
    let content = load(&mut tx, &space, session.user_id).await?;
    tx.commit().await?;
    Ok(Json(content))
}

#[derive(Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
struct Acceptance {
    user_id: Uuid,
    revision: i32,
    #[serde(with = "time::serde::rfc3339")]
    accepted_at: OffsetDateTime,
}

/// `GET /api/v1/channels/{id}/page/acceptances?cursor&limit`:
/// `channels.manage`, rules channels. Current members' latest acceptances,
/// by account id.
async fn acceptances(
    State(state): State<AppState>,
    session: Authenticated,
    Path(id): Path<Uuid>,
    Query(page): Query<PageQuery>,
) -> ApiResult<Json<Page<Acceptance>>> {
    let after = page
        .cursor
        .as_deref()
        .map(|cursor| {
            cursor
                .parse::<Uuid>()
                .map_err(|_| ApiError::validation([("cursor", "Invalid cursor")]))
        })
        .transpose()?;
    let mut tx = state.db.begin().await?;
    let space = Space::open(&mut tx, id, session.user_id, Need::View, &["rules"]).await?;
    if !space.membership.has(Permission::ChannelsManage) {
        return Err(ApiError::forbidden());
    }
    let rows: Vec<Acceptance> = sqlx::query_as(
        "SELECT a.user_id, a.revision, a.accepted_at
         FROM rule_acceptances a
         JOIN channels c ON c.id = a.channel_id
         JOIN community_members m ON m.community_id = c.community_id AND m.user_id = a.user_id
         WHERE a.channel_id = $1 AND ($2::uuid IS NULL OR a.user_id > $2)
         ORDER BY a.user_id LIMIT $3",
    )
    .bind(id)
    .bind(after)
    .bind(page.fetch_limit())
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(Json(Page::from_rows(rows, &page, |acceptance| {
        acceptance.user_id.to_string()
    })))
}
