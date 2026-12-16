//! Channel messages (Backend 06): sending, listing, editing, deleting,
//! pinning and reacting in `text` and `announcement` channels, direct
//! channels, and forum threads (`forum`), with realtime events.
//!
//! Who may do what is decided by `permissions` in the channel:
//! `channels.view` to read, `messages.send` to post in text and forum
//! channels and edit your own messages, `messages.react` to add reactions,
//! `messages.manage` to post in announcement channels, pin, and delete
//! anyone's messages. Events go only to connected members who can view the
//! channel at the time of sending.

mod access;
mod attachments;
pub(crate) mod automated;
mod direct;
mod emoji;
mod forum;
mod typing;
mod unread;
mod webhooks;

pub(crate) use access::direct_peer;
pub(crate) use unread::unread_counts;

use std::{collections::HashMap, time::Duration};

use axum::{
    Router,
    extract::State,
    http::{HeaderMap, StatusCode},
    routing::{get, patch, post, put},
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::{PgConnection, Postgres, Transaction};
use time::OffsetDateTime;
use uuid::Uuid;

use crate::{
    AppState,
    api::{ApiError, ApiResult, Json, Page, PageQuery, Path, Query},
    auth::Authenticated,
    communities, metadata, notifications,
    permissions::{Need, Permission},
    rate_limit::Limiter,
};
use access::Access;

/// Longest message, in characters.
const MAX_BODY: usize = 4000;
/// Pinned messages per channel.
const MAX_PINS: i64 = 50;
/// Messages one account may send per `SEND_WINDOW`.
const SEND_LIMIT: u32 = 20;
const SEND_WINDOW: Duration = Duration::from_secs(10);
/// Different emoji on one message.
const MAX_REACTIONS: i64 = 20;
/// Longest search query, in characters.
const MAX_QUERY: usize = 200;
/// Reactions one account may add or remove per `REACT_WINDOW`.
const REACT_LIMIT: u32 = 30;
const REACT_WINDOW: Duration = Duration::from_secs(10);

pub(crate) fn router() -> Router<AppState> {
    Router::new()
        .route("/api/v1/channels/{id}/messages", get(list).post(send))
        .route("/api/v1/channels/{id}/messages/search", get(search))
        .route("/api/v1/channels/{id}/read", post(unread::mark_read))
        .route("/api/v1/channels/{id}/typing", post(typing::typing))
        .route("/api/v1/messages/{id}", patch(edit).delete(remove))
        .route("/api/v1/messages/{id}/pin", put(pin))
        .route(
            "/api/v1/messages/{id}/reactions/{emoji}",
            put(react).delete(unreact),
        )
        .merge(direct::router())
        .merge(forum::router())
        .merge(attachments::router())
        .merge(webhooks::router())
}

/// A message as clients see it (`Message` in `app/src/types/models.ts`),
/// with `byMe` in its reactions for one viewer.
#[derive(Clone, Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
struct Message {
    id: Uuid,
    channel_id: Uuid,
    /// `null` once the author's account is deleted, and for webhook posts.
    author_id: Option<Uuid>,
    /// The webhook that posted this message, and the name it posted under;
    /// `null` for messages people wrote.
    #[sqlx(json(nullable))]
    webhook: Option<WebhookAuthor>,
    /// The automation that posted this message, and its name then; `null`
    /// otherwise. Same shape as `webhook`.
    #[sqlx(json(nullable))]
    automation: Option<WebhookAuthor>,
    body: String,
    markup: String,
    #[serde(with = "time::serde::rfc3339")]
    created_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339::option")]
    edited_at: Option<OffsetDateTime>,
    reply_to_id: Option<Uuid>,
    /// The forum thread of a forum post; `null` for chat messages.
    thread_id: Option<Uuid>,
    /// A forum post's number in its topic (#1 opens it). Fixed for good:
    /// deleting a post leaves a gap. Omitted for chat messages.
    #[serde(skip_serializing_if = "Option::is_none")]
    post_number: Option<i32>,
    thread_reply_count: i64,
    pinned: bool,
    /// In the order each emoji was first added.
    #[sqlx(json)]
    reactions: Vec<Reaction>,
    /// In the order the sender listed them.
    #[sqlx(json)]
    attachments: Vec<attachments::Attachment>,
    /// Not yet supported; always empty (link embeds come later).
    #[sqlx(skip)]
    embeds: Vec<()>,
}

#[derive(Clone, Serialize, Deserialize)]
struct WebhookAuthor {
    /// `null` once the webhook is deleted.
    id: Option<Uuid>,
    name: String,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Reaction {
    emoji: String,
    count: i64,
    by_me: bool,
}

/// The columns of `Message` for messages `m`; `$viewer` is the placeholder
/// of the viewer whose reactions are `byMe`.
macro_rules! message_columns {
    ($viewer:literal) => {
        concat!(
            "m.id, m.channel_id, m.author_id,
             CASE WHEN m.webhook_name IS NOT NULL
                  THEN jsonb_build_object('id', m.webhook_id, 'name', m.webhook_name)
             END AS webhook,
             CASE WHEN m.automation_name IS NOT NULL
                  THEN jsonb_build_object('id', m.automation_id, 'name', m.automation_name)
             END AS automation,
             m.body, m.markup, m.created_at, m.edited_at,
             m.reply_to_id, m.thread_id, m.post_number,
             (SELECT count(*) FROM messages r WHERE r.reply_to_id = m.id) AS thread_reply_count,
             m.pinned_at IS NOT NULL AS pinned,
             (SELECT coalesce(jsonb_agg(jsonb_build_object(
                         'emoji', x.emoji, 'count', x.n, 'byMe', x.mine)
                         ORDER BY x.first, x.emoji), '[]'::jsonb)
              FROM (SELECT emoji, count(*) AS n, min(created_at) AS first,
                           coalesce(bool_or(user_id = ",
            $viewer,
            "::uuid), false) AS mine
                    FROM message_reactions WHERE message_id = m.id GROUP BY emoji) x
             ) AS reactions,
             (SELECT coalesce(jsonb_agg(jsonb_build_object(
                         'id', f.id, 'name', f.name, 'sizeBytes', f.size_bytes, 'kind', f.kind,
                         'url', '/api/v1/files/' || f.id) ORDER BY f.position), '[]'::jsonb)
              FROM files f WHERE f.message_id = m.id) AS attachments"
        )
    };
}

use message_columns;

/// A message as `viewer` sees it.
async fn load(conn: &mut PgConnection, id: Uuid, viewer: Uuid) -> Result<Message, sqlx::Error> {
    sqlx::query_as(concat!(
        "SELECT ",
        message_columns!("$2"),
        " FROM messages m WHERE m.id = $1"
    ))
    .bind(id)
    .bind(viewer)
    .fetch_one(conn)
    .await
}

/// What posting in a channel of `kind` needs; `409` for channels without chat.
fn posting_permission(kind: &str) -> ApiResult<Permission> {
    match kind {
        "text" => Ok(Permission::MessagesSend),
        "announcement" => Ok(Permission::MessagesManage),
        "forum" | "media" => Ok(Permission::MessagesSend),
        _ => Err(ApiError::conflict("This channel type has no messages")),
    }
}

fn allow_send(user: Uuid) -> bool {
    static LIMITER: Limiter<Uuid> = Limiter::new(SEND_LIMIT, SEND_WINDOW);
    LIMITER.hit(user)
}

fn body_problem(body: &str) -> Option<&'static str> {
    if body.trim().is_empty() {
        Some("Must not be empty")
    } else if !metadata::multi_line_ok(body, MAX_BODY) {
        Some("At most 4000 characters, without control characters")
    } else {
        None
    }
}

fn allow_react(user: Uuid) -> bool {
    static LIMITER: Limiter<Uuid> = Limiter::new(REACT_LIMIT, REACT_WINDOW);
    LIMITER.hit(user)
}

/// Sends `event` to the connected users who can view the channel now.
async fn broadcast(state: &AppState, access: &Access, event: serde_json::Value) {
    let viewers = access.audience(state).await;
    state.realtime.send(&viewers, &event);
}

/// Sends `{type: kind, message}` to the connected users who can view the
/// message's channel now, each with `byMe` set for them in its reactions.
async fn broadcast_message(state: &AppState, access: &Access, kind: &str, message: &Message) {
    let viewers = access.audience(state).await;
    if viewers.is_empty() {
        return;
    }
    let mut base = message.clone();
    for reaction in &mut base.reactions {
        reaction.by_me = false;
    }
    let mut mine: HashMap<Uuid, Vec<String>> = HashMap::new();
    if !base.reactions.is_empty() {
        let rows: Result<Vec<(Uuid, String)>, _> = sqlx::query_as(
            "SELECT user_id, emoji FROM message_reactions
             WHERE message_id = $1 AND user_id = ANY($2)",
        )
        .bind(message.id)
        .bind(&viewers)
        .fetch_all(&state.db)
        .await;
        match rows {
            Ok(rows) => {
                for (user, emoji) in rows {
                    mine.entry(user).or_default().push(emoji);
                }
            }
            Err(error) => {
                tracing::warn!(%error, "message event delivery failed");
                return;
            }
        }
    }
    let others: Vec<Uuid> = viewers
        .iter()
        .filter(|viewer| !mine.contains_key(viewer))
        .copied()
        .collect();
    state
        .realtime
        .send(&others, &json!({ "type": kind, "message": &base }));
    for (viewer, emojis) in mine {
        let mut own = base.clone();
        for reaction in &mut own.reactions {
            reaction.by_me = emojis.contains(&reaction.emoji);
        }
        state
            .realtime
            .send(&[viewer], &json!({ "type": kind, "message": &own }));
    }
}

// ---- Reading ----

/// `GET /api/v1/channels/{id}/messages`: newest first. `cursor` is the
/// `nextCursor` of the previous page.
async fn list(
    State(state): State<AppState>,
    session: Authenticated,
    Path(id): Path<Uuid>,
    Query(page): Query<PageQuery>,
) -> ApiResult<Json<Page<Message>>> {
    read_page(&state, session.user_id, id, &page, None).await
}

#[derive(Deserialize)]
struct SearchQuery {
    #[serde(default)]
    q: String,
}

/// `GET /api/v1/channels/{id}/messages/search?q=`: messages containing the
/// words of `q` (web-search syntax: `"phrases"`, `or`, `-word`), newest
/// first, paginated like `list`.
async fn search(
    State(state): State<AppState>,
    session: Authenticated,
    Path(id): Path<Uuid>,
    Query(page): Query<PageQuery>,
    Query(query): Query<SearchQuery>,
) -> ApiResult<Json<Page<Message>>> {
    let q = query.q.trim();
    if q.is_empty() || !metadata::single_line_ok(q, MAX_QUERY) {
        return Err(ApiError::validation([(
            "q",
            "1 to 200 characters on one line, without control characters",
        )]));
    }
    read_page(&state, session.user_id, id, &page, Some(q)).await
}

/// One page of a channel's messages, newest first, optionally only those
/// matching `search`.
async fn read_page(
    state: &AppState,
    viewer: Uuid,
    channel_id: Uuid,
    page: &PageQuery,
    search: Option<&str>,
) -> ApiResult<Json<Page<Message>>> {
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
    Access::channel(&mut tx, channel_id, viewer, Need::View).await?;
    // Separate statements, so the search one can always use its index.
    let sql = if search.is_some() {
        concat!(
            "SELECT ",
            message_columns!("$4"),
            " FROM messages m WHERE m.channel_id = $1 AND ($2::uuid IS NULL OR m.id < $2)
                AND m.search @@ websearch_to_tsquery('simple', $5)
              ORDER BY m.id DESC LIMIT $3"
        )
    } else {
        concat!(
            "SELECT ",
            message_columns!("$4"),
            " FROM messages m WHERE m.channel_id = $1 AND ($2::uuid IS NULL OR m.id < $2)
              ORDER BY m.id DESC LIMIT $3"
        )
    };
    let mut query = sqlx::query_as(sql)
        .bind(channel_id)
        .bind(before)
        .bind(page.fetch_limit())
        .bind(viewer);
    if let Some(search) = search {
        query = query.bind(search);
    }
    let rows: Vec<Message> = query.fetch_all(&mut *tx).await?;
    tx.commit().await?;
    Ok(Json(Page::from_rows(rows, page, |message| {
        message.id.to_string()
    })))
}

// ---- Writing ----

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct NewMessage {
    #[serde(default)]
    body: String,
    markup: Option<String>,
    reply_to_id: Option<Uuid>,
    /// Unsent uploads to this channel (`attachments`).
    #[serde(default)]
    attachment_ids: Vec<Uuid>,
}

fn idempotency_key(headers: &HeaderMap) -> ApiResult<Option<Uuid>> {
    headers
        .get("idempotency-key")
        .map(|value| {
            value
                .to_str()
                .ok()
                .and_then(|value| value.trim().parse::<Uuid>().ok())
                .ok_or_else(|| ApiError::validation([("Idempotency-Key", "Must be a UUID")]))
        })
        .transpose()
}

/// The caller's earlier message sent with `key`, if any.
/// Posts in `thread` (`None` for chat) only match posts in the same thread.
async fn retried(
    tx: &mut Transaction<'_, Postgres>,
    author: Uuid,
    key: Uuid,
    channel: Uuid,
    thread: Option<Uuid>,
) -> ApiResult<Option<Message>> {
    let earlier: Option<(Uuid, Uuid, Option<Uuid>)> = sqlx::query_as(
        "SELECT id, channel_id, thread_id FROM messages
         WHERE author_id = $1 AND idempotency_key = $2",
    )
    .bind(author)
    .bind(key)
    .fetch_optional(&mut **tx)
    .await?;
    match earlier {
        None => Ok(None),
        Some((id, earlier_channel, earlier_thread))
            if earlier_channel == channel && earlier_thread == thread =>
        {
            Ok(Some(load(tx, id, author).await?))
        }
        Some(_) => Err(ApiError::conflict(
            "This Idempotency-Key was already used for another channel",
        )),
    }
}

/// A checked new post.
struct Draft<'a> {
    body: &'a str,
    markup: &'a str,
    reply_to: Option<Uuid>,
    attachments: &'a [Uuid],
}

/// Checks a new post's body, markup and attachments. With attachments the
/// body may be empty.
fn draft<'a>(
    body: &'a str,
    markup: Option<&'a str>,
    reply_to: Option<Uuid>,
    attachments: &'a [Uuid],
) -> Result<Draft<'a>, Vec<(&'static str, &'static str)>> {
    let markup = markup.unwrap_or("markdown");
    let mut problems = Vec::new();
    let bare = attachments.is_empty() || !body.trim().is_empty();
    if let Some(problem) = body_problem(body).filter(|_| bare) {
        problems.push(("body", problem));
    }
    if !matches!(markup, "markdown" | "bbcode") {
        problems.push(("markup", "Must be markdown or bbcode"));
    }
    let mut distinct = attachments.to_vec();
    distinct.sort_unstable();
    distinct.dedup();
    if attachments.len() > attachments::MAX_ATTACHMENTS || distinct.len() != attachments.len() {
        problems.push(("attachmentIds", "At most 10 distinct uploads"));
    }
    if problems.is_empty() {
        Ok(Draft {
            body,
            markup,
            reply_to,
            attachments,
        })
    } else {
        Err(problems)
    }
}

