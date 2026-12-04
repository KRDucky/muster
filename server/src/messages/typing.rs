//! Typing indicators: nothing is stored. A member who is writing in a
//! channel posts `typing` about every 3 seconds; the others who can view the
//! channel get `typing.started` and show it for about 10 seconds unless it
//! is renewed, or until that member's message arrives.

use std::{
    collections::HashMap,
    sync::{Mutex, OnceLock},
    time::{Duration, Instant},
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

/// When each member last had `typing.started` sent for each channel.
#[derive(Default)]
struct LastShown(HashMap<(Uuid, Uuid), Instant>);

impl LastShown {
    /// Whether to send for `key` at `now`: not within `RENEW` of the last
    /// time. Forgets entries older than that as the map grows.
    fn show(&mut self, key: (Uuid, Uuid), now: Instant) -> bool {
        if let Some(last) = self.0.get(&key)
            && now.duration_since(*last) < RENEW
        {
            return false;
        }
        if self.0.len() >= 1024 {
            self.0.retain(|_, last| now.duration_since(*last) < RENEW);
        }
        self.0.insert(key, now);
        true
    }
}

/// `POST /api/v1/channels/{id}/typing`: the caller is writing in the
/// channel. Needs the permission to post there; `204`.
pub(super) async fn typing(
    State(state): State<AppState>,
    session: Authenticated,
    Path(id): Path<Uuid>,
) -> ApiResult<StatusCode> {
    static CALLS: OnceLock<Mutex<FixedWindow<Uuid>>> = OnceLock::new();
    static SHOWN: OnceLock<Mutex<LastShown>> = OnceLock::new();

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
    let call_allowed = CALLS
        .get_or_init(|| Mutex::new(FixedWindow::new(CALL_LIMIT, CALL_WINDOW)))
        .lock()
        .is_ok_and(|mut calls| calls.hit(session.user_id));
    if !call_allowed {
        return Err(ApiError::rate_limited());
    }
    let show = SHOWN
        .get_or_init(Mutex::default)
        .lock()
        .is_ok_and(|mut shown| shown.show((session.user_id, id), Instant::now()));
    if show {
        let mut viewers = audience(&state, community, id).await;
        viewers.retain(|viewer| *viewer != session.user_id);
        state.realtime.send(
            &viewers,
            &json!({ "type": "typing.started", "channelId": id, "userId": session.user_id }),
        );
    }
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use uuid::Uuid;

    use super::{LastShown, RENEW};

    #[test]
    fn at_most_once_per_renew_period_per_key() {
        let mut shown = LastShown::default();
        let (member, channel) = (Uuid::now_v7(), Uuid::now_v7());
        let start = Instant::now();
        assert!(shown.show((member, channel), start));
        // However calls fall, nothing is sent again within RENEW of the last.
        for offset in [1, 2_500, 4_999] {
            let at = start + Duration::from_millis(offset);
            assert!(!shown.show((member, channel), at), "{offset} ms");
        }
        assert!(shown.show((member, channel), start + RENEW));
        assert!(!shown.show((member, channel), start + RENEW + Duration::from_millis(1)));
        // The case a fixed window got wrong: calls 0.1 s apart on either
        // side of where a window that began at `start` would reset.
        let other = (Uuid::now_v7(), channel);
        assert!(shown.show(other, start + Duration::from_millis(4_900)));
        assert!(!shown.show(other, start + RENEW));
        // Other channels and members are independent.
        assert!(shown.show((member, Uuid::now_v7()), start + Duration::from_millis(1)));
        assert!(shown.show((Uuid::now_v7(), channel), start + Duration::from_millis(1)));
    }

    #[test]
    fn forgets_old_entries_as_it_grows() {
        let mut shown = LastShown::default();
        let start = Instant::now();
        for _ in 0..1024 {
            assert!(shown.show((Uuid::now_v7(), Uuid::now_v7()), start));
        }
        let later = start + RENEW;
        let recent = (Uuid::now_v7(), Uuid::now_v7());
        assert!(shown.show(recent, later));
        assert_eq!(shown.0.len(), 1);
        assert!(!shown.show(recent, later + Duration::from_millis(1)));
    }
}
