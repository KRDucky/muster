//! Automations: "when this happens, do that", configured by a community's
//! managers (`community.manage`), in the style of Guilded's Flowbot. One
//! trigger, one action:
//!
//! - Triggers: `member.joined`; `rules.accepted` (optionally in one rules
//!   channel); `message.created` with up to 20 words or phrases, matched
//!   case-insensitively as whole words (optionally in one channel).
//! - Actions: `role.assign` (to the member the event is about),
//!   `message.post` (as the automation, `{member}` naming the member), and
//!   `webhook.send` (the event, to one of the community's outgoing webhooks).
//!
//! Matching automations are queued by the outbox in the transaction that
//! caused the event, and run by the event task (`webhooks::deliver::run`),
//! each run in its own transaction. An automation acts with its creator's
//! authority, checked when it is saved and again on every run; when the
//! check fails it pauses and says why (Weft decision "Backend 10:
//! automations"). An event in a channel its creator cannot see is skipped,
//! whatever the action, so an automation never forwards or reacts to what
//! its creator could not read themselves. Posts by automations and webhooks trigger nothing, so
//! automations cannot set each other off.

use axum::{
    Router,
    extract::State,
    http::StatusCode,
    routing::{get, patch},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::PgConnection;
use time::OffsetDateTime;
use uuid::Uuid;

use crate::{
    AppState,
    api::{ApiError, ApiResult, Json, Path},
    auth::Authenticated,
    communities::{members, record, record_automation},
    messages::automated,
    metadata,
    permissions::{self, Membership, Need, Permission, Scope},
};

/// Runs claimed per round of the event task.
pub const BATCH: i64 = 20;
const MAX_PER_COMMUNITY: i64 = 20;
const MAX_WORDS: usize = 20;
const MAX_WORD: usize = 100;
const MAX_NAME: usize = 80;
const MAX_BODY: usize = 2000;
/// Runs listed per automation.
const RUN_LOG: i64 = 50;

pub(crate) fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/api/v1/communities/{id}/automations",
            get(list).post(create),
        )
        .route(
            "/api/v1/communities/{id}/automations/{automation}",
            patch(update).delete(remove),
        )
        .route(
            "/api/v1/communities/{id}/automations/{automation}/runs",
            get(runs),
        )
}

// ---- Matching ----

/// Lowercase words of `text`: runs of letters and digits.
fn words_of(text: &str) -> Vec<String> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_lowercase)
        .collect()
}

/// Whether `text` contains any of `phrases` as whole words, ignoring case
/// and punctuation: "supply drop" matches "Supply-drop at 2100!" but not
/// "resupply dropped".
pub fn matches(phrases: &[String], text: &str) -> bool {
    let words = words_of(text);
    phrases.iter().any(|phrase| {
        let wanted = words_of(phrase);
        !wanted.is_empty() && words.windows(wanted.len()).any(|window| window == wanted)
    })
}

/// The active automations in `community` that event `kind` with `data`
/// triggers. Called by the outbox while it records the event.
pub(crate) async fn triggered(
    conn: &mut PgConnection,
    community: Uuid,
    kind: &str,
    data: &Value,
) -> Result<Vec<Uuid>, sqlx::Error> {
    let candidates: Vec<(Uuid, Option<Uuid>, Vec<String>)> = sqlx::query_as(
        "SELECT id, trigger_channel_id, words FROM automations
         WHERE community_id = $1 AND trigger = $2 AND paused_reason IS NULL",
    )
    .bind(community)
    .bind(kind)
    .fetch_all(conn)
    .await?;
    let channel = data["channelId"]
        .as_str()
        .and_then(|id| id.parse::<Uuid>().ok());
    Ok(candidates
        .into_iter()
        .filter(|(_, only, _)| only.is_none() || *only == channel)
        .filter(|(_, _, words)| {
            kind != "message.created" || matches(words, data["body"].as_str().unwrap_or_default())
        })
        .map(|(id, _, _)| id)
        .collect())
}

