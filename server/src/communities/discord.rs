//! Importing a Discord server template into a community (Weft decision
//! "Backend 09: Discord import, deletion grace period, nicknames"): the
//! server fetches a `discord.new` template from Discord, or an administrator
//! pastes the template JSON instead. Operators can turn the fetch off with
//! `MUSTER_DISCORD_TEMPLATES=off`.
//!
//! Roles, categories, channels and the channels' role overrides are
//! converted; members, messages and anything Muster has no equivalent for are
//! not. Discord permissions map onto Muster's where one exists.

use axum::extract::State;
use reqwest::Url;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::PgConnection;
use std::collections::{BTreeSet, HashMap};
use uuid::Uuid;

use super::{
    channels::{MAX_CATEGORIES, MAX_CHANNELS},
    groups::MAX_POSITION,
    record, roles,
};
use crate::{
    AppState,
    api::{ApiError, ApiResult, Json, Path},
    auth::Authenticated,
    outbound,
    permissions::{self, Need, Permission},
};

/// Where templates are fetched from unless the operator configures otherwise.
pub const DISCORD_TEMPLATES: &str = "https://discord.com/api/v10/guilds/templates/";
/// Largest template accepted, fetched or pasted.
pub(crate) const MAX_TEMPLATE_BYTES: usize = 1 << 20;

/// The template endpoint and the client that fetches from it; `endpoint` is
/// `None` when the operator turned fetching off. Fetches go through the
/// shared `outbound` client, so an endpoint on a private address is refused
/// unless `allow_local`.
#[derive(Clone)]
pub struct Templates {
    client: reqwest::Client,
    pub(crate) endpoint: Option<Url>,
    allow_local: bool,
}

impl Templates {
    pub(crate) fn new(endpoint: Option<Url>, allow_local: bool) -> anyhow::Result<Self> {
        Ok(Self {
            client: outbound::client(concat!("muster/", env!("CARGO_PKG_VERSION")), allow_local)?,
            endpoint,
            allow_local,
        })
    }
}

/// Reads `MUSTER_DISCORD_TEMPLATES`: unset uses Discord, `off` disables
/// fetching, anything else is the endpoint (ending in `/`).
pub fn endpoint_from_env(value: Option<&str>) -> anyhow::Result<Option<Url>> {
    match value.map(str::trim) {
        None | Some("") => Ok(Some(Url::parse(DISCORD_TEMPLATES)?)),
        Some("off") => Ok(None),
        Some(url) => {
            let url = Url::parse(url)?;
            anyhow::ensure!(
                matches!(url.scheme(), "https" | "http") && url.path().ends_with('/'),
                "MUSTER_DISCORD_TEMPLATES must be an http(s) URL ending in /, or off"
            );
            Ok(Some(url))
        }
    }
}

/// The template code in a template link: `https://discord.new/<code>` or
/// `https://discord.com/template/<code>`.
fn template_code(link: &str) -> Option<String> {
    let url = Url::parse(link.trim()).ok()?;
    if url.scheme() != "https" {
        return None;
    }
    let segments: Vec<&str> = url.path_segments()?.filter(|s| !s.is_empty()).collect();
    let code = match (url.host_str()?, segments.as_slice()) {
        ("discord.new" | "www.discord.new", [code]) => *code,
        ("discord.com" | "www.discord.com", ["template", code]) => *code,
        _ => return None,
    };
    let valid = (2..=64).contains(&code.len()) && code.chars().all(|c| c.is_ascii_alphanumeric());
    valid.then(|| code.to_owned())
}

#[derive(Deserialize)]
struct Template {
    serialized_source_guild: Guild,
}

#[derive(Deserialize)]
struct Guild {
    #[serde(default)]
    roles: Vec<DiscordRole>,
    #[serde(default)]
    channels: Vec<DiscordChannel>,
}

#[derive(Deserialize)]
struct DiscordRole {
    id: Value,
    name: String,
    #[serde(default)]
    color: u32,
    #[serde(default)]
    permissions: Value,
}

