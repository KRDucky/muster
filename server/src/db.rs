use anyhow::{Context, Result};
use sqlx::PgPool;
use uuid::Uuid;

pub async fn initialize(pool: &PgPool) -> Result<Uuid> {
    sqlx::migrate!("./migrations")
        .run(pool)
        .await
        .context("Database migration failed")?;

    sqlx::query("INSERT INTO instance_identity (id) VALUES ($1) ON CONFLICT (singleton) DO NOTHING")
        .bind(Uuid::now_v7())
        .execute(pool)
        .await
        .context("Instance identity initialization failed")?;

    sqlx::query_scalar("SELECT id FROM instance_identity WHERE singleton")
        .fetch_one(pool)
        .await
        .context("Instance identity lookup failed")
}

#[cfg(test)]
mod tests {
    use super::*;
    use sqlx::postgres::PgPoolOptions;

    #[tokio::test]
    #[ignore = "requires a dedicated PostgreSQL test database"]
    async fn identity_survives_reinitialization() -> Result<()> {
        let url = std::env::var("DATABASE_URL")?;
        let pool = PgPoolOptions::new().connect(&url).await?;
        let first = initialize(&pool).await?;
        pool.close().await;

        let pool = PgPoolOptions::new().connect(&url).await?;
        let second = initialize(&pool).await?;
        assert_eq!(first, second);
        assert_eq!(first.get_version_num(), 7);
        let count: i64 = sqlx::query_scalar("SELECT count(*) FROM instance_identity")
            .fetch_one(&pool)
            .await?;
        assert_eq!(count, 1);
        Ok(())
    }
}
