//! Calendar events (Backend 08): community events in `calendar` channels and
//! personal events, with optional repetition.
//!
//! Who may do what: whoever can view a calendar channel sees its events;
//! `messages.send` there creates one (the creator hosts it); the host edits
//! and deletes their own, and `events.manage` anyone's. Personal events are
//! seen and changed by their owner alone.
//!
//! Repetition (Weft decision "Backend 08: recurrence, RSVP limits and
//! XP/levels"): every N days, weeks or months, optionally until a time or for
//! a number of occurrences, in the event's IANA time zone. PostgreSQL expands
//! the rule (`muster_event_occurrences` in migration 0029), so its time-zone
//! database decides daylight saving.

use axum::{
    Router,
    extract::State,
    http::{StatusCode, header},
    response::IntoResponse,
    routing::{get, post, put},
};
use serde::{Deserialize, Serialize};
use sqlx::PgConnection;
use std::collections::BTreeMap;
use time::{Duration, OffsetDateTime};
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

/// Channel types that hold events.
const CALENDAR_CHANNELS: &[&str] = &["calendar"];
const MAX_TITLE: usize = 200;
const MAX_DESCRIPTION: usize = 4000;
const MAX_LOCATION: usize = 200;
/// One week.
const MAX_DURATION_MINUTES: i32 = 10_080;
const MAX_INTERVAL: i32 = 99;
const MAX_COUNT: i32 = 1000;
const MAX_PARTICIPANTS: i32 = 10_000;
/// Widest window a listing may ask for.
const MAX_WINDOW_DAYS: i64 = 100;
/// Most occurrences one listing returns; past it, `truncated` is set.
const MAX_OCCURRENCES: i64 = 2000;
/// Most personal events one account may keep.
const MAX_PERSONAL_EVENTS: i64 = 1000;
const FREQUENCIES: &[&str] = &["daily", "weekly", "monthly"];
const RSVP_STATUSES: &[&str] = &["going", "maybe", "declined"];

pub(crate) fn router() -> Router<AppState> {
    Router::new()
        .route("/api/v1/events", get(list).post(create_personal))
        .route("/api/v1/channels/{id}/events", post(create_in_channel))
        .route(
            "/api/v1/events/{id}",
            get(show).patch(update).delete(remove),
        )
        .route("/api/v1/events/{id}/rsvp", put(respond))
        .route("/api/v1/events/{id}/rsvps", get(responses))
        .route(
            "/api/v1/events/{id}/attendance",
            get(attendance).put(mark_attendance),
        )
        .route("/api/v1/events.ics", get(export))
}

/// How an event repeats.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Recurrence {
    /// `daily`, `weekly` or `monthly`.
    frequency: String,
    /// Every this many days, weeks or months; `1` if left out.
    #[serde(default = "one")]
    interval: i32,
    /// Last moment an occurrence may start.
    #[serde(default, with = "time::serde::rfc3339::option")]
    until: Option<OffsetDateTime>,
    /// Number of occurrences, the first included.
    #[serde(default)]
    count: Option<i32>,
}

fn one() -> i32 {
    1
}

/// An event series.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Event {
    id: Uuid,
    /// The calendar channel; `null` for a personal event.
    channel_id: Option<Uuid>,
    community_id: Option<Uuid>,
    /// `null` once the host's account is deleted.
    host_id: Option<Uuid>,
    title: String,
    description: String,
    location: String,
    /// The first occurrence.
    #[serde(with = "time::serde::rfc3339")]
    start: OffsetDateTime,
    duration_minutes: i32,
    /// IANA name, e.g. `America/Chicago`.
    time_zone: String,
    recurrence: Option<Recurrence>,
    participant_limit: Option<i32>,
    #[serde(with = "time::serde::rfc3339")]
    created_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339")]
    updated_at: OffsetDateTime,
}

#[derive(sqlx::FromRow)]
struct Row {
    id: Uuid,
    channel_id: Option<Uuid>,
    community_id: Option<Uuid>,
    host_id: Option<Uuid>,
    title: String,
    description: String,
    location: String,
    starts_at: OffsetDateTime,
    duration_minutes: i32,
    time_zone: String,
    repeat_frequency: Option<String>,
    repeat_interval: i32,
    repeat_until: Option<OffsetDateTime>,
    repeat_count: Option<i32>,
    participant_limit: Option<i32>,
    created_at: OffsetDateTime,
    updated_at: OffsetDateTime,
}

impl From<Row> for Event {
    fn from(row: Row) -> Self {
        let recurrence = row.repeat_frequency.map(|frequency| Recurrence {
            frequency,
            interval: row.repeat_interval,
            until: row.repeat_until,
            count: row.repeat_count,
        });
        Event {
            id: row.id,
            channel_id: row.channel_id,
            community_id: row.community_id,
            host_id: row.host_id,
            title: row.title,
            description: row.description,
            location: row.location,
            start: row.starts_at,
            duration_minutes: row.duration_minutes,
            time_zone: row.time_zone,
            recurrence,
            participant_limit: row.participant_limit,
            created_at: row.created_at,
            updated_at: row.updated_at,
        }
    }
}

macro_rules! event_columns {
    () => {
        "e.id, e.channel_id, ch.community_id, e.host_id, e.title, e.description,
         e.location, e.starts_at, e.duration_minutes, e.time_zone, e.repeat_frequency,
         e.repeat_interval, e.repeat_until, e.repeat_count, e.participant_limit, e.created_at,
         e.updated_at"
    };
}

macro_rules! event_from {
    () => {
        " FROM events e LEFT JOIN channels ch ON ch.id = e.channel_id"
    };
}

/// What a create or update sets, before validation.
struct Fields {
    title: String,
    description: String,
    location: String,
    start: OffsetDateTime,
    duration_minutes: i32,
    time_zone: String,
    recurrence: Option<Recurrence>,
    participant_limit: Option<i32>,
}

