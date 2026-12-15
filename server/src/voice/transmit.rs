//! Transmitting to someone other than your own channel: whispers and
//! commander broadcasts, on a held key.
//!
//! `POST /api/v1/voice/transmit { target }` sends the caller's microphone
//! to the target instead of their channel, until `DELETE
//! /api/v1/voice/transmit`, a move or leave, or `MAX_HOLD` without being
//! renewed (posting again renews it). Targets:
//!
//! - `{ type: "user", userId }`: one person, wherever they are in voice.
//! - `{ type: "channel", channelId }` and `{ type: "channels", channelIds }`:
//!   everyone in those voice channels (up to `MAX_CHANNELS`), which the
//!   speaker must be able to view.
//! - `{ type: "role", roleId }`: everyone in voice holding the role.
//! - `{ type: "broadcast", groupId }`: everyone in the voice channels of a
//!   channel group (commander broadcast).
//! - `{ type: "net", netId }`: everyone monitoring a radio net (`nets`).
//!
//! A net needs `net.transmit` on the net. The first four need
//! `voice.whisper`, a broadcast `voice.broadcast`, both in the channel the
//! speaker is in, so a Command channel can grant them
//! and a squad channel not. While transmitting, the speaker's own channel
//! does not hear them (a whisper is private). Everything is checked again
//! on every routing pass: a speaker who loses the right, or a target that
//! disappears, ends the transmission.
//!
//! Transmissions are for voice channels (squads, radio nets), never stream
//! channels: nobody in a stream channel may transmit (`409`, and moving
//! into one ends a transmission), and nobody in one hears a transmission.

use std::{
    collections::{HashMap, HashSet},
    time::{Duration, Instant},
};

use anyhow::Result;
use axum::{Router, extract::State, http::StatusCode, routing::post};
use futures_util::FutureExt;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::routing::allowed;
use crate::{
    AppState,
    api::{ApiError, ApiResult, Json},
    auth::Authenticated,
    permissions::Permission,
    rate_limit::Limiter,
};

/// How long a transmission lasts without being renewed.
const MAX_HOLD: Duration = Duration::from_secs(10 * 60);

/// Most channels one transmission may target.
const MAX_CHANNELS: usize = 20;

/// Starts and ends one account may make per minute: push-to-talk is busy.
const LIMIT: u32 = 240;

/// Who a transmission is for.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(tag = "type", rename_all = "camelCase", deny_unknown_fields)]
pub(super) enum Target {
    #[serde(rename_all = "camelCase")]
    User { user_id: Uuid },
    #[serde(rename_all = "camelCase")]
    Channel { channel_id: Uuid },
    #[serde(rename_all = "camelCase")]
    Channels { channel_ids: Vec<Uuid> },
    #[serde(rename_all = "camelCase")]
    Role { role_id: Uuid },
    #[serde(rename_all = "camelCase")]
    Broadcast { group_id: Uuid },
    #[serde(rename_all = "camelCase")]
    Net { net_id: Uuid },
}

/// A transmission in progress, kept by its community's routing task
/// (`routing::Routes`). In memory: a restart ends it, as releasing the key
/// would.
pub(super) struct Transmission {
    target: Target,
    until: Instant,
}

impl super::routing::Routes {
    /// Forgets transmissions not renewed within `MAX_HOLD`.
    pub(super) fn expire(&mut self) {
        let now = Instant::now();
        self.transmissions.retain(|_, held| held.until > now);
    }

    /// `speaker`'s transmission, if one is in progress.
    pub(super) fn current(&self, speaker: Uuid) -> Option<Target> {
        self.transmissions
            .get(&speaker)
            .map(|held| held.target.clone())
    }

    /// Ends `speaker`'s transmission: `true` if there was one.
    pub(super) fn end(&mut self, speaker: Uuid) -> bool {
        self.transmissions.remove(&speaker).is_some()
    }

    fn start(&mut self, speaker: Uuid, target: Target) {
        self.transmissions.insert(
            speaker,
            Transmission {
                target,
                until: Instant::now() + MAX_HOLD,
            },
        );
    }
}

/// Starts (or renews) `speaker`'s transmission in `community`'s routing
/// task, which then routes the community again. Queued, not awaited, so a
/// pass stuck on the community's media never holds up a request.
pub(super) fn start_transmission(
    state: &AppState,
    community: Uuid,
    speaker: Uuid,
    target: Target,
) -> ApiResult<()> {
    let Some(server) = &state.voice else {
        return Ok(());
    };
    let state = state.clone();
    server
        .routes
        .tell(community, move |routes| {
            async move {
                routes.start(speaker, target);
                super::routing::resync(&state, community);
            }
            .boxed()
        })
        .map_err(|_| ApiError::unavailable("Voice is busy, try again"))
}

