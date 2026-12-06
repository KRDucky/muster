//! Delivering the outbox. One background task claims due deliveries with
//! `FOR UPDATE SKIP LOCKED` (so several servers on one database never send
//! the same attempt twice), leases them for a minute, sends them through the
//! shared `outbound` client, then records the result. A delivery that fails
//! is retried with exponential backoff and jitter, up to `MAX_ATTEMPTS`
//! attempts, and then marked failed. The task idles when nothing is due.

use std::time::Duration;

use futures_util::future::join_all;
use reqwest::header::CONTENT_TYPE;
use time::OffsetDateTime;
use uuid::Uuid;

use super::signing;
use crate::{AppState, outbound};

/// Deliveries claimed per round.
pub const BATCH: i64 = 20;
/// Attempts before a delivery is marked failed.
pub const MAX_ATTEMPTS: i32 = 8;
/// How long a claimed delivery is reserved; longer than the client timeout.
const LEASE_SECONDS: i32 = 60;
const FIRST_RETRY: Duration = Duration::from_secs(30);
const LONGEST_RETRY: Duration = Duration::from_secs(6 * 60 * 60);
/// Delivered and failed events are kept this long for the delivery log.
const KEEP_DAYS: i32 = 7;
const IDLE: Duration = Duration::from_secs(5);

/// The wait before attempt `attempts + 1`: 30 s doubling per attempt, at
/// most six hours, then ±20% so that receivers that were down together are
/// not retried together.
pub fn backoff(attempts: i32, jitter: f64) -> Duration {
    let exponent = u32::try_from(attempts.saturating_sub(1).clamp(0, 30)).unwrap_or(30);
    let base = FIRST_RETRY
        .saturating_mul(2u32.saturating_pow(exponent))
        .min(LONGEST_RETRY);
    base.mul_f64(1.0 + 0.4 * (jitter.clamp(0.0, 1.0) - 0.5))
}

fn random_unit() -> f64 {
    let mut bytes = [0u8; 4];
    match getrandom::fill(&mut bytes) {
        Ok(()) => f64::from(u32::from_le_bytes(bytes)) / f64::from(u32::MAX),
        Err(_) => 0.5,
    }
}

#[derive(sqlx::FromRow)]
struct Claimed {
    webhook_id: Uuid,
    event_id: Uuid,
    attempts: i32,
    url: String,
    secret: Vec<u8>,
    body: String,
}

/// What an attempt came to: the HTTP status if there was a response, and
/// what went wrong if it was not a success.
struct Outcome {
    status: Option<u16>,
    error: Option<String>,
}

/// Claims and sends one batch of due deliveries. Returns how many it
/// claimed.
pub async fn deliver_due(state: &AppState) -> Result<usize, sqlx::Error> {
    let claimed: Vec<Claimed> = sqlx::query_as(
        "WITH due AS (
             SELECT webhook_id, event_id FROM webhook_deliveries
             WHERE status = 'pending' AND next_attempt_at <= now()
             ORDER BY next_attempt_at LIMIT $1
             FOR UPDATE SKIP LOCKED
         ), claimed AS (
             UPDATE webhook_deliveries d
             SET attempts = d.attempts + 1,
                 next_attempt_at = now() + make_interval(secs => $2),
                 updated_at = now()
             FROM due
             WHERE d.webhook_id = due.webhook_id AND d.event_id = due.event_id
             RETURNING d.webhook_id, d.event_id, d.attempts
         )
         SELECT c.webhook_id, c.event_id, c.attempts, w.url, w.secret, e.envelope::text AS body
         FROM claimed c
         JOIN outgoing_webhooks w ON w.id = c.webhook_id
         JOIN outbox_events e ON e.id = c.event_id",
    )
    .bind(BATCH)
    .bind(f64::from(LEASE_SECONDS))
    .fetch_all(&state.db)
    .await?;
    let count = claimed.len();
    let outcomes = join_all(claimed.iter().map(|delivery| send(state, delivery))).await;
    for (delivery, outcome) in claimed.iter().zip(outcomes) {
        record(state, delivery, outcome).await?;
    }
    Ok(count)
}

