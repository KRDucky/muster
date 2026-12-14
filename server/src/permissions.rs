//! Community authorization: the permission catalog and the one function that
//! decides, `check_in` (`check` is its community-scope form). See
//! "Permission model" in docs/backend/ARCHITECTURE.md.
//!
//! Instance administrators get nothing here. Their few community actions
//! (suspend, restore, delete, transfer ownership) are separate audited
//! routes in `communities::admin`.
//!
//! Resolution for a member in a scope (`Grants::resolve`):
//!
//! 1. The owner holds every permission, everywhere.
//! 2. Start from the union of the member's community-wide roles, the default
//!    role included.
//! 3. In a group, or a channel in a group, add the member's roles for that
//!    group.
//! 4. Apply that group's overrides, then (in a category, or a channel in one)
//!    the category's, then (in a channel) the channel's. Each
//!    level has three steps, each applying allows and then denies: the default
//!    role's override; then the overrides of the member's other active roles
//!    (where two roles conflict, deny beats allow); then the member's own
//!    override. A later step can re-allow what an earlier one denied, so
//!    "hidden from everyone, shown to Squad" works.
//!
//! Only channel-scoped permissions (`Permission::channel_scoped`) may appear
//! in group roles and overrides, so community-wide powers cannot be granted
//! or taken away per group or channel. Rank (the hierarchy) comes from
//! community-wide roles only.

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
    ($($variant:ident => $name:literal, $scoped:literal, $description:literal;)+) => {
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

            /// Whether group roles and overrides may carry this permission.
            pub fn channel_scoped(self) -> bool {
                match self {
                    $(Permission::$variant => $scoped,)+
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
    CommunityManage => "community.manage", false, "Edit the community's name, tag and description";
    RolesManage => "roles.manage", false, "Create, edit, reorder, delete and assign roles below your own";
    MembersInvite => "members.invite", false, "Create invites (their links let people in without approval) and revoke your own";
    MembersKick => "members.kick", false, "Remove members whose highest role is below yours";
    MembersBan => "members.ban", false, "Ban and unban accounts whose highest role is below yours";
    MembersNick => "members.nick", false, "Change or clear the nicknames of members whose highest role is below yours";
    ApplicationsReview => "applications.review", false, "Read membership applications and approve or deny them";
    AuditView => "audit.view", false, "Read the community audit log";
    ChannelsView => "channels.view", true, "See a channel; without it the channel does not exist for you";
    ChannelsManage => "channels.manage", true, "Create, edit and delete groups, categories and channels, and set their overrides";
    MessagesSend => "messages.send", true, "Send messages in text channels, and edit your own";
    MessagesReact => "messages.react", true, "Add reactions to messages";
    MessagesManage => "messages.manage", true, "Post in announcement channels, pin messages, and delete anyone's messages";
    EmotesManage => "emotes.manage", false, "Add, rename and delete the community's custom emotes";
    DocumentsEdit => "documents.edit", true, "Create, edit, publish and delete documents, and see drafts";
    EventsManage => "events.manage", true, "Edit and delete anyone's events in calendar channels";
    VoiceConnect => "voice.connect", false, "Connect to the community's voice server";
    VoiceSpeak => "voice.speak", true, "Be heard in voice channels";
    VoiceWhisper => "voice.whisper", true, "Whisper from this channel to a person, channels or a role";
    VoiceBroadcast => "voice.broadcast", true, "Broadcast from this channel to every voice channel of a group";
    VoiceVideo => "voice.video", true, "Turn on a camera in voice channels";
    VoiceShare => "voice.share", true, "Share a screen, with its sound, in voice channels";
    VoiceModerate => "voice.moderate", true, "Server-mute, deafen, move and disconnect members in voice whose highest role is below yours";
    StreamLive => "stream.live", true, "Go live in stream channels: be seen and heard by everyone watching";
    NetMonitor => "net.monitor", true, "Hear this radio net while in voice";
    NetTransmit => "net.transmit", true, "Transmit on this radio net";
}

/// Permissions the default role starts with in a new community.
/// No `members.invite`: an invite link skips approval, so owners grant it
/// to the roles they trust.
pub const DEFAULT_ROLE_PERMISSIONS: &[Permission] = &[
    Permission::ChannelsView,
    Permission::MessagesSend,
    Permission::MessagesReact,
    Permission::VoiceConnect,
    Permission::VoiceSpeak,
    Permission::VoiceVideo,
    Permission::VoiceShare,
    Permission::NetMonitor,
    Permission::NetTransmit,
];

/// Roles a new community starts with above the default role, highest
/// first. They are ordinary roles: the owner can rename, change, reorder or
/// delete them (Weft decision "Backend 09: preset editable roles").
pub const PRESET_ROLES: &[(&str, &[Permission])] = &[
    ("Admin", Permission::ALL),
    (
        "Moderator",
        &[
            Permission::MembersKick,
            Permission::MembersBan,
            Permission::MembersNick,
            Permission::ApplicationsReview,
            Permission::AuditView,
            Permission::MessagesManage,
            Permission::VoiceModerate,
        ],
    ),
    (
        "Officer",
        &[
            Permission::ApplicationsReview,
            Permission::DocumentsEdit,
            Permission::EventsManage,
        ],
    ),
    ("Member", &[]),
];

/// Parses permission names; `Err` names the first unknown one. Duplicates
/// are removed and the result is in catalog order.
pub fn parse_all(names: &[String]) -> Result<Vec<Permission>, String> {
    let mut set = HashSet::new();
    for name in names {
        set.insert(Permission::parse(name).ok_or_else(|| name.clone())?);
    }
    Ok(in_order(&set))
}

fn in_order(set: &HashSet<Permission>) -> Vec<Permission> {
    Permission::ALL
        .iter()
        .copied()
        .filter(|permission| set.contains(permission))
        .collect()
}

/// Known permissions among stored names. Names no longer in the catalog are
/// ignored, never an error.
pub fn parse_stored(names: &[String]) -> HashSet<Permission> {
    names
        .iter()
        .filter_map(|name| Permission::parse(name))
        .collect()
}

pub fn names(permissions: &[Permission]) -> Vec<&'static str> {
    permissions
        .iter()
        .map(|permission| permission.name())
        .collect()
}

/// Where a permission is needed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    Community,
    Group(Uuid),
    Category(Uuid),
    Channel(Uuid),
}

