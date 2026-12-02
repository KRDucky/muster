//! The administrative audit log. Every administrator action records an entry
//! in the same transaction as the change it describes, so the log cannot
//! disagree with the data.

use sqlx::{Postgres, Transaction};
use uuid::Uuid;

/// Records that `actor` performed `action` on `target` (an account, an
/// invite or the instance itself).
pub async fn record(
    tx: &mut Transaction<'_, Postgres>,
    actor: Uuid,
    target: Uuid,
    action: &str,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO admin_audit (id, actor_id, target_id, action) VALUES ($1, $2, $3, $4)",
    )
    .bind(Uuid::now_v7())
    .bind(actor)
    .bind(target)
    .bind(action)
    .execute(&mut **tx)
    .await?;
    Ok(())
}
