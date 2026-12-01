use anyhow::{Context, Result};
use sqlx::PgPool;
use uuid::Uuid;

pub async fn initialize(pool: &PgPool) -> Result<Uuid> {
    sqlx::migrate!("./migrations")
        .run(pool)
        .await
        .context("Database migration failed")?;

    sqlx::query(
        "INSERT INTO instance_identity (id) VALUES ($1) ON CONFLICT (singleton) DO NOTHING",
    )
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
    use muster_server::users::{self, NewUser};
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

#[cfg(test)]
mod user_tests {
    use super::*;
    use muster_server::users::{self, NewUser};
    use sqlx::postgres::PgPoolOptions;

    #[tokio::test]
    #[ignore = "requires a dedicated PostgreSQL test database"]
    async fn user_account_roundtrip() -> Result<()> {
        let pool = PgPoolOptions::new()
            .connect(&std::env::var("DATABASE_URL")?)
            .await?;
        initialize(&pool).await?;

        let suffix = Uuid::now_v7().simple().to_string();
        let username = format!("test_{}", &suffix[12..]);
        let input = NewUser {
            username: username.to_uppercase(),
            display_name: "Test User".into(),
            email: Some(format!("{username}@example.invalid")),
        };
        let user = users::create(&pool, &input).await?;
        assert_eq!(user.username, username);
        assert_eq!(user.id.get_version_num(), 7);
        assert_eq!(user.status, "active");
        assert!(!user.is_instance_admin);
        assert_eq!(users::find_by_id(&pool, user.id).await?.unwrap().id, user.id);
        assert_eq!(
            users::find_by_username(&pool, &input.username)
                .await?
                .unwrap()
                .id,
            user.id
        );
        assert!(matches!(
            users::create(&pool, &input).await,
            Err(sqlx::Error::Database(error)) if error.is_unique_violation()
        ));
        sqlx::query("DELETE FROM users WHERE id = $1")
            .bind(user.id)
            .execute(&pool)
            .await?;
        Ok(())
    }
}
