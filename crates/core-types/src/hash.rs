//! Content hashing.

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::fmt;

/// blake3 hash of file content. Serialised as lowercase hex (64 chars).
#[derive(Clone, Copy, PartialEq, Eq, Hash, ts_rs::TS)]
#[ts(export, type = "string")]
pub struct ContentHash([u8; 32]);

impl ContentHash {
    /// Hashes `bytes` with blake3.
    pub fn of(bytes: &[u8]) -> Self {
        Self(*blake3::hash(bytes).as_bytes())
    }

    /// Returns the lowercase hex encoding (64 chars).
    pub fn to_hex(&self) -> String {
        const HEX: &[u8; 16] = b"0123456789abcdef";
        let mut s = String::with_capacity(64);
        for b in self.0 {
            s.push(HEX[(b >> 4) as usize] as char);
            s.push(HEX[(b & 15) as usize] as char);
        }
        s
    }

    /// Parses exactly 64 hex chars (case-insensitive).
    pub fn from_hex(s: &str) -> Option<Self> {
        let b = s.as_bytes();
        if b.len() != 64 {
            return None;
        }
        let mut out = [0u8; 32];
        for (o, pair) in out.iter_mut().zip(b.windows(2).step_by(2)) {
            let hi = (pair[0] as char).to_digit(16)?;
            let lo = (pair[1] as char).to_digit(16)?;
            *o = (hi * 16 + lo) as u8;
        }
        Some(Self(out))
    }
}

impl fmt::Debug for ContentHash {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "ContentHash({})", &self.to_hex()[..12])
    }
}

impl fmt::Display for ContentHash {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.to_hex())
    }
}

impl Serialize for ContentHash {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.to_hex())
    }
}

impl<'de> Deserialize<'de> for ContentHash {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        Self::from_hex(&s).ok_or_else(|| serde::de::Error::custom("invalid content hash"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn of_matches_blake3() {
        let h = ContentHash::of(b"abc");
        assert_eq!(h.to_hex(), blake3::hash(b"abc").to_hex().to_string());
        assert_eq!(h.to_string(), h.to_hex());
        assert_eq!(
            format!("{h:?}"),
            format!("ContentHash({})", &h.to_hex()[..12])
        );
    }

    #[test]
    fn hex_round_trip() {
        let h = ContentHash::of(b"hello");
        assert_eq!(ContentHash::from_hex(&h.to_hex()), Some(h));
        assert_eq!(ContentHash::from_hex(&h.to_hex().to_uppercase()), Some(h));
    }

    #[test]
    fn from_hex_rejects_bad_input() {
        let hex = ContentHash::of(b"x").to_hex();
        assert!(ContentHash::from_hex(&hex[..63]).is_none());
        assert!(ContentHash::from_hex(&format!("{hex}a")).is_none());
        assert!(ContentHash::from_hex(&format!("{}g", &hex[..63])).is_none());
        assert!(ContentHash::from_hex("").is_none());
    }

    #[test]
    fn serde_round_trip() {
        let h = ContentHash::of(b"serde");
        let json = serde_json::to_string(&h).unwrap();
        assert_eq!(json, format!("\"{}\"", h.to_hex()));
        assert_eq!(serde_json::from_str::<ContentHash>(&json).unwrap(), h);
        let err = serde_json::from_str::<ContentHash>("\"zz\"").unwrap_err();
        assert!(err.to_string().contains("invalid content hash"));
    }
}
