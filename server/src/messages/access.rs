//! Who may do what with a channel's messages, decided in one place: every
//! message route opens an `Access` first and asks it.

use sqlx::PgConnection;
use uuid::Uuid;

use super::{archived, posting_permission};
use crate::{
    AppState,
    api::{ApiError, ApiResult},
    permissions::{self, Membership, Need, Permission, Scope},
};

/// The caller's standing in a channel, opened under the community's shared
/// lock, which the caller holds until its transaction ends.
pub(super) struct Access {
    pub(super) channel: Uuid,
    community: Uuid,
    kind: String,
    membership: Membership,
}

impl Access {
    /// Opens `channel` for `user`: `404` if it does not exist or the user
    /// cannot view it. `need` is `View` to read, `Active` to write.
    pub(super) async fn channel(
        conn: &mut PgConnection,
        channel: Uuid,
        user: Uuid,
        need: Need,
    ) -> ApiResult<Self> {
        let (community, kind): (Uuid, String) =
            sqlx::query_as("SELECT community_id, type FROM channels WHERE id = $1")
                .bind(channel)
                .fetch_optional(&mut *conn)
                .await?
                .ok_or_else(ApiError::not_found)?;
        Self::open(conn, channel, community, kind, user, need).await
    }

    /// Opens the channel of `message`, read without locks: lock the message
    /// itself (`lock_message`) only after this. Locking the community first,
    /// as channel deletion does, cannot deadlock with it.
    pub(super) async fn message(
        conn: &mut PgConnection,
        message: Uuid,
        user: Uuid,
        need: Need,
    ) -> ApiResult<Self> {
        let (channel, community, kind): (Uuid, Uuid, String) = sqlx::query_as(
            "SELECT m.channel_id, c.community_id, c.type
             FROM messages m JOIN channels c ON c.id = m.channel_id WHERE m.id = $1",
        )
        .bind(message)
        .fetch_optional(&mut *conn)
        .await?
        .ok_or_else(ApiError::not_found)?;
        Self::open(conn, channel, community, kind, user, need).await
    }

    async fn open(
        conn: &mut PgConnection,
        channel: Uuid,
        community: Uuid,
        kind: String,
        user: Uuid,
        need: Need,
    ) -> ApiResult<Self> {
        let membership =
            permissions::check_in_shared(conn, community, user, Scope::Channel(channel), need)
                .await?;
        Ok(Self {
            channel,
            community,
            kind,
            membership,
        })
    }

    pub(super) fn community(&self) -> Uuid {
        self.community
    }

    /// May post here (and edit one's own messages): `messages.send` in text
    /// channels, `messages.manage` in announcement channels; `409` for
    /// channels without chat.
    pub(super) fn may_post(&self) -> ApiResult<bool> {
        Ok(self.membership.has(posting_permission(&self.kind)?))
    }

    pub(super) fn may_react(&self) -> bool {
        self.membership.has(Permission::MessagesReact)
    }

    /// May pin, and delete others' messages.
    pub(super) fn may_manage(&self) -> bool {
        self.membership.has(Permission::MessagesManage)
    }

    /// `409` if the channel is archived. Read under the community lock:
    /// archiving takes it exclusively, so the flag cannot change meanwhile.
    pub(super) async fn ensure_open(&self, conn: &mut PgConnection) -> ApiResult<()> {
        let archived_now: bool = sqlx::query_scalar("SELECT archived FROM channels WHERE id = $1")
            .bind(self.channel)
            .fetch_optional(conn)
            .await?
            .ok_or_else(ApiError::not_found)?;
        if archived_now {
            return Err(archived());
        }
        Ok(())
    }

    /// The connected users who can view the channel now: whom to send its
    /// events to.
    pub(super) async fn audience(&self, state: &AppState) -> Vec<Uuid> {
        let connected = state.realtime.connected_users();
        if connected.is_empty() {
            return Vec::new();
        }
        let viewers = match state.db.acquire().await {
            Ok(mut conn) => {
                permissions::channel_viewers(&mut conn, self.community, self.channel, &connected)
                    .await
            }
            Err(error) => Err(error),
        };
        viewers.unwrap_or_else(|error| {
            tracing::warn!(%error, "message event delivery failed");
            Vec::new()
        })
    }
}
