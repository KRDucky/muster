//! Read positions and unread counts.
//!
//! Each member has a read position per channel: the newest message they
//! have read. Messages after it, by others, are unread. Without a position,
//! messages sent since the member joined the community are unread, so
//! joining does not bring a backlog of old messages.

use std::collections::HashMap;

use axum::{
    extract::{Path, State},
    http::StatusCode,
};
use serde::Deserialize;
use serde_json::json;
use sqlx::PgConnection;
use uuid::Uuid;

use crate::{
    AppState,
    api::{ApiError, ApiResult, Json},
    auth::Authenticated,
    permissions::{self, Need, Scope},
};

/// Counts stop here: clients show "999+".
pub(crate) const MAX_UNREAD: i64 = 1000;

/// Unread messages for `user` in each of `channels` of `community`, up to
/// `MAX_UNREAD`. Channels without unread messages are left out.
pub(crate) async fn unread_counts(
    conn: &mut PgConnection,
    user: Uuid,
    community: Uuid,
    channels: &[Uuid],
) -> Result<HashMap<Uuid, i64>, sqlx::Error> {
    // Without a read position, "sent since joining" compares `created_at`
    // with `joined_at`, both from the database clock. `floor`, the smallest
    // UUIDv7 of a minute before joining, only narrows the index range: ids
    // come from the application clock, which may differ slightly.
    let rows: Vec<(Uuid, i64)> = sqlx::query_as(
        "SELECT c.id,
                (SELECT count(*) FROM (
                    SELECT 1 FROM messages m
                    WHERE m.channel_id = c.id
                      AND m.id > coalesce(r.last_read_id, j.floor)
                      AND (r.last_read_id IS NOT NULL OR m.created_at > j.joined_at)
                      AND m.author_id IS DISTINCT FROM $1
                    LIMIT $4) x)
         FROM unnest($3::uuid[]) AS c(id)
         CROSS JOIN (
             SELECT joined_at,
                    (lpad(to_hex(floor(extract(epoch FROM joined_at - interval '1 minute')
                                       * 1000)::bigint), 12, '0')
                     || repeat('0', 20))::uuid AS floor
             FROM community_members WHERE community_id = $2 AND user_id = $1) j
         LEFT JOIN channel_reads r ON r.channel_id = c.id AND r.user_id = $1",
    )
    .bind(user)
    .bind(community)
    .bind(channels)
    .bind(MAX_UNREAD)
    .fetch_all(conn)
    .await?;
    Ok(rows.into_iter().filter(|(_, count)| *count > 0).collect())
}

/// Moves `user`'s read position in `channel` forward to `message`; never
/// back. Returns whether it moved.
pub(super) async fn advance(
    conn: &mut PgConnection,
    user: Uuid,
    channel: Uuid,
    message: Uuid,
) -> Result<bool, sqlx::Error> {
    let moved = sqlx::query(
        "INSERT INTO channel_reads (user_id, channel_id, last_read_id) VALUES ($1, $2, $3)
         ON CONFLICT (user_id, channel_id) DO UPDATE SET last_read_id = EXCLUDED.last_read_id
         WHERE channel_reads.last_read_id < EXCLUDED.last_read_id",
    )
    .bind(user)
    .bind(channel)
    .bind(message)
    .execute(conn)
    .await?
    .rows_affected();
    Ok(moved > 0)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct MarkRead {
    message_id: Option<Uuid>,
}

/// `POST /api/v1/channels/{id}/read` `{ messageId? }`: marks the channel
/// read up to `messageId`, or up to its newest message. Positions only move
/// forward. The caller's other connections get `channel.read`.
pub(super) async fn mark_read(
    State(state): State<AppState>,
    session: Authenticated,
    Path(id): Path<Uuid>,
    Json(input): Json<MarkRead>,
) -> ApiResult<StatusCode> {
    let mut tx = state.db.begin().await?;
    let community: Uuid = sqlx::query_scalar("SELECT community_id FROM channels WHERE id = $1")
        .bind(id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(ApiError::not_found)?;
    permissions::check_in_shared(
        &mut tx,
        community,
        session.user_id,
        Scope::Channel(id),
        Need::View,
    )
    .await?;
    let target: Option<Uuid> = match input.message_id {
        Some(message) => {
            let here: bool = sqlx::query_scalar(
                "SELECT EXISTS (SELECT 1 FROM messages WHERE id = $1 AND channel_id = $2)",
            )
            .bind(message)
            .bind(id)
            .fetch_one(&mut *tx)
            .await?;
            if !here {
                return Err(ApiError::validation([(
                    "messageId",
                    "Must be a message in this channel",
                )]));
            }
            Some(message)
        }
        None => {
            sqlx::query_scalar(
                "SELECT id FROM messages WHERE channel_id = $1 ORDER BY id DESC LIMIT 1",
            )
            .bind(id)
            .fetch_optional(&mut *tx)
            .await?
        }
    };
    let moved = match target {
        Some(message) => advance(&mut tx, session.user_id, id, message).await?,
        None => false,
    };
    tx.commit().await?;
    if let (true, Some(message)) = (moved, target) {
        state.realtime.send(
            &[session.user_id],
            &json!({ "type": "channel.read", "channelId": id, "lastReadId": message }),
        );
    }
    Ok(StatusCode::NO_CONTENT)
}
