//! Who may do what with a channel's messages, decided in one place: every
//! message route opens an `Access` first and asks it. Community channels
//! follow the community's permissions; direct channels (no community) are
//! open to their two participants, who may write while they share a
//! community and the other account is active.

use sqlx::PgConnection;
use uuid::Uuid;

use super::posting_permission;
use crate::{
    AppState,
    api::{ApiError, ApiResult},
    permissions::{self, Membership, Need, Permission, Scope},
};

/// The caller's standing in a channel, opened under the community's shared
/// lock (or the direct channel's row lock), which the caller holds until its
/// transaction ends.
pub(super) struct Access {
    pub(super) channel: Uuid,
    kind: String,
    place: Place,
}

enum Place {
    Community {
        community: Uuid,
        /// `None` for a webhook, which may only post (`webhook`).
        membership: Option<Membership>,
    },
    Direct {
        participants: [Uuid; 2],
        may_write: bool,
    },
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
        let (community, kind): (Option<Uuid>, String) =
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
        let (channel, community, kind): (Uuid, Option<Uuid>, String) = sqlx::query_as(
            "SELECT m.channel_id, c.community_id, c.type
             FROM messages m JOIN channels c ON c.id = m.channel_id WHERE m.id = $1",
        )
        .bind(message)
        .fetch_optional(&mut *conn)
        .await?
        .ok_or_else(ApiError::not_found)?;
        Self::open(conn, channel, community, kind, user, need).await
    }

    /// Opens the channel of forum `thread`, read without locks, like
    /// `message`.
    pub(super) async fn thread(
        conn: &mut PgConnection,
        thread: Uuid,
        user: Uuid,
        need: Need,
    ) -> ApiResult<Self> {
        let (channel, community, kind): (Uuid, Option<Uuid>, String) = sqlx::query_as(
            "SELECT t.channel_id, c.community_id, c.type
             FROM forum_threads t JOIN channels c ON c.id = t.channel_id WHERE t.id = $1",
        )
        .bind(thread)
        .fetch_optional(&mut *conn)
        .await?
        .ok_or_else(ApiError::not_found)?;
        Self::open(conn, channel, community, kind, user, need).await
    }

    async fn open(
        conn: &mut PgConnection,
        channel: Uuid,
        community: Option<Uuid>,
        kind: String,
        user: Uuid,
        need: Need,
    ) -> ApiResult<Self> {
        let place = match community {
            Some(community) => Place::Community {
                community,
                membership: Some(
                    permissions::check_in_shared(
                        conn,
                        community,
                        user,
                        Scope::Channel(channel),
                        need,
                    )
                    .await?,
                ),
            },
            None => {
                let (low, high): (Uuid, Uuid) = sqlx::query_as(
                    "SELECT user_low, user_high FROM direct_channels
                     WHERE channel_id = $1 FOR SHARE",
                )
                .bind(channel)
                .fetch_optional(&mut *conn)
                .await?
                .ok_or_else(ApiError::not_found)?;
                let other = match user {
                    _ if user == low => high,
                    _ if user == high => low,
                    _ => return Err(ApiError::not_found()),
                };
                let may_write =
                    !matches!(need, Need::View) && may_message(conn, user, other).await?;
                Place::Direct {
                    participants: [low, high],
                    may_write,
                }
            }
        };
        Ok(Self {
            channel,
            kind,
            place,
        })
    }

    /// Opens community `channel` for one of its webhooks, under the
    /// community's shared lock as for members. A webhook stands for nobody:
    /// it may post (its manager allowed that) and nothing else. `404` if the
    /// channel is gone; refused while the community is suspended or being
    /// deleted, as for members.
    pub(super) async fn webhook(conn: &mut PgConnection, channel: Uuid) -> ApiResult<Self> {
        let (community, kind, suspended, deleting): (Uuid, String, bool, bool) = sqlx::query_as(
            "SELECT c.community_id, c.type, co.status = 'suspended', co.deleting_at IS NOT NULL
             FROM channels c JOIN communities co ON co.id = c.community_id
             WHERE c.id = $1 FOR SHARE OF co",
        )
        .bind(channel)
        .fetch_optional(&mut *conn)
        .await?
        .ok_or_else(ApiError::not_found)?;
        if suspended {
            return Err(permissions::community_suspended());
        }
        if deleting {
            return Err(permissions::community_deleting());
        }
        Ok(Self {
            channel,
            kind,
            place: Place::Community {
                community,
                membership: None,
            },
        })
    }

    /// A chat channel a webhook may post in: text or announcement.
    pub(super) fn takes_webhooks(&self) -> bool {
        matches!(self.kind.as_str(), "text" | "announcement")
    }

    /// A forum channel: its posts are in threads.
    pub(super) fn is_forum(&self) -> bool {
        self.kind == "forum"
    }

    /// A media channel: every post carries images or videos.
    pub(super) fn is_media(&self) -> bool {
        self.kind == "media"
    }

    /// The channel's community; `None` for direct channels.
    pub(super) fn community(&self) -> Option<Uuid> {
        match self.place {
            Place::Community { community, .. } => Some(community),
            Place::Direct { .. } => None,
        }
    }

    /// May post here (and edit one's own messages): `messages.send` in text
    /// and forum channels, `messages.manage` in announcement channels; `409` for
    /// channels without chat. In direct channels, while the participants
    /// may message each other.
    pub(super) fn may_post(&self) -> ApiResult<bool> {
        match &self.place {
            Place::Community { membership, .. } => {
                let needed = posting_permission(&self.kind)?;
                Ok(membership.as_ref().is_some_and(|m| m.has(needed)))
            }
            Place::Direct { may_write, .. } => Ok(*may_write),
        }
    }

    pub(super) fn may_react(&self) -> bool {
        match &self.place {
            Place::Community { membership, .. } => membership
                .as_ref()
                .is_some_and(|m| m.has(Permission::MessagesReact)),
            Place::Direct { may_write, .. } => *may_write,
        }
    }

    /// May pin, and delete others' messages; nobody in direct channels.
    pub(super) fn may_manage(&self) -> bool {
        match &self.place {
            Place::Community { membership, .. } => membership
                .as_ref()
                .is_some_and(|m| m.has(Permission::MessagesManage)),
            Place::Direct { .. } => false,
        }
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
            return Err(ApiError::channel_archived());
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
        let community = match &self.place {
            Place::Community { community, .. } => *community,
            Place::Direct { participants, .. } => {
                return connected
                    .into_iter()
                    .filter(|user| participants.contains(user))
                    .collect();
            }
        };
        let viewers = match state.db.acquire().await {
            Ok(mut conn) => {
                permissions::channel_viewers(&mut conn, community, self.channel, &connected).await
            }
            Err(error) => Err(error),
        };
        viewers.unwrap_or_else(|error| {
            tracing::warn!(%error, "message event delivery failed");
            Vec::new()
        })
    }
}

