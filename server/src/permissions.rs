//! Community authorization: the permission catalog and the one function that
//! decides, `check`. See "Permission model" in docs/backend/ARCHITECTURE.md.
//!
//! Instance administrators get nothing here. Their few community actions
//! (suspend, restore, delete, transfer ownership) are separate audited
//! routes in `communities::admin`.
//!
//! Resolution in this increment: the owner holds every permission; anyone
//! else holds the union of the default role and their assigned roles. Group
//! roles and channel overrides arrive with groups and channels.

use axum::{Router, http::StatusCode, routing::get};
use serde::Serialize;
use sqlx::PgConnection;
use std::collections::HashSet;
use uuid::Uuid;

use crate::{
    AppState,
    api::{ApiError, ApiResult, Json},
};

macro_rules! permissions {
    ($($variant:ident => $name:literal, $description:literal;)+) => {
        /// A community permission. Stored and sent as its `area.action` name.
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        pub enum Permission {
            $($variant,)+
        }

        impl Permission {
            pub const ALL: &[Permission] = &[$(Permission::$variant,)+];

            pub fn name(self) -> &'static str {
                match self {
                    $(Permission::$variant => $name,)+
                }
            }

            pub fn description(self) -> &'static str {
                match self {
                    $(Permission::$variant => $description,)+
                }
            }

            pub fn parse(name: &str) -> Option<Self> {
                match name {
                    $($name => Some(Permission::$variant),)+
                    _ => None,
                }
            }
        }
    };
}

permissions! {
    CommunityManage => "community.manage", "Edit the community's name, tag and description";
    RolesManage => "roles.manage", "Create, edit, reorder, delete and assign roles below your own";
    MembersInvite => "members.invite", "Create community invites and revoke your own";
    MembersKick => "members.kick", "Remove members whose highest role is below yours";
    AuditView => "audit.view", "Read the community audit log";
}

/// Permissions the default role starts with in a new community.
pub const DEFAULT_ROLE_PERMISSIONS: &[Permission] = &[Permission::MembersInvite];

/// Parses permission names; `Err` names the first unknown one. Duplicates
/// are removed and the result is in catalog order.
pub fn parse_all(names: &[String]) -> Result<Vec<Permission>, String> {
    let mut set = HashSet::new();
    for name in names {
        set.insert(Permission::parse(name).ok_or_else(|| name.clone())?);
    }
    Ok(Permission::ALL
        .iter()
        .copied()
        .filter(|permission| set.contains(permission))
        .collect())
}

pub fn names(permissions: &[Permission]) -> Vec<&'static str> {
    permissions
        .iter()
        .map(|permission| permission.name())
        .collect()
}

/// A member's standing in one community, as `check` found it.
#[derive(Debug)]
pub struct Membership {
    pub community_id: Uuid,
    pub user_id: Uuid,
    pub is_owner: bool,
    pub suspended: bool,
    /// Position of the member's highest role (0 = only the default role).
    highest: i32,
    granted: HashSet<Permission>,
}

impl Membership {
    pub fn has(&self, permission: Permission) -> bool {
        self.is_owner || self.granted.contains(&permission)
    }

    /// Whether this member outranks a role at `position`, and so may edit,
    /// move, assign, remove or delete it. The owner outranks every role.
    pub fn outranks(&self, position: i32) -> bool {
        self.is_owner || position < self.highest
    }

    /// Whether this member may grant or revoke every one of `permissions`.
    pub fn may_grant(&self, permissions: &[Permission]) -> bool {
        permissions.iter().all(|permission| self.has(*permission))
    }

    /// Effective permissions, in catalog order.
    pub fn effective(&self) -> Vec<Permission> {
        Permission::ALL
            .iter()
            .copied()
            .filter(|permission| self.has(*permission))
            .collect()
    }
}

/// What a route needs from the caller.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Need {
    /// Membership. Allowed while the community is suspended.
    View,
    /// Membership in an active community; the route checks permissions itself.
    Active,
    /// A permission, in an active community.
    Permission(Permission),
    /// Ownership, in an active community.
    Owner,
}

pub fn community_suspended() -> ApiError {
    ApiError::new(
        StatusCode::FORBIDDEN,
        "community_suspended",
        "An instance administrator suspended this community",
    )
}

