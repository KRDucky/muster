//! Forum threads: titled, tagged conversations in `forum` channels. A
//! thread's posts are messages of its channel, so editing, deleting,
//! reacting, mentions, search and unread counts work through the usual
//! message routes; the opening post shares the thread's id. This module
//! lists, starts, changes and deletes threads, and lists and adds posts.
//!
//! Members with `messages.send` start threads and reply; a thread's author
//! may retitle and retag it and delete it. `messages.manage` may do all of
//! that to any thread, and pin and lock threads. A locked thread takes no
//! new replies, except from those with `messages.manage`.

use axum::{
    Router,
    extract::State,
    http::{HeaderMap, StatusCode},
    routing::get,
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::{PgConnection, Postgres, Transaction};
use time::OffsetDateTime;
use uuid::Uuid;

use super::{
    Message, NewMessage, access::Access, allow_send, broadcast, broadcast_message, created, draft,
    emit_created, idempotency_key, insert, message_columns, publish, retried,
};
use crate::{
    AppState,
    api::{ApiError, ApiResult, Json, Page, PageQuery, Path, Query},
    auth::Authenticated,
    metadata, notifications,
    permissions::{self, Need, Permission},
};

/// Longest thread title, in characters.
const MAX_TITLE: usize = 120;
/// Tags per thread, and the longest tag, in characters.
const MAX_TAGS: usize = 5;
const MAX_TAG: usize = 24;

pub(super) fn router() -> Router<AppState> {
    Router::new()
        .route("/api/v1/channels/{id}/threads", get(list).post(start))
        .route(
            "/api/v1/threads/{id}",
            get(show).patch(update).delete(remove),
        )
        .route("/api/v1/threads/{id}/posts", get(posts).post(reply))
        .route("/api/v1/communities/{id}/forums", get(summaries))
}

/// The latest active thread of a forum, on the board.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct LatestThread {
    id: Uuid,
    title: String,
    author_id: Option<Uuid>,
    #[serde(with = "time::serde::rfc3339")]
    last_activity_at: OffsetDateTime,
}

/// One forum channel on the community's forum board.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ForumSummary {
    channel_id: Uuid,
    archived: bool,
    thread_count: i64,
    /// Posts in its threads, opening posts included.
    post_count: i64,
    #[serde(with = "time::serde::rfc3339::option")]
    last_activity_at: Option<OffsetDateTime>,
    latest_thread: Option<LatestThread>,
}

#[derive(sqlx::FromRow)]
struct SummaryRow {
    id: Uuid,
    group_id: Option<Uuid>,
    category_id: Option<Uuid>,
    archived: bool,
    thread_count: i64,
    post_count: i64,
    latest_id: Option<Uuid>,
    latest_title: Option<String>,
    latest_author: Option<Uuid>,
    latest_activity: Option<OffsetDateTime>,
}