impl Fields {
    fn from_row(row: &Row) -> Self {
        Fields {
            title: row.title.clone(),
            description: row.description.clone(),
            location: row.location.clone(),
            start: row.starts_at,
            duration_minutes: row.duration_minutes,
            time_zone: row.time_zone.clone(),
            recurrence: row.repeat_frequency.clone().map(|frequency| Recurrence {
                frequency,
                interval: row.repeat_interval,
                until: row.repeat_until,
                count: row.repeat_count,
            }),
            participant_limit: row.participant_limit,
        }
    }

    /// `400 validation_failed` naming every bad field. The time zone is
    /// checked against PostgreSQL's database; the dates' range only when
    /// `dates` changed, so events stored before it can still be edited.
    async fn validate(mut self, conn: &mut PgConnection, dates: bool) -> ApiResult<Self> {
        self.title = self.title.trim().to_owned();
        self.location = self.location.trim().to_owned();
        let mut problems: Vec<(&str, &str)> = Vec::new();
        if !metadata::single_line_ok(&self.title, MAX_TITLE) {
            problems.push((
                "title",
                "1 to 200 characters on one line, without control characters",
            ));
        }
        if !metadata::multi_line_ok(&self.description, MAX_DESCRIPTION) {
            problems.push((
                "description",
                "At most 4000 characters, without control characters",
            ));
        }
        if !self.location.is_empty() && !metadata::single_line_ok(&self.location, MAX_LOCATION) {
            problems.push((
                "location",
                "At most 200 characters on one line, without control characters",
            ));
        }
        // Far-off dates make listing and export expand occurrences for
        // centuries.
        let in_range = |at: OffsetDateTime| !dates || (1900..2200).contains(&at.year());
        if !in_range(self.start) {
            problems.push(("start", "Between 1900 and 2199"));
        }
        if !(1..=MAX_DURATION_MINUTES).contains(&self.duration_minutes) {
            problems.push(("durationMinutes", "1 to 10080 minutes"));
        }
        if !(1..=MAX_PARTICIPANTS).contains(&self.participant_limit.unwrap_or(1)) {
            problems.push(("participantLimit", "1 to 10000, or null for no limit"));
        }
        if let Some(rule) = &self.recurrence {
            if !FREQUENCIES.contains(&rule.frequency.as_str()) {
                problems.push(("recurrence.frequency", "daily, weekly or monthly"));
            }
            if !(1..=MAX_INTERVAL).contains(&rule.interval) {
                problems.push(("recurrence.interval", "1 to 99"));
            }
            if rule.until.is_some() && rule.count.is_some() {
                problems.push(("recurrence", "Give until or count, not both"));
            }
            if rule.until.is_some_and(|until| until < self.start) {
                problems.push(("recurrence.until", "Not before the start"));
            } else if rule.until.is_some_and(|until| !in_range(until)) {
                problems.push(("recurrence.until", "Between 1900 and 2199"));
            }
            if !(1..=MAX_COUNT).contains(&rule.count.unwrap_or(1)) {
                problems.push(("recurrence.count", "1 to 1000"));
            }
        }
        let zone_ok = self.time_zone.len() <= 64
            && sqlx::query_scalar(
                "SELECT EXISTS (SELECT 1 FROM pg_timezone_names WHERE name = $1)",
            )
            .bind(&self.time_zone)
            .fetch_one(conn)
            .await?;
        if !zone_ok {
            problems.push(("timeZone", "An IANA time zone such as America/Chicago"));
        }
        if problems.is_empty() {
            Ok(self)
        } else {
            Err(ApiError::validation(problems))
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct NewEvent {
    title: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    location: String,
    #[serde(with = "time::serde::rfc3339")]
    start: OffsetDateTime,
    duration_minutes: i32,
    time_zone: String,
    #[serde(default)]
    recurrence: Option<Recurrence>,
    #[serde(default)]
    participant_limit: Option<i32>,
}

impl From<NewEvent> for Fields {
    fn from(input: NewEvent) -> Self {
        Fields {
            title: input.title,
            description: input.description,
            location: input.location,
            start: input.start,
            duration_minutes: input.duration_minutes,
            time_zone: input.time_zone,
            recurrence: input.recurrence,
            participant_limit: input.participant_limit,
        }
    }
}

/// Inserts an event and returns it as stored.
async fn insert(
    conn: &mut PgConnection,
    channel: Option<Uuid>,
    owner: Option<Uuid>,
    host: Uuid,
    fields: &Fields,
) -> ApiResult<Event> {
    let id = Uuid::now_v7();
    let rule = fields.recurrence.as_ref();
    sqlx::query(
        "INSERT INTO events (id, channel_id, owner_id, host_id, title, description, location,
             starts_at, duration_minutes, time_zone, repeat_frequency, repeat_interval,
             repeat_until, repeat_count, participant_limit)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15)",
    )
    .bind(id)
    .bind(channel)
    .bind(owner)
    .bind(host)
    .bind(&fields.title)
    .bind(&fields.description)
    .bind(&fields.location)
    .bind(fields.start)
    .bind(fields.duration_minutes)
    .bind(&fields.time_zone)
    .bind(rule.map(|rule| &rule.frequency))
    .bind(rule.map_or(1, |rule| rule.interval))
    .bind(rule.and_then(|rule| rule.until))
    .bind(rule.and_then(|rule| rule.count))
    .bind(fields.participant_limit)
    .execute(&mut *conn)
    .await?;
    Ok(load(conn, id).await?.into())
}

async fn load(conn: &mut PgConnection, id: Uuid) -> Result<Row, sqlx::Error> {
    sqlx::query_as(concat!(
        "SELECT ",
        event_columns!(),
        event_from!(),
        " WHERE e.id = $1"
    ))
    .bind(id)
    .fetch_one(conn)
    .await
}

/// `POST /api/v1/channels/{id}/events`: `messages.send` in a calendar
/// channel; the caller hosts it. `201`.
async fn create_in_channel(
    State(state): State<AppState>,
    session: Authenticated,
    Path(id): Path<Uuid>,
    Json(input): Json<NewEvent>,
) -> ApiResult<(StatusCode, Json<Event>)> {
    let mut tx = state.db.begin().await?;
    let space = Space::open(
        &mut tx,
        id,
        session.user_id,
        Need::Permission(Permission::MessagesSend),
        CALENDAR_CHANNELS,
    )
    .await?;
    space.ensure_open(&mut tx).await?;
    let fields = Fields::from(input).validate(&mut tx, true).await?;
    let event = insert(&mut tx, Some(id), None, session.user_id, &fields).await?;
    tx.commit().await?;
    Ok((StatusCode::CREATED, Json(event)))
}

/// `POST /api/v1/events`: a personal event, seen by the caller alone. `201`;
/// `409` past 1000 personal events.
async fn create_personal(
    State(state): State<AppState>,
    session: Authenticated,
    Json(input): Json<NewEvent>,
) -> ApiResult<(StatusCode, Json<Event>)> {
    let mut tx = state.db.begin().await?;
    let fields = Fields::from(input).validate(&mut tx, true).await?;
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended('events:' || $1::text, 0))")
        .bind(session.user_id)
        .execute(&mut *tx)
        .await?;
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM events WHERE owner_id = $1")
        .bind(session.user_id)
        .fetch_one(&mut *tx)
        .await?;
    if count >= MAX_PERSONAL_EVENTS {
        return Err(ApiError::conflict("You have 1000 personal events already"));
    }
    let event = insert(
        &mut tx,
        None,
        Some(session.user_id),
        session.user_id,
        &fields,
    )
    .await?;
    tx.commit().await?;
    Ok((StatusCode::CREATED, Json(event)))
}