/// `POST /api/v1/channels/{id}/messages`. With an `Idempotency-Key`, a
/// retry returns the original message (`200`) instead of a duplicate.
/// Forum channels take posts in threads instead (`forum`).
async fn send(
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
    let mut tx = state.db.begin().await?;
    // Viewing first, so a hidden channel is 404 whatever its type.
    let access = Access::channel(&mut tx, id, session.user_id, Need::Active).await?;
    if !access.may_post()? {
        return Err(ApiError::forbidden());
    }
    if access.is_forum() {
        return Err(ApiError::conflict("Forum channels take posts in threads"));
    }
    if access.is_media() {
        attachments::ensure_media(&mut tx, draft.attachments).await?;
    }
    access.ensure_open(&mut tx).await?;
    publish(&state, tx, &access, session.user_id, None, &draft, key).await
}

/// Posts `draft` as `author` in the channel of `access` (in `thread`, for
/// forum posts), after the caller checked that they may: idempotency, rate
/// limit, reply target, mentions, unread position and events. `201`, or
/// `200` with the original for a retry.
async fn publish(
    state: &AppState,
    mut tx: Transaction<'_, Postgres>,
    access: &Access,
    author: Uuid,
    thread: Option<Uuid>,
    draft: &Draft<'_>,
    key: Option<Uuid>,
) -> ApiResult<(StatusCode, Json<Message>)> {
    let channel = access.channel;
    if let Some(key) = key
        && let Some(original) = retried(&mut tx, author, key, channel, thread).await?
    {
        return Ok((StatusCode::OK, Json(original)));
    }
    if !allow_send(author) {
        return Err(ApiError::rate_limited());
    }
    check_reply(&mut tx, draft.reply_to, channel, thread).await?;
    let message_id = Uuid::now_v7();
    if !insert(&mut tx, message_id, channel, thread, author, draft, key).await? {
        drop(tx);
        let mut fresh = state.db.begin().await?;
        return match retried(&mut fresh, author, key.unwrap_or_default(), channel, thread).await? {
            Some(original) => Ok((StatusCode::OK, Json(original))),
            None => Err(ApiError::conflict(
                "A retry with this Idempotency-Key is in progress",
            )),
        };
    }
    let (message, mentions) = created(&mut tx, access, author, message_id, draft.body).await?;
    emit_created(
        &mut tx,
        state.instance_id,
        access,
        author,
        message_id,
        thread,
        draft.body,
    )
    .await?;
    tx.commit().await?;
    broadcast_message(state, access, "message.created", &message).await;
    notifications::deliver(state, &mentions);
    Ok((StatusCode::CREATED, Json(message)))
}

