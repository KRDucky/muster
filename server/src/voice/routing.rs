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

use anyhow::Result;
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
    let channels = channels(state, community).await?;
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
            && may_speak(state, community, user, channel).await?
        {
            speaking_in.insert(user, channel);
        }
    }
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
        server
            .update_subscriptions(&room, &participant.identity, &wanted, true)
            .await?;
        server
            .update_subscriptions(&room, &participant.identity, &unwanted, false)
            .await?;
    }
    Ok(())
}

/// Which voice channel each account in `community` is in.
async fn channels(state: &AppState, community: Uuid) -> Result<HashMap<Uuid, Uuid>> {
    let rows: Vec<(Uuid, Uuid)> =
        sqlx::query_as("SELECT user_id, channel_id FROM voice_states WHERE community_id = $1")
            .bind(community)
            .fetch_all(&state.db)
            .await?;
    Ok(rows.into_iter().collect())
}

/// Whether `user` may speak in `channel`. A refusal is `false`; a failure
/// to decide is an error, so nobody is heard by mistake.
async fn may_speak(state: &AppState, community: Uuid, user: Uuid, channel: Uuid) -> Result<bool> {
    let mut conn = state.db.acquire().await?;
    match permissions::check_in_shared(
        &mut conn,
        community,
        user,
        Scope::Channel(channel),
        Need::Permission(Permission::VoiceSpeak),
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
