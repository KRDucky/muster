//! Channel categories and channels. A channel belongs to a game group or is
//! community-wide, optionally inside a category of the same group. Members
//! only see channels where they hold `channels.view`; any other channel is
//! `404` for them. Message content arrives with Backend 06.

use axum::{extract::State, http::StatusCode};
use serde::{Deserialize, Serialize};
use sqlx::PgConnection;
use uuid::Uuid;

use super::{groups::MAX_POSITION, overrides::require_clearable, record};
use crate::{
    AppState,
    api::{ApiError, ApiResult, Json, Page, Path},
    auth::Authenticated,
    messages, metadata,
    permissions::{self, Need, Permission, Scope},
};

pub(super) const MAX_CATEGORIES: i64 = 200;
pub(super) const MAX_CHANNELS: i64 = 500;

/// Channel types a community can create. Direct messages are not community
/// channels.
pub(super) const CHANNEL_TYPES: &[&str] = &[
    "text",
    "announcement",
    "forum",
    "voice",
    "stream",
    "welcome",
    "rules",
    "calendar",
    "scheduling",
    "application",
    "form",
    "poll",
    "blog",
    "media",
    "list",
    "documents",
    "net",
];

fn scope_of(group: Option<Uuid>) -> Scope {
    group.map_or(Scope::Community, Scope::Group)
}

fn position_ok(position: i32) -> bool {
    (0..=MAX_POSITION).contains(&position)
}

// ---- Categories ----

#[derive(Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub(super) struct Category {
    id: Uuid,
    group_id: Option<Uuid>,
    name: String,
    position: i32,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct CategoryInput {
    /// Create only.
    group_id: Option<Uuid>,
    name: String,
    #[serde(default)]
    position: i32,
}

fn validate_category(input: &CategoryInput) -> ApiResult<String> {
    let name = input.name.trim().to_owned();
    let mut problems = Vec::new();
    if !metadata::single_line_ok(&name, 40) {
        problems.push((
            "name",
            "Must be 1 to 40 characters without control characters",
        ));
    }
    if !position_ok(input.position) {
        problems.push(("position", "Must be between 0 and 10000"));
    }
    if problems.is_empty() {
        Ok(name)
    } else {
        Err(ApiError::validation(problems))
    }
}

