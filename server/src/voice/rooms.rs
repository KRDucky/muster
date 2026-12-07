//! Keeps the media server's rooms to the people Muster lets connect.
//!
//! A LiveKit token stays valid until it expires and LiveKit refreshes the
//! token of a connected participant itself, so taking `voice.connect` away
//! in Muster does not by itself disconnect anyone. `run` therefore checks
//! every participant of every room on a short interval, and at once after a
//! nudge (kick, ban, leave, suspension, deletion), and removes whoever may
//! not connect any more. Checking the media server's own list, rather than
//! acting on each change, also covers role and override edits, account
//! deletion and anything a missed nudge would leave behind.
//!
//! The calls are LiveKit's RoomService API: JSON over HTTP, authorized by a
//! short-lived token with `roomList` or `roomAdmin` for one room.

use std::{collections::HashSet, time::Duration};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use uuid::Uuid;

use super::Server;
use crate::{
    AppState,
    permissions::{self, Need, Permission, Scope},
};

/// How often every room is checked without a nudge.
const INTERVAL: Duration = Duration::from_secs(15);

/// How long someone may be in a voice channel before connecting to the
/// voice room, so a client can join both in either order.
const GRACE: Duration = Duration::from_secs(30);

/// How long the server's own RoomService tokens are valid.
const ADMIN_TTL: Duration = Duration::from_secs(60);

/// Checks rooms every `INTERVAL`, or sooner when nudged, until the process
/// ends. Returns at once when no voice server is configured.
pub async fn run(state: AppState) {
    let Some(server) = state.voice.clone() else {
        return;
    };
    loop {
        if let Err(error) = reconcile(&state).await {
            tracing::warn!(error = format!("{error:#}"), "voice room check failed");
        }
        tokio::select! {
            () = tokio::time::sleep(INTERVAL) => {}
            () = server.wake.notified() => {}
        }
    }
}

/// One pass over every room: removes each participant who may not connect,
/// then takes everyone not in their community's room out of their voice
/// channel. Returns how many participants were removed.
pub async fn reconcile(state: &AppState) -> Result<usize> {
    reconcile_with(state, GRACE).await
}

/// `reconcile`, with the grace after joining a voice channel as given.
#[doc(hidden)]
pub async fn reconcile_with(state: &AppState, grace: Duration) -> Result<usize> {
    let Some(server) = &state.voice else {
        return Ok(0);
    };
    let mut removed = 0;
    let mut present = HashSet::new();
    let mut communities = Vec::new();
    for room in server.list_rooms().await? {
        // Rooms are named by community id; anything else is not Muster's.
        let Ok(community) = Uuid::parse_str(&room) else {
            continue;
        };
        communities.push(community);
        for identity in server.list_participants(&room).await? {
            let allowed = match Uuid::parse_str(&identity) {
                Ok(user) => may_connect(state, community, user).await?,
                // Muster issues every token with a user id as identity.
                Err(_) => false,
            };
            if allowed {
                present.insert((community, Uuid::parse_str(&identity)?));
            } else {
                server.remove_participant(&room, &identity).await?;
                tracing::info!(%community, %identity, "removed from voice");
                removed += 1;
            }
        }
    }
    // Out of their channel: whoever was not in their community's room. The
    // list above may be seconds old, and someone may have reconnected
    // since, so each is asked about again before being taken out.
    for seen in super::states::joined_before(state, grace).await? {
        if present.contains(&(seen.community_id, seen.user_id)) {
            continue;
        }
        let room = seen.community_id.to_string();
        if !server
            .has_participant(&room, &seen.user_id.to_string())
            .await?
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

/// `roomList` (every room) or `roomAdmin` for one room.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct AdminGrants<'a> {
    #[serde(skip_serializing_if = "Option::is_none")]
    room: Option<&'a str>,
    room_admin: bool,
    room_list: bool,
}

#[derive(Deserialize)]
struct Rooms {
    #[serde(default)]
    rooms: Vec<Named>,
}

#[derive(Deserialize)]
struct Participants {
    #[serde(default)]
    participants: Vec<Participant>,
}

/// A participant as RoomService describes it, as far as Muster needs.
#[derive(Deserialize)]
pub(super) struct Participant {
    pub(super) identity: String,
    #[serde(default)]
    pub(super) tracks: Vec<Track>,
    #[serde(default)]
    pub(super) permission: Option<ParticipantPermission>,
}

/// What a participant may do now. LiveKit answers in protobuf field names
/// (`can_publish_sources`); the JSON names are accepted too.
#[derive(Deserialize)]
pub(super) struct ParticipantPermission {
    #[serde(default, alias = "canPublishSources")]
    pub(super) can_publish_sources: Vec<Source>,
}

/// A published track.
#[derive(Deserialize)]
pub(super) struct Track {
    pub(super) sid: String,
    #[serde(default)]
    pub(super) source: Source,
}

/// Where a track comes from. LiveKit's JSON names the enum
/// (`"MICROPHONE"`); its number (`2`) is accepted too.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(super) enum Source {
    Camera,
    Microphone,
    ScreenShare,
    ScreenShareAudio,
    #[default]
    Other,
}