/// Where permissions are resolved: a group, a category in it, a channel in
/// that category; each `None` where the place has none.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Place {
    pub group: Option<Uuid>,
    pub category: Option<Uuid>,
    pub channel: Option<Uuid>,
}

#[derive(Debug)]
struct RoleGrant {
    id: Uuid,
    is_default: bool,
    position: i32,
    group: Option<Uuid>,
    permissions: HashSet<Permission>,
}

#[derive(Debug)]
struct Override {
    group: Option<Uuid>,
    category: Option<Uuid>,
    channel: Option<Uuid>,
    /// `None`: the member's own override.
    role: Option<Uuid>,
    allow: HashSet<Permission>,
    deny: HashSet<Permission>,
}

/// One member's roles and the overrides that concern them: enough to
/// resolve their permissions anywhere in the community without more queries.
#[derive(Debug)]
pub struct Grants {
    is_owner: bool,
    roles: Vec<RoleGrant>,
    overrides: Vec<Override>,
}

impl Grants {
    /// Effective permissions at `place`, whose group and category must be
    /// those of its channel (or category).
    pub fn resolve(&self, place: Place) -> HashSet<Permission> {
        let Place {
            group,
            category,
            channel,
        } = place;
        if self.is_owner {
            return Permission::ALL.iter().copied().collect();
        }
        let active: Vec<&RoleGrant> = self
            .roles
            .iter()
            .filter(|role| role.group.is_none() || role.group == group)
            .collect();
        let mut granted: HashSet<Permission> = active
            .iter()
            .flat_map(|role| role.permissions.iter().copied())
            .collect();
        let default_role = self
            .roles
            .iter()
            .find(|role| role.is_default)
            .map(|role| role.id);
        let other_roles: HashSet<Uuid> = active
            .iter()
            .filter(|role| !role.is_default)
            .map(|role| role.id)
            .collect();
        #[derive(Clone, Copy, PartialEq)]
        enum Step {
            DefaultRole,
            OtherRoles,
            Member,
        }
        let mut apply_level = |at_level: &dyn Fn(&Override) -> bool| {
            for current in [Step::DefaultRole, Step::OtherRoles, Step::Member] {
                let step: Vec<&Override> = self
                    .overrides
                    .iter()
                    .filter(|o| at_level(o))
                    .filter(|o| {
                        let belongs = match o.role {
                            None => Step::Member,
                            Some(role) if Some(role) == default_role => Step::DefaultRole,
                            Some(role) if other_roles.contains(&role) => Step::OtherRoles,
                            Some(_) => return false,
                        };
                        belongs == current
                    })
                    .collect();
                for o in &step {
                    granted.extend(o.allow.iter().copied());
                }
                for o in &step {
                    for denied in &o.deny {
                        granted.remove(denied);
                    }
                }
            }
        };
        if let Some(group) = group {
            apply_level(&|o| o.group == Some(group));
        }
        if let Some(category) = category {
            apply_level(&|o| o.category == Some(category));
        }
        if let Some(channel) = channel {
            apply_level(&|o| o.channel == Some(channel));
        }
        granted
    }