/// Records `message.created` in the outbox for a post a person or bot made
/// in a community channel (a chat message, a forum thread's opening post or
/// a reply), for automations. Outgoing webhooks cannot subscribe to message
/// bodies, so nothing is written unless an automation matches.
async fn emit_created(
    tx: &mut Transaction<'_, Postgres>,
    instance_id: Uuid,
    access: &Access,
    author: Uuid,
    message_id: Uuid,
    thread: Option<Uuid>,
    body: &str,
) -> ApiResult<()> {
    let Some(community) = access.community() else {
        return Ok(());
    };
    let username: Option<String> = sqlx::query_scalar("SELECT username FROM users WHERE id = $1")
        .bind(author)
        .fetch_optional(&mut **tx)
        .await?;
    crate::webhooks::outbox::emit(
        tx,
        instance_id,
        community,
        "message.created",
        crate::webhooks::outbox::Resource {
            kind: "message",
            id: message_id,
        },
        json!({
            "messageId": message_id,
            "channelId": access.channel,
            "threadId": thread,
            "authorId": author,
            "username": username,
            "body": body,
        }),
        None,
    )
    .await?;
    Ok(())
}

/// `400` unless `reply_to` is a message of the same channel and thread.
async fn check_reply(
    conn: &mut PgConnection,
    reply_to: Option<Uuid>,
    channel: Uuid,
    thread: Option<Uuid>,
) -> ApiResult<()> {
    let Some(reply_to) = reply_to else {
        return Ok(());
    };
    let found: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM messages
                        WHERE id = $1 AND channel_id = $2 AND thread_id IS NOT DISTINCT FROM $3)",
    )
    .bind(reply_to)
    .bind(channel)
    .bind(thread)
    .fetch_one(conn)
    .await?;
    if found {
        Ok(())
    } else if thread.is_some() {
        Err(ApiError::validation([(
            "replyToId",
            "Must be a post in this thread",
        )]))
    } else {
        Err(ApiError::validation([(
            "replyToId",
            "Must be a message in this channel",
        )]))
    }
}

