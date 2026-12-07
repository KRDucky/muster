//! `GET /api/capabilities`: what this server supports, readable without signing in.
//!
//! The path is deliberately unversioned: clients read it to choose an API
//! version. Its shape only ever grows; clients ignore unknown fields and treat
//! an absent feature as unsupported.
//!
//! This sits beside `lib.rs` rather than in `api`, because it reports on
//! feature modules: `api` itself must not depend on any of them.

use axum::extract::State;
use serde::Serialize;
use uuid::Uuid;

use crate::{
    AppState,
    api::{ApiResult, Json},
    instance, registration, steam,
};

/// API versions this build serves under `/api/<version>/`.
const API_VERSIONS: &[&str] = &["v1"];

/// Features present only when the administrator configured what they need.
const VOICE_FEATURES: &[&str] = &["voice.connect"];
const MEDIA_FEATURES: &[&str] = &["media.webrtc"];

/// Features with routes mounted in this build. A module adds its entry in the
/// same change that mounts its routes, and never before. Names are
/// `area.capability`, lowercase, and are never reused with a new meaning.
const FEATURES: &[&str] = &[
    "auth.keys",
    "auth.password",
    "auth.password.change",
    "auth.register",
    "auth.sessions",
    "auth.steam",
    "auth.totp",
    "admin.web",
    "automations",
    "availability",
    "blogs",
    "bots",
    "calendar",
    "communities",
    "documents",
    "emotes",
    "files",
    "forms",
    "forums",
    "import.discord",
    "interconnect.identity",
    "levels",
    "media",
    "messages",
    "messages.direct",
    "messages.reactions",
    "messages.search",
    "messages.typing",
    "messages.unread",
    "notifications",
    "pages",
    "polls",
    "tasks",
    "webhooks.incoming",
    "webhooks.outgoing",
];

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Capabilities {
    software: &'static str,
    version: &'static str,
    instance_id: Uuid,
    api_versions: &'static [&'static str],
    features: Vec<&'static str>,
    /// Name, description and accent colour, for branding before sign-in.
    instance: instance::Identity,
    /// `open`, `invite`, `application` or `closed`; see `POST /api/v1/auth/register`.
    registration: registration::Policy,
    /// Sign-in methods besides passwords that the administrator turned on.
    sign_in: steam::Methods,
}

/// `FEATURES`, with the voice ones when a voice server is configured and the
/// media ones when the media engine runs.
fn features(voice: bool, media: bool) -> Vec<&'static str> {
    let mut features = FEATURES.to_vec();
    if voice {
        features.extend_from_slice(VOICE_FEATURES);
    }
    if media {
        features.extend_from_slice(MEDIA_FEATURES);
    }
    features.sort_unstable();
    features
}

pub(crate) async fn capabilities(State(state): State<AppState>) -> ApiResult<Json<Capabilities>> {
    Ok(Json(Capabilities {
        software: "muster",
        version: env!("CARGO_PKG_VERSION"),
        instance_id: state.instance_id,
        api_versions: API_VERSIONS,
        features: features(state.voice.is_some(), state.media.is_some()),
        instance: instance::identity(&state.db).await?,
        registration: registration::policy(&state.db).await?,
        sign_in: steam::methods(&state).await?,
    }))
}