/// An event opened for a caller, and what they may do with it.
struct Opened {
    row: Row,
    /// The calendar channel, for community events.
    space: Option<Space>,
    /// Whether the caller may change or delete it.
    may_change: bool,
}

/// Opens event `id` for `user`: `404` unless it is their personal event or
/// is in a calendar channel they can view. With `lock`, takes the community
/// lock and then the event row's, as every writer does.
async fn open(conn: &mut PgConnection, id: Uuid, user: Uuid, lock: bool) -> ApiResult<Opened> {
    let (channel, owner): (Option<Uuid>, Option<Uuid>) =
        sqlx::query_as("SELECT channel_id, owner_id FROM events WHERE id = $1")
            .bind(id)
            .fetch_optional(&mut *conn)
            .await?
            .ok_or_else(ApiError::not_found)?;
    let space = match channel {
        Some(channel) => {
            let need = if lock { Need::Active } else { Need::View };
            Some(Space::open(conn, channel, user, need, CALENDAR_CHANNELS).await?)
        }
        None if owner == Some(user) => None,
        None => return Err(ApiError::not_found()),
    };
    if lock {
        sqlx::query("SELECT 1 FROM events WHERE id = $1 FOR UPDATE")
            .bind(id)
            .execute(&mut *conn)
            .await?;
    }
    // Reloaded under the locks: the event may have changed or gone since.
    let row: Row = sqlx::query_as(concat!(
        "SELECT ",
        event_columns!(),
        event_from!(),
        " WHERE e.id = $1"
    ))
    .bind(id)
    .fetch_optional(&mut *conn)
    .await?
    .ok_or_else(ApiError::not_found)?;
    let may_change = match &space {
        Some(space) => row.host_id == Some(user) || space.membership.has(Permission::EventsManage),
        None => true,
    };
    Ok(Opened {
        row,
        space,
        may_change,
    })
}

/// `403` unless the caller may change the event; `409` if its channel is
/// archived.
async fn ensure_changeable(conn: &mut PgConnection, opened: &Opened) -> ApiResult<()> {
    if !opened.may_change {
        return Err(ApiError::forbidden());
    }
    if let Some(space) = &opened.space {
        space.ensure_open(conn).await?;
    }
    Ok(())
}

