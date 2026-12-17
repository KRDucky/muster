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
    routing::{get, post},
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
/// Topics on a numbered page of a forum, and posts on a page of a topic.
const TOPICS_PER_PAGE: i64 = 25;
const POSTS_PER_PAGE: i64 = 20;
/// The longest card preview, in characters, ellipsis included.
const MAX_PREVIEW: usize = 140;

pub(super) fn router() -> Router<AppState> {
    Router::new()
        .route("/api/v1/channels/{id}/threads", get(list).post(start))
        .route(
            "/api/v1/threads/{id}",
            get(show).patch(update).delete(remove),
        )
        .route("/api/v1/threads/{id}/posts", get(posts).post(reply))
        .route("/api/v1/communities/{id}/forums", get(summaries))
        .route("/api/v1/communities/{id}/forums/read", post(read_area))
        .route("/api/v1/threads/{id}/read", post(read_topic))
        .route("/api/v1/forum-posts/{id}", get(locate))
}

/// `?page=N` (from 1), for the numbered pages of forums and topics.
#[derive(Default)]
struct PageNumber {
    page: Option<String>,
}

impl PageNumber {
    /// The requested page, if any; `400` unless it is a whole number from 1.
    fn number(&self) -> ApiResult<Option<i64>> {
        self.page
            .as_deref()
            .map(|page| {
                page.parse::<i64>()
                    .ok()
                    .filter(|page| (1..=i64::from(i32::MAX)).contains(page))
                    .ok_or_else(|| ApiError::validation([("page", "A whole number from 1")]))
            })
            .transpose()
    }
}

/// One numbered page of a listing.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Numbered<T, E = ()> {
    items: Vec<T>,
    #[serde(flatten)]
    extra: E,
    page: i64,
    page_count: i64,
    total: i64,
}

impl<T, E> Numbered<T, E> {
    fn new(items: Vec<T>, extra: E, page: i64, total: i64, per_page: i64) -> Self {
        Self {
            items,
            extra,
            page,
            page_count: (total + per_page - 1) / per_page,
            total,
        }
    }
}

/// A card's preview: the opening post's first line with text in it, without
/// Markdown markers, cut to `MAX_PREVIEW` characters with an ellipsis.
fn preview(body: &str) -> String {
    let own = forum_plain(body, false);
    let body = if own.trim().is_empty() {
        forum_plain(body, true)
    } else {
        own
    };
    let line = body
        .lines()
        .map(|line| {
            let line: Vec<char> = line
                .trim()
                .trim_start_matches(['#', '>', '-', '+', '*'])
                .trim()
                .chars()
                .collect();
            // A marker between two letters or digits is part of the word (`snake_case`).
            let inside = |i: usize| {
                i > 0
                    && line[i - 1].is_alphanumeric()
                    && line.get(i + 1).is_some_and(|c| c.is_alphanumeric())
            };
            line.iter()
                .enumerate()
                .filter(|&(i, c)| !matches!(c, '*' | '_' | '`' | '~') || inside(i))
                .map(|(_, c)| *c)
                .collect::<String>()
        })
        .find(|line| !line.trim().is_empty())
        .unwrap_or_default();
    let line = line.trim();
    if line.chars().count() <= MAX_PREVIEW {
        line.to_owned()
    } else {
        let cut: String = line.chars().take(MAX_PREVIEW - 1).collect();
        format!("{}…", cut.trim_end())
    }
}

