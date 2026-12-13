//! Task lists (Backend 08): tasks in `list` channels, and personal to-dos
//! (`TaskItem` in the client).
//!
//! Who may do what: whoever can view a list channel sees its tasks;
//! `messages.send` there adds tasks and edits, assigns and completes any of
//! them, since lists are shared; the creator or `messages.manage` deletes
//! one. A task is assigned to a member who can view the channel, who is
//! notified unless they assigned it to themselves. Personal tasks are seen
//! and changed by their owner alone.

use axum::{
    Router,
    extract::State,
    http::StatusCode,
    routing::{get, patch},
};
use serde::{Deserialize, Serialize};
use sqlx::PgConnection;
use time::{Date, OffsetDateTime};
use uuid::Uuid;

use crate::{
    AppState,
    api::{ApiError, ApiResult, Json, Path, Query},
    auth::Authenticated,
    communities,
    documents::Space,
    metadata, notifications,
    permissions::{self, Need, Permission},
};

const LIST_CHANNELS: &[&str] = &["list"];
const MAX_TITLE: usize = 200;
/// Most tasks in one list channel, and most personal tasks per account.
const MAX_TASKS: i64 = 1000;
const PRIORITIES: &[&str] = &["high", "medium", "low"];

time::serde::format_description!(day, Date, "[year]-[month]-[day]");

pub(crate) fn router() -> Router<AppState> {
    Router::new()
        .route("/api/v1/tasks", get(mine).post(create_personal))
        .route(
            "/api/v1/channels/{id}/tasks",
            get(list).post(create_in_channel),
        )
        .route("/api/v1/tasks/{id}", patch(update).delete(remove))
}

/// `TaskItem` in `app/src/types/models.ts`.
#[derive(Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
struct Task {
    id: Uuid,
    /// `null` for a personal task.
    channel_id: Option<Uuid>,
    creator_id: Option<Uuid>,
    assignee_id: Option<Uuid>,
    title: String,
    /// A calendar day, `YYYY-MM-DD`.
    #[serde(with = "day::option")]
    due: Option<Date>,
    /// `high`, `medium` or `low`.
    priority: String,
    done: bool,
    #[serde(with = "time::serde::rfc3339::option")]
    done_at: Option<OffsetDateTime>,
    #[serde(with = "time::serde::rfc3339")]
    created_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339")]
    updated_at: OffsetDateTime,
}

macro_rules! task_columns {
    () => {
        "id, channel_id, creator_id, assignee_id, title, due, priority, done_at IS NOT NULL AS done,
         done_at, created_at, updated_at"
    };
}

/// Open tasks first; then by due day (none last), priority and age.
macro_rules! task_order {
    () => {
        " ORDER BY done_at IS NOT NULL, due NULLS LAST,
             array_position(ARRAY['high', 'medium', 'low'], priority), id
          LIMIT 1000"
    };
}

#[derive(Serialize)]
struct Tasks {
    items: Vec<Task>,
}

async fn load(conn: &mut PgConnection, id: Uuid) -> Result<Task, sqlx::Error> {
    sqlx::query_as(concat!(
        "SELECT ",
        task_columns!(),
        " FROM tasks WHERE id = $1"
    ))
    .bind(id)
    .fetch_one(conn)
    .await
}

/// `400` naming every bad field of a title and priority.
fn check(title: Option<&str>, priority: Option<&str>) -> ApiResult<()> {
    let mut problems = Vec::new();
    if title.is_some_and(|title| !metadata::single_line_ok(title, MAX_TITLE)) {
        problems.push((
            "title",
            "1 to 200 characters on one line, without control characters",
        ));
    }
    if priority.is_some_and(|priority| !PRIORITIES.contains(&priority)) {
        problems.push(("priority", "high, medium or low"));
    }
    if problems.is_empty() {
        Ok(())
    } else {
        Err(ApiError::validation(problems))
    }
}

