//! Notifications (Backend 06): each account's list of things that need its
//! attention, delivered live as `notification.created`. Only mentions so
//! far: `@username` in a message notifies that member, if they can view the
//! channel. Notifications older than 90 days are deleted.

use std::time::Duration;

use axum::{
    Router,
    extract::State,
    http::StatusCode,
    routing::{get, post, put},
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::{PgConnection, PgPool};
use time::OffsetDateTime;
use uuid::Uuid;

use crate::{
    AppState,
    api::{ApiError, ApiResult, Json, Page, PageQuery, Path, Query},
    auth::Authenticated,
    permissions,
};

/// Most members one message can notify.
const MAX_MENTIONS: usize = 20;
/// Longest title and body excerpt, in characters.
const MAX_TEXT: usize = 200;
/// Longest snooze.
const MAX_SNOOZE: time::Duration = time::Duration::days(30);
/// Most ids per mark-read call.
const MAX_IDS: usize = 100;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/v1/notifications", get(list))
        .route("/api/v1/notifications/read", post(mark_read))
        .route("/api/v1/notifications/{id}/snooze", put(snooze))
}

/// `AppNotification` in `app/src/types/models.ts`.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Notification {
    id: Uuid,
    kind: String,
    title: String,
    body: String,
    #[serde(with = "time::serde::rfc3339")]
    created_at: OffsetDateTime,
    read: bool,
    #[serde(with = "time::serde::rfc3339::option")]
    snoozed_until: Option<OffsetDateTime>,
    target: Target,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Target {
    #[serde(skip_serializing_if = "Option::is_none")]
    channel_id: Option<Uuid>,
    #[serde(skip_serializing_if = "Option::is_none")]
    message_id: Option<Uuid>,
    #[serde(skip_serializing_if = "Option::is_none")]
    event_id: Option<Uuid>,
    #[serde(skip_serializing_if = "Option::is_none")]
    task_id: Option<Uuid>,
    /// The event occurrence the notification is about.
    #[serde(
        skip_serializing_if = "Option::is_none",
        with = "time::serde::rfc3339::option"
    )]
    occurrence: Option<OffsetDateTime>,
}

type Row = (
    Uuid,
    String,
    String,
    String,
    OffsetDateTime,
    bool,
    Option<OffsetDateTime>,
    Option<Uuid>,
    Option<Uuid>,
    Option<Uuid>,
    Option<OffsetDateTime>,
    Option<Uuid>,
);

macro_rules! columns {
    () => {
        "id, kind, title, body, created_at, read_at IS NOT NULL, snoozed_until, channel_id, message_id,
         event_id, event_occurrence, task_id"
    };
}

impl From<Row> for Notification {
    fn from(row: Row) -> Self {
        let (
            id,
            kind,
            title,
            body,
            created_at,
            read,
            snoozed_until,
            channel_id,
            message_id,
            event_id,
            occurrence,
            task_id,
        ) = row;
        Notification {
            id,
            kind,
            title,
            body,
            created_at,
            read,
            snoozed_until,
            target: Target {
                channel_id,
                message_id,
                event_id,
                occurrence,
                task_id,
            },
        }
    }
}

/// The usernames `@mentioned` in `body`, as clients highlight them: `@`
/// at the start or after whitespace, then letters, digits and `_`; matched
/// case-insensitively. Distinct, in order, at most `MAX_MENTIONS`.
pub(crate) fn mentioned(body: &str) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    let mut previous: Option<char> = None;
    let mut chars = body.char_indices().peekable();
    while let Some((start, c)) = chars.next() {
        let after_space = previous.is_none_or(char::is_whitespace);
        previous = Some(c);
        if c != '@' || !after_space {
            continue;
        }
        let from = start + 1;
        let mut to = from;
        while let Some(&(at, next)) = chars.peek() {
            if !(next.is_ascii_alphanumeric() || next == '_') {
                break;
            }
            to = at + next.len_utf8();
            previous = Some(next);
            chars.next();
        }
        let name = body[from..to].to_ascii_lowercase();
        if (3..=32).contains(&name.len()) && !names.contains(&name) {
            names.push(name);
            if names.len() == MAX_MENTIONS {
                break;
            }
        }
    }
    names
}