/// A post's text without its forum tags: a details block becomes its
/// summary, a spoiler "(spoiler)", and quotes are left out unless
/// `keep_quotes` (then only their tags go).
fn forum_plain(body: &str, keep_quotes: bool) -> String {
    let mut out = String::new();
    let mut rest = body;
    let mut quotes = 0usize;
    while let Some(at) = rest.find('[') {
        let (before, tag) = rest.split_at(at);
        if quotes == 0 {
            out.push_str(before);
        }
        let Some(end) = tag.find(']') else {
            rest = tag;
            break;
        };
        let name = &tag[1..end];
        rest = &tag[end + 1..];
        if name == "quote" || name.starts_with("quote=") {
            quotes += usize::from(!keep_quotes);
        } else if name == "/quote" {
            quotes = quotes.saturating_sub(1);
        } else if quotes > 0 || name == "/details" {
        } else if let Some(summary) = name.strip_prefix("details=") {
            out.push_str(summary.trim_matches('"'));
            out.push('\n');
        } else if let Some(close) = (name == "spoiler")
            .then(|| rest.find("[/spoiler]"))
            .flatten()
        {
            out.push_str("(spoiler)");
            rest = &rest[close + 10..];
        } else {
            out.push_str(&tag[..=end]);
        }
    }
    if quotes == 0 {
        out.push_str(rest);
    }
    out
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
    /// Whether any topic has posts the caller hasn't read.
    unread: bool,
}

/// The forum board: its forums, and the community's newest member.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Board {
    forums: Vec<ForumSummary>,
    newest_member_id: Option<Uuid>,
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
    unread: bool,
}

/// What is unread to `$U` in topic `t`, with its marker `r` and the
/// reader's join `j`: posts after the marker, by others, sent since joining.
/// Read through messages_thread_number_idx.
macro_rules! unread_posts {
    ($user:literal) => {
        concat!(
            "FROM messages p WHERE p.thread_id = t.id
               AND p.post_number > coalesce(r.last_read_number, 0)
               AND p.author_id IS DISTINCT FROM ",
            $user,
            " AND (p.created_at > j.joined_at) IS TRUE"
        )
    };
}

/// `GET /api/v1/communities/{id}/forums`: every forum channel the caller can
/// view, in channel order, with its thread and post counts and its latest
/// active thread. Channels they cannot view are left out entirely.
async fn summaries(
    State(state): State<AppState>,
    user: Authenticated,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Board>> {
    let mut conn = state.db.acquire().await?;
    let me = permissions::check_shared(&mut conn, id, user.user_id, Need::View).await?;
    let rows: Vec<SummaryRow> = sqlx::query_as(concat!(
        "SELECT ch.id, ch.group_id, ch.category_id, ch.archived,
                EXISTS (SELECT 1 FROM forum_threads t
                        LEFT JOIN forum_thread_reads r ON r.thread_id = t.id AND r.user_id = $2
                        WHERE t.channel_id = ch.id
                          AND t.last_post_number > coalesce(r.last_read_number, 0)
                          AND EXISTS (SELECT 1 ",
        unread_posts!("$2"),
        ")) AS unread,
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
         LEFT JOIN (SELECT joined_at FROM community_members
                    WHERE community_id = $1 AND user_id = $2) j ON true
         WHERE ch.community_id = $1 AND ch.type = 'forum'
         ORDER BY ch.position, ch.id"
    ))
    .bind(id)
    .bind(user.user_id)
    .fetch_all(&mut *conn)
    .await?;
    let newest_member_id: Option<Uuid> = sqlx::query_scalar(
        "SELECT user_id FROM community_members WHERE community_id = $1
         ORDER BY joined_at DESC, user_id DESC LIMIT 1",
    )
    .bind(id)
    .fetch_optional(&mut *conn)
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
                unread: row.unread,
            }
        })
        .collect();
    Ok(Json(Board {
        forums: items,
        newest_member_id,
    }))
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

/// `tags` spelled as the forum already spells them, ignoring case (a new
/// "bug" in a forum that has "Bug" becomes "Bug"); the most used spelling wins.
async fn canonical_tags(
    conn: &mut PgConnection,
    channel: Uuid,
    tags: Vec<String>,
) -> ApiResult<Vec<String>> {
    if tags.is_empty() {
        return Ok(tags);
    }
    let known: Vec<String> = sqlx::query_scalar(
        "SELECT DISTINCT ON (lower(tag)) tag FROM (
             SELECT tag, count(*) AS uses
             FROM forum_threads t CROSS JOIN LATERAL unnest(t.tags) AS tag
             WHERE t.channel_id = $1 AND lower(tag) = ANY($2) GROUP BY tag) spellings
         ORDER BY lower(tag), uses DESC, tag",
    )
    .bind(channel)
    .bind(
        tags.iter()
            .map(|tag| tag.to_lowercase())
            .collect::<Vec<_>>(),
    )
    .fetch_all(&mut *conn)
    .await?;
    Ok(tags
        .into_iter()
        .map(|tag| {
            known
                .iter()
                .find(|spelling| spelling.to_lowercase() == tag.to_lowercase())
                .cloned()
                .unwrap_or(tag)
        })
        .collect())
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

/// A topic on a numbered page of its forum: the thread, and what its card
/// shows.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Topic {
    #[serde(flatten)]
    thread: Thread,
    preview: String,
    last_post_number: i32,
    /// The latest post's author; `null` once their account is deleted.
    last_poster_id: Option<Uuid>,
    /// Up to three of those who replied, the latest first.
    recent_repliers: Vec<Uuid>,
    /// Everyone who replied, counted once each.
    replier_count: i64,
    /// Whether it has posts the caller hasn't read, and the first of them.
    unread: bool,
    first_unread_number: Option<i32>,
    /// The page of `POSTS_PER_PAGE` that post is on.
    first_unread_page: Option<i64>,
}

