//! The key of the encrypted database (SQLCipher): 32 random bytes used as a raw key, no password derivation.

use std::fmt;

/// Length of the key in bytes.
pub const KEY_BYTES: usize = 32;

/// A raw 256-bit key. Never printed, zeroed when dropped.
pub struct DbKey([u8; KEY_BYTES]);

/// The text is not 64 hexadecimal characters.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("database key must be exactly 64 hexadecimal characters")]
pub struct InvalidKey;

impl DbKey {
    pub fn from_bytes(bytes: [u8; KEY_BYTES]) -> Self {
        Self(bytes)
    }

    /// Exactly 64 hex characters (either case).
    pub fn from_hex(text: &str) -> Result<Self, InvalidKey> {
        let bytes = text.as_bytes();
        if bytes.len() != KEY_BYTES * 2 {
            return Err(InvalidKey);
        }
        let mut key = [0u8; KEY_BYTES];
        for (out, pair) in key.iter_mut().zip(bytes.chunks_exact(2)) {
            let hi = (pair[0] as char).to_digit(16).ok_or(InvalidKey)?;
            let lo = (pair[1] as char).to_digit(16).ok_or(InvalidKey)?;
            *out = (hi * 16 + lo) as u8;
        }
        Ok(Self(key))
    }

    /// Lowercase hex, 64 characters. The caller should treat the result as secret.
    pub fn to_hex(&self) -> String {
        let mut out = String::with_capacity(KEY_BYTES * 2);
        for b in self.0 {
            out.push_str(&format!("{b:02x}"));
        }
        out
    }

    /// The value for `PRAGMA key` / `ATTACH ... KEY`: the quoted raw-key blob literal `"x'<hex>'"`. Built only from
    /// validated hex, so it cannot break out of the quotes.
    pub fn pragma_value(&self) -> String {
        format!("\"x'{}'\"", self.to_hex())
    }
}

impl fmt::Debug for DbKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("DbKey(<redacted>)")
    }
}

impl Drop for DbKey {
    fn drop(&mut self) {
        for b in self.0.iter_mut() {
            // Volatile so the compiler cannot drop the write as dead.
            unsafe { std::ptr::write_volatile(b, 0) };
        }
        std::sync::atomic::compiler_fence(std::sync::atomic::Ordering::SeqCst);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_round_trip() {
        let key = DbKey::from_bytes([0xab; 32]);
        assert_eq!(key.to_hex(), "ab".repeat(32));
        assert_eq!(DbKey::from_hex(&key.to_hex()).unwrap().to_hex(), key.to_hex());
        assert_eq!(DbKey::from_hex(&"AB".repeat(32)).unwrap().to_hex(), key.to_hex());
    }

    #[test]
    fn rejects_bad_hex() {
        assert!(DbKey::from_hex("").is_err());
        assert!(DbKey::from_hex(&"a".repeat(63)).is_err());
        assert!(DbKey::from_hex(&"a".repeat(65)).is_err());
        assert!(DbKey::from_hex(&format!("{}g", "a".repeat(63))).is_err());
        assert!(DbKey::from_hex(&format!("{}'", "a".repeat(63))).is_err());
    }

    #[test]
    fn pragma_value_and_debug() {
        let key = DbKey::from_bytes([7; 32]);
        assert_eq!(key.pragma_value(), format!("\"x'{}'\"", "07".repeat(32)));
        assert!(!format!("{key:?}").contains("07"));
    }
}
