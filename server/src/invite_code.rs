//! Invite codes, shared by instance invites (`registration`) and community
//! invites (`communities`): 128 random bits as 32 hex characters, shown once
//! and stored only as their SHA-256 hash.

use sha2::{Digest, Sha256};

use crate::api::ApiError;

/// A new random code and the hash to store for it.
pub fn generate() -> Result<(String, Vec<u8>), ApiError> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).map_err(|error| ApiError::internal(error.to_string()))?;
    let code = hex::encode(bytes);
    let hash = Sha256::digest(code.as_bytes()).to_vec();
    Ok((code, hash))
}

/// The stored hash of `code`, or `None` when `code` cannot be a code. Case
/// and surrounding whitespace are ignored.
pub fn hash(code: &str) -> Option<Vec<u8>> {
    let code = code.trim().to_ascii_lowercase();
    (code.len() == 32 && code.bytes().all(|b| b.is_ascii_hexdigit()))
        .then(|| Sha256::digest(code.as_bytes()).to_vec())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_hash_consistently() {
        let (code, stored) = generate().unwrap();
        assert_eq!(code.len(), 32);
        assert_eq!(hash(&code), Some(stored.clone()));
        assert_eq!(
            hash(&format!("  {}\n", code.to_uppercase())),
            Some(stored.clone())
        );
        assert_ne!(Some(stored), hash(&generate().unwrap().0));
        assert_eq!(hash("short"), None);
        assert_eq!(hash(&"g".repeat(32)), None);
    }
}
