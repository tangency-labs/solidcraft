// Written for solidcorex. Apache-2.0.
//! solidcore's saved body file, `SCBREP05`, read as its value tree.
//!
//! # The format
//!
//! The file is [`MAGIC`], then one value, then nothing. A value is a tag byte and its payload,
//! little-endian:
//!
//! | tag | value | payload |
//! |---|---|---|
//! | 0 | null | none |
//! | 1, 2 | false, true | none |
//! | 3 | a negative integer | `i64`, 8 bytes |
//! | 4 | a non-negative integer | `u64`, 8 bytes |
//! | 5 | a float | its `f64` bits, 8 bytes: finite, at most [`MAX_FLOAT`] in size |
//! | 6 | text | a `u32` byte length, then UTF-8 |
//! | 7 | an array | a `u32` count, then each item |
//! | 8 | an object | a `u32` count, then each entry: its key as text (length, UTF-8), then its value |
//!
//! Object keys are in strictly ascending byte order, as solidcore writes them. The pin's
//! reader also takes them in any order and a non-negative integer under tag 3; no solidcore
//! writer produces either, and this reader refuses both, so that a decoded tree has one
//! spelling (research 86, `IS1a` as built).
//!
//! # Caps before allocation
//!
//! [`Limits`] holds the file's caps; [`Limits::FORMAT`] is solidcore's own. A count is checked
//! against the item cap, the values still allowed and the bytes still left before its
//! collection is allocated. Each array item takes at least one byte and one value, each object
//! entry at least five bytes (a key's length and a tag) and one value, and those owed to the
//! collections already open are set aside first. So the slots allocated never pass
//! [`Limits::values`], and the text never passes the input's length: a hostile count is refused
//! as [`DecodeCause::Truncated`] or [`DecodeCause::TooManyValues`] at the count, never
//! allocated.

mod error;
mod read;
mod value;

pub use error::{DecodeCause, DecodeError};
pub use value::{Object, Value};

/// The file's first eight bytes: `SCBREP` and the format version, `05`.
pub const MAGIC: [u8; 8] = *b"SCBREP05";

/// The largest float a file may hold, in size: solidcore's writer refuses larger ones, and its
/// reader refuses them too.
pub const MAX_FLOAT: f64 = 1e12;

/// The caps a file is read under. Each one that runs out is a cause of kind
/// [`Exhausted`](scx_num::error::ErrorKind::Exhausted).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct Limits {
    /// The most bytes a file may have, magic included.
    pub bytes: usize,
    /// The most values a file may hold (an object's keys are not values).
    pub values: usize,
    /// The most items in one array or entries in one object.
    pub items: usize,
    /// The deepest a value may nest: the top value is at depth 0.
    pub depth: usize,
    /// The longest text, a key or a value, in bytes.
    pub text_bytes: usize,
}

impl Limits {
    /// solidcore's caps for one body file: 256 MiB, 20,000,000 values, 1,000,000 items in a
    /// collection, nesting to depth 48, texts of 1 MiB.
    pub const FORMAT: Self = Self {
        bytes: 256 << 20,
        values: 20_000_000,
        items: 1_000_000,
        depth: 48,
        text_bytes: 1 << 20,
    };
}

impl Default for Limits {
    fn default() -> Self {
        Self::FORMAT
    }
}

/// The value tree of a body file: the size, the magic, the one value and nothing after it,
/// each cap checked before what it bounds is allocated.
///
/// # Errors
///
/// [`DecodeError`]: the byte offset where reading stopped and a typed [`DecodeCause`]. Every
/// input either decodes or is refused; none panics.
pub fn decode_value(bytes: &[u8], limits: &Limits) -> Result<Value, DecodeError> {
    read::file(bytes, limits)
}
