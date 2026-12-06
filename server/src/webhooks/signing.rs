//! Standard Webhooks signatures: HMAC-SHA256, keyed with the secret's bytes,
//! over `{id}.{timestamp}.{body}`, sent as `webhook-signature: v1,<base64>`
//! next to `webhook-id` and `webhook-timestamp`. Secrets are shown to
//! managers as `whsec_` followed by the key in base64.

use base64::{Engine, engine::general_purpose::STANDARD};
use hmac::{Hmac, KeyInit, Mac};
use sha2::Sha256;

pub const SECRET_PREFIX: &str = "whsec_";
/// Bytes of key in a new secret (the specification allows 24 to 64).
const SECRET_BYTES: usize = 32;

/// A new random signing key.
pub fn new_key() -> Result<Vec<u8>, getrandom::Error> {
    let mut key = vec![0u8; SECRET_BYTES];
    getrandom::fill(&mut key)?;
    Ok(key)
}

/// The secret as managers copy it into their receiver.
pub fn secret(key: &[u8]) -> String {
    format!("{SECRET_PREFIX}{}", STANDARD.encode(key))
}

/// The `webhook-signature` header value for one delivery.
pub fn signature(key: &[u8], id: &str, timestamp: i64, body: &[u8]) -> String {
    let mut mac = Hmac::<Sha256>::new_from_slice(key).expect("HMAC accepts any key length");
    mac.update(id.as_bytes());
    mac.update(b".");
    mac.update(timestamp.to_string().as_bytes());
    mac.update(b".");
    mac.update(body);
    format!("v1,{}", STANDARD.encode(mac.finalize().into_bytes()))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The example in the Standard Webhooks specification and its libraries.
    #[test]
    fn specification_example() {
        let key = STANDARD.decode("MfKQ9r8GKYqrTwjUPD8ILPZIo2LaLaSw").unwrap();
        assert_eq!(
            signature(
                &key,
                "msg_p5jXN8AQM9LWM0D4loKWxJek",
                1_614_265_330,
                br#"{"test": 2432232314}"#
            ),
            "v1,g0hM9SsE+OTPJTGt/tmIKtSyZlE3uFJELVlNIOLJ1OE="
        );
        assert_eq!(secret(&key), "whsec_MfKQ9r8GKYqrTwjUPD8ILPZIo2LaLaSw");
    }

    #[test]
    fn any_change_changes_the_signature() {
        let key = new_key().unwrap();
        assert_eq!(key.len(), 32);
        let base = signature(&key, "a", 1, b"{}");
        assert_ne!(base, signature(&key, "b", 1, b"{}"));
        assert_ne!(base, signature(&key, "a", 2, b"{}"));
        assert_ne!(base, signature(&key, "a", 1, b"{ }"));
        assert_ne!(base, signature(&new_key().unwrap(), "a", 1, b"{}"));
    }
}
