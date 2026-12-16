//! Communities: the community resource, ownership, the community audit log,
//! and routes for roles, members, invites and instance administration.
//! Every route authorizes through `permissions::check`.

mod admin;
pub(crate) mod bans;
mod channels;
pub mod discord;
mod groups;
pub(crate) use groups::MAX_POSITION;
mod icons;
pub(crate) mod invites;
pub(crate) mod levels;
pub(crate) mod members;
mod overrides;
mod recruitment;
pub(crate) use recruitment::{Published, published};
mod roles;
mod starter;

use axum::{
    Router,
    extract::State,
    http::StatusCode,
    routing::{delete, get, post, put},
};
use serde::{Deserialize, Serialize};
use sqlx::PgConnection;
use time::OffsetDateTime;
use uuid::Uuid;

use crate::{
    AppState,
    api::{ApiError, ApiResult, Json, Page, PageQuery, Path, Query, key_cursor, parse_key_cursor},
    auth::Authenticated,
    metadata,
    permissions::{self, DEFAULT_ROLE_PERMISSIONS, Membership, Need, Permission},
};

/// Communities one account may own, so one account cannot flood the
/// instance. Instance administrators can delete communities.
const MAX_OWNED: i64 = 10;

pub(crate) fn router() -> Router<AppState> {
    Router::new()
        .route("/api/v1/communities", get(list_mine).post(create))
        .route("/api/v1/communities/kinds", get(starter::list))
        .route("/api/v1/communities/join", post(invites::join))
        .route("/api/v1/icons/{id}", get(icons::image))
        .route(
            "/api/v1/communities/{id}/icon",
            put(icons::set_community).delete(icons::remove_community),
        )
        .route(
            "/api/v1/communities/{id}/groups/{group_id}/icon",
            put(icons::set_group).delete(icons::remove_group),
        )
        .route("/api/v1/invites/{code}", get(invites::preview))
        .route("/api/v1/communities/discover", get(recruitment::discover))
        .route(
            "/api/v1/communities/discover/{id}",
            get(recruitment::discover_one),
        )
        .route("/api/v1/communities/{id}/apply", post(recruitment::apply))
        .route(
            "/api/v1/communities/{id}/recruitment",
            put(recruitment::update),
        )
        .route(
            "/api/v1/communities/{id}/applications",
            get(recruitment::list),
        )
        .route(
            "/api/v1/communities/{id}/applications/{application_id}/approve",
            post(recruitment::approve),
        )
        .route(
            "/api/v1/communities/{id}/applications/{application_id}/deny",
            post(recruitment::deny),
        )
        .route("/api/v1/applications", get(recruitment::mine))
        .route("/api/v1/applications/{id}", delete(recruitment::withdraw))
        .route(
            "/api/v1/communities/{id}",
            get(show).put(update).delete(remove),
        )
        .route("/api/v1/communities/{id}/owner", post(transfer))
        .route("/api/v1/communities/{id}/restore", post(restore))
        .route(
            "/api/v1/communities/{id}/import/discord",
            post(discord::import).layer(axum::extract::DefaultBodyLimit::max(
                discord::MAX_TEMPLATE_BYTES + 4096,
            )),
        )
        .route("/api/v1/communities/{id}/leave", post(members::leave))
        .route("/api/v1/communities/{id}/audit", get(audit_log))
        .route(
            "/api/v1/communities/{id}/roles",
            get(roles::list).post(roles::create),
        )
        .route(
            "/api/v1/communities/{id}/roles/{role_id}",
            put(roles::update).delete(roles::remove),
        )
        .route(
            "/api/v1/communities/{id}/roles/{role_id}/clone",
            post(roles::clone),
        )
        .route(
            "/api/v1/communities/{id}/levels",
            get(levels::show).put(levels::update),
        )
        .route(
            "/api/v1/communities/{id}/levels/members",
            get(levels::leaderboard),
        )
        .route("/api/v1/communities/{id}/members", get(members::list))
        .route(
            "/api/v1/communities/{id}/members/{user_id}",
            delete(members::kick),
        )
        .route(
            "/api/v1/communities/{id}/members/{user_id}/nickname",
            put(members::set_nickname),
        )
        .route(
            "/api/v1/communities/{id}/members/{user_id}/roles/{role_id}",
            put(members::add_role).delete(members::remove_role),
        )
        .route(
            "/api/v1/communities/{id}/bans",
            get(bans::list).post(bans::create),
        )
        .route(
            "/api/v1/communities/{id}/bans/{user_id}",
            delete(bans::remove),
        )
        .route(
            "/api/v1/communities/{id}/invites",
            get(invites::list).post(invites::create),
        )
        .route(
            "/api/v1/communities/{id}/invites/{invite_id}",
            delete(invites::revoke),
        )
        .route(
            "/api/v1/communities/{id}/groups",
            get(groups::list).post(groups::create),
        )
        .route(
            "/api/v1/communities/{id}/groups/{group_id}",
            put(groups::update).delete(groups::remove),
        )
        .route(
            "/api/v1/communities/{id}/groups/{group_id}/overrides",
            get(overrides::list_group).put(overrides::set_group),
        )
        .route(
            "/api/v1/communities/{id}/categories/{category_id}/overrides",
            get(overrides::list_category).put(overrides::set_category),
        )
        .route(
            "/api/v1/communities/{id}/categories",
            get(channels::list_categories).post(channels::create_category),
        )
        .route(
            "/api/v1/communities/{id}/categories/{category_id}",
            put(channels::update_category).delete(channels::remove_category),
        )
        .route(
            "/api/v1/communities/{id}/channels",
            get(channels::list).post(channels::create),
        )
        .route(
            "/api/v1/communities/{id}/channels/{channel_id}",
            get(channels::show)
                .put(channels::update)
                .delete(channels::remove),
        )
        .route(
            "/api/v1/communities/{id}/channels/{channel_id}/clone",
            post(channels::clone),
        )
        .route(
            "/api/v1/communities/{id}/channels/{channel_id}/overrides",
            get(overrides::list_channel).put(overrides::set_channel),
        )
        .merge(admin::router())
}