// ---- Management ----

#[derive(Deserialize, Serialize, Clone)]
#[serde(tag = "type", rename_all = "camelCase", deny_unknown_fields)]
enum Trigger {
    #[serde(rename = "member.joined")]
    MemberJoined,
    #[serde(rename = "rules.accepted", rename_all = "camelCase")]
    RulesAccepted { channel_id: Option<Uuid> },
    #[serde(rename = "message.created", rename_all = "camelCase")]
    MessageCreated {
        channel_id: Option<Uuid>,
        words: Vec<String>,
    },
}

#[derive(Deserialize, Serialize, Clone)]
#[serde(tag = "type", rename_all = "camelCase", deny_unknown_fields)]
enum Action {
    #[serde(rename = "role.assign", rename_all = "camelCase")]
    RoleAssign { role_id: Option<Uuid> },
    #[serde(rename = "message.post", rename_all = "camelCase")]
    MessagePost {
        channel_id: Option<Uuid>,
        body: String,
    },
    #[serde(rename = "webhook.send", rename_all = "camelCase")]
    WebhookSend { webhook_id: Option<Uuid> },
}

#[derive(sqlx::FromRow)]
struct Row {
    id: Uuid,
    community_id: Uuid,
    name: String,
    trigger: String,
    trigger_channel_id: Option<Uuid>,
    words: Vec<String>,
    action: String,
    role_id: Option<Uuid>,
    post_channel_id: Option<Uuid>,
    post_body: Option<String>,
    webhook_id: Option<Uuid>,
    created_by: Option<Uuid>,
    paused_reason: Option<String>,
    created_at: OffsetDateTime,
}

macro_rules! columns {
    () => {
        " id, community_id, name, trigger, trigger_channel_id, words, action, role_id,
          post_channel_id, post_body, webhook_id, created_by, paused_reason, created_at "
    };
}

impl Row {
    fn trigger(&self) -> Trigger {
        match self.trigger.as_str() {
            "rules.accepted" => Trigger::RulesAccepted {
                channel_id: self.trigger_channel_id,
            },
            "message.created" => Trigger::MessageCreated {
                channel_id: self.trigger_channel_id,
                words: self.words.clone(),
            },
            _ => Trigger::MemberJoined,
        }
    }

    fn action(&self) -> Action {
        match self.action.as_str() {
            "message.post" => Action::MessagePost {
                channel_id: self.post_channel_id,
                body: self.post_body.clone().unwrap_or_default(),
            },
            "webhook.send" => Action::WebhookSend {
                webhook_id: self.webhook_id,
            },
            _ => Action::RoleAssign {
                role_id: self.role_id,
            },
        }
    }
}

/// An automation as managers see it.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Automation {
    id: Uuid,
    name: String,
    trigger: Trigger,
    action: Action,
    created_by: Option<Uuid>,
    /// Whether it runs: `false` while paused.
    enabled: bool,
    /// Why it is paused; `null` while it runs.
    paused_reason: Option<String>,
    #[serde(with = "time::serde::rfc3339")]
    created_at: OffsetDateTime,
}

