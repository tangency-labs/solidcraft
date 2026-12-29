// Written for solidcorex. Apache-2.0.
//! Why a body record did not map from its value tree.
//!
//! [`RecordError`] is a context frame (01 §5.1): the path of the field that failed, printed
//! alone (`solid.faces[3].loops[0].kind`); [`RecordError::cause`] (and `source()`) is the typed
//! [`RecordCause`], whose kind is computed, never stored. A value tree has no byte offsets
//! left, so the path is the position; the byte offset of a malformed file is
//! [`DecodeError::at`](crate::DecodeError::at).

use core::fmt;

use scx_num::error::ErrorKind;

use crate::DecodeError;

/// One step down a record: a field of an object, or an item of an array.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    /// A field, by its name in the file.
    Field(&'static str),
    /// An array item, by its position.
    Item(usize),
}

/// What kind of value a field wants.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Want {
    /// An object.
    Object,
    /// An array.
    Array,
    /// Text.
    Text,
    /// A flag.
    Bool,
    /// A non-negative integer.
    Unsigned,
    /// A float (an integer is not read as one: solidcore writes every float as a float).
    Float,
}

impl Want {
    /// The kind in words.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Object => "an object",
            Self::Array => "an array",
            Self::Text => "text",
            Self::Bool => "a flag",
            Self::Unsigned => "a non-negative integer",
            Self::Float => "a float",
        }
    }
}

/// What kind of value a field held.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shape {
    /// Null.
    Null,
    /// A flag.
    Bool,
    /// A negative integer.
    Negative,
    /// A non-negative integer.
    Unsigned,
    /// A float.
    Float,
    /// Text.
    Text,
    /// An array.
    Array,
    /// An object.
    Object,
}

impl Shape {
    /// The kind in words.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Null => "null",
            Self::Bool => "a flag",
            Self::Negative => "a negative integer",
            Self::Unsigned => "a non-negative integer",
            Self::Float => "a float",
            Self::Text => "text",
            Self::Array => "an array",
            Self::Object => "an object",
        }
    }
}

/// A body record that did not map: where, and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordError {
    /// The path from the record's root to the field that failed, outermost step first; empty
    /// for the root itself.
    pub path: Vec<Step>,
    /// Why.
    pub cause: RecordCause,
}

impl RecordError {
    /// The error `cause` at the root; callers add steps with [`RecordError::within`].
    #[must_use]
    pub const fn new(cause: RecordCause) -> Self {
        Self {
            path: Vec::new(),
            cause,
        }
    }

    /// This error seen from one level up: `step` goes first in the path.
    #[must_use]
    pub fn within(mut self, step: Step) -> Self {
        self.path.insert(0, step);
        self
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

    /// The path as text: `solid.faces[3].loops`, or `<root>`.
    #[must_use]
    pub fn path_text(&self) -> String {
        if self.path.is_empty() {
            return "<root>".to_owned();
        }
        let mut s = String::new();
        for step in &self.path {
            match step {
                Step::Field(name) => {
                    if !s.is_empty() {
                        s.push('.');
                    }
                    s.push_str(name);
                }
                Step::Item(i) => {
                    s.push('[');
                    s.push_str(&i.to_string());
                    s.push(']');
                }
            }
        }
        s
    }
}

impl fmt::Display for RecordError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "body record refused at {}", self.path_text())
    }
}

impl std::error::Error for RecordError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(&self.cause)
    }
}

/// Why a body record did not map.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum RecordCause {
    /// A field holds the wrong kind of value. [`ErrorKind::Refused`].
    WrongType {
        /// What the field wants.
        expected: Want,
        /// What it holds.
        found: Shape,
    },
    /// A required field is absent from the object at the path. [`ErrorKind::Refused`].
    Missing {
        /// The field.
        field: &'static str,
    },
    /// The object at the path has a field the schema does not name. [`ErrorKind::Refused`].
    Unknown {
        /// The first such field, in key order.
        field: String,
    },
    /// A variant the schema does not name. [`ErrorKind::Refused`].
    UnknownVariant {
        /// What the file calls it.
        found: String,
    },
    /// A variant spelled as an object has other than the one entry that names it.
    /// [`ErrorKind::Refused`].
    VariantShape {
        /// How many entries it has.
        entries: usize,
    },
    /// An array has the wrong length for a fixed-size field. [`ErrorKind::Refused`].
    Length {
        /// What the schema fixes.
        expected: usize,
        /// What the array has.
        found: usize,
    },
    /// An integer does not fit its field, or a float is not exactly the `f32` it is stored as.
    /// [`ErrorKind::Refused`].
    OutOfRange {
        /// The field's type.
        what: &'static str,
    },
    /// A float is a NaN or an infinity, or larger than 1e12 in size. [`ErrorKind::Refused`].
    NonFinite,
    /// A version this reader does not read. [`ErrorKind::Unsupported`].
    Version {
        /// Which version (`solid` or `metadata`).
        what: &'static str,
        /// The version found.
        found: u64,
        /// The oldest version read.
        oldest: u64,
        /// The newest version read.
        newest: u64,
    },
    /// The metadata or runtime disagrees with the body, or a number is outside the range its
    /// meaning gives it (a colour channel past 1, a negative size). [`ErrorKind::Refused`].
    Inconsistent {
        /// What the rule is.
        what: &'static str,
    },
    /// Geometry nests deeper than [`MAX_NEST`](super::MAX_NEST). [`ErrorKind::Exhausted`].
    TooDeep {
        /// The cap.
        limit: usize,
    },
}

