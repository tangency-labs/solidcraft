//! A design object's id, 128 bits (#1017): random, so it is unique across all designs, and a
//! component linked or copied from another design never brings in an id this design uses.
//!
//! - A new id is random, with the bits of a version 4 UUID: 122 random bits, the version digit 4
//!   and the variant bits `10`. A numbered id from an older design has a version digit of 0, so a
//!   new id never equals one.
//! - A numbered id from an older design keeps its number ([`ObjectId::numbered`]). It is unique
//!   only inside its own design.
//! - [`ObjectId::NIL`] (all bits 0) is no object: a design's root component, and a reference that
//!   names nothing.
//! - In a file an id is 26 characters of Crockford's base32, lowercase, as drawings write their
//!   64-bit ids: the first digit holds the top three bits, so it is `0` to `7`. Reading also takes
//!   a JSON number, which is a numbered id from an older design.

use std::fmt;
use std::str::FromStr;

use serde::de::{self, Visitor};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// Crockford's base32 digits, lowercase: no i, l, o or u.
const DIGITS: &[u8; 32] = b"0123456789abcdefghjkmnpqrstvwxyz";

/// The version digit's place: bits 76 to 79, the 13th hex digit of the UUID form.
const VERSION_SHIFT: u32 = 76;
/// The variant's place: bits 62 and 63, the top of the 17th hex digit of the UUID form.
const VARIANT_SHIFT: u32 = 62;

/// A design object's id. See the module notes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ObjectId(u128);

impl ObjectId {
    /// No object: a design's root component, and a reference that names nothing.
    pub const NIL: ObjectId = ObjectId(0);
    /// The characters of an id in a file: 128 bits in 5-bit digits, the first holding the top three.
    pub const CHARS: usize = 26;

    /// A numbered id, as an older design saved it.
    pub const fn numbered(number: u64) -> ObjectId {
        ObjectId(number as u128)
    }

    /// The number, if this is a numbered id from an older design (or [`ObjectId::NIL`], 0).
    pub fn number(self) -> Option<u64> {
        u64::try_from(self.0).ok()
    }

    /// A new id from 128 random bits: the version and variant bits are set as a version 4 UUID
    /// sets them, and the other 122 bits are kept.
    pub const fn from_random_bits(bits: u128) -> ObjectId {
        let versioned = (bits & !(0xf << VERSION_SHIFT)) | (0x4 << VERSION_SHIFT);
        ObjectId((versioned & !(0x3 << VARIANT_SHIFT)) | (0x2 << VARIANT_SHIFT))
    }

    /// Whether this is [`ObjectId::NIL`].
    pub const fn is_nil(self) -> bool {
        self.0 == 0
    }

    /// The 128 bits, the most significant first, as a UUID lays them out.
    pub const fn bits(self) -> u128 {
        self.0
    }

    /// The id as a file writes it: [`ObjectId::CHARS`] base32 digits, the most significant first.
    pub fn encode(self) -> String {
        (0..Self::CHARS).rev().map(|k| DIGITS.get(((self.0 >> (5 * k)) & 31) as usize).map_or('0', |&d| char::from(d))).collect()
    }

    /// The id `text` writes, if it is one in [`ObjectId::encode`]'s spelling. Anything else is
    /// not: another length, a first digit past `7`, capitals, and letters Crockford leaves out.
    pub fn decode(text: &str) -> Option<ObjectId> {
        if text.len() != Self::CHARS {
            return None;
        }
        // A first digit above `7` overflows the 128 bits.
        text.bytes().try_fold(0u128, |id, b| id.checked_mul(32)?.checked_add(DIGITS.iter().position(|&d| d == b)? as u128)).map(ObjectId)
    }
}

impl fmt::Display for ObjectId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.encode())
    }
}

impl FromStr for ObjectId {
    type Err = NotAnId;
    fn from_str(text: &str) -> Result<ObjectId, NotAnId> {
        ObjectId::decode(text).ok_or(NotAnId)
    }
}

/// Text that is not an id in [`ObjectId::encode`]'s spelling.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NotAnId;

impl fmt::Display for NotAnId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "an id is {} characters of lowercase Crockford base32, the first 0 to 7", ObjectId::CHARS)
    }
}

impl std::error::Error for NotAnId {}

impl Serialize for ObjectId {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.encode())
    }
}

impl<'de> Deserialize<'de> for ObjectId {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<ObjectId, D::Error> {
        d.deserialize_any(IdVisitor)
    }
}

/// Reads an id's text, or a JSON number for a numbered id from an older design.
struct IdVisitor;