#[derive(sqlx::FromRow)]
struct TopicRow {
    #[sqlx(flatten)]
    thread: Thread,
    opening: Option<String>,
    last_post_number: i32,
    last_poster_id: Option<Uuid>,
    recent_repliers: Vec<Uuid>,
    replier_count: i64,
    first_unread_number: Option<i32>,
    first_unread_position: i64,
}

/// The listing of a forum: by cursor (`?cursor=`), or one numbered page of
/// `TOPICS_PER_PAGE` topics (`?page=`).
#[derive(Serialize)]
#[serde(untagged)]
enum Listing {
    Cursor(Page<Thread>),
    Numbered(Numbered<Topic, ForumTags>),
}

/// Every tag used in the forum, sorted: the topic list's filter chips.
#[derive(Serialize)]
struct ForumTags {
    tags: Vec<String>,
}

/// `?cursor&limit` or `?page` (with an optional `?tag`). Plain fields:
/// numbers in a flattened query struct don't parse.
#[derive(Deserialize)]
struct ListQuery {
    cursor: Option<String>,
    limit: Option<u32>,
    page: Option<String>,
    tag: Option<String>,
}

impl ListQuery {
    fn split(self) -> (PageQuery, PageNumber, Option<String>) {
        (
            PageQuery {
                cursor: self.cursor,
                limit: self.limit,
            },
            PageNumber { page: self.page },
            self.tag,
        )
    }
}

/// `GET /api/v1/channels/{id}/threads`: pinned threads first, then the most
/// recently active.
async fn list(
    State(state): State<AppState>,
    session: Authenticated,
    Path(id): Path<Uuid>,
    Query(query): Query<ListQuery>,
) -> ApiResult<Json<Listing>> {
    let (page, number, tag) = query.split();
    if let Some(number) = number.number()? {
        return numbered_topics(
            &state,
            session.user_id,
            id,
            number,
            tag.as_deref().filter(|t| !t.is_empty()),
        )
        .await
        .map(|page| Json(Listing::Numbered(page)));
    }
    if tag.is_some() {
        return Err(ApiError::validation([(
            "tag",
            "Filtering by tag needs a page",
        )]));
    }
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
    Ok(Json(Listing::Cursor(Page::from_rows(
        rows, &page, cursor_of,
    ))))
}

