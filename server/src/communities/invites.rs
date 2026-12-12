//! Community invites and joining. Codes are shown once and stored hashed
//! (`invite_code`). Joining with an invalid, used-up, expired or revoked
//! code, or into a suspended community, is `404` like an unknown code.

use axum::{extract::State, http::StatusCode};
use serde::{Deserialize, Serialize};
use sqlx::PgConnection;
use time::OffsetDateTime;
use uuid::Uuid;

use super::{CommunityDetail, bans, detail, record};
use crate::{
    AppState,
    api::{ApiError, ApiResult, ClientIp, Json, Page, PageQuery, Path, Query},
    auth::{Authenticated, allow_invite_preview},
    invite_code,
    permissions::{self, Need, Permission},
};

macro_rules! invite_columns {
    () => {
        "id, created_by, max_uses, uses, created_at, expires_at, revoked_at,
         (revoked_at IS NULL AND expires_at > now() AND uses < max_uses) AS usable"
    };
}

#[derive(Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub(super) struct Invite {
    id: Uuid,
    created_by: Option<Uuid>,
    max_uses: i32,
    uses: i32,
    #[serde(with = "time::serde::rfc3339")]
    created_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339")]
    expires_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339::option")]
    revoked_at: Option<OffsetDateTime>,
    usable: bool,
}

