//! Recruitment and membership applications.
//!
//! A community's `recruitment` is `closed` (invite only, invisible to
//! non-members: the default), `application` or `open`. Recruiting
//! communities are listed to every signed-in account with their public
//! metadata and application questions. Under `open` any account may join
//! directly; under `application` accounts answer the questions and members
//! with `applications.review` approve or deny. Banned accounts can neither
//! join nor apply.

use axum::{extract::State, http::StatusCode};
use serde::{Deserialize, Serialize};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};
use uuid::Uuid;

use super::{CommunityDetail, bans, detail, record};
use crate::{
    AppState,
    api::{
        ApiError, ApiResult, Json, Page, PageQuery, Path, Query, contains_pattern, key_cursor,
        parse_key_cursor,
    },
    auth::Authenticated,
    metadata,
    permissions::{self, Need, Permission},
};

/// Recruiting communities published in the instance manifest, largest first.
pub(crate) const MAX_PUBLISHED: i64 = 50;
const MAX_QUESTIONS: usize = 10;
/// Hours after a decision before the same account may apply again.
const REAPPLY_HOURS: i32 = 24;

fn time_cursor(at: OffsetDateTime, id: Uuid) -> String {
    key_cursor(&at.format(&Rfc3339).unwrap_or_default(), id)
}

fn parse_time_cursor(cursor: Option<&str>) -> ApiResult<(Option<OffsetDateTime>, Option<Uuid>)> {
    let Some(cursor) = cursor else {
        return Ok((None, None));
    };
    let (at, id) = parse_key_cursor(cursor)?;
    let at = OffsetDateTime::parse(&at, &Rfc3339)
        .map_err(|_| ApiError::invalid_request("Invalid cursor"))?;
    Ok((Some(at), Some(id)))
}

// ---- Settings ----

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Recruitment {
    recruitment: String,
    #[serde(default)]
    application_questions: Vec<String>,
}

/// `PUT /api/v1/communities/{id}/recruitment`: needs `community.manage`.
pub(super) async fn update(
    State(state): State<AppState>,
    user: Authenticated,
    Path(id): Path<Uuid>,
    Json(mut input): Json<Recruitment>,
) -> ApiResult<Json<Recruitment>> {
    input.application_questions = input
        .application_questions
        .iter()
        .map(|question| question.trim().to_owned())
        .collect();
    let mut problems = Vec::new();
    if input.recruitment != "closed" && !metadata::RECRUITING.contains(&input.recruitment.as_str())
    {
        problems.push(("recruitment", "Must be closed, application or open"));
    }
    if input.application_questions.len() > MAX_QUESTIONS
        || !input
            .application_questions
            .iter()
            .all(|question| metadata::single_line_ok(question, 200))
    {
        problems.push((
            "applicationQuestions",
            "At most 10 questions of 1 to 200 characters",
        ));
    }
    if !problems.is_empty() {
        return Err(ApiError::validation(problems));
    }
    let mut tx = state.db.begin().await?;
    permissions::check(
        &mut tx,
        id,
        user.user_id,
        Need::Permission(Permission::CommunityManage),
    )
    .await?;
    sqlx::query(
        "UPDATE communities SET recruitment = $2, application_questions = $3, updated_at = now()
         WHERE id = $1",
    )
    .bind(id)
    .bind(&input.recruitment)
    .bind(&input.application_questions)
    .execute(&mut *tx)
    .await?;
    record(&mut tx, id, user.user_id, "recruitment.update", None).await?;
    tx.commit().await?;
    Ok(Json(input))
}

// ---- Publishing ----

/// A recruiting community as the instance manifest publishes it to
/// discovery indexers: public, aggregate facts only, never members or
/// content.
#[derive(Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Published {
    id: Uuid,
    name: String,
    tag: String,
    description: String,
    recruitment: String,
    member_count: Option<i64>,
    /// Games of the community's game groups, at most 10.
    games: Vec<String>,
    #[serde(with = "time::serde::rfc3339")]
    created_at: OffsetDateTime,
}

/// The instance's recruiting, active communities. Member counts follow the
/// instance's `showMemberCount` opt-in: with it, largest first; without it,
/// counts are omitted and the order (oldest first) says nothing about size.
pub(crate) async fn published(
    db: &sqlx::PgPool,
    show_member_count: bool,
) -> Result<Vec<Published>, sqlx::Error> {
    sqlx::query_as(
        "SELECT c.id, c.name, c.tag, c.description, c.recruitment, c.created_at,
                CASE WHEN $2 THEN m.count END AS member_count,
                array(SELECT DISTINCT g.game FROM community_groups g
                      WHERE g.community_id = c.id AND g.game IS NOT NULL
                      ORDER BY g.game LIMIT 10) AS games
         FROM communities c
         CROSS JOIN LATERAL (SELECT count(*) FROM community_members cm
                             WHERE cm.community_id = c.id) m
         WHERE c.status = 'active' AND c.deleting_at IS NULL AND c.recruitment <> 'closed'
         ORDER BY CASE WHEN $2 THEN m.count END DESC, c.created_at, c.id
         LIMIT $1",
    )
    .bind(MAX_PUBLISHED)
    .bind(show_member_count)
    .fetch_all(db)
    .await
}

