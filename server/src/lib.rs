//! Muster server library: a modular monolith.
//!
//! `main.rs` only parses the command line and calls into this crate, so every
//! route can be exercised by in-process HTTP tests. Module boundaries are
//! documented in `docs/backend/ARCHITECTURE.md`.

pub mod activitypub;
mod admin_web;
pub mod announce;
pub mod api;
pub mod audit;
pub mod auth;
pub mod automations;
mod availability;
pub mod bootstrap;
mod bots;
pub mod calls;
mod capabilities;
pub mod communities;
pub mod config;
pub mod db;
pub mod discovery;
mod documents;
mod emotes;
mod events;
pub mod files;
mod forms;
mod health;
pub mod hls;
mod ics;
pub mod instance;
pub mod interconnect;
mod invite_code;
pub mod keys;
pub mod media;
pub mod messages;
mod metadata;
pub mod notifications;
pub mod outbound;
mod pages;
pub(crate) mod pause;
pub mod permissions;
mod polls;
mod rate_limit;
pub mod realtime;
pub mod registration;
pub mod steam;
pub mod storage;
pub mod streams;
mod tasks;
#[cfg(test)]
mod testkit;
pub mod users;
pub mod voice;
pub mod web;
pub mod webhooks;

use axum::{Router, extract::DefaultBodyLimit, routing::get};
use ipnet::IpNet;
use opendal::Operator;
use sqlx::PgPool;
use std::sync::Arc;
use tower_http::trace::TraceLayer;
use uuid::Uuid;

/// How this server names itself in requests it makes.
const USER_AGENT: &str = concat!("muster/", env!("CARGO_PKG_VERSION"));

/// Largest JSON request body accepted by the API. Upload routes (attachments,
/// emotes) stream a raw `Body` and check their own size.
pub const MAX_JSON_BODY_BYTES: usize = 8192;

/// Shared state for every route. Cloning is cheap: each field is a handle.
#[derive(Clone)]
pub struct AppState {
    pub db: PgPool,
    pub storage: Operator,
    pub instance_id: Uuid,
    /// Reverse proxies whose `X-Forwarded-For` is believed; see `api::ClientIp`.
    pub trusted_proxies: Arc<[IpNet]>,
    /// Hash verified against when a login names an unknown account, so that
    /// unknown and known usernames take the same time to reject.
    dummy_hash: Arc<str>,
    /// Steam's OpenID endpoint and the client that confirms assertions.
    steam: steam::Verifier,
    /// This server's public origin (`MUSTER_PUBLIC_URL`), without the
    /// trailing slash; sign-in features that name the server need it.
    public_origin: Option<Arc<str>>,
    /// Explicit opt-in to read-only ActivityPub discovery; not federation yet.
    activitypub_preview: Option<activitypub::Preview>,
    /// Open realtime connections and their event queues.
    realtime: Arc<realtime::Hub>,
    /// Where Discord templates are fetched from, if anywhere.
    discord: communities::discord::Templates,
    /// The client for addresses others chose (`outbound`), and whether it
    /// may reach local addresses (`MUSTER_OUTBOUND_ALLOW_LOCAL`).
    outbound: reqwest::Client,
    outbound_allow_local: bool,
    /// Voice and its media engine, when configured (`MUSTER_MEDIA_*`).
    voice: Option<Arc<voice::Server>>,
    /// Private 1:1 calls in progress, and the ICE servers they use.
    calls: Arc<calls::Calls>,
    /// Where external stream players may be embedded from.
    embed_origins: streams::EmbedOrigins,
    /// HLS broadcasts through MediaMTX, when configured.
    pub(crate) hls: Option<Arc<hls::Broadcasts>>,
    /// The web client to serve, when `MUSTER_WEB_ROOT` is set.
    web: Option<web::Web>,
    /// Woken when an administrator turns public listing on or off, so the
    /// indexers in `MUSTER_DISCOVERY_INDEXERS` hear about it (`announce`).
    listing_changed: Arc<tokio::sync::Notify>,
    /// One community per server (self-hosted): only an instance
    /// administrator creates it, and never a second. On by default.
    pub(crate) single_community: bool,
    /// The operator's voice bitrate ceiling, in kbps (`MUSTER_MAX_AUDIO_KBPS`).
    pub(crate) max_audio_kbps: u32,
    /// Where users get this build's source code (`MUSTER_SOURCE_URL`).
    pub(crate) source_url: Arc<str>,
}

