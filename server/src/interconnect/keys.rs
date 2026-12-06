//! The instance's Ed25519 signing keys and the statement that hands trust
//! from one key to the next (INTERCONNECT.md §5, "Instance identity").
//!
//! `instanceId` is the identity; the active key proves it. Keys are created
//! only when an administrator turns Interconnect on. A scheduled rotation
//! keeps the old key published for [`RETIRING_OVERLAP`] and has it sign
//! [`continuity_message`] naming the new key, so peers can move their pin
//! without an administrator. A rotation after a compromise revokes every key
//! still valid at once and signs nothing; peers must then re-approve the
//! instance.

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use serde::Serialize;
use sqlx::{PgPool, Postgres, Transaction};
use time::{Duration, OffsetDateTime};
use uuid::Uuid;

/// How long a key replaced by a scheduled rotation stays valid.
pub const RETIRING_OVERLAP: Duration = Duration::days(7);

const CONTINUITY_DOMAIN: &str = "muster-interconnect-key-rotation-v1";

/// A new key from 32 bytes of operating-system randomness.
pub(crate) fn generate() -> anyhow::Result<SigningKey> {
    let mut seed = [0u8; 32];
    getrandom::fill(&mut seed).map_err(|error| anyhow::anyhow!("{error}"))?;
    Ok(SigningKey::from_bytes(&seed))
}

/// The exact bytes the previous key signs when it hands over to `new`.
pub fn continuity_message(
    instance_id: Uuid,
    previous: Uuid,
    new: Uuid,
    new_public: &[u8; 32],
) -> Vec<u8> {
    format!(
        "{CONTINUITY_DOMAIN}\n{instance_id}\n{previous}\n{new}\n{}",
        URL_SAFE_NO_PAD.encode(new_public)
    )
    .into_bytes()
}

/// Whether `signature` is `previous_public`'s continuity statement for `new`.
/// Strict verification: weak (small-order) keys never verify.
pub fn verify_continuity(
    instance_id: Uuid,
    previous_public: &[u8; 32],
    previous: Uuid,
    new: Uuid,
    new_public: &[u8; 32],
    signature: &[u8; 64],
) -> bool {
    let Ok(key) = VerifyingKey::from_bytes(previous_public) else {
        return false;
    };
    key.verify_strict(
        &continuity_message(instance_id, previous, new, new_public),
        &Signature::from_bytes(signature),
    )
    .is_ok()
}

/// A key as peers see it. Never carries the private half.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PublishedKey {
    pub id: Uuid,
    pub algorithm: &'static str,
    pub public_key: String,
    pub status: String,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339::option")]
    pub retires_at: Option<OffsetDateTime>,
    pub continuity: Option<Continuity>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Continuity {
    pub previous_key_id: Uuid,
    pub signature: String,
}

#[derive(sqlx::FromRow)]
struct KeyRow {
    id: Uuid,
    public_key: Vec<u8>,
    status: String,
    created_at: OffsetDateTime,
    retires_at: Option<OffsetDateTime>,
    previous_key_id: Option<Uuid>,
    continuity_signature: Option<Vec<u8>>,
}

/// Keys peers may rely on: the active key and retiring keys still inside
/// their overlap, newest first.
pub(crate) async fn published(db: &PgPool) -> sqlx::Result<Vec<PublishedKey>> {
    let rows: Vec<KeyRow> = sqlx::query_as(
        "SELECT id, public_key, status, created_at, retires_at, previous_key_id, \
                continuity_signature \
         FROM instance_keys \
         WHERE status = 'active' OR (status = 'retiring' AND retires_at > now()) \
         ORDER BY created_at DESC, id DESC",
    )
    .fetch_all(db)
    .await?;
    Ok(rows
        .into_iter()
        .map(|row| PublishedKey {
            id: row.id,
            algorithm: "ed25519",
            public_key: URL_SAFE_NO_PAD.encode(&row.public_key),
            status: row.status,
            created_at: row.created_at,
            retires_at: row.retires_at,
            continuity: row.previous_key_id.zip(row.continuity_signature).map(
                |(previous_key_id, signature)| Continuity {
                    previous_key_id,
                    signature: URL_SAFE_NO_PAD.encode(signature),
                },
            ),
        })
        .collect())
}

/// The active key's id, creating the first key if there is none. The caller
/// holds the `instance_settings` row lock, so concurrent calls make one key.
pub(crate) async fn ensure_active(tx: &mut Transaction<'_, Postgres>) -> anyhow::Result<Uuid> {
    if let Some(id) = sqlx::query_scalar("SELECT id FROM instance_keys WHERE status = 'active'")
        .fetch_optional(&mut **tx)
        .await?
    {
        return Ok(id);
    }
    let key = generate()?;
    let id = Uuid::now_v7();
    insert(tx, id, &key, None).await?;
    Ok(id)
}

