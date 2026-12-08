//! Voice: who may connect, who is in which channel, and who hears whom
//! (`docs/backend/MEDIA.md`).
//!
//! Media flows through Muster's own engine (`crate::media`, mediasoup run
//! in-process). Members create transports and send their microphone through
//! the media API; they never choose what they receive. `routing` decides,
//! for every microphone, who hears it, and applies that by pausing and
//! resuming the consumers the engine made, paused, for every listener.
//!
//! Members who may no longer connect (kicked, banned, left, lost
//! `voice.connect`, community suspended or deleted) lose their transports
//! through `rooms::run`, at once after a nudge and every few seconds
//! otherwise.
//!
//! Voice is optional. Without the media engine (`MUSTER_MEDIA_LISTEN_IP`)
//! the voice endpoints answer `503`.

mod moderation;
mod nets;
mod rooms;
mod routing;
mod states;
mod transmit;

use std::sync::Arc;

use axum::Router;

use crate::{AppState, api::ApiError, media::Media};

/// The media engine and the state routing keeps beside it.
pub(crate) struct Server {
    pub(crate) media: Arc<Media>,
    /// Wakes `rooms::run` early, after a change that may remove someone.
    wake: tokio::sync::Notify,
    /// Held while routing is worked out, so passes do not interleave.
    routing: tokio::sync::Mutex<()>,
    /// Whispers and broadcasts in progress.
    transmissions: transmit::Transmissions,
}

impl Server {
    pub(crate) fn new(media: Arc<Media>) -> Self {
        Self {
            media,
            wake: tokio::sync::Notify::new(),
            routing: tokio::sync::Mutex::new(()),
            transmissions: transmit::Transmissions::default(),
        }
    }
}

pub use rooms::{reconcile, reconcile_with, run};
pub use routing::sync;
pub(crate) use routing::{may_send, resync};

/// Asks for members who may no longer connect to be removed now rather
/// than at the next regular pass. Call after committing such a change.
pub(crate) fn nudge(state: &AppState) {
    if let Some(server) = &state.voice {
        server.wake.notify_one();
    }
}

pub(crate) fn router() -> Router<AppState> {
    Router::new()
        .merge(states::router())
        .merge(transmit::router())
        .merge(nets::router())
        .merge(moderation::router())
}

pub(crate) fn voice_unavailable() -> ApiError {
    ApiError::new(
        axum::http::StatusCode::SERVICE_UNAVAILABLE,
        "voice_unavailable",
        "This server has no media engine configured",
    )
}