/// `GET /api/v1/events/{id}`: the series.
async fn show(
    State(state): State<AppState>,
    session: Authenticated,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Event>> {
    let mut tx = state.db.begin().await?;
    let opened = open(&mut tx, id, session.user_id, false).await?;
    tx.commit().await?;
    Ok(Json(opened.row.into()))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct EventChange {
    title: Option<String>,
    description: Option<String>,
    location: Option<String>,
    #[serde(default, with = "time::serde::rfc3339::option")]
    start: Option<OffsetDateTime>,
    duration_minutes: Option<i32>,
    time_zone: Option<String>,
    /// `null` stops it repeating.
    #[serde(default, deserialize_with = "crate::api::double_option")]
    recurrence: Option<Option<Recurrence>>,
    /// `null` removes the limit.
    #[serde(default, deserialize_with = "crate::api::double_option")]
    participant_limit: Option<Option<i32>>,
}

/// `PATCH /api/v1/events/{id}`: the host, `events.manage`, or the owner of
/// a personal event. Fields left out keep their values.
async fn update(
    State(state): State<AppState>,
    session: Authenticated,
    Path(id): Path<Uuid>,
    Json(change): Json<EventChange>,
) -> ApiResult<Json<Event>> {
    let mut tx = state.db.begin().await?;
    let opened = open(&mut tx, id, session.user_id, true).await?;
    ensure_changeable(&mut tx, &opened).await?;
    let mut fields = Fields::from_row(&opened.row);
    // Clearing the recurrence (`null`) sets no date, so it is not checked.
    let dates = change.start.is_some() || matches!(change.recurrence, Some(Some(_)));
    if let Some(title) = change.title {
        fields.title = title;
    }
    if let Some(description) = change.description {
        fields.description = description;
    }
    if let Some(location) = change.location {
        fields.location = location;
    }
    if let Some(start) = change.start {
        fields.start = start;
    }
    if let Some(duration) = change.duration_minutes {
        fields.duration_minutes = duration;
    }
    if let Some(zone) = change.time_zone {
        fields.time_zone = zone;
    }
    if let Some(recurrence) = change.recurrence {
        fields.recurrence = recurrence;
    }
    if let Some(limit) = change.participant_limit {
        fields.participant_limit = limit;
    }
    let fields = fields.validate(&mut tx, dates).await?;
    let before = places(&mut tx, id, opened.row.participant_limit, None).await?;
    let rule = fields.recurrence.as_ref();
    sqlx::query(
        "UPDATE events SET title = $2, description = $3, location = $4, starts_at = $5,
             duration_minutes = $6, time_zone = $7, repeat_frequency = $8,
             repeat_interval = $9, repeat_until = $10, repeat_count = $11,
             participant_limit = $12, updated_at = now()
         WHERE id = $1",
    )
    .bind(id)
    .bind(&fields.title)
    .bind(&fields.description)
    .bind(&fields.location)
    .bind(fields.start)
    .bind(fields.duration_minutes)
    .bind(&fields.time_zone)
    .bind(rule.map(|rule| &rule.frequency))
    .bind(rule.map_or(1, |rule| rule.interval))
    .bind(rule.and_then(|rule| rule.until))
    .bind(rule.and_then(|rule| rule.count))
    .bind(fields.participant_limit)
    .execute(&mut *tx)
    .await?;
    // Answers to occurrences the new schedule no longer has are dropped.
    sqlx::query(
        "DELETE FROM event_rsvps r USING events e
         WHERE r.event_id = e.id AND e.id = $1
           AND NOT EXISTS (
               SELECT 1 FROM muster_event_occurrences(e.starts_at, e.time_zone,
                   e.repeat_frequency, e.repeat_interval, e.repeat_until, e.repeat_count,
                   e.duration_minutes, r.occurrence, r.occurrence + interval '1 microsecond') o
               WHERE o = r.occurrence)",
    )
    .bind(id)
    .execute(&mut *tx)
    .await?;
    let after = places(&mut tx, id, fields.participant_limit, None).await?;
    let sent = notify_promoted(&mut tx, &opened.row, &fields.title, &before, &after, None).await?;
    let event = load(&mut tx, id).await?.into();
    tx.commit().await?;
    notifications::deliver(&state, &sent);
    Ok(Json(event))
}

/// `DELETE /api/v1/events/{id}`: as for changes. Deleting someone else's
/// event is recorded in the community audit log. `204`.
async fn remove(
    State(state): State<AppState>,
    session: Authenticated,
    Path(id): Path<Uuid>,
) -> ApiResult<StatusCode> {
    let mut tx = state.db.begin().await?;
    let opened = open(&mut tx, id, session.user_id, true).await?;
    ensure_changeable(&mut tx, &opened).await?;
    sqlx::query("DELETE FROM events WHERE id = $1")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    if let (Some(community), true) = (
        opened.row.community_id,
        opened.row.host_id != Some(session.user_id),
    ) {
        communities::record(
            &mut tx,
            community,
            session.user_id,
            "event.delete",
            Some(id),
        )
        .await?;
    }
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Window {
    #[serde(with = "time::serde::rfc3339")]
    from: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339")]
    to: OffsetDateTime,
    /// Only this calendar channel's events.
    channel: Option<Uuid>,
}

/// One occurrence of an event series.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Occurrence {
    #[serde(flatten)]
    event: Event,
    #[serde(with = "time::serde::rfc3339")]
    occurrence_start: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339")]
    occurrence_end: OffsetDateTime,
    /// Members with a place (at most the participant limit).
    going_count: i64,
    maybe_count: i64,
    /// Members who answered `going` past the limit.
    waitlist_count: i64,
    #[serde(flatten)]
    mine: MyRsvp,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Occurrences {
    items: Vec<Occurrence>,
    /// More than 2000 occurrences fell in the window; ask for a narrower one.
    truncated: bool,
}

#[derive(sqlx::FromRow)]
struct OccurrenceRow {
    #[sqlx(flatten)]
    event: Row,
    occurrence: OffsetDateTime,
    going: i64,
    maybe: i64,
    my_status: Option<String>,
    /// The caller's place in line among `going` answers, from 1.
    my_place: Option<i64>,
}

/// `GET /api/v1/events?from&to[&channel]`: occurrences overlapping
/// `[from, to)` (at most 100 days apart), in start order: from every
/// calendar channel the caller can view and their personal events, or from
/// one calendar channel.
async fn list(
    State(state): State<AppState>,
    session: Authenticated,
    Query(window): Query<Window>,
) -> ApiResult<Json<Occurrences>> {
    if window.to <= window.from || window.to - window.from > Duration::days(MAX_WINDOW_DAYS) {
        return Err(ApiError::validation([(
            "to",
            "After from, and at most 100 days later",
        )]));
    }
    let mut tx = state.db.begin().await?;
    let (channels, personal) = match window.channel {
        Some(channel) => {
            Space::open(
                &mut tx,
                channel,
                session.user_id,
                Need::View,
                CALENDAR_CHANNELS,
            )
            .await?;
            (vec![channel], None)
        }
        None => (
            permissions::visible_channels(&mut tx, session.user_id, "calendar").await?,
            Some(session.user_id),
        ),
    };
    let mut rows: Vec<OccurrenceRow> = sqlx::query_as(concat!(
        "SELECT ",
        event_columns!(),
        ", o AS occurrence, n.going, n.maybe, me.status AS my_status, me.place AS my_place",
        event_from!(),
        " CROSS JOIN LATERAL muster_event_occurrences(e.starts_at, e.time_zone,
             e.repeat_frequency, e.repeat_interval, e.repeat_until, e.repeat_count,
             e.duration_minutes, $3, $4) AS o
         CROSS JOIN LATERAL (
             SELECT count(*) FILTER (WHERE r.status = 'going') AS going,
                    count(*) FILTER (WHERE r.status = 'maybe') AS maybe
             FROM event_rsvps r WHERE r.event_id = e.id AND r.occurrence = o) n
         LEFT JOIN LATERAL (
             SELECT r.status, (
                 SELECT count(*) FROM event_rsvps q
                 WHERE q.event_id = e.id AND q.occurrence = o AND q.status = 'going'
                   AND (q.going_since, q.user_id) <= (r.going_since, r.user_id)) AS place
             FROM event_rsvps r
             WHERE r.event_id = e.id AND r.occurrence = o AND r.user_id = $6) me ON true
         WHERE (e.channel_id = ANY($1) OR e.owner_id = $2)
           AND e.starts_at < $4
         ORDER BY o, e.id
         LIMIT $5"
    ))
    .bind(&channels)
    .bind(personal)
    .bind(window.from)
    .bind(window.to)
    .bind(MAX_OCCURRENCES + 1)
    .bind(session.user_id)
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;
    let truncated = rows.len() as i64 > MAX_OCCURRENCES;
    rows.truncate(MAX_OCCURRENCES as usize);
    let items = rows
        .into_iter()
        .map(|row| {
            let length = Duration::minutes(row.event.duration_minutes.into());
            let limit = row.event.participant_limit;
            let going_count = limit.map_or(row.going, |limit| row.going.min(limit.into()));
            Occurrence {
                occurrence_start: row.occurrence,
                occurrence_end: row.occurrence + length,
                going_count,
                maybe_count: row.maybe,
                waitlist_count: row.going - going_count,
                mine: MyRsvp::new(row.my_status, row.my_place, limit),
                event: row.event.into(),
            }
        })
        .collect();
    Ok(Json(Occurrences { items, truncated }))
}

/// The caller's answer for one occurrence.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct MyRsvp {
    /// `going`, `waitlisted`, `maybe`, `declined`, or `null`.
    my_rsvp: Option<&'static str>,
    /// On the waitlist: 1 for next in line.
    my_waitlist_position: Option<i64>,
}

impl MyRsvp {
    /// From a stored answer and, for `going`, its place in line (from 1).
    fn new(status: Option<String>, place: Option<i64>, limit: Option<i32>) -> Self {
        let (my_rsvp, my_waitlist_position) = match status.as_deref() {
            Some("going") => {
                let place = place.unwrap_or(1);
                match limit.map(i64::from) {
                    Some(limit) if place > limit => (Some("waitlisted"), Some(place - limit)),
                    _ => (Some("going"), None),
                }
            }
            Some("maybe") => (Some("maybe"), None),
            Some("declined") => (Some("declined"), None),
            _ => (None, None),
        };
        MyRsvp {
            my_rsvp,
            my_waitlist_position,
        }
    }
}

/// For each occurrence of `event` that has not ended (or only `occurrence`),
/// the members with a place: the first `limit` `going` answers in line.
async fn places(
    conn: &mut PgConnection,
    event: Uuid,
    limit: Option<i32>,
    occurrence: Option<OffsetDateTime>,
) -> Result<BTreeMap<OffsetDateTime, Vec<Uuid>>, sqlx::Error> {
    let rows: Vec<(OffsetDateTime, Uuid)> = sqlx::query_as(
        "SELECT r.occurrence, r.user_id FROM event_rsvps r JOIN events e ON e.id = r.event_id
         WHERE r.event_id = $1 AND r.status = 'going'
           AND r.occurrence + make_interval(mins => e.duration_minutes) > now()
           AND ($2::timestamptz IS NULL OR r.occurrence = $2)
         ORDER BY r.occurrence, r.going_since, r.user_id",
    )
    .bind(event)
    .bind(occurrence)
    .fetch_all(conn)
    .await?;
    let mut places: BTreeMap<OffsetDateTime, Vec<Uuid>> = BTreeMap::new();
    for (at, user) in rows {
        let line = places.entry(at).or_default();
        if limit.is_none_or(|limit| line.len() < limit as usize) {
            line.push(user);
        }
    }
    Ok(places)
}

/// Notifies members who have a place `after` a change but did not `before`,
/// other than `actor`, who can view the calendar. Community events only.
async fn notify_promoted(
    conn: &mut PgConnection,
    row: &Row,
    title: &str,
    before: &BTreeMap<OffsetDateTime, Vec<Uuid>>,
    after: &BTreeMap<OffsetDateTime, Vec<Uuid>>,
    actor: Option<Uuid>,
) -> Result<Vec<(Uuid, notifications::Notification)>, sqlx::Error> {
    let (Some(channel), Some(community)) = (row.channel_id, row.community_id) else {
        return Ok(Vec::new());
    };
    let promoted: Vec<(OffsetDateTime, Vec<Uuid>)> = after
        .iter()
        .map(|(at, users)| {
            let had = before.get(at);
            let users = users
                .iter()
                .copied()
                .filter(|user| Some(*user) != actor && had.is_none_or(|had| !had.contains(user)))
                .collect();
            (*at, users)
        })
        .collect();
    // Only those who can still see the calendar: the note names the event.
    // One check for everyone promoted, at any occurrence.
    let mut everyone: Vec<Uuid> = promoted
        .iter()
        .flat_map(|(_, users)| users.clone())
        .collect();
    everyone.sort_unstable();
    everyone.dedup();
    if everyone.is_empty() {
        return Ok(Vec::new());
    }
    let viewers = permissions::channel_viewers(conn, community, channel, &everyone).await?;
    let mut sent = Vec::new();
    // One note per member per change, at the earliest occurrence they were
    // promoted at (`promoted` is in time order), not one per occurrence.
    let mut told = std::collections::HashSet::new();
    for (at, mut users) in promoted {
        users.retain(|user| viewers.contains(user) && told.insert(*user));
        if !users.is_empty() {
            sent.extend(
                notifications::notify_event_place(conn, &users, channel, row.id, at, title).await?,
            );
        }
    }
    Ok(sent)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Respond {
    #[serde(with = "time::serde::rfc3339")]
    occurrence: OffsetDateTime,
    /// `going`, `maybe`, `declined`, or `null` to withdraw. Required.
    #[serde(deserialize_with = "crate::api::nullable")]
    status: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct RsvpResult {
    #[serde(with = "time::serde::rfc3339")]
    occurrence: OffsetDateTime,
    #[serde(flatten)]
    mine: MyRsvp,
}

/// `409` for personal events, which take no answers.
fn community_only(opened: &Opened) -> ApiResult<&Space> {
    opened
        .space
        .as_ref()
        .ok_or_else(|| ApiError::conflict("Personal events take no RSVPs or attendance"))
}

/// `400` unless `at` is an occurrence of event `id`.
async fn ensure_occurrence(conn: &mut PgConnection, id: Uuid, at: OffsetDateTime) -> ApiResult<()> {
    let is_occurrence: bool = sqlx::query_scalar(
        "SELECT EXISTS (
             SELECT 1 FROM events e, muster_event_occurrences(e.starts_at, e.time_zone,
                 e.repeat_frequency, e.repeat_interval, e.repeat_until, e.repeat_count,
                 e.duration_minutes, $2, $2 + interval '1 microsecond') o
             WHERE e.id = $1 AND o = $2)",
    )
    .bind(id)
    .bind(at)
    .fetch_one(conn)
    .await?;
    if is_occurrence {
        Ok(())
    } else {
        Err(ApiError::validation([(
            "occurrence",
            "Not an occurrence of this event",
        )]))
    }
}

/// `PUT /api/v1/events/{id}/rsvp` `{ occurrence, status }`: members who can
/// view the calendar answer for one occurrence that has not ended. Past the
/// participant limit, `going` joins the waitlist; when a place frees up, the
/// next in line gets it and a notification.
async fn respond(
    State(state): State<AppState>,
    session: Authenticated,
    Path(id): Path<Uuid>,
    Json(input): Json<Respond>,
) -> ApiResult<Json<RsvpResult>> {
    if input
        .status
        .as_deref()
        .is_some_and(|status| !RSVP_STATUSES.contains(&status))
    {
        return Err(ApiError::validation([(
            "status",
            "going, maybe, declined, or null",
        )]));
    }
    let mut tx = state.db.begin().await?;
    let opened = open(&mut tx, id, session.user_id, true).await?;
    community_only(&opened)?.ensure_open(&mut tx).await?;
    let row = &opened.row;
    let at = input.occurrence;
    ensure_occurrence(&mut tx, id, at).await?;
    if at + Duration::minutes(row.duration_minutes.into()) <= OffsetDateTime::now_utc() {
        return Err(ApiError::conflict("This occurrence is over"));
    }
    let before = places(&mut tx, id, row.participant_limit, Some(at)).await?;
    match input.status.as_deref() {
        None => {
            sqlx::query(
                "DELETE FROM event_rsvps WHERE event_id = $1 AND occurrence = $2 AND user_id = $3",
            )
            .bind(id)
            .bind(at)
            .bind(session.user_id)
            .execute(&mut *tx)
            .await?;
        }
        Some(status) => {
            // Choosing `going` again keeps one's place in line. The place is
            // taken when written, under the event lock, not when the
            // transaction began, so answers that waited for the lock queue in
            // the order they got it.
            sqlx::query(
                "INSERT INTO event_rsvps (event_id, occurrence, user_id, status, going_since)
                 VALUES ($1, $2, $3, $4, CASE WHEN $4 = 'going' THEN clock_timestamp() END)
                 ON CONFLICT (event_id, occurrence, user_id) DO UPDATE
                 SET status = EXCLUDED.status, updated_at = now(),
                     going_since = CASE
                         WHEN EXCLUDED.status <> 'going' THEN NULL
                         ELSE coalesce(event_rsvps.going_since, clock_timestamp())
                     END",
            )
            .bind(id)
            .bind(at)
            .bind(session.user_id)
            .bind(status)
            .execute(&mut *tx)
            .await?;
        }
    }
    let after = places(&mut tx, id, row.participant_limit, Some(at)).await?;
    let sent = notify_promoted(
        &mut tx,
        row,
        &row.title,
        &before,
        &after,
        Some(session.user_id),
    )
    .await?;
    let (status, place): (Option<String>, Option<i64>) = sqlx::query_as(
        "SELECT r.status, (
             SELECT count(*) FROM event_rsvps q
             WHERE q.event_id = r.event_id AND q.occurrence = r.occurrence AND q.status = 'going'
               AND (q.going_since, q.user_id) <= (r.going_since, r.user_id))
         FROM (SELECT 1) one
         LEFT JOIN event_rsvps r ON r.event_id = $1 AND r.occurrence = $2 AND r.user_id = $3",
    )
    .bind(id)
    .bind(at)
    .bind(session.user_id)
    .fetch_one(&mut *tx)
    .await?;
    tx.commit().await?;
    notifications::deliver(&state, &sent);
    Ok(Json(RsvpResult {
        occurrence: at,
        mine: MyRsvp::new(status, place, row.participant_limit),
    }))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct OccurrenceQuery {
    #[serde(with = "time::serde::rfc3339")]
    occurrence: OffsetDateTime,
}

/// Who answered what for one occurrence; account ids in line order.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Responses {
    #[serde(with = "time::serde::rfc3339")]
    occurrence: OffsetDateTime,
    going: Vec<Uuid>,
    waitlist: Vec<Uuid>,
    maybe: Vec<Uuid>,
    declined: Vec<Uuid>,
}

/// `GET /api/v1/events/{id}/rsvps?occurrence`: whoever can view the
/// calendar sees the roster.
async fn responses(
    State(state): State<AppState>,
    session: Authenticated,
    Path(id): Path<Uuid>,
    Query(query): Query<OccurrenceQuery>,
) -> ApiResult<Json<Responses>> {
    let mut tx = state.db.begin().await?;
    let opened = open(&mut tx, id, session.user_id, false).await?;
    community_only(&opened)?;
    let rows: Vec<(String, Uuid)> = sqlx::query_as(
        "SELECT status, user_id FROM event_rsvps WHERE event_id = $1 AND occurrence = $2
         ORDER BY going_since, updated_at, user_id",
    )
    .bind(id)
    .bind(query.occurrence)
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;
    let limit = opened
        .row
        .participant_limit
        .map_or(usize::MAX, |limit| limit as usize);
    let mut result = Responses {
        occurrence: query.occurrence,
        going: Vec::new(),
        waitlist: Vec::new(),
        maybe: Vec::new(),
        declined: Vec::new(),
    };
    for (status, user) in rows {
        match status.as_str() {
            "going" if result.going.len() < limit => result.going.push(user),
            "going" => result.waitlist.push(user),
            "maybe" => result.maybe.push(user),
            _ => result.declined.push(user),
        }
    }
    Ok(Json(result))
}

/// Most events one export may hold.
const MAX_EXPORT: usize = 100;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ExportQuery {
    /// Comma-separated event ids.
    ids: String,
}

/// The zones events `ids` use, each with its offset changes from a day
/// before its first event to ten years after its last start, found from
/// PostgreSQL's time-zone database: a daily scan finds the days an offset
/// changes, a 15-minute scan of that day the moment.
async fn export_zones<'a>(
    conn: &mut PgConnection,
    rows: impl Iterator<Item = &'a Row>,
) -> ApiResult<Vec<crate::ics::Zone>> {
    // Each zone's first and last start, from the rows as read.
    let mut starts: BTreeMap<&str, (OffsetDateTime, OffsetDateTime)> = BTreeMap::new();
    for row in rows {
        let span = starts
            .entry(row.time_zone.as_str())
            .or_insert((row.starts_at, row.starts_at));
        span.0 = span.0.min(row.starts_at);
        span.1 = span.1.max(row.starts_at);
    }
    let mut zones = Vec::with_capacity(starts.len());
    for (name, (first, last)) in starts {
        let (from, to): (OffsetDateTime, OffsetDateTime) = sqlx::query_as(
            "SELECT $1::timestamptz - interval '1 day', $2::timestamptz + interval '10 years'",
        )
        .bind(first)
        .bind(last)
        .fetch_one(&mut *conn)
        .await?;
        let (start, offset): (time::PrimitiveDateTime, i32) = sqlx::query_as(
            "SELECT $2 AT TIME ZONE $1,
                    extract(epoch FROM ($2 AT TIME ZONE $1) - ($2 AT TIME ZONE 'UTC'))::int",
        )
        .bind(name)
        .bind(from)
        .fetch_one(&mut *conn)
        .await?;
        let changes: Vec<(time::PrimitiveDateTime, i32, i32)> = sqlx::query_as(
            "WITH days AS (
                 SELECT d, extract(epoch FROM (d AT TIME ZONE $1) - (d AT TIME ZONE 'UTC'))::int AS off
                 FROM generate_series($2::timestamptz, $3::timestamptz, interval '1 day') d),
             changed AS (
                 SELECT d, off, lag(off) OVER (ORDER BY d) AS prev FROM days)
             SELECT (at + make_interval(secs => prev)) AT TIME ZONE 'UTC', prev, off
             FROM changed, LATERAL (
                 SELECT min(s) AS near
                 FROM generate_series(d - interval '1 day', d, interval '15 minutes') s
                 WHERE extract(epoch FROM (s AT TIME ZONE $1) - (s AT TIME ZONE 'UTC'))::int = off
             ) coarse, LATERAL (
                 -- Changes need not fall on the quarter hour: find the second.
                 SELECT min(t) AS at
                 FROM generate_series(near - interval '15 minutes', near, interval '1 second') t
                 WHERE extract(epoch FROM (t AT TIME ZONE $1) - (t AT TIME ZONE 'UTC'))::int = off
             ) moment
             WHERE prev IS NOT NULL AND prev <> off
             ORDER BY d",
        )
        .bind(name)
        .bind(from)
        .bind(to)
        .fetch_all(&mut *conn)
        .await?;
        zones.push(crate::ics::Zone {
            name: name.to_owned(),
            start,
            offset,
            changes,
        });
    }
    Ok(zones)
}

