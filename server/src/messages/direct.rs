//! Direct messages: one-to-one channels without a community. Everything a
//! channel's messages support works in them through the usual message
//! routes (see `access`); this module starts and lists them, and holds the
//! "accept new direct messages" setting.
//!
//! A member may start a conversation with someone who shares an active
//! community with them, unless that person has turned new conversations
//! off. Either may write while they still share one; the conversation stays
//! readable after.

use std::{
    sync::{Mutex, OnceLock},
    time::Duration,
};

use axum::{
    Router,
    extract::{Query, State},
    http::StatusCode,
    routing::get,
};
use serde::{Deserialize, Serialize};
use sqlx::PgConnection;
use uuid::Uuid;

use super::{access::may_message, unread::MAX_UNREAD};
use crate::{
    AppState,
    api::{ApiError, ApiResult, Json, Page, PageQuery},
    auth::Authenticated,
    rate_limit::FixedWindow,
};

/// New conversations one account may start per `START_WINDOW`.
const START_LIMIT: u32 = 10;
const START_WINDOW: Duration = Duration::from_secs(10 * 60);

pub(super) fn router() -> Router<AppState> {
    Router::new()
        .route("/api/v1/direct-channels", get(list).post(start))
        .route(
            "/api/v1/account/direct-messages",
            get(settings).put(set_settings),
        )
}

/// A direct channel as its participant `viewer` sees it: `Channel` in
/// `app/src/types/models.ts`, with `communityId: null`.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct DirectChannel {
    id: Uuid,
    #[serde(rename = "type")]
    kind: &'static str,
    /// The other participant's display name.
    name: String,
    topic: &'static str,
    community_id: Option<Uuid>,
    group_id: Option<Uuid>,
    category_id: Option<Uuid>,
    archived: bool,
    unread_count: i64,
    /// Direct messages are addressed to the reader, so every unread one
    /// counts as a mention.
    mention_count: i64,
    participant_ids: [Uuid; 2],
}

/// The direct channels of `viewer` among `rows` (channel, other participant,
/// their display name), with unread counts.
async fn present(
    conn: &mut PgConnection,
    viewer: Uuid,
    rows: Vec<(Uuid, Uuid, String)>,
) -> Result<Vec<DirectChannel>, sqlx::Error> {
    let ids: Vec<Uuid> = rows.iter().map(|(id, _, _)| *id).collect();
    let unread: Vec<(Uuid, i64)> = sqlx::query_as(
        "SELECT c.id,
                (SELECT count(*) FROM (
                    SELECT 1 FROM messages m
                    WHERE m.channel_id = c.id
                      AND (r.last_read_id IS NULL OR m.id > r.last_read_id)
                      AND m.author_id IS DISTINCT FROM $1
                    LIMIT $3) x)
         FROM unnest($2::uuid[]) AS c(id)
         LEFT JOIN channel_reads r ON r.channel_id = c.id AND r.user_id = $1",
    )
    .bind(viewer)
    .bind(&ids)
    .bind(MAX_UNREAD)
    .fetch_all(conn)
    .await?;
    Ok(rows
        .into_iter()
        .map(|(id, other, name)| {
            let count = unread
                .iter()
                .find(|(channel, _)| *channel == id)
                .map_or(0, |(_, count)| *count);
            DirectChannel {
                id,
                kind: "dm",
                name,
                topic: "",
                community_id: None,
                group_id: None,
                category_id: None,
                archived: false,
                unread_count: count,
                mention_count: count,
                participant_ids: [viewer, other],
            }
        })
        .collect())
}

