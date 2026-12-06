//! Incoming webhooks: a secret address per webhook that posts messages into
//! one text or announcement channel, for game servers, alerts and scripts.
//! Managing them needs `channels.manage` in the channel. Posting needs only
//! the address: its token is 128 random bits, shown when the webhook is
//! created or its token replaced, and stored as its SHA-256 hash.
//!
//! The post body also takes Discord's field names (`content`, `username`) and
//! ignores fields it does not know, so tools that post to Discord webhooks
//! work by changing the address.

use std::{
    sync::{Mutex, OnceLock},
    time::Duration,
};

use axum::{
    Router,
    extract::State,
    http::StatusCode,
    routing::{get, patch, post},
};
use serde::{Deserialize, Serialize};
use sqlx::PgConnection;
use time::OffsetDateTime;
use uuid::Uuid;

use super::{Message, access::Access, body_problem, broadcast_message, load};
use crate::{
    AppState,
    api::{ApiError, ApiResult, Json, Path},
    auth::Authenticated,
    communities::record,
    invite_code, metadata,
    permissions::{self, Need, Permission, Scope},
    rate_limit::FixedWindow,
};

const MAX_NAME: usize = 80;
/// Webhooks per channel.
const MAX_PER_CHANNEL: i64 = 10;
/// Posts per webhook per window.
const POST_LIMIT: u32 = 30;
const POST_WINDOW: Duration = Duration::from_secs(60);

pub(super) fn router() -> Router<AppState> {
    Router::new()
        .route("/api/v1/channels/{id}/webhooks", get(list).post(create))
        .route("/api/v1/webhooks/{id}", patch(rename).delete(remove))
        .route("/api/v1/webhooks/{id}/token", post(replace_token))
        .route("/api/v1/webhooks/{id}/{token}", post(execute))
}

/// A webhook as its managers see it; the token is never shown again.
#[derive(Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
struct Webhook {
    id: Uuid,
    channel_id: Uuid,
    name: String,
    created_by: Option<Uuid>,
    #[serde(with = "time::serde::rfc3339")]
    created_at: OffsetDateTime,
}

macro_rules! columns {
    () => {
        " id, channel_id, name, created_by, created_at "
    };
}

/// A webhook with its secret, once: on creation and when the token is
/// replaced. `path` is where to post, relative to the server's origin.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct WithToken {
    #[serde(flatten)]
    webhook: Webhook,
    token: String,
    path: String,
}