// ---- Discovery ----

macro_rules! listing_columns {
    () => {
        "c.id, c.name, c.tag, c.description, c.recruitment, c.application_questions,
         lower(c.name) AS sort_key,
         (SELECT count(*) FROM community_members m WHERE m.community_id = c.id) AS member_count"
    };
}

/// A recruiting community as any signed-in account sees it.
#[derive(Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub(super) struct Listing {
    id: Uuid,
    name: String,
    tag: String,
    description: String,
    recruitment: String,
    application_questions: Vec<String>,
    member_count: i64,
    #[serde(skip)]
    sort_key: String,
}

#[derive(Deserialize)]
pub(super) struct Search {
    q: Option<String>,
}

/// `GET /api/v1/communities/discover`: recruiting communities by name.
pub(super) async fn discover(
    State(state): State<AppState>,
    _: Authenticated,
    Query(search): Query<Search>,
    Query(page): Query<PageQuery>,
) -> ApiResult<Json<Page<Listing>>> {
    let q = search.q.as_deref().map(str::trim).filter(|q| !q.is_empty());
    if q.is_some_and(|q| q.chars().count() > 100) {
        return Err(ApiError::validation([(
            "q",
            "Must be at most 100 characters",
        )]));
    }
    let pattern = q.map(contains_pattern);
    let (after_key, after_id) = page
        .cursor
        .as_deref()
        .map(parse_key_cursor)
        .transpose()?
        .unzip();
    let rows: Vec<Listing> = sqlx::query_as(concat!(
        "SELECT ",
        listing_columns!(),
        " FROM communities c
         WHERE c.recruitment <> 'closed' AND c.status = 'active' AND c.deleting_at IS NULL
           AND ($1::text IS NULL OR c.name ILIKE $1 OR c.description ILIKE $1)
           AND ($2::text IS NULL OR (lower(c.name), c.id) > ($2, $3::uuid))
         ORDER BY lower(c.name), c.id
         LIMIT $4"
    ))
    .bind(pattern)
    .bind(after_key)
    .bind(after_id)
    .bind(page.fetch_limit())
    .fetch_all(&state.db)
    .await?;
    Ok(Json(Page::from_rows(rows, &page, |listing| {
        key_cursor(&listing.sort_key, listing.id)
    })))
}

/// `GET /api/v1/communities/discover/{id}`: `404` unless recruiting.
pub(super) async fn discover_one(
    State(state): State<AppState>,
    _: Authenticated,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Listing>> {
    let listing = sqlx::query_as(concat!(
        "SELECT ",
        listing_columns!(),
        " FROM communities c
         WHERE c.id = $1 AND c.recruitment <> 'closed' AND c.status = 'active' AND c.deleting_at IS NULL"
    ))
    .bind(id)
    .fetch_optional(&state.db)
    .await?
    .ok_or_else(ApiError::not_found)?;
    Ok(Json(listing))
}

// ---- Applying ----

macro_rules! application_columns {
    () => {
        "a.id, a.community_id, a.user_id, u.username, u.display_name, a.questions, a.answers,
         a.status, a.created_at, a.decided_at"
    };
}

#[derive(Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub(super) struct Application {
    id: Uuid,
    community_id: Uuid,
    user_id: Uuid,
    username: String,
    display_name: String,
    questions: Vec<String>,
    answers: Vec<String>,
    /// `pending`, `approved`, `denied` or `withdrawn`.
    status: String,
    #[serde(with = "time::serde::rfc3339")]
    created_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339::option")]
    decided_at: Option<OffsetDateTime>,
}

#[derive(Deserialize)]
pub(super) struct Apply {
    #[serde(default)]
    answers: Vec<String>,
}

/// What applying produced.
#[derive(Serialize)]
#[serde(rename_all = "camelCase", tag = "outcome")]
pub(super) enum Applied {
    /// `open` recruitment: the account is now a member.
    Joined { community: CommunityDetail },
    /// `application` recruitment: waiting for review.
    Applied { application: Application },
}

