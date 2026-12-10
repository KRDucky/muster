use anyhow::{Result, anyhow, ensure};
use serde::Serialize;
use sha2::{Digest, Sha256};
use sqlx::{PgConnection, PgPool, Postgres, Transaction};
use std::{net::IpAddr, time::Duration};
use time::OffsetDateTime;
use uuid::Uuid;

use super::address_tags;

/// Sessions last seven days from sign-in; they do not slide.
pub const SESSION_SECONDS: u32 = 7 * 24 * 60 * 60;

/// Most unexpired sessions one account may hold. Signing in beyond this
/// revokes the oldest, so a script cannot grow the table without bound.
pub const MAX_ACTIVE_SESSIONS: i64 = 50;

fn token_hash(token: &str) -> Vec<u8> {
    Sha256::digest(token.as_bytes()).to_vec()
}

/// Trusted callers must authenticate the user before issuing a session.
pub async fn issue_session(
    pool: &PgPool,
    user_id: Uuid,
    user_agent: Option<&str>,
    ip_address: Option<IpAddr>,
) -> Result<String> {
    let mut tx = pool.begin().await?;
    let token = issue_session_in(&mut tx, user_id, user_agent, ip_address).await?;
    tx.commit().await?;
    Ok(token)
}

/// As `issue_session`, inside the caller's transaction, so a session and
/// whatever authenticated it (a spent ticket, a new account) commit together.
pub async fn issue_session_in(
    tx: &mut PgConnection,
    user_id: Uuid,
    user_agent: Option<&str>,
    ip_address: Option<IpAddr>,
) -> Result<String> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|error| anyhow!("Random source failed: {error}"))?;
    let token = hex::encode(bytes);
    let user_agent = user_agent.map(|agent| agent.chars().take(256).collect::<String>());
    let tags = match ip_address {
        Some(ip) => Some(address_tags::tags(&address_tags::key(&mut *tx).await?, ip)),
        None => None,
    };
    sqlx::query_scalar::<_, Uuid>("SELECT id FROM users WHERE id = $1 FOR UPDATE")
        .bind(user_id)
        .fetch_optional(&mut *tx)
        .await?;
    let result = sqlx::query(
        "INSERT INTO user_sessions (id, user_id, token_hash, expires_at, user_agent, ip_address,
                                    address_tag, network_tag)
         SELECT $1, users.id, $2, now() + make_interval(secs => $4), $5, $6::text::inet, $7, $8
         FROM users
         WHERE users.id = $3 AND users.status = 'active'
           -- An account needs a way to sign in: a password, Steam or a key.
           AND (EXISTS (SELECT 1 FROM user_credentials c WHERE c.user_id = users.id)
                OR EXISTS (SELECT 1 FROM user_steam_identities s WHERE s.user_id = users.id)
                OR EXISTS (SELECT 1 FROM user_keys k WHERE k.user_id = users.id))",
    )
    .bind(Uuid::now_v7())
    .bind(token_hash(&token))
    .bind(user_id)
    .bind(f64::from(SESSION_SECONDS))
    .bind(user_agent)
    .bind(ip_address.map(|ip| ip.to_string()))
    .bind(tags.map(|tags| tags.address.to_vec()))
    .bind(tags.map(|tags| tags.network.to_vec()))
    .execute(&mut *tx)
    .await?;
    ensure!(
        result.rows_affected() == 1,
        "Account is not eligible for a session"
    );
    sqlx::query(
        "UPDATE user_sessions SET revoked_at = now()
         WHERE id IN (
             SELECT id FROM user_sessions
             WHERE user_id = $1 AND revoked_at IS NULL AND expires_at > now()
             ORDER BY created_at DESC, id DESC OFFSET $2
         )",
    )
    .bind(user_id)
    .bind(MAX_ACTIVE_SESSIONS)
    .execute(&mut *tx)
    .await?;
    Ok(token)
}

/// The account and session behind a valid token.
#[derive(Clone, Copy, Debug, PartialEq, Eq, sqlx::FromRow)]
pub struct Principal {
    pub user_id: Uuid,
    pub session_id: Uuid,
    pub is_instance_admin: bool,
    /// A bot account (`bots`), which may not use account and identity routes.
    pub is_bot: bool,
}

/// Session tokens are 32 random bytes, hex encoded.
pub fn is_well_formed_token(token: &str) -> bool {
    token.len() == 64 && token.bytes().all(|byte| byte.is_ascii_hexdigit())
}

