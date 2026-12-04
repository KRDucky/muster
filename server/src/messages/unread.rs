//! Read positions and unread counts.
//!
//! Each member has a read position per channel: the newest message they
//! have read. Messages after it, by others, are unread. Only messages sent
//! since the member (last) joined the community count, so joining or
//! rejoining does not bring a backlog: without a position, counting starts
//! at the join; positions only ever point at messages sent since joining;
//! and leaving the community forgets them.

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

/// What is unread in a channel.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Unread {
    /// Messages, up to `MAX_UNREAD`.
    pub(crate) messages: i64,
    /// Of those, the ones that mention the reader.
    pub(crate) mentions: i64,
}

/// What is unread for `user` in each of `channels` of `community`.
/// Channels with nothing unread are left out.
pub(crate) async fn unread_counts(
    conn: &mut PgConnection,
    user: Uuid,
    community: Uuid,
    channels: &[Uuid],
) -> Result<HashMap<Uuid, Unread>, sqlx::Error> {
    // Only messages sent since joining count: `created_at > joined_at`,
    // both database time, in both branches, since message ids come from
    // the application clock and need not order the same way. With a read
    // position, the range after it on (channel_id, id) is what to scan; the
    // join check is written `IS TRUE` so the planner keeps that index rather
    // than scanning everything since the join on (channel_id, created_at).
    // Without a position, that second index is the range. Leaving forgets
    // positions (migration 0020). Mentions are the reader's mention
    // notifications for messages after the position; leaving drops those
    // too (migration 0021).
    let rows: Vec<(Uuid, i64, i64)> = sqlx::query_as(
        "SELECT c.id,
                (SELECT count(*) FROM (
                    (SELECT 1 FROM messages m
                     WHERE r.last_read_id IS NOT NULL
                       AND m.channel_id = c.id AND m.id > r.last_read_id
                       AND (m.created_at > j.joined_at) IS TRUE
                       AND m.author_id IS DISTINCT FROM $1
                     LIMIT $4)
                    UNION ALL
                    (SELECT 1 FROM messages m
                     WHERE r.last_read_id IS NULL
                       AND m.channel_id = c.id AND m.created_at > j.joined_at
                       AND m.author_id IS DISTINCT FROM $1
                     ORDER BY m.created_at DESC LIMIT $4)) x),
                (SELECT count(*) FROM notifications n
                 WHERE n.user_id = $1 AND n.channel_id = c.id AND n.kind = 'mention'
                   AND (r.last_read_id IS NULL OR n.message_id > r.last_read_id))
         FROM unnest($3::uuid[]) AS c(id)
         CROSS JOIN (
             SELECT joined_at FROM community_members
             WHERE community_id = $2 AND user_id = $1) j
         LEFT JOIN channel_reads r ON r.channel_id = c.id AND r.user_id = $1",
    )
    .bind(user)
    .bind(community)
    .bind(channels)
    .bind(MAX_UNREAD)
    .fetch_all(conn)
    .await?;
    Ok(rows
        .into_iter()
        .filter(|(_, messages, mentions)| *messages > 0 || *mentions > 0)
        .map(|(channel, messages, mentions)| (channel, Unread { messages, mentions }))
        .collect())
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
    // Messages from before the caller joined are never positions: they are
    // not unread anyway, and positions are compared by id only.
    let target: Option<Uuid> = match input.message_id {
        Some(message) => {
            let since_joining: Option<bool> = sqlx::query_scalar(
                "SELECT m.created_at > cm.joined_at
                 FROM messages m
                 JOIN community_members cm ON cm.community_id = $3 AND cm.user_id = $4
                 WHERE m.id = $1 AND m.channel_id = $2",
            )
            .bind(message)
            .bind(id)
            .bind(community)
            .bind(session.user_id)
            .fetch_optional(&mut *tx)
            .await?;
            match since_joining {
                None => {
                    return Err(ApiError::validation([(
                        "messageId",
                        "Must be a message in this channel",
                    )]));
                }
                Some(since_joining) => since_joining.then_some(message),
            }
        }
        None => {
            sqlx::query_scalar(
                "SELECT m.id FROM messages m
                 JOIN community_members cm ON cm.community_id = $2 AND cm.user_id = $3
                 WHERE m.channel_id = $1 AND m.created_at > cm.joined_at
                 ORDER BY m.id DESC LIMIT 1",
            )
            .bind(id)
            .bind(community)
            .bind(session.user_id)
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