fn truncated(text: &str) -> String {
    text.chars().take(MAX_TEXT).collect()
}

/// Creates a mention notification for each member `@mentioned` in the new
/// message who can view its channel, other than its author. Call inside the
/// sending transaction; deliver the result with `deliver` after committing.
pub(crate) async fn notify_mentions(
    conn: &mut PgConnection,
    community: Uuid,
    channel: Uuid,
    message: Uuid,
    author: Uuid,
    body: &str,
) -> Result<Vec<(Uuid, Notification)>, sqlx::Error> {
    let names = mentioned(body);
    if names.is_empty() {
        return Ok(Vec::new());
    }
    // `channel_viewers` keeps only members who can view the channel.
    let candidates: Vec<Uuid> = sqlx::query_scalar(
        "SELECT id FROM users WHERE lower(username COLLATE \"C\") = ANY($1) AND id <> $2 AND status = 'active'",
    )
    .bind(&names)
    .bind(author)
    .fetch_all(&mut *conn)
    .await?;
    if candidates.is_empty() {
        return Ok(Vec::new());
    }
    let recipients = permissions::channel_viewers(conn, community, channel, &candidates).await?;
    if recipients.is_empty() {
        return Ok(Vec::new());
    }
    let (author_name, channel_name): (String, String) = sqlx::query_as(
        "SELECT u.display_name, c.name FROM users u, channels c WHERE u.id = $1 AND c.id = $2",
    )
    .bind(author)
    .bind(channel)
    .fetch_one(&mut *conn)
    .await?;
    let title = truncated(&format!("{author_name} mentioned you in #{channel_name}"));
    let excerpt = truncated(body);
    let mut notifications = Vec::with_capacity(recipients.len());
    for user in recipients {
        let row: Row = sqlx::query_as(concat!(
            "INSERT INTO notifications (id, user_id, kind, title, body, channel_id, message_id)
             VALUES ($1, $2, 'mention', $3, $4, $5, $6) RETURNING ",
            columns!()
        ))
        .bind(Uuid::now_v7())
        .bind(user)
        .bind(&title)
        .bind(&excerpt)
        .bind(channel)
        .bind(message)
        .fetch_one(&mut *conn)
        .await?;
        notifications.push((user, row.into()));
    }
    Ok(notifications)
}

/// Tells each of `users` that they got a place at an occurrence of event
/// `event` in calendar channel `channel`. Call inside the changing
/// transaction; deliver the result with `deliver` after committing.
pub(crate) async fn notify_event_place(
    conn: &mut PgConnection,
    users: &[Uuid],
    channel: Uuid,
    event: Uuid,
    occurrence: OffsetDateTime,
    event_title: &str,
) -> Result<Vec<(Uuid, Notification)>, sqlx::Error> {
    let title = truncated(&format!("You're going: {event_title}"));
    let body = "A place opened up and you moved off the waitlist.";
    let mut notifications = Vec::with_capacity(users.len());
    for user in users {
        let row: Row = sqlx::query_as(concat!(
            "INSERT INTO notifications (id, user_id, kind, title, body, channel_id, event_id,
                 event_occurrence)
             VALUES ($1, $2, 'event', $3, $4, $5, $6, $7) RETURNING ",
            columns!()
        ))
        .bind(Uuid::now_v7())
        .bind(user)
        .bind(&title)
        .bind(body)
        .bind(channel)
        .bind(event)
        .bind(occurrence)
        .fetch_one(&mut *conn)
        .await?;
        notifications.push((*user, row.into()));
    }
    Ok(notifications)
}

