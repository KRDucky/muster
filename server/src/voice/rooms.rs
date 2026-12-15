//! Keeps the media engine to the people Muster lets connect.
//!
//! Taking `voice.connect` away does not by itself close anyone's transports,
//! so `run` checks every member of every community's router on a short
//! interval, and at once after a nudge (kick, ban, leave, suspension,
//! deletion), and closes the transports of whoever may not connect any
//! more. Checking the engine's own list, rather than acting on each change,
//! also covers role and override edits, account deletion and anything a
//! missed nudge would leave behind.

use std::{
    collections::{HashMap, HashSet},
    time::Duration,
};

use futures_util::FutureExt;
use uuid::Uuid;

use anyhow::Result;

use crate::AppState;

/// How often every community is checked without a nudge.
const INTERVAL: Duration = Duration::from_secs(15);

/// How long one community's part of a check may take before it is given
/// up on until the next check: well inside `INTERVAL`.
const LIMIT: Duration = Duration::from_secs(10);

/// How long someone may be in a voice channel before connecting media, so
/// a client can join both in either order.
const GRACE: Duration = Duration::from_secs(30);

/// Checks communities every `INTERVAL`, or sooner when nudged, until the
/// process ends. Returns at once when voice is off.
pub async fn run(state: AppState) {
    let Some(server) = state.voice.clone() else {
        return;
    };
    loop {
        if let Err(error) = reconcile(&state).await {
            tracing::warn!(error = format!("{error:#}"), "voice check failed");
        }
        tokio::select! {
            () = tokio::time::sleep(INTERVAL) => {}
            () = server.wake.notified() => {}
        }
    }
}

/// One pass: closes the transports of each member who may not connect,
/// then takes everyone without media in their community out of their voice
/// channel, then routes every community again. Returns how many members
/// had their transports closed; those only taken out of a voice channel
/// are not counted.
pub async fn reconcile(state: &AppState) -> Result<usize> {
    reconcile_with(state, GRACE).await
}

/// `reconcile`, with the grace after joining a voice channel as given.
#[doc(hidden)]
pub async fn reconcile_with(state: &AppState, grace: Duration) -> Result<usize> {
    reconcile_bounded(state, grace, LIMIT, None).await
}

/// `reconcile_with`, giving each community at most `limit`, and checking
/// only the communities in `only` when given (for tests sharing a
/// database).
#[doc(hidden)]
pub async fn reconcile_bounded(
    state: &AppState,
    grace: Duration,
    limit: Duration,
    only: Option<&[Uuid]>,
) -> Result<usize> {
    let Some(server) = &state.voice else {
        return Ok(0);
    };
    let media = &server.media;
    let with_media: HashSet<Uuid> = media.communities().await.into_iter().collect();
    // Out of their channel: whoever has no media in their community.
    let mut joined: HashMap<Uuid, Vec<super::states::VoiceState>> = with_media
        .iter()
        .map(|community| (*community, Vec::new()))
        .collect();
    for seen in super::states::joined_before(state, grace).await? {
        joined.entry(seen.community_id).or_default().push(seen);
    }
    if let Some(only) = only {
        joined.retain(|community, _| only.contains(community));
    }
    // Every community at once, each in a task of its own that always
    // finishes, so work it began (a take-out) is followed through. The pass
    // waits at most `limit` for each, so one stuck community holds up no
    // other; while its check still runs, later passes skip it.
    let checks = joined.into_iter().filter_map(|(community, seen)| {
        let Some(running) = Running::begin(state, community) else {
            tracing::warn!(%community, "voice check still running: skipped");
            return None;
        };
        let routed = with_media.contains(&community);
        let state = state.clone();
        let handle = tokio::spawn(async move {
            let _running = running;
            check(&state, community, seen, routed).await
        });
        Some(async move {
            match tokio::time::timeout(limit, handle).await {
                Ok(Ok(removed)) => removed,
                Ok(Err(error)) => {
                    tracing::warn!(%community, %error, "voice check failed");
                    0
                }
                Err(_) => {
                    tracing::warn!(%community, "voice check slow: left to finish, not waited for");
                    0
                }
            }
        })
    });
    Ok(futures_util::future::join_all(checks)
        .await
        .into_iter()
        .sum())
}

/// Marks a community's check as running until dropped (also on a panic).
struct Running {
    state: AppState,
    community: Uuid,
}

impl Running {
    /// `None` when that community's check is already running.
    fn begin(state: &AppState, community: Uuid) -> Option<Running> {
        let server = state.voice.as_ref()?;
        let fresh = server
            .checking
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(community);
        fresh.then(|| Running {
            state: state.clone(),
            community,
        })
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        if let Some(server) = &self.state.voice {
            server
                .checking
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .remove(&self.community);
        }
    }
}

/// One community's part of a pass: closes the media of whoever may not
/// connect, takes `seen` without media out of their channel, and routes
/// everyone again when anyone has media (`routed`). Logs what fails; it is
/// tried again next check. Returns how many had their transports closed.
async fn check(
    state: &AppState,
    community: Uuid,
    seen: Vec<super::states::VoiceState>,
    routed: bool,
) -> usize {
    let Some(server) = &state.voice else {
        return 0;
    };
    let media = &server.media;
    let removed = match crate::media::revoke_in(state, community).await {
        Ok(removed) => removed,
        Err(error) => {
            tracing::warn!(%community, error = format!("{error:#}"), "media check failed");
            0
        }
    };
    let refused = crate::pause::fails_in("voice.reconcile.community", community);
    let taken = if seen.is_empty() {
        Ok(Vec::new())
    } else if refused {
        Err(crate::api::ApiError::internal("voice request failed"))
    } else {
        let state = state.clone();
        media
            .with_members(community, move |members| {
                async move {
                    crate::pause::point_in("voice.reconcile.listed", community).await;
                    let mut taken = Vec::new();
                    for seen in seen {
                        if members.contains(&seen.user_id) {
                            continue;
                        }
                        // One failure never stops the others; it is tried
                        // again at the next check.
                        let out = if crate::pause::fails_in("voice.take_out", seen.user_id) {
                            Err(sqlx::Error::PoolTimedOut)
                        } else {
                            super::states::take_out(&state, &seen).await
                        };
                        match out {
                            Ok(true) => taken.push(seen.user_id),
                            Ok(false) => {}
                            Err(error) => tracing::warn!(
                                %community,
                                user = %seen.user_id,
                                %error,
                                "voice take-out failed: tried again next check"
                            ),
                        }
                    }
                    taken
                }
                .boxed()
            })
            .await
    };
    // A refusal (the task failed) skips this community's take-outs only;
    // they are checked again next time, and routing still runs below.
    let taken = match taken {
        Ok(taken) => taken,
        Err(error) => {
            tracing::warn!(%community, error = error.message(), "voice check refused");
            Vec::new()
        }
    };
    // Outside the media task, which never awaits a routing task.
    for user in taken {
        server.end_transmission(user).await;
    }
    // And route everyone again, which catches permission changes.
    if routed && let Err(error) = super::routing::sync(state, community).await {
        tracing::warn!(%community, %error, "voice routing failed: tried again next check");
    }
    removed
}
