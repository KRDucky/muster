//! Documents (Backend 07): wiki pages in `documents` channels, nested by
//! `parentId`, written in Markdown, with every saved revision kept and
//! comments.
//!
//! Who may do what (Weft decision "Documents: who edits, who sees drafts,
//! who comments"): `documents.edit` in the channel creates, edits,
//! publishes, restores and deletes documents, and is the only way to see
//! drafts; readers (`channels.view`) see published documents; commenting
//! needs `messages.send` in the channel.
//!
//! Saving is optimistic: a save names the revision it was based on and is
//! refused (`409 revision_conflict`) if someone saved since, so no edit is
//! silently lost.

use std::time::{Duration, Instant};

use axum::{
    Router,
    extract::State,
    http::StatusCode,
    routing::{get, post, put},
};
use serde::{Deserialize, Serialize};
use sqlx::PgConnection;
use time::OffsetDateTime;
use uuid::Uuid;

use crate::{
    AppState,
    api::{ApiError, ApiResult, Json, Page, PageQuery, Path, Query},
    auth::Authenticated,
    communities, metadata,
    permissions::{self, Need, Permission, Scope},
    rate_limit::Limiter,
};

const MAX_TITLE: usize = 120;
/// Longest document, in characters.
const MAX_MARKDOWN: usize = 100_000;
const MAX_NOTE: usize = 200;
const MAX_ANCHOR: usize = 200;
const MAX_COMMENT: usize = 2000;
/// Documents per channel.
const MAX_DOCUMENTS: i64 = 1000;
/// Comments one account may post per `COMMENT_WINDOW`.
const COMMENT_LIMIT: u32 = 20;
const COMMENT_WINDOW: Duration = Duration::from_secs(60);
/// Revisions (saves and restores) one account may store per `SAVE_WINDOW`.
const SAVE_LIMIT: u32 = 30;
const SAVE_WINDOW: Duration = Duration::from_secs(60);

pub(crate) fn router() -> Router<AppState> {
    Router::new()
        .route("/api/v1/channels/{id}/documents", get(list).post(create))
        .route(
            "/api/v1/documents/{id}",
            get(show).patch(update).delete(remove),
        )
        .route("/api/v1/channels/{id}/posts", get(posts))
        .route("/api/v1/documents/{id}/publish", post(publish))
        .route("/api/v1/documents/{id}/content", get(content).put(save))
        .route("/api/v1/documents/{id}/revisions", get(revisions))
        .route("/api/v1/documents/{id}/revisions/{revision}", get(revision))
        .route(
            "/api/v1/documents/{id}/revisions/{revision}/restore",
            post(restore),
        )
        .route(
            "/api/v1/documents/{id}/comments",
            get(comments).post(comment),
        )
        .route(
            "/api/v1/document-comments/{id}",
            put(edit_comment).delete(delete_comment),
        )
}

// ---- Access ----

/// Channel types that hold documents: wikis, and blogs, whose documents are
/// posts (never nested, listed newest first by `posts`).
const DOCUMENT_CHANNELS: &[&str] = &["documents", "blog"];

/// A content channel (documents, pages), opened for one member.
pub(crate) struct Space {
    pub(crate) channel: Uuid,
    pub(crate) kind: String,
    pub(crate) membership: permissions::Membership,
}

impl Space {
    /// Opens channel `channel` for `user` with a shared community lock:
    /// `404` unless they can view it, `409` unless it is one of `kinds`.
    pub(crate) async fn open(
        conn: &mut PgConnection,
        channel: Uuid,
        user: Uuid,
        need: Need,
        kinds: &[&str],
    ) -> ApiResult<Self> {
        let (community, kind): (Option<Uuid>, String) =
            sqlx::query_as("SELECT community_id, type FROM channels WHERE id = $1")
                .bind(channel)
                .fetch_optional(&mut *conn)
                .await?
                .ok_or_else(ApiError::not_found)?;
        let community = community.ok_or_else(ApiError::not_found)?;
        let membership =
            permissions::check_in_shared(conn, community, user, Scope::Channel(channel), need)
                .await?;
        if !kinds.contains(&kind.as_str()) {
            return Err(ApiError::conflict(
                "This channel type does not support this",
            ));
        }
        Ok(Self {
            channel,
            kind,
            membership,
        })
    }

    fn editor(&self) -> bool {
        self.membership.has(Permission::DocumentsEdit)
    }

