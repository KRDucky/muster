//! Shared setup for library tests that need the database and a media
//! engine. Run them only against a dedicated test database.

use std::sync::Arc;

use uuid::Uuid;

use crate::{AppState, api::ApiResult, media::Media};

/// An `AppState` on `DATABASE_URL` (migrated), with voice on a media engine
/// listening on `ports`.
pub(crate) async fn with_voice(
    ports: std::ops::RangeInclusive<u16>,
) -> anyhow::Result<(AppState, Arc<Media>)> {
    let pool = sqlx::postgres::PgPoolOptions::new()
        .connect(&std::env::var("DATABASE_URL")?)
        .await?;
    sqlx::migrate!("./migrations").run(&pool).await?;
    let ip: std::net::IpAddr = "127.0.0.1".parse()?;
    let media =
        Arc::new(Media::start(crate::media::Settings::new(ip, None, ports, 1)?).await?);
    let storage = opendal::Operator::new(opendal::services::Memory::default())?;
    let state = AppState::new(pool, storage, Uuid::now_v7(), vec![])
        .await?
        .with_media(Some(media.clone()));
    Ok((state, media))
}

/// A user who owns a community with two voice channels. The owner passes
/// every permission check.
pub(crate) struct Seeded {
    pub(crate) owner: Uuid,
    pub(crate) community: Uuid,
    pub(crate) a: Uuid,
    pub(crate) b: Uuid,
}

/// Inserts a fresh `Seeded`.
pub(crate) async fn seed(state: &AppState) -> anyhow::Result<Seeded> {
    let (owner, community, a, b) = (
        Uuid::now_v7(),
        Uuid::now_v7(),
        Uuid::now_v7(),
        Uuid::now_v7(),
    );
    // The tail of a v7 id is random; its head is the clock.
    let random = owner.simple().to_string();
    let name = format!("t{}", &random[13..]);
    let mut tx = state.db.begin().await?;
    sqlx::query("INSERT INTO users (id, username, display_name) VALUES ($1, $2, $2)")
        .bind(owner)
        .bind(&name[..20])
        .execute(&mut *tx)
        .await?;
    sqlx::query(
        "INSERT INTO communities (id, name, tag, description, owner_id) VALUES ($1, $2, 'TEST', '', $3)",
    )
    .bind(community)
    .bind(&name[..12])
    .bind(owner)
    .execute(&mut *tx)
    .await?;
    sqlx::query("INSERT INTO community_members (community_id, user_id) VALUES ($1, $2)")
        .bind(community)
        .bind(owner)
        .execute(&mut *tx)
        .await?;
    for (position, channel) in [a, b].into_iter().enumerate() {
        sqlx::query(
            "INSERT INTO channels (id, community_id, type, name, position)
             VALUES ($1, $2, 'voice', $3, $4)",
        )
        .bind(channel)
        .bind(community)
        .bind(format!("voice {position}"))
        .bind(i32::try_from(position)?)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    Ok(Seeded {
        owner,
        community,
        a,
        b,
    })
}

/// An API answer as a test error, keeping its message.
pub(crate) fn api<T>(answer: ApiResult<T>) -> anyhow::Result<T> {
    answer.map_err(|error| anyhow::anyhow!("{}: {}", error.status(), error.message()))
}