impl RecordCause {
    /// What the caller does next.
    #[must_use]
    pub const fn kind(&self) -> ErrorKind {
        match self {
            Self::TooDeep { .. } => ErrorKind::Exhausted,
            Self::Version { .. } => ErrorKind::Unsupported,
            Self::WrongType { .. }
            | Self::Missing { .. }
            | Self::Unknown { .. }
            | Self::UnknownVariant { .. }
            | Self::VariantShape { .. }
            | Self::Length { .. }
            | Self::OutOfRange { .. }
            | Self::Inconsistent { .. }
            | Self::NonFinite => ErrorKind::Refused,
        }
    }

    /// The cause's stable name.
    #[must_use]
    pub const fn name(&self) -> &'static str {
        match self {
            Self::WrongType { .. } => "wrong_type",
            Self::Missing { .. } => "missing",
            Self::Unknown { .. } => "unknown",
            Self::UnknownVariant { .. } => "unknown_variant",
            Self::VariantShape { .. } => "variant_shape",
            Self::Length { .. } => "length",
            Self::OutOfRange { .. } => "out_of_range",
            Self::NonFinite => "non_finite",
            Self::Inconsistent { .. } => "inconsistent",
            Self::Version { .. } => "version",
            Self::TooDeep { .. } => "too_deep",
        }
    }
}

impl fmt::Display for RecordCause {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::WrongType { expected, found } => {
                write!(f, "wanted {}, found {}", expected.name(), found.name())
            }
            Self::Missing { field } => write!(f, "required field `{field}` is absent"),
            Self::Unknown { field } => write!(f, "field `{field}` is not in the schema"),
            Self::UnknownVariant { found } => write!(f, "variant `{found}` is not in the schema"),
            Self::VariantShape { entries } => {
                write!(f, "a variant is one entry naming it, found {entries}")
            }
            Self::Length { expected, found } => {
                write!(f, "wanted {expected} items, found {found}")
            }
            Self::OutOfRange { what } => write!(f, "the number does not fit {what}"),
            Self::NonFinite => f.write_str("a float is a NaN, an infinity or past 1e12 in size"),
            Self::Version {
                what,
                found,
                oldest,
                newest,
            } if oldest == newest => {
                write!(f, "{what} version {found}, this reader reads {newest}")
            }
            Self::Version {
                what,
                found,
                oldest,
                newest,
            } => write!(
                f,
                "{what} version {found}, this reader reads {oldest} to {newest}"
            ),
            Self::Inconsistent { what } => f.write_str(what),
            Self::TooDeep { limit } => write!(f, "geometry nests past {limit} levels"),
        }
    }
}

impl std::error::Error for RecordCause {}

/// Why a body file did not read: its bytes did not read, or its tree is not a record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReadError {
    /// The bytes are not a value tree ([`decode_value`](crate::decode_value)).
    Decode(DecodeError),
    /// The tree is not a schema-4 body record.
    Record(RecordError),
}

impl ReadError {
    /// What the caller does next.
    #[must_use]
    pub const fn kind(&self) -> ErrorKind {
        match self {
            Self::Decode(e) => e.kind(),
            Self::Record(e) => e.kind(),
        }
    }

    /// The cause's stable name.
    #[must_use]
    pub const fn name(&self) -> &'static str {
        match self {
            Self::Decode(e) => e.name(),
            Self::Record(e) => e.name(),
        }
    }
}

impl fmt::Display for ReadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Decode(e) => e.fmt(f),
            Self::Record(e) => e.fmt(f),
        }
    }
}

impl std::error::Error for ReadError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Decode(e) => Some(e),
            Self::Record(e) => Some(e),
        }
    }
}

impl From<DecodeError> for ReadError {
    fn from(e: DecodeError) -> Self {
        Self::Decode(e)
    }
}

impl From<RecordError> for ReadError {
    fn from(e: RecordError) -> Self {
        Self::Record(e)
    }
}
