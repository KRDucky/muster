//! Voice moderation: server mute, deafen, move and disconnect.
//!
//! Each needs `voice.moderate` in the channel the member is in (in the
//! community when they are not in voice), and a rank above theirs, as
//! kicking does. Moving also needs `voice.moderate` in the destination,
//! and the member must be able to join it themselves.
//!
//! Mute and deafen are enforced by routing, not by the member's client: a
//! muted member's microphone reaches nobody (whispers and nets included)
//! and a deafened member is subscribed to nothing. They stay set across
//! leaving and rejoining voice until a moderator clears them.

use axum::{
    Router,
    extract::State,
    http::StatusCode,
    routing::{patch, post},
};
use serde::{Deserialize, Serialize};
use sqlx::PgConnection;
use uuid::Uuid;

use super::states::{self, VoiceState, with_moderation};
use crate::{
    AppState,
    api::{ApiError, ApiResult, Json, Path},
    auth::Authenticated,
    communities::{members::require_actionable, record},
    permissions::{self, Need, Permission, Scope},
};

pub(super) fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/api/v1/voice/communities/{id}/members/{user_id}",
            patch(update),
        )
        .route(
            "/api/v1/voice/communities/{id}/members/{user_id}/move",
            post(move_member),
        )
        .route(
            "/api/v1/voice/communities/{id}/members/{user_id}/disconnect",
            post(disconnect),
        )
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct UpdateRequest {
    muted: Option<bool>,
    deafened: Option<bool>,
}

