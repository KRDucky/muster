//! Outgoing webhooks: community events delivered to addresses the
//! community's managers chose, so self-hosters can connect n8n, Node-RED or
//! their own scripts. Managing them needs `community.manage`. Events go
//! through the transactional outbox (`outbox`), are signed as Standard
//! Webhooks specify (`signing`) and are sent by one background task
//! (`deliver`) through the shared `outbound` client.

pub mod deliver;
pub mod outbox;
pub mod signing;

use axum::{
    Router,
    extract::State,
    http::StatusCode,
    routing::{get, patch, post},
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::PgConnection;
use time::OffsetDateTime;
use uuid::Uuid;

use crate::{
    AppState,
    api::{ApiError, ApiResult, Json, Path},
    auth::Authenticated,
    communities::record,
    outbound,
    permissions::{self, Need, Permission},
};

/// Outgoing webhooks per community.
const MAX_PER_COMMUNITY: i64 = 10;
const MAX_URL: usize = 500;
/// Deliveries listed per webhook.
const DELIVERY_LOG: i64 = 50;
/// Event types a webhook can subscribe to; `webhook.test` is sent on request.
pub const SUBSCRIBABLE: &[&str] = &["member.joined", "member.left"];

pub(crate) fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/api/v1/communities/{id}/outgoing-webhooks",
            get(list).post(create),
        )
        .route(
            "/api/v1/communities/{id}/outgoing-webhooks/{webhook}",
            patch(update).delete(remove),
        )
        .route(
            "/api/v1/communities/{id}/outgoing-webhooks/{webhook}/secret",
            post(replace_secret),
        )
        .route(
            "/api/v1/communities/{id}/outgoing-webhooks/{webhook}/test",
            post(test),
        )
        .route(
            "/api/v1/communities/{id}/outgoing-webhooks/{webhook}/deliveries",
            get(deliveries),
        )
}

#[derive(Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
struct Webhook {
    id: Uuid,
    url: String,
    events: Vec<String>,
    created_by: Option<Uuid>,
    #[serde(with = "time::serde::rfc3339")]
    created_at: OffsetDateTime,
}

macro_rules! columns {
    () => {
        " id, url, events, created_by, created_at "
    };
}

/// A webhook with its signing secret, shown when it is set.
#[derive(Serialize)]
struct WithSecret {
    #[serde(flatten)]
    webhook: Webhook,
    secret: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Settings {
    url: Option<String>,
    events: Option<Vec<String>>,
}

/// Checks `url` and `events`; `400` keyed by field.
fn checked(
    state: &AppState,
    url: Option<&str>,
    events: Option<&[String]>,
) -> ApiResult<(Option<String>, Option<Vec<String>>)> {
    let mut problems = Vec::new();
    let url = url.map(str::trim).map(str::to_owned);
    if let Some(url) = &url {
        let parsed = reqwest::Url::parse(url);
        match parsed {
            _ if url.len() > MAX_URL => problems.push(("url", "At most 500 characters")),
            Err(_) => problems.push(("url", "Must be an address like https://hooks.example.org/x")),
            Ok(parsed) => {
                if let Err(problem) = outbound::check(&parsed, state.outbound_allow_local) {
                    problems.push(("url", problem));
                }
            }
        }
    }
    let events = events.map(|events| {
        let mut events = events.to_vec();
        events.sort();
        events.dedup();
        events
    });
    if let Some(events) = &events
        && (events.is_empty()
            || !events
                .iter()
                .all(|event| SUBSCRIBABLE.contains(&event.as_str())))
    {
        problems.push(("events", "One or more of member.joined, member.left"));
    }
    if problems.is_empty() {
        Ok((url, events))
    } else {
        Err(ApiError::validation(problems))
    }
}

/// `community.manage` in `community`, under its lock.
async fn manage(conn: &mut PgConnection, community: Uuid, user: Uuid) -> ApiResult<()> {
    permissions::check(
        conn,
        community,
        user,
        Need::Permission(Permission::CommunityManage),
    )
    .await?;
    Ok(())
}

async fn find(conn: &mut PgConnection, community: Uuid, webhook: Uuid) -> ApiResult<()> {
    let found: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM outgoing_webhooks WHERE id = $1 AND community_id = $2)",
    )
    .bind(webhook)
    .bind(community)
    .fetch_one(conn)
    .await?;
    if found {
        Ok(())
    } else {
        Err(ApiError::not_found())
    }
}