/// The other participant of direct `channel`, if `user` is one and may
/// still message them: `404` for any other channel or a stranger to it,
/// `403` when they no longer may.
pub(crate) async fn direct_peer(
    conn: &mut PgConnection,
    channel: Uuid,
    user: Uuid,
) -> ApiResult<Uuid> {
    let (low, high): (Uuid, Uuid) = sqlx::query_as(
        "SELECT user_low, user_high FROM direct_channels WHERE channel_id = $1 FOR SHARE",
    )
    .bind(channel)
    .fetch_optional(&mut *conn)
    .await?
    .ok_or_else(ApiError::not_found)?;
    let other = match user {
        _ if user == low => high,
        _ if user == high => low,
        _ => return Err(ApiError::not_found()),
    };
    if may_message(conn, user, other).await? {
        Ok(other)
    } else {
        Err(ApiError::forbidden())
    }
}

/// Whether `user` may message `other` directly: they share an active
/// community and `other`'s account is active. Takes the shared lock on the
/// communities they share, as community channels do, and checks under it:
/// leaving, kicks and bans take that lock exclusively, so a message cannot
/// slip in while a membership change commits.
pub(super) async fn may_message(
    conn: &mut PgConnection,
    user: Uuid,
    other: Uuid,
) -> Result<bool, sqlx::Error> {
    let shared: Vec<Uuid> = sqlx::query_scalar(
        "SELECT a.community_id FROM community_members a
         JOIN community_members b ON b.community_id = a.community_id
         WHERE a.user_id = $1 AND b.user_id = $2",
    )
    .bind(user)
    .bind(other)
    .fetch_all(&mut *conn)
    .await?;
    if shared.is_empty() {
        return Ok(false);
    }
    let locked: Vec<Uuid> = sqlx::query_scalar(
        "SELECT id FROM communities WHERE id = ANY($1) AND status = 'active'
         ORDER BY id FOR SHARE",
    )
    .bind(&shared)
    .fetch_all(&mut *conn)
    .await?;
    sqlx::query_scalar(
        "SELECT EXISTS (
                    SELECT 1 FROM community_members a
                    JOIN community_members b ON b.community_id = a.community_id
                    WHERE a.community_id = ANY($3) AND a.user_id = $1 AND b.user_id = $2)
                AND EXISTS (SELECT 1 FROM users WHERE id = $2 AND status = 'active')",
    )
    .bind(user)
    .bind(other)
    .bind(&locked)
    .fetch_one(conn)
    .await
}