impl From<Row> for Automation {
    fn from(row: Row) -> Self {
        Self {
            trigger: row.trigger(),
            action: row.action(),
            id: row.id,
            name: row.name,
            created_by: row.created_by,
            enabled: row.paused_reason.is_none(),
            paused_reason: row.paused_reason,
            created_at: row.created_at,
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct NewAutomation {
    name: String,
    trigger: Trigger,
    action: Action,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Changes {
    name: Option<String>,
    enabled: Option<bool>,
}

fn checked_name(name: &str) -> ApiResult<String> {
    let name = name.trim();
    if name.is_empty() || !metadata::single_line_ok(name, MAX_NAME) {
        return Err(ApiError::validation([(
            "name",
            "1 to 80 characters on one line",
        )]));
    }
    Ok(name.to_owned())
}

/// `community.manage` in `community`, under its lock.
async fn manage(conn: &mut PgConnection, community: Uuid, user: Uuid) -> ApiResult<Membership> {
    permissions::check(
        conn,
        community,
        user,
        Need::Permission(Permission::CommunityManage),
    )
    .await
}

/// `400` keyed `field` unless `channel` is a channel of `community` of one
/// of `kinds`.
async fn channel_of(
    conn: &mut PgConnection,
    community: Uuid,
    channel: Uuid,
    kinds: &[&str],
    field: &'static str,
    problem: &'static str,
) -> ApiResult<()> {
    let kind: Option<String> =
        sqlx::query_scalar("SELECT type FROM channels WHERE id = $1 AND community_id = $2")
            .bind(channel)
            .bind(community)
            .fetch_optional(conn)
            .await?;
    match kind {
        Some(kind) if kinds.contains(&kind.as_str()) => Ok(()),
        _ => Err(ApiError::validation([(field, problem)])),
    }
}

/// Checks `trigger` and returns its columns: channel and words.
async fn checked_trigger(
    conn: &mut PgConnection,
    me: &Membership,
    trigger: &Trigger,
) -> ApiResult<(&'static str, Option<Uuid>, Vec<String>)> {
    let community = me.community_id;
    let checked = checked_trigger_fields(conn, community, trigger).await?;
    // Only channels the creator can see, so the choice reveals nothing.
    if let Some(channel) = checked.1
        && permissions::check_in(
            conn,
            community,
            me.user_id,
            Scope::Channel(channel),
            Need::View,
        )
        .await
        .is_err()
    {
        return Err(ApiError::validation([(
            "trigger.channelId",
            "Must be a channel you can see",
        )]));
    }
    Ok(checked)
}

async fn checked_trigger_fields(
    conn: &mut PgConnection,
    community: Uuid,
    trigger: &Trigger,
) -> ApiResult<(&'static str, Option<Uuid>, Vec<String>)> {
    match trigger {
        Trigger::MemberJoined => Ok(("member.joined", None, Vec::new())),
        Trigger::RulesAccepted { channel_id } => {
            if let Some(channel) = channel_id {
                channel_of(
                    conn,
                    community,
                    *channel,
                    &["rules"],
                    "trigger.channelId",
                    "Must be a rules channel of this community",
                )
                .await?;
            }
            Ok(("rules.accepted", *channel_id, Vec::new()))
        }
        Trigger::MessageCreated { channel_id, words } => {
            let words: Vec<String> = words.iter().map(|word| word.trim().to_owned()).collect();
            if words.is_empty()
                || words.len() > MAX_WORDS
                || words.iter().any(|word| {
                    words_of(word).is_empty() || !metadata::single_line_ok(word, MAX_WORD)
                })
            {
                return Err(ApiError::validation([(
                    "trigger.words",
                    "1 to 20 words or phrases, each up to 100 characters with a letter or digit",
                )]));
            }
            if let Some(channel) = channel_id {
                channel_of(
                    conn,
                    community,
                    *channel,
                    &["text", "announcement", "forum", "media"],
                    "trigger.channelId",
                    "Must be a chat channel of this community",
                )
                .await?;
            }
            Ok(("message.created", *channel_id, words))
        }
    }
}

/// What an action needs, in its columns.
#[derive(Default)]
struct ActionColumns {
    role_id: Option<Uuid>,
    post_channel_id: Option<Uuid>,
    post_body: Option<String>,
    webhook_id: Option<Uuid>,
}

/// Checks `action` and that `me` may take it now: assign the role, post in
/// the channel, or manage webhooks (which `community.manage` already is).
async fn checked_action(
    conn: &mut PgConnection,
    me: &Membership,
    action: &Action,
) -> ApiResult<(&'static str, ActionColumns)> {
    let community = me.community_id;
    match action {
        Action::RoleAssign { role_id } => {
            let role = role_id.ok_or_else(|| {
                ApiError::validation([("action.roleId", "Must be a role of this community")])
            })?;
            match may_assign(conn, me, role).await? {
                Assignable::Missing => {
                    return Err(ApiError::validation([(
                        "action.roleId",
                        "Must be a community-wide role of this community other than the default",
                    )]));
                }
                Assignable::Not => return Err(ApiError::forbidden()),
                Assignable::Yes => {}
            }
            Ok((
                "role.assign",
                ActionColumns {
                    role_id: Some(role),
                    ..Default::default()
                },
            ))
        }
        Action::MessagePost { channel_id, body } => {
            let channel = channel_id.ok_or_else(|| {
                ApiError::validation([("action.channelId", "Must be a channel of this community")])
            })?;
            let body = body.trim();
            if body.is_empty() || !metadata::multi_line_ok(body, MAX_BODY) {
                return Err(ApiError::validation([(
                    "action.body",
                    "1 to 2000 characters, without control characters",
                )]));
            }
            channel_of(
                conn,
                community,
                channel,
                &["text", "announcement"],
                "action.channelId",
                "Must be a text or announcement channel of this community",
            )
            .await?;
            if !automated::may_post(conn, channel, me.user_id).await? {
                return Err(ApiError::forbidden());
            }
            Ok((
                "message.post",
                ActionColumns {
                    post_channel_id: Some(channel),
                    post_body: Some(body.to_owned()),
                    ..Default::default()
                },
            ))
        }
        Action::WebhookSend { webhook_id } => {
            let webhook = webhook_id.ok_or_else(|| {
                ApiError::validation([("action.webhookId", "Must be an outgoing webhook here")])
            })?;
            let found: bool = sqlx::query_scalar(
                "SELECT EXISTS (SELECT 1 FROM outgoing_webhooks
                                WHERE id = $1 AND community_id = $2)",
            )
            .bind(webhook)
            .bind(community)
            .fetch_one(&mut *conn)
            .await?;
            if !found {
                return Err(ApiError::validation([(
                    "action.webhookId",
                    "Must be an outgoing webhook of this community",
                )]));
            }
            Ok((
                "webhook.send",
                ActionColumns {
                    webhook_id: Some(webhook),
                    ..Default::default()
                },
            ))
        }
    }
}

enum Assignable {
    Yes,
    Not,
    /// Gone, not community-wide, or the default role.
    Missing,
}

/// Whether `me` may hand out `role`: they hold `roles.manage`, outrank it
/// and hold every permission it carries. The rule for people
/// (`members::set_role`), less the member, which is checked per event.
async fn may_assign(
    conn: &mut PgConnection,
    me: &Membership,
    role: Uuid,
) -> Result<Assignable, sqlx::Error> {
    let found: Option<(i32, Vec<String>)> = sqlx::query_as(
        "SELECT position, permissions FROM community_roles
         WHERE id = $1 AND community_id = $2 AND group_id IS NULL AND NOT is_default",
    )
    .bind(role)
    .bind(me.community_id)
    .fetch_optional(conn)
    .await?;
    let Some((position, granted)) = found else {
        return Ok(Assignable::Missing);
    };
    let granted: Vec<Permission> = granted
        .iter()
        .filter_map(|p| Permission::parse(p))
        .collect();
    Ok(
        if me.has(Permission::RolesManage) && me.outranks(position) && me.may_grant(&granted) {
            Assignable::Yes
        } else {
            Assignable::Not
        },
    )
}

/// Whether a refused authority check means the creator lost the authority
/// (refused, or no longer a member), as opposed to something that may pass
/// next time (the community suspended, a database error).
fn lost_authority(error: &ApiError) -> bool {
    matches!(error.code(), "forbidden" | "not_found")
}

async fn load(conn: &mut PgConnection, community: Uuid, automation: Uuid) -> ApiResult<Row> {
    sqlx::query_as(concat!(
        "SELECT",
        columns!(),
        "FROM automations WHERE id = $1 AND community_id = $2"
    ))
    .bind(automation)
    .bind(community)
    .fetch_optional(conn)
    .await?
    .ok_or_else(ApiError::not_found)
}

/// `GET /api/v1/communities/{id}/automations`, oldest first.
async fn list(
    State(state): State<AppState>,
    session: Authenticated,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Value>> {
    let mut tx = state.db.begin().await?;
    manage(&mut tx, id, session.user_id).await?;
    let rows: Vec<Row> = sqlx::query_as(concat!(
        "SELECT",
        columns!(),
        "FROM automations WHERE community_id = $1 ORDER BY id"
    ))
    .bind(id)
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;
    let items: Vec<Automation> = rows.into_iter().map(Automation::from).collect();
    Ok(Json(json!({ "items": items })))
}

/// `POST /api/v1/communities/{id}/automations` `{ name, trigger, action }`.
async fn create(
    State(state): State<AppState>,
    session: Authenticated,
    Path(id): Path<Uuid>,
    Json(input): Json<NewAutomation>,
) -> ApiResult<(StatusCode, Json<Automation>)> {
    let name = checked_name(&input.name)?;
    let mut tx = state.db.begin().await?;
    let me = manage(&mut tx, id, session.user_id).await?;
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM automations WHERE community_id = $1")
        .bind(id)
        .fetch_one(&mut *tx)
        .await?;
    if count >= MAX_PER_COMMUNITY {
        return Err(ApiError::conflict("A community has at most 20 automations"));
    }
    let (trigger, trigger_channel, words) = checked_trigger(&mut tx, &me, &input.trigger).await?;
    let (action, columns) = checked_action(&mut tx, &me, &input.action).await?;
    let row: Row = sqlx::query_as(concat!(
        "INSERT INTO automations (id, community_id, name, trigger, trigger_channel_id, words,
                                  action, role_id, post_channel_id, post_body, webhook_id,
                                  created_by)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12) RETURNING",
        columns!()
    ))
    .bind(Uuid::now_v7())
    .bind(id)
    .bind(&name)
    .bind(trigger)
    .bind(trigger_channel)
    .bind(&words)
    .bind(action)
    .bind(columns.role_id)
    .bind(columns.post_channel_id)
    .bind(&columns.post_body)
    .bind(columns.webhook_id)
    .bind(session.user_id)
    .fetch_one(&mut *tx)
    .await?;
    record(
        &mut tx,
        id,
        session.user_id,
        "automation.create",
        Some(row.id),
    )
    .await?;
    tx.commit().await?;
    Ok((StatusCode::CREATED, Json(row.into())))
}

/// `PATCH …/automations/{automation}` `{ name?, enabled? }`. Turning one on
/// checks its action against the caller, who becomes the creator it acts
/// for; turning it off pauses it.
async fn update(
    State(state): State<AppState>,
    session: Authenticated,
    Path((id, automation)): Path<(Uuid, Uuid)>,
    Json(input): Json<Changes>,
) -> ApiResult<Json<Automation>> {
    let name = input.name.as_deref().map(checked_name).transpose()?;
    let mut tx = state.db.begin().await?;
    let me = manage(&mut tx, id, session.user_id).await?;
    let current = load(&mut tx, id, automation).await?;
    let (creator, paused) = match input.enabled {
        Some(true) => {
            checked_action(&mut tx, &me, &current.action()).await?;
            (Some(session.user_id), None)
        }
        Some(false) => (
            current.created_by,
            Some("Turned off by a manager".to_owned()),
        ),
        None => (current.created_by, current.paused_reason),
    };
    let row: Row = sqlx::query_as(concat!(
        "UPDATE automations SET name = coalesce($2, name), created_by = $3, paused_reason = $4
         WHERE id = $1 RETURNING",
        columns!()
    ))
    .bind(automation)
    .bind(name)
    .bind(creator)
    .bind(paused)
    .fetch_one(&mut *tx)
    .await?;
    record(
        &mut tx,
        id,
        session.user_id,
        "automation.update",
        Some(automation),
    )
    .await?;
    tx.commit().await?;
    Ok(Json(row.into()))
}

/// `DELETE …/automations/{automation}`. Its posts stay, under its name.
async fn remove(
    State(state): State<AppState>,
    session: Authenticated,
    Path((id, automation)): Path<(Uuid, Uuid)>,
) -> ApiResult<StatusCode> {
    let mut tx = state.db.begin().await?;
    manage(&mut tx, id, session.user_id).await?;
    load(&mut tx, id, automation).await?;
    sqlx::query("DELETE FROM automations WHERE id = $1")
        .bind(automation)
        .execute(&mut *tx)
        .await?;
    record(
        &mut tx,
        id,
        session.user_id,
        "automation.delete",
        Some(automation),
    )
    .await?;
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
struct Run {
    event_id: Uuid,
    #[serde(rename = "type")]
    kind: String,
    status: String,
    error: Option<String>,
    #[serde(with = "time::serde::rfc3339")]
    updated_at: OffsetDateTime,
}

/// `GET …/automations/{automation}/runs`: the latest 50, newest first.
async fn runs(
    State(state): State<AppState>,
    session: Authenticated,
    Path((id, automation)): Path<(Uuid, Uuid)>,
) -> ApiResult<Json<Value>> {
    let mut tx = state.db.begin().await?;
    manage(&mut tx, id, session.user_id).await?;
    load(&mut tx, id, automation).await?;
    let items: Vec<Run> = sqlx::query_as(
        "SELECT r.event_id, e.type AS kind, r.status, r.error, r.updated_at
         FROM automation_runs r JOIN outbox_events e ON e.id = r.event_id
         WHERE r.automation_id = $1 ORDER BY r.event_id DESC LIMIT $2",
    )
    .bind(automation)
    .bind(RUN_LOG)
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(Json(json!({ "items": items })))
}

// ---- Running ----

/// How a run ended.
enum Outcome {
    Done,
    /// The automation could not act on its creator's authority: it pauses.
    Paused(String),
    /// This run failed (the member left meanwhile, say); the automation
    /// keeps running.
    Failed(String),
    /// This event is not the automation's to act on (it happened where its
    /// creator cannot see); it keeps running.
    Skipped(String),
}

/// Runs up to `BATCH` pending runs, each in its own transaction. Returns how
/// many it ran.
pub async fn run_due(state: &AppState) -> Result<usize, sqlx::Error> {
    let mut ran = 0;
    while ran < BATCH as usize {
        let mut tx = state.db.begin().await?;
        let candidate: Option<(Uuid, Uuid, Uuid)> = sqlx::query_as(
            "SELECT r.automation_id, r.event_id, a.community_id
             FROM automation_runs r JOIN automations a ON a.id = r.automation_id
             WHERE r.status = 'pending'
             ORDER BY r.event_id LIMIT 1",
        )
        .fetch_optional(&mut *tx)
        .await?;
        let Some((automation, event, community)) = candidate else {
            break;
        };
        ran += 1;
        // The community first, as every route that edits or deletes an
        // automation locks it first: a run never holds the automation or
        // its runs while waiting for the community, so they cannot deadlock.
        sqlx::query("SELECT id FROM communities WHERE id = $1 FOR UPDATE")
            .bind(community)
            .execute(&mut *tx)
            .await?;
        let claimed: Option<sqlx::types::Json<Value>> = sqlx::query_scalar(
            "SELECT e.envelope
             FROM automation_runs r JOIN outbox_events e ON e.id = r.event_id
             WHERE r.automation_id = $1 AND r.event_id = $2 AND r.status = 'pending'
             FOR UPDATE OF r SKIP LOCKED",
        )
        .bind(automation)
        .bind(event)
        .fetch_optional(&mut *tx)
        .await?;
        let Some(envelope) = claimed else {
            // Another server ran it, or the automation was deleted, meanwhile.
            continue;
        };
        let Some(row): Option<Row> = sqlx::query_as(concat!(
            "SELECT",
            columns!(),
            "FROM automations WHERE id = $1 FOR UPDATE"
        ))
        .bind(automation)
        .fetch_optional(&mut *tx)
        .await?
        else {
            continue;
        };
        // A savepoint, so a failed action leaves nothing behind but its
        // outcome.
        let mut attempt = sqlx::Connection::begin(&mut *tx).await?;
        let mut posted = None;
        let outcome = if row.paused_reason.is_some() {
            Outcome::Failed("The automation was paused".into())
        } else {
            act(&mut attempt, &row, event, &envelope.0, &mut posted).await?
        };
        match &outcome {
            Outcome::Done => attempt.commit().await?,
            _ => {
                attempt.rollback().await?;
                posted = None;
            }
        }
        let (status, error) = match &outcome {
            Outcome::Done => ("done", None),
            Outcome::Paused(reason) | Outcome::Skipped(reason) => ("skipped", Some(reason.clone())),
            Outcome::Failed(reason) => (
                if row.paused_reason.is_some() {
                    "skipped"
                } else {
                    "failed"
                },
                Some(reason.clone()),
            ),
        };
        if let Outcome::Paused(reason) = &outcome {
            sqlx::query("UPDATE automations SET paused_reason = $2 WHERE id = $1")
                .bind(automation)
                .bind(reason)
                .execute(&mut *tx)
                .await?;
        }
        sqlx::query(
            "UPDATE automation_runs SET status = $3, error = $4, updated_at = now()
             WHERE automation_id = $1 AND event_id = $2",
        )
        .bind(automation)
        .bind(event)
        .bind(status)
        .bind(error)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        if let Some(posted) = posted {
            posted.announce(state).await;
        }
        // A role given may change who is heard: voice routing follows now.
        if matches!(outcome, Outcome::Done) && row.action == "role.assign" {
            crate::voice::nudge(state);
        }
    }
    Ok(ran)
}

/// Takes `row`'s action for `envelope`, on its creator's authority.
async fn act(
    conn: &mut PgConnection,
    row: &Row,
    event: Uuid,
    envelope: &Value,
    posted: &mut Option<automated::Posted>,
) -> Result<Outcome, sqlx::Error> {
    let Some(creator) = row.created_by else {
        return Ok(Outcome::Paused("Its creator's account was deleted".into()));
    };
    let community = row.community_id;
    let data = &envelope["data"];
    if let Err(error) = permissions::check(&mut *conn, community, creator, Need::View).await {
        return Ok(if lost_authority(&error) {
            Outcome::Paused("Its creator is no longer a member".into())
        } else {
            Outcome::Failed(error.message().to_owned())
        });
    }
    if let Some(channel) = data["channelId"]
        .as_str()
        .and_then(|id| id.parse::<Uuid>().ok())
        && let Err(error) = permissions::check_in(
            &mut *conn,
            community,
            creator,
            Scope::Channel(channel),
            Need::View,
        )
        .await
    {
        return Ok(if lost_authority(&error) {
            Outcome::Skipped("Its creator cannot see the channel this happened in".into())
        } else {
            Outcome::Failed(error.message().to_owned())
        });
    }
    let member = data["userId"]
        .as_str()
        .or(data["authorId"].as_str())
        .and_then(|id| id.parse::<Uuid>().ok());
    let lost = |what: &str| Outcome::Paused(format!("Its creator can no longer {what}"));
    match row.action() {
        Action::RoleAssign { role_id } => {
            let Some(role) = role_id else {
                return Ok(Outcome::Paused("Its role was deleted".into()));
            };
            let Some(member) = member else {
                return Ok(Outcome::Failed("The event names no member".into()));
            };
            let me = match permissions::check(
                &mut *conn,
                community,
                creator,
                Need::Permission(Permission::RolesManage),
            )
            .await
            {
                Ok(me) => me,
                Err(error) if lost_authority(&error) => return Ok(lost("assign roles here")),
                Err(error) => return Ok(Outcome::Failed(error.message().to_owned())),
            };
            match may_assign(&mut *conn, &me, role).await? {
                Assignable::Yes => {}
                Assignable::Not => return Ok(lost("assign this role")),
                Assignable::Missing => {
                    return Ok(Outcome::Paused("Its role can no longer be assigned".into()));
                }
            }
            match members::set_role(&mut *conn, &me, member, role, true).await {
                Ok(true) => {
                    record_automation(
                        &mut *conn,
                        community,
                        creator,
                        "member.role.add",
                        Some(member),
                    )
                    .await?;
                    Ok(Outcome::Done)
                }
                Ok(false) => Ok(Outcome::Done),
                // The role was checked above, so this is about the member:
                // they rank too high for the creator. Only this run fails.
                Err(error) if error.status() == StatusCode::FORBIDDEN => Ok(Outcome::Failed(
                    "The member ranks too high for its creator".into(),
                )),
                Err(error) if error.status() == StatusCode::NOT_FOUND => {
                    Ok(Outcome::Failed("The member is no longer here".into()))
                }
                Err(error) => Ok(Outcome::Failed(error.message().to_owned())),
            }
        }
        Action::MessagePost { channel_id, body } => {
            let Some(channel) = channel_id else {
                return Ok(Outcome::Paused("Its channel was deleted".into()));
            };
            let name = data["username"]
                .as_str()
                .map(|username| format!("@{username}"))
                .unwrap_or_else(|| "a member".into());
            let body: String = body.replace("{member}", &name).chars().take(4000).collect();
            let mut tx = sqlx::Connection::begin(&mut *conn).await?;
            match automated::post(&mut tx, channel, creator, row.id, &row.name, &body).await {
                Ok(message) => {
                    tx.commit().await?;
                    *posted = Some(message);
                    Ok(Outcome::Done)
                }
                Err(error) if lost_authority(&error) => Ok(lost("post in its channel")),
                Err(error) => Ok(Outcome::Failed(error.message().to_owned())),
            }
        }
        Action::WebhookSend { webhook_id } => {
            let Some(webhook) = webhook_id else {
                return Ok(Outcome::Paused("Its webhook was deleted".into()));
            };
            match manage(&mut *conn, community, creator).await {
                Ok(_) => {}
                Err(error) if lost_authority(&error) => {
                    return Ok(lost("manage this community's webhooks"));
                }
                Err(error) => return Ok(Outcome::Failed(error.message().to_owned())),
            }
            sqlx::query(
                "INSERT INTO webhook_deliveries (webhook_id, event_id) VALUES ($1, $2)
                 ON CONFLICT DO NOTHING",
            )
            .bind(webhook)
            .bind(event)
            .execute(&mut *conn)
            .await?;
            Ok(Outcome::Done)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn phrases(list: &[&str]) -> Vec<String> {
        list.iter().map(|p| (*p).to_owned()).collect()
    }

    #[test]
    fn only_refusals_mean_lost_authority() {
        use axum::http::StatusCode;
        assert!(lost_authority(&ApiError::forbidden()));
        assert!(lost_authority(&ApiError::not_found()));
        assert!(!lost_authority(&permissions::community_suspended()));
        assert!(!lost_authority(&permissions::community_deleting()));
        assert!(!lost_authority(&ApiError::internal("connection reset")));
        assert!(!lost_authority(&ApiError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "unavailable",
            "busy"
        )));
    }

    #[test]
    fn words_and_phrases_match_whole_words() {
        let watch = phrases(&["supply drop", "medic"]);
        assert!(matches(&watch, "Supply-drop at 2100!"));
        assert!(matches(&watch, "need a MEDIC now"));
        assert!(matches(&watch, "medic"));
        assert!(!matches(&watch, "resupply dropped"));
        assert!(!matches(&watch, "medics inbound"));
        assert!(!matches(&watch, "drop supply"));
        assert!(!matches(&watch, ""));
        assert!(!matches(&phrases(&["!!"]), "!! hello"));
        assert!(matches(&phrases(&["Café"]), "au café ce soir"));
    }
}
