//! Who hears whom. Clients cannot subscribe to anything themselves (their
//! tokens say so); Muster subscribes each listener to exactly the
//! microphones they may hear, through LiveKit's `UpdateSubscriptions`.
//!
//! A speaker is heard by their channel when they have `voice.speak` there,
//! or by their transmission's target (`transmit`). A moderator's server
//! mute silences them everywhere and a deafen leaves them hearing nobody
//! (`moderation`).
//!
//! Cameras and screen shares are seen by the others in the publisher's
//! channel. Publishing one needs `voice.video` or `voice.share` there: each
//! pass sets what every participant may publish, and LiveKit takes down a
//! track whose source is no longer allowed. Tokens allow a microphone
//! only, so nothing else is published before the first pass allows it.
//!
//! A community's routing is worked out again whenever it may have changed:
//! a join, leave or move, a LiveKit event (someone connected, disconnected,
//! published or unpublished a track), and on every room check, which also
//! catches permission changes.

use std::collections::{HashMap, HashSet};

use anyhow::{Context, Result};
use uuid::Uuid;

use super::{Server, rooms::Source, transmit};
use crate::{
    AppState,
    permissions::{self, Need, Permission, Scope},
};

/// Works out `community`'s routing again in the background, logging a
/// failure; the next room check retries it.
pub(super) fn resync(state: &AppState, community: Uuid) {
    if state.voice.is_none() {
        return;
    }
    let state = state.clone();
    tokio::spawn(async move {
        if let Err(error) = sync(&state, community).await {
            tracing::warn!(%community, error = format!("{error:#}"), "voice routing failed");
        }
    });
}

/// Subscribes everyone in `community`'s voice room to the microphones they
/// may hear, and unsubscribes them from every other one.
pub async fn sync(state: &AppState, community: Uuid) -> Result<()> {
    let Some(server) = &state.voice else {
        return Ok(());
    };
    // One at a time: two passes interleaving could leave either's view.
    let _turn = server.routing.lock().await;
    let room = community.to_string();
    let participants = match server.participants(&room).await {
        Ok(participants) => participants,
        // No room: nobody is connected, so there is nothing to route.
        Err(error) if error.downcast_ref::<super::rooms::NotFound>().is_some() => return Ok(()),
        Err(error) => return Err(error),
    };
    // Where each account is, dropping (and taking out of their channel)
    // anyone who can no longer view it, so they stop hearing it at once.
    let mut channels = HashMap::new();
    for seen in super::states::in_community(state, community).await? {
        if allowed(
            state,
            community,
            seen.user_id,
            seen.channel_id,
            Permission::ChannelsView,
        )
        .await?
        {
            channels.insert(seen.user_id, seen.channel_id);
        } else {
            super::states::take_out(state, &seen).await?;
        }
    }
    let moderated: HashMap<Uuid, (bool, bool)> = sqlx::query_as::<_, (Uuid, bool, bool)>(
        "SELECT user_id, muted, deafened FROM voice_moderation
         WHERE community_id = $1 AND (muted OR deafened)",
    )
    .bind(community)
    .fetch_all(&state.db)
    .await?
    .into_iter()
    .map(|(user, muted, deafened)| (user, (muted, deafened)))
    .collect();
    let in_channel = |channel: Uuid, user: Uuid| -> HashSet<Uuid> {
        channels
            .iter()
            .filter(|(other, theirs)| **theirs == channel && **other != user)
            .map(|(other, _)| *other)
            .collect()
    };
    // Every published track and who receives it, and what each participant
    // may publish: a camera with `voice.video` and a screen with
    // `voice.share` in their channel, a microphone always (who hears it is
    // decided below).
    let mut tracks: Vec<(&str, Source, HashSet<Uuid>)> = Vec::new();
    let mut failed = None;
    for participant in &participants {
        let Ok(user) = Uuid::parse_str(&participant.identity) else {
            continue;
        };
        let channel = channels.get(&user).copied();
        let mut video = false;
        let mut share = false;
        if let Some(channel) = channel {
            video = allowed(state, community, user, channel, Permission::VoiceVideo).await?;
            share = allowed(state, community, user, channel, Permission::VoiceShare).await?;
        }
        let mut sources = vec![Source::Microphone];
        if video {
            sources.push(Source::Camera);
        }
        if share {
            sources.extend([Source::ScreenShare, Source::ScreenShareAudio]);
        }
        sources.sort();
        let mut current = participant
            .permission
            .as_ref()
            .map(|permission| permission.can_publish_sources.clone())
            .unwrap_or_default();
        current.sort();
        current.dedup();
        // LiveKit unpublishes tracks of sources taken away.
        if current != sources
            && let Err(error) = server
                .update_permission(&room, &participant.identity, &sources)
                .await
        {
            failed.get_or_insert(error);
        }
        let mut microphone = None;
        for track in &participant.tracks {
            let heard = match (track.source, channel) {
                (Source::Microphone, _) => {
                    microphone
                        .get_or_insert_with(Vec::new)
                        .push(track.sid.as_str());
                    continue;
                }
                (Source::Camera, Some(channel)) if video => in_channel(channel, user),
                (Source::ScreenShare | Source::ScreenShareAudio, Some(channel)) if share => {
                    in_channel(channel, user)
                }
                _ => HashSet::new(),
            };
            tracks.push((track.sid.as_str(), track.source, heard));
        }
        let Some(microphone) = microphone else {
            continue;
        };
        // Who hears the microphone: nobody when server-muted; the target
        // of their transmission if they are transmitting and still may;
        // otherwise their channel if they may speak there.
        let mut heard = HashSet::new();
        if moderated.get(&user).is_some_and(|&(muted, _)| muted) {
            server.transmissions.end(user);
        } else if let Some(channel) = channel {
            let mut transmitting = false;
            if let Some(target) = server.transmissions.current(user, community) {
                match transmit::check(state, community, user, channel, &target).await? {
                    transmit::Checked::Allowed => {
                        heard =
                            transmit::audience(state, community, user, &target, &channels).await?;
                        transmitting = true;
                    }
                    // No longer allowed: the transmission ends, and they
                    // are heard (or not) as anyone in their channel is.
                    _ => {
                        server.transmissions.end(user);
                    }
                }
            }
            if !transmitting
                && allowed(state, community, user, channel, Permission::VoiceSpeak).await?
            {
                heard = in_channel(channel, user);
            }
        }
        for sid in microphone {
            tracks.push((sid, Source::Microphone, heard.clone()));
        }
    }
    for participant in &participants {
        let Ok(listener) = Uuid::parse_str(&participant.identity) else {
            continue;
        };
        let deafened = moderated
            .get(&listener)
            .is_some_and(|&(_, deafened)| deafened);
        let mut wanted = Vec::new();
        let mut unwanted = Vec::new();
        for (sid, source, heard) in &tracks {
            let sid = (*sid).to_owned();
            if heard.contains(&listener) && !(deafened && source.is_audio()) {
                wanted.push(sid);
            } else {
                unwanted.push(sid);
            }
        }
        // Unsubscribe first: a listener is never subscribed to an old and a
        // new channel at once. If that fails they may still hear something
        // they must not, so they are disconnected instead (their client
        // reconnects and is routed afresh); other listeners carry on.
        if let Err(error) = server
            .update_subscriptions(&room, &participant.identity, &unwanted, false)
            .await
        {
            server
                .remove_participant(&room, &participant.identity)
                .await
                .with_context(|| format!("disconnecting after a failed unsubscribe: {error:#}"))?;
            failed.get_or_insert(error);
            continue;
        }
        if let Err(error) = server
            .update_subscriptions(&room, &participant.identity, &wanted, true)
            .await
        {
            failed.get_or_insert(error);
        }
    }
    // Reported once the room is done, so the next pass retries.
    failed.map_or(Ok(()), Err)
}