impl Visitor<'_> for IdVisitor {
    type Value = ObjectId;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "an id: {} characters of lowercase Crockford base32, or a whole number", ObjectId::CHARS)
    }

    fn visit_str<E: de::Error>(self, text: &str) -> Result<ObjectId, E> {
        ObjectId::decode(text).ok_or_else(|| E::custom(NotAnId))
    }

    fn visit_u64<E: de::Error>(self, number: u64) -> Result<ObjectId, E> {
        Ok(ObjectId::numbered(number))
    }

    fn visit_i64<E: de::Error>(self, number: i64) -> Result<ObjectId, E> {
        u64::try_from(number).map(ObjectId::numbered).map_err(|_| E::custom("an id is not negative"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every boundary of the spelling: nil, 1, the last value of one digit and the first of two,
    /// the largest numbered id, the top digit alone, and the largest id.
    #[test]
    fn an_id_is_written_as_26_digits_and_read_back() {
        let pinned = [
            (0, "00000000000000000000000000"),
            (1, "00000000000000000000000001"),
            (31, "0000000000000000000000000z"),
            (32, "00000000000000000000000010"),
            (u64::MAX as u128, "0000000000000fzzzzzzzzzzzz"),
            (1 << 125, "10000000000000000000000000"),
            (u128::MAX, "7zzzzzzzzzzzzzzzzzzzzzzzzz"),
        ];
        for (bits, text) in pinned {
            let id = ObjectId(bits);
            assert_eq!((id.encode(), ObjectId::decode(text)), (text.to_string(), Some(id)), "{bits:#x}");
            assert_eq!(id.to_string().parse::<ObjectId>(), Ok(id));
        }
    }

    /// Only [`ObjectId::encode`]'s spelling is an id: the wrong length, a first digit past `7`,
    /// capitals (so an id has one spelling to search for), the letters Crockford leaves out, a
    /// drawing's 13-character id, and anything not ASCII.
    #[test]
    fn only_the_written_spelling_is_an_id() {
        let not_ids = [
            "",
            "0000000000001",
            "0000000000000000000000001",
            "000000000000000000000000001",
            "80000000000000000000000000",
            "zzzzzzzzzzzzzzzzzzzzzzzzzz",
            "0000000000000000000000000A",
            "0000000000000000000000000i",
            "0000000000000000000000000l",
            "0000000000000000000000000o",
            "0000000000000000000000000u",
            "000000000000000000000000é",
            "0000000000000000000000000-",
            " 0000000000000000000000001",
            "00000000-0000-0000-0000-000000000001",
        ];
        for text in not_ids {
            assert_eq!(ObjectId::decode(text), None, "{text:?}");
        }
    }

    /// A new id has a version 4 UUID's bits and keeps the other 122, so it never equals a
    /// numbered id and never is nil.
    #[test]
    fn a_new_id_has_uuid_version_4_bits_and_is_never_numbered() {
        for bits in [0, u128::MAX, 0x0123_4567_89ab_cdef_0123_4567_89ab_cdef] {
            let id = ObjectId::from_random_bits(bits);
            let uuid = format!("{:032x}", id.bits());
            assert_eq!(&uuid[12..13], "4", "{uuid}");
            assert!(matches!(&uuid[16..17], "8" | "9" | "a" | "b"), "{uuid}");
            assert_eq!(id.number(), None);
            assert!(!id.is_nil());
            let kept = !((0xf << VERSION_SHIFT) | (0x3 << VARIANT_SHIFT));
            assert_eq!(id.bits() & kept, bits & kept);
        }
        // The UUID form of the bits, for a reader who checks it with a UUID tool.
        let id = ObjectId::from_random_bits(0x0123_4567_89ab_cdef_0123_4567_89ab_cdef);
        assert_eq!(format!("{:032x}", id.bits()), "0123456789ab4def8123456789abcdef");
    }

    /// A file holds an id as its text; a JSON number is a numbered id from an older design.
    /// Anything else is refused.
    #[test]
    fn a_file_holds_text_and_an_older_designs_number_reads_back() {
        let id = ObjectId::from_random_bits(u128::MAX);
        let text = serde_json::to_string(&id).unwrap();
        assert_eq!(text, format!("\"{}\"", id.encode()));
        assert_eq!(serde_json::from_str::<ObjectId>(&text).unwrap(), id);
        assert_eq!(serde_json::from_str::<ObjectId>("7").unwrap(), ObjectId::numbered(7));
        assert_eq!(serde_json::from_str::<ObjectId>("0").unwrap(), ObjectId::NIL);
        assert_eq!(serde_json::to_string(&ObjectId::numbered(7)).unwrap(), "\"00000000000000000000000007\"");
        for bad in ["-1", "1.5", "\"\"", "\"7\"", "null", "[]", "true", "\"0000000000007\""] {
            assert!(serde_json::from_str::<ObjectId>(bad).is_err(), "{bad}");
        }
    }

    /// A numbered id gives its number back; a new id has none.
    #[test]
    fn a_numbered_id_keeps_its_number() {
        assert_eq!(ObjectId::numbered(u64::MAX).number(), Some(u64::MAX));
        assert_eq!(ObjectId::NIL.number(), Some(0));
        assert_eq!(ObjectId::numbered(0), ObjectId::NIL);
    }
}