    /// Position of the member's highest community-wide role (0 = default).
    fn highest(&self) -> i32 {
        self.roles
            .iter()
            .filter(|role| role.group.is_none())
            .map(|role| role.position)
            .max()
            .unwrap_or(0)
    }
}

/// A member's standing in one community and scope, as `check_in` found it.
#[derive(Debug)]
pub struct Membership {
    pub community_id: Uuid,
    pub user_id: Uuid,
    pub is_owner: bool,
    pub suspended: bool,
    /// The owner deleted the community; it is purged when the grace ends.
    pub deleting: bool,
    /// Position of the member's highest community-wide role.
    highest: i32,
    /// Permissions in the scope that was checked.
    granted: HashSet<Permission>,
    grants: Grants,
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

    /// Whether this member may grant or revoke every one of `permissions` in
    /// the checked scope.
    pub fn may_grant<'a>(&self, permissions: impl IntoIterator<Item = &'a Permission>) -> bool {
        permissions
            .into_iter()
            .all(|permission| self.has(*permission))
    }

    /// Effective permissions in the checked scope, in catalog order.
    pub fn effective(&self) -> Vec<Permission> {
        if self.is_owner {
            return Permission::ALL.to_vec();
        }
        in_order(&self.granted)
    }

    /// Permissions in a category of the same community, as `in_channel`.
    pub fn in_category(&self, group: Option<Uuid>, category: Uuid) -> HashSet<Permission> {
        self.grants.resolve(Place {
            group,
            category: Some(category),
            channel: None,
        })
    }

    /// Permissions in another channel of the same community, resolved from
    /// data already loaded (for filtering lists).
    pub fn in_channel(
        &self,
        group: Option<Uuid>,
        category: Option<Uuid>,
        channel: Uuid,
    ) -> HashSet<Permission> {
        self.grants.resolve(Place {
            group,
            category,
            channel: Some(channel),
        })
    }
}

/// What a route needs from the caller.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Need {
    /// Membership. Allowed while the community is suspended or being deleted.
    View,
    /// Membership in an active community; the route checks permissions itself.
    Active,
    /// A permission, in an active community.
    Permission(Permission),
    /// Ownership, in an active community.
    Owner,
}

pub fn community_deleting() -> ApiError {
    ApiError::new(
        StatusCode::CONFLICT,
        "community_deleting",
        "This community is being deleted; its owner can still restore it",
    )
}

pub fn community_suspended() -> ApiError {
    ApiError::new(
        StatusCode::FORBIDDEN,
        "community_suspended",
        "An instance administrator suspended this community",
    )
}

/// `check_in` at community scope.
pub async fn check(
    conn: &mut PgConnection,
    community: Uuid,
    user: Uuid,
    need: Need,
) -> ApiResult<Membership> {
    check_in(conn, community, user, Scope::Community, need).await
}

/// `check_in_shared` at community scope: for reads.
pub async fn check_shared(
    conn: &mut PgConnection,
    community: Uuid,
    user: Uuid,
    need: Need,
) -> ApiResult<Membership> {
    check_in_shared(conn, community, user, Scope::Community, need).await
}

/// Decides whether `user` may do what `need` describes in `scope` of
/// `community`. The only community authorization path.
///
/// Locks the community row (`FOR UPDATE`), so when called inside a
/// transaction, authorization and the change it guards see the same roles
/// and overrides: two moderators cannot demote each other concurrently.
///
/// Non-members, missing communities, groups, categories and channels, and
/// categories and channels the member cannot view, are all `404`, so their
/// existence does not leak. Members lacking the need get `403`.
pub async fn check_in(
    conn: &mut PgConnection,
    community: Uuid,
    user: Uuid,
    scope: Scope,
    need: Need,
) -> ApiResult<Membership> {
    decide(conn, community, user, scope, need, Lock::Exclusive).await
}

/// As `check_in`, with a shared lock on the community: for frequent actions
/// that change no roles, members or overrides (sending messages), so they
/// do not queue behind each other. Role and override changes, which take
/// the exclusive lock, still wait for them and are waited for.
pub async fn check_in_shared(
    conn: &mut PgConnection,
    community: Uuid,
    user: Uuid,
    scope: Scope,
    need: Need,
) -> ApiResult<Membership> {
    decide(conn, community, user, scope, need, Lock::Shared).await
}

