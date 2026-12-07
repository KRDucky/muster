//! Keeps the media engine to the people Muster lets connect.
//!
//! Taking `voice.connect` away does not by itself close anyone's transports,
//! so `run` checks every member of every community's router on a short
//! interval, and at once after a nudge (kick, ban, leave, suspension,
//! deletion), and closes the transports of whoever may not connect any
//! more. Checking the engine's own list, rather than acting on each change,
//! also covers role and override edits, account deletion and anything a
//! missed nudge would leave behind.

use std::{collections::HashSet, time::Duration};

use anyhow::{Result, bail};
use uuid::Uuid;

use crate::{
    AppState,
    permissions::{self, Need, Permission, Scope},
};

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
/// were disconnected.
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
    let mut removed = 0;
    let mut present = HashSet::new();
    let communities = media.communities().await;
    for &community in &communities {
        for user in media.members(community).await {
            if may_connect(state, community, user).await? {
                present.insert((community, user));
            } else if media.close_member(community, user).await {
                tracing::info!(%community, %user, "removed from voice");
                removed += 1;
            }
        }
    }
    // Out of their channel: whoever has no media in their community. The
    // list above may be moments old, so each is asked about again.
    for seen in super::states::joined_before(state, grace).await? {
        if present.contains(&(seen.community_id, seen.user_id)) {
            continue;
        }
        if !media
            .members(seen.community_id)
            .await
            .contains(&seen.user_id)
        {
            super::states::take_out(state, &seen).await?;
        }
    }
    // And route everyone again, which catches permission changes.
    for community in communities {
        super::routing::sync(state, community).await?;
    }
    Ok(removed)
}

/// Whether `user` may connect to `community`'s voice now. Refusals
/// (non-member, no `voice.connect`, suspended, being deleted, gone) are
/// `false`; failures to decide are errors, so nobody is removed by mistake.
async fn may_connect(state: &AppState, community: Uuid, user: Uuid) -> Result<bool> {
    let mut conn = state.db.acquire().await?;
    match permissions::check_in_shared(
        &mut conn,
        community,
        user,
        Scope::Community,
        Need::Permission(Permission::VoiceConnect),
    )
    .await
    {
        Ok(_) => Ok(true),
        Err(error) if error.status().is_client_error() => Ok(false),
        Err(error) => bail!("permission check failed: {}", error.message()),
    }
}
