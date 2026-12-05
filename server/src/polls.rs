//! Polls (Backend 08): single-choice polls in `poll` channels.
//!
//! Who may do what: whoever can view a poll channel sees its polls and
//! votes; `messages.send` there creates one; its author or `messages.manage`
//! closes it early or deletes it. Votes are secret: members see the counts
//! and their own vote. A vote can be changed or withdrawn until the poll
//! closes, at `closesAt` or when closed early.

use axum::{
    Router,
    extract::State,
    http::StatusCode,
    routing::{get, post, put},
};
use serde::{Deserialize, Serialize};
use sqlx::PgConnection;
use std::collections::{HashMap, HashSet};
use time::{Duration, OffsetDateTime};
use uuid::Uuid;

use crate::{
    AppState,
    api::{ApiError, ApiResult, Json, Page, PageQuery, Path, Query},
    auth::Authenticated,
    communities,
    documents::Space,
    metadata,
    permissions::{Need, Permission},
};

const POLL_CHANNELS: &[&str] = &["poll"];
const MAX_QUESTION: usize = 300;
const MAX_OPTION: usize = 100;
const MIN_OPTIONS: usize = 2;
const MAX_OPTIONS: usize = 10;
/// Furthest ahead a poll may close.
const MAX_OPEN_DAYS: i64 = 366;

pub(crate) fn router() -> Router<AppState> {
    Router::new()
        .route("/api/v1/channels/{id}/polls", get(list).post(create))
        .route("/api/v1/polls/{id}", get(show).delete(remove))
        .route("/api/v1/polls/{id}/vote", put(vote))
        .route("/api/v1/polls/{id}/close", post(close))
}

/// `Poll` in `app/src/types/models.ts`.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Poll {
    id: Uuid,
    channel_id: Uuid,
    author_id: Option<Uuid>,
    question: String,
    options: Vec<PollOption>,
    total_votes: i64,
    /// The caller's choice, an index into `options`.
    my_vote: Option<i16>,
    #[serde(with = "time::serde::rfc3339::option")]
    closes_at: Option<OffsetDateTime>,
    closed: bool,
    #[serde(with = "time::serde::rfc3339")]
    created_at: OffsetDateTime,
}

#[derive(Serialize)]
struct PollOption {
    label: String,
    votes: i64,
}

#[derive(sqlx::FromRow)]
struct Row {
    id: Uuid,
    channel_id: Uuid,
    author_id: Option<Uuid>,
    question: String,
    options: Vec<String>,
    closes_at: Option<OffsetDateTime>,
    closed: bool,
    created_at: OffsetDateTime,
}

macro_rules! poll_columns {
    () => {
        "id, channel_id, author_id, question, options, closes_at,
         (closed_at IS NOT NULL OR coalesce(closes_at <= now(), false)) AS closed, created_at"
    };
}

/// The polls of `rows` with their counts and `viewer`'s votes.
async fn with_votes(
    conn: &mut PgConnection,
    rows: Vec<Row>,
    viewer: Uuid,
) -> Result<Vec<Poll>, sqlx::Error> {
    let ids: Vec<Uuid> = rows.iter().map(|row| row.id).collect();
    let counts: Vec<(Uuid, i16, i64)> = sqlx::query_as(
        "SELECT poll_id, option, count(*) FROM poll_votes WHERE poll_id = ANY($1)
         GROUP BY poll_id, option",
    )
    .bind(&ids)
    .fetch_all(&mut *conn)
    .await?;
    let mine: HashMap<Uuid, i16> = sqlx::query_as(
        "SELECT poll_id, option FROM poll_votes WHERE poll_id = ANY($1) AND user_id = $2",
    )
    .bind(&ids)
    .bind(viewer)
    .fetch_all(&mut *conn)
    .await?
    .into_iter()
    .collect();
    let counts: HashMap<(Uuid, i16), i64> = counts
        .into_iter()
        .map(|(poll, option, count)| ((poll, option), count))
        .collect();
    Ok(rows
        .into_iter()
        .map(|row| {
            let options: Vec<PollOption> = row
                .options
                .into_iter()
                .enumerate()
                .map(|(index, label)| PollOption {
                    label,
                    votes: counts.get(&(row.id, index as i16)).copied().unwrap_or(0),
                })
                .collect();
            Poll {
                id: row.id,
                channel_id: row.channel_id,
                author_id: row.author_id,
                question: row.question,
                total_votes: options.iter().map(|option| option.votes).sum(),
                options,
                my_vote: mine.get(&row.id).copied(),
                closes_at: row.closes_at,
                closed: row.closed,
                created_at: row.created_at,
            }
        })
        .collect())
}

async fn load(conn: &mut PgConnection, id: Uuid, viewer: Uuid) -> Result<Poll, sqlx::Error> {
    let row: Row = sqlx::query_as(concat!(
        "SELECT ",
        poll_columns!(),
        " FROM polls WHERE id = $1"
    ))
    .bind(id)
    .fetch_one(&mut *conn)
    .await?;
    Ok(with_votes(conn, vec![row], viewer)
        .await?
        .pop()
        .expect("one poll in, one out"))
}