/// `GET /api/v1/communities/{id}/categories`: those the caller can view, by
/// group, then position.
pub(super) async fn list_categories(
    State(state): State<AppState>,
    user: Authenticated,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Page<Category>>> {
    let mut conn = state.db.acquire().await?;
    let me = permissions::check_shared(&mut conn, id, user.user_id, Need::View).await?;
    let categories: Vec<Category> = sqlx::query_as(
        "SELECT id, group_id, name, position FROM channel_categories
         WHERE community_id = $1 ORDER BY group_id NULLS FIRST, position, id",
    )
    .bind(id)
    .fetch_all(&mut *conn)
    .await?;
    let items = categories
        .into_iter()
        .filter(|category| {
            me.in_category(category.group_id, category.id)
                .contains(&Permission::ChannelsView)
        })
        .collect();
    Ok(Json(Page {
        items,
        next_cursor: None,
    }))
}

/// `POST /api/v1/communities/{id}/categories`: needs `channels.manage` in the
/// group (or community-wide for a community-wide category).
pub(super) async fn create_category(
    State(state): State<AppState>,
    user: Authenticated,
    Path(id): Path<Uuid>,
    Json(input): Json<CategoryInput>,
) -> ApiResult<(StatusCode, Json<Category>)> {
    let name = validate_category(&input)?;
    let mut tx = state.db.begin().await?;
    permissions::check_in(
        &mut tx,
        id,
        user.user_id,
        scope_of(input.group_id),
        Need::Permission(Permission::ChannelsManage),
    )
    .await?;
    let count: i64 =
        sqlx::query_scalar("SELECT count(*) FROM channel_categories WHERE community_id = $1")
            .bind(id)
            .fetch_one(&mut *tx)
            .await?;
    if count >= MAX_CATEGORIES {
        return Err(ApiError::conflict(format!(
            "A community can have at most {MAX_CATEGORIES} categories"
        )));
    }
    let category: Category = sqlx::query_as(
        "INSERT INTO channel_categories (id, community_id, group_id, name, position)
         VALUES ($1, $2, $3, $4, $5) RETURNING id, group_id, name, position",
    )
    .bind(Uuid::now_v7())
    .bind(id)
    .bind(input.group_id)
    .bind(&name)
    .bind(input.position)
    .fetch_one(&mut *tx)
    .await?;
    record(
        &mut tx,
        id,
        user.user_id,
        "category.create",
        Some(category.id),
    )
    .await?;
    tx.commit().await?;
    Ok((StatusCode::CREATED, Json(category)))
}

/// `channels.manage` in `category`, which there includes seeing it (`404`
/// otherwise): enough to add a new channel to it.
async fn require_manage(
    conn: &mut PgConnection,
    community: Uuid,
    user: Uuid,
    category: Uuid,
) -> ApiResult<permissions::Membership> {
    permissions::check_in(
        conn,
        community,
        user,
        Scope::Category(category),
        Need::Permission(Permission::ChannelsManage),
    )
    .await
}

/// Existing channels moving from category `from` to `to` lose the overrides
/// of one and gain those of the other, exposing their content: `403` unless
/// the caller manages channels in each and could clear each of its
/// overrides.
async fn require_move(
    conn: &mut PgConnection,
    community: Uuid,
    user: Uuid,
    from: Option<Uuid>,
    to: Option<Uuid>,
) -> ApiResult<()> {
    if from == to {
        return Ok(());
    }
    for category in [from, to].into_iter().flatten() {
        let me = require_manage(conn, community, user, category).await?;
        require_clearable(conn, &me, Scope::Category(category)).await?;
    }
    Ok(())
}

/// `PUT /api/v1/communities/{id}/categories/{category_id}`: renames or moves
/// within its group. Its group is fixed.
pub(super) async fn update_category(
    State(state): State<AppState>,
    user: Authenticated,
    Path((id, category_id)): Path<(Uuid, Uuid)>,
    Json(input): Json<CategoryInput>,
) -> ApiResult<Json<Category>> {
    let name = validate_category(&input)?;
    let mut tx = state.db.begin().await?;
    permissions::check_in(
        &mut tx,
        id,
        user.user_id,
        Scope::Category(category_id),
        Need::Permission(Permission::ChannelsManage),
    )
    .await?;
    let category: Category = sqlx::query_as(
        "UPDATE channel_categories SET name = $3, position = $4
         WHERE community_id = $1 AND id = $2 RETURNING id, group_id, name, position",
    )
    .bind(id)
    .bind(category_id)
    .bind(&name)
    .bind(input.position)
    .fetch_one(&mut *tx)
    .await?;
    record(
        &mut tx,
        id,
        user.user_id,
        "category.update",
        Some(category_id),
    )
    .await?;
    tx.commit().await?;
    Ok(Json(category))
}

/// `DELETE /api/v1/communities/{id}/categories/{category_id}`: its channels
/// stay, without a category.
pub(super) async fn remove_category(
    State(state): State<AppState>,
    user: Authenticated,
    Path((id, category_id)): Path<(Uuid, Uuid)>,
) -> ApiResult<StatusCode> {
    let mut tx = state.db.begin().await?;
    // Its channels leave it, and its overrides go.
    require_move(&mut tx, id, user.user_id, Some(category_id), None).await?;
    sqlx::query("DELETE FROM channel_categories WHERE community_id = $1 AND id = $2")
        .bind(id)
        .bind(category_id)
        .execute(&mut *tx)
        .await?;
    record(
        &mut tx,
        id,
        user.user_id,
        "category.delete",
        Some(category_id),
    )
    .await?;
    tx.commit().await?;
    crate::voice::nudge(&state);
    Ok(StatusCode::NO_CONTENT)
}

// ---- Channels ----

macro_rules! channel_columns {
    () => {
        "id, group_id, category_id, type, name, topic, position, archived, voice_quality"
    };
}

#[derive(Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub(super) struct Channel {
    id: Uuid,
    group_id: Option<Uuid>,
    category_id: Option<Uuid>,
    #[serde(rename = "type")]
    #[sqlx(rename = "type")]
    kind: String,
    name: String,
    topic: String,
    position: i32,
    archived: bool,
    /// Voice and stream channels: the voice quality limit (`voice::quality`
    /// presets); `null` uses the community's.
    voice_quality: Option<String>,
    /// The caller's unread messages, up to 1000.
    #[sqlx(default)]
    unread_count: i64,
    /// Of those, the ones that mention the caller.
    #[sqlx(default)]
    mention_count: i64,
}