/// Replaces the active key and returns the new key's id. A scheduled rotation
/// (`compromised == false`) keeps the old key for [`RETIRING_OVERLAP`] and
/// has it sign the hand-over. A compromised rotation revokes the active key
/// and any retiring keys at once and signs nothing. Fails if there is no
/// active key.
pub(crate) async fn rotate(
    tx: &mut Transaction<'_, Postgres>,
    instance_id: Uuid,
    compromised: bool,
) -> anyhow::Result<Uuid> {
    let (old_id, old_private): (Uuid, Vec<u8>) = sqlx::query_as(
        "SELECT id, private_key FROM instance_keys WHERE status = 'active' FOR UPDATE",
    )
    .fetch_one(&mut **tx)
    .await?;
    if compromised {
        // A compromise usually means a leaked database dump, which holds
        // every key, so retiring keys are revoked with the active one.
        sqlx::query(
            "UPDATE instance_keys SET status = 'revoked', revoked_at = now(), retires_at = NULL \
             WHERE status IN ('active', 'retiring')",
        )
        .execute(&mut **tx)
        .await?;
    } else {
        sqlx::query("UPDATE instance_keys SET status = 'retiring', retires_at = $2 WHERE id = $1")
            .bind(old_id)
            .bind(OffsetDateTime::now_utc() + RETIRING_OVERLAP)
            .execute(&mut **tx)
            .await?;
    }

    let new_key = generate()?;
    let new_id = Uuid::now_v7();
    let continuity = if compromised {
        None
    } else {
        let seed: [u8; 32] = old_private
            .try_into()
            .map_err(|_| anyhow::anyhow!("stored instance key has the wrong length"))?;
        let message = continuity_message(
            instance_id,
            old_id,
            new_id,
            &new_key.verifying_key().to_bytes(),
        );
        Some((
            old_id,
            SigningKey::from_bytes(&seed).sign(&message).to_bytes(),
        ))
    };
    insert(tx, new_id, &new_key, continuity).await?;
    Ok(new_id)
}

async fn insert(
    tx: &mut Transaction<'_, Postgres>,
    id: Uuid,
    key: &SigningKey,
    continuity: Option<(Uuid, [u8; 64])>,
) -> sqlx::Result<()> {
    sqlx::query(
        "INSERT INTO instance_keys \
             (id, public_key, private_key, status, previous_key_id, continuity_signature) \
         VALUES ($1, $2, $3, 'active', $4, $5)",
    )
    .bind(id)
    .bind(key.verifying_key().to_bytes().as_slice())
    .bind(key.to_bytes().as_slice())
    .bind(continuity.map(|(previous, _)| previous))
    .bind(continuity.map(|(_, signature)| signature.to_vec()))
    .execute(&mut **tx)
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const INSTANCE: Uuid = Uuid::from_u128(0x0193_0000_0000_7000_8000_0000_0000_0001);
    const PREVIOUS: Uuid = Uuid::from_u128(0x0193_0000_0000_7000_8000_0000_0000_0002);
    const NEW: Uuid = Uuid::from_u128(0x0193_0000_0000_7000_8000_0000_0000_0003);

    #[test]
    fn continuity_message_is_exact() {
        let message = continuity_message(INSTANCE, PREVIOUS, NEW, &[0u8; 32]);
        assert_eq!(
            message,
            b"muster-interconnect-key-rotation-v1\n\
              01930000-0000-7000-8000-000000000001\n\
              01930000-0000-7000-8000-000000000002\n\
              01930000-0000-7000-8000-000000000003\n\
              AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"
                .to_vec()
        );
    }

    #[test]
    fn continuity_round_trip() {
        let previous = generate().unwrap();
        let new = generate().unwrap();
        let previous_public = previous.verifying_key().to_bytes();
        let new_public = new.verifying_key().to_bytes();
        let signature = previous
            .sign(&continuity_message(INSTANCE, PREVIOUS, NEW, &new_public))
            .to_bytes();
        assert!(verify_continuity(
            INSTANCE,
            &previous_public,
            PREVIOUS,
            NEW,
            &new_public,
            &signature
        ));

        let mut flipped = signature;
        flipped[0] ^= 1;
        assert!(!verify_continuity(
            INSTANCE,
            &previous_public,
            PREVIOUS,
            NEW,
            &new_public,
            &flipped
        ));
        assert!(!verify_continuity(
            PREVIOUS,
            &previous_public,
            PREVIOUS,
            NEW,
            &new_public,
            &signature
        ));
        let mut other_new = new_public;
        other_new[0] ^= 1;
        assert!(!verify_continuity(
            INSTANCE,
            &previous_public,
            PREVIOUS,
            NEW,
            &other_new,
            &signature
        ));
    }

    #[test]
    fn generated_keys_differ() {
        let a = generate().unwrap().verifying_key().to_bytes();
        let b = generate().unwrap().verifying_key().to_bytes();
        assert_ne!(a, b);
    }
}