/// `POST /api/v1/communities/{id}/apply`: joins an `open` community, or
/// applies to an `application` one. Non-recruiting communities are `404`.
pub(super) async fn apply(
    State(state): State<AppState>,
    user: Authenticated,
    Path(id): Path<Uuid>,
    Json(input): Json<Apply>,
) -> ApiResult<(StatusCode, Json<Applied>)> {
    let user = user.person()?;
    let mut tx = state.db.begin().await?;
    let recruiting: Option<(String, Vec<String>)> = sqlx::query_as(
        "SELECT recruitment, application_questions FROM communities
         WHERE id = $1 AND status = 'active' AND deleting_at IS NULL AND recruitment <> 'closed'
         FOR UPDATE",
    )
    .bind(id)
    .fetch_optional(&mut *tx)
    .await?;
    let (recruitment, questions) = recruiting.ok_or_else(ApiError::not_found)?;
    if bans::is_banned(&mut tx, id, user.user_id).await? {
        return Err(bans::banned());
    }
    let member: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM community_members WHERE community_id = $1 AND user_id = $2)",
    )
    .bind(id)
    .bind(user.user_id)
    .fetch_one(&mut *tx)
    .await?;
    if member {
        return Err(ApiError::conflict("Already a member of this community"));
    }

    if recruitment == "open" {
        sqlx::query("INSERT INTO community_members (community_id, user_id) VALUES ($1, $2)")
            .bind(id)
            .bind(user.user_id)
            .execute(&mut *tx)
            .await?;
        record(&mut tx, id, user.user_id, "member.join", None).await?;
        crate::webhooks::outbox::member(
            &mut tx,
            state.instance_id,
            id,
            user.user_id,
            "member.joined",
            ("via", "open"),
        )
        .await?;
        let membership = permissions::check(&mut tx, id, user.user_id, Need::View).await?;
        let community = detail(&mut tx, &membership).await?;
        tx.commit().await?;
        return Ok((StatusCode::OK, Json(Applied::Joined { community })));
    }

    let answers: Vec<String> = input
        .answers
        .iter()
        .map(|answer| answer.trim().to_owned())
        .collect();
    if answers.len() != questions.len()
        || !answers
            .iter()
            .all(|answer| !answer.is_empty() && metadata::multi_line_ok(answer, 2000))
    {
        return Err(ApiError::validation([(
            "answers",
            "Answer every question, each in 1 to 2000 characters",
        )]));
    }
    let blocked: Option<String> = sqlx::query_scalar(
        "SELECT status FROM community_applications
         WHERE community_id = $1 AND user_id = $2
           AND (status = 'pending'
                OR (status = 'denied' AND decided_at > now() - make_interval(hours => $3)))
         LIMIT 1",
    )
    .bind(id)
    .bind(user.user_id)
    .bind(REAPPLY_HOURS)
    .fetch_optional(&mut *tx)
    .await?;
    match blocked.as_deref() {
        Some("pending") => {
            return Err(ApiError::conflict("You already have a pending application"));
        }
        Some(_) => {
            return Err(ApiError::conflict(
                "You can apply again 24 hours after a denial",
            ));
        }
        None => {}
    }
    let application_id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO community_applications (id, community_id, user_id, questions, answers)
         VALUES ($1, $2, $3, $4, $5)",
    )
    .bind(application_id)
    .bind(id)
    .bind(user.user_id)
    .bind(&questions)
    .bind(&answers)
    .execute(&mut *tx)
    .await?;
    let application = sqlx::query_as(concat!(
        "SELECT ",
        application_columns!(),
        " FROM community_applications a JOIN users u ON u.id = a.user_id WHERE a.id = $1"
    ))
    .bind(application_id)
    .fetch_one(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok((StatusCode::CREATED, Json(Applied::Applied { application })))
}

/// `GET /api/v1/applications`: the caller's own applications, newest first.
pub(super) async fn mine(
    State(state): State<AppState>,
    user: Authenticated,
    Query(page): Query<PageQuery>,
) -> ApiResult<Json<Page<Application>>> {
    let (after_at, after_id) = parse_time_cursor(page.cursor.as_deref())?;
    let rows: Vec<Application> = sqlx::query_as(concat!(
        "SELECT ",
        application_columns!(),
        " FROM community_applications a JOIN users u ON u.id = a.user_id
         WHERE a.user_id = $1
           AND ($2::timestamptz IS NULL OR (a.created_at, a.id) < ($2, $3::uuid))
         ORDER BY a.created_at DESC, a.id DESC
         LIMIT $4"
    ))
    .bind(user.user_id)
    .bind(after_at)
    .bind(after_id)
    .bind(page.fetch_limit())
    .fetch_all(&state.db)
    .await?;
    Ok(Json(Page::from_rows(rows, &page, |application| {
        time_cursor(application.created_at, application.id)
    })))
}

