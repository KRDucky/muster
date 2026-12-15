//! Keeps the media engine to the people Muster lets connect.
//!
//! Taking `voice.connect` away does not by itself close anyone's transports,
//! so `run` checks every member of every community's router on a short
//! interval, and at once after a nudge (kick, ban, leave, suspension,
//! deletion), and closes the transports of whoever may not connect any
//! more. Checking the engine's own list, rather than acting on each change,
//! also covers role and override edits, account deletion and anything a
//! missed nudge would leave behind.

use std::{collections::HashMap, time::Duration};

use futures_util::FutureExt;
use uuid::Uuid;

use anyhow::Result;

use crate::AppState;

/// How often every community is checked without a nudge.
const INTERVAL: Duration = Duration::from_secs(15);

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
    let Some(server) = &state.voice else {
        return Ok(0);
    };
    let media = &server.media;
    let removed = crate::media::revoke(state).await?;
    // Out of their channel: whoever has no media in their community.
    // Decided and done inside each community's media task, so nobody
    // connects between the look at who has media and the taking out.
    let mut joined: HashMap<Uuid, Vec<super::states::VoiceState>> = HashMap::new();
    for seen in super::states::joined_before(state, grace).await? {
        joined.entry(seen.community_id).or_default().push(seen);
    }
    for (community, seen) in joined {
        let state = state.clone();
        let refused = crate::pause::fails_in("voice.reconcile.community", community);
        let taken = if refused {
            Err(crate::api::ApiError::internal("voice request failed"))
        } else {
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
        // A refusal (the task failed) skips this community only; it is
        // checked again next time.
        let taken = match taken {
            Ok(taken) => taken,
            Err(error) => {
                tracing::warn!(%community, error = error.message(), "voice check refused");
                continue;
            }
        };
        // Outside the media task, which never awaits a routing task.
        for user in taken {
            server.end_transmission(user).await;
        }
    }
    // And route everyone again, which catches permission changes.
    for community in media.communities().await {
        if let Err(error) = super::routing::sync(state, community).await {
            tracing::warn!(%community, %error, "voice routing failed: tried again next check");
        }
    }
    Ok(removed)
}
