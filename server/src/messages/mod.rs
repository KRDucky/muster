//! Channel messages (Backend 06): sending, listing, editing, deleting,
//! pinning and reacting in `text` and `announcement` channels, with realtime
//! events.
//!
//! Who may do what is decided by `permissions` in the channel:
//! `channels.view` to read, `messages.send` to post in text channels and
//! edit your own messages, `messages.react` to add reactions,
//! `messages.manage` to post in announcement channels, pin, and delete
//! anyone's messages. Events go only to connected members who can view the
//! channel at the time of sending.

mod emoji;
mod typing;
mod unread;

pub(crate) use unread::unread_counts;

use std::{
    collections::HashMap,
    sync::{Mutex, OnceLock},
    time::Duration,
};

use axum::{
    Router,
    extract::{Path, Query, State},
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
    api::{ApiError, ApiResult, Json, Page, PageQuery},
    auth::Authenticated,
    metadata, notifications,
    permissions::{self, Need, Permission, Scope},
    rate_limit::FixedWindow,
};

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
}

/// A message as clients see it (`Message` in `app/src/types/models.ts`),
/// with `byMe` in its reactions for one viewer.
#[derive(Clone, Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
struct Message {
    id: Uuid,
    channel_id: Uuid,
    /// `null` once the author's account is deleted.
    author_id: Option<Uuid>,
    body: String,
    markup: String,
    #[serde(with = "time::serde::rfc3339")]
    created_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339::option")]
    edited_at: Option<OffsetDateTime>,
    reply_to_id: Option<Uuid>,
    thread_reply_count: i64,
    pinned: bool,
    /// In the order each emoji was first added.
    #[sqlx(json)]
    reactions: Vec<Reaction>,
    /// Not yet supported; always empty (attachments come with Backend 07,
    /// link embeds later).
    #[sqlx(skip)]
    attachments: Vec<()>,
    #[sqlx(skip)]
    embeds: Vec<()>,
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
            "m.id, m.channel_id, m.author_id, m.body, m.markup, m.created_at, m.edited_at,
             m.reply_to_id,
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
             ) AS reactions"
        )
    };
}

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

/// A channel's community, type and archived flag; `404` if it does not exist.
async fn channel(conn: &mut PgConnection, id: Uuid) -> ApiResult<(Uuid, String, bool)> {
    sqlx::query_as("SELECT community_id, type, archived FROM channels WHERE id = $1")
        .bind(id)
        .fetch_optional(conn)
        .await?
        .ok_or_else(ApiError::not_found)
}

/// Whether the channel is archived, read after `check_in_shared`: archiving
/// takes the exclusive community lock, so the flag cannot change while the
/// shared lock is held, but a value read before taking it can be stale.
async fn is_archived(conn: &mut PgConnection, id: Uuid) -> ApiResult<bool> {
    sqlx::query_scalar("SELECT archived FROM channels WHERE id = $1")
        .bind(id)
        .fetch_optional(conn)
        .await?
        .ok_or_else(ApiError::not_found)
}

/// What posting in a channel of `kind` needs; `409` for channels without chat.
fn posting_permission(kind: &str) -> ApiResult<Permission> {
    match kind {
        "text" => Ok(Permission::MessagesSend),
        "announcement" => Ok(Permission::MessagesManage),
        _ => Err(ApiError::conflict("This channel type has no messages")),
    }
}

fn archived() -> ApiError {
    ApiError::conflict("The channel is archived")
}

fn allow_send(user: Uuid) -> bool {
    static LIMITER: OnceLock<Mutex<FixedWindow<Uuid>>> = OnceLock::new();
    LIMITER
        .get_or_init(|| Mutex::new(FixedWindow::new(SEND_LIMIT, SEND_WINDOW)))
        .lock()
        .is_ok_and(|mut limiter| limiter.hit(user))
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
    static LIMITER: OnceLock<Mutex<FixedWindow<Uuid>>> = OnceLock::new();
    LIMITER
        .get_or_init(|| Mutex::new(FixedWindow::new(REACT_LIMIT, REACT_WINDOW)))
        .lock()
        .is_ok_and(|mut limiter| limiter.hit(user))
}