    /// `403` unless the member may edit documents here.
    fn ensure_editor(&self) -> ApiResult<()> {
        if self.editor() {
            Ok(())
        } else {
            Err(ApiError::forbidden())
        }
    }

    /// `409` if the channel is archived; read under the community lock.
    pub(crate) async fn ensure_open(&self, conn: &mut PgConnection) -> ApiResult<()> {
        let archived: bool = sqlx::query_scalar("SELECT archived FROM channels WHERE id = $1")
            .bind(self.channel)
            .fetch_one(conn)
            .await?;
        if archived {
            Err(ApiError::channel_archived())
        } else {
            Ok(())
        }
    }
}

/// How `open_document` holds the document while the caller works with it.
#[derive(Clone, Copy, PartialEq)]
enum Hold {
    /// A shared lock, so it cannot become a draft (or be deleted) before the
    /// caller has read or commented on what was visible.
    Share,
    /// None: the caller is an editor who locks it (`lock`) to change it.
    Edit,
}

/// Opens the channel of document `id`; `404` if there is none, or if it is
/// a draft and the member may not edit. Locks the community before the
/// document, as every writer does.
async fn open_document(
    conn: &mut PgConnection,
    id: Uuid,
    user: Uuid,
    need: Need,
    hold: Hold,
) -> ApiResult<Space> {
    let channel: Uuid = sqlx::query_scalar("SELECT channel_id FROM documents WHERE id = $1")
        .bind(id)
        .fetch_optional(&mut *conn)
        .await?
        .ok_or_else(ApiError::not_found)?;
    let space = Space::open(conn, channel, user, need, DOCUMENT_CHANNELS).await?;
    let query = match hold {
        Hold::Share => "SELECT status = 'draft' FROM documents WHERE id = $1 FOR SHARE",
        Hold::Edit => "SELECT status = 'draft' FROM documents WHERE id = $1",
    };
    let draft: bool = sqlx::query_scalar(query)
        .bind(id)
        .fetch_optional(&mut *conn)
        .await?
        .ok_or_else(ApiError::not_found)?;
    if draft && !space.editor() {
        return Err(ApiError::not_found());
    }
    Ok(space)
}

/// Serializes creating and moving documents in `channel`. Lock order:
/// community, then this, then documents.
async fn lock_tree(conn: &mut PgConnection, channel: Uuid) -> Result<(), sqlx::Error> {
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended('documents:' || $1::text, 0))")
        .bind(channel)
        .execute(conn)
        .await?;
    Ok(())
}

/// Locks document `id` for a change and returns its current revision; `404`
/// if it was deleted meanwhile. Lock order: community, then document.
async fn lock(conn: &mut PgConnection, id: Uuid) -> ApiResult<i32> {
    sqlx::query_scalar("SELECT revision FROM documents WHERE id = $1 FOR UPDATE")
        .bind(id)
        .fetch_optional(conn)
        .await?
        .ok_or_else(ApiError::not_found)
}

// ---- Documents ----

/// A document as clients see it (`DocumentNode` in
/// `app/src/types/models.ts`).
#[derive(Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
struct Node {
    id: Uuid,
    /// The documents channel.
    space_id: Uuid,
    /// For readers, `null` when the parent is a draft they cannot see.
    parent_id: Option<Uuid>,
    title: String,
    status: String,
    revision: i32,
    /// Order among its siblings (same parent), lowest first.
    position: i32,
    #[serde(with = "time::serde::rfc3339")]
    updated_at: OffsetDateTime,
    /// When it was first published; `null` until then. Kept if it is made
    /// a draft and published again.
    #[serde(with = "time::serde::rfc3339::option")]
    published_at: Option<OffsetDateTime>,
}

/// The columns of `Node` for documents `d`; `$2` is whether the viewer may
/// see drafts.
macro_rules! node_columns {
    () => {
        "d.id, d.channel_id AS space_id,
         CASE WHEN $2 OR (SELECT p.status FROM documents p WHERE p.id = d.parent_id) = 'published'
              THEN d.parent_id END AS parent_id,
         d.title, d.status, d.revision, d.position, d.updated_at, d.published_at"
    };
}

async fn load(conn: &mut PgConnection, id: Uuid, editor: bool) -> ApiResult<Node> {
    sqlx::query_as(concat!(
        "SELECT ",
        node_columns!(),
        " FROM documents d WHERE d.id = $1"
    ))
    .bind(id)
    .bind(editor)
    .fetch_optional(conn)
    .await?
    .ok_or_else(ApiError::not_found)
}