/// `GET /api/v1/communities/{id}/forums`: every forum channel the caller can
/// view, in channel order, with its thread and post counts and its latest
/// active thread. Channels they cannot view are left out entirely.
async fn summaries(
    State(state): State<AppState>,
    user: Authenticated,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Vec<ForumSummary>>> {
    let mut conn = state.db.acquire().await?;
    let me = permissions::check_shared(&mut conn, id, user.user_id, Need::View).await?;
    let rows: Vec<SummaryRow> = sqlx::query_as(
        "SELECT ch.id, ch.group_id, ch.category_id, ch.archived,
                (SELECT count(*) FROM forum_threads t WHERE t.channel_id = ch.id) AS thread_count,
                (SELECT count(*) FROM messages m JOIN forum_threads t ON t.id = m.thread_id
                  WHERE t.channel_id = ch.id) AS post_count,
                latest.id AS latest_id, latest.title AS latest_title,
                latest.author_id AS latest_author, latest.last_activity_at AS latest_activity
         FROM channels ch
         LEFT JOIN LATERAL (
             SELECT t.id, t.title, t.author_id, t.last_activity_at FROM forum_threads t
             WHERE t.channel_id = ch.id
             ORDER BY t.last_activity_at DESC, t.id DESC LIMIT 1
         ) latest ON true
         WHERE ch.community_id = $1 AND ch.type = 'forum'
         ORDER BY ch.position, ch.id",
    )
    .bind(id)
    .fetch_all(&mut *conn)
    .await?;
    let items = rows
        .into_iter()
        .filter(|row| {
            me.is_owner
                || me
                    .in_channel(row.group_id, row.category_id, row.id)
                    .contains(&Permission::ChannelsView)
        })
        .map(|row| {
            let latest_thread = match (row.latest_id, row.latest_title, row.latest_activity) {
                (Some(id), Some(title), Some(last_activity_at)) => Some(LatestThread {
                    id,
                    title,
                    author_id: row.latest_author,
                    last_activity_at,
                }),
                _ => None,
            };
            ForumSummary {
                channel_id: row.id,
                archived: row.archived,
                thread_count: row.thread_count,
                post_count: row.post_count,
                last_activity_at: row.latest_activity,
                latest_thread,
            }
        })
        .collect();
    Ok(Json(items))
}

/// A thread as clients see it (`ForumThread` in `app/src/types/models.ts`).
#[derive(Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
struct Thread {
    id: Uuid,
    channel_id: Uuid,
    title: String,
    tags: Vec<String>,
    /// `null` once the author's account is deleted.
    author_id: Option<Uuid>,
    /// Posts after the opening one.
    reply_count: i64,
    #[serde(with = "time::serde::rfc3339")]
    created_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339")]
    last_activity_at: OffsetDateTime,
    pinned: bool,
    locked: bool,
}

/// The columns of `Thread` for threads `t`.
macro_rules! thread_columns {
    () => {
        "t.id, t.channel_id, t.title, t.tags, t.author_id,
         (SELECT count(*) FROM messages p WHERE p.thread_id = t.id AND p.id <> t.id)
             AS reply_count,
         t.created_at, t.last_activity_at,
         t.pinned_at IS NOT NULL AS pinned, t.locked_at IS NOT NULL AS locked"
    };
}

async fn load_thread(conn: &mut PgConnection, id: Uuid) -> ApiResult<Thread> {
    sqlx::query_as(concat!(
        "SELECT ",
        thread_columns!(),
        " FROM forum_threads t WHERE t.id = $1"
    ))
    .bind(id)
    .fetch_optional(conn)
    .await?
    .ok_or_else(ApiError::not_found)
}

/// Whether message `id` opens a thread: it is deleted with the thread only.
pub(super) async fn opens_thread(conn: &mut PgConnection, id: Uuid) -> ApiResult<bool> {
    Ok(
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM forum_threads WHERE id = $1)")
            .bind(id)
            .fetch_one(conn)
            .await?,
    )
}

/// `409` unless the channel is a forum.
fn ensure_forum(access: &Access) -> ApiResult<()> {
    if access.is_forum() {
        Ok(())
    } else {
        Err(ApiError::conflict("This channel type has no threads"))
    }
}

/// Locks the thread once the community is locked; returns its author and
/// whether it is locked. `404` if it was deleted meanwhile.
async fn lock_thread(conn: &mut PgConnection, id: Uuid) -> ApiResult<(Option<Uuid>, bool)> {
    sqlx::query_as(
        "SELECT author_id, locked_at IS NOT NULL FROM forum_threads WHERE id = $1 FOR UPDATE",
    )
    .bind(id)
    .fetch_optional(conn)
    .await?
    .ok_or_else(ApiError::not_found)
}

fn title_problem(title: &str) -> Option<&'static str> {
    (!metadata::single_line_ok(title, MAX_TITLE))
        .then_some("1 to 120 characters on one line, without control characters")
}

/// Trimmed, distinct (ignoring case) tags, or what is wrong with them.
fn checked_tags(tags: &[String]) -> Result<Vec<String>, &'static str> {
    if tags.len() > MAX_TAGS {
        return Err("At most 5 tags");
    }
    let mut checked: Vec<String> = Vec::new();
    for tag in tags {
        let tag = tag.trim();
        if !metadata::single_line_ok(tag, MAX_TAG) {
            return Err("Each tag is 1 to 24 characters on one line, without control characters");
        }
        if checked
            .iter()
            .any(|seen| seen.to_lowercase() == tag.to_lowercase())
        {
            return Err("Tags must be distinct");
        }
        checked.push(tag.to_owned());
    }
    Ok(checked)
}

// ---- Threads ----

/// A thread list position: `pinned.microseconds.id` of the last thread.
fn parse_cursor(cursor: &str) -> Option<(bool, OffsetDateTime, Uuid)> {
    let mut parts = cursor.splitn(3, '.');
    let pinned = match parts.next()? {
        "1" => true,
        "0" => false,
        _ => return None,
    };
    let micros: i128 = parts.next()?.parse().ok()?;
    let at = OffsetDateTime::from_unix_timestamp_nanos(micros.checked_mul(1000)?).ok()?;
    let id = parts.next()?.parse().ok()?;
    Some((pinned, at, id))
}

fn cursor_of(thread: &Thread) -> String {
    format!(
        "{}.{}.{}",
        u8::from(thread.pinned),
        thread.last_activity_at.unix_timestamp_nanos() / 1000,
        thread.id
    )
}

