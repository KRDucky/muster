//! Community roles. Position 0 is the default role every member holds; a
//! new role starts at position 1, just above it. A member with
//! `roles.manage` may only create, edit, move, assign or delete roles below
//! their own highest role, and may only grant or revoke permissions they hold.

use axum::{extract::State, http::StatusCode};
use serde::{Deserialize, Serialize};
use sqlx::PgConnection;
use std::collections::HashSet;
use uuid::Uuid;

use super::record;
use crate::{
    AppState,
    api::{ApiError, ApiResult, Json, Page, Path},
    auth::Authenticated,
    metadata,
    permissions::{self, Need, Permission},
};

/// Roles per community, default role included.
const MAX_ROLES: i64 = 250;

macro_rules! role_columns {
    () => {
        "r.id, r.group_id, r.name, r.color, r.position, r.permissions, r.is_default,
         CASE WHEN r.is_default
              THEN (SELECT count(*) FROM community_members m WHERE m.community_id = r.community_id)
              ELSE (SELECT count(*) FROM community_member_roles mr WHERE mr.role_id = r.id)
         END AS member_count"
    };
}

#[derive(Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub(super) struct Role {
    id: Uuid,
    /// The game group the role applies in; `null` for community-wide roles.
    group_id: Option<Uuid>,
    name: String,
    color: Option<String>,
    position: i32,
    permissions: Vec<String>,
    is_default: bool,
    member_count: i64,
}

async fn load(conn: &mut PgConnection, community: Uuid, role: Uuid) -> ApiResult<Role> {
    sqlx::query_as(concat!(
        "SELECT ",
        role_columns!(),
        " FROM community_roles r WHERE r.community_id = $1 AND r.id = $2"
    ))
    .bind(community)
    .bind(role)
    .fetch_optional(conn)
    .await?
    .ok_or_else(ApiError::not_found)
}

/// Position, default flag and permissions of `role` in `community`, or `404`.
pub(super) async fn locate(
    conn: &mut PgConnection,
    community: Uuid,
    role: Uuid,
) -> ApiResult<(i32, bool, Vec<Permission>)> {
    let row: Option<(i32, bool, Vec<String>)> = sqlx::query_as(
        "SELECT position, is_default, permissions FROM community_roles
         WHERE community_id = $1 AND id = $2",
    )
    .bind(community)
    .bind(role)
    .fetch_optional(conn)
    .await?;
    let (position, is_default, names) = row.ok_or_else(ApiError::not_found)?;
    let permissions = names
        .iter()
        .filter_map(|name| Permission::parse(name))
        .collect();
    Ok((position, is_default, permissions))
}

