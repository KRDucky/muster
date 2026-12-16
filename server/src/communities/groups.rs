//! Game groups: independently organised parts of a community, each with its
//! own categories, channels, group roles and overrides. Channels outside any
//! group are community-wide.

use axum::{extract::State, http::StatusCode};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::record;
use crate::{
    AppState,
    api::{ApiError, ApiResult, Json, Page, Path},
    auth::Authenticated,
    metadata,
    permissions::{self, Need, Permission, Scope},
};

const MAX_GROUPS: i64 = 50;
pub(crate) const MAX_POSITION: i32 = 10_000;

#[derive(Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub(super) struct Group {
    id: Uuid,
    name: String,
    game: Option<String>,
    position: i32,
    /// The group's custom icon, served at `/api/v1/icons/{iconId}`.
    icon_id: Option<Uuid>,
}

/// Columns read into `Group`, from `community_groups` (unaliased).
macro_rules! group_columns {
    () => {
        "id, name, game, position,
         (SELECT i.id FROM icons i
          WHERE i.community_id = community_groups.community_id
            AND i.group_id = community_groups.id) AS icon_id"
    };
}

#[derive(Deserialize)]
pub(super) struct GroupInput {
    name: String,
    game: Option<String>,
    #[serde(default)]
    position: i32,
}

fn validate(input: GroupInput) -> ApiResult<(String, Option<String>, i32)> {
    let name = input.name.trim().to_owned();
    let game = input
        .game
        .map(|game| game.trim().to_owned())
        .filter(|game| !game.is_empty());
    let mut problems = Vec::new();
    if !metadata::single_line_ok(&name, 80) {
        problems.push((
            "name",
            "Must be 1 to 80 characters without control characters",
        ));
    }
    if game
        .as_deref()
        .is_some_and(|game| !metadata::single_line_ok(game, 80))
    {
        problems.push((
            "game",
            "Must be at most 80 characters without control characters",
        ));
    }
    if !(0..=MAX_POSITION).contains(&input.position) {
        problems.push(("position", "Must be between 0 and 10000"));
    }
    if problems.is_empty() {
        Ok((name, game, input.position))
    } else {
        Err(ApiError::validation(problems))
    }
}

