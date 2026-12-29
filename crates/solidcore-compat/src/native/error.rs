// Written for solidcorex. Apache-2.0.
//! Why a body file did not read.
//!
//! [`DecodeError`] is a context frame (01 §5.1): the byte offset where reading stopped, printed
//! alone; [`DecodeError::cause`] (and `source()`) is the typed [`DecodeCause`], whose kind is
//! computed, never stored.

use core::fmt;

use scx_num::error::ErrorKind;

/// A body file that did not read: where, and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecodeError {
    /// The byte offset, from the file's start, of the field that failed: the magic, a value's
    /// tag, a count, a text's length or a key (for a truncation, the field that runs out).
    pub at: usize,
    /// Why.
    pub cause: DecodeCause,
}

impl DecodeError {
    /// The error `cause` at byte `at`.
    #[must_use]
    pub const fn new(at: usize, cause: DecodeCause) -> Self {
        Self { at, cause }
    }

    /// What the caller does next: the cause's kind.
    #[must_use]
    pub const fn kind(&self) -> ErrorKind {
        self.cause.kind()
    }

    /// The cause's stable name.
    #[must_use]
    pub const fn name(&self) -> &'static str {
        self.cause.name()
    }
}

impl fmt::Display for DecodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "body file unreadable at byte {}", self.at)
    }
}

impl std::error::Error for DecodeError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(&self.cause)
    }
}

/// Why a body file did not read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum DecodeCause {
    /// The file is longer than [`Limits::bytes`](super::Limits::bytes), checked before
    /// anything is read. [`ErrorKind::Exhausted`].
    TooLarge {
        /// The file's length.
        bytes: usize,
        /// The cap.
        limit: usize,
    },
    /// The file does not start with `SCBREP`. [`ErrorKind::Refused`]: it is not a body file.
    NotNative,
    /// A body file of another version (`SCBREP` and two bytes other than `05`).
    /// [`ErrorKind::Unsupported`]: valid data this reader does not read.
    Version {
        /// The two bytes after `SCBREP`.
        found: [u8; 2],
    },
    /// The file ends inside a field, or a count claims more entries than the bytes left can
    /// hold after those owed to the collections already open. [`ErrorKind::Refused`].
    Truncated,
    /// Bytes follow the value. [`ErrorKind::Refused`].
    Trailing,
    /// A tag byte above 8. [`ErrorKind::Refused`].
    UnknownTag {
        /// The byte found.
        found: u8,
    },
    /// A float is a NaN or an infinity. [`ErrorKind::Refused`]: solidcore writes those as null.
    NonFinite,
    /// A float is larger than [`MAX_FLOAT`](super::MAX_FLOAT) in size. [`ErrorKind::Refused`]:
    /// solidcore's writer refuses it.
    FloatTooLarge,
    /// A non-negative integer under tag 3, which solidcore writes under tag 4.
    /// [`ErrorKind::Refused`]: each integer has one spelling.
    NonCanonical,
    /// A text is not UTF-8. [`ErrorKind::Refused`].
    NotUtf8,
    /// An object's key equals the key before it. [`ErrorKind::Refused`].
    DuplicateKey,
    /// An object's key sorts before the key before it. [`ErrorKind::Refused`]: solidcore writes
    /// keys in ascending byte order, so each object has one spelling.
    KeyOrder,
    /// A value nests deeper than [`Limits::depth`](super::Limits::depth).
    /// [`ErrorKind::Exhausted`].
    TooDeep {
        /// The cap.
        limit: usize,
    },
    /// A collection claims more than [`Limits::items`](super::Limits::items).
    /// [`ErrorKind::Exhausted`].
    TooManyItems {
        /// The count claimed.
        count: u32,
        /// The cap.
        limit: usize,
    },
    /// A text is longer than [`Limits::text_bytes`](super::Limits::text_bytes).
    /// [`ErrorKind::Exhausted`].
    TextTooLong {
        /// The length claimed.
        len: u32,
        /// The cap.
        limit: usize,
    },
    /// The file holds, or a collection claims, more values than
    /// [`Limits::values`](super::Limits::values) leaves. [`ErrorKind::Exhausted`].
    TooManyValues {
        /// The cap.
        limit: usize,
    },
}

impl DecodeCause {
    /// What the caller does next.
    #[must_use]
    pub const fn kind(&self) -> ErrorKind {
        match self {
            Self::TooLarge { .. }
            | Self::TooDeep { .. }
            | Self::TooManyItems { .. }
            | Self::TextTooLong { .. }
            | Self::TooManyValues { .. } => ErrorKind::Exhausted,
            Self::Version { .. } => ErrorKind::Unsupported,
            Self::NotNative
            | Self::Truncated
            | Self::Trailing
            | Self::UnknownTag { .. }
            | Self::NonFinite
            | Self::FloatTooLarge
            | Self::NonCanonical
            | Self::NotUtf8
            | Self::DuplicateKey
            | Self::KeyOrder => ErrorKind::Refused,
        }
    }

    /// The cause's stable name.
    #[must_use]
    pub const fn name(&self) -> &'static str {
        match self {
            Self::TooLarge { .. } => "too_large",
            Self::NotNative => "not_native",
            Self::Version { .. } => "version",
            Self::Truncated => "truncated",
            Self::Trailing => "trailing",
            Self::UnknownTag { .. } => "unknown_tag",
            Self::NonFinite => "non_finite",
            Self::FloatTooLarge => "float_too_large",
            Self::NonCanonical => "non_canonical",
            Self::NotUtf8 => "not_utf8",
            Self::DuplicateKey => "duplicate_key",
            Self::KeyOrder => "key_order",
            Self::TooDeep { .. } => "too_deep",
            Self::TooManyItems { .. } => "too_many_items",
            Self::TextTooLong { .. } => "text_too_long",
            Self::TooManyValues { .. } => "too_many_values",
        }
    }
}

impl fmt::Display for DecodeCause {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TooLarge { bytes, limit } => {
                write!(f, "the file has {bytes} bytes, past the cap of {limit}")
            }
            Self::NotNative => f.write_str("not a body file (no SCBREP magic)"),
            Self::Version { found } => write!(
                f,
                "body file version `{}`, not 05",
                String::from_utf8_lossy(found)
            ),
            Self::Truncated => {
                f.write_str("the file ends inside a field, or a count claims more than it holds")
            }
            Self::Trailing => f.write_str("bytes follow the value"),
            Self::UnknownTag { found } => write!(f, "unknown tag {found}"),
            Self::NonFinite => f.write_str("a float is a NaN or an infinity"),
            Self::FloatTooLarge => f.write_str("a float is larger than 1e12 in size"),
            Self::NonCanonical => f.write_str("a non-negative integer under the signed tag"),
            Self::NotUtf8 => f.write_str("a text is not UTF-8"),
            Self::DuplicateKey => f.write_str("an object repeats a key"),
            Self::KeyOrder => f.write_str("an object's keys are not in ascending order"),
            Self::TooDeep { limit } => write!(f, "values nest past depth {limit}"),
            Self::TooManyItems { count, limit } => {
                write!(
                    f,
                    "a collection claims {count} entries, past the cap of {limit}"
                )
            }
            Self::TextTooLong { len, limit } => {
                write!(f, "a text claims {len} bytes, past the cap of {limit}")
            }
            Self::TooManyValues { limit } => write!(f, "more than {limit} values"),
        }
    }
}

impl std::error::Error for DecodeCause {}