/// `GET /api/v1/communities/{id}/roles`: highest first, always one page.
pub(super) async fn list(
    State(state): State<AppState>,
    user: Authenticated,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Page<Role>>> {
    let mut conn = state.db.acquire().await?;
    permissions::check_shared(&mut conn, id, user.user_id, Need::View).await?;
    let items = sqlx::query_as(concat!(
        "SELECT ",
        role_columns!(),
        " FROM community_roles r WHERE r.community_id = $1 ORDER BY r.position DESC"
    ))
    .bind(id)
    .fetch_all(&mut *conn)
    .await?;
    Ok(Json(Page {
        items,
        next_cursor: None,
    }))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct RoleInput {
    /// Create only: makes a group role, which applies only inside that group
    /// and may only hold channel-scoped permissions. Fixed afterwards.
    group_id: Option<Uuid>,
    name: String,
    color: Option<String>,
    #[serde(default)]
    permissions: Vec<String>,
    /// Update only; ignored on create.
    position: Option<i32>,
}

struct ValidRole {
    name: String,
    color: Option<String>,
    permissions: Vec<Permission>,
}

fn validate(input: &RoleInput) -> ApiResult<ValidRole> {
    let name = input.name.trim().to_owned();
    let color = input
        .color
        .as_deref()
        .map(|color| color.trim().to_ascii_lowercase())
        .filter(|color| !color.is_empty());
    let mut problems = Vec::new();
    if !metadata::single_line_ok(&name, 40) {
        problems.push((
            "name",
            "Must be 1 to 40 characters without control characters",
        ));
    }
    if color
        .as_deref()
        .is_some_and(|color| !metadata::color_ok(color))
    {
        problems.push(("color", "Must be a colour like #3a7bd5"));
    }
    let permissions = permissions::parse_all(&input.permissions).unwrap_or_else(|_| {
        problems.push(("permissions", "Contains an unknown permission"));
        Vec::new()
    });
    if problems.is_empty() {
        Ok(ValidRole {
            name,
            color,
            permissions,
        })
    } else {
        Err(ApiError::validation(problems))
    }
}

/// Group roles may only hold permissions that make sense inside a group.
fn require_scoped(group: Option<Uuid>, permissions: &[Permission]) -> ApiResult<()> {
    if group.is_some() && !permissions.iter().all(|p| p.channel_scoped()) {
        return Err(ApiError::validation([(
            "permissions",
            "Group roles can only hold channel permissions",
        )]));
    }
    Ok(())
}

/// `POST /api/v1/communities/{id}/roles`: a new role at position 1.
pub(super) async fn create(
    State(state): State<AppState>,
    user: Authenticated,
    Path(id): Path<Uuid>,
    Json(input): Json<RoleInput>,
) -> ApiResult<(StatusCode, Json<Role>)> {
    let role = validate(&input)?;
    require_scoped(input.group_id, &role.permissions)?;
    let mut tx = state.db.begin().await?;
    let me = permissions::check(
        &mut tx,
        id,
        user.user_id,
        Need::Permission(Permission::RolesManage),
    )
    .await?;
    if let Some(group) = input.group_id {
        let exists: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM community_groups WHERE community_id = $1 AND id = $2)",
        )
        .bind(id)
        .bind(group)
        .fetch_one(&mut *tx)
        .await?;
        if !exists {
            return Err(ApiError::validation([("groupId", "No such group")]));
        }
    }
    // The new role sits at 1, below every existing role but the default one,
    // so the creator must hold a role above the default.
    if !me.outranks(0) || !me.may_grant(&role.permissions) {
        return Err(ApiError::forbidden());
    }
    let role_id = insert(&mut tx, id, &role, input.group_id).await?;
    record(&mut tx, id, user.user_id, "role.create", Some(role_id)).await?;
    let created = load(&mut tx, id, role_id).await?;
    tx.commit().await?;
    Ok((StatusCode::CREATED, Json(created)))
}

/// Adds a community-wide role at position 1, as `insert`. The caller has
/// checked that the name is valid and that it may grant `permissions`.
pub(super) async fn insert_checked(
    conn: &mut PgConnection,
    community: Uuid,
    name: String,
    color: Option<String>,
    permissions: Vec<Permission>,
) -> ApiResult<Uuid> {
    let role = ValidRole {
        name,
        color,
        permissions,
    };
    insert(conn, community, &role, None).await
}

/// Adds `role` at position 1, moving every other role but the default up.
async fn insert(
    conn: &mut PgConnection,
    community: Uuid,
    role: &ValidRole,
    group: Option<Uuid>,
) -> ApiResult<Uuid> {
    let count: i64 =
        sqlx::query_scalar("SELECT count(*) FROM community_roles WHERE community_id = $1")
            .bind(community)
            .fetch_one(&mut *conn)
            .await?;
    if count >= MAX_ROLES {
        return Err(ApiError::conflict("A community can have at most 250 roles"));
    }
    sqlx::query(
        "UPDATE community_roles SET position = position + 1 WHERE community_id = $1 AND position >= 1",
    )
    .bind(community)
    .execute(&mut *conn)
    .await?;
    let role_id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO community_roles (id, community_id, name, color, position, permissions, group_id)
         VALUES ($1, $2, $3, $4, 1, $5, $6)",
    )
    .bind(role_id)
    .bind(community)
    .bind(&role.name)
    .bind(&role.color)
    .bind(permissions::names(&role.permissions))
    .bind(group)
    .execute(conn)
    .await?;
    Ok(role_id)
}

/// Optional new name for a copy.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct CloneInput {
    pub(super) name: Option<String>,
}

/// The copy's name (validation trims it): `name` if given, else `<source> copy` cut to `max`
/// characters.
pub(super) fn copy_name(name: Option<&str>, source: &str, max: usize) -> String {
    match name {
        Some(name) => name.to_owned(),
        None => {
            let base: String = source.chars().take(max.saturating_sub(5)).collect();
            format!("{} copy", base.trim_end())
        }
    }
}