impl AppState {
    pub async fn new(
        db: PgPool,
        storage: Operator,
        instance_id: Uuid,
        trusted_proxies: Vec<IpNet>,
    ) -> anyhow::Result<Self> {
        let dummy_hash = auth::dummy_hash().await?;
        let realtime = Arc::new(realtime::Hub::default());
        realtime::spawn_listener(db.clone(), realtime.clone());
        Ok(Self {
            db,
            storage,
            instance_id,
            trusted_proxies: trusted_proxies.into(),
            dummy_hash: dummy_hash.into(),
            steam: steam::Verifier::new()?,
            public_origin: None,
            activitypub_preview: None,
            realtime,
            discord: communities::discord::Templates::new(
                Some(reqwest::Url::parse(
                    communities::discord::DISCORD_TEMPLATES,
                )?),
                false,
            )?,
            outbound: outbound::client(USER_AGENT, false)?,
            outbound_allow_local: false,
            voice: None,
            calls: Arc::default(),
            embed_origins: streams::EmbedOrigins::default(),
            hls: None,
            web: None,
            listing_changed: Arc::default(),
            single_community: true,
            max_audio_kbps: voice::quality::DEFAULT_CEILING_KBPS,
            source_url: config::DEFAULT_SOURCE_URL.into(),
        })
    }

    /// Sets the origin clients reach this server at (`MUSTER_PUBLIC_URL`).
    pub fn with_public_url(mut self, url: Option<reqwest::Url>) -> Self {
        self.public_origin = url.map(|url| url.origin().ascii_serialization().into());
        self
    }

    /// Configures the opt-in ActivityPub discovery preview.
    pub fn with_activitypub_preview(mut self, preview: Option<activitypub::Preview>) -> Self {
        self.activitypub_preview = preview;
        self
    }

    /// Sets where Discord templates are fetched from (`MUSTER_DISCORD_TEMPLATES`);
    /// `None` turns fetching off.
    pub fn with_discord_templates(mut self, endpoint: Option<reqwest::Url>) -> Self {
        self.discord.endpoint = endpoint;
        self
    }

    /// Lets requests to addresses others chose reach `http://` and private
    /// addresses (`MUSTER_OUTBOUND_ALLOW_LOCAL`). Development and tests only.
    pub fn with_local_outbound(mut self) -> anyhow::Result<Self> {
        self.discord = communities::discord::Templates::new(self.discord.endpoint.clone(), true)?;
        self.outbound = outbound::client(USER_AGENT, true)?;
        self.outbound_allow_local = true;
        Ok(self)
    }

    /// Sets the media engine (`MUSTER_MEDIA_*`, started with
    /// `media::Media::start`), which turns voice on; `None` leaves it off.
    pub fn with_media(mut self, media: Option<Arc<media::Media>>) -> Self {
        self.voice = media.map(|media| Arc::new(voice::Server::new(media)));
        self
    }

    /// Sets the STUN and TURN servers private calls use
    /// (`MUSTER_STUN_URLS`, `MUSTER_TURN_URLS`, `MUSTER_TURN_SECRET`).
    pub fn with_calls(mut self, settings: calls::Settings) -> Self {
        self.calls = Arc::new(calls::Calls::new(settings));
        self
    }

    /// Sets where external stream players may be embedded from
    /// (`MUSTER_EMBED_ORIGINS`, besides the built-in players).
    pub fn with_embed_origins(mut self, origins: streams::EmbedOrigins) -> Self {
        self.embed_origins = origins;
        self
    }

    /// Serves this web client on every path no API route takes
    /// (`MUSTER_WEB_ROOT`).
    pub fn with_web(mut self, web: Option<web::Web>) -> Self {
        self.web = web;
        self
    }

    /// Sets where HLS broadcasts are published and watched
    /// (`MUSTER_HLS_RTSP_URL`, `MUSTER_HLS_PUBLIC_URL`).
    pub fn with_hls(mut self, settings: Option<hls::Settings>) -> Self {
        self.hls = settings.map(|settings| Arc::new(hls::Broadcasts::new(settings)));
        self
    }

