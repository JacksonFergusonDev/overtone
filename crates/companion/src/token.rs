//! Pairing code generation and bearer token hashing. The pairing session
//! itself lives in the library database (`companion_pairing`).

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use overtone_model::{Secret, UnixMillis};
use sha2::{Digest, Sha256};
use uuid::Uuid;

/// Lifetime of a generated 6-digit pairing code.
pub const PAIRING_CODE_TTL: Duration = Duration::from_mins(5);

/// Wrong guesses allowed before a pairing code stops working. A 6-digit code
/// has only a million values, so without a limit anyone on the network could
/// try them all before it expires.
pub const MAX_PAIRING_ATTEMPTS: u32 = 5;

/// Generates a 256-bit random hex bearer token from two v4 UUIDs.
pub fn generate_token() -> Secret {
    Secret::new(format!(
        "{}{}",
        Uuid::new_v4().simple(),
        Uuid::new_v4().simple()
    ))
}

/// Hashes a bearer token with SHA-256 so raw tokens are never stored in the
/// desktop SQLite database.
pub fn hash_token(token: &Secret) -> String {
    let digest = Sha256::digest(token.expose().as_bytes());
    let mut hex = String::with_capacity(64);
    for byte in digest {
        use std::fmt::Write as _;
        let _ = write!(&mut hex, "{byte:02x}");
    }
    hex
}

/// Generates a 6-digit decimal pairing code (`000000`..=`999999`).
pub fn generate_pairing_code() -> String {
    let bytes = *Uuid::new_v4().as_bytes();
    let raw = u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
    format!("{:06}", raw % 1_000_000)
}

/// Current Unix timestamp in milliseconds.
pub fn now_millis() -> UnixMillis {
    let since_epoch = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    i64::try_from(since_epoch.as_millis()).unwrap_or(i64::MAX)
}

/// Expiry time, in Unix milliseconds, for a pairing session started now.
pub fn pairing_expires_at() -> UnixMillis {
    let ttl_ms = i64::try_from(PAIRING_CODE_TTL.as_millis()).unwrap_or(300_000);
    now_millis().saturating_add(ttl_ms)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_are_256_bit_hex_and_hash_deterministically() {
        let t1 = generate_token();
        let t2 = generate_token();
        assert_eq!(t1.expose().len(), 64);
        assert_ne!(t1, t2);
        assert_eq!(hash_token(&t1).len(), 64);
        assert_eq!(hash_token(&t1), hash_token(&t1));
        assert_ne!(hash_token(&t1), hash_token(&t2));
    }

    #[test]
    fn pairing_code_is_six_digits() {
        let code = generate_pairing_code();
        assert_eq!(code.len(), 6);
        assert!(code.chars().all(|c| c.is_ascii_digit()));
    }

    #[test]
    fn a_session_expires_in_five_minutes() {
        let before = now_millis();
        let expires = pairing_expires_at();
        assert!(expires >= before + 300_000 && expires <= now_millis() + 300_000);
    }
}
