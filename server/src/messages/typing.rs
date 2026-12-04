//! Typing indicators: nothing is stored. A member who is writing in a
//! channel posts `typing` about every 3 seconds; the others who can view the
//! channel get `typing.started` and show it for about 10 seconds unless it
//! is renewed, or until that member's message arrives.

use std::{
    sync::{Mutex, OnceLock},
    time::Duration,
};

use axum::{
    extract::{Path, State},
    http::StatusCode,
};
use serde_json::json;
use uuid::Uuid;

use super::{archived, audience, channel, is_archived, posting_permission};
use crate::{
    AppState,
    api::{ApiError, ApiResult},
    auth::Authenticated,
    permissions::{self, Need, Scope},
    rate_limit::FixedWindow,
};

/// At most one `typing.started` per member and channel in this window;
/// clients renew more often than this, and the extra calls are dropped.
const RENEW: Duration = Duration::from_secs(5);
/// Calls per member per `CALL_WINDOW`, across channels (`429` beyond).
const CALL_LIMIT: u32 = 20;
const CALL_WINDOW: Duration = Duration::from_secs(10);

fn allowed<K: std::hash::Hash + Eq>(
    limiter: &'static OnceLock<Mutex<FixedWindow<K>>>,
    limit: u32,
    window: Duration,
    key: K,
) -> bool {
    limiter
        .get_or_init(|| Mutex::new(FixedWindow::new(limit, window)))
        .lock()
        .is_ok_and(|mut limiter| limiter.hit(key))
}

/// `POST /api/v1/channels/{id}/typing`: the caller is writing in the
/// channel. Needs the permission to post there; `204`.
pub(super) async fn typing(
    State(state): State<AppState>,
    session: Authenticated,
    Path(id): Path<Uuid>,
) -> ApiResult<StatusCode> {
    static CALLS: OnceLock<Mutex<FixedWindow<Uuid>>> = OnceLock::new();
    static SHOWN: OnceLock<Mutex<FixedWindow<(Uuid, Uuid)>>> = OnceLock::new();

    let mut tx = state.db.begin().await?;
    let (community, kind, _) = channel(&mut tx, id).await?;
    let membership = permissions::check_in_shared(
        &mut tx,
        community,
        session.user_id,
        Scope::Channel(id),
        Need::Active,
    )
    .await?;
    if !membership.has(posting_permission(&kind)?) {
        return Err(ApiError::forbidden());
    }
    if is_archived(&mut tx, id).await? {
        return Err(archived());
    }
    tx.commit().await?;
    if !allowed(&CALLS, CALL_LIMIT, CALL_WINDOW, session.user_id) {
        return Err(ApiError::rate_limited());
    }
    if allowed(&SHOWN, 1, RENEW, (session.user_id, id)) {
        let mut viewers = audience(&state, community, id).await;
        viewers.retain(|viewer| *viewer != session.user_id);
        state.realtime.send(
            &viewers,
            &json!({ "type": "typing.started", "channelId": id, "userId": session.user_id }),
        );
    }
    Ok(StatusCode::NO_CONTENT)
}