/// `GET /api/v1/communities/{id}/groups`: every group, by position; one page.
pub(super) async fn list(
    State(state): State<AppState>,
    user: Authenticated,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Page<Group>>> {
    let mut conn = state.db.acquire().await?;
    permissions::check_shared(&mut conn, id, user.user_id, Need::View).await?;
    let items = sqlx::query_as(concat!(
        "SELECT ",
        group_columns!(),
        " FROM community_groups WHERE community_id = $1 ORDER BY position, id"
    ))
    .bind(id)
    .fetch_all(&mut *conn)
    .await?;
    Ok(Json(Page {
        items,
        next_cursor: None,
    }))
}

/// `POST /api/v1/communities/{id}/groups`: needs `channels.manage`
/// community-wide.
pub(super) async fn create(
    State(state): State<AppState>,
    user: Authenticated,
    Path(id): Path<Uuid>,
    Json(input): Json<GroupInput>,
) -> ApiResult<(StatusCode, Json<Group>)> {
    let (name, game, position) = validate(input)?;
    let mut tx = state.db.begin().await?;
    permissions::check(
        &mut tx,
        id,
        user.user_id,
        Need::Permission(Permission::ChannelsManage),
    )
    .await?;
    let count: i64 =
        sqlx::query_scalar("SELECT count(*) FROM community_groups WHERE community_id = $1")
            .bind(id)
            .fetch_one(&mut *tx)
            .await?;
    if count >= MAX_GROUPS {
        return Err(ApiError::conflict("A community can have at most 50 groups"));
    }
    let group: Group = sqlx::query_as(concat!(
        "INSERT INTO community_groups (id, community_id, name, game, position)
             VALUES ($1, $2, $3, $4, $5) RETURNING ",
        group_columns!()
    ))
    .bind(Uuid::now_v7())
    .bind(id)
    .bind(&name)
    .bind(&game)
    .bind(position)
    .fetch_one(&mut *tx)
    .await?;
    record(&mut tx, id, user.user_id, "group.create", Some(group.id)).await?;
    tx.commit().await?;
    Ok((StatusCode::CREATED, Json(group)))
}

/// `PUT /api/v1/communities/{id}/groups/{group_id}`: needs `channels.manage`
/// in the group.
pub(super) async fn update(
    State(state): State<AppState>,
    user: Authenticated,
    Path((id, group_id)): Path<(Uuid, Uuid)>,
    Json(input): Json<GroupInput>,
) -> ApiResult<Json<Group>> {
    let (name, game, position) = validate(input)?;
    let mut tx = state.db.begin().await?;
    permissions::check_in(
        &mut tx,
        id,
        user.user_id,
        Scope::Group(group_id),
        Need::Permission(Permission::ChannelsManage),
    )
    .await?;
    let group: Group = sqlx::query_as(concat!(
        "UPDATE community_groups SET name = $3, game = $4, position = $5
             WHERE community_id = $1 AND id = $2 RETURNING ",
        group_columns!()
    ))
    .bind(id)
    .bind(group_id)
    .bind(&name)
    .bind(&game)
    .bind(position)
    .fetch_one(&mut *tx)
    .await?;
    record(&mut tx, id, user.user_id, "group.update", Some(group_id)).await?;
    tx.commit().await?;
    Ok(Json(group))
}

/// `DELETE /api/v1/communities/{id}/groups/{group_id}`: needs
/// `channels.manage` community-wide and in each of the group's categories
/// and channels, which it deletes with their overrides. A group that still has roles cannot be deleted: delete them
/// first, under the role rules.
pub(super) async fn remove(
    State(state): State<AppState>,
    user: Authenticated,
    Path((id, group_id)): Path<(Uuid, Uuid)>,
) -> ApiResult<StatusCode> {
    let mut tx = state.db.begin().await?;
    permissions::check(
        &mut tx,
        id,
        user.user_id,
        Need::Permission(Permission::ChannelsManage),
    )
    .await?;
    let roles: Option<i64> = sqlx::query_scalar(
        "SELECT (SELECT count(*) FROM community_roles WHERE group_id = g.id)
         FROM community_groups g WHERE g.community_id = $1 AND g.id = $2",
    )
    .bind(id)
    .bind(group_id)
    .fetch_optional(&mut *tx)
    .await?;
    match roles {
        None => return Err(ApiError::not_found()),
        Some(0) => {}
        Some(_) => {
            return Err(ApiError::conflict(
                "Delete the group's roles before the group",
            ));
        }
    }
    // Its categories and channels go with it: each must be one the caller
    // could delete (`404` for one they cannot see).
    let places: Vec<(Uuid, bool)> = sqlx::query_as(
        "SELECT id, true FROM channel_categories WHERE community_id = $1 AND group_id = $2
         UNION ALL
         SELECT id, false FROM channels WHERE community_id = $1 AND group_id = $2",
    )
    .bind(id)
    .bind(group_id)
    .fetch_all(&mut *tx)
    .await?;
    let mut checked = Vec::with_capacity(places.len());
    for (place, is_category) in places {
        let scope = if is_category {
            Scope::Category(place)
        } else {
            Scope::Channel(place)
        };
        permissions::check_in(
            &mut tx,
            id,
            user.user_id,
            scope,
            Need::Permission(Permission::ChannelsManage),
        )
        .await?;
        checked.push(place);
    }
    // Delete only what was checked; anything attached since stops the delete
    // rather than going with the group unchecked.
    for statement in [
        "DELETE FROM channel_categories
         WHERE community_id = $1 AND id = ANY($2) AND group_id = $3",
        "DELETE FROM channels WHERE community_id = $1 AND id = ANY($2) AND group_id = $3",
    ] {
        sqlx::query(statement)
            .bind(id)
            .bind(&checked)
            .bind(group_id)
            .execute(&mut *tx)
            .await?;
    }
    let changed: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM channels WHERE community_id = $1 AND group_id = $2)
             OR EXISTS (SELECT 1 FROM channel_categories WHERE community_id = $1 AND group_id = $2)",
    )
    .bind(id)
    .bind(group_id)
    .fetch_one(&mut *tx)
    .await?;
    if changed {
        return Err(ApiError::conflict("The group changed; try again"));
    }
    sqlx::query("DELETE FROM community_groups WHERE community_id = $1 AND id = $2")
        .bind(id)
        .bind(group_id)
        .execute(&mut *tx)
        .await?;
    record(&mut tx, id, user.user_id, "group.delete", Some(group_id)).await?;
    tx.commit().await?;
    crate::voice::nudge(&state);
    Ok(StatusCode::NO_CONTENT)
}