/// Records `action` in the community's audit log, by `actor`: a person or a
/// bot.
pub(crate) async fn record(
    conn: &mut PgConnection,
    community: Uuid,
    actor: Uuid,
    action: &str,
    target: Option<Uuid>,
) -> Result<(), sqlx::Error> {
    record_kind(conn, community, actor, None, action, target).await
}

/// Records `action` taken by an automation on its creator's authority:
/// `actor` is the creator, the kind `automation`.
pub(crate) async fn record_automation(
    conn: &mut PgConnection,
    community: Uuid,
    creator: Uuid,
    action: &str,
    target: Option<Uuid>,
) -> Result<(), sqlx::Error> {
    record_kind(conn, community, creator, Some("automation"), action, target).await
}

async fn record_kind(
    conn: &mut PgConnection,
    community: Uuid,
    actor: Uuid,
    kind: Option<&str>,
    action: &str,
    target: Option<Uuid>,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO community_audit (id, community_id, actor_id, action, target_id, actor_kind)
         SELECT $1, $2, $3, $4, $5,
                coalesce($6, CASE WHEN EXISTS (SELECT 1 FROM users
                                               WHERE id = $3 AND bot_owner_id IS NOT NULL)
                                  THEN 'bot' ELSE 'user' END)",
    )
    .bind(Uuid::now_v7())
    .bind(community)
    .bind(actor)
    .bind(action)
    .bind(target)
    .bind(kind)
    .execute(conn)
    .await?;
    Ok(())
}

