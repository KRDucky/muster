//! Radio nets: channels of type `net` that nobody joins. Members monitor a
//! net to hear it, wherever they sit in voice, and transmit on it with a
//! held key (`POST /api/v1/voice/transmit { target: { type: "net", netId } }`).
//!
//! Monitoring needs `net.monitor` on the net and transmitting `net.transmit`
//! there, both checked again on every routing pass. A monitored net is
//! heard only while the monitor is in a voice channel of its community.

use axum::{
    Router,
    extract::State,
    http::StatusCode,
    routing::{get, put},
};
use serde_json::json;
use uuid::Uuid;

use crate::{
    AppState,
    api::{ApiError, ApiResult, Json, Path},
    auth::Authenticated,
    permissions::{self, Need, Permission, Scope},
};

pub(super) fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/api/v1/voice/nets/{id}/monitor",
            put(monitor).delete(unmonitor),
        )
        .route("/api/v1/voice/nets/monitoring", get(monitoring))
}

/// The community of net `id`, if it is one.
async fn net_community(state: &AppState, id: Uuid) -> ApiResult<Uuid> {
    let community: Option<Option<Uuid>> =
        sqlx::query_scalar("SELECT community_id FROM channels WHERE id = $1 AND type = 'net'")
            .bind(id)
            .fetch_optional(&state.db)
            .await?;
    community.flatten().ok_or_else(ApiError::not_found)
}

/// `PUT /api/v1/voice/nets/{id}/monitor`: hear net `id` while in voice.
/// Needs `net.monitor` there. `204`.
async fn monitor(
    State(state): State<AppState>,
    session: Authenticated,
    Path(id): Path<Uuid>,
) -> ApiResult<StatusCode> {
    let community = net_community(&state, id).await?;
    let mut conn = state.db.acquire().await?;
    permissions::check_in_shared(
        &mut conn,
        community,
        session.user_id,
        Scope::Channel(id),
        Need::Permission(Permission::NetMonitor),
    )
    .await?;
    sqlx::query(
        "INSERT INTO net_monitors (user_id, community_id, channel_id) VALUES ($1, $2, $3)
         ON CONFLICT DO NOTHING",
    )
    .bind(session.user_id)
    .bind(community)
    .bind(id)
    .execute(&mut *conn)
    .await?;
    super::routing::resync(&state, community);
    Ok(StatusCode::NO_CONTENT)
}

/// `DELETE /api/v1/voice/nets/{id}/monitor`: stop hearing net `id`.
/// `204`, also when not monitoring it.
async fn unmonitor(
    State(state): State<AppState>,
    session: Authenticated,
    Path(id): Path<Uuid>,
) -> ApiResult<StatusCode> {
    let gone: Option<Uuid> = sqlx::query_scalar(
        "DELETE FROM net_monitors WHERE user_id = $1 AND channel_id = $2 RETURNING community_id",
    )
    .bind(session.user_id)
    .bind(id)
    .fetch_optional(&state.db)
    .await?;
    if let Some(community) = gone {
        super::routing::resync(&state, community);
    }
    Ok(StatusCode::NO_CONTENT)
}

/// `GET /api/v1/voice/nets/monitoring`: the nets the caller monitors.
async fn monitoring(
    State(state): State<AppState>,
    session: Authenticated,
) -> ApiResult<Json<serde_json::Value>> {
    let rows: Vec<(Uuid, Uuid)> = sqlx::query_as(
        "SELECT community_id, channel_id FROM net_monitors WHERE user_id = $1
         ORDER BY created_at, channel_id",
    )
    .bind(session.user_id)
    .fetch_all(&state.db)
    .await?;
    let items: Vec<_> = rows
        .into_iter()
        .map(|(community, channel)| json!({ "communityId": community, "netId": channel }))
        .collect();
    Ok(Json(json!({ "items": items })))
}

/// Everyone monitoring `net`.
pub(super) async fn monitors(state: &AppState, net: Uuid) -> sqlx::Result<Vec<Uuid>> {
    sqlx::query_scalar("SELECT user_id FROM net_monitors WHERE channel_id = $1")
        .bind(net)
        .fetch_all(&state.db)
        .await
}