/// Tells `assignee` that `assigner` gave them task `task` in list channel
/// `channel`. Call inside the changing transaction; deliver the result with
/// `deliver` after committing.
pub(crate) async fn notify_task_assigned(
    conn: &mut PgConnection,
    assignee: Uuid,
    assigner: Uuid,
    channel: Uuid,
    task: Uuid,
    task_title: &str,
) -> Result<(Uuid, Notification), sqlx::Error> {
    let (assigner_name, channel_name): (String, String) = sqlx::query_as(
        "SELECT u.display_name, c.name FROM users u, channels c WHERE u.id = $1 AND c.id = $2",
    )
    .bind(assigner)
    .bind(channel)
    .fetch_one(&mut *conn)
    .await?;
    let title = truncated(&format!(
        "{assigner_name} assigned you a task in #{channel_name}"
    ));
    let row: Row = sqlx::query_as(concat!(
        "INSERT INTO notifications (id, user_id, kind, title, body, channel_id, task_id)
         VALUES ($1, $2, 'task', $3, $4, $5, $6) RETURNING ",
        columns!()
    ))
    .bind(Uuid::now_v7())
    .bind(assignee)
    .bind(&title)
    .bind(truncated(task_title))
    .bind(channel)
    .bind(task)
    .fetch_one(&mut *conn)
    .await?;
    Ok((assignee, row.into()))
}

/// Sends each notification to its recipient's connections.
pub(crate) fn deliver(state: &AppState, notifications: &[(Uuid, Notification)]) {
    for (user, notification) in notifications {
        state.realtime.send(
            &[*user],
            &json!({ "type": "notification.created", "notification": notification }),
        );
    }
}

/// `GET /api/v1/notifications`: the caller's notifications, newest first,
/// snoozed ones included. Notifications from channels the caller cannot
/// view now are left out, since they quote those channels' messages; a page
/// may hold fewer than `limit` items while `nextCursor` says there are more.
async fn list(
    State(state): State<AppState>,
    session: Authenticated,
    Query(page): Query<PageQuery>,
) -> ApiResult<Json<Page<Notification>>> {
    let before = page
        .cursor
        .as_deref()
        .map(|cursor| {
            cursor
                .parse::<Uuid>()
                .map_err(|_| ApiError::validation([("cursor", "Invalid cursor")]))
        })
        .transpose()?;
    let rows: Vec<Row> = sqlx::query_as(concat!(
        "SELECT ",
        columns!(),
        " FROM notifications
          WHERE user_id = $1 AND ($2::uuid IS NULL OR id < $2)
          ORDER BY id DESC LIMIT $3"
    ))
    .bind(session.user_id)
    .bind(before)
    .bind(page.fetch_limit())
    .fetch_all(&state.db)
    .await?;
    let items = rows.into_iter().map(Notification::from).collect();
    // The cursor comes from the rows read, before hiding any.
    let mut page = Page::from_rows(items, &page, |n| n.id.to_string());
    let hidden = hidden_channels(&state, session.user_id, &page.items).await?;
    page.items.retain(|n| {
        n.target
            .channel_id
            .is_none_or(|channel| !hidden.contains(&channel))
    });
    Ok(Json(page))
}