/// Columns read into `Community`, from `communities c`.
macro_rules! community_columns {
    () => {
        "c.id, c.name, c.tag, c.description, c.owner_id, c.status, c.recruitment,
         c.application_questions, c.created_at, c.voice_quality,
         c.deleting_at + interval '7 days' AS deletes_at,
         lower(c.name) AS sort_key,
         (SELECT count(*) FROM community_members cm WHERE cm.community_id = c.id) AS member_count,
         (SELECT i.id FROM icons i WHERE i.community_id = c.id AND i.group_id IS NULL) AS icon_id"
    };
}

#[derive(Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Community {
    id: Uuid,
    name: String,
    tag: String,
    description: String,
    owner_id: Uuid,
    /// `active` or `suspended`.
    status: String,
    /// `closed`, `application` or `open`.
    recruitment: String,
    application_questions: Vec<String>,
    member_count: i64,
    #[serde(with = "time::serde::rfc3339")]
    created_at: OffsetDateTime,
    /// While the owner's deletion is pending: when it will be purged.
    #[serde(with = "time::serde::rfc3339::option")]
    deletes_at: Option<OffsetDateTime>,
    /// The community's custom icon, served at `/api/v1/icons/{iconId}`.
    icon_id: Option<Uuid>,
    /// The voice quality limit (`voice::quality` presets); voice and stream
    /// channels may set their own.
    voice_quality: String,
    #[serde(skip)]
    sort_key: String,
}

/// A community as one of its members sees it.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CommunityDetail {
    #[serde(flatten)]
    community: Community,
    is_owner: bool,
    /// The caller's effective permissions.
    permissions: Vec<&'static str>,
}

pub(crate) async fn detail(
    conn: &mut PgConnection,
    membership: &Membership,
) -> Result<CommunityDetail, sqlx::Error> {
    let community = sqlx::query_as(concat!(
        "SELECT ",
        community_columns!(),
        " FROM communities c WHERE c.id = $1"
    ))
    .bind(membership.community_id)
    .fetch_one(conn)
    .await?;
    Ok(CommunityDetail {
        community,
        is_owner: membership.is_owner,
        permissions: permissions::names(&membership.effective()),
    })
}

#[derive(Deserialize)]
struct CommunityInput {
    name: String,
    tag: String,
    #[serde(default)]
    description: String,
    /// A starter kind (`starter::KINDS`); create only, ignored on update.
    #[serde(default)]
    kind: Option<String>,
    /// The voice quality limit; update only, kept when absent.
    #[serde(default, rename = "voiceQuality")]
    voice_quality: Option<String>,
}

/// Trims and validates, returning (name, TAG, description, voice quality).
fn validate(
    input: CommunityInput,
) -> ApiResult<(
    String,
    String,
    String,
    Option<crate::voice::quality::Preset>,
)> {
    let name = input.name.trim().to_owned();
    let tag = input.tag.trim().to_ascii_uppercase();
    let description = input.description.trim().to_owned();
    let mut problems = Vec::new();
    if !metadata::name_ok(&name) {
        problems.push((
            "name",
            "Must be 1 to 80 characters without control characters",
        ));
    }
    if !metadata::tag_ok(&tag) {
        problems.push(("tag", "Must be 1 to 4 letters or digits"));
    }
    if !metadata::description_ok(&description) {
        problems.push(("description", "Must be at most 500 characters"));
    }
    let voice = input
        .voice_quality
        .as_deref()
        .map(crate::voice::quality::Preset::parse);
    if voice == Some(None) {
        problems.push(("voiceQuality", crate::voice::quality::PRESET_PROBLEM));
    }
    if problems.is_empty() {
        Ok((name, tag, description, voice.flatten()))
    } else {
        Err(ApiError::validation(problems))
    }
}