/// Ends `speaker`'s transmission in `community`, where they were in voice,
/// and routes the community again if there was one. Queued, not awaited,
/// as `start_transmission`; a full mailbox is logged, and the transmission
/// lasts until the speaker is muted, it is no longer allowed, or `MAX_HOLD`.
pub(super) fn end_transmission(state: &AppState, community: Uuid, speaker: Uuid) {
    let Some(server) = &state.voice else {
        return;
    };
    let state = state.clone();
    let queued = server.routes.tell(community, move |routes| {
        async move {
            if routes.end(speaker) {
                super::routing::resync(&state, community);
            }
        }
        .boxed()
    });
    if let Err(refused) = queued {
        tracing::warn!(%community, ?refused, "ending a transmission was refused");
    }
}

pub(super) fn router() -> Router<AppState> {
    Router::new().route("/api/v1/voice/transmit", post(start).delete(stop))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StartRequest {
    target: Target,
}

fn limited(user: Uuid) -> ApiResult<()> {
    static CALLS: Limiter<Uuid> = Limiter::new(LIMIT, Duration::from_secs(60));
    let allowed = CALLS.hit(user);
    if allowed {
        Ok(())
    } else {
        Err(ApiError::rate_limited())
    }
}

/// `POST /api/v1/voice/transmit`: starts (or renews) transmitting to a
/// target instead of the caller's channel. `204`.
async fn start(
    State(state): State<AppState>,
    session: Authenticated,
    Json(input): Json<StartRequest>,
) -> ApiResult<StatusCode> {
    if state.voice.is_none() {
        return Err(super::voice_unavailable());
    }
    limited(session.user_id)?;
    if let Target::Channels { channel_ids } = &input.target
        && (channel_ids.is_empty() || channel_ids.len() > MAX_CHANNELS)
    {
        return Err(ApiError::invalid_request(
            "Target between 1 and 20 channels",
        ));
    }
    let where_: Option<(Uuid, Uuid)> =
        sqlx::query_as("SELECT community_id, channel_id FROM voice_states WHERE user_id = $1")
            .bind(session.user_id)
            .fetch_optional(&state.db)
            .await?;
    let Some((community, channel)) = where_ else {
        return Err(ApiError::conflict("Join a voice channel first"));
    };
    let muted: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM voice_moderation
         WHERE community_id = $1 AND user_id = $2 AND muted)",
    )
    .bind(community)
    .bind(session.user_id)
    .fetch_one(&state.db)
    .await?;
    if muted {
        return Err(ApiError::conflict("A moderator has muted you"));
    }
    match check(&state, community, session.user_id, channel, &input.target).await {
        Ok(Checked::Allowed) => {}
        Ok(Checked::NotHere) => {
            return Err(ApiError::conflict(
                "Whispers and transmissions are for voice channels, not stream channels",
            ));
        }
        Ok(Checked::Forbidden) => return Err(ApiError::forbidden()),
        Ok(Checked::NotFound) => return Err(ApiError::not_found()),
        Err(error) => return Err(ApiError::internal(error)),
    }
    start_transmission(&state, community, session.user_id, input.target)?;
    Ok(StatusCode::NO_CONTENT)
}

/// `DELETE /api/v1/voice/transmit`: back to the caller's own channel.
/// `204`, also when not transmitting.
async fn stop(State(state): State<AppState>, session: Authenticated) -> ApiResult<StatusCode> {
    if state.voice.is_none() {
        return Err(super::voice_unavailable());
    }
    limited(session.user_id)?;
    // A transmission is held where its speaker is in voice: a move or
    // leave ended it elsewhere.
    let community: Option<Uuid> =
        sqlx::query_scalar("SELECT community_id FROM voice_states WHERE user_id = $1")
            .bind(session.user_id)
            .fetch_optional(&state.db)
            .await?;
    if let Some(community) = community {
        end_transmission(&state, community, session.user_id);
    }
    Ok(StatusCode::NO_CONTENT)
}

/// Whether a speaker in `channel` may transmit to `target`.
pub(super) enum Checked {
    Allowed,
    /// Lacks `voice.whisper` or `voice.broadcast` where they are.
    Forbidden,
    /// The target does not exist in this community, or is out of sight.
    NotFound,
    /// The speaker is in a stream channel, where nobody transmits.
    NotHere,
}