/// Fills in the caller's unread counts. Forum channels count none: their
/// topics have read markers of their own (`messages::forum`).
async fn with_unread(
    conn: &mut PgConnection,
    user: Uuid,
    community: Uuid,
    channels: &mut [Channel],
) -> Result<(), sqlx::Error> {
    let ids: Vec<Uuid> = channels
        .iter()
        .filter(|channel| channel.kind != "forum")
        .map(|channel| channel.id)
        .collect();
    let counts = messages::unread_counts(conn, user, community, &ids).await?;
    for channel in channels {
        let unread = counts.get(&channel.id).copied().unwrap_or_default();
        channel.unread_count = unread.messages;
        channel.mention_count = unread.mentions;
    }
    Ok(())
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct NewChannel {
    #[serde(rename = "type")]
    kind: String,
    group_id: Option<Uuid>,
    #[serde(flatten)]
    details: ChannelDetails,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct ChannelDetails {
    name: String,
    #[serde(default)]
    topic: String,
    category_id: Option<Uuid>,
    #[serde(default)]
    position: i32,
    #[serde(default)]
    archived: bool,
    /// Voice and stream channels only. Absent keeps the current setting;
    /// `null` uses the community's.
    #[serde(default, deserialize_with = "crate::api::double_option")]
    voice_quality: Option<Option<String>>,
}

/// Trims and validates the editable fields; the category must be in `group`.
async fn validate_details(
    conn: &mut PgConnection,
    community: Uuid,
    group: Option<Uuid>,
    kind: &str,
    details: &mut ChannelDetails,
) -> ApiResult<()> {
    details.name = details.name.trim().to_owned();
    details.topic = details.topic.trim().to_owned();
    let mut problems = Vec::new();
    if !metadata::single_line_ok(&details.name, 80) {
        problems.push((
            "name",
            "Must be 1 to 80 characters without control characters",
        ));
    }
    if !metadata::multi_line_ok(&details.topic, 1024) {
        problems.push(("topic", "Must be at most 1024 characters"));
    }
    if !position_ok(details.position) {
        problems.push(("position", "Must be between 0 and 10000"));
    }
    if let Some(Some(preset)) = &details.voice_quality {
        if !matches!(kind, "voice" | "stream") {
            problems.push((
                "voiceQuality",
                "Only voice and stream channels have a voice quality limit",
            ));
        } else if crate::voice::quality::Preset::parse(preset).is_none() {
            problems.push(("voiceQuality", crate::voice::quality::PRESET_PROBLEM));
        }
    }
    if let Some(category) = details.category_id {
        let found: Option<Option<Uuid>> = sqlx::query_scalar(
            "SELECT group_id FROM channel_categories WHERE community_id = $1 AND id = $2",
        )
        .bind(community)
        .bind(category)
        .fetch_optional(conn)
        .await?;
        if found != Some(group) {
            problems.push(("categoryId", "Must be a category of the channel's group"));
        }
    }
    if problems.is_empty() {
        Ok(())
    } else {
        Err(ApiError::validation(problems))
    }
}

/// `GET /api/v1/communities/{id}/channels`: channels the caller can view, by
/// position; one page.
pub(super) async fn list(
    State(state): State<AppState>,
    user: Authenticated,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Page<Channel>>> {
    let mut conn = state.db.acquire().await?;
    let me = permissions::check_shared(&mut conn, id, user.user_id, Need::View).await?;
    let channels: Vec<Channel> = sqlx::query_as(concat!(
        "SELECT ",
        channel_columns!(),
        " FROM channels WHERE community_id = $1 ORDER BY position, id"
    ))
    .bind(id)
    .fetch_all(&mut *conn)
    .await?;
    let mut items: Vec<Channel> = channels
        .into_iter()
        .filter(|channel| {
            me.is_owner
                || me
                    .in_channel(channel.group_id, channel.category_id, channel.id)
                    .contains(&Permission::ChannelsView)
        })
        .collect();
    with_unread(&mut conn, user.user_id, id, &mut items).await?;
    Ok(Json(Page {
        items,
        next_cursor: None,
    }))
}

/// `POST /api/v1/communities/{id}/channels`: needs `channels.manage` in the
/// group (or community-wide for a community-wide channel).
pub(super) async fn create(
    State(state): State<AppState>,
    user: Authenticated,
    Path(id): Path<Uuid>,
    Json(mut input): Json<NewChannel>,
) -> ApiResult<(StatusCode, Json<Channel>)> {
    if !CHANNEL_TYPES.contains(&input.kind.as_str()) {
        return Err(ApiError::validation([("type", "Unknown channel type")]));
    }
    let mut tx = state.db.begin().await?;
    permissions::check_in(
        &mut tx,
        id,
        user.user_id,
        scope_of(input.group_id),
        Need::Permission(Permission::ChannelsManage),
    )
    .await?;
    validate_details(&mut tx, id, input.group_id, &input.kind, &mut input.details).await?;
    if let Some(category) = input.details.category_id {
        require_manage(&mut tx, id, user.user_id, category).await?;
    }
    ensure_channel_room(&mut tx, id).await?;
    let details = &input.details;
    let channel: Channel = sqlx::query_as(concat!(
        "INSERT INTO channels (id, community_id, group_id, category_id, type, name, topic,
                               position, archived, voice_quality)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10) RETURNING ",
        channel_columns!()
    ))
    .bind(Uuid::now_v7())
    .bind(id)
    .bind(input.group_id)
    .bind(details.category_id)
    .bind(&input.kind)
    .bind(&details.name)
    .bind(&details.topic)
    .bind(details.position)
    .bind(details.archived)
    .bind(details.voice_quality.clone().flatten())
    .fetch_one(&mut *tx)
    .await?;
    record(
        &mut tx,
        id,
        user.user_id,
        "channel.create",
        Some(channel.id),
    )
    .await?;
    tx.commit().await?;
    Ok((StatusCode::CREATED, Json(channel)))
}

/// `POST /api/v1/communities/{id}/channels/{channel_id}/clone` `{ name? }`:
/// a new, unarchived channel with the source's type, group, category, topic
/// and position, and copies of its permission overrides; none of its
/// content. Needs `channels.manage` where the source is.
pub(super) async fn clone(
    State(state): State<AppState>,
    user: Authenticated,
    Path((id, channel_id)): Path<(Uuid, Uuid)>,
    Json(input): Json<super::roles::CloneInput>,
) -> ApiResult<(StatusCode, Json<Channel>)> {
    let mut tx = state.db.begin().await?;
    let me = permissions::check_in(
        &mut tx,
        id,
        user.user_id,
        Scope::Channel(channel_id),
        Need::Permission(Permission::ChannelsManage),
    )
    .await?;
    // Each copied override is one the copier could set on the channel.
    require_clearable(&mut tx, &me, Scope::Channel(channel_id)).await?;
    let source: Channel = sqlx::query_as(concat!(
        "SELECT ",
        channel_columns!(),
        " FROM channels WHERE community_id = $1 AND id = $2"
    ))
    .bind(id)
    .bind(channel_id)
    .fetch_one(&mut *tx)
    .await?;
    let mut details = ChannelDetails {
        name: super::roles::copy_name(input.name.as_deref(), &source.name, 80),
        topic: source.topic.clone(),
        category_id: source.category_id,
        position: source.position,
        archived: false,
        voice_quality: Some(source.voice_quality.clone()),
    };
    validate_details(&mut tx, id, source.group_id, &source.kind, &mut details).await?;
    if let Some(category) = details.category_id {
        require_manage(&mut tx, id, user.user_id, category).await?;
    }
    ensure_channel_room(&mut tx, id).await?;
    let channel: Channel = sqlx::query_as(concat!(
        "INSERT INTO channels (id, community_id, group_id, category_id, type, name, topic,
                               position, archived, voice_quality)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, false, $9) RETURNING ",
        channel_columns!()
    ))
    .bind(Uuid::now_v7())
    .bind(id)
    .bind(source.group_id)
    .bind(details.category_id)
    .bind(&source.kind)
    .bind(&details.name)
    .bind(&details.topic)
    .bind(details.position)
    .bind(&source.voice_quality)
    .fetch_one(&mut *tx)
    .await?;
    sqlx::query(
        "INSERT INTO permission_overrides
             (id, community_id, group_id, channel_id, role_id, user_id, allow, deny)
         SELECT gen_random_uuid(), community_id, NULL, $2, role_id, user_id, allow, deny
         FROM permission_overrides WHERE channel_id = $1",
    )
    .bind(channel_id)
    .bind(channel.id)
    .execute(&mut *tx)
    .await?;
    record(&mut tx, id, user.user_id, "channel.clone", Some(channel.id)).await?;
    tx.commit().await?;
    Ok((StatusCode::CREATED, Json(channel)))
}

