//! Voice channels: who is in which. A member joins a voice channel after
//! connecting to the community's voice room (`POST /voice/connect`); joining
//! another channel, in any community, moves them. Members who can view a
//! channel see who joins and leaves it, over the realtime socket.
//!
//! The rows are kept honest by `rooms::reconcile`: anyone no longer in their
//! community's voice room is taken out of their channel, a short grace
//! after joining so a client can finish connecting.

use std::time::Duration;

use axum::{
    Router,
    extract::State,
    http::StatusCode,
    routing::{get, post},
};
use serde::Serialize;
use serde_json::json;
use sqlx::PgConnection;
use time::OffsetDateTime;
use uuid::Uuid;

use crate::{
    AppState,
    api::{ApiError, ApiResult, Json, Path},
    auth::Authenticated,
    permissions::{self, Need, Permission, Scope},
    rate_limit::Limiter,
};

/// Selects a voice state from the row set `$v` with its mute and deafen.
macro_rules! with_moderation {
    ($v:literal) => {
        concat!(
            "SELECT ",
            $v,
            ".user_id, ",
            $v,
            ".community_id, ",
            $v,
            ".channel_id, ",
            $v,
            ".joined_at, coalesce(m.muted, false) AS muted, ",
            "coalesce(m.deafened, false) AS deafened FROM ",
            $v,
            " LEFT JOIN voice_moderation m ON m.community_id = ",
            $v,
            ".community_id AND m.user_id = ",
            $v,
            ".user_id"
        )
    };
}
pub(super) use with_moderation;

/// Joins and leaves one account may make per `WINDOW`.
const LIMIT: u32 = 20;
const WINDOW: Duration = Duration::from_secs(60);

pub(super) fn router() -> Router<AppState> {
    Router::new()
        .route("/api/v1/voice/channels/{id}/join", post(join))
        .route("/api/v1/voice/leave", post(leave))
        .route("/api/v1/voice/communities/{id}/states", get(list))
}

/// One account in one voice channel.
#[derive(Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub(super) struct VoiceState {
    pub(super) user_id: Uuid,
    pub(super) community_id: Uuid,
    pub(super) channel_id: Uuid,
    #[serde(with = "time::serde::rfc3339")]
    pub(super) joined_at: OffsetDateTime,
    /// Server-muted or deafened by a moderator (`moderation`). Read only
    /// where the query selects them; `false` elsewhere.
    #[sqlx(default)]
    pub(super) muted: bool,
    #[sqlx(default)]
    pub(super) deafened: bool,
    /// What the caller may send in the channel; only in the join response.
    #[sqlx(skip)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) audio: Option<super::quality::Limit>,
}

fn limited(user: Uuid) -> ApiResult<()> {
    static CALLS: Limiter<Uuid> = Limiter::new(LIMIT, WINDOW);
    let allowed = CALLS.hit(user);
    if allowed {
        Ok(())
    } else {
        Err(ApiError::rate_limited())
    }
}