/// `GET /api/v1/events.ics?ids=a,b`: up to 100 events the caller can see,
/// as an iCalendar file (`text/calendar`). `404` if any of them is not
/// theirs to see, so an export cannot probe for hidden events.
async fn export(
    State(state): State<AppState>,
    session: Authenticated,
    Query(query): Query<ExportQuery>,
) -> ApiResult<axum::response::Response> {
    let mut ids: Vec<Uuid> = Vec::new();
    for part in query.ids.split(',') {
        let id = part
            .trim()
            .parse()
            .map_err(|_| ApiError::validation([("ids", "Comma-separated event ids")]))?;
        if !ids.contains(&id) {
            ids.push(id);
        }
    }
    if ids.len() > MAX_EXPORT {
        return Err(ApiError::validation([("ids", "At most 100 events")]));
    }
    let mut tx = state.db.begin().await?;
    let mut rows = Vec::with_capacity(ids.len());
    for id in &ids {
        let opened = open(&mut tx, *id, session.user_id, false).await?;
        // Computed from the row as read, not read again, so a concurrent
        // edit cannot mix two versions of the event in one export.
        let local_start: time::PrimitiveDateTime =
            sqlx::query_scalar("SELECT $1::timestamptz AT TIME ZONE $2")
                .bind(opened.row.starts_at)
                .bind(&opened.row.time_zone)
                .fetch_one(&mut *tx)
                .await?;
        rows.push((opened.row, local_start));
    }
    let zones = export_zones(&mut tx, rows.iter().map(|(row, _)| row)).await?;
    tx.commit().await?;
    let events: Vec<crate::ics::IcsEvent<'_>> = rows
        .iter()
        .map(|(row, local_start)| crate::ics::IcsEvent {
            id: row.id,
            title: &row.title,
            description: &row.description,
            location: &row.location,
            local_start: *local_start,
            time_zone: &row.time_zone,
            duration_minutes: row.duration_minutes,
            frequency: row.repeat_frequency.as_deref(),
            interval: row.repeat_interval,
            until: row.repeat_until,
            count: row.repeat_count,
            updated_at: row.updated_at,
        })
        .collect();
    let body = crate::ics::calendar(&zones, &events, &format!("{}.muster", state.instance_id));
    Ok((
        [
            (header::CONTENT_TYPE, "text/calendar; charset=utf-8"),
            (
                header::CONTENT_DISPOSITION,
                "attachment; filename=\"muster-events.ics\"",
            ),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        ],
        body,
    )
        .into_response())
}