/// `DELETE /api/v1/applications/{id}`: withdraws the caller's own pending
/// application.
pub(super) async fn withdraw(
    State(state): State<AppState>,
    user: Authenticated,
    Path(id): Path<Uuid>,
) -> ApiResult<StatusCode> {
    let withdrawn = sqlx::query(
        "UPDATE community_applications SET status = 'withdrawn', decided_at = now()
         WHERE id = $1 AND user_id = $2 AND status = 'pending'",
    )
    .bind(id)
    .bind(user.user_id)
    .execute(&state.db)
    .await?;
    if withdrawn.rows_affected() == 0 {
        return Err(ApiError::not_found());
    }
    Ok(StatusCode::NO_CONTENT)
}

// ---- Review ----

#[derive(Deserialize)]
pub(super) struct StatusFilter {
    status: Option<String>,
}

/// `GET /api/v1/communities/{id}/applications`: newest first, optionally by
/// `status`; needs `applications.review`.
pub(super) async fn list(
    State(state): State<AppState>,
    user: Authenticated,
    Path(id): Path<Uuid>,
    Query(filter): Query<StatusFilter>,
    Query(page): Query<PageQuery>,
) -> ApiResult<Json<Page<Application>>> {
    if filter
        .status
        .as_deref()
        .is_some_and(|status| !["pending", "approved", "denied", "withdrawn"].contains(&status))
    {
        return Err(ApiError::validation([(
            "status",
            "Must be pending, approved, denied or withdrawn",
        )]));
    }
    let (after_at, after_id) = parse_time_cursor(page.cursor.as_deref())?;
    let mut conn = state.db.acquire().await?;
    permissions::check(
        &mut conn,
        id,
        user.user_id,
        Need::Permission(Permission::ApplicationsReview),
    )
    .await?;
    let rows: Vec<Application> = sqlx::query_as(concat!(
        "SELECT ",
        application_columns!(),
        " FROM community_applications a JOIN users u ON u.id = a.user_id
         WHERE a.community_id = $1 AND ($2::text IS NULL OR a.status = $2)
           AND ($3::timestamptz IS NULL OR (a.created_at, a.id) < ($3, $4::uuid))
         ORDER BY a.created_at DESC, a.id DESC
         LIMIT $5"
    ))
    .bind(id)
    .bind(filter.status)
    .bind(after_at)
    .bind(after_id)
    .bind(page.fetch_limit())
    .fetch_all(&mut *conn)
    .await?;
    Ok(Json(Page::from_rows(rows, &page, |application| {
        time_cursor(application.created_at, application.id)
    })))
}

async fn decide(
    state: AppState,
    user: Authenticated,
    id: Uuid,
    application: Uuid,
    approve: bool,
) -> ApiResult<StatusCode> {
    let mut tx = state.db.begin().await?;
    permissions::check(
        &mut tx,
        id,
        user.user_id,
        Need::Permission(Permission::ApplicationsReview),
    )
    .await?;
    let found: Option<(Uuid, String)> = sqlx::query_as(
        "SELECT user_id, status FROM community_applications
         WHERE id = $1 AND community_id = $2 FOR UPDATE",
    )
    .bind(application)
    .bind(id)
    .fetch_optional(&mut *tx)
    .await?;
    let (applicant, status) = found.ok_or_else(ApiError::not_found)?;
    if status != "pending" {
        return Err(ApiError::conflict("The application was already decided"));
    }
    if approve {
        if bans::is_banned(&mut tx, id, applicant).await? {
            return Err(ApiError::conflict("The applicant is banned"));
        }
        let joined = sqlx::query(
            "INSERT INTO community_members (community_id, user_id) VALUES ($1, $2)
             ON CONFLICT DO NOTHING",
        )
        .bind(id)
        .bind(applicant)
        .execute(&mut *tx)
        .await?
        .rows_affected()
            > 0;
        if joined {
            crate::webhooks::outbox::member(
                &mut tx,
                state.instance_id,
                id,
                applicant,
                "member.joined",
                ("via", "application"),
            )
            .await?;
        }
    }
    sqlx::query(
        "UPDATE community_applications SET status = $2, decided_at = now(), decided_by = $3
         WHERE id = $1",
    )
    .bind(application)
    .bind(if approve { "approved" } else { "denied" })
    .bind(user.user_id)
    .execute(&mut *tx)
    .await?;
    let action = if approve {
        "application.approve"
    } else {
        "application.deny"
    };
    record(&mut tx, id, user.user_id, action, Some(applicant)).await?;
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

/// `POST /api/v1/communities/{id}/applications/{application_id}/approve`.
pub(super) async fn approve(
    State(state): State<AppState>,
    user: Authenticated,
    Path((id, application)): Path<(Uuid, Uuid)>,
) -> ApiResult<StatusCode> {
    decide(state, user, id, application, true).await
}

/// `POST /api/v1/communities/{id}/applications/{application_id}/deny`.
pub(super) async fn deny(
    State(state): State<AppState>,
    user: Authenticated,
    Path((id, application)): Path<(Uuid, Uuid)>,
) -> ApiResult<StatusCode> {
    decide(state, user, id, application, false).await
}
