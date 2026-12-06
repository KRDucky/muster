//! The transactional outbox. A change that others should hear about calls
//! `emit` inside its own transaction, so the event exists exactly when the
//! change does. `emit` writes the event as the envelope receivers get, one
//! pending delivery per webhook that subscribed to its type, and one pending
//! run per automation it triggers; `deliver` and `automations` act on them
//! after commit.

use serde::Serialize;
use serde_json::Value;
use sqlx::PgConnection;
use time::OffsetDateTime;
use uuid::Uuid;

/// The envelope version; bumped only for changes receivers must handle.
pub const VERSION: u32 = 1;

/// Event types a webhook can subscribe to.
pub const TYPES: &[&str] = &[
    "member.joined",
    "member.left",
    "message.created",
    "rules.accepted",
    "webhook.test",
];

/// What an event is about.
#[derive(Serialize)]
pub struct Resource {
    pub kind: &'static str,
    pub id: Uuid,
}

/// Everything that leaves the server as an event. Receivers deduplicate on
/// `id`, which stays the same on every delivery attempt.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Envelope {
    pub id: Uuid,
    #[serde(rename = "type")]
    pub kind: String,
    pub version: u32,
    #[serde(with = "time::serde::rfc3339")]
    pub occurred_at: OffsetDateTime,
    pub instance_id: Uuid,
    pub community_id: Option<Uuid>,
    pub resource: Resource,
    pub data: Value,
}

/// Records event `kind` about `resource` in `community`, for the webhooks
/// subscribed to it and the automations it triggers; `only` limits it to one
/// webhook (test pings, which trigger no automations). Does nothing when
/// nothing would act on it. Call it in the transaction that made the
/// change.
pub(crate) async fn emit(
    conn: &mut PgConnection,
    instance_id: Uuid,
    community: Uuid,
    kind: &str,
    resource: Resource,
    data: Value,
    only: Option<Uuid>,
) -> Result<(), sqlx::Error> {
    debug_assert!(TYPES.contains(&kind), "{kind} is not an event type");
    let subscribers: Vec<Uuid> = sqlx::query_scalar(
        "SELECT id FROM outgoing_webhooks
         WHERE community_id = $1
           AND CASE WHEN $3::uuid IS NULL THEN $2 = ANY (events) ELSE id = $3 END",
    )
    .bind(community)
    .bind(kind)
    .bind(only)
    .fetch_all(&mut *conn)
    .await?;
    let runs = match only {
        None => crate::automations::triggered(conn, community, kind, &data).await?,
        Some(_) => Vec::new(),
    };
    if subscribers.is_empty() && runs.is_empty() {
        return Ok(());
    }
    let envelope = Envelope {
        id: Uuid::now_v7(),
        kind: kind.to_owned(),
        version: VERSION,
        occurred_at: OffsetDateTime::now_utc(),
        instance_id,
        community_id: Some(community),
        resource,
        data,
    };
    sqlx::query(
        "INSERT INTO outbox_events (id, community_id, type, envelope) VALUES ($1, $2, $3, $4)",
    )
    .bind(envelope.id)
    .bind(community)
    .bind(kind)
    .bind(sqlx::types::Json(&envelope))
    .execute(&mut *conn)
    .await?;
    sqlx::query(
        "INSERT INTO webhook_deliveries (webhook_id, event_id)
         SELECT unnest($1::uuid[]), $2",
    )
    .bind(&subscribers)
    .bind(envelope.id)
    .execute(&mut *conn)
    .await?;
    sqlx::query(
        "INSERT INTO automation_runs (automation_id, event_id) SELECT unnest($1::uuid[]), $2",
    )
    .bind(&runs)
    .bind(envelope.id)
    .execute(&mut *conn)
    .await?;
    Ok(())
}

/// `member.joined` or `member.left` for `user`, with how (`via` or
/// `reason`).
pub(crate) async fn member(
    conn: &mut PgConnection,
    instance_id: Uuid,
    community: Uuid,
    user: Uuid,
    kind: &str,
    how: (&str, &str),
) -> Result<(), sqlx::Error> {
    let username: Option<String> = sqlx::query_scalar("SELECT username FROM users WHERE id = $1")
        .bind(user)
        .fetch_optional(&mut *conn)
        .await?;
    let mut data = serde_json::json!({ "userId": user, "username": username });
    data[how.0] = Value::from(how.1);
    emit(
        conn,
        instance_id,
        community,
        kind,
        Resource {
            kind: "member",
            id: user,
        },
        data,
        None,
    )
    .await
}