impl Source {
    const NAMED: [(Source, &'static str, u64); 4] = [
        (Source::Camera, "CAMERA", 1),
        (Source::Microphone, "MICROPHONE", 2),
        (Source::ScreenShare, "SCREEN_SHARE", 3),
        (Source::ScreenShareAudio, "SCREEN_SHARE_AUDIO", 4),
    ];

    /// LiveKit's name for the source.
    pub(super) fn name(self) -> &'static str {
        Self::NAMED
            .iter()
            .find(|(source, _, _)| *source == self)
            .map_or("UNKNOWN", |(_, name, _)| name)
    }

    /// Whether the track carries sound, which a deafened listener is not
    /// sent.
    pub(super) fn is_audio(self) -> bool {
        matches!(self, Self::Microphone | Self::ScreenShareAudio)
    }
}

impl<'de> Deserialize<'de> for Source {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = serde_json::Value::deserialize(deserializer)?;
        Ok(Self::NAMED
            .iter()
            .find(|(_, name, number)| match &value {
                serde_json::Value::String(given) => given == name,
                serde_json::Value::Number(given) => given.as_u64() == Some(*number),
                _ => false,
            })
            .map_or(Self::Other, |(source, _, _)| *source))
    }
}

#[derive(Deserialize)]
struct Named {
    name: String,
}

impl Server {
    async fn list_rooms(&self) -> Result<Vec<String>> {
        let grants = AdminGrants {
            room: None,
            room_admin: false,
            room_list: true,
        };
        let rooms: Rooms = self
            .call("ListRooms", grants, &serde_json::json!({}))
            .await?;
        Ok(rooms.rooms.into_iter().map(|room| room.name).collect())
    }

    async fn list_participants(&self, room: &str) -> Result<Vec<String>> {
        Ok(self
            .participants(room)
            .await?
            .into_iter()
            .map(|participant| participant.identity)
            .collect())
    }

    /// Everyone in `room`, with their published tracks.
    pub(super) async fn participants(&self, room: &str) -> Result<Vec<Participant>> {
        let found: Participants = self
            .call(
                "ListParticipants",
                admin(room),
                &serde_json::json!({ "room": room }),
            )
            .await?;
        Ok(found.participants)
    }

    /// Whether `identity` is in `room` now.
    async fn has_participant(&self, room: &str, identity: &str) -> Result<bool> {
        let body = serde_json::json!({ "room": room, "identity": identity });
        match self
            .call::<serde_json::Value>("GetParticipant", admin(room), &body)
            .await
        {
            Ok(_) => Ok(true),
            Err(error) if error.downcast_ref::<NotFound>().is_some() => Ok(false),
            Err(error) => Err(error),
        }
    }

    /// Disconnects `identity` from `room`. Already gone is success.
    pub(super) async fn remove_participant(&self, room: &str, identity: &str) -> Result<()> {
        let body = serde_json::json!({ "room": room, "identity": identity });
        match self
            .call::<serde_json::Value>("RemoveParticipant", admin(room), &body)
            .await
        {
            Err(error) if error.downcast_ref::<NotFound>().is_some() => Ok(()),
            other => other.map(|_| ()),
        }
    }

    /// Calls RoomService `method` with a token carrying `grants`.
    pub(super) async fn call<T: DeserializeOwned>(
        &self,
        method: &str,
        grants: AdminGrants<'_>,
        body: &serde_json::Value,
    ) -> Result<T> {
        let token = self.settings.sign(None, ADMIN_TTL, grants)?;
        let url = self
            .settings
            .http_url()
            .join(&format!("twirp/livekit.RoomService/{method}"))?;
        let response = self
            .http
            .post(url)
            .bearer_auth(token)
            .header(reqwest::header::CONTENT_TYPE, "application/json")
            .body(serde_json::to_vec(body)?)
            .timeout(Duration::from_secs(10))
            .send()
            .await
            .with_context(|| format!("LiveKit {method}"))?;
        let status = response.status();
        if status == reqwest::StatusCode::NOT_FOUND {
            return Err(NotFound.into());
        }
        if !status.is_success() {
            bail!("LiveKit {method} answered {status}");
        }
        let bytes = response
            .bytes()
            .await
            .with_context(|| format!("LiveKit {method} response"))?;
        serde_json::from_slice(&bytes).with_context(|| format!("LiveKit {method} response"))
    }
}

pub(super) fn admin(room: &str) -> AdminGrants<'_> {
    AdminGrants {
        room: Some(room),
        room_admin: true,
        room_list: false,
    }
}

/// RoomService's `not_found`: the room or participant is already gone.
#[derive(Debug)]
pub(super) struct NotFound;

impl std::fmt::Display for NotFound {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("not found")
    }
}

impl std::error::Error for NotFound {}
