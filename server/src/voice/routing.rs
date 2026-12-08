//! Who hears whom. Clients never choose what they receive: the media
//! engine gives every listener a paused consumer of each microphone in a
//! channel they can view (and of anyone they hear through a whisper or a
//! net, from the first time they do), and Muster resumes exactly the ones
//! they may hear.
//!
//! A speaker is heard by their channel when they have `voice.speak` there,
//! or by their transmission's target (`transmit`). A moderator's server
//! mute silences them everywhere and a deafen leaves them hearing nobody
//! (`moderation`).
//!
//! A community's routing is worked out again whenever it may have changed:
//! a join, leave or move, a transport or microphone appearing or going, and
//! on every regular check, which also catches permission changes.

use std::collections::{HashMap, HashSet, hash_map::Entry};

use anyhow::Result;
use serde_json::json;
use uuid::Uuid;

use super::transmit;
use crate::{
    AppState,
    media::{RouteFailed, Routed},
    permissions::{self, Need, Permission, Scope},
};

/// Works out `community`'s routing again in the background, logging a
/// failure; the next regular check retries it.
pub(crate) fn resync(state: &AppState, community: Uuid) {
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

/// Resumes, for everyone with media in `community`, the microphones they
/// may hear, and pauses every other one.
pub async fn sync(state: &AppState, community: Uuid) -> Result<()> {
    let Some(server) = &state.voice else {
        return Ok(());
    };
    // One at a time: two passes interleaving could leave either's view.
    let _turn = server.routing.lock().await;
    let media = &server.media;
    let speakers = media.speakers(community).await;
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
    // Who hears each speaker: the target of their transmission if they are
    // transmitting and still may, otherwise their channel if they may speak
    // there.
    let mut audiences: HashMap<Uuid, HashSet<Uuid>> = HashMap::new();
    for &user in &speakers {
        // Server-muted: heard by nobody, whatever they transmit to.
        if moderated.get(&user).is_some_and(|&(muted, _)| muted) {
            server.transmissions.end(user);
            continue;
        }
        let Some(&channel) = channels.get(&user) else {
            continue;
        };
        if let Some(target) = server.transmissions.current(user, community) {
            match transmit::check(state, community, user, channel, &target).await? {
                transmit::Checked::Allowed => {
                    let heard =
                        transmit::audience(state, community, user, &target, &channels).await?;
                    audiences.insert(user, heard);
                    continue;
                }
                // No longer allowed: the transmission ends, and they are
                // heard (or not) as anyone in their channel is.
                _ => {
                    server.transmissions.end(user);
                }
            }
        }
        if allowed(state, community, user, channel, Permission::VoiceSpeak).await? {
            let heard = channels
                .iter()
                .filter(|(other, theirs)| **theirs == channel && **other != user)
                .map(|(other, _)| *other)
                .collect();
            audiences.insert(user, heard);
        }
    }
    // Who may know of each speaker: whoever can view the speaker's channel,
    // as `voice.joined` already tells them. Only they get the speaker's
    // consumer ahead of time; anyone else gets it when they first hear the
    // speaker (a whisper or a net), so a consumer never reveals someone in
    // a channel its listener cannot see.
    let candidates: Vec<Uuid> = channels.keys().copied().collect();
    let mut viewers: HashMap<Uuid, HashSet<Uuid>> = HashMap::new();
    {
        let mut conn = state.db.acquire().await?;
        for speaker in &speakers {
            let Some(&channel) = channels.get(speaker) else {
                continue;
            };
            if let Entry::Vacant(slot) = viewers.entry(channel) {
                let seen = permissions::channel_viewers(&mut conn, community, channel, &candidates)
                    .await?;
                slot.insert(seen.into_iter().collect());
            }
        }
    }
    let may_know = |listener: Uuid, speaker: Uuid| {
        channels
            .get(&speaker)
            .and_then(|channel| viewers.get(channel))
            .is_some_and(|seen| seen.contains(&listener))
    };
    let hears = |listener: Uuid, speaker: Uuid| {
        let deafened = moderated
            .get(&listener)
            .is_some_and(|&(_, deafened)| deafened);
        !deafened
            && audiences
                .get(&speaker)
                .is_some_and(|heard| heard.contains(&listener))
    };
    match media.route(community, may_know, hears).await {
        Ok(routed) => {
            tell(state, community, &routed);
            Ok(())
        }
        Err(error) => {
            if let Some(RouteFailed(routed)) = error.downcast_ref::<RouteFailed>() {
                tell(state, community, routed);
            }
            Err(error)
        }
    }
}

/// Tells listeners about consumers made or gone, so their clients can
/// receive or drop them.
fn tell(state: &AppState, community: Uuid, routed: &Routed) {
    for (listener, speaker, consumer) in &routed.created {
        state.realtime.send(
            &[*listener],
            &json!({
                "type": "media.consumer.created",
                "communityId": community,
                "userId": speaker,
                "source": "microphone",
                "consumer": consumer,
            }),
        );
    }
    for (listener, consumer) in &routed.closed {
        state.realtime.send(
            &[*listener],
            &json!({
                "type": "media.consumer.closed",
                "communityId": community,
                "consumerId": consumer,
            }),
        );
    }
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