fn parse_cursor(cursor: &str) -> ApiResult<Uuid> {
    cursor
        .parse()
        .map_err(|_| ApiError::validation([("cursor", "Invalid cursor")]))
}

/// `GET /api/v1/channels/{id}/polls?cursor&limit`: newest first.
async fn list(
    State(state): State<AppState>,
    session: Authenticated,
    Path(id): Path<Uuid>,
    Query(page): Query<PageQuery>,
) -> ApiResult<Json<Page<Poll>>> {
    let before = page.cursor.as_deref().map(parse_cursor).transpose()?;
    let mut tx = state.db.begin().await?;
    Space::open(&mut tx, id, session.user_id, Need::View, POLL_CHANNELS).await?;
    let rows: Vec<Row> = sqlx::query_as(concat!(
        "SELECT ",
        poll_columns!(),
        " FROM polls WHERE channel_id = $1 AND ($2::uuid IS NULL OR id < $2)
          ORDER BY id DESC LIMIT $3"
    ))
    .bind(id)
    .bind(before)
    .bind(page.fetch_limit())
    .fetch_all(&mut *tx)
    .await?;
    let polls = with_votes(&mut tx, rows, session.user_id).await?;
    tx.commit().await?;
    Ok(Json(Page::from_rows(polls, &page, |poll| {
        poll.id.to_string()
    })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct NewPoll {
    question: String,
    options: Vec<String>,
    #[serde(default, with = "time::serde::rfc3339::option")]
    closes_at: Option<OffsetDateTime>,
}

/// `POST /api/v1/channels/{id}/polls` `{ question, options, closesAt? }`:
/// `messages.send` in a poll channel. `201`.
async fn create(
    State(state): State<AppState>,
    session: Authenticated,
    Path(id): Path<Uuid>,
    Json(input): Json<NewPoll>,
) -> ApiResult<(StatusCode, Json<Poll>)> {
    let question = input.question.trim();
    let options: Vec<&str> = input.options.iter().map(|option| option.trim()).collect();
    let mut problems: Vec<(&str, &str)> = Vec::new();
    if !metadata::single_line_ok(question, MAX_QUESTION) {
        problems.push((
            "question",
            "1 to 300 characters on one line, without control characters",
        ));
    }
    let distinct: HashSet<String> = options.iter().map(|option| option.to_lowercase()).collect();
    if !(MIN_OPTIONS..=MAX_OPTIONS).contains(&options.len())
        || distinct.len() != options.len()
        || !options
            .iter()
            .all(|option| metadata::single_line_ok(option, MAX_OPTION))
    {
        problems.push((
            "options",
            "2 to 10 different options of 1 to 100 characters on one line",
        ));
    }
    let now = OffsetDateTime::now_utc();
    if input
        .closes_at
        .is_some_and(|at| at <= now || at > now + Duration::days(MAX_OPEN_DAYS))
    {
        problems.push(("closesAt", "In the future, at most a year ahead"));
    }
    if !problems.is_empty() {
        return Err(ApiError::validation(problems));
    }
    let mut tx = state.db.begin().await?;
    let space = Space::open(
        &mut tx,
        id,
        session.user_id,
        Need::Permission(Permission::MessagesSend),
        POLL_CHANNELS,
    )
    .await?;
    space.ensure_open(&mut tx).await?;
    let poll = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO polls (id, channel_id, author_id, question, options, closes_at)
         VALUES ($1, $2, $3, $4, $5, $6)",
    )
    .bind(poll)
    .bind(id)
    .bind(session.user_id)
    .bind(question)
    .bind(&options)
    .bind(input.closes_at)
    .execute(&mut *tx)
    .await?;
    let poll = load(&mut tx, poll, session.user_id).await?;
    tx.commit().await?;
    Ok((StatusCode::CREATED, Json(poll)))
}

/// How `open` locks the poll.
#[derive(Clone, Copy, PartialEq)]
enum Hold {
    /// Reading.
    None,
    /// Voting: shared, so votes do not wait for each other, but do wait for
    /// a close or delete, and those wait for them.
    Share,
    /// Closing or deleting.
    Update,
}

/// Opens poll `id`: `404` unless the caller can view its channel. Locks the
/// community, then the poll, as every writer does.
async fn open(
    conn: &mut PgConnection,
    id: Uuid,
    user: Uuid,
    hold: Hold,
) -> ApiResult<(Space, Row)> {
    let channel: Uuid = sqlx::query_scalar("SELECT channel_id FROM polls WHERE id = $1")
        .bind(id)
        .fetch_optional(&mut *conn)
        .await?
        .ok_or_else(ApiError::not_found)?;
    let need = if hold == Hold::None {
        Need::View
    } else {
        Need::Active
    };
    let space = Space::open(conn, channel, user, need, POLL_CHANNELS).await?;
    let query = match hold {
        Hold::None => concat!("SELECT ", poll_columns!(), " FROM polls WHERE id = $1"),
        Hold::Share => concat!(
            "SELECT ",
            poll_columns!(),
            " FROM polls WHERE id = $1 FOR SHARE"
        ),
        Hold::Update => concat!(
            "SELECT ",
            poll_columns!(),
            " FROM polls WHERE id = $1 FOR UPDATE"
        ),
    };
    let row: Row = sqlx::query_as(query)
        .bind(id)
        .fetch_optional(&mut *conn)
        .await?
        .ok_or_else(ApiError::not_found)?;
    Ok((space, row))
}

/// `403` unless `user` wrote the poll or has `messages.manage`.
fn ensure_moderator(space: &Space, row: &Row, user: Uuid) -> ApiResult<()> {
    if row.author_id == Some(user) || space.membership.has(Permission::MessagesManage) {
        Ok(())
    } else {
        Err(ApiError::forbidden())
    }
}

/// `GET /api/v1/polls/{id}`.
async fn show(
    State(state): State<AppState>,
    session: Authenticated,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Poll>> {
    let mut tx = state.db.begin().await?;
    open(&mut tx, id, session.user_id, Hold::None).await?;
    let poll = load(&mut tx, id, session.user_id).await?;
    tx.commit().await?;
    Ok(Json(poll))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Vote {
    /// An index into `options`, or `null` to withdraw. Required.
    #[serde(deserialize_with = "crate::api::nullable")]
    option: Option<i16>,
}

/// `PUT /api/v1/polls/{id}/vote` `{ option }`: anyone who can view the
/// channel, while the poll is open. Replaces their earlier vote.
async fn vote(
    State(state): State<AppState>,
    session: Authenticated,
    Path(id): Path<Uuid>,
    Json(input): Json<Vote>,
) -> ApiResult<Json<Poll>> {
    let mut tx = state.db.begin().await?;
    let (space, row) = open(&mut tx, id, session.user_id, Hold::Share).await?;
    space.ensure_open(&mut tx).await?;
    if row.closed {
        return Err(ApiError::conflict("The poll is closed"));
    }
    match input.option {
        Some(option) if usize::try_from(option).is_ok_and(|index| index < row.options.len()) => {
            sqlx::query(
                "INSERT INTO poll_votes (poll_id, user_id, option) VALUES ($1, $2, $3)
                 ON CONFLICT (poll_id, user_id)
                 DO UPDATE SET option = EXCLUDED.option, voted_at = now()",
            )
            .bind(id)
            .bind(session.user_id)
            .bind(option)
            .execute(&mut *tx)
            .await?;
        }
        Some(_) => {
            return Err(ApiError::validation([(
                "option",
                "An index into the poll's options",
            )]));
        }
        None => {
            sqlx::query("DELETE FROM poll_votes WHERE poll_id = $1 AND user_id = $2")
                .bind(id)
                .bind(session.user_id)
                .execute(&mut *tx)
                .await?;
        }
    }
    let poll = load(&mut tx, id, session.user_id).await?;
    tx.commit().await?;
    Ok(Json(poll))
}

/// `POST /api/v1/polls/{id}/close`: the author or `messages.manage` stop
/// the voting now. Closing a closed poll changes nothing.
async fn close(
    State(state): State<AppState>,
    session: Authenticated,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Poll>> {
    let mut tx = state.db.begin().await?;
    let (space, row) = open(&mut tx, id, session.user_id, Hold::Update).await?;
    ensure_moderator(&space, &row, session.user_id)?;
    space.ensure_open(&mut tx).await?;
    sqlx::query("UPDATE polls SET closed_at = coalesce(closed_at, now()) WHERE id = $1")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    let poll = load(&mut tx, id, session.user_id).await?;
    tx.commit().await?;
    Ok(Json(poll))
}

/// `DELETE /api/v1/polls/{id}`: the author or `messages.manage`. Deleting
/// someone else's poll is recorded in the community audit log. `204`.
async fn remove(
    State(state): State<AppState>,
    session: Authenticated,
    Path(id): Path<Uuid>,
) -> ApiResult<StatusCode> {
    let mut tx = state.db.begin().await?;
    let (space, row) = open(&mut tx, id, session.user_id, Hold::Update).await?;
    ensure_moderator(&space, &row, session.user_id)?;
    space.ensure_open(&mut tx).await?;
    sqlx::query("DELETE FROM polls WHERE id = $1")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    if row.author_id != Some(session.user_id) {
        communities::record(
            &mut tx,
            space.membership.community_id,
            session.user_id,
            "poll.delete",
            Some(id),
        )
        .await?;
    }
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vote_option_is_required_but_nullable() {
        assert!(serde_json::from_str::<Vote>("{}").is_err());
        assert_eq!(
            serde_json::from_str::<Vote>(r#"{"option":null}"#)
                .unwrap()
                .option,
            None
        );
        assert_eq!(
            serde_json::from_str::<Vote>(r#"{"option":2}"#)
                .unwrap()
                .option,
            Some(2)
        );
    }
}