/// `POST /api/v1/communities/{id}/roles/{role_id}/clone` `{ name? }`: a new
/// role at position 1 with the source's colour, permissions and group, and
/// copies of its permission overrides. Needs what creating that role needs,
/// and `channels.manage` too when there are overrides to copy.
pub(super) async fn clone(
    State(state): State<AppState>,
    user: Authenticated,
    Path((id, role_id)): Path<(Uuid, Uuid)>,
    Json(input): Json<CloneInput>,
) -> ApiResult<(StatusCode, Json<Role>)> {
    let mut tx = state.db.begin().await?;
    let me = permissions::check(
        &mut tx,
        id,
        user.user_id,
        Need::Permission(Permission::RolesManage),
    )
    .await?;
    let source = load(&mut tx, id, role_id).await?;
    let role = validate(&RoleInput {
        group_id: source.group_id,
        name: copy_name(input.name.as_deref(), &source.name, 40),
        color: source.color.clone(),
        permissions: source.permissions.clone(),
        position: None,
    })?;
    if !me.outranks(0) || !me.may_grant(&role.permissions) {
        return Err(ApiError::forbidden());
    }
    // Each copied override is one the copier could set there themselves.
    #[derive(sqlx::FromRow)]
    struct Copied {
        group_id: Option<Uuid>,
        category_id: Option<Uuid>,
        channel_id: Option<Uuid>,
        allow: Vec<String>,
        deny: Vec<String>,
    }
    let overrides: Vec<Copied> = sqlx::query_as(
        "SELECT group_id, category_id, channel_id, allow, deny FROM permission_overrides
         WHERE role_id = $1",
    )
    .bind(role_id)
    .fetch_all(&mut *tx)
    .await?;
    for Copied {
        group_id,
        category_id,
        channel_id,
        allow,
        deny,
    } in &overrides
    {
        let scope = match (group_id, category_id, channel_id) {
            (Some(group), _, _) => permissions::Scope::Group(*group),
            (_, Some(category), _) => permissions::Scope::Category(*category),
            (_, _, Some(channel)) => permissions::Scope::Channel(*channel),
            _ => continue,
        };
        let there = permissions::check_in(
            &mut tx,
            id,
            user.user_id,
            scope,
            Need::Permission(Permission::ChannelsManage),
        )
        .await
        .map_err(|_| ApiError::forbidden())?;
        let touched: Vec<Permission> = permissions::parse_stored(allow)
            .into_iter()
            .chain(permissions::parse_stored(deny))
            .collect();
        super::overrides::require_settable(&mut tx, &there, None, None, &touched).await?;
    }
    let copy = insert(&mut tx, id, &role, source.group_id).await?;
    sqlx::query(
        "INSERT INTO permission_overrides
             (id, community_id, group_id, category_id, channel_id, role_id, allow, deny)
         SELECT gen_random_uuid(), community_id, group_id, category_id, channel_id, $2, allow, deny
         FROM permission_overrides WHERE role_id = $1",
    )
    .bind(role_id)
    .bind(copy)
    .execute(&mut *tx)
    .await?;
    record(&mut tx, id, user.user_id, "role.clone", Some(copy)).await?;
    let created = load(&mut tx, id, copy).await?;
    tx.commit().await?;
    Ok((StatusCode::CREATED, Json(created)))
}