pub(super) async fn check(
    state: &AppState,
    community: Uuid,
    speaker: Uuid,
    channel: Uuid,
    target: &Target,
) -> Result<Checked> {
    if in_stream_channel(state, channel).await? {
        return Ok(Checked::NotHere);
    }
    // A net is entered with `net.transmit` on the net itself, wherever the
    // speaker sits; it must be a net of this community they can view.
    if let Target::Net { net_id } = target {
        let net: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM channels
             WHERE community_id = $1 AND id = $2 AND type = 'net')",
        )
        .bind(community)
        .bind(net_id)
        .fetch_one(&state.db)
        .await?;
        if !net || !allowed(state, community, speaker, *net_id, Permission::ChannelsView).await? {
            return Ok(Checked::NotFound);
        }
        return Ok(
            if allowed(state, community, speaker, *net_id, Permission::NetTransmit).await? {
                Checked::Allowed
            } else {
                Checked::Forbidden
            },
        );
    }
    let needed = match target {
        Target::Broadcast { .. } => Permission::VoiceBroadcast,
        _ => Permission::VoiceWhisper,
    };
    if !allowed(state, community, speaker, channel, needed).await? {
        return Ok(Checked::Forbidden);
    }
    let found = match target {
        Target::User { user_id } => {
            crate::communities::members::is_member(&state.db, community, *user_id).await?
        }
        Target::Channel { channel_id } => {
            voice_channel_in_sight(state, community, speaker, *channel_id).await?
        }
        Target::Channels { channel_ids } => {
            let mut all = true;
            for channel_id in channel_ids {
                all &= voice_channel_in_sight(state, community, speaker, *channel_id).await?;
            }
            all
        }
        Target::Role { role_id } => {
            sqlx::query_scalar::<_, bool>(
                "SELECT EXISTS (SELECT 1 FROM community_roles
                 WHERE community_id = $1 AND id = $2)",
            )
            .bind(community)
            .bind(role_id)
            .fetch_one(&state.db)
            .await?
        }
        // Checked above.
        Target::Net { .. } => true,
        Target::Broadcast { group_id } => {
            sqlx::query_scalar::<_, bool>(
                "SELECT EXISTS (SELECT 1 FROM community_groups
                 WHERE community_id = $1 AND id = $2)",
            )
            .bind(community)
            .bind(group_id)
            .fetch_one(&state.db)
            .await?
        }
    };
    Ok(if found {
        Checked::Allowed
    } else {
        Checked::NotFound
    })
}

/// Whether `channel` is a stream channel.
async fn in_stream_channel(state: &AppState, channel: Uuid) -> Result<bool> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM channels WHERE id = $1 AND type = 'stream')",
    )
    .bind(channel)
    .fetch_one(&state.db)
    .await?)
}

/// Whether `channel` is a voice channel of `community` that `user` can view.
async fn voice_channel_in_sight(
    state: &AppState,
    community: Uuid,
    user: Uuid,
    channel: Uuid,
) -> Result<bool> {
    let voice: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM channels
         WHERE community_id = $1 AND id = $2 AND type = 'voice')",
    )
    .bind(community)
    .bind(channel)
    .fetch_one(&state.db)
    .await?;
    Ok(voice && allowed(state, community, user, channel, Permission::ChannelsView).await?)
}

/// Who hears a transmission to `target`, of those in voice channels
/// (`channels`: account to channel). Never the speaker.
pub(super) async fn audience(
    state: &AppState,
    community: Uuid,
    speaker: Uuid,
    target: &Target,
    channels: &HashMap<Uuid, Uuid>,
) -> Result<HashSet<Uuid>> {
    let mut heard: HashSet<Uuid> = match target {
        Target::User { user_id } => channels
            .contains_key(user_id)
            .then_some(*user_id)
            .into_iter()
            .collect(),
        Target::Channel { channel_id } => channels
            .iter()
            .filter(|(_, channel)| *channel == channel_id)
            .map(|(user, _)| *user)
            .collect(),
        Target::Channels { channel_ids } => channels
            .iter()
            .filter(|(_, channel)| channel_ids.contains(channel))
            .map(|(user, _)| *user)
            .collect(),
        Target::Role { role_id } => {
            let holders: Vec<Uuid> = sqlx::query_scalar(
                "SELECT m.user_id FROM community_members m
                 JOIN community_roles r ON r.community_id = m.community_id AND r.id = $2
                 WHERE m.community_id = $1
                   AND (r.is_default OR EXISTS (
                       SELECT 1 FROM community_member_roles mr
                       WHERE mr.community_id = m.community_id
                         AND mr.user_id = m.user_id AND mr.role_id = r.id))",
            )
            .bind(community)
            .bind(role_id)
            .fetch_all(&state.db)
            .await?;
            holders
                .into_iter()
                .filter(|user| channels.contains_key(user))
                .collect()
        }
        Target::Broadcast { group_id } => {
            let in_group: Vec<Uuid> = sqlx::query_scalar(
                "SELECT id FROM channels WHERE community_id = $1 AND group_id = $2",
            )
            .bind(community)
            .bind(group_id)
            .fetch_all(&state.db)
            .await?;
            channels
                .iter()
                .filter(|(_, channel)| in_group.contains(channel))
                .map(|(user, _)| *user)
                .collect()
        }
        // Those monitoring the net, in voice, who may still monitor it.
        Target::Net { net_id } => {
            let mut heard = HashSet::new();
            for user in super::nets::monitors(state, *net_id).await? {
                if channels.contains_key(&user)
                    && allowed(state, community, user, *net_id, Permission::NetMonitor).await?
                {
                    heard.insert(user);
                }
            }
            heard
        }
    };
    heard.remove(&speaker);
    Ok(heard)
}