/// `400` unless `assignee` is a member who can view list channel `space`.
async fn check_assignee(conn: &mut PgConnection, space: &Space, assignee: Uuid) -> ApiResult<()> {
    let viewers = permissions::channel_viewers(
        conn,
        space.membership.community_id,
        space.channel,
        &[assignee],
    )
    .await?;
    if viewers.is_empty() {
        Err(ApiError::validation([(
            "assigneeId",
            "A member who can see this list",
        )]))
    } else {
        Ok(())
    }
}

/// Where a task lives: a task channel's list, or one account's personal list.
#[derive(Clone, Copy)]
enum TaskList {
    Channel(Uuid),
    Personal(Uuid),
}

/// `409` once a list or an account has 1000 tasks. Serialized per list or
/// account by an advisory lock, after the community lock.
async fn ensure_room(conn: &mut PgConnection, list: TaskList) -> ApiResult<()> {
    let (key, channel, owner) = match list {
        TaskList::Channel(id) => (id, Some(id), None),
        TaskList::Personal(id) => (id, None, Some(id)),
    };
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended('tasks:' || $1::text, 0))")
        .bind(key)
        .execute(&mut *conn)
        .await?;
    let count: i64 =
        sqlx::query_scalar("SELECT count(*) FROM tasks WHERE channel_id = $1 OR owner_id = $2")
            .bind(channel)
            .bind(owner)
            .fetch_one(&mut *conn)
            .await?;
    if count >= MAX_TASKS {
        Err(ApiError::conflict("There are 1000 tasks here already"))
    } else {
        Ok(())
    }
}