/// Resolves a token to its account. Expired and revoked sessions, and every
/// session of a suspended or disabled account, resolve to `None`; so do the
/// tokens of bots whose owner is not active.
pub async fn resolve_session(pool: &PgPool, token: &str) -> Result<Option<Principal>> {
    if !is_well_formed_token(token) {
        return Ok(None);
    }
    // `last_used_at` is refreshed at most every five minutes, so authenticated
    // requests do not each cost a write.
    let principal = sqlx::query_as(
        "WITH found AS (
             SELECT s.id AS session_id, u.id AS user_id, u.is_instance_admin, s.last_used_at,
                    u.bot_owner_id IS NOT NULL AS is_bot
             FROM user_sessions s JOIN users u ON u.id = s.user_id
             WHERE s.token_hash = $1 AND s.revoked_at IS NULL
             AND s.expires_at > now() AND u.status = 'active'
             AND (u.bot_owner_id IS NULL
                  OR EXISTS (SELECT 1 FROM users o
                             WHERE o.id = u.bot_owner_id AND o.status = 'active'))
         ), touched AS (
             UPDATE user_sessions SET last_used_at = now()
             WHERE id IN (SELECT session_id FROM found
                          WHERE last_used_at < now() - interval '5 minutes')
         )
         SELECT user_id, session_id, is_instance_admin, is_bot FROM found",
    )
    .bind(token_hash(token))
    .fetch_optional(pool)
    .await?;
    Ok(principal)
}

pub async fn revoke_session(pool: &PgPool, token: &str) -> Result<()> {
    if !is_well_formed_token(token) {
        return Ok(());
    }
    sqlx::query(
        "UPDATE user_sessions SET revoked_at = now()
         WHERE token_hash = $1 AND revoked_at IS NULL",
    )
    .bind(token_hash(token))
    .execute(pool)
    .await?;
    Ok(())
}

/// One of the caller's own sessions, as shown in device management.
#[derive(Debug, Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct SessionInfo {
    pub id: Uuid,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339")]
    pub last_used_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339")]
    pub expires_at: OffsetDateTime,
    pub user_agent: Option<String>,
    /// Client address at sign-in, after trusted-proxy resolution.
    pub ip_address: Option<String>,
    pub current: bool,
}

/// The account's unexpired, unrevoked sessions, most recently used first.
/// Bounded by `MAX_ACTIVE_SESSIONS`.
pub async fn list_sessions(
    pool: &PgPool,
    principal: &Principal,
) -> Result<Vec<SessionInfo>, sqlx::Error> {
    sqlx::query_as(
        "SELECT id, created_at, last_used_at, expires_at, user_agent,
                host(ip_address) AS ip_address, id = $2 AS current
         FROM user_sessions
         WHERE user_id = $1 AND revoked_at IS NULL AND expires_at > now()
         ORDER BY last_used_at DESC, id DESC",
    )
    .bind(principal.user_id)
    .bind(principal.session_id)
    .fetch_all(pool)
    .await
}

/// Revokes one of the account's own sessions. Returns `false` when no such
/// active session belongs to the account.
pub async fn revoke_own_session(
    pool: &PgPool,
    user_id: Uuid,
    session_id: Uuid,
) -> Result<bool, sqlx::Error> {
    let result = sqlx::query(
        "UPDATE user_sessions SET revoked_at = now()
         WHERE id = $1 AND user_id = $2 AND revoked_at IS NULL AND expires_at > now()",
    )
    .bind(session_id)
    .bind(user_id)
    .execute(pool)
    .await?;
    Ok(result.rows_affected() == 1)
}

/// Revokes every active session of an account except `keep`.
pub async fn revoke_all_sessions(
    tx: &mut Transaction<'_, Postgres>,
    user_id: Uuid,
    keep: Option<Uuid>,
) -> Result<u64, sqlx::Error> {
    let result = sqlx::query(
        "UPDATE user_sessions SET revoked_at = now()
         WHERE user_id = $1 AND revoked_at IS NULL AND ($2::uuid IS NULL OR id <> $2)",
    )
    .bind(user_id)
    .bind(keep)
    .execute(&mut **tx)
    .await?;
    Ok(result.rows_affected())
}

/// Deletes sessions that expired or were revoked more than a day ago.
/// They can never authenticate again; the grace day only aids debugging.
pub async fn purge_stale_sessions(pool: &PgPool) -> Result<u64, sqlx::Error> {
    let mut total = 0;
    loop {
        let deleted = sqlx::query(
            "DELETE FROM user_sessions WHERE id IN (
                 SELECT id FROM user_sessions
                 WHERE expires_at < now() - interval '1 day'
                    OR revoked_at < now() - interval '1 day'
                 LIMIT 1000
             )",
        )
        .execute(pool)
        .await?
        .rows_affected();
        total += deleted;
        if deleted < 1000 {
            return Ok(total);
        }
    }
}