/// `GET /api/v1/channels/{id}/threads`: pinned threads first, then the most
/// recently active.
async fn list(
    State(state): State<AppState>,
    session: Authenticated,
    Path(id): Path<Uuid>,
    Query(page): Query<PageQuery>,
) -> ApiResult<Json<Page<Thread>>> {
    let after = page
        .cursor
        .as_deref()
        .map(|cursor| {
            parse_cursor(cursor).ok_or_else(|| ApiError::validation([("cursor", "Invalid cursor")]))
        })
        .transpose()?;
    let mut tx = state.db.begin().await?;
    let access = Access::channel(&mut tx, id, session.user_id, Need::View).await?;
    ensure_forum(&access)?;
    let rows: Vec<Thread> = sqlx::query_as(concat!(
        "SELECT ",
        thread_columns!(),
        " FROM forum_threads t WHERE t.channel_id = $1
            AND ($2::boolean IS NULL
                 OR (t.pinned_at IS NOT NULL, t.last_activity_at, t.id) < ($2, $3, $4))
          ORDER BY t.pinned_at IS NOT NULL DESC, t.last_activity_at DESC, t.id DESC
          LIMIT $5"
    ))
    .bind(id)
    .bind(after.map(|(pinned, _, _)| pinned))
    .bind(after.map(|(_, at, _)| at))
    .bind(after.map(|(_, _, id)| id))
    .bind(page.fetch_limit())
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(Json(Page::from_rows(rows, &page, cursor_of)))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct NewThread {
    title: String,
    #[serde(default)]
    tags: Vec<String>,
    #[serde(default)]
    body: String,
    markup: Option<String>,
    #[serde(default)]
    attachment_ids: Vec<Uuid>,
}

/// The caller's earlier thread started with `key`, if any.
async fn retried_thread(
    conn: &mut PgConnection,
    author: Uuid,
    key: Uuid,
    channel: Uuid,
) -> ApiResult<Option<Thread>> {
    let earlier: Option<(Uuid, Uuid, Option<Uuid>)> = sqlx::query_as(
        "SELECT id, channel_id, thread_id FROM messages
         WHERE author_id = $1 AND idempotency_key = $2",
    )
    .bind(author)
    .bind(key)
    .fetch_optional(&mut *conn)
    .await?;
    match earlier {
        None => Ok(None),
        Some((id, earlier_channel, thread)) if earlier_channel == channel && thread == Some(id) => {
            Ok(Some(load_thread(conn, id).await?))
        }
        Some(_) => Err(ApiError::conflict(
            "This Idempotency-Key was already used for another post",
        )),
    }
}

/// `POST /api/v1/channels/{id}/threads`: starts a thread with its opening
/// post. With an `Idempotency-Key`, a retry returns the original thread
/// (`200`) instead of a duplicate.
async fn start(
    State(state): State<AppState>,
    session: Authenticated,
    Path(id): Path<Uuid>,
    headers: HeaderMap,
    Json(input): Json<NewThread>,
) -> ApiResult<(StatusCode, Json<Thread>)> {
    let key = idempotency_key(&headers)?;
    let title = input.title.trim();
    let mut problems = Vec::new();
    if let Some(problem) = title_problem(title) {
        problems.push(("title", problem));
    }
    let tags = checked_tags(&input.tags).unwrap_or_else(|problem| {
        problems.push(("tags", problem));
        Vec::new()
    });
    let draft = match draft(
        &input.body,
        input.markup.as_deref(),
        None,
        &input.attachment_ids,
    ) {
        Ok(draft) if problems.is_empty() => draft,
        Ok(_) => return Err(ApiError::validation(problems)),
        Err(more) => {
            problems.extend(more);
            return Err(ApiError::validation(problems));
        }
    };

    let mut tx = state.db.begin().await?;
    let access = Access::channel(&mut tx, id, session.user_id, Need::Active).await?;
    if !access.may_post()? {
        return Err(ApiError::forbidden());
    }
    ensure_forum(&access)?;
    access.ensure_open(&mut tx).await?;
    if let Some(key) = key
        && let Some(original) = retried_thread(&mut tx, session.user_id, key, id).await?
    {
        return Ok((StatusCode::OK, Json(original)));
    }
    if !allow_send(session.user_id) {
        return Err(ApiError::rate_limited());
    }
    let thread_id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO forum_threads (id, channel_id, author_id, title, tags)
         VALUES ($1, $2, $3, $4, $5)",
    )
    .bind(thread_id)
    .bind(id)
    .bind(session.user_id)
    .bind(title)
    .bind(&tags)
    .execute(&mut *tx)
    .await?;
    let opened = insert(
        &mut tx,
        thread_id,
        id,
        Some(thread_id),
        session.user_id,
        &draft,
        key,
    )
    .await?;
    if !opened {
        drop(tx);
        let mut fresh = state.db.begin().await?;
        return match retried_thread(&mut fresh, session.user_id, key.unwrap_or_default(), id)
            .await?
        {
            Some(original) => Ok((StatusCode::OK, Json(original))),
            None => Err(ApiError::conflict(
                "A retry with this Idempotency-Key is in progress",
            )),
        };
    }
    let (message, mentions) =
        created(&mut tx, &access, session.user_id, thread_id, draft.body).await?;
    emit_created(
        &mut tx,
        state.instance_id,
        &access,
        session.user_id,
        thread_id,
        Some(thread_id),
        draft.body,
    )
    .await?;
    let thread = load_thread(&mut tx, thread_id).await?;
    tx.commit().await?;
    broadcast(
        &state,
        &access,
        json!({ "type": "forum.thread.created", "thread": &thread }),
    )
    .await;
    broadcast_message(&state, &access, "message.created", &message).await;
    notifications::deliver(&state, &mentions);
    Ok((StatusCode::CREATED, Json(thread)))
}

