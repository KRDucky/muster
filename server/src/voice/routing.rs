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
//! A stream channel is joined like a voice channel, to watch it: only
//! those with `stream.live` there are seen and heard, by everyone in it,
//! and nobody else there may send a camera or screen. Nothing else differs.
//!
//! Cameras, screens and screen sound are for the others in the sender's
//! voice channel only. Sending a camera needs `voice.video` there, and a
//! screen or its sound `voice.share` (`may_send`); every pass checks again
//! and takes down what its sender may no longer send. Screen sound follows
//! the same right as the microphone in that channel (`voice.speak` in a
//! voice channel, `stream.live` on a stage), the mute and the deafen as
//! speech does.
//!
//! A community's routing is worked out again whenever it may have changed:
//! a join, leave or move, a transport or producer appearing or going, and
//! on every regular check, which also catches permission changes.

use std::collections::{HashMap, HashSet, hash_map::Entry};
use std::sync::Arc;

use anyhow::Result;
use futures_util::FutureExt;
use serde_json::json;
use uuid::Uuid;

use super::transmit;
use crate::{
    AppState,
    api::{ApiError, ApiResult},
    media::{RouteFailed, Routed, Source, actors::Refused},
    permissions::{self, Need, Permission, Scope},
};

/// One community's routing state, kept by its own task (`Server::routes`):
/// the whispers, broadcasts and net transmissions in progress, by speaker.
/// In memory: a restart ends them, as releasing the key would.
#[derive(Default)]
pub(crate) struct Routes {
    transmissions: HashMap<Uuid, transmit::Transmission>,
}

impl Routes {
    /// Nothing kept but expired transmissions: the task may stop.
    pub(crate) fn is_idle(&self) -> bool {
        let now = tokio::time::Instant::now();
        self.transmissions.values().all(|held| held.until <= now)
    }

    /// `speaker`'s transmission in `community`, if one is in progress.
    pub(super) fn current(&mut self, speaker: Uuid, community: Uuid) -> Option<transmit::Target> {
        match self.transmissions.get(&speaker) {
            Some(held) if held.until <= tokio::time::Instant::now() => {
                self.transmissions.remove(&speaker);
                None
            }
            Some(held) if held.community == community => Some(held.target.clone()),
            _ => None,
        }
    }

    /// Ends the transmissions of everyone `in_voice` does not hold: they
    /// left (or were taken out of) their channel, so a whisper does not
    /// resume if they rejoin.
    pub(super) fn end_unless(&mut self, in_voice: impl Fn(&Uuid) -> bool) {
        self.transmissions.retain(|speaker, _| in_voice(speaker));
    }

    /// Ends `speaker`'s transmission: `true` if there was one.
    pub(super) fn end(&mut self, speaker: Uuid) -> bool {
        self.transmissions.remove(&speaker).is_some()
    }

    /// Starts (or renews) `speaker` transmitting to `target` for `MAX_HOLD`.
    pub(super) fn start(&mut self, speaker: Uuid, community: Uuid, target: transmit::Target) {
        self.transmissions.insert(
            speaker,
            transmit::Transmission {
                community,
                target,
                until: tokio::time::Instant::now() + transmit::MAX_HOLD,
            },
        );
    }
}

/// Works out `community`'s routing again in the background, logging a
/// failure; the next regular check retries it. Requests while a pass waits
/// add nothing, and requests while one runs queue one more pass.
pub(crate) fn resync(state: &AppState, community: Uuid) {
    let Some(server) = &state.voice else {
        return;
    };
    let state = state.clone();
    super::queue_pass(&server.routes, &server.queued, community, move |routes| {
        async move {
            if let Err(error) = pass(&state, community, routes).await {
                tracing::warn!(%community, error = format!("{error:#}"), "voice routing failed");
            }
        }
        .boxed()
    });
}