async fn send(state: &AppState, delivery: &Claimed) -> Outcome {
    let refused = || Outcome {
        status: None,
        error: Some("The address does not resolve to a public IP address".into()),
    };
    let Ok(url) = reqwest::Url::parse(&delivery.url) else {
        return Outcome {
            status: None,
            error: Some("The address is not valid".into()),
        };
    };
    if outbound::check(&url, state.outbound_allow_local).is_err() {
        return refused();
    }
    let id = delivery.event_id.to_string();
    let timestamp = OffsetDateTime::now_utc().unix_timestamp();
    let body = delivery.body.as_bytes();
    let result = state
        .outbound
        .post(url)
        .header(CONTENT_TYPE, "application/json")
        .header("webhook-id", &id)
        .header("webhook-timestamp", timestamp.to_string())
        .header(
            "webhook-signature",
            signing::signature(&delivery.secret, &id, timestamp, body),
        )
        .body(delivery.body.clone())
        .send()
        .await;
    match result {
        Ok(response) if response.status().is_success() => Outcome {
            status: Some(response.status().as_u16()),
            error: None,
        },
        Ok(response) => Outcome {
            status: Some(response.status().as_u16()),
            error: Some(format!(
                "The receiver answered HTTP {}",
                response.status().as_u16()
            )),
        },
        Err(error) if outbound::refused(&error) => refused(),
        Err(error) if error.is_timeout() => Outcome {
            status: None,
            error: Some("The receiver did not answer within 10 seconds".into()),
        },
        Err(_) => Outcome {
            status: None,
            error: Some("Could not connect to the receiver".into()),
        },
    }
}

async fn record(state: &AppState, delivery: &Claimed, outcome: Outcome) -> Result<(), sqlx::Error> {
    let status = match (&outcome.error, delivery.attempts >= MAX_ATTEMPTS) {
        (None, _) => "delivered",
        (Some(_), true) => "failed",
        (Some(_), false) => "pending",
    };
    let retry = backoff(delivery.attempts, random_unit());
    sqlx::query(
        "UPDATE webhook_deliveries
         SET status = $3, last_status = $4, last_error = $5, updated_at = now(),
             next_attempt_at = now() + make_interval(secs => $6)
         WHERE webhook_id = $1 AND event_id = $2",
    )
    .bind(delivery.webhook_id)
    .bind(delivery.event_id)
    .bind(status)
    .bind(outcome.status.map(i32::from))
    .bind(outcome.error)
    .bind(retry.as_secs_f64())
    .execute(&state.db)
    .await?;
    Ok(())
}

/// Deletes events older than a week once none of their deliveries is
/// pending; deliveries go with them.
pub async fn purge(state: &AppState) -> Result<u64, sqlx::Error> {
    Ok(sqlx::query(
        "DELETE FROM outbox_events e
         WHERE e.created_at < now() - make_interval(days => $1)
           AND NOT EXISTS (SELECT 1 FROM webhook_deliveries d
                           WHERE d.event_id = e.id AND d.status = 'pending')
           AND NOT EXISTS (SELECT 1 FROM automation_runs r
                           WHERE r.event_id = e.id AND r.status = 'pending')",
    )
    .bind(KEEP_DAYS)
    .execute(&state.db)
    .await?
    .rows_affected())
}

/// The event task: runs triggered automations, sends due deliveries
/// (including those automations queued), and purges old events hourly.
pub async fn run(state: AppState) {
    let mut last_purge = tokio::time::Instant::now();
    loop {
        let automated = match crate::automations::run_due(&state).await {
            Ok(ran) => ran as i64 == crate::automations::BATCH,
            Err(error) => {
                tracing::warn!(%error, "automation run failed");
                false
            }
        };
        let busy = match deliver_due(&state).await {
            Ok(claimed) => claimed as i64 == BATCH,
            Err(error) => {
                tracing::warn!(%error, "webhook delivery failed");
                false
            }
        } || automated;
        if last_purge.elapsed() > Duration::from_secs(60 * 60) {
            last_purge = tokio::time::Instant::now();
            if let Err(error) = purge(&state).await {
                tracing::warn!(%error, "webhook event cleanup failed");
            }
        }
        if !busy {
            tokio::time::sleep(IDLE).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backoff_doubles_up_to_six_hours_with_jitter() {
        assert_eq!(backoff(1, 0.5), Duration::from_secs(30));
        assert_eq!(backoff(2, 0.5), Duration::from_secs(60));
        assert_eq!(backoff(4, 0.5), Duration::from_secs(240));
        assert_eq!(backoff(20, 0.5), LONGEST_RETRY);
        assert_eq!(backoff(0, 0.5), Duration::from_secs(30));
        assert_eq!(backoff(1, 0.0), Duration::from_secs(24));
        assert_eq!(backoff(1, 1.0), Duration::from_secs(36));
        let jittered = backoff(3, random_unit());
        assert!((Duration::from_secs(96)..=Duration::from_secs(144)).contains(&jittered));
    }
}