/// The connected members who can view `channel` now.
async fn audience(state: &AppState, community: Uuid, channel: Uuid) -> Vec<Uuid> {
    let connected = state.realtime.connected_users();
    if connected.is_empty() {
        return Vec::new();
    }
    let viewers = match state.db.acquire().await {
        Ok(mut conn) => {
            permissions::channel_viewers(&mut conn, community, channel, &connected).await
        }
        Err(error) => Err(error),
    };
    viewers.unwrap_or_else(|error| {
        tracing::warn!(%error, "message event delivery failed");
        Vec::new()
    })
}

/// Sends `event` to the connected members who can view `channel` now.
async fn broadcast(state: &AppState, community: Uuid, channel: Uuid, event: serde_json::Value) {
    let viewers = audience(state, community, channel).await;
    state.realtime.send(&viewers, &event);
}

/// Sends `{type: kind, message}` to the connected members who can view the
/// message's channel now, each with `byMe` set for them in its reactions.
async fn broadcast_message(state: &AppState, community: Uuid, kind: &str, message: &Message) {
    let viewers = audience(state, community, message.channel_id).await;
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
    let (community, _, _) = channel(&mut tx, channel_id).await?;
    permissions::check_in_shared(
        &mut tx,
        community,
        viewer,
        Scope::Channel(channel_id),
        Need::View,
    )
    .await?;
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
    body: String,
    markup: Option<String>,
    reply_to_id: Option<Uuid>,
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
async fn retried(
    tx: &mut Transaction<'_, Postgres>,
    author: Uuid,
    key: Uuid,
    channel: Uuid,
) -> ApiResult<Option<Message>> {
    let earlier: Option<(Uuid, Uuid)> = sqlx::query_as(
        "SELECT id, channel_id FROM messages WHERE author_id = $1 AND idempotency_key = $2",
    )
    .bind(author)
    .bind(key)
    .fetch_optional(&mut **tx)
    .await?;
    match earlier {
        None => Ok(None),
        Some((id, earlier_channel)) if earlier_channel == channel => {
            Ok(Some(load(tx, id, author).await?))
        }
        Some(_) => Err(ApiError::conflict(
            "This Idempotency-Key was already used for another channel",
        )),
    }
}

/// `POST /api/v1/channels/{id}/messages`. With an `Idempotency-Key`, a
/// retry returns the original message (`200`) instead of a duplicate.
async fn send(
    State(state): State<AppState>,
    session: Authenticated,
    Path(id): Path<Uuid>,
    headers: HeaderMap,
    Json(input): Json<NewMessage>,
) -> ApiResult<(StatusCode, Json<Message>)> {
    let key = idempotency_key(&headers)?;
    let markup = input.markup.as_deref().unwrap_or("markdown");
    let mut problems = Vec::new();
    if let Some(problem) = body_problem(&input.body) {
        problems.push(("body", problem));
    }
    if !matches!(markup, "markdown" | "bbcode") {
        problems.push(("markup", "Must be markdown or bbcode"));
    }
    if !problems.is_empty() {
        return Err(ApiError::validation(problems));
    }

    let mut tx = state.db.begin().await?;
    // The community and type never change; `archived` is read under the lock.
    let (community, kind, _) = channel(&mut tx, id).await?;
    // Viewing first, so a hidden channel is 404 whatever its type.
    let membership = permissions::check_in_shared(
        &mut tx,
        community,
        session.user_id,
        Scope::Channel(id),
        Need::Active,
    )
    .await?;
    if !membership.has(posting_permission(&kind)?) {
        return Err(ApiError::forbidden());
    }
    if is_archived(&mut tx, id).await? {
        return Err(archived());
    }
    if let Some(key) = key
        && let Some(original) = retried(&mut tx, session.user_id, key, id).await?
    {
        return Ok((StatusCode::OK, Json(original)));
    }
    if !allow_send(session.user_id) {
        return Err(ApiError::rate_limited());
    }
    if let Some(reply) = input.reply_to_id {
        let same_channel: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM messages WHERE id = $1 AND channel_id = $2)",
        )
        .bind(reply)
        .bind(id)
        .fetch_one(&mut *tx)
        .await?;
        if !same_channel {
            return Err(ApiError::validation([(
                "replyToId",
                "Must be a message in this channel",
            )]));
        }
    }
    let message_id = Uuid::now_v7();
    let inserted = sqlx::query(
        "INSERT INTO messages (id, channel_id, author_id, body, markup, reply_to_id, idempotency_key)
         VALUES ($1, $2, $3, $4, $5, $6, $7)",
    )
    .bind(message_id)
    .bind(id)
    .bind(session.user_id)
    .bind(&input.body)
    .bind(markup)
    .bind(input.reply_to_id)
    .bind(key)
    .execute(&mut *tx)
    .await;
    if let Err(sqlx::Error::Database(db)) = &inserted
        && db.is_unique_violation()
        && let Some(key) = key
    {
        // A concurrent retry with the same key won the race; this
        // transaction is aborted, so answer from a fresh one.
        drop(tx);
        let mut fresh = state.db.begin().await?;
        return match retried(&mut fresh, session.user_id, key, id).await? {
            Some(original) => Ok((StatusCode::OK, Json(original))),
            None => Err(ApiError::conflict(
                "A retry with this Idempotency-Key is in progress",
            )),
        };
    }
    inserted?;
    // Writing in a channel means having read it.
    unread::advance(&mut tx, session.user_id, id, message_id).await?;
    let mentions = notifications::notify_mentions(
        &mut tx,
        community,
        id,
        message_id,
        session.user_id,
        &input.body,
    )
    .await?;
    let message = load(&mut tx, message_id, session.user_id).await?;
    tx.commit().await?;
    broadcast_message(&state, community, "message.created", &message).await;
    notifications::deliver(&state, &mentions);
    Ok((StatusCode::CREATED, Json(message)))
}

