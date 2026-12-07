//! LiveKit's webhooks: `POST /api/v1/voice/livekit/events`.
//!
//! LiveKit signs each delivery with a token made from the same API key and
//! secret Muster uses, carrying a SHA-256 of the body. Muster checks both,
//! then works out routing again for the room the event is about, so someone
//! who just connected or published their microphone is heard within
//! moments rather than at the next room check. Events say only that
//! something changed; what Muster does is decided from LiveKit's and
//! Muster's own state, never from an event's contents.

use axum::{
    body::Bytes,
    extract::State,
    http::{HeaderMap, StatusCode, header},
};
use base64::Engine;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::{
    AppState,
    api::{ApiError, ApiResult},
};

#[derive(Deserialize)]
struct Claims {
    sha256: String,
}

#[derive(Deserialize)]
struct Event {
    event: String,
    room: Option<Room>,
}

#[derive(Deserialize)]
struct Room {
    name: String,
}

pub(super) async fn receive(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> ApiResult<StatusCode> {
    let Some(server) = &state.voice else {
        return Err(super::voice_unavailable());
    };
    let token = headers
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .map(|value| value.strip_prefix("Bearer ").unwrap_or(value))
        .ok_or_else(ApiError::unauthorized)?;
    let mut validation = jsonwebtoken::Validation::new(jsonwebtoken::Algorithm::HS256);
    validation.set_issuer(&[&server.settings.api_key]);
    validation.set_required_spec_claims(&["exp", "iss"]);
    let claims = jsonwebtoken::decode::<Claims>(token, &server.settings.verifying_key, &validation)
        .map_err(|_| ApiError::unauthorized())?
        .claims;
    let digest = base64::engine::general_purpose::STANDARD.encode(Sha256::digest(&body));
    if claims.sha256 != digest {
        return Err(ApiError::unauthorized());
    }
    let event: Event =
        serde_json::from_slice(&body).map_err(|_| ApiError::invalid_request("Invalid event"))?;
    let community = event.room.and_then(|room| Uuid::parse_str(&room.name).ok());
    if let Some(community) = community {
        match event.event.as_str() {
            "participant_joined" | "track_published" | "track_unpublished" => {
                super::routing::resync(&state, community);
            }
            "participant_left" | "participant_connection_aborted" => {
                super::routing::resync(&state, community);
                // Takes them out of their channel once the grace is over.
                super::nudge(&state);
            }
            _ => {}
        }
    }
    Ok(StatusCode::OK)
}
