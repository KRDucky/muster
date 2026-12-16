//! The connection test apps run to recommend a voice quality preset, the
//! way OBS's auto-configuration measures before it picks a bitrate:
//!
//! - `POST /api/v1/voice/bandwidth-test` with up to `MAX_CHUNK` raw bytes:
//!   `{ bytes, micros }`, how long the server spent receiving them. Apps send
//!   chunks one after another for a few seconds and add them up.
//! - `GET /api/v1/voice/bandwidth-test`: `204`, for round-trip times.
//!
//! Both need a session and are limited per account, so neither can be used
//! to soak the server's bandwidth. Neither needs the media engine.

use std::time::{Duration, Instant};

use axum::{Router, body::Body, http::StatusCode, routing::get};
use futures_util::StreamExt;
use serde::Serialize;
use uuid::Uuid;

use crate::{
    AppState,
    api::{ApiError, ApiResult, Json},
    auth::Authenticated,
    rate_limit::Limiter,
};

/// The most one upload may carry.
pub(crate) const MAX_CHUNK: usize = 256 * 1024;
/// Uploads and pings one account may make per `WINDOW`. The web app's test
/// sends at most 16 uploads (`connectionTest.ts` `MAX_CHUNKS`), so two fit.
const UPLOADS: u32 = 40;
const PINGS: u32 = 60;
const WINDOW: Duration = Duration::from_secs(60);

pub(super) fn router() -> Router<AppState> {
    Router::new().route("/api/v1/voice/bandwidth-test", get(ping).post(upload))
}

#[derive(Serialize)]
struct Received {
    bytes: usize,
    /// From the first chunk arriving to the last.
    micros: u64,
}

fn limited(limiter: &Limiter<Uuid>, user: Uuid) -> ApiResult<()> {
    if limiter.hit(user) {
        Ok(())
    } else {
        Err(ApiError::rate_limited())
    }
}

async fn ping(session: Authenticated) -> ApiResult<StatusCode> {
    static PINGED: Limiter<Uuid> = Limiter::new(PINGS, WINDOW);
    limited(&PINGED, session.user_id)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn upload(session: Authenticated, body: Body) -> ApiResult<Json<Received>> {
    static UPLOADED: Limiter<Uuid> = Limiter::new(UPLOADS, WINDOW);
    limited(&UPLOADED, session.user_id)?;
    let mut stream = body.into_data_stream();
    let mut bytes = 0_usize;
    let mut started: Option<Instant> = None;
    while let Some(chunk) = stream.next().await {
        let chunk = chunk
            .map_err(|_| ApiError::invalid_request("The upload ended before it was complete"))?;
        started.get_or_insert_with(Instant::now);
        bytes = bytes.saturating_add(chunk.len());
        if bytes > MAX_CHUNK {
            return Err(ApiError::new(
                StatusCode::PAYLOAD_TOO_LARGE,
                "payload_too_large",
                "At most 256 KiB per upload",
            ));
        }
    }
    let micros = started.map_or(0, |at| {
        u64::try_from(at.elapsed().as_micros()).unwrap_or(u64::MAX)
    });
    Ok(Json(Received { bytes, micros }))
}