/// `GET /api/v1/channels/{id}/tasks` (can view): the list, open tasks first.
async fn list(
    State(state): State<AppState>,
    session: Authenticated,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Tasks>> {
    let mut tx = state.db.begin().await?;
    Space::open(&mut tx, id, session.user_id, Need::View, LIST_CHANNELS).await?;
    let items = sqlx::query_as(concat!(
        "SELECT ",
        task_columns!(),
        " FROM tasks WHERE channel_id = $1",
        task_order!()
    ))
    .bind(id)
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(Json(Tasks { items }))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct MineQuery {
    /// Only done (`true`) or open (`false`) tasks.
    done: Option<bool>,
}

/// `GET /api/v1/tasks?done`: the caller's personal tasks and the tasks
/// assigned to them in list channels they can view.
async fn mine(
    State(state): State<AppState>,
    session: Authenticated,
    Query(query): Query<MineQuery>,
) -> ApiResult<Json<Tasks>> {
    let mut tx = state.db.begin().await?;
    let channels = permissions::visible_channels(&mut tx, session.user_id, "list").await?;
    let items = sqlx::query_as(concat!(
        "SELECT ",
        task_columns!(),
        " FROM tasks
          WHERE (owner_id = $1 OR (assignee_id = $1 AND channel_id = ANY($2)))
            AND ($3::boolean IS NULL OR (done_at IS NOT NULL) = $3)",
        task_order!()
    ))
    .bind(session.user_id)
    .bind(&channels)
    .bind(query.done)
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(Json(Tasks { items }))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct NewTask {
    title: String,
    #[serde(default)]
    assignee_id: Option<Uuid>,
    #[serde(default, with = "day::option")]
    due: Option<Date>,
    #[serde(default)]
    priority: Option<String>,
}

async fn insert(
    conn: &mut PgConnection,
    channel: Option<Uuid>,
    owner: Option<Uuid>,
    creator: Uuid,
    input: &NewTask,
    title: &str,
) -> Result<Uuid, sqlx::Error> {
    let id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO tasks (id, channel_id, owner_id, creator_id, assignee_id, title, due, priority)
         VALUES ($1, $2, $3, $4, $5, $6, $7, coalesce($8, 'medium'))",
    )
    .bind(id)
    .bind(channel)
    .bind(owner)
    .bind(creator)
    .bind(input.assignee_id)
    .bind(title)
    .bind(input.due)
    .bind(&input.priority)
    .execute(conn)
    .await?;
    Ok(id)
}

/// `POST /api/v1/channels/{id}/tasks` `{ title, assigneeId?, due?,
/// priority? }`: `messages.send` in a list channel. `201`.
async fn create_in_channel(
    State(state): State<AppState>,
    session: Authenticated,
    Path(id): Path<Uuid>,
    Json(input): Json<NewTask>,
) -> ApiResult<(StatusCode, Json<Task>)> {
    let title = input.title.trim();
    check(Some(title), input.priority.as_deref())?;
    let mut tx = state.db.begin().await?;
    let space = Space::open(
        &mut tx,
        id,
        session.user_id,
        Need::Permission(Permission::MessagesSend),
        LIST_CHANNELS,
    )
    .await?;
    space.ensure_open(&mut tx).await?;
    if let Some(assignee) = input.assignee_id {
        check_assignee(&mut tx, &space, assignee).await?;
    }
    ensure_room(&mut tx, TaskList::Channel(id)).await?;
    let task = insert(&mut tx, Some(id), None, session.user_id, &input, title).await?;
    let sent = match input.assignee_id {
        Some(assignee) if assignee != session.user_id => vec![
            notifications::notify_task_assigned(
                &mut tx,
                assignee,
                session.user_id,
                id,
                task,
                title,
            )
            .await?,
        ],
        _ => Vec::new(),
    };
    let task = load(&mut tx, task).await?;
    tx.commit().await?;
    notifications::deliver(&state, &sent);
    Ok((StatusCode::CREATED, Json(task)))
}

/// `POST /api/v1/tasks` `{ title, assigneeId?, due?, priority? }`: a
/// personal task, assigned to the caller or nobody. `201`; `409` past 1000.
async fn create_personal(
    State(state): State<AppState>,
    session: Authenticated,
    Json(input): Json<NewTask>,
) -> ApiResult<(StatusCode, Json<Task>)> {
    let title = input.title.trim();
    check(Some(title), input.priority.as_deref())?;
    if input
        .assignee_id
        .is_some_and(|assignee| assignee != session.user_id)
    {
        return Err(ApiError::validation([(
            "assigneeId",
            "Personal tasks are yours or nobody's",
        )]));
    }
    let mut tx = state.db.begin().await?;
    ensure_room(&mut tx, TaskList::Personal(session.user_id)).await?;
    let task = insert(
        &mut tx,
        None,
        Some(session.user_id),
        session.user_id,
        &input,
        title,
    )
    .await?;
    let task = load(&mut tx, task).await?;
    tx.commit().await?;
    Ok((StatusCode::CREATED, Json(task)))
}

/// A task opened for a change, with its list channel (for channel tasks).
struct Opened {
    task: Task,
    space: Option<Space>,
}

/// Opens task `id` for `user` to change: `404` unless it is their personal
/// task or is in a list channel they can view; `409` if that channel is
/// archived. Locks the community, then the task row.
async fn open(conn: &mut PgConnection, id: Uuid, user: Uuid) -> ApiResult<Opened> {
    let (channel, owner): (Option<Uuid>, Option<Uuid>) =
        sqlx::query_as("SELECT channel_id, owner_id FROM tasks WHERE id = $1")
            .bind(id)
            .fetch_optional(&mut *conn)
            .await?
            .ok_or_else(ApiError::not_found)?;
    let space = match channel {
        Some(channel) => {
            let space = Space::open(conn, channel, user, Need::Active, LIST_CHANNELS).await?;
            space.ensure_open(conn).await?;
            Some(space)
        }
        None if owner == Some(user) => None,
        None => return Err(ApiError::not_found()),
    };
    sqlx::query("SELECT 1 FROM tasks WHERE id = $1 FOR UPDATE")
        .bind(id)
        .execute(&mut *conn)
        .await?;
    let task = sqlx::query_as(concat!(
        "SELECT ",
        task_columns!(),
        " FROM tasks WHERE id = $1"
    ))
    .bind(id)
    .fetch_optional(&mut *conn)
    .await?
    .ok_or_else(ApiError::not_found)?;
    Ok(Opened { task, space })
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct TaskChange {
    title: Option<String>,
    /// `null` unassigns.
    #[serde(default, with = "double_option")]
    assignee_id: Option<Option<Uuid>>,
    /// `null` clears the due day.
    #[serde(default, deserialize_with = "due_change")]
    due: Option<Option<Date>>,
    priority: Option<String>,
    done: Option<bool>,
}

/// Tells an absent field (`None`) from an explicit `null` (`Some(None)`).
mod double_option {
    use serde::{Deserialize, Deserializer};

    pub fn deserialize<'de, D, T>(deserializer: D) -> Result<Option<Option<T>>, D::Error>
    where
        D: Deserializer<'de>,
        T: Deserialize<'de>,
    {
        Option::<T>::deserialize(deserializer).map(Some)
    }
}

/// As `double_option`, for a `YYYY-MM-DD` day.
fn due_change<'de, D>(deserializer: D) -> Result<Option<Option<Date>>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    day::option::deserialize(deserializer).map(Some)
}

/// `PATCH /api/v1/tasks/{id}` `{ title?, assigneeId?, due?, priority?,
/// done? }`: `messages.send` in its list, or the personal task's owner.
async fn update(
    State(state): State<AppState>,
    session: Authenticated,
    Path(id): Path<Uuid>,
    Json(change): Json<TaskChange>,
) -> ApiResult<Json<Task>> {
    let title = change.title.as_deref().map(str::trim);
    check(title, change.priority.as_deref())?;
    let mut tx = state.db.begin().await?;
    let opened = open(&mut tx, id, session.user_id).await?;
    let mut sent = Vec::new();
    match &opened.space {
        Some(space) => {
            if !space.membership.has(Permission::MessagesSend) {
                return Err(ApiError::forbidden());
            }
            if let Some(Some(assignee)) = change.assignee_id {
                check_assignee(&mut tx, space, assignee).await?;
                if assignee != session.user_id && opened.task.assignee_id != Some(assignee) {
                    sent.push(
                        notifications::notify_task_assigned(
                            &mut tx,
                            assignee,
                            session.user_id,
                            space.channel,
                            id,
                            title.unwrap_or(&opened.task.title),
                        )
                        .await?,
                    );
                }
            }
        }
        None => {
            if change.assignee_id.is_some_and(|assignee| {
                assignee.is_some_and(|assignee| assignee != session.user_id)
            }) {
                return Err(ApiError::validation([(
                    "assigneeId",
                    "Personal tasks are yours or nobody's",
                )]));
            }
        }
    }
    sqlx::query(
        "UPDATE tasks SET
             title = coalesce($2, title),
             assignee_id = CASE WHEN $3 THEN $4 ELSE assignee_id END,
             due = CASE WHEN $5 THEN $6 ELSE due END,
             priority = coalesce($7, priority),
             done_at = CASE
                 WHEN $8::boolean IS NULL THEN done_at
                 WHEN $8 THEN coalesce(done_at, now())
                 ELSE NULL
             END,
             updated_at = now()
         WHERE id = $1",
    )
    .bind(id)
    .bind(title)
    .bind(change.assignee_id.is_some())
    .bind(change.assignee_id.flatten())
    .bind(change.due.is_some())
    .bind(change.due.flatten())
    .bind(&change.priority)
    .bind(change.done)
    .execute(&mut *tx)
    .await?;
    let task = load(&mut tx, id).await?;
    tx.commit().await?;
    notifications::deliver(&state, &sent);
    Ok(Json(task))
}

/// `DELETE /api/v1/tasks/{id}`: the creator or `messages.manage`, or the
/// personal task's owner. Deleting someone else's task is recorded in the
/// community audit log. `204`.
async fn remove(
    State(state): State<AppState>,
    session: Authenticated,
    Path(id): Path<Uuid>,
) -> ApiResult<StatusCode> {
    let mut tx = state.db.begin().await?;
    let opened = open(&mut tx, id, session.user_id).await?;
    let own = opened.task.creator_id == Some(session.user_id);
    if let Some(space) = &opened.space
        && !own
        && !space.membership.has(Permission::MessagesManage)
    {
        return Err(ApiError::forbidden());
    }
    sqlx::query("DELETE FROM tasks WHERE id = $1")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    if let (Some(space), false) = (&opened.space, own) {
        communities::record(
            &mut tx,
            space.membership.community_id,
            session.user_id,
            "task.delete",
            Some(id),
        )
        .await?;
    }
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}
