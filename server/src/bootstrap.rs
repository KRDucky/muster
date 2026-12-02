use crate::auth::hash_password;
use anyhow::{Result, ensure};
use sqlx::PgPool;
use std::io::{self, BufRead, IsTerminal};
use uuid::Uuid;

/// `muster-server create-admin`: creates the first instance administrator.
pub async fn run(pool: &PgPool) -> Result<()> {
    ensure!(
        !io::stdin().is_terminal(),
        "Use bash scripts/create-admin.sh to enter credentials securely"
    );
    let (username, password) = read_credentials()?;
    let id = create_first_admin(pool, &username, password).await?;
    println!("Administrator created: {username} ({id})");
    Ok(())
}

fn read_credentials() -> Result<(String, String)> {
    let stdin = io::stdin();
    let mut lines = stdin.lock().lines();
    let username = lines.next().transpose()?.unwrap_or_default();
    let password = lines.next().transpose()?.unwrap_or_default();
    Ok((username, password))
}

async fn create_first_admin(pool: &PgPool, username: &str, password: String) -> Result<Uuid> {
    let username = username.trim().to_ascii_lowercase();
    ensure!(
        (3..=32).contains(&username.len())
            && username
                .bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_'),
        "Username must contain 3 to 32 lowercase letters, digits or underscores"
    );
    let hash = hash_password(password).await?;
    let mut tx = pool.begin().await?;
    sqlx::query("LOCK TABLE users IN SHARE ROW EXCLUSIVE MODE")
        .execute(&mut *tx)
        .await?;
    let exists: bool =
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM users WHERE is_instance_admin)")
            .fetch_one(&mut *tx)
            .await?;
    ensure!(!exists, "An instance administrator already exists");

    let id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO users (id, username, display_name, is_instance_admin)
         VALUES ($1, $2, $2, true)",
    )
    .bind(id)
    .bind(&username)
    .execute(&mut *tx)
    .await?;
    sqlx::query("INSERT INTO user_credentials (user_id, password_hash) VALUES ($1, $2)")
        .bind(id)
        .bind(hash)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(id)
}
