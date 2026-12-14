//! Membership: the member list, nicknames, role assignment, kicking and
//! leaving.
//!
//! Acting on another member (assigning or removing their roles, kicking
//! them) needs a higher rank than theirs; nobody outranks the owner.
//! Assigning or removing a role, even on yourself, needs every permission the
//! role carries.

use axum::{extract::State, http::StatusCode};
use serde::{Deserialize, Serialize};
use sqlx::PgConnection;
use time::OffsetDateTime;
use uuid::Uuid;

use super::{record, roles::locate};
use crate::{
    AppState,
    api::{ApiError, ApiResult, Json, Page, PageQuery, Path, Query},
    auth::Authenticated,
    metadata,
    permissions::{self, Membership, Need, Permission},
};

#[derive(Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub(super) struct Member {
    user_id: Uuid,
    username: String,
    display_name: String,
    /// A bot account (`bots`).
    bot: bool,
    /// The member's name in this community, if they or a moderator set one.
    nickname: Option<String>,
    /// Assigned roles; the default role is implied.
    role_ids: Vec<Uuid>,
    #[serde(with = "time::serde::rfc3339")]
    joined_at: OffsetDateTime,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct NicknameInput {
    #[serde(deserialize_with = "crate::api::nullable")]
    nickname: Option<String>,
}

/// `PUT /api/v1/communities/{id}/members/{user_id}/nickname`
/// `{ "nickname": "…" | null }`: members set or clear their own; with
/// `members.nick`, those of members they outrank.
pub(super) async fn set_nickname(
    State(state): State<AppState>,
    user: Authenticated,
    Path((id, target)): Path<(Uuid, Uuid)>,
    Json(input): Json<NicknameInput>,
) -> ApiResult<StatusCode> {
    let nickname = input
        .nickname
        .map(|nickname| nickname.trim().to_owned())
        .filter(|nickname| !nickname.is_empty());
    if nickname
        .as_deref()
        .is_some_and(|nickname| !metadata::single_line_ok(nickname, 32))
    {
        return Err(ApiError::validation([(
            "nickname",
            "Must be at most 32 characters without control characters",
        )]));
    }
    let mut tx = state.db.begin().await?;
    let me = permissions::check(&mut tx, id, user.user_id, Need::Active).await?;
    if target != user.user_id {
        if !me.has(Permission::MembersNick) {
            return Err(ApiError::forbidden());
        }
        require_actionable(&mut tx, &me, target).await?;
    }
    // Membership is settled: the caller's by the check, anyone else's by
    // `require_actionable`, both under the community lock.
    sqlx::query(
        "UPDATE community_members SET nickname = $3 WHERE community_id = $1 AND user_id = $2",
    )
    .bind(id)
    .bind(target)
    .bind(&nickname)
    .execute(&mut *tx)
    .await?;
    record(&mut tx, id, user.user_id, "member.nickname", Some(target)).await?;
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

/// `GET /api/v1/communities/{id}/members`: by username.
pub(super) async fn list(
    State(state): State<AppState>,
    user: Authenticated,
    Path(id): Path<Uuid>,
    Query(page): Query<PageQuery>,
) -> ApiResult<Json<Page<Member>>> {
    let mut conn = state.db.acquire().await?;
    permissions::check_shared(&mut conn, id, user.user_id, Need::View).await?;
    let members: Vec<Member> = sqlx::query_as(
        "SELECT m.user_id, u.username, u.display_name, u.bot_owner_id IS NOT NULL AS bot,
                m.nickname, m.joined_at,
                array(SELECT mr.role_id FROM community_member_roles mr
                      WHERE mr.community_id = m.community_id AND mr.user_id = m.user_id
                      ORDER BY mr.role_id) AS role_ids
         FROM community_members m JOIN users u ON u.id = m.user_id
         WHERE m.community_id = $1 AND ($2::text IS NULL OR u.username > $2)
         ORDER BY u.username
         LIMIT $3",
    )
    .bind(id)
    .bind(&page.cursor)
    .bind(page.fetch_limit())
    .fetch_all(&mut *conn)
    .await?;
    Ok(Json(Page::from_rows(members, &page, |member| {
        member.username.clone()
    })))
}

/// Whether `user` belongs to `community`.
pub(crate) async fn is_member(
    db: impl sqlx::PgExecutor<'_>,
    community: Uuid,
    user: Uuid,
) -> Result<bool, sqlx::Error> {
    sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM community_members WHERE community_id = $1 AND user_id = $2)",
    )
    .bind(community)
    .bind(user)
    .fetch_one(db)
    .await
}

/// Requires `target` to be a member that `me` may act on: themselves, or
/// someone they outrank. `404` when not a member. Rank comes from
/// community-wide roles only, for both sides: group roles never raise it.
pub(crate) async fn require_actionable(
    conn: &mut PgConnection,
    me: &Membership,
    target: Uuid,
) -> ApiResult<()> {
    let row: Option<(bool, i32)> = sqlx::query_as(
        "SELECT c.owner_id = m.user_id,
                coalesce((SELECT max(r.position) FROM community_member_roles mr
                          JOIN community_roles r ON r.id = mr.role_id
                          WHERE mr.community_id = m.community_id AND mr.user_id = m.user_id
                            AND r.group_id IS NULL), 0)
         FROM community_members m JOIN communities c ON c.id = m.community_id
         WHERE m.community_id = $1 AND m.user_id = $2",
    )
    .bind(me.community_id)
    .bind(target)
    .fetch_optional(conn)
    .await?;
    let (is_owner, highest) = row.ok_or_else(ApiError::not_found)?;
    if target == me.user_id {
        return Ok(());
    }
    if is_owner || !me.outranks(highest) {
        return Err(ApiError::forbidden());
    }
    Ok(())
}

