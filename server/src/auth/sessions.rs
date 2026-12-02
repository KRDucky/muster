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
    let mut tx = pool.begin().await?;
    sqlx::query_scalar::<_, Uuid>("SELECT id FROM users WHERE id = $1 FOR UPDATE")
        .bind(user_id)
        .fetch_optional(&mut *tx)
        .await?;
    let result = sqlx::query(
        "INSERT INTO user_sessions (id, user_id, token_hash, expires_at)
         SELECT $1, users.id, $2, now() + interval '7 days'
         FROM users JOIN user_credentials ON user_credentials.user_id = users.id
         WHERE users.id = $3 AND users.status = 'active'",
    )
    .bind(Uuid::now_v7())
    .bind(token_hash(&token))
    .bind(user_id)
    .execute(&mut *tx)
    .await?;
    ensure!(
        result.rows_affected() == 1,
        "Account is not eligible for a session"
    );
    tx.commit().await?;
    Ok(token)
}

/// The account behind a valid session.
#[derive(Clone, Copy, Debug, PartialEq, Eq, sqlx::FromRow)]
pub struct Principal {
    pub user_id: Uuid,
    pub is_instance_admin: bool,
}

/// Session tokens are 32 random bytes, hex encoded.
pub fn is_well_formed_token(token: &str) -> bool {
    token.len() == 64 && token.bytes().all(|byte| byte.is_ascii_hexdigit())
}

/// Resolves a token to its account. Expired and revoked sessions, and every
/// session of a suspended or disabled account, resolve to `None`.
pub async fn resolve_session(pool: &PgPool, token: &str) -> Result<Option<Principal>> {
    if !is_well_formed_token(token) {
        return Ok(None);
    }
    let principal = sqlx::query_as(
        "SELECT u.id AS user_id, u.is_instance_admin
         FROM user_sessions s JOIN users u ON u.id = s.user_id
         WHERE s.token_hash = $1 AND s.revoked_at IS NULL
         AND s.expires_at > now() AND u.status = 'active'",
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auth::hash_password;
    use crate::users::{self, NewUser};
    use sqlx::postgres::PgPoolOptions;

    #[tokio::test]
    #[ignore = "requires a dedicated PostgreSQL test database"]
    async fn session_roundtrip() -> Result<()> {
        let pool = PgPoolOptions::new()
            .connect(&std::env::var("DATABASE_URL")?)
            .await?;
        sqlx::migrate!("./migrations").run(&pool).await?;
        let suffix = Uuid::now_v7().simple().to_string();
        let user = users::create(
            &pool,
            &NewUser {
                username: format!("auth_{}", &suffix[12..]),
                display_name: "Auth Test".into(),
                email: None,
            },
        )
        .await?;

        assert!(issue_session(&pool, user.id).await.is_err());
        let hash = hash_password("a lengthy test passphrase".into()).await?;
        sqlx::query("INSERT INTO user_credentials (user_id, password_hash) VALUES ($1, $2)")
            .bind(user.id)
            .bind(hash)
            .execute(&pool)
            .await?;

        let token = issue_session(&pool, user.id).await?;
        assert_eq!(
            resolve_session(&pool, &token).await?,
            Some(Principal {
                user_id: user.id,
                is_instance_admin: false
            })
        );
        assert_eq!(resolve_session(&pool, "invalid").await?, None);
        revoke_session(&pool, &token).await?;
        assert_eq!(resolve_session(&pool, &token).await?, None);

        let token = issue_session(&pool, user.id).await?;
        sqlx::query(
            "UPDATE user_sessions SET created_at = now() - interval '2 days',
             expires_at = now() - interval '1 day' WHERE token_hash = $1",
        )
        .bind(token_hash(&token))
        .execute(&pool)
        .await?;
        assert_eq!(resolve_session(&pool, &token).await?, None);

        let token = issue_session(&pool, user.id).await?;
        sqlx::query("UPDATE users SET status = 'suspended' WHERE id = $1")
            .bind(user.id)
            .execute(&pool)
            .await?;
        assert_eq!(resolve_session(&pool, &token).await?, None);
        assert!(issue_session(&pool, user.id).await.is_err());

        sqlx::query("DELETE FROM users WHERE id = $1")
            .bind(user.id)
            .execute(&pool)
            .await?;
        Ok(())
    }
}
