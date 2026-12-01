use anyhow::{Result, anyhow, ensure};
use sha2::{Digest, Sha256};
use sqlx::PgPool;
use uuid::Uuid;

fn token_hash(token: &str) -> Vec<u8> {
    Sha256::digest(token.as_bytes()).to_vec()
}

/// Trusted callers must authenticate the user before issuing a session.
pub async fn issue_session(pool: &PgPool, user_id: Uuid) -> Result<String> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|error| anyhow!("Random source failed: {error}"))?;
    let token = hex::encode(bytes);
    let result = sqlx::query(
        "INSERT INTO user_sessions (id, user_id, token_hash, expires_at)
         SELECT $1, users.id, $2, now() + interval '7 days'
         FROM users JOIN user_credentials ON user_credentials.user_id = users.id
         WHERE users.id = $3 AND users.status = 'active'",
    )
    .bind(Uuid::now_v7())
    .bind(token_hash(&token))
    .bind(user_id)
    .execute(pool)
    .await?;
    ensure!(
        result.rows_affected() == 1,
        "Account is not eligible for a session"
    );
    Ok(token)
}

pub async fn resolve_session(pool: &PgPool, token: &str) -> Result<Option<Uuid>> {
    if token.len() != 64 || !token.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Ok(None);
    }
    let user_id = sqlx::query_scalar(
        "SELECT s.user_id FROM user_sessions s JOIN users u ON u.id = s.user_id
         WHERE s.token_hash = $1 AND s.revoked_at IS NULL
         AND s.expires_at > now() AND u.status = 'active'",
    )
    .bind(token_hash(token))
    .fetch_optional(pool)
    .await?;
    Ok(user_id)
}

pub async fn revoke_session(pool: &PgPool, token: &str) -> Result<()> {
    if token.len() != 64 {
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
