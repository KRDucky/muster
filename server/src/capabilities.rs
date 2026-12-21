//! `GET /api/capabilities`: what this server supports, readable without signing in.
//!
//! The path is deliberately unversioned: clients read it to choose an API
//! version. Its shape only ever grows; clients ignore unknown fields and treat
//! an absent feature as unsupported.
//!
//! This sits beside `lib.rs` rather than in `api`, because it reports on
//! feature modules: `api` itself must not depend on any of them.

use axum::{extract::State, response::Redirect};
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
    "admin.address-bans",
    "admin.addresses",
    "admin.web",
    "automations",
    "availability",
    "blogs",
    "bots",
    "calls",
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
    "streams",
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
    /// `open`, `invite` or `application`; see `POST /api/v1/auth/register`.
    registration: registration::Policy,
    /// Sign-in methods besides passwords that the administrator turned on.
    sign_in: steam::Methods,
    /// The server holds one community, made by an administrator.
    single_community: bool,
    /// Whether that community (or any) exists yet.
    has_community: bool,
    limits: Limits,
    /// The licence of this build, as an SPDX expression.
    license: &'static str,
    /// Where users get this build's source code (AGPL-3.0 section 13).
    source_url: String,
}

/// Limits the operator set for the whole server.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Limits {
    /// The highest voice bitrate any community or channel may allow
    /// (`MUSTER_MAX_AUDIO_KBPS`).
    max_audio_kbps: u32,
}

/// `FEATURES`, with the media ones when the media engine runs, and
/// `media.whip` when it also takes OBS ingest.
fn features(media: Option<&crate::media::Media>, turn: bool, hls: bool) -> Vec<&'static str> {
    let mut features = FEATURES.to_vec();
    if turn {
        features.push("calls.turn");
    }
    if let Some(media) = media {
        features.extend_from_slice(MEDIA_FEATURES);
        if media.obs_ingest() {
            features.push("media.whip");
        }
        if hls {
            features.push("streams.hls");
        }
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
        features: features(state.media(), state.calls.has_turn(), state.hls.is_some()),
        instance: instance::identity(&state.db).await?,
        registration: registration::policy(&state.db).await?,
        sign_in: steam::methods(&state).await?,
        single_community: state.single_community,
        has_community: sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM communities)")
            .fetch_one(&state.db)
            .await?,
        limits: Limits {
            max_audio_kbps: state.max_audio_kbps,
        },
        license: env!("CARGO_PKG_LICENSE"),
        source_url: state.source_url.to_string(),
    }))
}

/// `GET /source`: sends a browser to this build's source code.
pub(crate) async fn source(State(state): State<AppState>) -> Redirect {
    Redirect::temporary(&state.source_url)
}