/// `GET /api/v1/threads/{id}`.
async fn show(
    State(state): State<AppState>,
    session: Authenticated,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Thread>> {
    let mut tx = state.db.begin().await?;
    Access::thread(&mut tx, id, session.user_id, Need::View).await?;
    let thread = load_thread(&mut tx, id).await?;
    tx.commit().await?;
    Ok(Json(thread))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ThreadChange {
    title: Option<String>,
    tags: Option<Vec<String>>,
    pinned: Option<bool>,
    locked: Option<bool>,
}

/// `PATCH /api/v1/threads/{id}`: the author (while they may post) or
/// `messages.manage` changes `title` and `tags`; only `messages.manage`
/// changes `pinned` and `locked`.
async fn update(
    State(state): State<AppState>,
    session: Authenticated,
    Path(id): Path<Uuid>,
    Json(input): Json<ThreadChange>,
) -> ApiResult<Json<Thread>> {
    let title = input.title.as_deref().map(str::trim);
    let mut problems = Vec::new();
    if let Some(problem) = title.and_then(title_problem) {
        problems.push(("title", problem));
    }
    let tags = match input.tags.as_deref().map(checked_tags).transpose() {
        Ok(tags) => tags,
        Err(problem) => {
            problems.push(("tags", problem));
            None
        }
    };
    if !problems.is_empty() {
        return Err(ApiError::validation(problems));
    }

    let mut tx = state.db.begin().await?;
    let access = Access::thread(&mut tx, id, session.user_id, Need::Active).await?;
    let (author, _) = lock_thread(&mut tx, id).await?;
    let manages = access.may_manage();
    let may_edit = manages || (author == Some(session.user_id) && access.may_post()?);
    let moderates = input.pinned.is_some() || input.locked.is_some();
    if !may_edit || (moderates && !manages) {
        return Err(ApiError::forbidden());
    }
    access.ensure_open(&mut tx).await?;
    sqlx::query(
        "UPDATE forum_threads SET
             title = coalesce($2, title),
             tags = coalesce($3, tags),
             pinned_at = CASE WHEN $4::boolean IS NULL THEN pinned_at
                              WHEN $4 THEN coalesce(pinned_at, now()) END,
             locked_at = CASE WHEN $5::boolean IS NULL THEN locked_at
                              WHEN $5 THEN coalesce(locked_at, now()) END
         WHERE id = $1",
    )
    .bind(id)
    .bind(title)
    .bind(tags)
    .bind(input.pinned)
    .bind(input.locked)
    .execute(&mut *tx)
    .await?;
    let thread = load_thread(&mut tx, id).await?;
    tx.commit().await?;
    broadcast(
        &state,
        &access,
        json!({ "type": "forum.thread.updated", "thread": &thread }),
    )
    .await;
    Ok(Json(thread))
}

/// `DELETE /api/v1/threads/{id}`: the author, or `messages.manage`. Deletes
/// its posts too.
async fn remove(
    State(state): State<AppState>,
    session: Authenticated,
    Path(id): Path<Uuid>,
) -> ApiResult<StatusCode> {
    let mut tx = state.db.begin().await?;
    let access = Access::thread(&mut tx, id, session.user_id, Need::Active).await?;
    let (author, _) = lock_thread(&mut tx, id).await?;
    if author != Some(session.user_id) && !access.may_manage() {
        return Err(ApiError::forbidden());
    }
    sqlx::query("DELETE FROM forum_threads WHERE id = $1")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    broadcast(
        &state,
        &access,
        json!({ "type": "forum.thread.deleted", "threadId": id, "channelId": access.channel }),
    )
    .await;
    Ok(StatusCode::NO_CONTENT)
}

// ---- Posts ----

/// `GET /api/v1/threads/{id}/posts`: oldest first, the opening post first.
async fn posts(
    State(state): State<AppState>,
    session: Authenticated,
    Path(id): Path<Uuid>,
    Query(page): Query<PageQuery>,
) -> ApiResult<Json<Page<Message>>> {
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
    Access::thread(&mut tx, id, session.user_id, Need::View).await?;
    let rows: Vec<Message> = sqlx::query_as(concat!(
        "SELECT ",
        message_columns!("$4"),
        " FROM messages m WHERE m.thread_id = $1 AND ($2::uuid IS NULL OR m.id > $2)
          ORDER BY m.id LIMIT $3"
    ))
    .bind(id)
    .bind(after)
    .bind(page.fetch_limit())
    .bind(session.user_id)
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(Json(Page::from_rows(rows, &page, |message| {
        message.id.to_string()
    })))
}

/// `POST /api/v1/threads/{id}/posts`: replies, like sending a message
/// (`Idempotency-Key` included). `409` in a locked thread, except for
/// `messages.manage`.
async fn reply(
    State(state): State<AppState>,
    session: Authenticated,
    Path(id): Path<Uuid>,
    headers: HeaderMap,
    Json(input): Json<NewMessage>,
) -> ApiResult<(StatusCode, Json<Message>)> {
    let key = idempotency_key(&headers)?;
    let draft = draft(
        &input.body,
        input.markup.as_deref(),
        input.reply_to_id,
        &input.attachment_ids,
    )
    .map_err(ApiError::validation)?;
    let mut tx: Transaction<'_, Postgres> = state.db.begin().await?;
    let access = Access::thread(&mut tx, id, session.user_id, Need::Active).await?;
    if !access.may_post()? {
        return Err(ApiError::forbidden());
    }
    access.ensure_open(&mut tx).await?;
    let (_, locked) = lock_thread(&mut tx, id).await?;
    if locked && !access.may_manage() {
        // A retry of a reply that got in before the lock still gets it.
        if let Some(key) = key
            && let Some(original) =
                retried(&mut tx, session.user_id, key, access.channel, Some(id)).await?
        {
            return Ok((StatusCode::OK, Json(original)));
        }
        return Err(ApiError::conflict("The thread is locked"));
    }
    // Rolled back with the rest when `publish` answers without posting.
    // `now()` is when this transaction began: a reply that waited for the
    // lock behind a later one must not move the thread back.
    sqlx::query(
        "UPDATE forum_threads SET last_activity_at = greatest(last_activity_at, now())
         WHERE id = $1",
    )
    .bind(id)
    .execute(&mut *tx)
    .await?;
    publish(&state, tx, &access, session.user_id, Some(id), &draft, key).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tags_are_trimmed_distinct_and_bounded() {
        let tags =
            |list: &[&str]| -> Vec<String> { list.iter().map(|t| (*t).to_owned()).collect() };
        assert_eq!(
            checked_tags(&tags(&[" Guide ", "Bug"])),
            Ok(tags(&["Guide", "Bug"]))
        );
        assert!(checked_tags(&tags(&["Bug", "bug"])).is_err());
        assert!(checked_tags(&tags(&["   "])).is_err());
        assert!(checked_tags(&tags(&["a", "b", "c", "d", "e"])).is_ok());
        assert!(checked_tags(&tags(&["a", "b", "c", "d", "e", "f"])).is_err());
        assert!(checked_tags(&tags(&[&"x".repeat(24)])).is_ok());
        assert!(checked_tags(&tags(&[&"x".repeat(25)])).is_err());
    }

    #[test]
    fn cursor_round_trips() {
        let id = Uuid::now_v7();
        let at = OffsetDateTime::from_unix_timestamp_nanos(1_700_000_000_123_456_000).unwrap();
        assert_eq!(
            parse_cursor(&format!("1.1700000000123456.{id}")),
            Some((true, at, id))
        );
        assert_eq!(
            parse_cursor(&format!("0.1700000000123456.{id}")),
            Some((false, at, id))
        );
        assert_eq!(parse_cursor(&format!("2.1.{id}")), None);
        assert_eq!(parse_cursor("1.x.y"), None);
        assert_eq!(parse_cursor(&id.to_string()), None);
    }
}