/// `GET /api/v1/communities/{id}/channels/{channel_id}`.
pub(super) async fn show(
    State(state): State<AppState>,
    user: Authenticated,
    Path((id, channel_id)): Path<(Uuid, Uuid)>,
) -> ApiResult<Json<Channel>> {
    let mut conn = state.db.acquire().await?;
    permissions::check_in_shared(
        &mut conn,
        id,
        user.user_id,
        Scope::Channel(channel_id),
        Need::View,
    )
    .await?;
    let mut channel: Channel = sqlx::query_as(concat!(
        "SELECT ",
        channel_columns!(),
        " FROM channels WHERE community_id = $1 AND id = $2"
    ))
    .bind(id)
    .bind(channel_id)
    .fetch_one(&mut *conn)
    .await?;
    with_unread(
        &mut conn,
        user.user_id,
        id,
        std::slice::from_mut(&mut channel),
    )
    .await?;
    Ok(Json(channel))
}

/// `PUT /api/v1/communities/{id}/channels/{channel_id}`: name, topic,
/// category, position and archived; needs `channels.manage` in the channel.
/// Type and group are fixed.
pub(super) async fn update(
    State(state): State<AppState>,
    user: Authenticated,
    Path((id, channel_id)): Path<(Uuid, Uuid)>,
    Json(mut details): Json<ChannelDetails>,
) -> ApiResult<Json<Channel>> {
    let mut tx = state.db.begin().await?;
    permissions::check_in(
        &mut tx,
        id,
        user.user_id,
        Scope::Channel(channel_id),
        Need::Permission(Permission::ChannelsManage),
    )
    .await?;
    let (group, category, kind): (Option<Uuid>, Option<Uuid>, String) = sqlx::query_as(
        "SELECT group_id, category_id, type FROM channels WHERE community_id = $1 AND id = $2",
    )
    .bind(id)
    .bind(channel_id)
    .fetch_one(&mut *tx)
    .await?;
    validate_details(&mut tx, id, group, &kind, &mut details).await?;
    require_move(&mut tx, id, user.user_id, category, details.category_id).await?;
    let mut channel: Channel = sqlx::query_as(concat!(
        "UPDATE channels SET category_id = $3, name = $4, topic = $5, position = $6, archived = $7,
             voice_quality = CASE WHEN $8 THEN $9 ELSE voice_quality END
         WHERE community_id = $1 AND id = $2 RETURNING ",
        channel_columns!()
    ))
    .bind(id)
    .bind(channel_id)
    .bind(details.category_id)
    .bind(&details.name)
    .bind(&details.topic)
    .bind(details.position)
    .bind(details.archived)
    .bind(details.voice_quality.is_some())
    .bind(details.voice_quality.clone().flatten())
    .fetch_one(&mut *tx)
    .await?;
    record(
        &mut tx,
        id,
        user.user_id,
        "channel.update",
        Some(channel_id),
    )
    .await?;
    with_unread(
        &mut tx,
        user.user_id,
        id,
        std::slice::from_mut(&mut channel),
    )
    .await?;
    tx.commit().await?;
    crate::voice::nudge(&state);
    Ok(Json(channel))
}