/// Page `number` of forum `channel`'s topics, as cards; with `tag`, only the
/// topics carrying it. The forum's threads are found by channel
/// (forum_threads_channel_idx) and the tag checked on each: a forum holds few
/// enough threads that a tag index would not pay for its writes.
async fn numbered_topics(
    state: &AppState,
    user: Uuid,
    channel: Uuid,
    number: i64,
    tag: Option<&str>,
) -> ApiResult<Numbered<Topic, ForumTags>> {
    let mut tx = state.db.begin().await?;
    let access = Access::channel(&mut tx, channel, user, Need::View).await?;
    ensure_forum(&access)?;
    let total: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM forum_threads
         WHERE channel_id = $1 AND ($2::text IS NULL OR EXISTS (
             SELECT 1 FROM unnest(tags) AS x WHERE lower(x) = lower($2)))",
    )
    .bind(channel)
    .bind(tag)
    .fetch_one(&mut *tx)
    .await?;
    let tags: Vec<String> = sqlx::query_scalar(
        // One chip per tag whatever its case, spelled as most topics spell it.
        "SELECT coalesce(array_agg(tag ORDER BY lower(tag)), '{}') FROM (
             SELECT DISTINCT ON (lower(tag)) tag FROM (
                 SELECT tag, count(*) AS uses
                 FROM forum_threads t CROSS JOIN LATERAL unnest(t.tags) AS tag
                 WHERE t.channel_id = $1 GROUP BY tag) spellings
             ORDER BY lower(tag), uses DESC, tag) chips",
    )
    .bind(channel)
    .fetch_one(&mut *tx)
    .await?;
    // The page's topics are picked first, so the per-topic subqueries run
    // for those 25 only (not for every topic OFFSET skips); each reads its
    // topic's posts through messages_thread_idx.
    let rows: Vec<TopicRow> = sqlx::query_as(concat!(
        "SELECT ",
        thread_columns!(),
        ", (SELECT o.body FROM messages o WHERE o.id = t.id) AS opening,
           t.last_post_number,
           (SELECT p.author_id FROM messages p WHERE p.thread_id = t.id
             ORDER BY p.post_number DESC LIMIT 1) AS last_poster_id,
           ARRAY(SELECT r.author_id FROM (
                     SELECT p.author_id, max(p.post_number) AS latest FROM messages p
                     WHERE p.thread_id = t.id AND p.id <> t.id AND p.author_id IS NOT NULL
                     GROUP BY p.author_id ORDER BY latest DESC LIMIT 3) r
                 ORDER BY r.latest DESC) AS recent_repliers,
           (SELECT count(DISTINCT p.author_id) FROM messages p
             WHERE p.thread_id = t.id AND p.id <> t.id) AS replier_count,
           fu.number AS first_unread_number,
           -- Its position (not its number: removed posts leave gaps) gives its page.
           (SELECT count(*) FROM messages q
             WHERE q.thread_id = t.id AND q.post_number <= fu.number) AS first_unread_position
         FROM (SELECT * FROM forum_threads
               WHERE channel_id = $1 AND ($6::text IS NULL OR EXISTS (
                   SELECT 1 FROM unnest(tags) AS x WHERE lower(x) = lower($6)))
               ORDER BY pinned_at IS NOT NULL DESC, last_activity_at DESC, id DESC
               LIMIT $2 OFFSET $3) t
         LEFT JOIN forum_thread_reads r ON r.thread_id = t.id AND r.user_id = $4
         LEFT JOIN (SELECT joined_at FROM community_members
                    WHERE community_id = $5 AND user_id = $4) j ON true
         LEFT JOIN LATERAL (SELECT min(p.post_number) AS number ",
        unread_posts!("$4"),
        ") fu ON true
         ORDER BY t.pinned_at IS NOT NULL DESC, t.last_activity_at DESC, t.id DESC"
    ))
    .bind(channel)
    .bind(TOPICS_PER_PAGE)
    .bind((number - 1) * TOPICS_PER_PAGE)
    .bind(user)
    .bind(access.community())
    .bind(tag)
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;
    let items = rows
        .into_iter()
        .map(|row| Topic {
            preview: preview(row.opening.as_deref().unwrap_or_default()),
            thread: row.thread,
            last_post_number: row.last_post_number,
            last_poster_id: row.last_poster_id,
            recent_repliers: row.recent_repliers,
            replier_count: row.replier_count,
            unread: row.first_unread_number.is_some(),
            first_unread_page: row
                .first_unread_number
                .map(|_| (row.first_unread_position.max(1) + POSTS_PER_PAGE - 1) / POSTS_PER_PAGE),
            first_unread_number: row.first_unread_number,
        })
        .collect();
    Ok(Numbered::new(
        items,
        ForumTags { tags },
        number,
        total,
        TOPICS_PER_PAGE,
    ))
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
    let tags = canonical_tags(&mut tx, id, tags).await?;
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
    let tags = match tags {
        Some(tags) => {
            let channel: Uuid =
                sqlx::query_scalar("SELECT channel_id FROM forum_threads WHERE id = $1")
                    .bind(id)
                    .fetch_one(&mut *tx)
                    .await?;
            Some(canonical_tags(&mut tx, channel, tags).await?)
        }
        None => None,
    };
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

/// What a post's header strip shows about its author.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct AuthorStats {
    /// Their posts in this community's forums.
    post_count: i64,
    /// When they joined the community; `null` if they left.
    #[serde(with = "time::serde::rfc3339::option")]
    joined_at: Option<OffsetDateTime>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Authors {
    authors: std::collections::HashMap<Uuid, AuthorStats>,
    /// The number of the last post before this page (`null` on the first),
    /// so a gap at the page's start can be shown.
    previous_number: Option<i32>,
}

#[derive(Serialize)]
#[serde(untagged)]
enum PostListing {
    Cursor(Page<Message>),
    Numbered(Numbered<Message, Authors>),
}

/// `GET /api/v1/threads/{id}/posts`: oldest first, the opening post first;
/// by cursor, or one numbered page of `POSTS_PER_PAGE` posts with their
/// authors' stats (`?page=`).
async fn posts(
    State(state): State<AppState>,
    session: Authenticated,
    Path(id): Path<Uuid>,
    Query(query): Query<ListQuery>,
) -> ApiResult<Json<PostListing>> {
    let (page, number, _tag) = query.split();
    if let Some(number) = number.number()? {
        return numbered_posts(&state, session.user_id, id, number)
            .await
            .map(|page| Json(PostListing::Numbered(page)));
    }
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
    Ok(Json(PostListing::Cursor(Page::from_rows(
        rows,
        &page,
        |message| message.id.to_string(),
    ))))
}

/// The forum channels of `community` that `user` can see.
async fn visible_forums(
    conn: &mut PgConnection,
    community: Uuid,
    user: Uuid,
) -> ApiResult<Vec<Uuid>> {
    let me = permissions::check_shared(conn, community, user, Need::View).await?;
    let forums: Vec<(Uuid, Option<Uuid>, Option<Uuid>)> = sqlx::query_as(
        "SELECT id, group_id, category_id FROM channels WHERE community_id = $1 AND type = 'forum'",
    )
    .bind(community)
    .fetch_all(&mut *conn)
    .await?;
    Ok(forums
        .into_iter()
        .filter(|(channel, group, category)| {
            me.is_owner
                || me
                    .in_channel(*group, *category, *channel)
                    .contains(&Permission::ChannelsView)
        })
        .map(|(channel, _, _)| channel)
        .collect())
}

/// Page `number` of `thread`'s posts, by post number, with their authors.
async fn numbered_posts(
    state: &AppState,
    user: Uuid,
    thread: Uuid,
    number: i64,
) -> ApiResult<Numbered<Message, Authors>> {
    let mut tx = state.db.begin().await?;
    let access = Access::thread(&mut tx, thread, user, Need::View).await?;
    let total: i64 = sqlx::query_scalar("SELECT count(*) FROM messages WHERE thread_id = $1")
        .bind(thread)
        .fetch_one(&mut *tx)
        .await?;
    let rows: Vec<Message> = sqlx::query_as(concat!(
        "SELECT ",
        message_columns!("$4"),
        " FROM messages m WHERE m.thread_id = $1
          ORDER BY m.post_number LIMIT $2 OFFSET $3"
    ))
    .bind(thread)
    .bind(POSTS_PER_PAGE)
    .bind((number - 1) * POSTS_PER_PAGE)
    .bind(user)
    .fetch_all(&mut *tx)
    .await?;
    let mut ids: Vec<Uuid> = rows.iter().filter_map(|post| post.author_id).collect();
    ids.sort_unstable();
    ids.dedup();
    // Forum posts by author, in the forums the reader can see, go through
    // messages_forum_author_idx.
    let visible = match access.community() {
        Some(community) => visible_forums(&mut tx, community, user).await?,
        None => Vec::new(),
    };
    let stats: Vec<(Uuid, i64, Option<OffsetDateTime>)> = sqlx::query_as(
        "SELECT a.id,
                (SELECT count(*) FROM messages p
                  WHERE p.author_id = a.id AND p.thread_id IS NOT NULL
                    AND p.channel_id = ANY($3)),
                cm.joined_at
         FROM unnest($1::uuid[]) AS a(id)
         LEFT JOIN community_members cm ON cm.community_id = $2 AND cm.user_id = a.id",
    )
    .bind(&ids)
    .bind(access.community())
    .bind(&visible)
    .fetch_all(&mut *tx)
    .await?;
    let previous_number: Option<i32> =
        match rows.first().and_then(|post| post.post_number) {
            Some(first) => sqlx::query_scalar(
                "SELECT max(post_number) FROM messages WHERE thread_id = $1 AND post_number < $2",
            )
            .bind(thread)
            .bind(first)
            .fetch_one(&mut *tx)
            .await?,
            None => None,
        };
    tx.commit().await?;
    let authors = stats
        .into_iter()
        .map(|(id, post_count, joined_at)| {
            (
                id,
                AuthorStats {
                    post_count,
                    joined_at,
                },
            )
        })
        .collect();
    Ok(Numbered::new(
        rows,
        Authors {
            authors,
            previous_number,
        },
        number,
        total,
        POSTS_PER_PAGE,
    ))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ReadUpTo {
    number: i64,
}

/// `POST /api/v1/threads/{id}/read` `{ number }`: the caller has read the
/// topic up to post `number`. Moves forward only, and never past the last
/// post.
async fn read_topic(
    State(state): State<AppState>,
    session: Authenticated,
    Path(id): Path<Uuid>,
    Json(input): Json<ReadUpTo>,
) -> ApiResult<StatusCode> {
    if input.number < 1 {
        return Err(ApiError::validation([("number", "A post number from 1")]));
    }
    let number = i32::try_from(input.number).unwrap_or(i32::MAX);
    let mut tx = state.db.begin().await?;
    Access::thread(&mut tx, id, session.user_id, Need::View).await?;
    sqlx::query(
        "INSERT INTO forum_thread_reads (user_id, thread_id, last_read_number)
         SELECT $1, t.id, least($3, t.last_post_number) FROM forum_threads t
         WHERE t.id = $2 AND t.last_post_number > 0
         ON CONFLICT (user_id, thread_id) DO UPDATE
             SET last_read_number = greatest(forum_thread_reads.last_read_number,
                                             excluded.last_read_number)",
    )
    .bind(session.user_id)
    .bind(id)
    .bind(number)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct AreaRead {
    /// A game group's id; `null` for the community-wide forums.
    #[serde(default)]
    group_id: Option<Uuid>,
}

/// `POST /api/v1/communities/{id}/forums/read` `{ groupId }`: marks every
/// topic the caller can see in the community's (or a group's) forums read.
async fn read_area(
    State(state): State<AppState>,
    session: Authenticated,
    Path(id): Path<Uuid>,
    Json(input): Json<AreaRead>,
) -> ApiResult<StatusCode> {
    let mut tx = state.db.begin().await?;
    let me = permissions::check_shared(&mut tx, id, session.user_id, Need::View).await?;
    let forums: Vec<(Uuid, Option<Uuid>, Option<Uuid>)> = sqlx::query_as(
        "SELECT id, group_id, category_id FROM channels
         WHERE community_id = $1 AND type = 'forum' AND group_id IS NOT DISTINCT FROM $2",
    )
    .bind(id)
    .bind(input.group_id)
    .fetch_all(&mut *tx)
    .await?;
    let visible: Vec<Uuid> = forums
        .into_iter()
        .filter(|(channel, group, category)| {
            me.is_owner
                || me
                    .in_channel(*group, *category, *channel)
                    .contains(&Permission::ChannelsView)
        })
        .map(|(channel, _, _)| channel)
        .collect();
    sqlx::query(
        "INSERT INTO forum_thread_reads (user_id, thread_id, last_read_number)
         SELECT $1, t.id, t.last_post_number FROM forum_threads t
         WHERE t.channel_id = ANY($2) AND t.last_post_number > 0
         ON CONFLICT (user_id, thread_id) DO UPDATE
             SET last_read_number = greatest(forum_thread_reads.last_read_number,
                                             excluded.last_read_number)",
    )
    .bind(session.user_id)
    .bind(&visible)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Where a forum post is: its topic, number and page.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Location {
    thread_id: Uuid,
    channel_id: Uuid,
    post_number: i32,
    page: i64,
}

/// `GET /api/v1/forum-posts/{id}`: where forum post `id` is, for links and
/// notifications. `404` for a chat message or a forum the caller can't see.
async fn locate(
    State(state): State<AppState>,
    session: Authenticated,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Location>> {
    let mut tx = state.db.begin().await?;
    let (thread_id, channel_id, post_number): (Uuid, Uuid, i32) = sqlx::query_as(
        "SELECT thread_id, channel_id, post_number FROM messages
         WHERE id = $1 AND thread_id IS NOT NULL",
    )
    .bind(id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(ApiError::not_found)?;
    Access::thread(&mut tx, thread_id, session.user_id, Need::View).await?;
    let before: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM messages WHERE thread_id = $1 AND post_number <= $2",
    )
    .bind(thread_id)
    .bind(post_number)
    .fetch_one(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(Json(Location {
        thread_id,
        channel_id,
        post_number,
        page: (before + POSTS_PER_PAGE - 1) / POSTS_PER_PAGE,
    }))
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
    fn previews_take_the_first_line_of_text() {
        assert_eq!(preview("## Hello\n\nworld"), "Hello");
        assert_eq!(preview("\n\n> **Quoted** _text_"), "Quoted text");
        // Forum tags: a quote is someone else's words (the author's own come
        // first), a details block shows its summary, a spoiler stays hidden.
        assert_eq!(
            preview("[quote=\"Ana, post:3\"]\nold words\n[/quote]\nMy reply"),
            "My reply"
        );
        assert_eq!(
            preview("[quote=\"Ana\"]only a quote[/quote]"),
            "only a quote"
        );
        assert_eq!(preview("[details=\"Specs\"]\nCPU\n[/details]"), "Specs");
        assert_eq!(
            preview("Ending: [spoiler]he dies[/spoiler] wow"),
            "Ending: (spoiler) wow"
        );
        // An unclosed spoiler hides nothing: its tag is shown as typed.
        assert_eq!(
            preview("Result: [spoiler]42 and more text"),
            "Result: [spoiler]42 and more text"
        );
        // Markers inside a word are the word's own.
        assert_eq!(
            preview("Fix my_variable in *config* and `snake_case`"),
            "Fix my_variable in config and snake_case"
        );
        assert_eq!(preview(""), "");
        let long = preview(&"word ".repeat(40));
        assert_eq!(long.chars().count(), MAX_PREVIEW);
        assert!(long.ends_with('…'));
        assert_eq!(
            preview(&"x".repeat(MAX_PREVIEW)).chars().count(),
            MAX_PREVIEW
        );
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
