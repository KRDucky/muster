//! Voice: the control plane for the media server (`docs/backend/MEDIA.md`).
//!
//! Muster never carries audio or video. It decides who may connect, issues
//! short-lived LiveKit access tokens, and drives the media server's
//! subscriptions (`routing`) so audio reaches only the listeners it is
//! meant for.
//!
//! Each community has one LiveKit room, named by the community's id (Weft
//! decision "Media: LiveKit primary, per-community rooms"). Tokens never
//! allow a client to subscribe to anything itself: who hears whom is the
//! server's decision, never the client's. A client may publish its
//! microphone and nothing else, and may not send data messages.
//!
//! LiveKit tells Muster when someone connects, disconnects, publishes or
//! unpublishes (`events`), so routing follows within moments.
//!
//! Participants who may no longer connect (kicked, banned, left, lost
//! `voice.connect`, community suspended or deleted) are removed from the
//! media server by `rooms::run`, within seconds of the change.
//!
//! Voice is optional. Without `MUSTER_LIVEKIT_URL`, `_API_KEY` and
//! `_API_SECRET` the `voice.connect` capability is not advertised and
//! connecting answers `503`.

mod events;
mod moderation;
mod nets;
mod rooms;
mod routing;
mod states;
mod transmit;

use std::time::Duration;

use anyhow::{Result, bail};
use axum::{Router, extract::State, routing::post};
use jsonwebtoken::{EncodingKey, Header};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use uuid::Uuid;

use crate::{
    AppState,
    api::{ApiError, ApiResult, Json},
    auth::Authenticated,
    permissions::{self, Need, Permission, Scope},
};

/// How long a connect token is valid. It only has to last until the client
/// joins: LiveKit refreshes the token of a connected participant itself.
const TOKEN_TTL: Duration = Duration::from_secs(5 * 60);

/// Shortest API secret accepted: it is an HMAC key for HS256 tokens.
const MIN_SECRET_LEN: usize = 32;

/// How to reach the LiveKit server. The secret never leaves this process
/// except as signatures, and `Debug` does not print it.
#[derive(Clone)]
pub struct Settings {
    /// Where clients connect: `wss://`, or `ws://` on a loopback address.
    url: reqwest::Url,
    api_key: String,
    /// The API secret, as the HS256 signing key.
    signing_key: EncodingKey,
    /// The API secret, as the key checking LiveKit's webhook tokens.
    verifying_key: jsonwebtoken::DecodingKey,
}

impl std::fmt::Debug for Settings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Settings")
            .field("url", &self.url.as_str())
            .field("api_key", &self.api_key)
            .finish_non_exhaustive()
    }
}

impl Settings {
    /// Reads `MUSTER_LIVEKIT_URL`, `MUSTER_LIVEKIT_API_KEY` and
    /// `MUSTER_LIVEKIT_API_SECRET`: all three, or none for no voice.
    pub fn from_env(var: impl Fn(&str) -> Option<String>) -> Result<Option<Self>> {
        let get = |name: &str| var(name).filter(|value| !value.trim().is_empty());
        match (
            get("MUSTER_LIVEKIT_URL"),
            get("MUSTER_LIVEKIT_API_KEY"),
            get("MUSTER_LIVEKIT_API_SECRET"),
        ) {
            (None, None, None) => Ok(None),
            (Some(url), Some(api_key), Some(api_secret)) => {
                Self::new(&url, api_key.trim(), &api_secret).map(Some)
            }
            _ => bail!(
                "Set all of MUSTER_LIVEKIT_URL, MUSTER_LIVEKIT_API_KEY and \
                 MUSTER_LIVEKIT_API_SECRET, or none of them"
            ),
        }
    }