/// Inserts a message. `false` when an earlier message holds `key`: a
/// concurrent retry won the race, and the transaction is aborted, so the
/// caller answers from a fresh one.
async fn insert(
    tx: &mut Transaction<'_, Postgres>,
    id: Uuid,
    channel: Uuid,
    thread: Option<Uuid>,
    author: Uuid,
    draft: &Draft<'_>,
    key: Option<Uuid>,
) -> ApiResult<bool> {
    // A forum post takes its topic's next number. The update holds the
    // topic's row until commit, so concurrent replies queue for it; a post
    // that is rolled back gives its number back with the transaction.
    let number: Option<i32> = match thread {
        Some(thread) => Some(
            sqlx::query_scalar(
                "UPDATE forum_threads SET last_post_number = last_post_number + 1
                 WHERE id = $1 RETURNING last_post_number",
            )
            .bind(thread)
            .fetch_one(&mut **tx)
            .await?,
        ),
        None => None,
    };
    let inserted = sqlx::query(
        "INSERT INTO messages
             (id, channel_id, thread_id, author_id, body, markup, reply_to_id, idempotency_key,
              post_number)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)",
    )
    .bind(id)
    .bind(channel)
    .bind(thread)
    .bind(author)
    .bind(draft.body)
    .bind(draft.markup)
    .bind(draft.reply_to)
    .bind(key)
    .bind(number)
    .execute(&mut **tx)
    .await;
    match inserted {
        Err(sqlx::Error::Database(db)) if db.is_unique_violation() && key.is_some() => Ok(false),
        Err(error) => Err(error.into()),
        Ok(_) => {
            attachments::attach(tx, id, channel, author, draft.attachments).await?;
            Ok(true)
        }
    }
}

