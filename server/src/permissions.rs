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

#[derive(Clone, Debug)]
struct RoleGrant {
    id: Uuid,
    is_default: bool,
    position: i32,
    group: Option<Uuid>,
    permissions: HashSet<Permission>,
}

#[derive(Clone, Debug)]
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
    #[cfg(test)]
    decided(community);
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

/// Per-community count of `decide` calls, for tests that show a pass
/// checks from a snapshot instead.
#[cfg(test)]
static DECIDES: std::sync::Mutex<Option<std::collections::HashMap<Uuid, usize>>> =
    std::sync::Mutex::new(None);

#[cfg(test)]
fn decided(community: Uuid) {
    let mut counts = DECIDES
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    *counts.get_or_insert_default().entry(community).or_default() += 1;
}

/// How many times `community`'s members were checked one by one.
#[cfg(test)]
pub(crate) fn decides(community: Uuid) -> usize {
    DECIDES
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .as_ref()
        .and_then(|counts| counts.get(&community).copied())
        .unwrap_or(0)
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

/// Whose standing a [`Snapshot`] loads.
#[derive(Clone, Copy, Debug)]
pub enum Users<'a> {
    /// Every member (used by the parity test, which compares every
    /// member's answers).
    All,
    /// Only these accounts. Anyone else is answered as a non-member.
    Only(&'a [Uuid]),
}

/// A community's roles, members and overrides, read at one moment, that
/// answer the same questions as `check_in_shared` and `channel_viewers`
/// without a query per question: for passes that check many members.
#[derive(Debug)]
pub struct Snapshot {
    /// `None` when the community is gone: every answer is no.
    community: Option<Community>,
    members: HashSet<Uuid>,
    roles: Vec<RoleGrant>,
    /// Explicit role grants per member (the default role is implicit).
    held: std::collections::HashMap<Uuid, HashSet<Uuid>>,
    /// Each override, with the member it is for (`None`: a role's).
    overrides: Vec<(Option<Uuid>, Override)>,
    /// Each channel's group, category and type.
    channels: std::collections::HashMap<Uuid, (Option<Uuid>, Option<Uuid>, String)>,
    groups: HashSet<Uuid>,
}

#[derive(Debug)]
struct Community {
    owner: Uuid,
    /// Suspended or being deleted: nothing but viewing is allowed.
    locked: bool,
}

impl Snapshot {
    /// Reads `community` for `users` in one read-only, repeatable-read
    /// transaction, so every answer comes from the same moment. A fixed
    /// number of queries, whatever the number of members. Unlike
    /// `check_in_shared` it takes no lock, so it does not wait for a role
    /// or override change in progress: it answers as before that change,
    /// and the next pass sees it.
    pub async fn load(
        conn: &mut PgConnection,
        community: Uuid,
        users: Users<'_>,
    ) -> Result<Snapshot, sqlx::Error> {
        use sqlx::Connection;
        let only: Option<Vec<Uuid>> = match users {
            Users::All => None,
            Users::Only(users) => Some(users.to_vec()),
        };
        let mut tx = conn.begin().await?;
        sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
            .execute(&mut *tx)
            .await?;
        let found: Option<(Uuid, bool)> = sqlx::query_as(
            "SELECT owner_id, status = 'suspended' OR deleting_at IS NOT NULL
             FROM communities WHERE id = $1",
        )
        .bind(community)
        .fetch_optional(&mut *tx)
        .await?;
        // Separate statements for all and some members, so a prepared
        // plan for some searches the index on both columns.
        let members: HashSet<Uuid> = sqlx::query_scalar(if only.is_some() {
            "SELECT user_id FROM community_members WHERE community_id = $1 AND user_id = ANY($2)"
        } else {
            "SELECT user_id FROM community_members WHERE community_id = $1 AND $2::uuid[] IS NULL"
        })
        .bind(community)
        .bind(&only)
        .fetch_all(&mut *tx)
        .await?
        .into_iter()
        .collect();
        let roles: Vec<RoleRow> = sqlx::query_as(
            "SELECT id, is_default, position, group_id, permissions FROM community_roles
             WHERE community_id = $1",
        )
        .bind(community)
        .fetch_all(&mut *tx)
        .await?;
        let held_rows: Vec<(Uuid, Uuid)> = sqlx::query_as(if only.is_some() {
            "SELECT user_id, role_id FROM community_member_roles
             WHERE community_id = $1 AND user_id = ANY($2)"
        } else {
            "SELECT user_id, role_id FROM community_member_roles
             WHERE community_id = $1 AND $2::uuid[] IS NULL"
        })
        .bind(community)
        .bind(&only)
        .fetch_all(&mut *tx)
        .await?;
        let overrides: Vec<OverrideRow> = sqlx::query_as(if only.is_some() {
            concat!(
                "SELECT ",
                override_columns!(),
                " FROM permission_overrides
                 WHERE community_id = $1 AND (role_id IS NOT NULL OR user_id = ANY($2))"
            )
        } else {
            concat!(
                "SELECT ",
                override_columns!(),
                " FROM permission_overrides WHERE community_id = $1 AND $2::uuid[] IS NULL"
            )
        })
        .bind(community)
        .bind(&only)
        .fetch_all(&mut *tx)
        .await?;
        let channels: Vec<(Uuid, Option<Uuid>, Option<Uuid>, String)> = sqlx::query_as(
            "SELECT id, group_id, category_id, type FROM channels WHERE community_id = $1",
        )
        .bind(community)
        .fetch_all(&mut *tx)
        .await?;
        let groups: HashSet<Uuid> =
            sqlx::query_scalar("SELECT id FROM community_groups WHERE community_id = $1")
                .bind(community)
                .fetch_all(&mut *tx)
                .await?
                .into_iter()
                .collect();
        tx.commit().await?;
        let mut held: std::collections::HashMap<Uuid, HashSet<Uuid>> =
            std::collections::HashMap::new();
        for (user, role) in held_rows {
            held.entry(user).or_default().insert(role);
        }
        Ok(Snapshot {
            community: found.map(|(owner, locked)| Community { owner, locked }),
            members,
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
            held,
            overrides: overrides
                .iter()
                .map(|row| (row.user_id, row.parse()))
                .collect(),
            channels: channels
                .into_iter()
                .map(|(id, group, category, kind)| (id, (group, category, kind)))
                .collect(),
            groups,
        })
    }

    /// `user`'s roles and overrides, if they are a loaded member.
    fn grants(&self, user: Uuid) -> Option<Grants> {
        let community = self.community.as_ref()?;
        if !self.members.contains(&user) {
            return None;
        }
        let none = HashSet::new();
        let mine = self.held.get(&user).unwrap_or(&none);
        let roles: Vec<RoleGrant> = self
            .roles
            .iter()
            .filter(|role| role.is_default || mine.contains(&role.id))
            .cloned()
            .collect();
        let overrides = self
            .overrides
            .iter()
            .filter(|(member, o)| match (member, o.role) {
                (Some(member), _) => *member == user,
                (None, Some(role)) => roles.iter().any(|r| r.id == role),
                (None, None) => false,
            })
            .map(|(_, o)| o.clone())
            .collect();
        Some(Grants {
            is_owner: community.owner == user,
            roles,
            overrides,
        })
    }

    /// Where `channel` sits, if it is in this community.
    fn place(&self, channel: Uuid) -> Option<Place> {
        let (group, category, _) = self.channels.get(&channel)?;
        Some(Place {
            group: *group,
            category: *category,
            channel: Some(channel),
        })
    }

    fn active(&self) -> bool {
        self.community.as_ref().is_some_and(|c| !c.locked)
    }

    /// As `check_in_shared(.., Scope::Channel(channel), Need::Permission(permission))`
    /// succeeding.
    pub fn allows(&self, user: Uuid, channel: Uuid, permission: Permission) -> bool {
        if !self.active() {
            return false;
        }
        let (Some(place), Some(grants)) = (self.place(channel), self.grants(user)) else {
            return false;
        };
        if grants.is_owner {
            return true;
        }
        let granted = grants.resolve(place);
        granted.contains(&Permission::ChannelsView) && granted.contains(&permission)
    }

    /// As `check_in_shared(.., Scope::Community, Need::Permission(permission))`
    /// succeeding.
    pub fn allows_here(&self, user: Uuid, permission: Permission) -> bool {
        if !self.active() {
            return false;
        }
        self.grants(user).is_some_and(|grants| {
            grants.is_owner || grants.resolve(Place::default()).contains(&permission)
        })
    }

    /// As `channel_viewers` listing `user`: a member who can view
    /// `channel`, whatever the community's lock.
    pub fn views(&self, user: Uuid, channel: Uuid) -> bool {
        let (Some(place), Some(grants)) = (self.place(channel), self.grants(user)) else {
            return false;
        };
        grants.resolve(place).contains(&Permission::ChannelsView)
    }

    /// Whether `user` is a loaded member.
    pub fn is_member(&self, user: Uuid) -> bool {
        self.community.is_some() && self.members.contains(&user)
    }

    /// `channel`'s type, if it is in this community.
    pub fn channel_kind(&self, channel: Uuid) -> Option<&str> {
        self.channels
            .get(&channel)
            .map(|(_, _, kind)| kind.as_str())
    }

    /// Whether `role` is a role of this community.
    pub fn has_role(&self, role: Uuid) -> bool {
        self.roles.iter().any(|r| r.id == role)
    }

    /// Whether `group` is a group of this community.
    pub fn has_group(&self, group: Uuid) -> bool {
        self.groups.contains(&group)
    }

    /// The loaded members who hold `role` (everyone, for the default role).
    pub fn role_holders(&self, role: Uuid) -> HashSet<Uuid> {
        let Some(found) = self.roles.iter().find(|r| r.id == role) else {
            return HashSet::new();
        };
        self.members
            .iter()
            .copied()
            .filter(|member| {
                found.is_default
                    || self
                        .held
                        .get(member)
                        .is_some_and(|mine| mine.contains(&role))
            })
            .collect()
    }

    /// The channels of type `kind`.
    pub fn channels_of_kind(&self, kind: &str) -> HashSet<Uuid> {
        self.channels
            .iter()
            .filter(|(_, (_, _, of))| of == kind)
            .map(|(channel, _)| *channel)
            .collect()
    }

    /// The channels in `group`.
    pub fn channels_in_group(&self, group: Uuid) -> HashSet<Uuid> {
        self.channels
            .iter()
            .filter(|(_, (in_group, _, _))| *in_group == Some(group))
            .map(|(channel, _)| *channel)
            .collect()
    }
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

    /// The snapshot answers exactly as `check_in_shared` and
    /// `channel_viewers` do, for every member, place and permission, in an
    /// active, a suspended and a deleting community.
    #[tokio::test]
    #[ignore = "needs DATABASE_URL (a dedicated test database)"]
    async fn snapshot_matches_check_in_shared() -> anyhow::Result<()> {
        let pool = sqlx::postgres::PgPoolOptions::new()
            .connect(&std::env::var("DATABASE_URL")?)
            .await?;
        sqlx::migrate!("./migrations").run(&pool).await?;
        let id = Uuid::now_v7;
        let (community, owner, plain, moderator, grouped, denied, outsider) =
            (id(), id(), id(), id(), id(), id(), id());
        let (group, category, loose_category) = (id(), id(), id());
        let (open, in_category, net, stage) = (id(), id(), id(), id());
        let (default_role, mod_role, group_role) = (id(), id(), id());
        let tag = owner.simple().to_string();
        let mut tx = pool.begin().await?;
        for (n, user) in [owner, plain, moderator, grouped, denied, outsider]
            .into_iter()
            .enumerate()
        {
            sqlx::query("INSERT INTO users (id, username, display_name) VALUES ($1, $2, $2)")
                .bind(user)
                .bind(format!("p{n}{}", &tag[16..30]))
                .execute(&mut *tx)
                .await?;
        }
        sqlx::query(
            "INSERT INTO communities (id, name, tag, description, owner_id)
             VALUES ($1, $2, 'TEST', '', $3)",
        )
        .bind(community)
        .bind(format!("s{}", &tag[20..30]))
        .bind(owner)
        .execute(&mut *tx)
        .await?;
        for user in [owner, plain, moderator, grouped, denied] {
            sqlx::query("INSERT INTO community_members (community_id, user_id) VALUES ($1, $2)")
                .bind(community)
                .bind(user)
                .execute(&mut *tx)
                .await?;
        }
        sqlx::query("INSERT INTO community_groups (id, community_id, name) VALUES ($1, $2, 'g')")
            .bind(group)
            .bind(community)
            .execute(&mut *tx)
            .await?;
        for (cat, cat_group) in [(category, Some(group)), (loose_category, None)] {
            sqlx::query(
                "INSERT INTO channel_categories (id, community_id, group_id, name)
                 VALUES ($1, $2, $3, 'k')",
            )
            .bind(cat)
            .bind(community)
            .bind(cat_group)
            .execute(&mut *tx)
            .await?;
        }
        for (channel, ch_group, ch_category, kind) in [
            (open, None, None, "voice"),
            (in_category, Some(group), Some(category), "voice"),
            (net, Some(group), None, "net"),
            (stage, None, Some(loose_category), "stream"),
        ] {
            sqlx::query(
                "INSERT INTO channels (id, community_id, group_id, category_id, type, name)
                 VALUES ($1, $2, $3, $4, $5, 'c')",
            )
            .bind(channel)
            .bind(community)
            .bind(ch_group)
            .bind(ch_category)
            .bind(kind)
            .execute(&mut *tx)
            .await?;
        }
        for (role, position, role_group, granted) in [
            (
                default_role,
                0,
                None,
                vec!["channels.view", "voice.connect", "voice.speak"],
            ),
            (mod_role, 1, None, vec!["voice.whisper", "voice.broadcast"]),
            (
                group_role,
                2,
                Some(group),
                vec!["voice.speak", "net.transmit"],
            ),
        ] {
            sqlx::query(
                "INSERT INTO community_roles
                 (id, community_id, name, position, permissions, is_default, group_id)
                 VALUES ($1, $2, 'r', $3, $4, $5, $6)",
            )
            .bind(role)
            .bind(community)
            .bind(position)
            .bind(&granted)
            .bind(position == 0)
            .bind(role_group)
            .execute(&mut *tx)
            .await?;
        }
        for (user, role) in [
            (moderator, mod_role),
            (grouped, group_role),
            (denied, mod_role),
        ] {
            sqlx::query(
                "INSERT INTO community_member_roles (community_id, user_id, role_id)
                 VALUES ($1, $2, $3)",
            )
            .bind(community)
            .bind(user)
            .bind(role)
            .execute(&mut *tx)
            .await?;
        }
        // (group, category, channel, role, user, allow, deny)
        type Row = (
            Option<Uuid>,
            Option<Uuid>,
            Option<Uuid>,
            Option<Uuid>,
            Option<Uuid>,
            Vec<&'static str>,
            Vec<&'static str>,
        );
        let rows: Vec<Row> = vec![
            (
                Some(group),
                None,
                None,
                Some(default_role),
                None,
                vec![],
                vec!["voice.speak"],
            ),
            (
                None,
                Some(category),
                None,
                Some(mod_role),
                None,
                vec!["voice.speak"],
                vec![],
            ),
            (
                None,
                None,
                Some(net),
                None,
                Some(denied),
                vec![],
                vec!["channels.view"],
            ),
            (
                None,
                Some(category),
                None,
                None,
                Some(denied),
                vec!["voice.video"],
                vec![],
            ),
            (
                Some(group),
                None,
                None,
                Some(group_role),
                None,
                vec!["net.monitor"],
                vec![],
            ),
            (
                None,
                Some(loose_category),
                None,
                Some(default_role),
                None,
                vec![],
                vec!["channels.view"],
            ),
            (
                None,
                None,
                Some(stage),
                Some(mod_role),
                None,
                vec!["channels.view", "stream.live"],
                vec![],
            ),
            (
                None,
                None,
                Some(net),
                Some(group_role),
                None,
                vec![],
                vec!["voice.speak"],
            ),
        ];
        for (o_group, o_category, o_channel, o_role, o_user, allow, deny) in rows {
            sqlx::query(
                "INSERT INTO permission_overrides
                 (id, community_id, group_id, category_id, channel_id, role_id, user_id, allow, deny)
                 VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)",
            )
            .bind(id())
            .bind(community)
            .bind(o_group)
            .bind(o_category)
            .bind(o_channel)
            .bind(o_role)
            .bind(o_user)
            .bind(&allow)
            .bind(&deny)
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;

        let users = [owner, plain, moderator, grouped, denied, outsider];
        let channels = [open, in_category, net, stage, id()];
        let mut conn = pool.acquire().await?;
        for state in ["active", "suspended", "deleting"] {
            match state {
                "suspended" => {
                    sqlx::query("UPDATE communities SET status = 'suspended' WHERE id = $1")
                        .bind(community)
                        .execute(&mut *conn)
                        .await?;
                }
                "deleting" => {
                    sqlx::query(
                        "UPDATE communities SET status = 'active', deleting_at = now() WHERE id = $1",
                    )
                    .bind(community)
                    .execute(&mut *conn)
                    .await?;
                }
                _ => {}
            }
            let all = Snapshot::load(&mut conn, community, Users::All).await?;
            let only = Snapshot::load(&mut conn, community, Users::Only(&[denied])).await?;
            let mut differ = Vec::new();
            for &user in &users {
                for &permission in Permission::ALL {
                    let expected = check_in_shared(
                        &mut conn,
                        community,
                        user,
                        Scope::Community,
                        Need::Permission(permission),
                    )
                    .await
                    .is_ok();
                    if all.allows_here(user, permission) != expected {
                        differ.push(format!("{state} community {user} {}", permission.name()));
                    }
                    if only.allows_here(user, permission) != (expected && user == denied) {
                        differ.push(format!(
                            "{state} only community {user} {}",
                            permission.name()
                        ));
                    }
                    for &channel in &channels {
                        let expected = check_in_shared(
                            &mut conn,
                            community,
                            user,
                            Scope::Channel(channel),
                            Need::Permission(permission),
                        )
                        .await
                        .is_ok();
                        if all.allows(user, channel, permission) != expected {
                            differ.push(format!("{state} {channel} {user} {}", permission.name()));
                        }
                        if only.allows(user, channel, permission) != (expected && user == denied) {
                            differ.push(format!(
                                "{state} only {channel} {user} {}",
                                permission.name()
                            ));
                        }
                    }
                }
                for &channel in &channels {
                    let viewers = channel_viewers(&mut conn, community, channel, &users).await?;
                    if all.views(user, channel) != viewers.contains(&user) {
                        differ.push(format!("{state} views {channel} {user}"));
                    }
                }
            }
            assert!(differ.is_empty(), "snapshot differs: {differ:#?}");
        }
        Ok(())
    }
}