    pub fn new(url: &str, api_key: &str, api_secret: &str) -> Result<Self> {
        let url = reqwest::Url::parse(url.trim())
            .map_err(|_| anyhow::anyhow!("Invalid MUSTER_LIVEKIT_URL"))?;
        let loopback = matches!(url.host_str(), Some("127.0.0.1" | "[::1]" | "localhost"));
        let scheme_ok = url.scheme() == "wss" || (url.scheme() == "ws" && loopback);
        if !scheme_ok
            || url.host_str().is_none()
            || !url.username().is_empty()
            || url.password().is_some()
            || url.query().is_some()
            || url.fragment().is_some()
        {
            bail!(
                "MUSTER_LIVEKIT_URL must be a wss:// address such as \
                 wss://voice.example.org (ws:// only on a loopback address)"
            );
        }
        if api_key.is_empty() {
            bail!("MUSTER_LIVEKIT_API_KEY must not be empty");
        }
        if api_secret.len() < MIN_SECRET_LEN {
            bail!("MUSTER_LIVEKIT_API_SECRET must be at least {MIN_SECRET_LEN} characters");
        }
        Ok(Self {
            url,
            api_key: api_key.to_owned(),
            signing_key: EncodingKey::from_secret(api_secret.as_bytes())?,
            verifying_key: jsonwebtoken::DecodingKey::from_secret(api_secret.as_bytes())?,
        })
    }

    /// The LiveKit server's HTTP address, which answers `GET /` with `200`
    /// while it is up.
    fn http_url(&self) -> reqwest::Url {
        let mut url = self.url.clone();
        let scheme = if url.scheme() == "wss" {
            "https"
        } else {
            "http"
        };
        // Both schemes are special, so switching between them cannot fail.
        url.set_scheme(scheme).expect("ws to http");
        // A directory, so RoomService paths join under it.
        if !url.path().ends_with('/') {
            let path = format!("{}/", url.path());
            url.set_path(&path);
        }
        url
    }

    /// A LiveKit access token joining `room` as `identity` for `ttl`. It
    /// may publish a microphone, which reaches only the listeners Muster
    /// subscribes to it, and may subscribe to nothing itself.
    fn token(&self, room: Uuid, identity: Uuid, ttl: Duration) -> ApiResult<String> {
        let grants = Grants {
            room_join: true,
            room: room.to_string(),
            // LiveKit grants each of these when it is absent, so every one
            // is spelled out.
            can_subscribe: false,
            can_publish: true,
            can_publish_sources: vec!["microphone"],
            can_publish_data: false,
            can_update_own_metadata: false,
        };
        self.sign(Some(identity.to_string()), ttl, grants)
            .map_err(ApiError::internal)
    }

    /// A token carrying `video` grants, signed with HS256 by `jsonwebtoken`.
    fn sign<G: Serialize>(
        &self,
        sub: Option<String>,
        ttl: Duration,
        video: G,
    ) -> jsonwebtoken::errors::Result<String> {
        let now = OffsetDateTime::now_utc().unix_timestamp();
        let claims = Claims {
            iss: &self.api_key,
            sub,
            nbf: now,
            exp: now + ttl.as_secs() as i64,
            video,
        };
        jsonwebtoken::encode(
            &Header::new(jsonwebtoken::Algorithm::HS256),
            &claims,
            &self.signing_key,
        )
    }
}

/// LiveKit's access token claims, as far as Muster uses them.
#[derive(Serialize)]
struct Claims<'a, G> {
    /// The API key the token is signed for.
    iss: &'a str,
    /// The participant's identity, the Muster user id; absent on the
    /// server's own tokens.
    #[serde(skip_serializing_if = "Option::is_none")]
    sub: Option<String>,
    nbf: i64,
    exp: i64,
    video: G,
}

/// LiveKit's video grant: what the participant may do in the room.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Grants {
    room_join: bool,
    room: String,
    can_subscribe: bool,
    can_publish: bool,
    can_publish_sources: Vec<&'static str>,
    can_publish_data: bool,
    can_update_own_metadata: bool,
}

