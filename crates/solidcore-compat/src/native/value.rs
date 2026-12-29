// Written for solidcorex. Apache-2.0.
//! The value tree a body file holds.

/// One value of a body file's tree, as its tag spells it.
///
/// Equality is the floats' `==` (so `0.0 == -0.0`); a float keeps its bits, read them with
/// [`f64::to_bits`] where they matter.
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    /// Tag 0.
    Null,
    /// Tags 1 (false) and 2 (true).
    Bool(bool),
    /// Tag 3: always below zero.
    Negative(i64),
    /// Tag 4.
    Unsigned(u64),
    /// Tag 5: finite, at most [`MAX_FLOAT`](super::MAX_FLOAT) in size, every bit as written.
    Float(f64),
    /// Tag 6.
    Text(String),
    /// Tag 7.
    Array(Vec<Value>),
    /// Tag 8.
    Object(Object),
}

impl Value {
    /// The flag, if this is one.
    #[must_use]
    pub const fn as_bool(&self) -> Option<bool> {
        match *self {
            Self::Bool(b) => Some(b),
            _ => None,
        }
    }

    /// The integer, if this is a non-negative one.
    #[must_use]
    pub const fn as_u64(&self) -> Option<u64> {
        match *self {
            Self::Unsigned(n) => Some(n),
            _ => None,
        }
    }

    /// The integer, if this is one that fits an `i64`.
    #[must_use]
    pub const fn as_i64(&self) -> Option<i64> {
        match *self {
            Self::Negative(n) => Some(n),
            Self::Unsigned(n) if n <= i64::MAX as u64 => Some(n as i64),
            _ => None,
        }
    }

    /// The float, if this is one. An integer is not read as a float: solidcore writes every
    /// float field as a float.
    #[must_use]
    pub const fn as_f64(&self) -> Option<f64> {
        match *self {
            Self::Float(x) => Some(x),
            _ => None,
        }
    }

    /// The text, if this is text.
    #[must_use]
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Self::Text(s) => Some(s),
            _ => None,
        }
    }

    /// The items, if this is an array.
    #[must_use]
    pub fn as_array(&self) -> Option<&[Value]> {
        match self {
            Self::Array(a) => Some(a),
            _ => None,
        }
    }

    /// The entries, if this is an object.
    #[must_use]
    pub const fn as_object(&self) -> Option<&Object> {
        match self {
            Self::Object(o) => Some(o),
            _ => None,
        }
    }

    /// Whether this is null.
    #[must_use]
    pub const fn is_null(&self) -> bool {
        matches!(self, Self::Null)
    }
}

/// An object's entries, keys unique and in ascending byte order.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Object(Vec<(String, Value)>);

impl Object {
    /// The object of `entries`, or `None` when their keys are not strictly ascending.
    #[must_use]
    pub fn new(entries: Vec<(String, Value)>) -> Option<Self> {
        entries
            .windows(2)
            .all(|w| matches!(w, [a, b] if a.0 < b.0))
            .then_some(Self(entries))
    }

    /// Entries already checked to be strictly ascending.
    pub(super) const fn from_sorted(entries: Vec<(String, Value)>) -> Self {
        Self(entries)
    }

    /// The value under `key`.
    #[must_use]
    pub fn get(&self, key: &str) -> Option<&Value> {
        self.0
            .binary_search_by(|(k, _)| k.as_str().cmp(key))
            .ok()
            .and_then(|i| self.0.get(i))
            .map(|(_, v)| v)
    }

    /// The entries, in key order.
    pub fn iter(&self) -> impl ExactSizeIterator<Item = (&str, &Value)> {
        self.0.iter().map(|(k, v)| (k.as_str(), v))
    }

    /// The keys, in order.
    pub fn keys(&self) -> impl ExactSizeIterator<Item = &str> {
        self.0.iter().map(|(k, _)| k.as_str())
    }

    /// How many entries.
    #[must_use]
    pub fn len(&self) -> usize {
        self.0.len()
    }

    /// Whether there are none.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// The entries, in key order, by value.
    #[must_use]
    pub fn into_entries(self) -> Vec<(String, Value)> {
        self.0
    }
}