impl WithToken {
    fn new(webhook: Webhook, token: String) -> Self {
        let path = format!("/api/v1/webhooks/{}/{token}", webhook.id);
        Self {
            webhook,
            token,
            path,
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Named {
    name: String,
}

fn checked_name(name: &str) -> ApiResult<String> {
    let name = name.trim();
    if name.is_empty() || !metadata::single_line_ok(name, MAX_NAME) {
        return Err(ApiError::validation([(
            "name",
            "1 to 80 characters on one line",
        )]));
    }
    Ok(name.to_owned())
}

/// Checks `channels.manage` in community `channel` under the community's
/// exclusive lock; `404` for channels the caller cannot see or that are not
/// in a community. Returns the community.
async fn manage(conn: &mut PgConnection, channel: Uuid, user: Uuid) -> ApiResult<Uuid> {
    let community: Option<Uuid> =
        sqlx::query_scalar("SELECT community_id FROM channels WHERE id = $1")
            .bind(channel)
            .fetch_optional(&mut *conn)
            .await?
            .flatten();
    let community = community.ok_or_else(ApiError::not_found)?;
    permissions::check_in(
        conn,
        community,
        user,
        Scope::Channel(channel),
        Need::Permission(Permission::ChannelsManage),
    )
    .await?;
    Ok(community)
}

/// The channel of webhook `id`, after `manage`; `404` if there is none.
async fn manage_webhook(conn: &mut PgConnection, id: Uuid, user: Uuid) -> ApiResult<(Uuid, Uuid)> {
    let channel: Uuid = sqlx::query_scalar("SELECT channel_id FROM webhooks WHERE id = $1")
        .bind(id)
        .fetch_optional(&mut *conn)
        .await?
        .ok_or_else(ApiError::not_found)?;
    let community = manage(conn, channel, user).await?;
    Ok((community, channel))
}

/// `GET /api/v1/channels/{id}/webhooks`, oldest first.
async fn list(
    State(state): State<AppState>,
    session: Authenticated,
    Path(channel): Path<Uuid>,
) -> ApiResult<Json<serde_json::Value>> {
    let mut tx = state.db.begin().await?;
    manage(&mut tx, channel, session.user_id).await?;
    let items: Vec<Webhook> = sqlx::query_as(concat!(
        "SELECT",
        columns!(),
        "FROM webhooks WHERE channel_id = $1 ORDER BY id"
    ))
    .bind(channel)
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(Json(serde_json::json!({ "items": items })))
}

/// `POST /api/v1/channels/{id}/webhooks` `{ name }`: `201` with the token.
async fn create(
    State(state): State<AppState>,
    session: Authenticated,
    Path(channel): Path<Uuid>,
    Json(input): Json<Named>,
) -> ApiResult<(StatusCode, Json<WithToken>)> {
    let name = checked_name(&input.name)?;
    let mut tx = state.db.begin().await?;
    let community = manage(&mut tx, channel, session.user_id).await?;
    let access = Access::webhook(&mut tx, channel).await?;
    if !access.takes_webhooks() {
        return Err(ApiError::conflict(
            "Webhooks post in text and announcement channels",
        ));
    }
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM webhooks WHERE channel_id = $1")
        .bind(channel)
        .fetch_one(&mut *tx)
        .await?;
    if count >= MAX_PER_CHANNEL {
        return Err(ApiError::conflict("A channel has at most 10 webhooks"));
    }
    let (token, hash) = invite_code::generate()?;
    let webhook: Webhook = sqlx::query_as(concat!(
        "INSERT INTO webhooks (id, community_id, channel_id, name, token_hash, created_by)
         VALUES ($1, $2, $3, $4, $5, $6) RETURNING",
        columns!()
    ))
    .bind(Uuid::now_v7())
    .bind(community)
    .bind(channel)
    .bind(&name)
    .bind(hash)
    .bind(session.user_id)
    .fetch_one(&mut *tx)
    .await?;
    record(
        &mut tx,
        community,
        session.user_id,
        "webhook.create",
        Some(webhook.id),
    )
    .await?;
    tx.commit().await?;
    Ok((StatusCode::CREATED, Json(WithToken::new(webhook, token))))
}

/// `PATCH /api/v1/webhooks/{id}` `{ name }`. Earlier posts keep their name.
async fn rename(
    State(state): State<AppState>,
    session: Authenticated,
    Path(id): Path<Uuid>,
    Json(input): Json<Named>,
) -> ApiResult<Json<Webhook>> {
    let name = checked_name(&input.name)?;
    let mut tx = state.db.begin().await?;
    let (community, _) = manage_webhook(&mut tx, id, session.user_id).await?;
    let webhook: Webhook = sqlx::query_as(concat!(
        "UPDATE webhooks SET name = $2 WHERE id = $1 RETURNING",
        columns!()
    ))
    .bind(id)
    .bind(&name)
    .fetch_one(&mut *tx)
    .await?;
    record(
        &mut tx,
        community,
        session.user_id,
        "webhook.update",
        Some(id),
    )
    .await?;
    tx.commit().await?;
    Ok(Json(webhook))
}

/// `POST /api/v1/webhooks/{id}/token`: a new token; the old one stops working.
async fn replace_token(
    State(state): State<AppState>,
    session: Authenticated,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<WithToken>> {
    let mut tx = state.db.begin().await?;
    let (community, _) = manage_webhook(&mut tx, id, session.user_id).await?;
    let (token, hash) = invite_code::generate()?;
    let webhook: Webhook = sqlx::query_as(concat!(
        "UPDATE webhooks SET token_hash = $2 WHERE id = $1 RETURNING",
        columns!()
    ))
    .bind(id)
    .bind(hash)
    .fetch_one(&mut *tx)
    .await?;
    record(
        &mut tx,
        community,
        session.user_id,
        "webhook.token",
        Some(id),
    )
    .await?;
    tx.commit().await?;
    Ok(Json(WithToken::new(webhook, token)))
}

/// `DELETE /api/v1/webhooks/{id}`. Its posts stay, under the name they had.
async fn remove(
    State(state): State<AppState>,
    session: Authenticated,
    Path(id): Path<Uuid>,
) -> ApiResult<StatusCode> {
    let mut tx = state.db.begin().await?;
    let (community, _) = manage_webhook(&mut tx, id, session.user_id).await?;
    sqlx::query("DELETE FROM webhooks WHERE id = $1")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    record(
        &mut tx,
        community,
        session.user_id,
        "webhook.delete",
        Some(id),
    )
    .await?;
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

/// A post. `content` and `username` are Discord's names for `body` and
/// `name`; other fields (embeds, avatars) are ignored.
#[derive(Deserialize)]
struct Post {
    #[serde(alias = "content", default)]
    body: String,
    #[serde(alias = "username")]
    name: Option<String>,
    markup: Option<String>,
}

fn allow_post(webhook: Uuid) -> bool {
    static LIMITER: OnceLock<Mutex<FixedWindow<Uuid>>> = OnceLock::new();
    LIMITER
        .get_or_init(|| Mutex::new(FixedWindow::new(POST_LIMIT, POST_WINDOW)))
        .lock()
        .is_ok_and(|mut limiter| limiter.hit(webhook))
}

/// `POST /api/v1/webhooks/{id}/{token}`: posts a message as the webhook.
/// `404` for an unknown webhook or a wrong token, alike. The message has no
/// author, notifies nobody of mentions and earns no XP.
async fn execute(
    State(state): State<AppState>,
    Path((id, token)): Path<(Uuid, String)>,
    Json(input): Json<Post>,
) -> ApiResult<(StatusCode, Json<Message>)> {
    let hash = invite_code::hash(&token).ok_or_else(ApiError::not_found)?;
    let found: Option<(Uuid, String)> =
        sqlx::query_as("SELECT channel_id, name FROM webhooks WHERE id = $1 AND token_hash = $2")
            .bind(id)
            .bind(&hash)
            .fetch_optional(&state.db)
            .await?;
    let (channel, default_name) = found.ok_or_else(ApiError::not_found)?;
    let mut problems = Vec::new();
    if let Some(problem) = body_problem(&input.body) {
        problems.push(("body", problem));
    }
    let markup = input.markup.as_deref().unwrap_or("markdown");
    if !matches!(markup, "markdown" | "bbcode") {
        problems.push(("markup", "Must be markdown or bbcode"));
    }
    let name = match input.name.as_deref().map(str::trim) {
        None | Some("") => default_name,
        Some(name) if metadata::single_line_ok(name, MAX_NAME) => name.to_owned(),
        Some(_) => {
            problems.push(("name", "1 to 80 characters on one line"));
            String::new()
        }
    };
    if !problems.is_empty() {
        return Err(ApiError::validation(problems));
    }
    if !allow_post(id) {
        return Err(ApiError::rate_limited());
    }
    let mut tx = state.db.begin().await?;
    let access = Access::webhook(&mut tx, channel).await?;
    access.ensure_open(&mut tx).await?;
    // The channel's type may have changed since the webhook was made, and
    // the webhook may have been deleted or its token replaced meanwhile.
    let still: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM webhooks WHERE id = $1 AND token_hash = $2)",
    )
    .bind(id)
    .bind(&hash)
    .fetch_one(&mut *tx)
    .await?;
    if !still {
        return Err(ApiError::not_found());
    }
    if !access.takes_webhooks() {
        return Err(ApiError::conflict(
            "Webhooks post in text and announcement channels",
        ));
    }
    let message_id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO messages (id, channel_id, webhook_id, webhook_name, body, markup)
         VALUES ($1, $2, $3, $4, $5, $6)",
    )
    .bind(message_id)
    .bind(channel)
    .bind(id)
    .bind(&name)
    .bind(&input.body)
    .bind(markup)
    .execute(&mut *tx)
    .await?;
    let message = load(&mut tx, message_id, Uuid::nil()).await?;
    tx.commit().await?;
    broadcast_message(&state, &access, "message.created", &message).await;
    Ok((StatusCode::CREATED, Json(message)))
}
