use anyhow::{Result, anyhow};
use argon2::{
    Argon2,
    password_hash::{PasswordHasher, PasswordVerifier, phc::PasswordHash},
};

/// The one password rule, shared by every route that sets a password.
/// Length is what matters (NIST SP 800-63B); composition rules are not imposed.
pub fn password_problem(password: &str) -> Option<&'static str> {
    if password.chars().count() < 15 {
        Some("Must be at least 15 characters")
    } else if password.len() > 1024 {
        Some("Must be at most 1024 bytes")
    } else {
        None
    }
}

pub async fn hash_password(password: String) -> Result<String> {
    if let Some(problem) = password_problem(&password) {
        anyhow::bail!("Password rejected: {problem}");
    }
    let permit = super::limits::try_hash_slot().ok_or_else(|| anyhow!("Password workers busy"))?;
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        Argon2::default()
            .hash_password(password.as_bytes())
            .map(|hash| hash.to_string())
            .map_err(|error| anyhow!("Password hashing failed: {error}"))
    })
    .await?
}

pub async fn verify_password(password: String, hash: String) -> Result<bool> {
    if password.len() > 1024 {
        return Ok(false);
    }
    let permit = super::limits::try_hash_slot().ok_or_else(|| anyhow!("Password workers busy"))?;
    verify_with_slot(password, hash, permit).await
}

pub(super) async fn verify_with_slot(
    password: String,
    hash: String,
    permit: tokio::sync::OwnedSemaphorePermit,
) -> Result<bool> {
    if password.len() > 1024 {
        return Ok(false);
    }
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        let parsed =
            PasswordHash::new(&hash).map_err(|error| anyhow!("Invalid password hash: {error}"))?;
        Ok(Argon2::default()
            .verify_password(password.as_bytes(), &parsed)
            .is_ok())
    })
    .await?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn password_roundtrip() -> Result<()> {
        let password = "a lengthy test passphrase".to_string();
        let hash = hash_password(password.clone()).await?;
        let second = hash_password(password.clone()).await?;
        assert!(hash.starts_with("$argon2id$"));
        assert_ne!(hash, second);
        assert!(verify_password(password, hash.clone()).await?);
        assert!(!verify_password("wrong password".into(), hash).await?);
        assert!(hash_password("short".into()).await.is_err());
        Ok(())
    }
}