/// Of the channels `items` point to, those `user` cannot view now.
async fn hidden_channels(
    state: &AppState,
    user: Uuid,
    items: &[Notification],
) -> Result<Vec<Uuid>, sqlx::Error> {
    let mut channels: Vec<Uuid> = items.iter().filter_map(|n| n.target.channel_id).collect();
    channels.sort_unstable();
    channels.dedup();
    if channels.is_empty() {
        return Ok(channels);
    }
    let communities: Vec<(Uuid, Uuid)> =
        // Notifications point to community channels only.
        sqlx::query_as(
            "SELECT id, community_id FROM channels WHERE id = ANY($1) AND community_id IS NOT NULL",
        )
            .bind(&channels)
            .fetch_all(&state.db)
            .await?;
    let mut conn = state.db.acquire().await?;
    let mut hidden = Vec::new();
    for (channel, community) in communities {
        if permissions::channel_viewers(&mut conn, community, channel, &[user])
            .await?
            .is_empty()
        {
            hidden.push(channel);
        }
    }
    Ok(hidden)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct MarkRead {
    ids: Vec<Uuid>,
    read: bool,
}

/// `POST /api/v1/notifications/read` `{ ids, read }`: marks the caller's
/// notifications read or unread; other ids are ignored. `204`.
async fn mark_read(
    State(state): State<AppState>,
    session: Authenticated,
    Json(input): Json<MarkRead>,
) -> ApiResult<StatusCode> {
    if input.ids.is_empty() || input.ids.len() > MAX_IDS {
        return Err(ApiError::validation([("ids", "1 to 100 ids")]));
    }
    sqlx::query(
        "UPDATE notifications
         SET read_at = CASE WHEN $3 THEN coalesce(read_at, now()) END
         WHERE user_id = $1 AND id = ANY($2)",
    )
    .bind(session.user_id)
    .bind(&input.ids)
    .bind(input.read)
    .execute(&state.db)
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Snooze {
    #[serde(with = "time::serde::rfc3339::option")]
    until: Option<OffsetDateTime>,
}

/// `PUT /api/v1/notifications/{id}/snooze` `{ until }`: hides the
/// notification until `until` (in the future, at most 30 days ahead), or
/// shows it again with `null`. `204`.
async fn snooze(
    State(state): State<AppState>,
    session: Authenticated,
    Path(id): Path<Uuid>,
    Json(input): Json<Snooze>,
) -> ApiResult<StatusCode> {
    if let Some(until) = input.until {
        let now = OffsetDateTime::now_utc();
        if until <= now || until > now + MAX_SNOOZE {
            return Err(ApiError::validation([(
                "until",
                "Must be in the future, at most 30 days ahead",
            )]));
        }
    }
    let updated =
        sqlx::query("UPDATE notifications SET snoozed_until = $3 WHERE id = $1 AND user_id = $2")
            .bind(id)
            .bind(session.user_id)
            .bind(input.until)
            .execute(&state.db)
            .await?
            .rows_affected();
    if updated == 0 {
        return Err(ApiError::not_found());
    }
    Ok(StatusCode::NO_CONTENT)
}

/// Deletes notifications older than 90 days.
pub async fn purge(db: &PgPool) -> Result<u64, sqlx::Error> {
    Ok(
        sqlx::query("DELETE FROM notifications WHERE created_at < now() - interval '90 days'")
            .execute(db)
            .await?
            .rows_affected(),
    )
}

/// Runs `purge` hourly.
pub async fn run_cleanup(db: PgPool) {
    let mut interval = tokio::time::interval(Duration::from_secs(60 * 60));
    loop {
        interval.tick().await;
        if let Err(error) = purge(&db).await {
            tracing::warn!(%error, "notification cleanup failed");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::mentioned;

    #[test]
    fn mentions_like_clients_highlight_them() {
        assert_eq!(
            mentioned("hi @Kestrel and @raven_7!"),
            ["kestrel", "raven_7"]
        );
        assert_eq!(mentioned("@kestrel @KESTREL @kestrel"), ["kestrel"]);
        assert_eq!(mentioned("line\n@kestrel\t@raven"), ["kestrel", "raven"]);
        // Not after other text, too short or too long for a username.
        assert!(mentioned("mail@kestrel.example x@raven @ab @").is_empty());
        assert!(mentioned(&format!("@{}", "a".repeat(33))).is_empty());
        assert_eq!(mentioned(&format!("@{}", "a".repeat(32))), ["a".repeat(32)]);
        // Unicode around a mention is fine; within a name it ends it.
        assert_eq!(mentioned("é @kestrelé"), ["kestrel"]);
        let many: String = (0..30).map(|n| format!("@user{n:02} ")).collect();
        assert_eq!(mentioned(&many).len(), 20);
    }
}