/// `GET /api/v1/communities/{id}/invites`: newest first; needs
/// `members.invite`. Codes are never shown again.
pub(super) async fn list(
    State(state): State<AppState>,
    user: Authenticated,
    Path(id): Path<Uuid>,
    Query(page): Query<PageQuery>,
) -> ApiResult<Json<Page<Invite>>> {
    let cursor = page
        .cursor
        .as_deref()
        .map(Uuid::parse_str)
        .transpose()
        .map_err(|_| ApiError::invalid_request("Invalid cursor"))?;
    let mut conn = state.db.acquire().await?;
    permissions::check(
        &mut conn,
        id,
        user.user_id,
        Need::Permission(Permission::MembersInvite),
    )
    .await?;
    let invites: Vec<Invite> = sqlx::query_as(concat!(
        "SELECT ",
        invite_columns!(),
        " FROM community_invites
         WHERE community_id = $1
           AND ($2::uuid IS NULL OR (created_at, id) <
                (SELECT created_at, id FROM community_invites WHERE id = $2 AND community_id = $1))
         ORDER BY created_at DESC, id DESC
         LIMIT $3"
    ))
    .bind(id)
    .bind(cursor)
    .bind(page.fetch_limit())
    .fetch_all(&mut *conn)
    .await?;
    Ok(Json(Page::from_rows(invites, &page, |invite| {
        invite.id.to_string()
    })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct NewInvite {
    max_uses: Option<i32>,
    expires_in_hours: Option<i32>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct CreatedInvite {
    /// Shown once; only its hash is stored.
    code: String,
    #[serde(flatten)]
    invite: Invite,
}

/// `POST /api/v1/communities/{id}/invites`: needs `members.invite`.
/// Defaults: one use, seven days.
pub(super) async fn create(
    State(state): State<AppState>,
    user: Authenticated,
    Path(id): Path<Uuid>,
    Json(input): Json<NewInvite>,
) -> ApiResult<(StatusCode, Json<CreatedInvite>)> {
    let max_uses = input.max_uses.unwrap_or(1);
    let hours = input.expires_in_hours.unwrap_or(7 * 24);
    let mut problems = Vec::new();
    if !(1..=1000).contains(&max_uses) {
        problems.push(("maxUses", "Must be between 1 and 1000"));
    }
    if !(1..=30 * 24).contains(&hours) {
        problems.push(("expiresInHours", "Must be between 1 and 720"));
    }
    if !problems.is_empty() {
        return Err(ApiError::validation(problems));
    }
    let mut tx = state.db.begin().await?;
    permissions::check(
        &mut tx,
        id,
        user.user_id,
        Need::Permission(Permission::MembersInvite),
    )
    .await?;
    let (code, code_hash) = invite_code::generate()?;
    let invite_id = Uuid::now_v7();
    let invite: Invite = sqlx::query_as(concat!(
        "INSERT INTO community_invites (id, community_id, code_hash, created_by, max_uses, expires_at)
         VALUES ($1, $2, $3, $4, $5, now() + make_interval(hours => $6))
         RETURNING ",
        invite_columns!()
    ))
    .bind(invite_id)
    .bind(id)
    .bind(code_hash)
    .bind(user.user_id)
    .bind(max_uses)
    .bind(hours)
    .fetch_one(&mut *tx)
    .await?;
    record(&mut tx, id, user.user_id, "invite.create", Some(invite_id)).await?;
    tx.commit().await?;
    Ok((StatusCode::CREATED, Json(CreatedInvite { code, invite })))
}

/// `DELETE /api/v1/communities/{id}/invites/{invite_id}`: the creator (while
/// they hold `members.invite`) or anyone with `community.manage`.
pub(super) async fn revoke(
    State(state): State<AppState>,
    user: Authenticated,
    Path((id, invite_id)): Path<(Uuid, Uuid)>,
) -> ApiResult<StatusCode> {
    let mut tx = state.db.begin().await?;
    let me = permissions::check(&mut tx, id, user.user_id, Need::Active).await?;
    let created_by: Option<Option<Uuid>> = sqlx::query_scalar(
        "SELECT created_by FROM community_invites WHERE community_id = $1 AND id = $2 FOR UPDATE",
    )
    .bind(id)
    .bind(invite_id)
    .fetch_optional(&mut *tx)
    .await?;
    let created_by = created_by.ok_or_else(ApiError::not_found)?;
    let own = created_by == Some(user.user_id) && me.has(Permission::MembersInvite);
    if !own && !me.has(Permission::CommunityManage) {
        return Err(ApiError::forbidden());
    }
    sqlx::query(
        "UPDATE community_invites SET revoked_at = coalesce(revoked_at, now())
         WHERE community_id = $1 AND id = $2",
    )
    .bind(id)
    .bind(invite_id)
    .execute(&mut *tx)
    .await?;
    record(&mut tx, id, user.user_id, "invite.revoke", Some(invite_id)).await?;
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
pub(super) struct Join {
    code: String,
}

/// `POST /api/v1/communities/join`: joins with a usable invite code. A
/// member who uses a code for their own community gets it back without the
/// invite being used.
pub(super) async fn join(
    State(state): State<AppState>,
    user: Authenticated,
    Json(input): Json<Join>,
) -> ApiResult<Json<CommunityDetail>> {
    let user = user.person()?;
    let hash = invite_code::hash(&input.code).ok_or_else(ApiError::not_found)?;
    let mut tx = state.db.begin().await?;
    let Some((community, invite_id)) = lock_usable_invite(&mut tx, &hash).await? else {
        // A member using their own community's code (signing up with it
        // used its last use) gets their community back; nobody else learns
        // anything from an unusable code.
        let community: Option<Uuid> = sqlx::query_scalar(
            "SELECT i.community_id FROM community_invites i
             JOIN community_members m ON m.community_id = i.community_id AND m.user_id = $2
             WHERE i.code_hash = $1",
        )
        .bind(&hash)
        .bind(user.user_id)
        .fetch_optional(&mut *tx)
        .await?;
        let community = community.ok_or_else(ApiError::not_found)?;
        let membership = permissions::check(&mut tx, community, user.user_id, Need::Active).await?;
        let detail = detail(&mut tx, &membership).await?;
        tx.commit().await?;
        return Ok(Json(detail));
    };
    // Only a usable code reveals a ban, so an unusable one says nothing
    // about which community it belonged to.
    if bans::is_banned(&mut tx, community, user.user_id).await? {
        return Err(bans::banned());
    }
    admit(
        &mut tx,
        state.instance_id,
        community,
        Some(invite_id),
        user.user_id,
        "invite",
    )
    .await?;
    let membership = permissions::check(&mut tx, community, user.user_id, Need::View).await?;
    let detail = detail(&mut tx, &membership).await?;
    tx.commit().await?;
    Ok(Json(detail))
}

/// Locks a usable invite's community and then the invite itself: the order
/// every other route uses, so a concurrent revoke cannot deadlock with a
/// join, and a concurrent suspension is seen before anyone joins. Returns
/// `(community, invite)`, or `None` when the code is unknown, revoked,
/// expired or used up, its community is suspended or being deleted, or its
/// maker no longer may invite there.
pub(crate) async fn lock_usable_invite(
    conn: &mut PgConnection,
    hash: &[u8],
) -> ApiResult<Option<(Uuid, Uuid)>> {
    let community: Option<Uuid> =
        sqlx::query_scalar("SELECT community_id FROM community_invites WHERE code_hash = $1")
            .bind(hash)
            .fetch_optional(&mut *conn)
            .await?;
    let Some(community) = community else {
        return Ok(None);
    };
    let active: Option<Uuid> = sqlx::query_scalar(
        "SELECT id FROM communities WHERE id = $1 AND status = 'active' AND deleting_at IS NULL
         FOR UPDATE",
    )
    .bind(community)
    .fetch_optional(&mut *conn)
    .await?;
    if active.is_none() {
        return Ok(None);
    }
    let invite: Option<(Uuid, Option<Uuid>)> = sqlx::query_as(
        "SELECT id, created_by FROM community_invites
         WHERE code_hash = $1 AND revoked_at IS NULL AND expires_at > now() AND uses < max_uses
         FOR UPDATE",
    )
    .bind(hash)
    .fetch_optional(&mut *conn)
    .await?;
    let Some((invite, maker)) = invite else {
        return Ok(None);
    };
    Ok(may_invite(conn, community, maker)
        .await?
        .then_some((community, invite)))
}

/// Whether an invite's maker still may invite in `community`: an invite
/// lets people in without approval, so it lasts only while its maker is
/// trusted with that (Ian: only members trusted with invites make them).
async fn may_invite(
    conn: &mut PgConnection,
    community: Uuid,
    maker: Option<Uuid>,
) -> ApiResult<bool> {
    let Some(maker) = maker else {
        return Ok(false);
    };
    // A shared lock: the public preview reads this too, and changes nothing.
    match permissions::check_in_shared(
        conn,
        community,
        maker,
        permissions::Scope::Community,
        Need::View,
    )
    .await
    {
        Ok(membership) => Ok(membership.has(Permission::MembersInvite)),
        // No longer a member (or the community is gone).
        Err(error) if error.status().is_client_error() => Ok(false),
        Err(error) => Err(error),
    }
}

/// Makes `user` a member of `community`. When they were not one already:
/// the `member.joined` webhook (`via`), one use of `invite` if given, and
/// the `member.join` audit entry. Returns whether they joined. Callers
/// check bans first.
pub(crate) async fn admit(
    conn: &mut PgConnection,
    instance_id: Uuid,
    community: Uuid,
    invite: Option<Uuid>,
    user: Uuid,
    via: &'static str,
) -> Result<bool, sqlx::Error> {
    let joined = sqlx::query(
        "INSERT INTO community_members (community_id, user_id) VALUES ($1, $2)
         ON CONFLICT DO NOTHING",
    )
    .bind(community)
    .bind(user)
    .execute(&mut *conn)
    .await?
    .rows_affected()
        > 0;
    if joined {
        crate::webhooks::outbox::member(
            conn,
            instance_id,
            community,
            user,
            "member.joined",
            ("via", via),
        )
        .await?;
        if let Some(invite) = invite {
            sqlx::query("UPDATE community_invites SET uses = uses + 1 WHERE id = $1")
                .bind(invite)
                .execute(&mut *conn)
                .await?;
        }
        record(conn, community, user, "member.join", invite).await?;
    }
    Ok(joined)
}

/// What an invite page shows before anyone signs in.
#[derive(Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub(super) struct Preview {
    community_name: String,
    community_tag: String,
    #[serde(skip)]
    community_id: Uuid,
    #[serde(skip)]
    created_by: Option<Uuid>,
    #[sqlx(skip)]
    server_name: String,
    #[sqlx(skip)]
    registration: Option<crate::registration::Policy>,
    usable: bool,
}

/// `GET /api/v1/invites/{code}`, public: the community a code is for, the
/// server's name and registration policy, and whether the code can be used
/// now. Unknown codes are `404`. Limited per client like sign-in attempts.
pub(super) async fn preview(
    State(state): State<AppState>,
    ClientIp(client): ClientIp,
    Path(code): Path<String>,
) -> ApiResult<Json<Preview>> {
    if !allow_invite_preview(client) {
        return Err(ApiError::rate_limited());
    }
    let hash = invite_code::hash(&code).ok_or_else(ApiError::not_found)?;
    let mut tx = state.db.begin().await?;
    let mut preview: Preview = sqlx::query_as(
        "SELECT c.name AS community_name, c.tag AS community_tag, i.community_id, i.created_by,
                (i.revoked_at IS NULL AND i.expires_at > now() AND i.uses < i.max_uses
                 AND c.status = 'active' AND c.deleting_at IS NULL) AS usable
         FROM community_invites i JOIN communities c ON c.id = i.community_id
         WHERE i.code_hash = $1",
    )
    .bind(&hash)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(ApiError::not_found)?;
    if preview.usable {
        preview.usable = may_invite(&mut tx, preview.community_id, preview.created_by).await?;
    }
    tx.commit().await?;
    preview.server_name = crate::instance::identity(&state.db).await?.name;
    preview.registration = Some(crate::registration::policy(&state.db).await?);
    Ok(Json(preview))
}