/// `GET /api/v1/direct-channels`: the caller's direct channels, newest
/// conversation first.
async fn list(
    State(state): State<AppState>,
    session: Authenticated,
    Query(page): Query<PageQuery>,
) -> ApiResult<Json<Page<DirectChannel>>> {
    let before = page
        .cursor
        .as_deref()
        .map(|cursor| {
            cursor
                .parse::<Uuid>()
                .map_err(|_| ApiError::validation([("cursor", "Invalid cursor")]))
        })
        .transpose()?;
    let mut conn = state.db.acquire().await?;
    let rows: Vec<(Uuid, Uuid, String)> = sqlx::query_as(
        "SELECT d.channel_id, u.id, u.display_name
         FROM direct_channels d
         JOIN users u ON u.id = CASE WHEN d.user_low = $1 THEN d.user_high ELSE d.user_low END
         WHERE (d.user_low = $1 OR d.user_high = $1)
           AND ($2::uuid IS NULL OR d.channel_id < $2)
         ORDER BY d.channel_id DESC LIMIT $3",
    )
    .bind(session.user_id)
    .bind(before)
    .bind(page.fetch_limit())
    .fetch_all(&mut *conn)
    .await?;
    let items = present(&mut conn, session.user_id, rows).await?;
    Ok(Json(Page::from_rows(items, &page, |c| c.id.to_string())))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Start {
    user_id: Uuid,
}

/// `POST /api/v1/direct-channels` `{ userId }`: the conversation with that
/// user, `200` if it exists, else started (`201`): they must share an
/// active community (`403`) and accept new direct messages (`403`).
async fn start(
    State(state): State<AppState>,
    session: Authenticated,
    Json(input): Json<Start>,
) -> ApiResult<(StatusCode, Json<DirectChannel>)> {
    let me = session.user_id;
    let other = input.user_id;
    if other == me {
        return Err(ApiError::validation([(
            "userId",
            "Cannot message yourself",
        )]));
    }
    let (low, high) = if me < other { (me, other) } else { (other, me) };
    let mut tx = state.db.begin().await?;
    // One conversation per pair: serialize starting it.
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1::text || $2::text, 0))")
        .bind(low)
        .bind(high)
        .execute(&mut *tx)
        .await?;
    let (name, accepts_new): (String, bool) =
        sqlx::query_as("SELECT display_name, accepts_new_dms FROM users WHERE id = $1")
            .bind(other)
            .fetch_optional(&mut *tx)
            .await?
            .ok_or_else(ApiError::not_found)?;
    let existing: Option<Uuid> = sqlx::query_scalar(
        "SELECT channel_id FROM direct_channels WHERE user_low = $1 AND user_high = $2",
    )
    .bind(low)
    .bind(high)
    .fetch_optional(&mut *tx)
    .await?;
    let (id, status) = match existing {
        Some(id) => (id, StatusCode::OK),
        None => {
            if !may_message(&mut tx, me, other).await? {
                return Err(ApiError::new(
                    StatusCode::FORBIDDEN,
                    "no_shared_community",
                    "You can only message people who share a community with you",
                ));
            }
            if !accepts_new {
                return Err(ApiError::new(
                    StatusCode::FORBIDDEN,
                    "direct_messages_closed",
                    "This user does not accept new direct messages",
                ));
            }
            if !allow_start(me) {
                return Err(ApiError::rate_limited());
            }
            let id = Uuid::now_v7();
            sqlx::query(
                "INSERT INTO channels (id, community_id, type, name) VALUES ($1, NULL, 'dm', 'dm')",
            )
            .bind(id)
            .execute(&mut *tx)
            .await?;
            sqlx::query(
                "INSERT INTO direct_channels (channel_id, user_low, user_high) VALUES ($1, $2, $3)",
            )
            .bind(id)
            .bind(low)
            .bind(high)
            .execute(&mut *tx)
            .await?;
            (id, StatusCode::CREATED)
        }
    };
    let mut channel = present(&mut tx, me, vec![(id, other, name)]).await?;
    tx.commit().await?;
    Ok((status, Json(channel.remove(0))))
}

fn allow_start(user: Uuid) -> bool {
    static LIMITER: OnceLock<Mutex<FixedWindow<Uuid>>> = OnceLock::new();
    LIMITER
        .get_or_init(|| Mutex::new(FixedWindow::new(START_LIMIT, START_WINDOW)))
        .lock()
        .is_ok_and(|mut limiter| limiter.hit(user))
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Settings {
    /// Whether people who share a community may start a new conversation.
    accept_new: bool,
}

/// `GET /api/v1/account/direct-messages`.
async fn settings(
    State(state): State<AppState>,
    session: Authenticated,
) -> ApiResult<Json<Settings>> {
    let accept_new = sqlx::query_scalar("SELECT accepts_new_dms FROM users WHERE id = $1")
        .bind(session.user_id)
        .fetch_one(&state.db)
        .await?;
    Ok(Json(Settings { accept_new }))
}

/// `PUT /api/v1/account/direct-messages` `{ acceptNew }`. Existing
/// conversations are unaffected. `204`.
async fn set_settings(
    State(state): State<AppState>,
    session: Authenticated,
    Json(input): Json<Settings>,
) -> ApiResult<StatusCode> {
    sqlx::query("UPDATE users SET accepts_new_dms = $2 WHERE id = $1")
        .bind(session.user_id)
        .bind(input.accept_new)
        .execute(&state.db)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}