async fn change_role(
    state: AppState,
    user: Authenticated,
    (id, target, role_id): (Uuid, Uuid, Uuid),
    add: bool,
) -> ApiResult<StatusCode> {
    let mut tx = state.db.begin().await?;
    let me = permissions::check(
        &mut tx,
        id,
        user.user_id,
        Need::Permission(Permission::RolesManage),
    )
    .await?;
    let action = if add {
        "member.role.add"
    } else {
        "member.role.remove"
    };
    if set_role(&mut tx, &me, target, role_id, add).await? {
        record(&mut tx, id, user.user_id, action, Some(target)).await?;
    }
    tx.commit().await?;
    // Permissions changed: voice routing follows now, not at the next check.
    crate::voice::nudge(&state);
    Ok(StatusCode::NO_CONTENT)
}

/// Gives (`add`) or takes `role_id` to or from `target` on behalf of `me`,
/// who already holds `roles.manage`: the actor must outrank the role and
/// the member and hold every permission the role carries. Returns whether
/// anything changed. Shared by the role routes and automations.
pub(crate) async fn set_role(
    conn: &mut PgConnection,
    me: &Membership,
    target: Uuid,
    role_id: Uuid,
    add: bool,
) -> ApiResult<bool> {
    let id = me.community_id;
    let (position, is_default, granted) = locate(conn, id, role_id).await?;
    if is_default {
        return Err(ApiError::conflict("Every member has the default role"));
    }
    // Giving or taking a role gives or takes its permissions, so the actor
    // must hold them all, as when editing the role itself.
    if !me.outranks(position) || !me.may_grant(&granted) {
        return Err(ApiError::forbidden());
    }
    require_actionable(conn, me, target).await?;
    let query = if add {
        "INSERT INTO community_member_roles (community_id, user_id, role_id)
         VALUES ($1, $2, $3) ON CONFLICT DO NOTHING"
    } else {
        "DELETE FROM community_member_roles
         WHERE community_id = $1 AND user_id = $2 AND role_id = $3"
    };
    let changed = sqlx::query(query)
        .bind(id)
        .bind(target)
        .bind(role_id)
        .execute(conn)
        .await?
        .rows_affected();
    Ok(changed > 0)
}

/// `PUT /api/v1/communities/{id}/members/{user_id}/roles/{role_id}`.
pub(super) async fn add_role(
    State(state): State<AppState>,
    user: Authenticated,
    Path(ids): Path<(Uuid, Uuid, Uuid)>,
) -> ApiResult<StatusCode> {
    change_role(state, user, ids, true).await
}

/// `DELETE /api/v1/communities/{id}/members/{user_id}/roles/{role_id}`.
pub(super) async fn remove_role(
    State(state): State<AppState>,
    user: Authenticated,
    Path(ids): Path<(Uuid, Uuid, Uuid)>,
) -> ApiResult<StatusCode> {
    change_role(state, user, ids, false).await
}

/// `DELETE /api/v1/communities/{id}/members/{user_id}`: needs `members.kick`
/// and a higher rank than the member. They may rejoin with an invite.
pub(super) async fn kick(
    State(state): State<AppState>,
    user: Authenticated,
    Path((id, target)): Path<(Uuid, Uuid)>,
) -> ApiResult<StatusCode> {
    if target == user.user_id {
        return Err(ApiError::invalid_request(
            "Use POST /leave to leave a community",
        ));
    }
    let mut tx = state.db.begin().await?;
    let me = permissions::check(
        &mut tx,
        id,
        user.user_id,
        Need::Permission(Permission::MembersKick),
    )
    .await?;
    require_actionable(&mut tx, &me, target).await?;
    remove_member(&mut tx, state.instance_id, id, target, "kicked").await?;
    record(&mut tx, id, user.user_id, "member.kick", Some(target)).await?;
    tx.commit().await?;
    crate::voice::nudge(&state);
    Ok(StatusCode::NO_CONTENT)
}

/// `POST /api/v1/communities/{id}/leave`. The owner must transfer ownership
/// first. Allowed while the community is suspended.
pub(super) async fn leave(
    State(state): State<AppState>,
    user: Authenticated,
    Path(id): Path<Uuid>,
) -> ApiResult<StatusCode> {
    let mut tx = state.db.begin().await?;
    let me = permissions::check(&mut tx, id, user.user_id, Need::View).await?;
    if me.is_owner {
        return Err(ApiError::conflict(
            "Transfer ownership before leaving the community",
        ));
    }
    remove_member(&mut tx, state.instance_id, id, user.user_id, "left").await?;
    record(&mut tx, id, user.user_id, "member.leave", None).await?;
    tx.commit().await?;
    crate::voice::nudge(&state);
    Ok(StatusCode::NO_CONTENT)
}

/// Takes `user` out of the community and, if they were a member, queues the
/// `member.left` webhook with `reason` (kicked, left or banned). The caller
/// records the audit entry and nudges voice after committing.
pub(super) async fn remove_member(
    conn: &mut PgConnection,
    instance_id: Uuid,
    community: Uuid,
    user: Uuid,
    reason: &str,
) -> ApiResult<bool> {
    let removed =
        sqlx::query("DELETE FROM community_members WHERE community_id = $1 AND user_id = $2")
            .bind(community)
            .bind(user)
            .execute(&mut *conn)
            .await?
            .rows_affected()
            > 0;
    if removed {
        crate::webhooks::outbox::member(
            conn,
            instance_id,
            community,
            user,
            "member.left",
            ("reason", reason),
        )
        .await?;
    }
    Ok(removed)
}