/// Runs `purge_stale_sessions` hourly for the life of the process.
pub async fn run_session_cleanup(pool: PgPool) {
    let mut interval = tokio::time::interval(Duration::from_secs(60 * 60));
    loop {
        interval.tick().await;
        match purge_stale_sessions(&pool).await {
            Ok(0) => {}
            Ok(count) => tracing::info!(count, "Purged stale sessions"),
            Err(error) => tracing::warn!(%error, "Session cleanup failed"),
        }
        match address_tags::tag_untagged_sessions(&pool).await {
            Ok(0) => {}
            Ok(count) => tracing::info!(count, "Tagged sessions from before address tags"),
            Err(error) => tracing::warn!(%error, "Tagging sessions failed"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auth::hash_password;
    use crate::users::{self, NewUser};
    use sqlx::postgres::PgPoolOptions;

    async fn test_user(pool: &PgPool, prefix: &str) -> Result<Uuid> {
        let suffix = Uuid::now_v7().simple().to_string();
        let user = users::create(
            pool,
            &NewUser {
                username: format!("{prefix}_{}", &suffix[20..]),
                display_name: "Auth Test".into(),
                email: None,
            },
        )
        .await?;
        Ok(user.id)
    }

    async fn add_credentials(pool: &PgPool, user_id: Uuid) -> Result<()> {
        let hash = hash_password("a lengthy test passphrase".into()).await?;
        sqlx::query("INSERT INTO user_credentials (user_id, password_hash) VALUES ($1, $2)")
            .bind(user_id)
            .bind(hash)
            .execute(pool)
            .await?;
        Ok(())
    }

    #[tokio::test]
    #[ignore = "requires a dedicated PostgreSQL test database"]
    async fn session_roundtrip() -> Result<()> {
        let pool = PgPoolOptions::new()
            .connect(&std::env::var("DATABASE_URL")?)
            .await?;
        sqlx::migrate!("./migrations").run(&pool).await?;
        let user_id = test_user(&pool, "auth").await?;

        assert!(issue_session(&pool, user_id, None, None).await.is_err());
        add_credentials(&pool, user_id).await?;

        let token = issue_session(
            &pool,
            user_id,
            Some("Test Agent/1.0"),
            Some("192.0.2.4".parse()?),
        )
        .await?;
        let principal = resolve_session(&pool, &token).await?.unwrap();
        assert_eq!(principal.user_id, user_id);
        assert!(!principal.is_instance_admin);
        assert_eq!(resolve_session(&pool, "invalid").await?, None);
        revoke_session(&pool, &token).await?;
        assert_eq!(resolve_session(&pool, &token).await?, None);

        let token = issue_session(&pool, user_id, None, None).await?;
        sqlx::query(
            "UPDATE user_sessions SET created_at = now() - interval '2 days',
             expires_at = now() - interval '1 day' WHERE token_hash = $1",
        )
        .bind(token_hash(&token))
        .execute(&pool)
        .await?;
        assert_eq!(resolve_session(&pool, &token).await?, None);

        let token = issue_session(&pool, user_id, None, None).await?;
        sqlx::query("UPDATE users SET status = 'suspended' WHERE id = $1")
            .bind(user_id)
            .execute(&pool)
            .await?;
        assert_eq!(resolve_session(&pool, &token).await?, None);
        assert!(issue_session(&pool, user_id, None, None).await.is_err());

        sqlx::query("DELETE FROM users WHERE id = $1")
            .bind(user_id)
            .execute(&pool)
            .await?;
        Ok(())
    }

    #[tokio::test]
    #[ignore = "requires a dedicated PostgreSQL test database"]
    async fn last_used_is_touched_and_sessions_are_capped() -> Result<()> {
        let pool = PgPoolOptions::new()
            .connect(&std::env::var("DATABASE_URL")?)
            .await?;
        sqlx::migrate!("./migrations").run(&pool).await?;
        let user_id = test_user(&pool, "cap").await?;
        add_credentials(&pool, user_id).await?;

        let first = issue_session(&pool, user_id, None, None).await?;
        sqlx::query("UPDATE user_sessions SET last_used_at = now() - interval '1 hour' WHERE token_hash = $1")
            .bind(token_hash(&first))
            .execute(&pool)
            .await?;
        let principal = resolve_session(&pool, &first).await?.unwrap();
        let age: f64 = sqlx::query_scalar(
            "SELECT extract(epoch FROM now() - last_used_at)::float8 FROM user_sessions WHERE id = $1",
        )
        .bind(principal.session_id)
        .fetch_one(&pool)
        .await?;
        assert!(age < 60.0, "last_used_at not refreshed: {age}s old");

        for _ in 0..MAX_ACTIVE_SESSIONS {
            issue_session(&pool, user_id, None, None).await?;
        }
        let active: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM user_sessions
             WHERE user_id = $1 AND revoked_at IS NULL AND expires_at > now()",
        )
        .bind(user_id)
        .fetch_one(&pool)
        .await?;
        assert_eq!(active, MAX_ACTIVE_SESSIONS);
        assert_eq!(
            resolve_session(&pool, &first).await?,
            None,
            "oldest revoked"
        );

        sqlx::query(
            "UPDATE user_sessions SET revoked_at = now() - interval '2 days' WHERE user_id = $1",
        )
        .bind(user_id)
        .execute(&pool)
        .await?;
        assert!(purge_stale_sessions(&pool).await? >= 51);
        let remaining: i64 =
            sqlx::query_scalar("SELECT count(*) FROM user_sessions WHERE user_id = $1")
                .bind(user_id)
                .fetch_one(&pool)
                .await?;
        assert_eq!(remaining, 0);

        sqlx::query("DELETE FROM users WHERE id = $1")
            .bind(user_id)
            .execute(&pool)
            .await?;
        Ok(())
    }
}
