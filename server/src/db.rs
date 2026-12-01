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