#[derive(Deserialize)]
struct DiscordChannel {
    id: Value,
    #[serde(rename = "type")]
    kind: u8,
    name: String,
    #[serde(default)]
    topic: Option<String>,
    #[serde(default)]
    position: i64,
    #[serde(default)]
    parent_id: Value,
    #[serde(default)]
    permission_overwrites: Vec<Overwrite>,
}

#[derive(Deserialize)]
struct Overwrite {
    id: Value,
    #[serde(rename = "type")]
    kind: u8,
    #[serde(default)]
    allow: Value,
    #[serde(default)]
    deny: Value,
}

/// A Discord id, which templates write as numbers or strings.
fn key(id: &Value) -> Option<String> {
    match id {
        Value::Number(n) => Some(n.to_string()),
        Value::String(s) => Some(s.clone()),
        _ => None,
    }
}

/// A Discord permission bit set, written as a decimal string or a number.
fn bits(value: &Value) -> u64 {
    match value {
        Value::String(s) => s.parse().unwrap_or(0),
        Value::Number(n) => n.as_u64().unwrap_or(0),
        _ => 0,
    }
}

const ADMINISTRATOR: u64 = 1 << 3;

/// Discord permission bits with a Muster equivalent.
const PERMISSION_MAP: &[(u64, Permission)] = &[
    (1 << 0, Permission::MembersInvite),
    (1 << 1, Permission::MembersKick),
    (1 << 2, Permission::MembersBan),
    (1 << 4, Permission::ChannelsManage),
    (1 << 5, Permission::CommunityManage),
    (1 << 6, Permission::MessagesReact),
    (1 << 7, Permission::AuditView),
    (1 << 10, Permission::ChannelsView),
    (1 << 11, Permission::MessagesSend),
    (1 << 13, Permission::MessagesManage),
    (1 << 28, Permission::RolesManage),
    (1 << 30, Permission::EmotesManage),
    (1 << 33, Permission::EventsManage),
];

/// Muster permissions for Discord `bits`, in catalog order.
fn convert(bits: u64) -> Vec<Permission> {
    if bits & ADMINISTRATOR != 0 {
        return Permission::ALL.to_vec();
    }
    let set: BTreeSet<usize> = PERMISSION_MAP
        .iter()
        .filter(|(bit, _)| bits & bit != 0)
        .map(|(_, permission)| index(*permission))
        .collect();
    set.into_iter().map(|i| Permission::ALL[i]).collect()
}

fn index(permission: Permission) -> usize {
    Permission::ALL
        .iter()
        .position(|p| *p == permission)
        .unwrap_or_default()
}

/// Muster's channel type for a Discord one; `None` for categories and types
/// Muster has no equivalent for.
fn channel_type(kind: u8) -> Option<&'static str> {
    match kind {
        0 => Some("text"),
        2 | 13 => Some("voice"),
        5 => Some("announcement"),
        15 => Some("forum"),
        16 => Some("media"),
        _ => None,
    }
}

/// The channel-scoped Muster permissions in an overwrite's `bits`: the only
/// ones an override can hold. Administrator means nothing in an overwrite.
fn scoped(bits: u64) -> Vec<Permission> {
    convert(bits & !ADMINISTRATOR)
        .into_iter()
        .filter(|p| p.channel_scoped())
        .collect()
}

const CATEGORY: u8 = 4;

/// `text` on one line without control characters, cut to `max` characters;
/// `fallback` if nothing is left.
fn one_line(text: &str, max: usize, fallback: &str) -> String {
    let cleaned: String = text.chars().filter(|c| !c.is_control()).take(max).collect();
    let trimmed = cleaned.trim();
    if trimmed.is_empty() {
        fallback.to_owned()
    } else {
        trimmed.to_owned()
    }
}

/// A topic: line breaks and tabs kept, other control characters dropped.
fn topic(text: &str) -> String {
    text.chars()
        .filter(|c| !c.is_control() || matches!(c, '\n' | '\t'))
        .take(1024)
        .collect::<String>()
        .trim()
        .to_owned()
}