/// `DELETE /api/v1/communities/{id}/channels/{channel_id}`: needs
/// `channels.manage` in the channel.
pub(super) async fn remove(
    State(state): State<AppState>,
    user: Authenticated,
    Path((id, channel_id)): Path<(Uuid, Uuid)>,
) -> ApiResult<StatusCode> {
    let mut tx = state.db.begin().await?;
    permissions::check_in(
        &mut tx,
        id,
        user.user_id,
        Scope::Channel(channel_id),
        Need::Permission(Permission::ChannelsManage),
    )
    .await?;
    sqlx::query("DELETE FROM channels WHERE community_id = $1 AND id = $2")
        .bind(id)
        .bind(channel_id)
        .execute(&mut *tx)
        .await?;
    record(
        &mut tx,
        id,
        user.user_id,
        "channel.delete",
        Some(channel_id),
    )
    .await?;
    tx.commit().await?;
    crate::voice::nudge(&state);
    Ok(StatusCode::NO_CONTENT)
}

/// Refuses another channel once a community holds `MAX_CHANNELS`.
async fn ensure_channel_room(tx: &mut sqlx::PgConnection, community: Uuid) -> Result<(), ApiError> {
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM channels WHERE community_id = $1")
        .bind(community)
        .fetch_one(&mut *tx)
        .await?;
    if count >= MAX_CHANNELS {
        return Err(ApiError::conflict(format!(
            "A community can have at most {MAX_CHANNELS} channels"
        )));
    }
    Ok(())
}
