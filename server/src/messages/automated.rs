//! Messages automations post (`automations`): no author, the automation's
//! name, in a text or announcement channel where the automation's creator
//! may post. They notify nobody of mentions, earn no XP and trigger no
//! automations, so automations cannot set each other off.

use sqlx::{Postgres, Transaction};
use uuid::Uuid;

use super::{access::Access, broadcast_message, load};
use crate::{
    AppState,
    api::{ApiError, ApiResult},
    permissions::Need,
};

/// Whether `user` may post in `channel` now: for checking an automation's
/// action when it is saved. `404` if they cannot see it.
pub(crate) async fn may_post(
    conn: &mut sqlx::PgConnection,
    channel: Uuid,
    user: Uuid,
) -> ApiResult<bool> {
    let access = Access::channel(conn, channel, user, Need::Active).await?;
    Ok(access.takes_webhooks() && access.may_post()?)
}

/// A post an automation made, to announce once its run commits.
pub(crate) struct Posted {
    access: Access,
    message: super::Message,
}

impl Posted {
    pub(crate) async fn announce(self, state: &AppState) {
        broadcast_message(state, &self.access, "message.created", &self.message).await;
    }
}

/// Posts `body` in `channel` as automation `automation` named `name`, on
/// `creator`'s authority: `403` if the creator may not post there now,
/// `409` for an archived channel or one without chat.
pub(crate) async fn post(
    tx: &mut Transaction<'_, Postgres>,
    channel: Uuid,
    creator: Uuid,
    automation: Uuid,
    name: &str,
    body: &str,
) -> ApiResult<Posted> {
    let access = Access::channel(tx, channel, creator, Need::Active).await?;
    if !access.takes_webhooks() {
        return Err(ApiError::conflict(
            "Automations post in text and announcement channels",
        ));
    }
    if !access.may_post()? {
        return Err(ApiError::forbidden());
    }
    access.ensure_open(tx).await?;
    let id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO messages (id, channel_id, automation_id, automation_name, body)
         VALUES ($1, $2, $3, $4, $5)",
    )
    .bind(id)
    .bind(channel)
    .bind(automation)
    .bind(name)
    .bind(body)
    .execute(&mut **tx)
    .await?;
    let message = load(tx, id, Uuid::nil()).await?;
    Ok(Posted { access, message })
}
