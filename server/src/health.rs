use axum::{extract::State, http::StatusCode};
use serde_json::{Value, json};
use std::time::Duration;
use tokio::time::timeout;

use crate::{AppState, api::Json};

pub async fn live() -> Json<Value> {
    Json(json!({
        "status": "ok",
        "service": "muster-server",
        "version": env!("CARGO_PKG_VERSION")
    }))
}

pub async fn ready(State(state): State<AppState>) -> (StatusCode, Json<Value>) {
    let (database, storage, voice) = tokio::join!(
        timeout(
            Duration::from_secs(3),
            sqlx::query("SELECT 1").execute(&state.db)
        ),
        timeout(Duration::from_secs(3), state.storage.check()),
        crate::voice::probe(&state)
    );
    let media = state
        .media
        .as_deref()
        .map_or("off", crate::media::Media::probe);

    let database_ok = matches!(database, Ok(Ok(_)));
    let storage_ok = matches!(storage, Ok(Ok(_)));

    let ready = database_ok && storage_ok;

    let status = if ready {
        StatusCode::OK
    } else {
        StatusCode::SERVICE_UNAVAILABLE
    };

    (
        status,
        Json(json!({
            "status": if ready { "ready" } else { "unavailable" },
            "database": if database_ok { "ok" } else { "unavailable" },
            "storage": if storage_ok { "ok" } else { "unavailable" },
            // Optional: reported, but never makes the server unready.
            "voice": voice,
            "media": media
        })),
    )
}
