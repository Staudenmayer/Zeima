//! Opaque pagination cursor: base64url of `{start, id, query-hash}`.

use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::error::ToolError;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Cursor {
    /// `start_at` of the last item returned (epoch ms).
    pub s: i64,
    /// Id of the last item returned.
    pub i: String,
    /// Hash of the query the cursor belongs to.
    pub q: String,
}

/// Short stable hash of a canonical query description.
pub fn query_hash(canonical: &str) -> String {
    let digest = Sha256::digest(canonical.as_bytes());
    digest[..8].iter().map(|b| format!("{b:02x}")).collect()
}

pub fn encode(start_ms: i64, id: &str, query_hash: &str) -> String {
    let c = Cursor {
        s: start_ms,
        i: id.to_string(),
        q: query_hash.to_string(),
    };
    URL_SAFE_NO_PAD.encode(serde_json::to_vec(&c).expect("cursor serializes"))
}

/// Decode and verify the cursor belongs to `expected_query_hash`.
pub fn decode(cursor: &str, expected_query_hash: &str) -> Result<Cursor, ToolError> {
    let bad = || ToolError::invalid("The cursor is invalid. Start again without a cursor.");
    let bytes = URL_SAFE_NO_PAD.decode(cursor.trim()).map_err(|_| bad())?;
    let c: Cursor = serde_json::from_slice(&bytes).map_err(|_| bad())?;
    if c.q != expected_query_hash {
        return Err(ToolError::invalid(
            "The cursor belongs to a different query. Start again without a cursor.",
        ));
    }
    Ok(c)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip() {
        let h = query_hash("a");
        let enc = encode(123, "id-1", &h);
        let c = decode(&enc, &h).unwrap();
        assert_eq!((c.s, c.i.as_str()), (123, "id-1"));
    }

    #[test]
    fn other_query_rejected() {
        let enc = encode(1, "x", &query_hash("a"));
        assert!(decode(&enc, &query_hash("b")).is_err());
    }

    #[test]
    fn tampered_rejected() {
        let h = query_hash("a");
        assert!(decode("not base64 !!", &h).is_err());
        assert!(decode(&URL_SAFE_NO_PAD.encode(b"{\"s\":1}"), &h).is_err());
        let enc = encode(1, "x", &h);
        let mut chars: Vec<char> = enc.chars().collect();
        chars.truncate(chars.len() - 4);
        assert!(decode(&chars.into_iter().collect::<String>(), &h).is_err());
    }
}