    /// The HLS broadcasts, when MediaMTX is configured.
    pub fn hls(&self) -> Option<&Arc<hls::Broadcasts>> {
        self.hls.as_ref()
    }

    /// The media engine, when voice is on.
    pub(crate) fn media(&self) -> Option<&media::Media> {
        self.voice.as_deref().map(|server| &*server.media)
    }

    /// While `user` has no socket, holds their return as closing their
    /// media does (`realtime::Hub::hold_if_gone`). Exposed for tests.
    #[doc(hidden)]
    pub fn hold_return(&self, user: Uuid) -> Option<impl Sized + '_> {
        self.realtime.hold_if_gone(user, self.realtime.epoch(user))
    }

    /// Queues `events` for `user`'s sockets, then closes them as a
    /// revocation does, with nothing run in between. Exposed for tests.
    #[doc(hidden)]
    pub fn queue_then_close(&self, user: Uuid, events: &[serde_json::Value]) {
        for event in events {
            self.realtime.send(&[user], event);
        }
        self.realtime.close_user(user);
    }

    /// Sets the operator's voice bitrate ceiling (`MUSTER_MAX_AUDIO_KBPS`).
    pub fn with_max_audio_kbps(mut self, kbps: u32) -> Self {
        self.max_audio_kbps = kbps;
        self
    }

    /// Sets where users get this build's source code (`MUSTER_SOURCE_URL`).
    pub fn with_source_url(mut self, url: &reqwest::Url) -> Self {
        self.source_url = url.as_str().into();
        self
    }

    /// Turns the one-community rule off, for tests that need several
    /// communities. Production always keeps it on.
    #[doc(hidden)]
    pub fn with_single_community(mut self, on: bool) -> Self {
        self.single_community = on;
        self
    }

    /// Points Steam sign-in at a stand-in OpenID provider. For tests only:
    /// production always uses Steam's endpoint.
    #[doc(hidden)]
    pub fn with_steam_endpoint(mut self, endpoint: reqwest::Url) -> Self {
        self.steam.endpoint = endpoint;
        self
    }
}

/// Lets `api::ClientIp` read the trusted proxy list from this state.
impl axum::extract::FromRef<AppState> for Arc<[IpNet]> {
    fn from_ref(state: &AppState) -> Self {
        state.trusted_proxies.clone()
    }
}

/// Builds the complete HTTP application.
pub fn app(state: AppState) -> Router {
    Router::new()
        .route("/health/live", get(health::live))
        .route("/health/ready", get(health::ready))
        .route("/api/capabilities", get(capabilities::capabilities))
        .route("/source", get(capabilities::source))
        .merge(auth::router())
        .merge(
            // Account and identity routes refuse bot tokens.
            Router::new()
                .merge(auth::account_router())
                .merge(registration::router())
                .merge(steam::router())
                .merge(keys::router())
                .merge(bots::router())
                .route_layer(axum::middleware::from_fn_with_state(
                    state.clone(),
                    auth::people_only,
                )),
        )
        .merge(bots::community_router())
        .merge(automations::router())
        .merge(voice::router())
        .merge(calls::router())
        .merge(streams::router())
        .merge(hls::router())
        .merge(media::router())
        .merge(interconnect::router())
        .merge(activitypub::router())
        .merge(realtime::router())
        .merge(messages::router())
        .merge(notifications::router())
        .merge(files::router())
        .merge(emotes::router())
        .merge(documents::router())
        .merge(pages::router())
        .merge(polls::router())
        .merge(availability::router())
        .merge(forms::router())
        .merge(tasks::router())
        .merge(events::router())
        .merge(instance::router())
        .merge(communities::router())
        .merge(webhooks::router())
        .merge(permissions::router())
        .merge(admin_web::router())
        .fallback(web::fallback)
        .method_not_allowed_fallback(api::method_not_allowed)
        .layer(DefaultBodyLimit::max(MAX_JSON_BODY_BYTES))
        .layer(axum::middleware::from_fn(api::default_headers))
        .layer(api::cors::layer())
        .layer(TraceLayer::new_for_http())
        .with_state(state)
}