/// `PUT /api/v1/communities/{id}/roles/{role_id}`: replaces name, colour and
/// permissions, and moves the role to `position`.
pub(super) async fn update(
    State(state): State<AppState>,
    user: Authenticated,
    Path((id, role_id)): Path<(Uuid, Uuid)>,
    Json(input): Json<RoleInput>,
) -> ApiResult<Json<Role>> {
    let role = validate(&input)?;
    let mut tx = state.db.begin().await?;
    let me = permissions::check(
        &mut tx,
        id,
        user.user_id,
        Need::Permission(Permission::RolesManage),
    )
    .await?;
    let current = load(&mut tx, id, role_id).await?;
    if !me.outranks(current.position) {
        return Err(ApiError::forbidden());
    }
    require_scoped(current.group_id, &role.permissions)?;
    // Every permission switched on or off must be one the editor holds.
    let before: HashSet<Permission> = current
        .permissions
        .iter()
        .filter_map(|name| Permission::parse(name))
        .collect();
    let after: HashSet<Permission> = role.permissions.iter().copied().collect();
    let changed: Vec<Permission> = before.symmetric_difference(&after).copied().collect();
    if !me.may_grant(&changed) {
        return Err(ApiError::forbidden());
    }

    let target = input.position.unwrap_or(current.position);
    if current.is_default {
        if target != 0 {
            return Err(ApiError::validation([(
                "position",
                "The default role stays at position 0",
            )]));
        }
    } else {
        let highest: i32 =
            sqlx::query_scalar("SELECT max(position) FROM community_roles WHERE community_id = $1")
                .bind(id)
                .fetch_one(&mut *tx)
                .await?;
        if !(1..=highest).contains(&target) {
            return Err(ApiError::validation([(
                "position",
                "Must be between 1 and the highest role position",
            )]));
        }
        if !me.outranks(target) {
            return Err(ApiError::forbidden());
        }
        move_role(&mut tx, id, role_id, current.position, target).await?;
    }
    sqlx::query(
        "UPDATE community_roles SET name = $3, color = $4, permissions = $5
         WHERE community_id = $1 AND id = $2",
    )
    .bind(id)
    .bind(role_id)
    .bind(&role.name)
    .bind(&role.color)
    .bind(permissions::names(&role.permissions))
    .execute(&mut *tx)
    .await?;
    record(&mut tx, id, user.user_id, "role.update", Some(role_id)).await?;
    let updated = load(&mut tx, id, role_id).await?;
    tx.commit().await?;
    // Permissions changed: voice routing follows now, not at the next check.
    crate::voice::nudge(&state);
    Ok(Json(updated))
}

/// Moves a role from `from` to `to`, shifting the roles in between by one.
/// The deferred unique constraint is checked at commit.
async fn move_role(
    conn: &mut PgConnection,
    community: Uuid,
    role: Uuid,
    from: i32,
    to: i32,
) -> Result<(), sqlx::Error> {
    if from == to {
        return Ok(());
    }
    let (low, high, shift) = if to < from {
        (to, from - 1, 1)
    } else {
        (from + 1, to, -1)
    };
    sqlx::query(
        "UPDATE community_roles SET position = position + $4
         WHERE community_id = $1 AND position BETWEEN $2 AND $3",
    )
    .bind(community)
    .bind(low)
    .bind(high)
    .bind(shift)
    .execute(&mut *conn)
    .await?;
    sqlx::query("UPDATE community_roles SET position = $3 WHERE community_id = $1 AND id = $2")
        .bind(community)
        .bind(role)
        .bind(to)
        .execute(conn)
        .await?;
    Ok(())
}

/// `DELETE /api/v1/communities/{id}/roles/{role_id}`: members lose the role;
/// roles above it move down one.
pub(super) async fn remove(
    State(state): State<AppState>,
    user: Authenticated,
    Path((id, role_id)): Path<(Uuid, Uuid)>,
) -> ApiResult<StatusCode> {
    let mut tx = state.db.begin().await?;
    let me = permissions::check(
        &mut tx,
        id,
        user.user_id,
        Need::Permission(Permission::RolesManage),
    )
    .await?;
    let (position, is_default, granted) = locate(&mut tx, id, role_id).await?;
    if is_default {
        return Err(ApiError::conflict("The default role cannot be deleted"));
    }
    // Deleting takes the role's permissions from its members.
    if !me.outranks(position) || !me.may_grant(&granted) {
        return Err(ApiError::forbidden());
    }
    sqlx::query("DELETE FROM community_roles WHERE community_id = $1 AND id = $2")
        .bind(id)
        .bind(role_id)
        .execute(&mut *tx)
        .await?;
    sqlx::query(
        "UPDATE community_roles SET position = position - 1 WHERE community_id = $1 AND position > $2",
    )
    .bind(id)
    .bind(position)
    .execute(&mut *tx)
    .await?;
    record(&mut tx, id, user.user_id, "role.delete", Some(role_id)).await?;
    tx.commit().await?;
    // Permissions changed: voice routing follows now, not at the next check.
    crate::voice::nudge(&state);
    Ok(StatusCode::NO_CONTENT)
}