fn title_problem(title: &str) -> Option<&'static str> {
    (!metadata::single_line_ok(title, MAX_TITLE))
        .then_some("1 to 120 characters on one line, without control characters")
}

fn markdown_problem(markdown: &str) -> Option<&'static str> {
    (!metadata::multi_line_ok(markdown, MAX_MARKDOWN))
        .then_some("At most 100000 characters, without control characters")
}

/// `400` in blogs: posts are not nested.
fn ensure_nestable(space: &Space) -> ApiResult<()> {
    if space.kind == "blog" {
        Err(ApiError::validation([(
            "parentId",
            "Blog posts are not nested",
        )]))
    } else {
        Ok(())
    }
}

/// `400` unless `parent` is another document of `channel` that `id` (when
/// moving an existing document) is not an ancestor of.
async fn check_parent(
    conn: &mut PgConnection,
    channel: Uuid,
    parent: Uuid,
    id: Option<Uuid>,
) -> ApiResult<()> {
    let ok: bool = sqlx::query_scalar(
        "WITH RECURSIVE up(id, parent_id) AS (
             SELECT id, parent_id FROM documents WHERE id = $1 AND channel_id = $2
             UNION ALL
             SELECT d.id, d.parent_id FROM documents d JOIN up ON d.id = up.parent_id
         )
         SELECT EXISTS (SELECT 1 FROM up)
            AND NOT EXISTS (SELECT 1 FROM up WHERE id = $3)",
    )
    .bind(parent)
    .bind(channel)
    .bind(id)
    .fetch_one(conn)
    .await?;
    if ok {
        Ok(())
    } else {
        Err(ApiError::validation([(
            "parentId",
            "Must be a document of this channel, and not this one or below it",
        )]))
    }
}