/// A message's channel, community, channel type and archived flag, read
/// without locks: take the community lock (`check_in_shared`) next, then
/// `lock_message`. Locking in that order, the same as channel deletion
/// (community, then the channel's messages), cannot deadlock with it.
async fn message_context(
    conn: &mut PgConnection,
    id: Uuid,
) -> ApiResult<(Uuid, Uuid, String, bool)> {
    sqlx::query_as(
        "SELECT m.channel_id, c.community_id, c.type, c.archived
         FROM messages m JOIN channels c ON c.id = m.channel_id WHERE m.id = $1",
    )
    .bind(id)
    .fetch_optional(conn)
    .await?
    .ok_or_else(ApiError::not_found)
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
    let (channel_id, community, kind, _) = message_context(&mut tx, id).await?;
    let membership = permissions::check_in_shared(
        &mut tx,
        community,
        session.user_id,
        Scope::Channel(channel_id),
        Need::Active,
    )
    .await?;
    let author = lock_message(&mut tx, id, channel_id).await?;
    if author != Some(session.user_id) || !membership.has(posting_permission(&kind)?) {
        return Err(ApiError::forbidden());
    }
    if is_archived(&mut tx, channel_id).await? {
        return Err(archived());
    }
    sqlx::query("UPDATE messages SET body = $2, edited_at = now() WHERE id = $1")
        .bind(id)
        .bind(&input.body)
        .execute(&mut *tx)
        .await?;
    let message = load(&mut tx, id, session.user_id).await?;
    tx.commit().await?;
    broadcast_message(&state, community, "message.updated", &message).await;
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
    let (channel_id, community, _, _) = message_context(&mut tx, id).await?;
    let membership = permissions::check_in_shared(
        &mut tx,
        community,
        session.user_id,
        Scope::Channel(channel_id),
        Need::Active,
    )
    .await?;
    let author = lock_message(&mut tx, id, channel_id).await?;
    if author != Some(session.user_id) && !membership.has(Permission::MessagesManage) {
        return Err(ApiError::forbidden());
    }
    sqlx::query("DELETE FROM messages WHERE id = $1")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    broadcast(
        &state,
        community,
        channel_id,
        json!({ "type": "message.deleted", "messageId": id, "channelId": channel_id }),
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
    let (channel_id, community, _, _) = message_context(&mut tx, id).await?;
    permissions::check_in_shared(
        &mut tx,
        community,
        session.user_id,
        Scope::Channel(channel_id),
        Need::Permission(Permission::MessagesManage),
    )
    .await?;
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
    broadcast_message(&state, community, "message.updated", &message).await;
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
    let (channel_id, community, _, _) = message_context(&mut tx, id).await?;
    let membership = permissions::check_in_shared(
        &mut tx,
        community,
        user,
        Scope::Channel(channel_id),
        Need::Active,
    )
    .await?;
    if add && !membership.has(Permission::MessagesReact) {
        return Err(ApiError::forbidden());
    }
    // Locked so concurrent reactions cannot pass the limit together.
    lock_message(&mut tx, id, channel_id).await?;
    if is_archived(&mut tx, channel_id).await? {
        return Err(archived());
    }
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
        broadcast_message(state, community, "message.updated", &message).await;
    }
    Ok(Json(message))
}
