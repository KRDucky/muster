//! Presence: the status a user chose, combined with whether they are
//! connected. Shown only to people who share a community with them; a user
//! who is "invisible" appears offline to everyone else.

use axum::{
    Router,
    extract::State,
    routing::{get, put},
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::PgPool;
use uuid::Uuid;

use crate::{
    AppState,
    api::{ApiError, ApiResult, Json, Path},
    auth::Authenticated,
    permissions::{self, Need, Scope},
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, sqlx::Type)]
#[serde(rename_all = "lowercase")]
#[sqlx(type_name = "text", rename_all = "lowercase")]
pub(crate) enum Presence {
    #[default]
    Online,
    Idle,
    Dnd,
    Invisible,
    /// Shown, never stored: not connected, or invisible.
    Offline,
}

impl Presence {
    /// What others see.
    fn shown(self, connected: bool) -> Self {
        match self {
            _ if !connected => Self::Offline,
            Self::Invisible => Self::Offline,
            other => other,
        }
    }
}

pub(super) fn router() -> Router<AppState> {
    Router::new()
        .route("/api/v1/presence", put(set))
        .route("/api/v1/communities/{id}/presence", get(community))
}

/// The status the user chose.
pub(super) async fn preference(db: &PgPool, user: Uuid) -> Result<Presence, sqlx::Error> {
    sqlx::query_scalar("SELECT presence FROM users WHERE id = $1")
        .bind(user)
        .fetch_one(db)
        .await
}

/// Of `candidates`, those who share a community with `user` (and so may see
/// their presence), excluding `user`.
async fn audience(db: &PgPool, user: Uuid, candidates: &[Uuid]) -> Result<Vec<Uuid>, sqlx::Error> {
    sqlx::query_scalar(
        "SELECT DISTINCT theirs.user_id
         FROM community_members mine
         JOIN community_members theirs ON theirs.community_id = mine.community_id
         WHERE mine.user_id = $1 AND theirs.user_id = ANY($2) AND theirs.user_id <> $1",
    )
    .bind(user)
    .bind(candidates)
    .fetch_all(db)
    .await
}

fn changed(user: Uuid, presence: Presence) -> serde_json::Value {
    json!({ "type": "presence.changed", "userId": user, "presence": presence })
}

/// Tells everyone who may see it what `user` looks like now and, with
/// `to_self`, the user's own connections what they chose (their `ready`
/// frame already says so when they connect). Reads the connection state at
/// the time of sending, so racing connects and disconnects end right.
pub(super) async fn announce(state: &AppState, user: Uuid, to_self: bool) {
    let hub = &state.realtime;
    let ticket = hub.begin_announcement(user);
    let looked_up = async {
        let chosen = preference(&state.db, user).await?;
        let others = audience(&state.db, user, &hub.connected_users()).await?;
        Ok::<_, sqlx::Error>((chosen, others))
    };
    let (chosen, others) = match looked_up.await {
        Ok(found) => found,
        Err(error) => {
            tracing::warn!(%error, "presence announcement failed");
            return;
        }
    };
    hub.finish_announcement(user, ticket, |hub, connected| {
        hub.send(&others, &changed(user, chosen.shown(connected)));
        if to_self && connected {
            hub.send(&[user], &changed(user, chosen));
        }
    });
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SetPresence {
    presence: Presence,
}

/// `PUT /api/v1/presence`: `online`, `idle`, `dnd` or `invisible`.
async fn set(
    State(state): State<AppState>,
    session: Authenticated,
    Json(input): Json<SetPresence>,
) -> ApiResult<Json<serde_json::Value>> {
    if input.presence == Presence::Offline {
        return Err(ApiError::validation([(
            "presence",
            "Must be online, idle, dnd or invisible",
        )]));
    }
    sqlx::query("UPDATE users SET presence = $2 WHERE id = $1")
        .bind(session.user_id)
        .bind(input.presence)
        .execute(&state.db)
        .await?;
    announce(&state, session.user_id, true).await;
    Ok(Json(json!({ "presence": input.presence })))
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Shown {
    user_id: Uuid,
    presence: Presence,
}

/// `GET /api/v1/communities/{id}/presence`: members who appear online,
/// for a client's initial view; `presence.changed` events keep it current.
async fn community(
    State(state): State<AppState>,
    session: Authenticated,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<serde_json::Value>> {
    let mut tx = state.db.begin().await?;
    permissions::check_in_shared(&mut tx, id, session.user_id, Scope::Community, Need::View)
        .await?;
    let members: Vec<(Uuid, Presence)> = sqlx::query_as(
        "SELECT u.id, u.presence FROM community_members m JOIN users u ON u.id = m.user_id
         WHERE m.community_id = $1",
    )
    .bind(id)
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;
    let items: Vec<Shown> = members
        .into_iter()
        .map(|(user_id, chosen)| Shown {
            user_id,
            presence: if user_id == session.user_id {
                chosen
            } else {
                chosen.shown(state.realtime.is_connected(user_id))
            },
        })
        .filter(|shown| shown.presence != Presence::Offline)
        .collect();
    Ok(Json(json!({ "items": items })))
}

#[cfg(test)]
mod tests {
    use super::Presence::*;

    #[test]
    fn invisible_and_disconnected_users_appear_offline() {
        assert_eq!(Online.shown(true), Online);
        assert_eq!(Dnd.shown(true), Dnd);
        assert_eq!(Invisible.shown(true), Offline);
        assert_eq!(Idle.shown(false), Offline);
    }
}