/// What follows a new message in its transaction: the author has read up
/// to it, and mentions in community channels notify (a direct message is
/// already addressed to its reader). Returns the message and the
/// notifications to deliver after commit.
async fn created(
    tx: &mut Transaction<'_, Postgres>,
    access: &Access,
    author: Uuid,
    id: Uuid,
    body: &str,
) -> ApiResult<(Message, Vec<(Uuid, notifications::Notification)>)> {
    let channel = access.channel;
    unread::advance(tx, author, channel, id).await?;
    let mentions = match access.community() {
        Some(community) => {
            communities::levels::award_activity(tx, community, author).await?;
            notifications::notify_mentions(tx, community, channel, id, author, body).await?
        }
        None => Vec::new(),
    };
    Ok((load(tx, id, author).await?, mentions))
}

/// Locks the message once the community is locked, and returns its author.
/// `404` if it was deleted or moved meanwhile.
async fn lock_message(conn: &mut PgConnection, id: Uuid, channel: Uuid) -> ApiResult<Option<Uuid>> {
    sqlx::query_scalar(
        "SELECT author_id FROM messages WHERE id = $1 AND channel_id = $2 FOR UPDATE",
    )
    .bind(id)
    .bind(channel)
    .fetch_optional(conn)
    .await?
    .ok_or_else(ApiError::not_found)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct EditMessage {
    body: String,
}

/// `PATCH /api/v1/messages/{id}`: the author edits the body.
async fn edit(
    State(state): State<AppState>,
    session: Authenticated,
    Path(id): Path<Uuid>,
    Json(input): Json<EditMessage>,
) -> ApiResult<Json<Message>> {
    if let Some(problem) = body_problem(&input.body) {
        return Err(ApiError::validation([("body", problem)]));
    }
    let mut tx = state.db.begin().await?;
    let access = Access::message(&mut tx, id, session.user_id, Need::Active).await?;
    let author = lock_message(&mut tx, id, access.channel).await?;
    if author != Some(session.user_id) || !access.may_post()? {
        return Err(ApiError::forbidden());
    }
    access.ensure_open(&mut tx).await?;
    sqlx::query("UPDATE messages SET body = $2, edited_at = now() WHERE id = $1")
        .bind(id)
        .bind(&input.body)
        .execute(&mut *tx)
        .await?;
    let message = load(&mut tx, id, session.user_id).await?;
    tx.commit().await?;
    broadcast_message(&state, &access, "message.updated", &message).await;
    Ok(Json(message))
}

/// `DELETE /api/v1/messages/{id}`: the author, or anyone with
/// `messages.manage` in the channel.
async fn remove(
    State(state): State<AppState>,
    session: Authenticated,
    Path(id): Path<Uuid>,
) -> ApiResult<StatusCode> {
    let mut tx = state.db.begin().await?;
    let access = Access::message(&mut tx, id, session.user_id, Need::Active).await?;
    let author = lock_message(&mut tx, id, access.channel).await?;
    if author != Some(session.user_id) && !access.may_manage() {
        return Err(ApiError::forbidden());
    }
    if forum::opens_thread(&mut tx, id).await? {
        return Err(ApiError::conflict(
            "This post opens its thread: delete the thread instead",
        ));
    }
    sqlx::query("DELETE FROM messages WHERE id = $1")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    broadcast(
        &state,
        &access,
        json!({ "type": "message.deleted", "messageId": id, "channelId": access.channel }),
    )
    .await;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Pin {
    pinned: bool,
}

/// `PUT /api/v1/messages/{id}/pin`: needs `messages.manage`.
async fn pin(
    State(state): State<AppState>,
    session: Authenticated,
    Path(id): Path<Uuid>,
    Json(input): Json<Pin>,
) -> ApiResult<Json<Message>> {
    let mut tx = state.db.begin().await?;
    let access = Access::message(&mut tx, id, session.user_id, Need::Active).await?;
    if !access.may_manage() {
        return Err(ApiError::forbidden());
    }
    let channel_id = access.channel;
    if input.pinned {
        // Lock the channel so concurrent pins cannot pass the limit together.
        sqlx::query("SELECT 1 FROM channels WHERE id = $1 FOR UPDATE")
            .bind(channel_id)
            .execute(&mut *tx)
            .await?;
        let pins: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM messages
             WHERE channel_id = $1 AND pinned_at IS NOT NULL AND id <> $2",
        )
        .bind(channel_id)
        .bind(id)
        .fetch_one(&mut *tx)
        .await?;
        if pins >= MAX_PINS {
            return Err(ApiError::conflict(
                "A channel can have at most 50 pinned messages",
            ));
        }
    }
    lock_message(&mut tx, id, channel_id).await?;
    sqlx::query(
        "UPDATE messages SET pinned_at = CASE WHEN $2 THEN coalesce(pinned_at, now()) END
         WHERE id = $1",
    )
    .bind(id)
    .bind(input.pinned)
    .execute(&mut *tx)
    .await?;
    let message = load(&mut tx, id, session.user_id).await?;
    tx.commit().await?;
    broadcast_message(&state, &access, "message.updated", &message).await;
    Ok(Json(message))
}

// ---- Reactions ----

/// `PUT /api/v1/messages/{id}/reactions/{emoji}`: adds the caller's
/// reaction; adding it again changes nothing. Needs `messages.react`.
async fn react(
    State(state): State<AppState>,
    session: Authenticated,
    Path((id, emoji)): Path<(Uuid, String)>,
) -> ApiResult<Json<Message>> {
    set_reaction(&state, session.user_id, id, &emoji, true).await
}

/// `DELETE /api/v1/messages/{id}/reactions/{emoji}`: removes the caller's
/// reaction, if any.
async fn unreact(
    State(state): State<AppState>,
    session: Authenticated,
    Path((id, emoji)): Path<(Uuid, String)>,
) -> ApiResult<Json<Message>> {
    set_reaction(&state, session.user_id, id, &emoji, false).await
}

async fn set_reaction(
    state: &AppState,
    user: Uuid,
    id: Uuid,
    emoji: &str,
    add: bool,
) -> ApiResult<Json<Message>> {
    if !emoji::is_single(emoji) {
        return Err(ApiError::validation([("emoji", "Must be one emoji")]));
    }
    let mut tx = state.db.begin().await?;
    let access = Access::message(&mut tx, id, user, Need::Active).await?;
    if add && !access.may_react() {
        return Err(ApiError::forbidden());
    }
    // Locked so concurrent reactions cannot pass the limit together.
    lock_message(&mut tx, id, access.channel).await?;
    access.ensure_open(&mut tx).await?;
    if !allow_react(user) {
        return Err(ApiError::rate_limited());
    }
    let changed = if add {
        let (kinds, present): (i64, bool) = sqlx::query_as(
            "SELECT count(DISTINCT emoji), coalesce(bool_or(emoji = $2), false)
             FROM message_reactions WHERE message_id = $1",
        )
        .bind(id)
        .bind(emoji)
        .fetch_one(&mut *tx)
        .await?;
        if !present && kinds >= MAX_REACTIONS {
            return Err(ApiError::conflict(
                "A message can have at most 20 different reactions",
            ));
        }
        sqlx::query(
            "INSERT INTO message_reactions (message_id, user_id, emoji) VALUES ($1, $2, $3)
             ON CONFLICT DO NOTHING",
        )
        .bind(id)
        .bind(user)
        .bind(emoji)
        .execute(&mut *tx)
        .await?
        .rows_affected()
            > 0
    } else {
        sqlx::query(
            "DELETE FROM message_reactions WHERE message_id = $1 AND user_id = $2 AND emoji = $3",
        )
        .bind(id)
        .bind(user)
        .bind(emoji)
        .execute(&mut *tx)
        .await?
        .rows_affected()
            > 0
    };
    let message = load(&mut tx, id, user).await?;
    tx.commit().await?;
    if changed {
        broadcast_message(state, &access, "message.updated", &message).await;
    }
    Ok(Json(message))
}
