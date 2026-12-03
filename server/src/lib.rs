//! Muster server library: a modular monolith.
//!
//! `main.rs` only parses the command line and calls into this crate, so every
//! route can be exercised by in-process HTTP tests. Module boundaries are
//! documented in `docs/backend/ARCHITECTURE.md`.

mod admin_web;
pub mod api;
pub mod audit;
pub mod auth;
pub mod bootstrap;
mod capabilities;
pub mod communities;
pub mod config;
pub mod db;
pub mod discovery;
mod health;
pub mod instance;
mod invite_code;
mod metadata;
pub mod permissions;
mod rate_limit;
pub mod registration;
pub mod storage;
pub mod users;

use axum::{Router, extract::DefaultBodyLimit, routing::get};
use ipnet::IpNet;
use opendal::Operator;
use sqlx::PgPool;
use std::sync::Arc;
use tower_http::trace::TraceLayer;
use uuid::Uuid;

/// Largest JSON request body accepted by the API. Upload routes will set their
/// own limits when they exist.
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
}

impl AppState {
    pub async fn new(
        db: PgPool,
        storage: Operator,
        instance_id: Uuid,
        trusted_proxies: Vec<IpNet>,
    ) -> anyhow::Result<Self> {
        let dummy_hash = auth::dummy_hash().await?;
        Ok(Self {
            db,
            storage,
            instance_id,
            trusted_proxies: trusted_proxies.into(),
            dummy_hash: dummy_hash.into(),
        })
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
        .merge(auth::router())
        .merge(registration::router())
        .merge(instance::router())
        .merge(communities::router())
        .merge(permissions::router())
        .merge(admin_web::router())
        .fallback(api::not_found)
        .method_not_allowed_fallback(api::method_not_allowed)
        .layer(DefaultBodyLimit::max(MAX_JSON_BODY_BYTES))
        .layer(axum::middleware::from_fn(api::default_headers))
        .layer(TraceLayer::new_for_http())
        .with_state(state)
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
