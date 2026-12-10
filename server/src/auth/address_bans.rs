//! Address bans: sign-in and registration are refused from an address or
//! network tag an administrator has banned. Bans hold only the tag.

use axum::http::StatusCode;
use sqlx::{PgConnection, PgPool};
use std::net::IpAddr;
use uuid::Uuid;

use super::address_tags;
use crate::api::{ApiError, ApiResult};

fn banned() -> ApiError {
    ApiError::new(
        StatusCode::FORBIDDEN,
        "address_banned",
        "This server does not accept sign-ins or registrations from your network",
    )
}

/// The tag key, share-locked until the caller's transaction ends. Setting a
/// ban takes the same row for update, so a ban and a sign-in from its tag
/// cannot pass each other: either the sign-in sees the ban, or the ban waits
/// for the sign-in's session and signs it out.
pub(crate) async fn key_for_check(conn: &mut PgConnection) -> anyhow::Result<Vec<u8>> {
    address_tags::key(&mut *conn).await?;
    Ok(
        sqlx::query_scalar("SELECT key FROM address_tag_key FOR SHARE")
            .fetch_one(&mut *conn)
            .await?,
    )
}

/// As `key_for_check`, for setting a ban.
pub(crate) async fn key_for_ban(conn: &mut PgConnection) -> anyhow::Result<Vec<u8>> {
    address_tags::key(&mut *conn).await?;
    Ok(
        sqlx::query_scalar("SELECT key FROM address_tag_key FOR UPDATE")
            .fetch_one(&mut *conn)
            .await?,
    )
}

/// `403 address_banned` if `client`'s address or network is under an active
/// ban. Run inside the transaction that would create the session or account.
/// The refusal is counted on the ban outside that transaction, which the
/// refusal rolls back.
pub(crate) async fn refuse_banned(
    conn: &mut PgConnection,
    db: &PgPool,
    client: IpAddr,
) -> ApiResult<()> {
    let key = key_for_check(&mut *conn)
        .await
        .map_err(ApiError::internal)?;
    let tags = address_tags::tags(&key, client);
    let ban: Option<Uuid> = sqlx::query_scalar(
        "SELECT id FROM address_bans
         WHERE tag IN ($1, $2) AND lifted_at IS NULL
           AND (expires_at IS NULL OR expires_at > now())
         ORDER BY created_at
         LIMIT 1",
    )
    .bind(&tags.address[..])
    .bind(&tags.network[..])
    .fetch_optional(&mut *conn)
    .await?;
    let Some(ban) = ban else {
        return Ok(());
    };
    // Its own connection, not awaited: the caller's transaction holds one,
    // and waiting for a second could stall a busy pool.
    let db = db.clone();
    tokio::spawn(async move {
        let counted = sqlx::query(
            "UPDATE address_bans SET hits = hits + 1, last_hit_at = now() WHERE id = $1",
        )
        .bind(ban)
        .execute(&db)
        .await;
        if let Err(error) = counted {
            tracing::warn!(%error, "could not count an address ban refusal");
        }
    });
    Err(banned())
}