/// `GET /api/v1/channels/{id}/documents`: every document the caller may
/// see, in order among its siblings, for clients to build the tree.
async fn list(
    State(state): State<AppState>,
    session: Authenticated,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Vec<Node>>> {
    let mut tx = state.db.begin().await?;
    let space = Space::open(&mut tx, id, session.user_id, Need::View, DOCUMENT_CHANNELS).await?;
    let nodes = sqlx::query_as(concat!(
        "SELECT ",
        node_columns!(),
        " FROM documents d WHERE d.channel_id = $1 AND ($2 OR d.status = 'published')
          ORDER BY d.position, lower(d.title), d.id"
    ))
    .bind(id)
    .bind(space.editor())
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(Json(nodes))
}

/// A post list position: `microseconds.id` of the last post's
/// `publishedAt`.
fn parse_cursor(cursor: &str) -> Option<(OffsetDateTime, Uuid)> {
    let (micros, id) = cursor.split_once('.')?;
    let micros: i128 = micros.parse().ok()?;
    let at = OffsetDateTime::from_unix_timestamp_nanos(micros.checked_mul(1000)?).ok()?;
    Some((at, id.parse().ok()?))
}

/// `GET /api/v1/channels/{id}/posts?cursor&limit`: a blog's published
/// posts, newest first. Editors find drafts in the document list.
async fn posts(
    State(state): State<AppState>,
    session: Authenticated,
    Path(id): Path<Uuid>,
    Query(page): Query<PageQuery>,
) -> ApiResult<Json<Page<Node>>> {
    let after = page
        .cursor
        .as_deref()
        .map(|cursor| {
            parse_cursor(cursor).ok_or_else(|| ApiError::validation([("cursor", "Invalid cursor")]))
        })
        .transpose()?;
    let mut tx = state.db.begin().await?;
    Space::open(&mut tx, id, session.user_id, Need::View, &["blog"]).await?;
    let rows: Vec<Node> = sqlx::query_as(concat!(
        "SELECT ",
        node_columns!(),
        " FROM documents d WHERE d.channel_id = $1 AND d.status = 'published'
            AND ($3::timestamptz IS NULL OR (d.published_at, d.id) < ($3, $4))
          ORDER BY d.published_at DESC, d.id DESC LIMIT $5"
    ))
    .bind(id)
    .bind(false)
    .bind(after.map(|(at, _)| at))
    .bind(after.map(|(_, id)| id))
    .bind(page.fetch_limit())
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(Json(Page::from_rows(rows, &page, |node| {
        format!(
            "{}.{}",
            node.published_at
                .map_or(0, |at| at.unix_timestamp_nanos() / 1000),
            node.id
        )
    })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct NewDocument {
    title: String,
    parent_id: Option<Uuid>,
    #[serde(default)]
    markdown: String,
}

/// `POST /api/v1/channels/{id}/documents`: a draft, at revision 1.
async fn create(
    State(state): State<AppState>,
    session: Authenticated,
    Path(id): Path<Uuid>,
    Json(input): Json<NewDocument>,
) -> ApiResult<(StatusCode, Json<Node>)> {
    let title = input.title.trim();
    let mut problems = Vec::new();
    if let Some(problem) = title_problem(title) {
        problems.push(("title", problem));
    }
    if let Some(problem) = markdown_problem(&input.markdown) {
        problems.push(("markdown", problem));
    }
    if !problems.is_empty() {
        return Err(ApiError::validation(problems));
    }
    let mut tx = state.db.begin().await?;
    let space = Space::open(
        &mut tx,
        id,
        session.user_id,
        Need::Active,
        DOCUMENT_CHANNELS,
    )
    .await?;
    space.ensure_editor()?;
    space.ensure_open(&mut tx).await?;
    if let Some(parent) = input.parent_id {
        ensure_nestable(&space)?;
        check_parent(&mut tx, id, parent, None).await?;
    }
    // Creation takes turns too, so the cap holds.
    lock_tree(&mut tx, id).await?;
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM documents WHERE channel_id = $1")
        .bind(id)
        .fetch_one(&mut *tx)
        .await?;
    if count >= MAX_DOCUMENTS {
        return Err(ApiError::conflict(
            "This channel has the most documents it may have",
        ));
    }
    let document = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO documents (id, channel_id, parent_id, title, markdown, author_id, position)
         VALUES ($1, $2, $3, $4, $5, $6, (SELECT coalesce(max(position) + 1, 0) FROM documents
             WHERE channel_id = $2 AND parent_id IS NOT DISTINCT FROM $3))",
    )
    .bind(document)
    .bind(id)
    .bind(input.parent_id)
    .bind(title)
    .bind(&input.markdown)
    .bind(session.user_id)
    .execute(&mut *tx)
    .await?;
    record_revision(&mut tx, document, 1, &input.markdown, session.user_id, "").await?;
    communities::levels::award_activity(&mut tx, space.membership.community_id, session.user_id)
        .await?;
    let node = load(&mut tx, document, true).await?;
    tx.commit().await?;
    Ok((StatusCode::CREATED, Json(node)))
}

async fn record_revision(
    conn: &mut PgConnection,
    document: Uuid,
    revision: i32,
    markdown: &str,
    author: Uuid,
    note: &str,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO document_revisions (document_id, revision, markdown, author_id, note)
         VALUES ($1, $2, $3, $4, $5)",
    )
    .bind(document)
    .bind(revision)
    .bind(markdown)
    .bind(author)
    .bind(note)
    .execute(conn)
    .await?;
    Ok(())
}

/// `GET /api/v1/documents/{id}`.
async fn show(
    State(state): State<AppState>,
    session: Authenticated,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Node>> {
    let mut tx = state.db.begin().await?;
    let space = open_document(&mut tx, id, session.user_id, Need::View, Hold::Share).await?;
    let node = load(&mut tx, id, space.editor()).await?;
    tx.commit().await?;
    Ok(Json(node))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct DocumentChange {
    title: Option<String>,
    /// `null` moves it to the top level.
    #[serde(default, deserialize_with = "crate::api::double_option")]
    parent_id: Option<Option<Uuid>>,
    status: Option<String>,
    /// Order among its siblings. A move to another parent without one puts
    /// the page at the bottom of its new level.
    position: Option<i32>,
}

/// `PATCH /api/v1/documents/{id}` `{ title?, parentId?, status?, position? }`:
/// editors. `status` is `draft` or `published`.
async fn update(
    State(state): State<AppState>,
    session: Authenticated,
    Path(id): Path<Uuid>,
    Json(input): Json<DocumentChange>,
) -> ApiResult<Json<Node>> {
    let title = input.title.as_deref().map(str::trim);
    let mut problems = Vec::new();
    if let Some(problem) = title.and_then(title_problem) {
        problems.push(("title", problem));
    }
    if input
        .status
        .as_deref()
        .is_some_and(|status| !matches!(status, "draft" | "published"))
    {
        problems.push(("status", "Must be draft or published"));
    }
    if input
        .position
        .is_some_and(|position| !(0..=communities::MAX_POSITION).contains(&position))
    {
        problems.push(("position", "Must be between 0 and 10000"));
    }
    if !problems.is_empty() {
        return Err(ApiError::validation(problems));
    }
    let mut tx = state.db.begin().await?;
    let space = open_document(&mut tx, id, session.user_id, Need::Active, Hold::Edit).await?;
    space.ensure_editor()?;
    space.ensure_open(&mut tx).await?;
    if input.parent_id.is_some() || input.position.is_some() {
        // Moves in a channel take turns: two crossing moves checked at once
        // could each pass and make a loop, or two pages could both take the
        // bottom of a level.
        lock_tree(&mut tx, space.channel).await?;
    }
    lock(&mut tx, id).await?;
    if let Some(Some(parent)) = input.parent_id {
        ensure_nestable(&space)?;
        check_parent(&mut tx, space.channel, parent, Some(id)).await?;
    }
    sqlx::query(
        "UPDATE documents SET
             title = coalesce($2, title),
             parent_id = CASE WHEN $3 THEN $4 ELSE parent_id END,
             status = coalesce($5, status),
             position = CASE
                 WHEN $6::integer IS NOT NULL THEN $6
                 WHEN $3 AND parent_id IS DISTINCT FROM $4 THEN
                     (SELECT coalesce(max(s.position) + 1, 0) FROM documents s
                      WHERE s.channel_id = documents.channel_id
                        AND s.parent_id IS NOT DISTINCT FROM $4 AND s.id <> documents.id)
                 ELSE position END,
             published_at = CASE WHEN coalesce($5, status) = 'published'
                                 THEN coalesce(published_at, now()) ELSE published_at END,
             updated_at = now()
         WHERE id = $1",
    )
    .bind(id)
    .bind(title)
    .bind(input.parent_id.is_some())
    .bind(input.parent_id.flatten())
    .bind(input.status.as_deref())
    .bind(input.position)
    .execute(&mut *tx)
    .await?;
    let node = load(&mut tx, id, true).await?;
    tx.commit().await?;
    Ok(Json(node))
}

/// `POST /api/v1/documents/{id}/publish`: editors.
async fn publish(
    state: State<AppState>,
    session: Authenticated,
    id: Path<Uuid>,
) -> ApiResult<Json<Node>> {
    let change = DocumentChange {
        title: None,
        parent_id: None,
        status: Some("published".to_owned()),
        position: None,
    };
    update(state, session, id, Json(change)).await
}

/// `DELETE /api/v1/documents/{id}`: editors, unless the channel is
/// archived. Deletes the documents below it, and every revision and comment,
/// too.
async fn remove(
    State(state): State<AppState>,
    session: Authenticated,
    Path(id): Path<Uuid>,
) -> ApiResult<StatusCode> {
    let mut tx = state.db.begin().await?;
    let space = open_document(&mut tx, id, session.user_id, Need::Active, Hold::Edit).await?;
    space.ensure_editor()?;
    space.ensure_open(&mut tx).await?;
    lock(&mut tx, id).await?;
    sqlx::query("DELETE FROM documents WHERE id = $1")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

// ---- Content and revisions ----

/// `DocumentContent` in `app/src/types/models.ts`.
#[derive(Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
struct Content {
    id: Uuid,
    markdown: String,
    revision: i32,
}

async fn load_content(conn: &mut PgConnection, id: Uuid) -> ApiResult<Content> {
    Ok(
        sqlx::query_as("SELECT id, markdown, revision FROM documents WHERE id = $1")
            .bind(id)
            .fetch_one(conn)
            .await?,
    )
}

/// `GET /api/v1/documents/{id}/content`.
async fn content(
    State(state): State<AppState>,
    session: Authenticated,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Content>> {
    let mut tx = state.db.begin().await?;
    open_document(&mut tx, id, session.user_id, Need::View, Hold::Share).await?;
    let content = load_content(&mut tx, id).await?;
    tx.commit().await?;
    Ok(Json(content))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Save {
    markdown: String,
    base_revision: i32,
    #[serde(default)]
    note: String,
}

fn note_problem(note: &str) -> Option<&'static str> {
    (!note.is_empty() && !metadata::single_line_ok(note, MAX_NOTE))
        .then_some("At most 200 characters on one line")
}

fn revision_conflict(current: i32) -> ApiError {
    ApiError::new(
        StatusCode::CONFLICT,
        "revision_conflict",
        format!("The document changed since; it is now at revision {current}"),
    )
}

/// Sets the document's text as a new revision, under the document lock;
/// `None` if it is the text already there. Each stored revision is a full
/// copy, so `author` may store `SAVE_LIMIT` per `SAVE_WINDOW` (`429`).
async fn new_revision(
    conn: &mut PgConnection,
    id: Uuid,
    current: i32,
    markdown: &str,
    author: Uuid,
    note: &str,
) -> ApiResult<Option<(Content, SaveSlot)>> {
    let unchanged: bool = sqlx::query_scalar("SELECT markdown = $2 FROM documents WHERE id = $1")
        .bind(id)
        .bind(markdown)
        .fetch_one(&mut *conn)
        .await?;
    if unchanged {
        return Ok(None);
    }
    let Some(slot) = SaveSlot::reserve(author) else {
        return Err(ApiError::rate_limited());
    };
    let revision = current + 1;
    sqlx::query(
        "UPDATE documents SET markdown = $2, revision = $3, updated_at = now() WHERE id = $1",
    )
    .bind(id)
    .bind(markdown)
    .bind(revision)
    .execute(&mut *conn)
    .await?;
    record_revision(conn, id, revision, markdown, author, note).await?;
    Ok(Some((load_content(conn, id).await?, slot)))
}

/// `PUT /api/v1/documents/{id}/content` `{ markdown, baseRevision, note? }`:
/// editors. `409 revision_conflict` unless `baseRevision` is the current
/// revision. Saving the current text stores no revision.
async fn save(
    State(state): State<AppState>,
    session: Authenticated,
    Path(id): Path<Uuid>,
    Json(input): Json<Save>,
) -> ApiResult<Json<Content>> {
    let mut problems = Vec::new();
    if let Some(problem) = markdown_problem(&input.markdown) {
        problems.push(("markdown", problem));
    }
    if let Some(problem) = note_problem(&input.note) {
        problems.push(("note", problem));
    }
    if !problems.is_empty() {
        return Err(ApiError::validation(problems));
    }
    let mut tx = state.db.begin().await?;
    let space = open_document(&mut tx, id, session.user_id, Need::Active, Hold::Edit).await?;
    space.ensure_editor()?;
    space.ensure_open(&mut tx).await?;
    let current = lock(&mut tx, id).await?;
    if input.base_revision != current {
        return Err(revision_conflict(current));
    }
    let Some((content, slot)) = new_revision(
        &mut tx,
        id,
        current,
        &input.markdown,
        session.user_id,
        &input.note,
    )
    .await?
    else {
        return Ok(Json(load_content(&mut tx, id).await?));
    };
    communities::levels::award_activity(&mut tx, space.membership.community_id, session.user_id)
        .await?;
    tx.commit().await?;
    slot.keep();
    Ok(Json(content))
}

/// `DocumentRevision` in `app/src/types/models.ts`.
#[derive(Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
struct Revision {
    revision: i32,
    author_id: Option<Uuid>,
    #[serde(with = "time::serde::rfc3339")]
    created_at: OffsetDateTime,
    note: String,
}

/// `GET /api/v1/documents/{id}/revisions?cursor&limit`: newest first.
async fn revisions(
    State(state): State<AppState>,
    session: Authenticated,
    Path(id): Path<Uuid>,
    Query(page): Query<PageQuery>,
) -> ApiResult<Json<Page<Revision>>> {
    let before = page
        .cursor
        .as_deref()
        .map(|cursor| {
            cursor
                .parse::<i32>()
                .map_err(|_| ApiError::validation([("cursor", "Invalid cursor")]))
        })
        .transpose()?;
    let mut tx = state.db.begin().await?;
    open_document(&mut tx, id, session.user_id, Need::View, Hold::Share).await?;
    let rows: Vec<Revision> = sqlx::query_as(
        "SELECT revision, author_id, created_at, note FROM document_revisions
         WHERE document_id = $1 AND ($2::int IS NULL OR revision < $2)
         ORDER BY revision DESC LIMIT $3",
    )
    .bind(id)
    .bind(before)
    .bind(page.fetch_limit())
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(Json(Page::from_rows(rows, &page, |revision| {
        revision.revision.to_string()
    })))
}

#[derive(Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
struct RevisionContent {
    revision: i32,
    markdown: String,
    author_id: Option<Uuid>,
    #[serde(with = "time::serde::rfc3339")]
    created_at: OffsetDateTime,
    note: String,
}

/// `GET /api/v1/documents/{id}/revisions/{revision}`: its text, for
/// comparing.
async fn revision(
    State(state): State<AppState>,
    session: Authenticated,
    Path((id, revision)): Path<(Uuid, i32)>,
) -> ApiResult<Json<RevisionContent>> {
    let mut tx = state.db.begin().await?;
    open_document(&mut tx, id, session.user_id, Need::View, Hold::Share).await?;
    let found = sqlx::query_as(
        "SELECT revision, markdown, author_id, created_at, note FROM document_revisions
         WHERE document_id = $1 AND revision = $2",
    )
    .bind(id)
    .bind(revision)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(ApiError::not_found)?;
    tx.commit().await?;
    Ok(Json(found))
}

/// `POST /api/v1/documents/{id}/revisions/{revision}/restore`: editors.
/// Saves that revision's text as a new revision; history is never
/// rewritten. Restoring the current text stores nothing.
async fn restore(
    State(state): State<AppState>,
    session: Authenticated,
    Path((id, revision)): Path<(Uuid, i32)>,
) -> ApiResult<Json<Content>> {
    let mut tx = state.db.begin().await?;
    let space = open_document(&mut tx, id, session.user_id, Need::Active, Hold::Edit).await?;
    space.ensure_editor()?;
    space.ensure_open(&mut tx).await?;
    let current = lock(&mut tx, id).await?;
    let markdown: String = sqlx::query_scalar(
        "SELECT markdown FROM document_revisions WHERE document_id = $1 AND revision = $2",
    )
    .bind(id)
    .bind(revision)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(ApiError::not_found)?;
    let note = format!("Restored revision {revision}");
    let Some((content, slot)) =
        new_revision(&mut tx, id, current, &markdown, session.user_id, &note).await?
    else {
        return Ok(Json(load_content(&mut tx, id).await?));
    };
    tx.commit().await?;
    slot.keep();
    Ok(Json(content))
}

// ---- Comments ----

/// `DocumentComment` in `app/src/types/models.ts`.
#[derive(Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
struct Comment {
    id: Uuid,
    author_id: Option<Uuid>,
    /// Where in the document it refers to, as the client chose to mark it.
    anchor: String,
    body: String,
    #[serde(with = "time::serde::rfc3339")]
    created_at: OffsetDateTime,
}

/// The columns of `Comment`.
macro_rules! comment_columns {
    () => {
        "id, author_id, anchor, body, created_at"
    };
}

static SAVES: Limiter<Uuid> = Limiter::new(SAVE_LIMIT, SAVE_WINDOW);

/// One of `author`'s `SAVE_LIMIT` saves, taken before a revision is stored.
/// Given back when dropped, unless `keep` is called once the revision is
/// committed: a save that fails uses up nothing, and saves sent at once
/// cannot together pass the limit.
struct SaveSlot(Option<(Uuid, Instant)>);

impl SaveSlot {
    fn reserve(author: Uuid) -> Option<Self> {
        let window = SAVES.lock().take(author)?;
        Some(Self(Some((author, window))))
    }

    fn keep(mut self) {
        self.0 = None;
    }
}

impl Drop for SaveSlot {
    fn drop(&mut self) {
        if let Some((author, window)) = self.0.take() {
            SAVES.lock().refund(&author, window);
        }
    }
}

fn allow_comment(user: Uuid) -> bool {
    static LIMITER: Limiter<Uuid> = Limiter::new(COMMENT_LIMIT, COMMENT_WINDOW);
    LIMITER.hit(user)
}

/// `GET /api/v1/documents/{id}/comments?cursor&limit`: oldest first.
async fn comments(
    State(state): State<AppState>,
    session: Authenticated,
    Path(id): Path<Uuid>,
    Query(page): Query<PageQuery>,
) -> ApiResult<Json<Page<Comment>>> {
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
    open_document(&mut tx, id, session.user_id, Need::View, Hold::Share).await?;
    let rows: Vec<Comment> = sqlx::query_as(concat!(
        "SELECT ",
        comment_columns!(),
        " FROM document_comments
         WHERE document_id = $1 AND ($2::uuid IS NULL OR id > $2)
         ORDER BY id LIMIT $3"
    ))
    .bind(id)
    .bind(after)
    .bind(page.fetch_limit())
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(Json(Page::from_rows(rows, &page, |comment| {
        comment.id.to_string()
    })))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct NewComment {
    #[serde(default)]
    anchor: String,
    body: String,
}

fn comment_problems(anchor: &str, body: &str) -> Vec<(&'static str, &'static str)> {
    let mut problems = Vec::new();
    if !anchor.is_empty() && !metadata::single_line_ok(anchor, MAX_ANCHOR) {
        problems.push(("anchor", "At most 200 characters on one line"));
    }
    if body.trim().is_empty() || !metadata::multi_line_ok(body, MAX_COMMENT) {
        problems.push(("body", "1 to 2000 characters, without control characters"));
    }
    problems
}

/// `POST /api/v1/documents/{id}/comments` `{ anchor?, body }`:
/// `messages.send` in the channel.
async fn comment(
    State(state): State<AppState>,
    session: Authenticated,
    Path(id): Path<Uuid>,
    Json(input): Json<NewComment>,
) -> ApiResult<(StatusCode, Json<Comment>)> {
    let problems = comment_problems(&input.anchor, &input.body);
    if !problems.is_empty() {
        return Err(ApiError::validation(problems));
    }
    let mut tx = state.db.begin().await?;
    let space = open_document(&mut tx, id, session.user_id, Need::Active, Hold::Share).await?;
    if !space.membership.has(Permission::MessagesSend) {
        return Err(ApiError::forbidden());
    }
    space.ensure_open(&mut tx).await?;
    if !allow_comment(session.user_id) {
        return Err(ApiError::rate_limited());
    }
    let comment: Comment = sqlx::query_as(concat!(
        "INSERT INTO document_comments (id, document_id, author_id, anchor, body)
         VALUES ($1, $2, $3, $4, $5) RETURNING ",
        comment_columns!()
    ))
    .bind(Uuid::now_v7())
    .bind(id)
    .bind(session.user_id)
    .bind(&input.anchor)
    .bind(&input.body)
    .fetch_one(&mut *tx)
    .await?;
    communities::levels::award_activity(&mut tx, space.membership.community_id, session.user_id)
        .await?;
    tx.commit().await?;
    Ok((StatusCode::CREATED, Json(comment)))
}

/// Opens comment `id` for `user`, who must be its author or an editor;
/// returns the space and whether they wrote it.
async fn open_comment(conn: &mut PgConnection, id: Uuid, user: Uuid) -> ApiResult<(Space, bool)> {
    let (document, author): (Uuid, Option<Uuid>) =
        sqlx::query_as("SELECT document_id, author_id FROM document_comments WHERE id = $1")
            .bind(id)
            .fetch_optional(&mut *conn)
            .await?
            .ok_or_else(ApiError::not_found)?;
    let space = open_document(conn, document, user, Need::Active, Hold::Share).await?;
    Ok((space, author == Some(user)))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CommentChange {
    body: String,
}

/// `PUT /api/v1/document-comments/{id}` `{ body }`: its author, while they
/// may still comment there (like editing a message).
async fn edit_comment(
    State(state): State<AppState>,
    session: Authenticated,
    Path(id): Path<Uuid>,
    Json(input): Json<CommentChange>,
) -> ApiResult<Json<Comment>> {
    let problems = comment_problems("", &input.body);
    if !problems.is_empty() {
        return Err(ApiError::validation(problems));
    }
    let mut tx = state.db.begin().await?;
    let (space, mine) = open_comment(&mut tx, id, session.user_id).await?;
    if !mine || !space.membership.has(Permission::MessagesSend) {
        return Err(ApiError::forbidden());
    }
    space.ensure_open(&mut tx).await?;
    let comment: Comment = sqlx::query_as(concat!(
        "UPDATE document_comments SET body = $2 WHERE id = $1 RETURNING ",
        comment_columns!()
    ))
    .bind(id)
    .bind(&input.body)
    .fetch_one(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(Json(comment))
}

/// `DELETE /api/v1/document-comments/{id}`: its author (even without
/// `messages.send` any more, like deleting one's own message), or an editor.
async fn delete_comment(
    State(state): State<AppState>,
    session: Authenticated,
    Path(id): Path<Uuid>,
) -> ApiResult<StatusCode> {
    let mut tx = state.db.begin().await?;
    let (space, mine) = open_comment(&mut tx, id, session.user_id).await?;
    if !mine && !space.editor() {
        return Err(ApiError::forbidden());
    }
    space.ensure_open(&mut tx).await?;
    sqlx::query("DELETE FROM document_comments WHERE id = $1")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn save_slots_are_given_back_unless_kept() {
        let author = Uuid::now_v7();
        for _ in 0..SAVE_LIMIT * 2 {
            drop(SaveSlot::reserve(author).expect("a dropped slot is given back"));
        }
        for _ in 0..SAVE_LIMIT {
            SaveSlot::reserve(author).expect("under the limit").keep();
        }
        assert!(SaveSlot::reserve(author).is_none());
    }
}