/// `POST /api/v1/communities`: the creator becomes its owner. With one
/// community per server (`AppState::single_community`), only an instance
/// administrator creates it, and only while the server has none: suspended
/// communities and those in their deletion grace period still count.
async fn create(
    State(state): State<AppState>,
    user: Authenticated,
    Json(input): Json<CommunityInput>,
) -> ApiResult<(StatusCode, Json<CommunityDetail>)> {
    let user = user.person()?;
    let kind = starter::resolve(input.kind.as_deref())?;
    let (name, tag, description, _) = validate(input)?;
    if state.single_community && !user.is_instance_admin {
        return Err(ApiError::new(
            StatusCode::FORBIDDEN,
            "forbidden",
            "Only a server administrator can create the community",
        ));
    }
    let mut tx = state.db.begin().await?;
    if state.single_community {
        // Serializes creations server-wide so two cannot both see none.
        sqlx::query("SELECT 1 FROM instance_settings FOR UPDATE")
            .execute(&mut *tx)
            .await?;
        let exists: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM communities)")
            .fetch_one(&mut *tx)
            .await?;
        if exists {
            return Err(ApiError::new(
                StatusCode::CONFLICT,
                "community_exists",
                "This server already has its community",
            ));
        }
    }
    // Serializes this account's creations so the cap cannot be raced.
    sqlx::query("SELECT 1 FROM users WHERE id = $1 FOR UPDATE")
        .bind(user.user_id)
        .execute(&mut *tx)
        .await?;
    let owned: i64 = sqlx::query_scalar("SELECT count(*) FROM communities WHERE owner_id = $1")
        .bind(user.user_id)
        .fetch_one(&mut *tx)
        .await?;
    if owned >= MAX_OWNED {
        return Err(ApiError::conflict(
            "An account can own at most 10 communities",
        ));
    }
    let id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO communities (id, name, tag, description, owner_id) VALUES ($1, $2, $3, $4, $5)",
    )
    .bind(id)
    .bind(&name)
    .bind(&tag)
    .bind(&description)
    .bind(user.user_id)
    .execute(&mut *tx)
    .await?;
    sqlx::query("INSERT INTO community_members (community_id, user_id) VALUES ($1, $2)")
        .bind(id)
        .bind(user.user_id)
        .execute(&mut *tx)
        .await?;
    sqlx::query(
        "INSERT INTO community_roles (id, community_id, name, position, permissions, is_default)
         VALUES ($1, $2, 'everyone', 0, $3, true)",
    )
    .bind(Uuid::now_v7())
    .bind(id)
    .bind(permissions::names(DEFAULT_ROLE_PERMISSIONS))
    .execute(&mut *tx)
    .await?;
    for (rank, (name, granted)) in permissions::PRESET_ROLES.iter().enumerate() {
        let position = i32::try_from(permissions::PRESET_ROLES.len() - rank).unwrap_or(i32::MAX);
        sqlx::query(
            "INSERT INTO community_roles (id, community_id, name, position, permissions)
             VALUES ($1, $2, $3, $4, $5)",
        )
        .bind(Uuid::now_v7())
        .bind(id)
        .bind(name)
        .bind(position)
        .bind(permissions::names(granted))
        .execute(&mut *tx)
        .await?;
    }
    if let Some(kind) = kind {
        starter::lay_out(&mut tx, id, kind).await?;
    }
    record(&mut tx, id, user.user_id, "community.create", None).await?;
    let membership = permissions::check(&mut tx, id, user.user_id, Need::View).await?;
    let detail = detail(&mut tx, &membership).await?;
    tx.commit().await?;
    Ok((StatusCode::CREATED, Json(detail)))
}

/// `GET /api/v1/communities`: the caller's communities, by name.
async fn list_mine(
    State(state): State<AppState>,
    user: Authenticated,
    Query(page): Query<PageQuery>,
) -> ApiResult<Json<Page<Community>>> {
    let (after_key, after_id) = page
        .cursor
        .as_deref()
        .map(parse_key_cursor)
        .transpose()?
        .unzip();
    let rows: Vec<Community> = sqlx::query_as(concat!(
        "SELECT ",
        community_columns!(),
        " FROM communities c
         JOIN community_members m ON m.community_id = c.id AND m.user_id = $1
         WHERE $2::text IS NULL OR (lower(c.name), c.id) > ($2, $3::uuid)
         ORDER BY lower(c.name), c.id
         LIMIT $4"
    ))
    .bind(user.user_id)
    .bind(after_key)
    .bind(after_id)
    .bind(page.fetch_limit())
    .fetch_all(&state.db)
    .await?;
    Ok(Json(Page::from_rows(rows, &page, |community| {
        key_cursor(&community.sort_key, community.id)
    })))
}

