//! IFC GlobalId: 128 bits rendered as 22 characters of the IFC base-64 alphabet.
//!
//! Ids made here are derived deterministically from a seed through [`IdGen`], or directly
//! from a known 128-bit value, so that writing the same model twice gives the same file.

use serde::{Deserialize, Serialize};

const ALPHABET: &[u8; 64] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz_$";

/// A 22-character IFC GUID.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize)]
#[serde(transparent)]
pub struct GlobalId(String);

impl GlobalId {
    /// Encode a 128-bit value. The first character carries only 2 bits, the
    /// remaining 21 characters 6 bits each, as the IFC specification requires.
    pub fn from_u128(v: u128) -> Self {
        let digit = |bits: u128| char::from(ALPHABET.get(bits as usize & 0x3f).copied().unwrap_or(b'0'));
        // 2 bits, then 21 groups of 6, from the top down.
        let first = digit((v >> 126) & 0x03);
        GlobalId(std::iter::once(first).chain((0..21).rev().map(|group| digit(v >> (6 * group)))).collect())
    }

    /// Accept an existing 22-character id (e.g. read from an IFC file).
    pub fn parse(s: &str) -> Option<Self> {
        if s.len() == 22 && matches!(s.as_bytes().first(), Some(b'0'..=b'3')) && s.bytes().all(|b| ALPHABET.contains(&b)) {
            Some(GlobalId(s.to_string()))
        } else {
            None
        }
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl<'de> Deserialize<'de> for GlobalId {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = String::deserialize(deserializer)?;
        Self::parse(&value).ok_or_else(|| serde::de::Error::custom("invalid IFC GlobalId: expected 22 IFC base-64 characters starting with 0..3"))
    }
}

/// Deterministic id generator (splitmix64 over a seed), good enough for
/// locally unique GUIDs when seeded with a clock value.
pub struct IdGen {
    state: u64,
}

impl IdGen {
    pub fn new(seed: u64) -> Self {
        IdGen { state: seed }
    }

    fn next_u64(&mut self) -> u64 {
        self.state = self.state.wrapping_add(0x9e3779b97f4a7c15);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d049bb133111eb);
        z ^ (z >> 31)
    }

    pub fn next_id(&mut self) -> GlobalId {
        let hi = self.next_u64() as u128;
        let lo = self.next_u64() as u128;
        GlobalId::from_u128((hi << 64) | lo)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn id_is_22_chars_of_the_ifc_alphabet() {
        let id = GlobalId::from_u128(u128::MAX);
        assert_eq!(id.as_str().len(), 22);
        assert!(GlobalId::parse(id.as_str()).is_some());
        // First character carries only two bits.
        assert_eq!(GlobalId::from_u128(u128::MAX).as_str().as_bytes()[0], b'3');
        assert_eq!(GlobalId::from_u128(0).as_str(), "0000000000000000000000");
    }

    #[test]
    fn generator_produces_distinct_ids() {
        let mut g = IdGen::new(42);
        let a = g.next_id();
        let b = g.next_id();
        assert_ne!(a, b);
    }

    #[test]
    fn parse_rejects_wrong_input() {
        assert!(GlobalId::parse("too-short").is_none());
        assert!(GlobalId::parse("0000000000000000000#00").is_none());
        for id in ["4000000000000000000000", "z000000000000000000000"] {
            assert!(GlobalId::parse(id).is_none());
            assert!(serde_json::from_str::<GlobalId>(&format!("\"{id}\"")).is_err());
        }
        let id = GlobalId::from_u128(u128::MAX);
        assert_eq!(serde_json::from_str::<GlobalId>(&serde_json::to_string(&id).unwrap()).unwrap(), id);
    }
}