/// Whether `user` has `permission` in `channel`. A refusal is `false`; a
/// failure to decide is an error, so nobody is heard by mistake.
pub(super) async fn allowed(
    state: &AppState,
    community: Uuid,
    user: Uuid,
    channel: Uuid,
    permission: Permission,
) -> Result<bool> {
    let mut conn = state.db.acquire().await?;
    match permissions::check_in_shared(
        &mut conn,
        community,
        user,
        Scope::Channel(channel),
        Need::Permission(permission),
    )
    .await
    {
        Ok(_) => Ok(true),
        Err(error) if error.status().is_client_error() => Ok(false),
        Err(error) => anyhow::bail!("permission check failed: {}", error.message()),
    }
}

impl Server {
    /// Sets what `identity` may publish to `sources`, keeping everything
    /// else its token denies denied. Gone already is success.
    async fn update_permission(
        &self,
        room: &str,
        identity: &str,
        sources: &[Source],
    ) -> Result<()> {
        let body = serde_json::json!({
            "room": room,
            "identity": identity,
            "permission": {
                "canSubscribe": false,
                "canPublish": true,
                "canPublishData": false,
                "canUpdateMetadata": false,
                "canPublishSources": sources.iter().map(|source| source.name()).collect::<Vec<_>>(),
            },
        });
        match self
            .call::<serde_json::Value>("UpdateParticipant", super::rooms::admin(room), &body)
            .await
        {
            Err(error) if error.downcast_ref::<super::rooms::NotFound>().is_some() => Ok(()),
            other => other.map(|_| ()),
        }
    }

    /// Subscribes (or unsubscribes) `identity` to `tracks`. Nothing to do
    /// for no tracks.
    async fn update_subscriptions(
        &self,
        room: &str,
        identity: &str,
        tracks: &[String],
        subscribe: bool,
    ) -> Result<()> {
        if tracks.is_empty() {
            return Ok(());
        }
        let body = serde_json::json!({
            "room": room,
            "identity": identity,
            "trackSids": tracks,
            "subscribe": subscribe,
        });
        match self
            .call::<serde_json::Value>("UpdateSubscriptions", super::rooms::admin(room), &body)
            .await
        {
            // Gone since the list was taken: nothing to route for them.
            Err(error) if error.downcast_ref::<super::rooms::NotFound>().is_some() => Ok(()),
            other => other.map(|_| ()),
        }
    }
}