async fn show(
    State(state): State<AppState>,
    user: Authenticated,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<CommunityDetail>> {
    let mut conn = state.db.acquire().await?;
    let membership = permissions::check_shared(&mut conn, id, user.user_id, Need::View).await?;
    Ok(Json(detail(&mut conn, &membership).await?))
}

/// `PUT /api/v1/communities/{id}`: needs `community.manage`.
async fn update(
    State(state): State<AppState>,
    user: Authenticated,
    Path(id): Path<Uuid>,
    Json(input): Json<CommunityInput>,
) -> ApiResult<Json<CommunityDetail>> {
    let (name, tag, description, voice) = validate(input)?;
    let mut tx = state.db.begin().await?;
    let membership = permissions::check(
        &mut tx,
        id,
        user.user_id,
        Need::Permission(Permission::CommunityManage),
    )
    .await?;
    sqlx::query(
        "UPDATE communities SET name = $2, tag = $3, description = $4,
             voice_quality = coalesce($5, voice_quality), updated_at = now()
         WHERE id = $1",
    )
    .bind(id)
    .bind(&name)
    .bind(&tag)
    .bind(&description)
    .bind(voice.map(crate::voice::quality::Preset::id))
    .execute(&mut *tx)
    .await?;
    record(&mut tx, id, user.user_id, "community.update", None).await?;
    let detail = detail(&mut tx, &membership).await?;
    tx.commit().await?;
    Ok(Json(detail))
}

/// Days between an owner deleting a community and its purge.
const DELETION_GRACE_DAYS: i32 = 7;

/// `DELETE /api/v1/communities/{id}`: owner only. Starts the grace period:
/// the community turns read-only and closed to new members, and is purged
/// after `DELETION_GRACE_DAYS` unless the owner restores it.
async fn remove(
    State(state): State<AppState>,
    user: Authenticated,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<CommunityDetail>> {
    let mut tx = state.db.begin().await?;
    let membership = permissions::check(&mut tx, id, user.user_id, Need::Owner).await?;
    sqlx::query("UPDATE communities SET deleting_at = now(), updated_at = now() WHERE id = $1")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    record(&mut tx, id, user.user_id, "community.delete", None).await?;
    let detail = detail(&mut tx, &membership).await?;
    tx.commit().await?;
    crate::voice::nudge(&state);
    Ok(Json(detail))
}

/// `POST /api/v1/communities/{id}/restore`: the owner cancels a pending
/// deletion. `409` when none is pending or the grace period has ended.
async fn restore(
    State(state): State<AppState>,
    user: Authenticated,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<CommunityDetail>> {
    let mut tx = state.db.begin().await?;
    let membership = permissions::check(&mut tx, id, user.user_id, Need::View).await?;
    if !membership.is_owner {
        return Err(ApiError::forbidden());
    }
    if !membership.deleting {
        return Err(ApiError::conflict("This community is not being deleted"));
    }
    let restored = sqlx::query(
        "UPDATE communities SET deleting_at = NULL, updated_at = now()
         WHERE id = $1 AND deleting_at > now() - make_interval(days => $2)",
    )
    .bind(id)
    .bind(DELETION_GRACE_DAYS)
    .execute(&mut *tx)
    .await?;
    if restored.rows_affected() == 0 {
        return Err(ApiError::conflict(
            "The grace period has ended; the community is being deleted",
        ));
    }
    record(&mut tx, id, user.user_id, "community.undelete", None).await?;
    let membership = permissions::check(&mut tx, id, user.user_id, Need::View).await?;
    let detail = detail(&mut tx, &membership).await?;
    tx.commit().await?;
    Ok(Json(detail))
}

/// Purges communities whose deletion grace has ended; returns how many.
pub async fn purge_deleted(pool: &sqlx::PgPool) -> Result<u64, sqlx::Error> {
    Ok(sqlx::query(
        "DELETE FROM communities
         WHERE deleting_at <= now() - make_interval(days => $1)",
    )
    .bind(DELETION_GRACE_DAYS)
    .execute(pool)
    .await?
    .rows_affected())
}

/// Runs `purge_deleted` hourly for the life of the process.
pub async fn run_deletion_purge(pool: sqlx::PgPool) {
    let mut interval = tokio::time::interval(std::time::Duration::from_secs(60 * 60));
    loop {
        interval.tick().await;
        match purge_deleted(&pool).await {
            Ok(0) => {}
            Ok(count) => tracing::info!(count, "Purged deleted communities"),
            Err(error) => tracing::warn!(%error, "Community purge failed"),
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct NewOwner {
    user_id: Uuid,
}

/// `POST /api/v1/communities/{id}/owner`: the owner hands the community to
/// another active member. The previous owner stays a member with their roles.
async fn transfer(
    State(state): State<AppState>,
    user: Authenticated,
    Path(id): Path<Uuid>,
    Json(input): Json<NewOwner>,
) -> ApiResult<StatusCode> {
    let mut tx = state.db.begin().await?;
    permissions::check(&mut tx, id, user.user_id, Need::Owner).await?;
    if input.user_id == user.user_id {
        return Err(ApiError::validation([("userId", "Already the owner")]));
    }
    let eligible: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM community_members m JOIN users u ON u.id = m.user_id
                        WHERE m.community_id = $1 AND m.user_id = $2 AND u.status = 'active'
                          AND u.bot_owner_id IS NULL)",
    )
    .bind(id)
    .bind(input.user_id)
    .fetch_one(&mut *tx)
    .await?;
    if !eligible {
        return Err(ApiError::validation([(
            "userId",
            "Must be an active member of the community, not a bot",
        )]));
    }
    sqlx::query("UPDATE communities SET owner_id = $2, updated_at = now() WHERE id = $1")
        .bind(id)
        .bind(input.user_id)
        .execute(&mut *tx)
        .await?;
    record(
        &mut tx,
        id,
        user.user_id,
        "owner.transfer",
        Some(input.user_id),
    )
    .await?;
    tx.commit().await?;
    crate::voice::nudge(&state);
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
struct AuditEntry {
    id: Uuid,
    actor_id: Option<Uuid>,
    /// `user` or `bot`; later `webhook` and `automation`.
    actor_kind: String,
    action: String,
    target_id: Option<Uuid>,
    #[serde(with = "time::serde::rfc3339")]
    created_at: OffsetDateTime,
}

/// `GET /api/v1/communities/{id}/audit`: newest first; needs `audit.view`.
async fn audit_log(
    State(state): State<AppState>,
    user: Authenticated,
    Path(id): Path<Uuid>,
    Query(page): Query<PageQuery>,
) -> ApiResult<Json<Page<AuditEntry>>> {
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
        Need::Permission(Permission::AuditView),
    )
    .await?;
    let entries: Vec<AuditEntry> = sqlx::query_as(
        "SELECT id, actor_id, actor_kind, action, target_id, created_at FROM community_audit
         WHERE community_id = $1
           AND ($2::uuid IS NULL OR (created_at, id) <
                (SELECT created_at, id FROM community_audit WHERE id = $2 AND community_id = $1))
         ORDER BY created_at DESC, id DESC
         LIMIT $3",
    )
    .bind(id)
    .bind(cursor)
    .bind(page.fetch_limit())
    .fetch_all(&mut *conn)
    .await?;
    Ok(Json(Page::from_rows(entries, &page, |entry| {
        entry.id.to_string()
    })))
}
