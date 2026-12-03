//! Channel messages (Backend 06): sending, listing, editing, deleting and
//! pinning in `text` and `announcement` channels, with realtime events.
//!
//! Who may do what is decided by `permissions` in the channel:
//! `channels.view` to read, `messages.send` to post in text channels and
//! edit your own messages, `messages.manage` to post in announcement
//! channels, pin, and delete anyone's messages. Events go only to connected
//! members who can view the channel at the time of sending.

use std::{
    sync::{Mutex, OnceLock},
    time::Duration,
};

use axum::{
    Router,
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode},
    routing::{get, patch, put},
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
    metadata,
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

pub(crate) fn router() -> Router<AppState> {
    Router::new()
        .route("/api/v1/channels/{id}/messages", get(list).post(send))
        .route("/api/v1/messages/{id}", patch(edit).delete(remove))
        .route("/api/v1/messages/{id}/pin", put(pin))
}

/// A message as clients see it (`Message` in `app/src/types/models.ts`).
#[derive(Serialize, sqlx::FromRow)]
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
    /// Not yet supported; always empty (reactions come next in Backend 06,
    /// attachments with Backend 07, link embeds later).
    #[sqlx(skip)]
    reactions: Vec<()>,
    #[sqlx(skip)]
    attachments: Vec<()>,
    #[sqlx(skip)]
    embeds: Vec<()>,
}

macro_rules! message_columns {
    () => {
        "m.id, m.channel_id, m.author_id, m.body, m.markup, m.created_at, m.edited_at,
         m.reply_to_id,
         (SELECT count(*) FROM messages r WHERE r.reply_to_id = m.id) AS thread_reply_count,
         m.pinned_at IS NOT NULL AS pinned"
    };
}

async fn load(conn: &mut PgConnection, id: Uuid) -> Result<Message, sqlx::Error> {
    sqlx::query_as(concat!(
        "SELECT ",
        message_columns!(),
        " FROM messages m WHERE m.id = $1"
    ))
    .bind(id)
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

/// Sends `event` to the connected members who can view `channel` now.
async fn broadcast(state: &AppState, community: Uuid, channel: Uuid, event: serde_json::Value) {
    let connected = state.realtime.connected_users();
    if connected.is_empty() {
        return;
    }
    let viewers = match state.db.acquire().await {
        Ok(mut conn) => {
            permissions::channel_viewers(&mut conn, community, channel, &connected).await
        }
        Err(error) => Err(error),
    };
    match viewers {
        Ok(viewers) => state.realtime.send(&viewers, &event),
        Err(error) => tracing::warn!(%error, "message event delivery failed"),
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
    let (community, _, _) = channel(&mut tx, id).await?;
    permissions::check_in_shared(
        &mut tx,
        community,
        session.user_id,
        Scope::Channel(id),
        Need::View,
    )
    .await?;
    let rows: Vec<Message> = sqlx::query_as(concat!(
        "SELECT ",
        message_columns!(),
        " FROM messages m WHERE m.channel_id = $1 AND ($2::uuid IS NULL OR m.id < $2)
          ORDER BY m.id DESC LIMIT $3"
    ))
    .bind(id)
    .bind(before)
    .bind(page.fetch_limit())
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(Json(Page::from_rows(rows, &page, |message| {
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
        Some((id, earlier_channel)) if earlier_channel == channel => Ok(Some(load(tx, id).await?)),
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
    let message = load(&mut tx, message_id).await?;
    tx.commit().await?;
    broadcast(
        &state,
        community,
        id,
        json!({ "type": "message.created", "message": &message }),
    )
    .await;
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
    let message = load(&mut tx, id).await?;
    tx.commit().await?;
    broadcast(
        &state,
        community,
        channel_id,
        json!({ "type": "message.updated", "message": &message }),
    )
    .await;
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
    let message = load(&mut tx, id).await?;
    tx.commit().await?;
    broadcast(
        &state,
        community,
        channel_id,
        json!({ "type": "message.updated", "message": &message }),
    )
    .await;
    Ok(Json(message))
}