fn position(position: i64) -> i32 {
    i32::try_from(position.clamp(0, i64::from(MAX_POSITION))).unwrap_or_default()
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct ImportInput {
    url: Option<String>,
    template: Option<Value>,
}

#[derive(Serialize)]
pub(super) struct Imported {
    categories: usize,
    channels: usize,
    roles: usize,
}

/// Fetches template `code`; `400` keyed `url` if Discord has none by that code.
async fn fetch(templates: &Templates, endpoint: &Url, code: &str) -> ApiResult<Value> {
    let url = endpoint
        .join(code)
        .map_err(|_| ApiError::validation([("url", "Not a Discord template link")]))?;
    // The operator chose the endpoint, so a refusal is theirs to fix.
    let refused =
        || ApiError::unavailable("This server cannot fetch templates; paste the template");
    outbound::check(&url, templates.allow_local).map_err(|_| refused())?;
    let unreachable =
        |_| ApiError::unavailable("Discord did not answer; try again or paste the template");
    let mut response = templates.client.get(url).send().await.map_err(|error| {
        if outbound::refused(&error) {
            refused()
        } else {
            unreachable(error)
        }
    })?;
    match response.status() {
        reqwest::StatusCode::OK => {}
        reqwest::StatusCode::NOT_FOUND => {
            return Err(ApiError::validation([("url", "No such Discord template")]));
        }
        _ => {
            return Err(ApiError::unavailable(
                "Discord did not answer; try again or paste the template",
            ));
        }
    }
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(unreachable)? {
        body.extend_from_slice(&chunk);
        if body.len() > MAX_TEMPLATE_BYTES {
            return Err(ApiError::validation([("url", "The template is too large")]));
        }
    }
    serde_json::from_slice(&body).map_err(|_| {
        ApiError::validation([("url", "Discord sent something that is not a template")])
    })
}

/// Where an imported overwrite lands: a category or a channel.
struct Place {
    category: Option<Uuid>,
    channel: Option<Uuid>,
}

/// Stores a Discord category's or channel's role overwrites as Muster
/// overrides there, one per role: several overwrites for one role merge, a
/// deny winning over an allow. Member overwrites name Discord users, who are
/// not here.
async fn overrides(
    tx: &mut PgConnection,
    community: Uuid,
    place: Place,
    overwrites: &[Overwrite],
    role_ids: &HashMap<String, Uuid>,
) -> ApiResult<()> {
    let mut merged: HashMap<Uuid, (u64, u64)> = HashMap::new();
    for overwrite in overwrites {
        let Some(role) = (overwrite.kind == 0)
            .then(|| key(&overwrite.id))
            .flatten()
            .and_then(|k| role_ids.get(&k).copied())
        else {
            continue;
        };
        let (allow, deny) = merged.entry(role).or_default();
        *allow |= bits(&overwrite.allow);
        *deny |= bits(&overwrite.deny);
    }
    for (role, (allow, deny)) in merged {
        let deny = scoped(deny);
        let allow: Vec<Permission> = scoped(allow)
            .into_iter()
            .filter(|p| !deny.contains(p))
            .collect();
        if allow.is_empty() && deny.is_empty() {
            continue;
        }
        sqlx::query(
            "INSERT INTO permission_overrides
                 (id, community_id, category_id, channel_id, role_id, allow, deny)
             VALUES ($1, $2, $3, $4, $5, $6, $7)",
        )
        .bind(Uuid::now_v7())
        .bind(community)
        .bind(place.category)
        .bind(place.channel)
        .bind(role)
        .bind(permissions::names(&allow))
        .bind(permissions::names(&deny))
        .execute(&mut *tx)
        .await?;
    }
    Ok(())
}

/// `POST /api/v1/communities/{id}/import/discord` `{ url }` or
/// `{ template }`: adds the template's roles, categories, channels and role
/// overrides to the community. Needs `roles.manage` and `channels.manage`,
/// and every permission the imported roles and overrides carry.
pub(super) async fn import(
    State(state): State<AppState>,
    user: Authenticated,
    Path(id): Path<Uuid>,
    Json(input): Json<ImportInput>,
) -> ApiResult<Json<Imported>> {
    let guild = read_template(&state, id, user.user_id, input).await?;
    let plan = Plan::of(&guild);

    let mut tx = state.db.begin().await?;
    let me = permissions::check(
        &mut tx,
        id,
        user.user_id,
        Need::Permission(Permission::RolesManage),
    )
    .await?;
    if !me.has(Permission::ChannelsManage) || !me.outranks(0) || !me.may_grant(&plan.needed()) {
        return Err(ApiError::forbidden());
    }
    ensure_room(&mut tx, id, &plan).await?;
    let role_ids = add_roles(&mut tx, id, &plan.roles).await?;
    let category_ids = add_categories(&mut tx, id, &plan.categories, &role_ids).await?;
    add_channels(&mut tx, id, &plan.channels, &category_ids, &role_ids).await?;
    record(&mut tx, id, user.user_id, "community.import", None).await?;
    tx.commit().await?;
    Ok(Json(Imported {
        categories: plan.categories.len(),
        channels: plan.channels.len(),
        roles: plan.roles.len(),
    }))
}

/// The guild from a pasted template, or fetched from a template link (only
/// for members who could import: fetching costs this server a request).
async fn read_template(
    state: &AppState,
    community: Uuid,
    user: Uuid,
    input: ImportInput,
) -> ApiResult<Guild> {
    let raw = match (input.url, input.template) {
        (Some(url), None) => {
            let code = template_code(&url)
                .ok_or_else(|| ApiError::validation([("url", "Not a Discord template link")]))?;
            let Some(endpoint) = state.discord.endpoint.clone() else {
                return Err(ApiError::conflict(
                    "This server does not fetch Discord templates; paste the template instead",
                ));
            };
            let mut conn = state.db.acquire().await?;
            permissions::check(
                &mut conn,
                community,
                user,
                Need::Permission(Permission::RolesManage),
            )
            .await?;
            drop(conn);
            fetch(&state.discord, &endpoint, &code).await?
        }
        (None, Some(template)) => template,
        _ => {
            return Err(ApiError::validation([(
                "url",
                "Give either a template link or the template",
            )]));
        }
    };
    let template: Template = serde_json::from_value(raw)
        .map_err(|_| ApiError::validation([("template", "Not a Discord template")]))?;
    Ok(template.serialized_source_guild)
}

/// What a template adds: its roles (highest first, without @everyone), its
/// categories and the channels Muster has a type for.
struct Plan<'a> {
    roles: Vec<(&'a DiscordRole, Vec<Permission>)>,
    categories: Vec<&'a DiscordChannel>,
    channels: Vec<&'a DiscordChannel>,
}

/// Discord's @everyone role id: it becomes the default role, which keeps its own permissions.
const EVERYONE: &str = "0";

impl<'a> Plan<'a> {
    fn of(guild: &'a Guild) -> Self {
        let mut roles: Vec<(&DiscordRole, Vec<Permission>)> = guild
            .roles
            .iter()
            .filter(|role| key(&role.id).is_some_and(|k| k != EVERYONE))
            .map(|role| (role, convert(bits(&role.permissions))))
            .collect();
        // Templates list roles lowest first; each new role lands below the last.
        roles.reverse();
        Plan {
            roles,
            categories: guild
                .channels
                .iter()
                .filter(|c| c.kind == CATEGORY)
                .collect(),
            channels: guild
                .channels
                .iter()
                .filter(|c| channel_type(c.kind).is_some())
                .collect(),
        }
    }

    /// Every permission the roles grant and the overwrites allow or deny.
    fn needed(&self) -> Vec<Permission> {
        let mut needed: Vec<Permission> = self
            .roles
            .iter()
            .flat_map(|(_, granted)| granted.iter().copied())
            .collect();
        for channel in self.channels.iter().chain(&self.categories) {
            for overwrite in &channel.permission_overwrites {
                needed.extend(scoped(bits(&overwrite.allow)));
                needed.extend(scoped(bits(&overwrite.deny)));
            }
        }
        needed
    }
}

/// `409` when the template would pass the category or channel limit. Adding
/// roles checks the role limit itself.
async fn ensure_room(tx: &mut PgConnection, community: Uuid, plan: &Plan<'_>) -> ApiResult<()> {
    let (categories_now, channels_now): (i64, i64) = sqlx::query_as(
        "SELECT (SELECT count(*) FROM channel_categories WHERE community_id = $1),
                (SELECT count(*) FROM channels WHERE community_id = $1)",
    )
    .bind(community)
    .fetch_one(&mut *tx)
    .await?;
    let too_many = |now: i64, adding: usize, max: i64| now + adding as i64 > max;
    if too_many(categories_now, plan.categories.len(), MAX_CATEGORIES)
        || too_many(channels_now, plan.channels.len(), MAX_CHANNELS)
    {
        return Err(ApiError::conflict(format!(
            "The template would take the community past {MAX_CATEGORIES} categories or {MAX_CHANNELS} channels"
        )));
    }
    Ok(())
}

/// Creates the roles; returns Discord role ids to Muster ones, @everyone
/// mapped to the default role.
async fn add_roles(
    tx: &mut PgConnection,
    community: Uuid,
    roles: &[(&DiscordRole, Vec<Permission>)],
) -> ApiResult<HashMap<String, Uuid>> {
    let default_role: Uuid =
        sqlx::query_scalar("SELECT id FROM community_roles WHERE community_id = $1 AND is_default")
            .bind(community)
            .fetch_one(&mut *tx)
            .await?;
    let mut role_ids: HashMap<String, Uuid> = HashMap::from([(EVERYONE.to_owned(), default_role)]);
    for (role, granted) in roles {
        let color = (role.color != 0).then(|| format!("#{:06x}", role.color & 0x00ff_ffff));
        let created = roles::insert_checked(
            &mut *tx,
            community,
            one_line(&role.name, 40, "Role"),
            color,
            granted.clone(),
        )
        .await?;
        if let Some(k) = key(&role.id) {
            role_ids.insert(k, created);
        }
    }
    Ok(role_ids)
}

/// Creates the categories with their overrides; returns Discord ids to Muster ones.
async fn add_categories(
    tx: &mut PgConnection,
    community: Uuid,
    categories: &[&DiscordChannel],
    role_ids: &HashMap<String, Uuid>,
) -> ApiResult<HashMap<String, Uuid>> {
    let mut category_ids: HashMap<String, Uuid> = HashMap::new();
    for category in categories {
        let created = Uuid::now_v7();
        sqlx::query(
            "INSERT INTO channel_categories (id, community_id, name, position)
             VALUES ($1, $2, $3, $4)",
        )
        .bind(created)
        .bind(community)
        .bind(one_line(&category.name, 40, "Category"))
        .bind(position(category.position))
        .execute(&mut *tx)
        .await?;
        if let Some(k) = key(&category.id) {
            category_ids.insert(k, created);
        }
        let place = Place {
            category: Some(created),
            channel: None,
        };
        overrides(
            tx,
            community,
            place,
            &category.permission_overwrites,
            role_ids,
        )
        .await?;
    }
    Ok(category_ids)
}

/// Creates the channels, in their categories, with their overrides.
async fn add_channels(
    tx: &mut PgConnection,
    community: Uuid,
    channels: &[&DiscordChannel],
    category_ids: &HashMap<String, Uuid>,
    role_ids: &HashMap<String, Uuid>,
) -> ApiResult<()> {
    for channel in channels {
        let created = Uuid::now_v7();
        sqlx::query(
            "INSERT INTO channels (id, community_id, category_id, type, name, topic, position)
             VALUES ($1, $2, $3, $4, $5, $6, $7)",
        )
        .bind(created)
        .bind(community)
        .bind(key(&channel.parent_id).and_then(|k| category_ids.get(&k).copied()))
        .bind(channel_type(channel.kind))
        .bind(one_line(&channel.name, 80, "channel"))
        .bind(channel.topic.as_deref().map(topic).unwrap_or_default())
        .bind(position(channel.position))
        .execute(&mut *tx)
        .await?;
        let place = Place {
            category: None,
            channel: Some(created),
        };
        overrides(
            tx,
            community,
            place,
            &channel.permission_overwrites,
            role_ids,
        )
        .await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn template_links() {
        assert_eq!(
            template_code("https://discord.new/AbC123xyz").as_deref(),
            Some("AbC123xyz")
        );
        assert_eq!(
            template_code(" https://www.discord.new/AbC123 ").as_deref(),
            Some("AbC123")
        );
        assert_eq!(
            template_code("https://discord.com/template/AbC123").as_deref(),
            Some("AbC123")
        );
        for bad in [
            "http://discord.new/AbC123",
            "https://discord.new/",
            "https://discord.new/a",
            "https://discord.new/ab/cd",
            "https://discord.new/ab-cd",
            "https://evil.example/template/AbC123",
            "https://discord.com/invite/AbC123",
            "https://discord.new.evil.example/AbC123",
            "not a link",
        ] {
            assert_eq!(template_code(bad), None, "{bad}");
        }
        let long = format!("https://discord.new/{}", "a".repeat(65));
        assert_eq!(template_code(&long), None);
    }

    #[test]
    fn permissions_convert() {
        assert_eq!(convert(0), Vec::<Permission>::new());
        assert_eq!(convert(ADMINISTRATOR | 1), Permission::ALL.to_vec());
        assert_eq!(
            convert((1 << 11) | (1 << 10) | (1 << 2) | (1 << 40)),
            vec![
                Permission::MembersBan,
                Permission::ChannelsView,
                Permission::MessagesSend
            ]
        );
        assert_eq!(
            scoped(ADMINISTRATOR | (1 << 5) | (1 << 11) | (1 << 10)),
            vec![Permission::ChannelsView, Permission::MessagesSend]
        );
        let every: u64 = PERMISSION_MAP.iter().map(|(bit, _)| bit).sum();
        assert_eq!(convert(every).len(), PERMISSION_MAP.len());
        assert_eq!(bits(&Value::String("2048".into())), 2048);
        assert_eq!(bits(&serde_json::json!(1024)), 1024);
        assert_eq!(bits(&Value::String("nope".into())), 0);
        assert_eq!(bits(&Value::Null), 0);
    }

    #[test]
    fn channel_types_and_text() {
        assert_eq!(channel_type(0), Some("text"));
        assert_eq!(channel_type(2), Some("voice"));
        assert_eq!(channel_type(13), Some("voice"));
        assert_eq!(channel_type(5), Some("announcement"));
        assert_eq!(channel_type(15), Some("forum"));
        assert_eq!(channel_type(16), Some("media"));
        assert_eq!(channel_type(CATEGORY), None);
        assert_eq!(channel_type(14), None);
        assert_eq!(one_line("  a\u{7}b\nc  ", 80, "x"), "abc");
        assert_eq!(one_line("\u{7}\n ", 80, "fallback"), "fallback");
        assert_eq!(one_line(&"é".repeat(50), 40, "x").chars().count(), 40);
        assert_eq!(topic("line\nnext\u{7}\ttab"), "line\nnext\ttab");
        assert_eq!(topic(&"x".repeat(2000)).len(), 1024);
        assert_eq!(position(-5), 0);
        assert_eq!(position(i64::MAX), MAX_POSITION);
        assert_eq!(position(7), 7);
    }

    #[test]
    fn endpoint_setting() {
        assert_eq!(
            endpoint_from_env(None).unwrap().unwrap().as_str(),
            DISCORD_TEMPLATES
        );
        assert_eq!(
            endpoint_from_env(Some(" ")).unwrap().unwrap().as_str(),
            DISCORD_TEMPLATES
        );
        assert!(endpoint_from_env(Some("off")).unwrap().is_none());
        assert_eq!(
            endpoint_from_env(Some("http://127.0.0.1:9/t/"))
                .unwrap()
                .unwrap()
                .as_str(),
            "http://127.0.0.1:9/t/"
        );
        assert!(endpoint_from_env(Some("http://127.0.0.1:9/t")).is_err());
        assert!(endpoint_from_env(Some("ftp://x/")).is_err());
        assert!(endpoint_from_env(Some("nonsense")).is_err());
    }
}