/// `POST /api/v1/voice/channels/{id}/join`: puts the caller in a voice
/// channel they can view, leaving any other. Needs `voice.connect`.
async fn join(
    State(state): State<AppState>,
    session: Authenticated,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<VoiceState>> {
    if state.voice.is_none() {
        return Err(super::voice_unavailable());
    }
    limited(session.user_id)?;
    join_channel(&state, session.user_id, id).await.map(Json)
}

/// Puts `user` in voice channel `id`, moving them from wherever they were.
pub(super) async fn join_channel(state: &AppState, user: Uuid, id: Uuid) -> ApiResult<VoiceState> {
    if state.voice.is_none() {
        return Err(super::voice_unavailable());
    }
    let mut tx = state.db.begin().await?;
    let channel: Option<(Uuid, String, bool, String, Option<String>)> = sqlx::query_as(
        "SELECT ch.community_id, ch.type, ch.archived, c.voice_quality, ch.voice_quality
         FROM channels ch JOIN communities c ON c.id = ch.community_id WHERE ch.id = $1",
    )
    .bind(id)
    .fetch_optional(&mut *tx)
    .await?;
    let Some((community, kind, archived, community_quality, channel_quality)) = channel else {
        return Err(ApiError::not_found());
    };
    use super::quality::{Preset, effective};
    // The columns hold only preset ids (CHECK), so parsing cannot fail.
    let audio = effective(
        Preset::parse(&community_quality).unwrap_or(Preset::Standard),
        channel_quality.as_deref().and_then(Preset::parse),
        state.max_audio_kbps,
    );
    // Unviewable channels are 404 here, before their type is revealed.
    permissions::check_in_shared(
        &mut tx,
        community,
        user,
        Scope::Channel(id),
        Need::Permission(Permission::VoiceConnect),
    )
    .await?;
    // A stream channel is joined to watch it (`routing`).
    if kind != "voice" && kind != "stream" {
        return Err(ApiError::invalid_request(
            "Only voice and stream channels can be joined",
        ));
    }
    if archived {
        return Err(ApiError::channel_archived());
    }
    let previous = remove(&mut tx, user).await?;
    let joined: VoiceState = sqlx::query_as(concat!(
        "WITH v AS (INSERT INTO voice_states (user_id, community_id, channel_id)
                    VALUES ($1, $2, $3) RETURNING *) ",
        with_moderation!("v")
    ))
    .bind(user)
    .bind(community)
    .bind(id)
    .fetch_one(&mut *tx)
    .await?;
    crate::pause::point_in("voice.join.commit", user).await;
    tx.commit().await?;
    // Moving ends any whisper or broadcast: it was for where they were.
    // After the commit, so a start that read the old channel is ended here,
    // and one that runs later reads the new one.
    let ended = match &state.voice {
        Some(server) => server.end_transmission(user).await,
        None => Vec::new(),
    };
    if let Some(previous) = &previous {
        announce(state, "voice.left", previous).await;
        if previous.community_id != community {
            super::routing::resync(state, previous.community_id);
        }
    }
    announce(state, "voice.joined", &joined).await;
    super::routing::resync(state, community);
    for ended in ended {
        if ended != community
            && previous
                .as_ref()
                .is_none_or(|previous| previous.community_id != ended)
        {
            super::routing::resync(state, ended);
        }
    }
    Ok(VoiceState {
        audio: Some(audio),
        ..joined
    })
}

/// `POST /api/v1/voice/leave`: takes the caller out of their voice channel.
/// `204` whether or not they were in one.
async fn leave(State(state): State<AppState>, session: Authenticated) -> ApiResult<StatusCode> {
    limited(session.user_id)?;
    let mut conn = state.db.acquire().await?;
    let previous = remove(&mut conn, session.user_id).await?;
    // After the removal, as for a move (`join_channel`).
    let ended = match &state.voice {
        Some(server) => server.end_transmission(session.user_id).await,
        None => Vec::new(),
    };
    if let Some(previous) = &previous {
        announce(&state, "voice.left", previous).await;
        super::routing::resync(&state, previous.community_id);
    }
    for ended in ended {
        if previous
            .as_ref()
            .is_none_or(|previous| previous.community_id != ended)
        {
            super::routing::resync(&state, ended);
        }
    }
    Ok(StatusCode::NO_CONTENT)
}