#[derive(Clone, Copy)]
enum Lock {
    Exclusive,
    Shared,
}

async fn decide(
    conn: &mut PgConnection,
    community: Uuid,
    user: Uuid,
    scope: Scope,
    need: Need,
    lock: Lock,
) -> ApiResult<Membership> {
    let query = match lock {
        Lock::Exclusive => concat!(community_row!(), " FOR UPDATE OF c"),
        Lock::Shared => concat!(community_row!(), " FOR SHARE OF c"),
    };
    let row: Option<(Uuid, bool, bool)> = sqlx::query_as(query)
        .bind(community)
        .bind(user)
        .fetch_optional(&mut *conn)
        .await?;
    let Some((owner, suspended, deleting)) = row else {
        return Err(ApiError::not_found());
    };
    // Before anything about the place: a locked community answers the same
    // whether the place is hidden, missing or there.
    if suspended && need != Need::View {
        return Err(community_suspended());
    }
    if deleting && need != Need::View {
        return Err(community_deleting());
    }
    let grants = load_grants(conn, community, user, owner == user).await?;
    let place = match scope {
        Scope::Community => Place::default(),
        Scope::Group(group) => {
            let exists: bool = sqlx::query_scalar(
                "SELECT EXISTS (SELECT 1 FROM community_groups WHERE community_id = $1 AND id = $2)",
            )
            .bind(community)
            .bind(group)
            .fetch_one(&mut *conn)
            .await?;
            if !exists {
                return Err(ApiError::not_found());
            }
            Place {
                group: Some(group),
                ..Place::default()
            }
        }
        Scope::Category(category) => {
            let group: Option<Option<Uuid>> = sqlx::query_scalar(
                "SELECT group_id FROM channel_categories WHERE community_id = $1 AND id = $2",
            )
            .bind(community)
            .bind(category)
            .fetch_optional(&mut *conn)
            .await?;
            Place {
                group: group.ok_or_else(ApiError::not_found)?,
                category: Some(category),
                channel: None,
            }
        }
        Scope::Channel(channel) => {
            let found: Option<(Option<Uuid>, Option<Uuid>)> = sqlx::query_as(
                "SELECT group_id, category_id FROM channels WHERE community_id = $1 AND id = $2",
            )
            .bind(community)
            .bind(channel)
            .fetch_optional(&mut *conn)
            .await?;
            let (group, category) = found.ok_or_else(ApiError::not_found)?;
            Place {
                group,
                category,
                channel: Some(channel),
            }
        }
    };
    // Channels and categories the member cannot view do not exist for them.
    let hidden_place = place.channel.is_some() || place.category.is_some();
    let membership = Membership {
        community_id: community,
        user_id: user,
        is_owner: owner == user,
        suspended,
        deleting,
        highest: grants.highest(),
        granted: grants.resolve(place),
        grants,
    };
    if hidden_place && !membership.has(Permission::ChannelsView) {
        return Err(ApiError::not_found());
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

macro_rules! community_row {
    () => {
        "SELECT c.owner_id, c.status = 'suspended', c.deleting_at IS NOT NULL
         FROM communities c
         JOIN community_members m ON m.community_id = c.id AND m.user_id = $2
         WHERE c.id = $1"
    };
}
use community_row;

/// Channels of type `kind` that `user` can view, in every community they
/// belong to. Takes each community's shared lock, as `check_in_shared` does.
pub(crate) async fn visible_channels(
    conn: &mut PgConnection,
    user: Uuid,
    kind: &str,
) -> ApiResult<Vec<Uuid>> {
    let communities: Vec<Uuid> = sqlx::query_scalar(
        "SELECT DISTINCT m.community_id FROM community_members m
         JOIN channels ch ON ch.community_id = m.community_id AND ch.type = $2
         WHERE m.user_id = $1
         ORDER BY m.community_id",
    )
    .bind(user)
    .bind(kind)
    .fetch_all(&mut *conn)
    .await?;
    let mut visible = Vec::new();
    for community in communities {
        let membership =
            match check_in_shared(conn, community, user, Scope::Community, Need::View).await {
                Ok(membership) => membership,
                // Left the community since the list was read.
                Err(error) if error.code() == "not_found" => continue,
                Err(error) => return Err(error),
            };
        let channels: Vec<(Uuid, Option<Uuid>, Option<Uuid>)> = sqlx::query_as(
            "SELECT id, group_id, category_id FROM channels WHERE community_id = $1 AND type = $2",
        )
        .bind(community)
        .bind(kind)
        .fetch_all(&mut *conn)
        .await?;
        visible.extend(
            channels
                .into_iter()
                .filter_map(|(channel, group, category)| {
                    membership
                        .in_channel(group, category, channel)
                        .contains(&Permission::ChannelsView)
                        .then_some(channel)
                }),
        );
    }
    Ok(visible)
}

/// Of `candidates`, the members of `community` who can view `channel` now:
/// whom to send the channel's events to. Resolves every candidate with the
/// same rules as `check_in`, from a fixed number of queries.
pub async fn channel_viewers(
    conn: &mut PgConnection,
    community: Uuid,
    channel: Uuid,
    candidates: &[Uuid],
) -> Result<Vec<Uuid>, sqlx::Error> {
    let Some((owner, group, category)): Option<(Uuid, Option<Uuid>, Option<Uuid>)> =
        sqlx::query_as(
            "SELECT c.owner_id, ch.group_id, ch.category_id FROM channels ch
         JOIN communities c ON c.id = ch.community_id
         WHERE ch.id = $1 AND ch.community_id = $2",
        )
        .bind(channel)
        .bind(community)
        .fetch_optional(&mut *conn)
        .await?
    else {
        return Ok(Vec::new());
    };
    let members: Vec<Uuid> = sqlx::query_scalar(
        "SELECT user_id FROM community_members WHERE community_id = $1 AND user_id = ANY($2)",
    )
    .bind(community)
    .bind(candidates)
    .fetch_all(&mut *conn)
    .await?;
    if members.is_empty() {
        return Ok(members);
    }
    let roles: Vec<RoleRow> = sqlx::query_as(
        "SELECT id, is_default, position, group_id, permissions FROM community_roles
         WHERE community_id = $1",
    )
    .bind(community)
    .fetch_all(&mut *conn)
    .await?;
    let held: Vec<(Uuid, Uuid)> = sqlx::query_as(
        "SELECT user_id, role_id FROM community_member_roles
         WHERE community_id = $1 AND user_id = ANY($2)",
    )
    .bind(community)
    .bind(&members)
    .fetch_all(&mut *conn)
    .await?;
    // Only overrides on this channel, its category or its group can matter.
    let overrides: Vec<OverrideRow> = sqlx::query_as(concat!(
        "SELECT ",
        override_columns!(),
        " FROM permission_overrides
         WHERE community_id = $1 AND (channel_id = $2 OR category_id = $3 OR group_id = $4)"
    ))
    .bind(community)
    .bind(channel)
    .bind(category)
    .bind(group)
    .fetch_all(&mut *conn)
    .await?;

    let viewers = members
        .into_iter()
        .filter(|&member| {
            let mine: HashSet<Uuid> = held
                .iter()
                .filter(|(user, _)| *user == member)
                .map(|(_, role)| *role)
                .collect();
            let grants = Grants {
                is_owner: member == owner,
                roles: roles
                    .iter()
                    .filter(|role| role.1 || mine.contains(&role.0))
                    .map(|(id, is_default, position, group, names)| RoleGrant {
                        id: *id,
                        is_default: *is_default,
                        position: *position,
                        group: *group,
                        permissions: parse_stored(names),
                    })
                    .collect(),
                overrides: overrides
                    .iter()
                    .filter(|row| {
                        row.user_id == Some(member)
                            || row.role_id.is_some_and(|role| {
                                mine.contains(&role) || roles.iter().any(|r| r.0 == role && r.1)
                            })
                    })
                    .map(OverrideRow::parse)
                    .collect(),
            };
            grants
                .resolve(Place {
                    group,
                    category,
                    channel: Some(channel),
                })
                .contains(&Permission::ChannelsView)
        })
        .collect();
    Ok(viewers)
}

type RoleRow = (Uuid, bool, i32, Option<Uuid>, Vec<String>);

macro_rules! override_columns {
    () => {
        "user_id, group_id, category_id, channel_id, role_id, allow, deny"
    };
}
use override_columns;

/// A `permission_overrides` row as read.
#[derive(sqlx::FromRow)]
struct OverrideRow {
    user_id: Option<Uuid>,
    group_id: Option<Uuid>,
    category_id: Option<Uuid>,
    channel_id: Option<Uuid>,
    role_id: Option<Uuid>,
    allow: Vec<String>,
    deny: Vec<String>,
}

impl OverrideRow {
    fn parse(&self) -> Override {
        Override {
            group: self.group_id,
            category: self.category_id,
            channel: self.channel_id,
            role: self.role_id,
            allow: parse_stored(&self.allow),
            deny: parse_stored(&self.deny),
        }
    }
}

async fn load_grants(
    conn: &mut PgConnection,
    community: Uuid,
    user: Uuid,
    is_owner: bool,
) -> Result<Grants, sqlx::Error> {
    let roles: Vec<RoleRow> = sqlx::query_as(
        "SELECT r.id, r.is_default, r.position, r.group_id, r.permissions FROM community_roles r
         WHERE r.community_id = $1
           AND (r.is_default OR r.id IN (
                SELECT role_id FROM community_member_roles
                WHERE community_id = $1 AND user_id = $2))",
    )
    .bind(community)
    .bind(user)
    .fetch_all(&mut *conn)
    .await?;
    let role_ids: Vec<Uuid> = roles.iter().map(|role| role.0).collect();
    let overrides: Vec<OverrideRow> = sqlx::query_as(concat!(
        "SELECT ",
        override_columns!(),
        " FROM permission_overrides
         WHERE community_id = $1 AND (user_id = $2 OR role_id = ANY($3))"
    ))
    .bind(community)
    .bind(user)
    .bind(&role_ids)
    .fetch_all(&mut *conn)
    .await?;
    Ok(Grants {
        is_owner,
        roles: roles
            .into_iter()
            .map(|(id, is_default, position, group, names)| RoleGrant {
                id,
                is_default,
                position,
                group,
                permissions: parse_stored(&names),
            })
            .collect(),
        overrides: overrides.iter().map(OverrideRow::parse).collect(),
    })
}

pub(crate) fn router() -> Router<AppState> {
    Router::new().route("/api/v1/permissions", get(catalog))
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct CatalogEntry {
    name: &'static str,
    description: &'static str,
    /// May appear in group roles and in group and channel overrides.
    channel_scoped: bool,
}

/// `GET /api/v1/permissions`: every permission a role can hold.
async fn catalog() -> Json<Vec<CatalogEntry>> {
    Json(
        Permission::ALL
            .iter()
            .map(|permission| CatalogEntry {
                name: permission.name(),
                description: permission.description(),
                channel_scoped: permission.channel_scoped(),
            })
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::Permission::*;
    use super::*;

    /// The web client's role editor reads `GET /permissions`; its mock mode
    /// uses app/src/mocks/permissions.json, which must say the same.
    #[tokio::test]
    async fn the_web_clients_mock_catalogue_matches() {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../app/src/mocks/permissions.json"
        );
        let mock: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(path).expect(path)).unwrap();
        // What GET /api/v1/permissions answers, serialized as it is served.
        let served = serde_json::to_value(catalog().await.0).unwrap();
        assert_eq!(served, mock, "update app/src/mocks/permissions.json");
    }

    fn set(permissions: &[Permission]) -> HashSet<Permission> {
        permissions.iter().copied().collect()
    }

    fn role(id: u128, position: i32, group: Option<u128>, permissions: &[Permission]) -> RoleGrant {
        RoleGrant {
            id: Uuid::from_u128(id),
            is_default: id == DEFAULT,
            position,
            group: group.map(Uuid::from_u128),
            permissions: set(permissions),
        }
    }

    fn at(
        group: Option<u128>,
        channel: Option<u128>,
        role: Option<u128>,
        allow: &[Permission],
        deny: &[Permission],
    ) -> Override {
        Override {
            group: group.map(Uuid::from_u128),
            category: None,
            channel: channel.map(Uuid::from_u128),
            role: role.map(Uuid::from_u128),
            allow: set(allow),
            deny: set(deny),
        }
    }

    fn grants(roles: Vec<RoleGrant>, overrides: Vec<Override>) -> Grants {
        Grants {
            is_owner: false,
            roles,
            overrides,
        }
    }

    const G: u128 = 100;
    const OTHER_G: u128 = 101;
    const C: u128 = 200;
    const DEFAULT: u128 = 1;
    const OFFICER: u128 = 2;
    const SQUAD: u128 = 3;

    fn resolve(g: &Grants, group: Option<u128>, channel: Option<u128>) -> HashSet<Permission> {
        resolve_in(g, group, None, channel)
    }

    fn resolve_in(
        g: &Grants,
        group: Option<u128>,
        category: Option<u128>,
        channel: Option<u128>,
    ) -> HashSet<Permission> {
        g.resolve(Place {
            group: group.map(Uuid::from_u128),
            category: category.map(Uuid::from_u128),
            channel: channel.map(Uuid::from_u128),
        })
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
            [CommunityManage, MembersKick],
            "deduplicated, catalog order"
        );
        assert_eq!(
            parse_all(&["roles.manage".into(), "root.everything".into()]),
            Err("root.everything".into())
        );
        assert_eq!(
            parse_stored(&["gone.away".into(), "channels.view".into()]),
            set(&[ChannelsView])
        );
    }

    #[test]
    fn group_roles_apply_only_in_their_group() {
        let g = grants(
            vec![
                role(DEFAULT, 0, None, &[ChannelsView]),
                role(SQUAD, 5, Some(G), &[ChannelsManage]),
            ],
            vec![],
        );
        assert_eq!(resolve(&g, None, None), set(&[ChannelsView]));
        assert_eq!(
            resolve(&g, Some(G), None),
            set(&[ChannelsView, ChannelsManage])
        );
        assert_eq!(
            resolve(&g, Some(G), Some(C)),
            set(&[ChannelsView, ChannelsManage])
        );
        assert_eq!(resolve(&g, Some(OTHER_G), None), set(&[ChannelsView]));
        assert_eq!(g.highest(), 0, "group roles do not raise rank");
    }

    const CAT: u128 = 300;

    fn at_category(
        category: u128,
        role: Option<u128>,
        allow: &[Permission],
        deny: &[Permission],
    ) -> Override {
        Override {
            group: None,
            category: Some(Uuid::from_u128(category)),
            channel: None,
            role: role.map(Uuid::from_u128),
            allow: set(allow),
            deny: set(deny),
        }
    }

    #[test]
    fn category_overrides_sit_between_group_and_channel() {
        let roles = || {
            vec![
                role(DEFAULT, 0, None, &[ChannelsView]),
                role(OFFICER, 2, None, &[ChannelsView]),
            ]
        };
        // Hidden in the category: every channel in it, and the category.
        let g = grants(
            roles(),
            vec![at_category(CAT, Some(DEFAULT), &[], &[ChannelsView])],
        );
        assert!(!resolve_in(&g, None, Some(CAT), Some(C)).contains(&ChannelsView));
        assert!(!resolve_in(&g, None, Some(CAT), None).contains(&ChannelsView));
        // Channels outside the category are untouched.
        assert!(resolve_in(&g, None, None, Some(C)).contains(&ChannelsView));
        assert!(resolve_in(&g, Some(G), Some(OTHER_G), Some(C)).contains(&ChannelsView));
        // After the group: the category re-allows what the group denied.
        let g = grants(
            roles(),
            vec![
                at(Some(G), None, Some(DEFAULT), &[], &[MessagesSend]),
                at_category(CAT, Some(DEFAULT), &[MessagesSend], &[]),
            ],
        );
        assert!(resolve_in(&g, Some(G), Some(CAT), Some(C)).contains(&MessagesSend));
        assert!(!resolve_in(&g, Some(G), None, Some(C)).contains(&MessagesSend));
        // Before the channel: a channel override re-allows what the category
        // denied, and the category's role steps follow the usual order.
        let g = grants(
            roles(),
            vec![
                at_category(CAT, Some(DEFAULT), &[], &[ChannelsView]),
                at(None, Some(C), Some(DEFAULT), &[ChannelsView], &[]),
            ],
        );
        assert!(resolve_in(&g, None, Some(CAT), Some(C)).contains(&ChannelsView));
        let g = grants(
            roles(),
            vec![
                at_category(CAT, Some(DEFAULT), &[], &[ChannelsView]),
                at_category(CAT, Some(OFFICER), &[ChannelsView], &[]),
            ],
        );
        assert!(resolve_in(&g, None, Some(CAT), Some(C)).contains(&ChannelsView));
        // A channel denies after a category allows.
        let g = grants(
            roles(),
            vec![
                at_category(CAT, None, &[MessagesManage], &[]),
                at(None, Some(C), None, &[], &[MessagesManage]),
            ],
        );
        assert!(resolve_in(&g, None, Some(CAT), None).contains(&MessagesManage));
        assert!(!resolve_in(&g, None, Some(CAT), Some(C)).contains(&MessagesManage));
    }

    #[test]
    fn overrides_apply_in_order_and_deny_wins_within_a_step() {
        let roles = || {
            vec![
                role(DEFAULT, 0, None, &[ChannelsView]),
                role(OFFICER, 2, None, &[ChannelsView, MembersKick]),
            ]
        };
        // A role override denying view hides only that channel.
        let g = grants(
            roles(),
            vec![at(None, Some(C), Some(DEFAULT), &[], &[ChannelsView])],
        );
        assert!(!resolve(&g, None, Some(C)).contains(&ChannelsView));
        assert!(resolve(&g, None, None).contains(&ChannelsView));
        // Hidden from everyone, shown to a role: the role step comes later.
        let g = grants(
            roles(),
            vec![
                at(None, Some(C), Some(DEFAULT), &[], &[ChannelsView]),
                at(None, Some(C), Some(OFFICER), &[ChannelsView], &[]),
            ],
        );
        assert!(resolve(&g, None, Some(C)).contains(&ChannelsView));
        // Two of the member's other roles conflicting at one level: deny wins.
        let mut both = roles();
        both.push(role(SQUAD, 1, None, &[]));
        let g = grants(
            both,
            vec![
                at(None, Some(C), Some(SQUAD), &[], &[ChannelsView]),
                at(None, Some(C), Some(OFFICER), &[ChannelsView], &[]),
            ],
        );
        assert!(!resolve(&g, None, Some(C)).contains(&ChannelsView));
        // The member's own override comes after role overrides and wins.
        let g = grants(
            roles(),
            vec![
                at(None, Some(C), Some(DEFAULT), &[], &[ChannelsView]),
                at(None, Some(C), None, &[ChannelsView], &[]),
            ],
        );
        assert!(resolve(&g, None, Some(C)).contains(&ChannelsView));
        // A channel override beats its group's.
        let g = grants(
            roles(),
            vec![
                at(Some(G), None, Some(DEFAULT), &[], &[ChannelsView]),
                at(None, Some(C), Some(DEFAULT), &[ChannelsView], &[]),
            ],
        );
        assert!(!resolve(&g, Some(G), None).contains(&ChannelsView));
        assert!(resolve(&g, Some(G), Some(C)).contains(&ChannelsView));
        // Even a member's own group override loses to a channel role override.
        let g = grants(
            roles(),
            vec![
                at(Some(G), None, None, &[ChannelsManage], &[]),
                at(None, Some(C), Some(DEFAULT), &[], &[ChannelsManage]),
            ],
        );
        assert!(resolve(&g, Some(G), None).contains(&ChannelsManage));
        assert!(!resolve(&g, Some(G), Some(C)).contains(&ChannelsManage));
        // Overrides of another group do not reach this one.
        let g = grants(
            roles(),
            vec![at(Some(OTHER_G), None, Some(DEFAULT), &[], &[ChannelsView])],
        );
        assert!(resolve(&g, Some(G), Some(C)).contains(&ChannelsView));
    }

    #[test]
    fn overrides_of_inactive_group_roles_are_ignored() {
        let g = grants(
            vec![
                role(DEFAULT, 0, None, &[ChannelsView]),
                role(SQUAD, 3, Some(OTHER_G), &[]),
            ],
            vec![at(None, Some(C), Some(SQUAD), &[ChannelsManage], &[])],
        );
        assert!(!resolve(&g, Some(G), Some(C)).contains(&ChannelsManage));
        assert!(resolve(&g, Some(OTHER_G), Some(C)).contains(&ChannelsManage));
    }

    #[test]
    fn owner_holds_everything_everywhere() {
        let mut g = grants(
            vec![role(DEFAULT, 0, None, &[])],
            vec![at(None, Some(C), None, &[], &[ChannelsView])],
        );
        g.is_owner = true;
        assert_eq!(resolve(&g, Some(G), Some(C)).len(), Permission::ALL.len());
    }

    fn member(highest: i32, granted: &[Permission], is_owner: bool) -> Membership {
        Membership {
            community_id: Uuid::nil(),
            user_id: Uuid::nil(),
            is_owner,
            suspended: false,
            deleting: false,
            highest,
            granted: set(granted),
            grants: grants(vec![], vec![]),
        }
    }

    #[test]
    fn hierarchy_and_grants() {
        let moderator = member(3, &[RolesManage, MembersKick], false);
        assert!(moderator.outranks(2));
        assert!(!moderator.outranks(3), "not its own highest role");
        assert!(!moderator.outranks(4));
        assert!(moderator.may_grant(&[MembersKick]));
        assert!(!moderator.may_grant(&[MembersKick, AuditView]));
        assert!(!moderator.has(CommunityManage));

        let everyone = member(0, &[RolesManage], false);
        assert!(!everyone.outranks(0), "default-role members outrank nobody");

        let owner = member(0, &[], true);
        assert!(owner.outranks(i32::MAX - 1));
        assert!(owner.may_grant(Permission::ALL));
        assert_eq!(owner.effective(), Permission::ALL);
    }
}