fn new_key() -> ApiResult<Vec<u8>> {
    signing::new_key().map_err(ApiError::internal)
}

/// `GET /api/v1/communities/{id}/outgoing-webhooks`, oldest first.
async fn list(
    State(state): State<AppState>,
    session: Authenticated,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<serde_json::Value>> {
    let mut tx = state.db.begin().await?;
    manage(&mut tx, id, session.user_id).await?;
    let items: Vec<Webhook> = sqlx::query_as(concat!(
        "SELECT",
        columns!(),
        "FROM outgoing_webhooks WHERE community_id = $1 ORDER BY id"
    ))
    .bind(id)
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(Json(json!({ "items": items })))
}

/// `POST /api/v1/communities/{id}/outgoing-webhooks` `{ url, events }`:
/// `201` with the signing secret.
async fn create(
    State(state): State<AppState>,
    session: Authenticated,
    Path(id): Path<Uuid>,
    Json(input): Json<Settings>,
) -> ApiResult<(StatusCode, Json<WithSecret>)> {
    let (Some(url), Some(events)) = checked(
        &state,
        Some(input.url.as_deref().unwrap_or_default()),
        Some(input.events.as_deref().unwrap_or_default()),
    )?
    else {
        unreachable!("both were given");
    };
    let mut tx = state.db.begin().await?;
    manage(&mut tx, id, session.user_id).await?;
    let count: i64 =
        sqlx::query_scalar("SELECT count(*) FROM outgoing_webhooks WHERE community_id = $1")
            .bind(id)
            .fetch_one(&mut *tx)
            .await?;
    if count >= MAX_PER_COMMUNITY {
        return Err(ApiError::conflict(
            "A community has at most 10 outgoing webhooks",
        ));
    }
    let key = new_key()?;
    let webhook: Webhook = sqlx::query_as(concat!(
        "INSERT INTO outgoing_webhooks (id, community_id, url, secret, events, created_by)
         VALUES ($1, $2, $3, $4, $5, $6) RETURNING",
        columns!()
    ))
    .bind(Uuid::now_v7())
    .bind(id)
    .bind(&url)
    .bind(&key)
    .bind(&events)
    .bind(session.user_id)
    .fetch_one(&mut *tx)
    .await?;
    record(
        &mut tx,
        id,
        session.user_id,
        "outgoing_webhook.create",
        Some(webhook.id),
    )
    .await?;
    tx.commit().await?;
    Ok((
        StatusCode::CREATED,
        Json(WithSecret {
            webhook,
            secret: signing::secret(&key),
        }),
    ))
}

/// `PATCH /api/v1/communities/{id}/outgoing-webhooks/{webhook}`
/// `{ url?, events? }`. Pending deliveries go to the new address.
async fn update(
    State(state): State<AppState>,
    session: Authenticated,
    Path((id, webhook)): Path<(Uuid, Uuid)>,
    Json(input): Json<Settings>,
) -> ApiResult<Json<Webhook>> {
    let (url, events) = checked(&state, input.url.as_deref(), input.events.as_deref())?;
    let mut tx = state.db.begin().await?;
    manage(&mut tx, id, session.user_id).await?;
    find(&mut tx, id, webhook).await?;
    let updated: Webhook = sqlx::query_as(concat!(
        "UPDATE outgoing_webhooks SET url = coalesce($2, url), events = coalesce($3, events)
         WHERE id = $1 RETURNING",
        columns!()
    ))
    .bind(webhook)
    .bind(url)
    .bind(events)
    .fetch_one(&mut *tx)
    .await?;
    record(
        &mut tx,
        id,
        session.user_id,
        "outgoing_webhook.update",
        Some(webhook),
    )
    .await?;
    tx.commit().await?;
    Ok(Json(updated))
}

/// `POST …/outgoing-webhooks/{webhook}/secret`: a new signing secret. Every
/// later attempt, including retries, is signed with it.
async fn replace_secret(
    State(state): State<AppState>,
    session: Authenticated,
    Path((id, webhook)): Path<(Uuid, Uuid)>,
) -> ApiResult<Json<WithSecret>> {
    let mut tx = state.db.begin().await?;
    manage(&mut tx, id, session.user_id).await?;
    find(&mut tx, id, webhook).await?;
    let key = new_key()?;
    let updated: Webhook = sqlx::query_as(concat!(
        "UPDATE outgoing_webhooks SET secret = $2 WHERE id = $1 RETURNING",
        columns!()
    ))
    .bind(webhook)
    .bind(&key)
    .fetch_one(&mut *tx)
    .await?;
    record(
        &mut tx,
        id,
        session.user_id,
        "outgoing_webhook.secret",
        Some(webhook),
    )
    .await?;
    tx.commit().await?;
    Ok(Json(WithSecret {
        webhook: updated,
        secret: signing::secret(&key),
    }))
}

/// `DELETE …/outgoing-webhooks/{webhook}`: undelivered events are dropped.
async fn remove(
    State(state): State<AppState>,
    session: Authenticated,
    Path((id, webhook)): Path<(Uuid, Uuid)>,
) -> ApiResult<StatusCode> {
    let mut tx = state.db.begin().await?;
    manage(&mut tx, id, session.user_id).await?;
    find(&mut tx, id, webhook).await?;
    sqlx::query("DELETE FROM outgoing_webhooks WHERE id = $1")
        .bind(webhook)
        .execute(&mut *tx)
        .await?;
    record(
        &mut tx,
        id,
        session.user_id,
        "outgoing_webhook.delete",
        Some(webhook),
    )
    .await?;
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

/// `POST …/outgoing-webhooks/{webhook}/test`: queues a `webhook.test` event
/// for this webhook only. `202`; see the delivery log for the result.
async fn test(
    State(state): State<AppState>,
    session: Authenticated,
    Path((id, webhook)): Path<(Uuid, Uuid)>,
) -> ApiResult<StatusCode> {
    let mut tx = state.db.begin().await?;
    manage(&mut tx, id, session.user_id).await?;
    find(&mut tx, id, webhook).await?;
    outbox::emit(
        &mut tx,
        state.instance_id,
        id,
        "webhook.test",
        outbox::Resource {
            kind: "webhook",
            id: webhook,
        },
        json!({ "requestedBy": session.user_id }),
        Some(webhook),
    )
    .await?;
    tx.commit().await?;
    Ok(StatusCode::ACCEPTED)
}

#[derive(Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
struct Delivery {
    event_id: Uuid,
    #[serde(rename = "type")]
    kind: String,
    status: String,
    attempts: i32,
    last_status: Option<i32>,
    last_error: Option<String>,
    #[serde(with = "time::serde::rfc3339")]
    next_attempt_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339")]
    updated_at: OffsetDateTime,
}

/// `GET …/outgoing-webhooks/{webhook}/deliveries`: the latest 50, newest
/// event first. Kept a week after they finish.
async fn deliveries(
    State(state): State<AppState>,
    session: Authenticated,
    Path((id, webhook)): Path<(Uuid, Uuid)>,
) -> ApiResult<Json<serde_json::Value>> {
    let mut tx = state.db.begin().await?;
    manage(&mut tx, id, session.user_id).await?;
    find(&mut tx, id, webhook).await?;
    let items: Vec<Delivery> = sqlx::query_as(
        "SELECT d.event_id, e.type AS kind, d.status, d.attempts, d.last_status, d.last_error,
                d.next_attempt_at, d.updated_at
         FROM webhook_deliveries d JOIN outbox_events e ON e.id = d.event_id
         WHERE d.webhook_id = $1 ORDER BY d.event_id DESC LIMIT $2",
    )
    .bind(webhook)
    .bind(DELIVERY_LOG)
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(Json(json!({ "items": items })))
}