/// Drives `server`, whose graceful shutdown waits on `stopped`, until it
/// ends, `signal` asks it to stop (then until it has drained), or `died`
/// (a media worker died, even during that drain): then it is given
/// `grace` to drain and an error is returned whatever is still open, so
/// the process exits for its service manager to restart it with working
/// voice.
pub async fn serve_until(
    server: impl std::future::Future<Output = std::io::Result<()>>,
    stopped: tokio::sync::oneshot::Sender<()>,
    signal: impl std::future::Future<Output = ()>,
    died: impl std::future::Future<Output = ()>,
    grace: std::time::Duration,
) -> anyhow::Result<()> {
    tokio::pin!(server, died);
    tokio::select! {
        result = &mut server => return Ok(result?),
        () = signal => {
            let _ = stopped.send(());
            tokio::select! {
                result = &mut server => return Ok(result?),
                () = &mut died => {}
            }
        }
        () = &mut died => {
            let _ = stopped.send(());
        }
    }
    let drained = match tokio::time::timeout(grace, server).await {
        Ok(drained) => drained,
        Err(_) => {
            tracing::warn!("Connections still open; exiting anyway");
            Ok(())
        }
    };
    let error = match drained {
        Ok(()) => anyhow::anyhow!("A media worker died"),
        Err(error) => anyhow::Error::from(error).context("A media worker died"),
    };
    Err(error)
}

/// Resolves when the process is asked to stop (Ctrl-C, or SIGTERM on Unix).
pub async fn shutdown_signal() {
    #[cfg(unix)]
    {
        let mut terminate =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
                .expect("Failed to register SIGTERM handler");

        tokio::select! {
            _ = tokio::signal::ctrl_c() => {},
            _ = terminate.recv() => {},
        }
    }

    #[cfg(not(unix))]
    {
        let _ = tokio::signal::ctrl_c().await;
    }

    tracing::info!("Shutdown requested");
}

#[cfg(test)]
mod serve_tests {
    use std::time::Duration;

    /// After a worker dies, a connection that never closes does not keep
    /// the process running with broken voice.
    #[tokio::test]
    async fn a_dead_worker_stops_despite_open_connections() {
        let (stop, _stopped) = tokio::sync::oneshot::channel();
        // A server whose graceful shutdown never finishes draining.
        let server = std::future::pending::<std::io::Result<()>>();
        let ended = tokio::time::timeout(
            Duration::from_secs(2),
            super::serve_until(
                server,
                stop,
                std::future::pending(),
                async {},
                Duration::from_millis(100),
            ),
        )
        .await
        .expect("stopped within the grace");
        assert!(ended.is_err(), "exits with an error for a restart");
    }

    /// A worker dying while the server drains after a signal still bounds
    /// the drain.
    #[tokio::test]
    async fn a_death_during_the_drain_still_stops() {
        let (stop, _stopped) = tokio::sync::oneshot::channel();
        let server = std::future::pending::<std::io::Result<()>>();
        let ended = tokio::time::timeout(
            Duration::from_secs(2),
            super::serve_until(
                server,
                stop,
                async {},
                tokio::time::sleep(Duration::from_millis(50)),
                Duration::from_millis(100),
            ),
        )
        .await
        .expect("stopped within the grace");
        assert!(ended.is_err(), "exits with an error for a restart");
    }

    /// An error from the server while it drains after a death is kept.
    #[tokio::test]
    async fn a_drain_error_after_a_death_is_kept() {
        let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
        let server = async move {
            let _ = stopped.await;
            Err(std::io::Error::other("accept failed"))
        };
        let ended = super::serve_until(
            server,
            stop,
            std::future::pending(),
            async {},
            Duration::from_secs(1),
        )
        .await
        .unwrap_err();
        let shown = format!("{ended:#}");
        assert!(shown.contains("accept failed"), "{shown}");
        assert!(shown.contains("A media worker died"), "{shown}");
    }

    /// A normal stop still waits for the server to drain.
    #[tokio::test]
    async fn a_signal_waits_for_the_drain() {
        let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
        let server = async move {
            let _ = stopped.await;
            tokio::time::sleep(Duration::from_millis(200)).await;
            Ok(())
        };
        let started = std::time::Instant::now();
        super::serve_until(
            server,
            stop,
            async {},
            std::future::pending(),
            Duration::from_millis(10),
        )
        .await
        .unwrap();
        assert!(started.elapsed() >= Duration::from_millis(200));
    }
}