#[derive(Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
struct Moderation {
    user_id: Uuid,
    muted: bool,
    deafened: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct MoveRequest {
    channel_id: Uuid,
}

/// Where `user` is in voice in `community`, with their mute and deafen.
async fn located(
    conn: &mut PgConnection,
    community: Uuid,
    user: Uuid,
) -> sqlx::Result<Option<VoiceState>> {
    sqlx::query_as(concat!(
        "WITH v AS (SELECT * FROM voice_states WHERE user_id = $1 AND community_id = $2) ",
        with_moderation!("v")
    ))
    .bind(user)
    .bind(community)
    .fetch_optional(conn)
    .await
}

/// Requires `actor` to hold `voice.moderate` where `target` is in voice
/// (in the community when they are not) and to outrank them (or be them).
/// Returns where `target` is, as of holding the community lock.
///
/// Where they are is read before authorization, which takes the lock, and
/// again after: joins wait on that lock, so the second read holds for the
/// rest of the transaction. If they moved in between, the check was for
/// the wrong channel, and the caller is told to try again.
async fn authorize(
    conn: &mut PgConnection,
    community: Uuid,
    actor: Uuid,
    target: Uuid,
) -> ApiResult<Option<VoiceState>> {
    let seen = located(conn, community, target).await?;
    let scope = seen
        .as_ref()
        .map_or(Scope::Community, |voice| Scope::Channel(voice.channel_id));
    let me = permissions::check_in(
        conn,
        community,
        actor,
        scope,
        Need::Permission(Permission::VoiceModerate),
    )
    .await?;
    require_actionable(conn, &me, target).await?;
    let now = located(conn, community, target).await?;
    let place = |voice: &Option<VoiceState>| voice.as_ref().map(|v| (v.channel_id, v.joined_at));
    if place(&now) != place(&seen) {
        return Err(ApiError::conflict("They moved meanwhile; try again"));
    }
    Ok(now)
}

/// `PATCH /api/v1/voice/communities/{id}/members/{user_id}
/// { muted?, deafened? }`: sets a member's server mute and deafen.
async fn update(
    State(state): State<AppState>,
    session: Authenticated,
    Path((id, target)): Path<(Uuid, Uuid)>,
    Json(input): Json<UpdateRequest>,
) -> ApiResult<Json<Moderation>> {
    if input.muted.is_none() && input.deafened.is_none() {
        return Err(ApiError::invalid_request("Set muted or deafened"));
    }
    let mut tx = state.db.begin().await?;
    authorize(&mut tx, id, session.user_id, target).await?;
    let set: Moderation = sqlx::query_as(
        "INSERT INTO voice_moderation (community_id, user_id, muted, deafened)
         VALUES ($1, $2, coalesce($3, false), coalesce($4, false))
         ON CONFLICT (community_id, user_id) DO UPDATE
         SET muted = coalesce($3, voice_moderation.muted),
             deafened = coalesce($4, voice_moderation.deafened)
         RETURNING user_id, muted, deafened",
    )
    .bind(id)
    .bind(target)
    .bind(input.muted)
    .bind(input.deafened)
    .fetch_one(&mut *tx)
    .await?;
    for (given, on, off) in [
        (input.muted, "voice.mute", "voice.unmute"),
        (input.deafened, "voice.deafen", "voice.undeafen"),
    ] {
        if let Some(given) = given {
            let action = if given { on } else { off };
            record(&mut tx, id, session.user_id, action, Some(target)).await?;
        }
    }
    tx.commit().await?;
    if let Some(server) = &state.voice
        && set.muted
    {
        server.end_transmission(id, target).await;
    }
    // Re-read: they may have moved or left since.
    let mut conn = state.db.acquire().await?;
    if let Some(now) = located(&mut conn, id, target).await? {
        states::announce(&state, "voice.updated", &now).await;
    }
    super::routing::resync(&state, id);
    Ok(Json(set))
}

/// `POST /api/v1/voice/communities/{id}/members/{user_id}/move
/// { channelId }`: moves a member in voice to another voice channel.
async fn move_member(
    State(state): State<AppState>,
    session: Authenticated,
    Path((id, target)): Path<(Uuid, Uuid)>,
    Json(input): Json<MoveRequest>,
) -> ApiResult<Json<VoiceState>> {
    let mut tx = state.db.begin().await?;
    let seen = authorize(&mut tx, id, session.user_id, target).await?;
    let Some(seen) = seen else {
        return Err(ApiError::conflict("They are not in a voice channel"));
    };
    let destination: Option<(String, bool)> =
        sqlx::query_as("SELECT type, archived FROM channels WHERE community_id = $1 AND id = $2")
            .bind(id)
            .bind(input.channel_id)
            .fetch_optional(&mut *tx)
            .await?;
    let Some((kind, archived)) = destination else {
        return Err(ApiError::not_found());
    };
    // Unviewable destinations are 404 here, before their type is revealed.
    permissions::check_in(
        &mut tx,
        id,
        session.user_id,
        Scope::Channel(input.channel_id),
        Need::Permission(Permission::VoiceModerate),
    )
    .await?;
    if kind != "voice" && kind != "stream" {
        return Err(ApiError::invalid_request(
            "Members can only be moved to voice and stream channels",
        ));
    }
    if archived {
        return Err(ApiError::channel_archived());
    }
    if input.channel_id == seen.channel_id {
        return Ok(Json(seen));
    }
    match permissions::check_in_shared(
        &mut tx,
        id,
        target,
        Scope::Channel(input.channel_id),
        Need::Permission(Permission::VoiceConnect),
    )
    .await
    {
        Ok(_) => {}
        Err(error) if error.status().is_client_error() => {
            return Err(ApiError::conflict("They cannot join that channel"));
        }
        Err(error) => return Err(error),
    }
    let moved: Option<VoiceState> = sqlx::query_as(concat!(
        "WITH v AS (UPDATE voice_states SET channel_id = $3, joined_at = now()
                    WHERE user_id = $1 AND channel_id = $2 AND joined_at = $4 RETURNING *) ",
        with_moderation!("v")
    ))
    .bind(target)
    .bind(seen.channel_id)
    .bind(input.channel_id)
    .bind(seen.joined_at)
    .fetch_optional(&mut *tx)
    .await?;
    let Some(moved) = moved else {
        return Err(ApiError::conflict("They moved meanwhile; try again"));
    };
    record(&mut tx, id, session.user_id, "voice.move", Some(target)).await?;
    tx.commit().await?;
    // A move ends any whisper or broadcast, as joining does.
    if let Some(server) = &state.voice {
        server.end_transmission(id, target).await;
    }
    states::announce(&state, "voice.left", &seen).await;
    states::announce(&state, "voice.joined", &moved).await;
    super::routing::resync(&state, id);
    Ok(Json(moved))
}

/// `POST /api/v1/voice/communities/{id}/members/{user_id}/disconnect`:
/// takes a member out of their voice channel. `204`, also when they were
/// not in one.
async fn disconnect(
    State(state): State<AppState>,
    session: Authenticated,
    Path((id, target)): Path<(Uuid, Uuid)>,
) -> ApiResult<StatusCode> {
    let mut tx = state.db.begin().await?;
    let seen = authorize(&mut tx, id, session.user_id, target).await?;
    let Some(seen) = seen else {
        return Ok(StatusCode::NO_CONTENT);
    };
    let gone = sqlx::query(
        "DELETE FROM voice_states WHERE user_id = $1 AND channel_id = $2 AND joined_at = $3",
    )
    .bind(target)
    .bind(seen.channel_id)
    .bind(seen.joined_at)
    .execute(&mut *tx)
    .await?
    .rows_affected()
        > 0;
    if !gone {
        return Err(ApiError::conflict("They moved meanwhile; try again"));
    }
    record(
        &mut tx,
        id,
        session.user_id,
        "voice.disconnect",
        Some(target),
    )
    .await?;
    tx.commit().await?;
    if let Some(server) = &state.voice {
        server.end_transmission(id, target).await;
    }
    states::announce(&state, "voice.left", &seen).await;
    super::routing::resync(&state, id);
    Ok(StatusCode::NO_CONTENT)
}