/// A configured voice server and the client that reaches it. The address
/// is the administrator's, not a user's, so this client is not the
/// `outbound` one.
pub(crate) struct Server {
    settings: Settings,
    http: reqwest::Client,
    /// Wakes `rooms::run` early, after a change that may remove someone.
    wake: tokio::sync::Notify,
    /// Held while routing is worked out, so passes do not interleave.
    routing: tokio::sync::Mutex<()>,
    /// Whispers and broadcasts in progress.
    transmissions: transmit::Transmissions,
}

impl Server {
    pub(crate) fn new(settings: Settings, user_agent: &str) -> Result<Self> {
        let http = reqwest::Client::builder()
            .user_agent(user_agent)
            .redirect(reqwest::redirect::Policy::none())
            .build()?;
        Ok(Self {
            settings,
            http,
            wake: tokio::sync::Notify::new(),
            routing: tokio::sync::Mutex::new(()),
            transmissions: transmit::Transmissions::default(),
        })
    }
}

/// `ok`, `unavailable`, or `off` when voice is not configured. Voice is an
/// optional component, so this never makes the server unready.
pub(crate) async fn probe(state: &AppState) -> &'static str {
    let Some(server) = &state.voice else {
        return "off";
    };
    let request = server
        .http
        .get(server.settings.http_url())
        .timeout(Duration::from_secs(3))
        .send();
    match request.await {
        Ok(response) if response.status().is_success() => "ok",
        _ => "unavailable",
    }
}

pub use rooms::{reconcile, reconcile_with, run};
pub use routing::sync;

/// Asks for participants who may no longer connect to be removed now rather
/// than at the next regular pass. Call after committing such a change.
pub(crate) fn nudge(state: &AppState) {
    crate::media::nudge(state);
    if let Some(server) = &state.voice {
        server.wake.notify_one();
    }
}

pub(crate) fn router() -> Router<AppState> {
    Router::new()
        .route("/api/v1/voice/connect", post(connect))
        .route("/api/v1/voice/livekit/events", post(events::receive))
        .merge(states::router())
        .merge(transmit::router())
        .merge(nets::router())
        .merge(moderation::router())
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ConnectRequest {
    community_id: Uuid,
}

/// What a client needs to join the media server.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Descriptor {
    provider: &'static str,
    url: String,
    room: Uuid,
    identity: Uuid,
    token: String,
    #[serde(with = "time::serde::rfc3339")]
    expires_at: OffsetDateTime,
}

pub(crate) fn voice_unavailable() -> ApiError {
    ApiError::new(
        axum::http::StatusCode::SERVICE_UNAVAILABLE,
        "voice_unavailable",
        "This server has no voice server configured",
    )
}

