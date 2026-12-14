//! Permission overrides for a group, a category or a channel: allow and deny lists for
//! one role or one member. Resolution is in `permissions::Grants::resolve`.
//!
//! Setting one needs `channels.manage` in that group or channel and follows
//! the role rules: the subject must be a role below you or a member you
//! outrank (or yourself), only channel-scoped permissions may appear, and
//! every permission you add or remove, allowed or denied, must be one you hold
//! there.

use axum::{extract::State, http::StatusCode};
use serde::{Deserialize, Serialize};
use sqlx::PgConnection;
use std::collections::HashSet;
use uuid::Uuid;

use super::{members::require_actionable, record, roles::locate};
use crate::{
    AppState,
    api::{ApiError, ApiResult, Json, Page, Path},
    auth::Authenticated,
    permissions::{self, Membership, Need, Permission, Scope},
};

/// An override as stored: two ids (subject or scope) and its lists.
pub(super) type StoredOverride = (Option<Uuid>, Option<Uuid>, Vec<String>, Vec<String>);

/// `403` unless `me`, checked with `channels.manage` in the override's scope,
/// may set an override for `role` or `member` (a role below theirs, a member
/// they outrank or themselves; neither for a role created just now, which is
/// below everyone) that adds or removes `touched` there.
pub(super) async fn require_settable(
    conn: &mut PgConnection,
    me: &Membership,
    role: Option<Uuid>,
    member: Option<Uuid>,
    touched: impl IntoIterator<Item = &Permission>,
) -> ApiResult<()> {
    if let Some(role) = role {
        let (position, _, _) = locate(conn, me.community_id, role).await?;
        if !me.outranks(position) {
            return Err(ApiError::forbidden());
        }
    }
    if let Some(member) = member {
        require_actionable(conn, me, member).await?;
    }
    if me.may_grant(touched) {
        Ok(())
    } else {
        Err(ApiError::forbidden())
    }
}

/// `403` unless `me`, checked in `scope`, could clear each override there
/// (as setting it to empty lists would): needed to take overrides away from,
/// or bring them to, a channel.
pub(super) async fn require_clearable(
    conn: &mut PgConnection,
    me: &Membership,
    scope: Scope,
) -> ApiResult<()> {
    let (group, category, channel) = columns(scope);
    let overrides: Vec<StoredOverride> = sqlx::query_as(
        "SELECT role_id, user_id, allow, deny FROM permission_overrides
         WHERE community_id = $1 AND group_id IS NOT DISTINCT FROM $2
           AND category_id IS NOT DISTINCT FROM $3 AND channel_id IS NOT DISTINCT FROM $4",
    )
    .bind(me.community_id)
    .bind(group)
    .bind(category)
    .bind(channel)
    .fetch_all(&mut *conn)
    .await?;
    for (role, member, allow, deny) in &overrides {
        let touched: Vec<Permission> = permissions::parse_stored(allow)
            .into_iter()
            .chain(permissions::parse_stored(deny))
            .collect();
        require_settable(conn, me, *role, *member, &touched).await?;
    }
    Ok(())
}

#[derive(Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub(super) struct Override {
    role_id: Option<Uuid>,
    user_id: Option<Uuid>,
    allow: Vec<String>,
    deny: Vec<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct OverrideInput {
    role_id: Option<Uuid>,
    user_id: Option<Uuid>,
    #[serde(default)]
    allow: Vec<String>,
    #[serde(default)]
    deny: Vec<String>,
}

/// The group, category and channel columns for a scope.
fn columns(scope: Scope) -> (Option<Uuid>, Option<Uuid>, Option<Uuid>) {
    match scope {
        Scope::Group(group) => (Some(group), None, None),
        Scope::Category(category) => (None, Some(category), None),
        Scope::Channel(channel) => (None, None, Some(channel)),
        Scope::Community => {
            unreachable!("overrides exist only in groups, categories and channels")
        }
    }
}

async fn list(
    state: AppState,
    user: Authenticated,
    id: Uuid,
    scope: Scope,
) -> ApiResult<Json<Page<Override>>> {
    let mut conn = state.db.acquire().await?;
    permissions::check_in(
        &mut conn,
        id,
        user.user_id,
        scope,
        Need::Permission(Permission::ChannelsManage),
    )
    .await?;
    let (group, category, channel) = columns(scope);
    let items = sqlx::query_as(
        "SELECT role_id, user_id, allow, deny FROM permission_overrides
         WHERE community_id = $1 AND group_id IS NOT DISTINCT FROM $2
           AND category_id IS NOT DISTINCT FROM $3 AND channel_id IS NOT DISTINCT FROM $4
         ORDER BY role_id NULLS LAST, user_id",
    )
    .bind(id)
    .bind(group)
    .bind(category)
    .bind(channel)
    .fetch_all(&mut *conn)
    .await?;
    Ok(Json(Page {
        items,
        next_cursor: None,
    }))
}

fn parse_scoped(names: &[String], field: &'static str) -> ApiResult<HashSet<Permission>> {
    let parsed = permissions::parse_all(names)
        .map_err(|_| ApiError::validation([(field, "Contains an unknown permission")]))?;
    if !parsed.iter().all(|permission| permission.channel_scoped()) {
        return Err(ApiError::validation([(
            field,
            "Only channel permissions can be overridden",
        )]));
    }
    Ok(parsed.into_iter().collect())
}