/// Decides whether `user` may do what `need` describes in `community`.
///
/// Locks the community row (`FOR UPDATE`), so when called inside a
/// transaction, authorization and the change it guards see the same roles:
/// two moderators cannot demote each other concurrently.
///
/// Non-members (and missing communities) get `404`, so a community's
/// existence does not leak; members lacking the need get `403`.
pub async fn check(
    conn: &mut PgConnection,
    community: Uuid,
    user: Uuid,
    need: Need,
) -> ApiResult<Membership> {
    let row: Option<(Uuid, bool)> = sqlx::query_as(
        "SELECT c.owner_id, c.status = 'suspended'
         FROM communities c
         JOIN community_members m ON m.community_id = c.id AND m.user_id = $2
         WHERE c.id = $1
         FOR UPDATE OF c",
    )
    .bind(community)
    .bind(user)
    .fetch_optional(&mut *conn)
    .await?;
    let Some((owner, suspended)) = row else {
        return Err(ApiError::not_found());
    };
    let roles: Vec<(i32, Vec<String>)> = sqlx::query_as(
        "SELECT r.position, r.permissions FROM community_roles r
         WHERE r.community_id = $1
           AND (r.is_default OR r.id IN (
                SELECT role_id FROM community_member_roles
                WHERE community_id = $1 AND user_id = $2))",
    )
    .bind(community)
    .bind(user)
    .fetch_all(&mut *conn)
    .await?;
    let membership = Membership {
        community_id: community,
        user_id: user,
        is_owner: owner == user,
        suspended,
        highest: roles
            .iter()
            .map(|(position, _)| *position)
            .max()
            .unwrap_or(0),
        // Names no longer in the catalog are ignored, never an error.
        granted: roles
            .iter()
            .flat_map(|(_, names)| names.iter().filter_map(|name| Permission::parse(name)))
            .collect(),
    };
    if suspended && need != Need::View {
        return Err(community_suspended());
    }
    let allowed = match need {
        Need::View | Need::Active => true,
        Need::Permission(permission) => membership.has(permission),
        Need::Owner => membership.is_owner,
    };
    if !allowed {
        return Err(ApiError::forbidden());
    }
    Ok(membership)
}

pub(crate) fn router() -> Router<AppState> {
    Router::new().route("/api/v1/permissions", get(catalog))
}

#[derive(Serialize)]
struct CatalogEntry {
    name: &'static str,
    description: &'static str,
}

/// `GET /api/v1/permissions`: every permission a role can hold.
async fn catalog() -> Json<Vec<CatalogEntry>> {
    Json(
        Permission::ALL
            .iter()
            .map(|permission| CatalogEntry {
                name: permission.name(),
                description: permission.description(),
            })
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn member(highest: i32, granted: &[Permission], is_owner: bool) -> Membership {
        Membership {
            community_id: Uuid::nil(),
            user_id: Uuid::nil(),
            is_owner,
            suspended: false,
            highest,
            granted: granted.iter().copied().collect(),
        }
    }

    #[test]
    fn names_round_trip_and_unknown_names_are_refused() {
        for permission in Permission::ALL {
            assert_eq!(Permission::parse(permission.name()), Some(*permission));
            let (area, action) = permission.name().split_once('.').unwrap();
            assert!(!area.is_empty() && !action.is_empty());
        }
        let parsed = parse_all(&[
            "members.kick".into(),
            "community.manage".into(),
            "members.kick".into(),
        ])
        .unwrap();
        assert_eq!(
            parsed,
            [Permission::CommunityManage, Permission::MembersKick],
            "deduplicated, catalog order"
        );
        assert_eq!(
            parse_all(&["roles.manage".into(), "root.everything".into()]),
            Err("root.everything".into())
        );
    }

    #[test]
    fn hierarchy_and_grants() {
        let moderator = member(
            3,
            &[Permission::RolesManage, Permission::MembersKick],
            false,
        );
        assert!(moderator.outranks(2));
        assert!(!moderator.outranks(3), "not its own highest role");
        assert!(!moderator.outranks(4));
        assert!(moderator.may_grant(&[Permission::MembersKick]));
        assert!(!moderator.may_grant(&[Permission::MembersKick, Permission::AuditView]));
        assert!(!moderator.has(Permission::CommunityManage));

        let everyone = member(0, &[Permission::RolesManage], false);
        assert!(
            !everyone.outranks(0),
            "default-role members outrank nothing"
        );

        let owner = member(0, &[], true);
        assert!(owner.outranks(i32::MAX - 1));
        assert!(owner.may_grant(Permission::ALL));
        assert_eq!(owner.effective(), Permission::ALL);
    }
}
