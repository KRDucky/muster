use sqlx::PgPool;
use uuid::Uuid;

use super::{NewUser, User};

pub async fn create(pool: &PgPool, input: &NewUser) -> Result<User, sqlx::Error> {
    let username = input.username.trim().to_ascii_lowercase();
    let email = input.email.as_deref().map(str::trim);

    sqlx::query_as::<_, User>(
        "INSERT INTO users (id, username, display_name, email)
         VALUES ($1, $2, $3, $4)
         RETURNING *",
    )
    .bind(Uuid::now_v7())
    .bind(username)
    .bind(input.display_name.trim())
    .bind(email)
    .fetch_one(pool)
    .await
}

pub async fn find_by_id(pool: &PgPool, id: Uuid) -> Result<Option<User>, sqlx::Error> {
    sqlx::query_as::<_, User>("SELECT * FROM users WHERE id = $1")
        .bind(id)
        .fetch_optional(pool)
        .await
}

pub async fn find_by_username(pool: &PgPool, username: &str) -> Result<Option<User>, sqlx::Error> {
    sqlx::query_as::<_, User>("SELECT * FROM users WHERE username = $1")
        .bind(username.trim().to_ascii_lowercase())
        .fetch_optional(pool)
        .await
}