/// Sets (or, with empty lists, removes) the override for one role or member.
async fn set(
    state: AppState,
    user: Authenticated,
    id: Uuid,
    scope: Scope,
    input: OverrideInput,
) -> ApiResult<StatusCode> {
    let allow = parse_scoped(&input.allow, "allow")?;
    let deny = parse_scoped(&input.deny, "deny")?;
    if !allow.is_disjoint(&deny) {
        return Err(ApiError::validation([(
            "deny",
            "A permission cannot be both allowed and denied",
        )]));
    }
    let mut tx = state.db.begin().await?;
    let me = permissions::check_in(
        &mut tx,
        id,
        user.user_id,
        scope,
        Need::Permission(Permission::ChannelsManage),
    )
    .await?;
    let (group, category, channel) = columns(scope);
    if input.role_id.is_some() == input.user_id.is_some() {
        return Err(ApiError::validation([(
            "roleId",
            "Give exactly one of roleId and userId",
        )]));
    }
    let current: Option<(Vec<String>, Vec<String>)> = sqlx::query_as(
        "SELECT allow, deny FROM permission_overrides
         WHERE community_id = $1 AND group_id IS NOT DISTINCT FROM $2
           AND category_id IS NOT DISTINCT FROM $3 AND channel_id IS NOT DISTINCT FROM $4
           AND role_id IS NOT DISTINCT FROM $5 AND user_id IS NOT DISTINCT FROM $6
         FOR UPDATE",
    )
    .bind(id)
    .bind(group)
    .bind(category)
    .bind(channel)
    .bind(input.role_id)
    .bind(input.user_id)
    .fetch_optional(&mut *tx)
    .await?;
    // Everything this change touches, before and after, must be the editor's
    // to give or take.
    let mut touched: HashSet<Permission> = allow.union(&deny).copied().collect();
    if let Some((old_allow, old_deny)) = &current {
        touched.extend(permissions::parse_stored(old_allow));
        touched.extend(permissions::parse_stored(old_deny));
    }
    require_settable(&mut tx, &me, input.role_id, input.user_id, &touched).await?;
    sqlx::query(
        "DELETE FROM permission_overrides
         WHERE community_id = $1 AND group_id IS NOT DISTINCT FROM $2
           AND category_id IS NOT DISTINCT FROM $3 AND channel_id IS NOT DISTINCT FROM $4
           AND role_id IS NOT DISTINCT FROM $5 AND user_id IS NOT DISTINCT FROM $6",
    )
    .bind(id)
    .bind(group)
    .bind(category)
    .bind(channel)
    .bind(input.role_id)
    .bind(input.user_id)
    .execute(&mut *tx)
    .await?;
    if !allow.is_empty() || !deny.is_empty() {
        let in_order = |set: &HashSet<Permission>| {
            Permission::ALL
                .iter()
                .filter(|permission| set.contains(permission))
                .map(|permission| permission.name())
                .collect::<Vec<_>>()
        };
        sqlx::query(
            "INSERT INTO permission_overrides
                 (id, community_id, group_id, category_id, channel_id, role_id, user_id, allow, deny)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)",
        )
        .bind(Uuid::now_v7())
        .bind(id)
        .bind(group)
        .bind(category)
        .bind(channel)
        .bind(input.role_id)
        .bind(input.user_id)
        .bind(in_order(&allow))
        .bind(in_order(&deny))
        .execute(&mut *tx)
        .await?;
    }
    record(
        &mut tx,
        id,
        user.user_id,
        "override.set",
        group.or(category).or(channel),
    )
    .await?;
    tx.commit().await?;
    // Permissions changed: voice routing follows now, not at the next check.
    crate::voice::nudge(&state);
    Ok(StatusCode::NO_CONTENT)
}

/// `GET /api/v1/communities/{id}/groups/{group_id}/overrides`.
pub(super) async fn list_group(
    State(state): State<AppState>,
    user: Authenticated,
    Path((id, group)): Path<(Uuid, Uuid)>,
) -> ApiResult<Json<Page<Override>>> {
    list(state, user, id, Scope::Group(group)).await
}

/// `PUT /api/v1/communities/{id}/groups/{group_id}/overrides`.
pub(super) async fn set_group(
    State(state): State<AppState>,
    user: Authenticated,
    Path((id, group)): Path<(Uuid, Uuid)>,
    Json(input): Json<OverrideInput>,
) -> ApiResult<StatusCode> {
    set(state, user, id, Scope::Group(group), input).await
}

/// `GET /api/v1/communities/{id}/categories/{category_id}/overrides`.
pub(super) async fn list_category(
    State(state): State<AppState>,
    user: Authenticated,
    Path((id, category)): Path<(Uuid, Uuid)>,
) -> ApiResult<Json<Page<Override>>> {
    list(state, user, id, Scope::Category(category)).await
}

/// `PUT /api/v1/communities/{id}/categories/{category_id}/overrides`.
pub(super) async fn set_category(
    State(state): State<AppState>,
    user: Authenticated,
    Path((id, category)): Path<(Uuid, Uuid)>,
    Json(input): Json<OverrideInput>,
) -> ApiResult<StatusCode> {
    set(state, user, id, Scope::Category(category), input).await
}

/// `GET /api/v1/communities/{id}/channels/{channel_id}/overrides`.
pub(super) async fn list_channel(
    State(state): State<AppState>,
    user: Authenticated,
    Path((id, channel)): Path<(Uuid, Uuid)>,
) -> ApiResult<Json<Page<Override>>> {
    list(state, user, id, Scope::Channel(channel)).await
}

/// `PUT /api/v1/communities/{id}/channels/{channel_id}/overrides`.
pub(super) async fn set_channel(
    State(state): State<AppState>,
    user: Authenticated,
    Path((id, channel)): Path<(Uuid, Uuid)>,
    Json(input): Json<OverrideInput>,
) -> ApiResult<StatusCode> {
    set(state, user, id, Scope::Channel(channel), input).await
}