/// Resumes, for everyone with media in `community`, what they may receive
/// (the microphones they may hear, and the cameras and screens in their
/// channel), and pauses every other microphone. Takes down any camera or
/// screen its sender may no longer send. Runs in the community's own task,
/// after the passes queued before it, waiting for room if its mailbox is
/// full.
pub async fn sync(state: &AppState, community: Uuid) -> Result<()> {
    let Some(server) = &state.voice else {
        return Ok(());
    };
    let state = state.clone();
    server
        .routes
        .ask_waiting(community, move |routes| {
            async move { pass(&state, community, routes).await }.boxed()
        })
        .await
        .map_err(|_: Refused| anyhow::anyhow!("voice routing pass failed"))?
}

/// One routing pass over `community` (`sync`), in its task.
async fn pass(state: &AppState, community: Uuid, routes: &mut Routes) -> Result<()> {
    let Some(server) = &state.voice else {
        return Ok(());
    };
    let media = &server.media;
    let senders = media.senders(community).await;
    let speakers: Vec<Uuid> = senders
        .iter()
        .filter(|(_, source)| *source == Source::Microphone)
        .map(|(user, _)| *user)
        .collect();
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
    let stages: HashSet<Uuid> =
        sqlx::query_scalar("SELECT id FROM channels WHERE community_id = $1 AND type = 'stream'")
            .bind(community)
            .fetch_all(&state.db)
            .await?
            .into_iter()
            .collect();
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
    routes.end_unless(|speaker| channels.contains_key(speaker));
    let mut audiences: HashMap<Uuid, HashSet<Uuid>> = HashMap::new();
    for &user in &speakers {
        // Server-muted: heard by nobody, whatever they transmit to.
        if moderated.get(&user).is_some_and(|&(muted, _)| muted) {
            routes.end(user);
            continue;
        }
        let Some(&channel) = channels.get(&user) else {
            continue;
        };
        if let Some(target) = routes.current(user, community) {
            // A database error ends the whole pass, not just this speaker:
            // who hears whom stays as the last completed pass left it,
            // where skipping the speaker would silence them. The next change or
            // check runs the pass again.
            match transmit::check(state, community, user, channel, &target).await? {
                transmit::Checked::Allowed => {
                    let mut heard =
                        transmit::audience(state, community, user, &target, &channels).await?;
                    // Nobody in a stream channel hears a transmission.
                    heard.retain(|listener| {
                        channels
                            .get(listener)
                            .is_none_or(|channel| !stages.contains(channel))
                    });
                    audiences.insert(user, heard);
                    continue;
                }
                // No longer allowed: the transmission ends, and they are
                // heard (or not) as anyone in their channel is.
                _ => {
                    routes.end(user);
                }
            }
        }
        // In a stream channel, only who is live is heard.
        let speak = if stages.contains(&channel) {
            Permission::StreamLive
        } else {
            Permission::VoiceSpeak
        };
        if allowed(state, community, user, channel, speak).await? {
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
    // Owned, for the community's own task that routes (`Media::route`).
    let channels = Arc::new(channels);
    let may_know = {
        let channels = channels.clone();
        move |listener: Uuid, speaker: Uuid| {
            channels
                .get(&speaker)
                .and_then(|channel| viewers.get(channel))
                .is_some_and(|seen| seen.contains(&listener))
        }
    };
    // A camera or screen its sender may no longer send (out of a voice
    // channel, or without `voice.video` or `voice.share` there) is taken
    // down, and its sender told.
    for &(user, source) in &senders {
        let still = match channels.get(&user) {
            Some(&channel) => match needs(source, stages.contains(&channel)) {
                Some(permission) => allowed(state, community, user, channel, permission).await?,
                None => continue,
            },
            None => needs(source, false).is_none(),
        };
        if !still && let Some(producer) = media.stop(community, user, source).await {
            state.realtime.send(
                &[user],
                &json!({
                    "type": "media.producer.closed",
                    "communityId": community,
                    "producerId": producer,
                    "source": source,
                }),
            );
        }
    }
    // Screen sound is speech by other means: heard only from who may speak
    // in their channel (on a stage `needs` already demands `stream.live`).
    let mut may_speak = HashSet::new();
    for &(user, source) in &senders {
        if source == Source::ScreenAudio
            && let Some(&channel) = channels.get(&user)
            && (stages.contains(&channel)
                || allowed(state, community, user, channel, Permission::VoiceSpeak).await?)
        {
            may_speak.insert(user);
        }
    }
    let moderated = Arc::new(moderated);
    let audiences = Arc::new(audiences);
    let muted = |speaker: Uuid| moderated.get(&speaker).is_some_and(|&(muted, _)| muted);
    let receives = {
        let (channels, moderated, audiences) =
            (channels.clone(), moderated.clone(), audiences.clone());
        move |listener: Uuid, sender: Uuid, source: Source| {
            let deafened = moderated
                .get(&listener)
                .is_some_and(|&(_, deafened)| deafened);
            let muted = moderated.get(&sender).is_some_and(|&(muted, _)| muted);
            let together = listener != sender
                && channels
                    .get(&listener)
                    .is_some_and(|channel| channels.get(&sender) == Some(channel));
            match source {
                Source::Microphone => {
                    !deafened
                        && audiences
                            .get(&sender)
                            .is_some_and(|heard| heard.contains(&listener))
                }
                // A screen's sound is heard like speech in the channel: not by
                // the deafened, and not from the server-muted.
                Source::ScreenAudio => {
                    !deafened && !muted && may_speak.contains(&sender) && together
                }
                Source::Camera | Source::Screen => together,
            }
        }
    };
    // HLS: each member live in a broadcast channel with H.264 video,
    // handed to MediaMTX (`hls`).
    if let Some(broadcasts) = &state.hls {
        let broadcasting: HashSet<Uuid> = crate::hls::channels(state, community)
            .await?
            .into_iter()
            .collect();
        let mut wanted = Vec::new();
        if !broadcasting.is_empty() {
            let senders = media.senders(community).await;
            for (&user, &channel) in channels.iter() {
                if !broadcasting.contains(&channel) {
                    continue;
                }
                // Heard by their channel: nobody in a stream channel
                // transmits (`transmit`), so their audience is it.
                let heard = audiences.contains_key(&user);
                if let Some(sources) =
                    crate::hls::sources(media, community, user, &senders, heard, muted(user)).await
                {
                    wanted.push(crate::hls::Wanted {
                        user,
                        channel,
                        sources,
                    });
                }
            }
        }
        broadcasts.reconcile(media, community, &wanted).await;
    }
    match media.route(community, may_know, receives).await {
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
    for created in &routed.created {
        state.realtime.send(
            &[created.listener],
            &json!({
                "type": "media.consumer.created",
                "communityId": community,
                "userId": created.sender,
                "source": created.source,
                "consumer": created.consumer,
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

/// What sending `source` needs in the sender's channel, beyond
/// `voice.connect`: a microphone nothing (who hears it is decided above);
/// in a stream channel (`stage`) anything else `stream.live`.
fn needs(source: Source, stage: bool) -> Option<Permission> {
    match source {
        Source::Microphone => None,
        _ if stage => Some(Permission::StreamLive),
        Source::Camera => Some(Permission::VoiceVideo),
        Source::Screen | Source::ScreenAudio => Some(Permission::VoiceShare),
    }
}

/// Refuses `source` to `user` unless they may send it now: a camera needs
/// `voice.video` and a screen or its sound `voice.share`, in the voice
/// channel they are in, and either `stream.live` in a stream channel.
/// Every routing pass checks again.
pub(crate) async fn may_send(
    state: &AppState,
    community: Uuid,
    user: Uuid,
    source: Source,
) -> ApiResult<()> {
    if needs(source, false).is_none() {
        return Ok(());
    }
    let channel: Option<(Uuid, String)> = sqlx::query_as(
        "SELECT v.channel_id, c.type FROM voice_states v JOIN channels c ON c.id = v.channel_id
         WHERE v.user_id = $1 AND v.community_id = $2",
    )
    .bind(user)
    .bind(community)
    .fetch_optional(&state.db)
    .await?;
    let Some((channel, kind)) = channel else {
        return Err(ApiError::conflict("Join a voice channel first"));
    };
    let Some(permission) = needs(source, kind == "stream") else {
        return Ok(());
    };
    let mut conn = state.db.acquire().await?;
    permissions::check_in_shared(
        &mut conn,
        community,
        user,
        Scope::Channel(channel),
        Need::Permission(permission),
    )
    .await?;
    Ok(())
}