/// `GET /api/v1/voice/communities/{id}/states`: who is in the voice
/// channels of a community that the caller can view.
async fn list(
    State(state): State<AppState>,
    session: Authenticated,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<serde_json::Value>> {
    let mut conn = state.db.acquire().await?;
    let member =
        permissions::check_in_shared(&mut conn, id, session.user_id, Scope::Community, Need::View)
            .await?;
    #[derive(sqlx::FromRow)]
    struct Row {
        user_id: Uuid,
        channel_id: Uuid,
        joined_at: OffsetDateTime,
        muted: bool,
        deafened: bool,
        group_id: Option<Uuid>,
        category_id: Option<Uuid>,
    }
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT v.user_id, v.channel_id, v.joined_at, ch.group_id, ch.category_id,
                coalesce(m.muted, false) AS muted, coalesce(m.deafened, false) AS deafened
         FROM voice_states v JOIN channels ch ON ch.id = v.channel_id
         LEFT JOIN voice_moderation m
           ON m.community_id = v.community_id AND m.user_id = v.user_id
         WHERE v.community_id = $1 ORDER BY v.joined_at, v.user_id",
    )
    .bind(id)
    .fetch_all(&mut *conn)
    .await?;
    let items: Vec<VoiceState> = rows
        .into_iter()
        .filter(|row| {
            member
                .in_channel(row.group_id, row.category_id, row.channel_id)
                .contains(&Permission::ChannelsView)
        })
        .map(|row| VoiceState {
            user_id: row.user_id,
            community_id: id,
            channel_id: row.channel_id,
            joined_at: row.joined_at,
            muted: row.muted,
            deafened: row.deafened,
            audio: None,
        })
        .collect();
    Ok(Json(json!({ "items": items })))
}

/// Deletes `user`'s voice state, returning it if there was one.
async fn remove(conn: &mut PgConnection, user: Uuid) -> sqlx::Result<Option<VoiceState>> {
    sqlx::query_as(
        "DELETE FROM voice_states WHERE user_id = $1
         RETURNING user_id, community_id, channel_id, joined_at",
    )
    .bind(user)
    .fetch_optional(conn)
    .await
}

/// Everyone in a voice channel of `community`.
pub(super) async fn in_community(
    state: &AppState,
    community: Uuid,
) -> sqlx::Result<Vec<VoiceState>> {
    sqlx::query_as(
        "SELECT user_id, community_id, channel_id, joined_at FROM voice_states
         WHERE community_id = $1",
    )
    .bind(community)
    .fetch_all(&state.db)
    .await
}

/// Everyone who joined their voice channel more than `grace` ago.
pub(super) async fn joined_before(
    state: &AppState,
    grace: Duration,
) -> sqlx::Result<Vec<VoiceState>> {
    sqlx::query_as(
        "SELECT user_id, community_id, channel_id, joined_at FROM voice_states
         WHERE joined_at < now() - make_interval(secs => $1)",
    )
    .bind(grace.as_secs_f64())
    .fetch_all(&state.db)
    .await
}

/// Takes `seen` out of its channel and tells the channel's viewers, unless
/// the account has joined again since: that newer row stays. Returns
/// whether it was taken out.
pub(super) async fn take_out(state: &AppState, seen: &VoiceState) -> sqlx::Result<bool> {
    let gone: Option<VoiceState> = sqlx::query_as(
        "DELETE FROM voice_states WHERE user_id = $1 AND channel_id = $2 AND joined_at = $3
         RETURNING user_id, community_id, channel_id, joined_at",
    )
    .bind(seen.user_id)
    .bind(seen.channel_id)
    .bind(seen.joined_at)
    .fetch_optional(&state.db)
    .await?;
    if let Some(gone) = &gone {
        announce(state, "voice.left", gone).await;
    }
    Ok(gone.is_some())
}

/// Sends `kind` about `voice` to the connected members who can view its
/// channel. Joins and updates carry mute and deafen; leaves do not.
pub(super) async fn announce(state: &AppState, kind: &str, voice: &VoiceState) {
    let connected = state.realtime.connected_users();
    if connected.is_empty() {
        return;
    }
    let viewers = match state.db.acquire().await {
        Ok(mut conn) => {
            permissions::channel_viewers(
                &mut conn,
                voice.community_id,
                voice.channel_id,
                &connected,
            )
            .await
        }
        Err(error) => Err(error),
    };
    match viewers {
        Ok(viewers) => {
            let mut event = json!({
                "type": kind,
                "communityId": voice.community_id,
                "channelId": voice.channel_id,
                "userId": voice.user_id,
            });
            if kind != "voice.left" {
                event["muted"] = voice.muted.into();
                event["deafened"] = voice.deafened.into();
            }
            state.realtime.send(&viewers, &event)
        }
        Err(error) => tracing::warn!(%error, "voice event delivery failed"),
    }
}
