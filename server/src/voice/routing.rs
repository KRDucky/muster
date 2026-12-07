//! Who hears whom. Clients cannot subscribe to anything themselves (their
//! tokens say so); Muster subscribes each listener to exactly the
//! microphones they may hear, through LiveKit's `UpdateSubscriptions`.
//!
//! For now that is the people in the same voice channel who have
//! `voice.speak` there. Whispers, broadcasts and radio nets extend
//! `wanted` in later increments.
//!
//! A community's routing is worked out again whenever it may have changed:
//! a join, leave or move, a LiveKit event (someone connected, disconnected,
//! published or unpublished a track), and on every room check, which also
//! catches permission changes.

use std::collections::HashMap;

use anyhow::{Context, Result};
use uuid::Uuid;

use super::{Server, rooms::Source};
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
    // Each participant's microphones, and the channel they speak into when
    // they may speak there.
    let mut microphones: HashMap<Uuid, Vec<String>> = HashMap::new();
    let mut speaking_in: HashMap<Uuid, Uuid> = HashMap::new();
    for participant in &participants {
        let Ok(user) = Uuid::parse_str(&participant.identity) else {
            continue;
        };
        let tracks: Vec<String> = participant
            .tracks
            .iter()
            .filter(|track| track.source == Source::Microphone)
            .map(|track| track.sid.clone())
            .collect();
        if tracks.is_empty() {
            continue;
        }
        microphones.insert(user, tracks);
        if let Some(&channel) = channels.get(&user)
            && allowed(state, community, user, channel, Permission::VoiceSpeak).await?
        {
            speaking_in.insert(user, channel);
        }
    }
    let mut failed = None;
    for participant in &participants {
        let Ok(listener) = Uuid::parse_str(&participant.identity) else {
            continue;
        };
        let channel = channels.get(&listener).copied();
        let mut wanted = Vec::new();
        let mut unwanted = Vec::new();
        for (speaker, tracks) in &microphones {
            let hears = *speaker != listener
                && channel.is_some()
                && speaking_in.get(speaker).copied() == channel;
            if hears {
                wanted.extend(tracks.iter().cloned());
            } else {
                unwanted.extend(tracks.iter().cloned());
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
async fn allowed(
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
