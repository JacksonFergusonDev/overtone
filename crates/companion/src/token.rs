//! Pairing code generation and bearer token hashing.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use overtone_model::UnixMillis;
use sha2::{Digest, Sha256};
use uuid::Uuid;

/// Lifetime of a generated 6-digit pairing code.
pub const PAIRING_CODE_TTL: Duration = Duration::from_mins(5);

/// Generates a 256-bit random hex bearer token from two v4 UUIDs.
pub fn generate_token() -> String {
    format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple())
}

/// Hashes a bearer token with SHA-256 so raw tokens are never stored in the
/// desktop SQLite database.
pub fn hash_token(token: &str) -> String {
    let digest = Sha256::digest(token.as_bytes());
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

/// Active single-use pairing code held in memory by the desktop server.
#[derive(Debug, Clone)]
pub struct ActivePairing {
    pub code: String,
    pub expires_at: UnixMillis,
}

impl ActivePairing {
    pub fn new() -> Self {
        let ttl_ms = i64::try_from(PAIRING_CODE_TTL.as_millis()).unwrap_or(300_000);
        Self {
            code: generate_pairing_code(),
            expires_at: now_millis().saturating_add(ttl_ms),
        }
    }

    pub fn matches(&self, candidate: &str) -> bool {
        now_millis() <= self.expires_at && self.code == candidate.trim()
    }
}

impl Default for ActivePairing {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_are_256_bit_hex_and_hash_deterministically() {
        let t1 = generate_token();
        let t2 = generate_token();
        assert_eq!(t1.len(), 64);
        assert_ne!(t1, t2);
        assert_eq!(hash_token(&t1).len(), 64);
        assert_eq!(hash_token(&t1), hash_token(&t1));
        assert_ne!(hash_token(&t1), hash_token(&t2));
    }

    #[test]
    fn pairing_code_is_six_digits_and_validates() {
        let session = ActivePairing::new();
        assert_eq!(session.code.len(), 6);
        assert!(session.code.chars().all(|c| c.is_ascii_digit()));
        assert!(session.matches(&session.code));
        assert!(!session.matches("000000x"));
    }
}