/// `POST /api/v1/voice/connect` `{ communityId }`: a descriptor for joining
/// the community's voice room. Needs `voice.connect`.
async fn connect(
    State(state): State<AppState>,
    session: Authenticated,
    Json(input): Json<ConnectRequest>,
) -> ApiResult<Json<Descriptor>> {
    let Some(server) = &state.voice else {
        return Err(voice_unavailable());
    };
    let settings = &server.settings;
    let mut conn = state.db.acquire().await?;
    permissions::check_in_shared(
        &mut conn,
        input.community_id,
        session.user_id,
        Scope::Community,
        Need::Permission(Permission::VoiceConnect),
    )
    .await?;
    let expires_at = OffsetDateTime::now_utc() + TOKEN_TTL;
    let token = settings.token(input.community_id, session.user_id, TOKEN_TTL)?;
    Ok(Json(Descriptor {
        provider: "livekit",
        url: settings.url.to_string(),
        room: input.community_id,
        identity: session.user_id,
        token,
        expires_at,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    const SECRET: &str = "0123456789abcdef0123456789abcdef";

    fn env<'a>(pairs: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<String> + 'a {
        move |name| {
            pairs
                .iter()
                .find(|(key, _)| *key == name)
                .map(|(_, value)| value.to_string())
        }
    }

    #[test]
    fn settings_need_all_three_or_none() {
        assert!(Settings::from_env(env(&[])).unwrap().is_none());
        assert!(
            Settings::from_env(env(&[("MUSTER_LIVEKIT_URL", " ")]))
                .unwrap()
                .is_none()
        );
        assert!(Settings::from_env(env(&[("MUSTER_LIVEKIT_URL", "wss://v.example.org")])).is_err());
        let settings = Settings::from_env(env(&[
            ("MUSTER_LIVEKIT_URL", "wss://v.example.org"),
            ("MUSTER_LIVEKIT_API_KEY", " key "),
            ("MUSTER_LIVEKIT_API_SECRET", SECRET),
        ]))
        .unwrap()
        .unwrap();
        assert_eq!(settings.api_key, "key");
        assert!(!format!("{settings:?}").contains(SECRET));
    }

    #[test]
    fn settings_validation() {
        for good in [
            "wss://voice.example.org",
            "wss://voice.example.org:7881/",
            "ws://127.0.0.1:7880",
            "ws://localhost:7880",
        ] {
            assert!(Settings::new(good, "key", SECRET).is_ok(), "{good}");
        }
        for bad in [
            "ws://voice.example.org",
            "https://voice.example.org",
            "wss://user@voice.example.org",
            "wss://voice.example.org/?q",
            "voice.example.org",
        ] {
            assert!(Settings::new(bad, "key", SECRET).is_err(), "{bad}");
        }
        assert!(Settings::new("wss://v.example.org", "", SECRET).is_err());
        assert!(Settings::new("wss://v.example.org", "key", "short").is_err());
    }

    #[test]
    fn probe_address() {
        let settings = Settings::new("wss://v.example.org:7881", "key", SECRET).unwrap();
        assert_eq!(settings.http_url().as_str(), "https://v.example.org:7881/");
        let settings = Settings::new("ws://127.0.0.1:7880", "key", SECRET).unwrap();
        assert_eq!(settings.http_url().as_str(), "http://127.0.0.1:7880/");
    }

    /// The claims of `token`, checked against `secret` and `key` as LiveKit does.
    fn verify(token: &str, key: &str, secret: &str) -> Option<serde_json::Value> {
        let mut validation = jsonwebtoken::Validation::new(jsonwebtoken::Algorithm::HS256);
        validation.set_issuer(&[key]);
        validation.validate_nbf = true;
        jsonwebtoken::decode::<serde_json::Value>(
            token,
            &jsonwebtoken::DecodingKey::from_secret(secret.as_bytes()).unwrap(),
            &validation,
        )
        .ok()
        .map(|data| data.claims)
    }

    #[test]
    fn tokens_join_one_room_without_subscribing() {
        let settings = Settings::new("wss://v.example.org", "key", SECRET).unwrap();
        let (room, identity) = (Uuid::now_v7(), Uuid::now_v7());
        let token = settings.token(room, identity, TOKEN_TTL).unwrap();
        let claims = verify(&token, "key", SECRET).unwrap();
        assert_eq!(claims["sub"], identity.to_string());
        let now = OffsetDateTime::now_utc().unix_timestamp();
        let exp = claims["exp"].as_i64().unwrap();
        assert!(exp > now && exp <= now + TOKEN_TTL.as_secs() as i64);
        // Exactly these grants: a microphone at most, nothing to subscribe
        // to or administer.
        assert_eq!(
            claims["video"],
            serde_json::json!({
                "roomJoin": true,
                "room": room.to_string(),
                "canSubscribe": false,
                "canPublish": true,
                "canPublishSources": ["microphone"],
                "canPublishData": false,
                "canUpdateOwnMetadata": false,
            })
        );
        // Another secret or key does not verify it.
        assert!(verify(&token, "key", "fedcba9876543210fedcba9876543210").is_none());
        assert!(verify(&token, "other", SECRET).is_none());
    }
}