/// Who attended one occurrence, as marked by the host.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Attendance {
    #[serde(with = "time::serde::rfc3339")]
    occurrence: OffsetDateTime,
    /// In the order they were marked.
    user_ids: Vec<Uuid>,
}

/// `GET /api/v1/events/{id}/attendance?occurrence`: whoever can view the
/// calendar.
async fn attendance(
    State(state): State<AppState>,
    session: Authenticated,
    Path(id): Path<Uuid>,
    Query(query): Query<OccurrenceQuery>,
) -> ApiResult<Json<Attendance>> {
    let mut tx = state.db.begin().await?;
    let opened = open(&mut tx, id, session.user_id, false).await?;
    community_only(&opened)?;
    let user_ids = sqlx::query_scalar(
        "SELECT user_id FROM event_attendance WHERE event_id = $1 AND occurrence = $2
         ORDER BY marked_at, user_id",
    )
    .bind(id)
    .bind(query.occurrence)
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(Json(Attendance {
        occurrence: query.occurrence,
        user_ids,
    }))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Attend {
    #[serde(with = "time::serde::rfc3339")]
    occurrence: OffsetDateTime,
    user_id: Uuid,
    attended: bool,
}

/// `PUT /api/v1/events/{id}/attendance` `{ occurrence, userId, attended }`:
/// the host or `events.manage` marks whether a member who can view the
/// calendar attended an occurrence that has started. Marking earns the
/// member attendance XP while levels are on; unmarking takes back what
/// marking earned.
async fn mark_attendance(
    State(state): State<AppState>,
    session: Authenticated,
    Path(id): Path<Uuid>,
    Json(input): Json<Attend>,
) -> ApiResult<StatusCode> {
    let mut tx = state.db.begin().await?;
    let opened = open(&mut tx, id, session.user_id, true).await?;
    let space = community_only(&opened)?;
    ensure_changeable(&mut tx, &opened).await?;
    let at = input.occurrence;
    ensure_occurrence(&mut tx, id, at).await?;
    if at > OffsetDateTime::now_utc() {
        return Err(ApiError::conflict("This occurrence has not started"));
    }
    let community = space.membership.community_id;
    let user = input.user_id;
    if input.attended {
        let viewers =
            permissions::channel_viewers(&mut tx, community, space.channel, &[user]).await?;
        if viewers.is_empty() {
            return Err(ApiError::validation([(
                "userId",
                "Not a member who can view this calendar",
            )]));
        }
        // The event lock orders concurrent marks, so XP is earned once.
        let marked: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM event_attendance
                            WHERE event_id = $1 AND occurrence = $2 AND user_id = $3)",
        )
        .bind(id)
        .bind(at)
        .bind(user)
        .fetch_one(&mut *tx)
        .await?;
        if !marked {
            let xp = communities::levels::award_attendance(&mut tx, community, user).await?;
            sqlx::query(
                "INSERT INTO event_attendance
                     (event_id, occurrence, community_id, user_id, xp, marked_by)
                 VALUES ($1, $2, $3, $4, $5, $6)",
            )
            .bind(id)
            .bind(at)
            .bind(community)
            .bind(user)
            .bind(xp)
            .bind(session.user_id)
            .execute(&mut *tx)
            .await?;
        }
    } else {
        let earned: Option<i32> = sqlx::query_scalar(
            "DELETE FROM event_attendance WHERE event_id = $1 AND occurrence = $2 AND user_id = $3
             RETURNING xp",
        )
        .bind(id)
        .bind(at)
        .bind(user)
        .fetch_optional(&mut *tx)
        .await?;
        if let Some(earned) = earned.filter(|xp| *xp > 0) {
            communities::levels::take_back(&mut tx, community, user, earned.into()).await?;
        }
    }
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recurrence_defaults_interval_to_one() {
        let rule: Recurrence = serde_json::from_str(r#"{"frequency":"weekly"}"#).unwrap();
        assert_eq!(rule.interval, 1);
        assert_eq!(rule.until, None);
        assert_eq!(rule.count, None);
    }

    #[test]
    fn rsvp_status_is_required_but_nullable() {
        let at = r#""occurrence":"2030-01-05T18:00:00Z""#;
        assert!(serde_json::from_str::<Respond>(&format!("{{{at}}}")).is_err());
        let withdraw: Respond =
            serde_json::from_str(&format!(r#"{{{at},"status":null}}"#)).unwrap();
        assert_eq!(withdraw.status, None);
        let going: Respond =
            serde_json::from_str(&format!(r#"{{{at},"status":"going"}}"#)).unwrap();
        assert_eq!(going.status.as_deref(), Some("going"));
    }

    #[test]
    fn recurrence_rejects_unknown_fields() {
        assert!(
            serde_json::from_str::<Recurrence>(r#"{"frequency":"weekly","byDay":"MO"}"#).is_err()
        );
    }
}
