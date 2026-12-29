// Written for solidcorex. Apache-2.0.
//! The by-hand readers every record type is built from: one function per kind of value, one
//! `Fields` per object. Each refuses with the path to the field (callers add steps with
//! [`RecordError::within`]); nothing defaults.

use super::error::{RecordCause, RecordError, Shape, Step, Want};
use crate::{Object, Value, native::MAX_FLOAT};

pub(super) type R<T> = Result<T, RecordError>;

fn err<T>(cause: RecordCause) -> R<T> {
    Err(RecordError::new(cause))
}

pub(super) const fn shape(v: &Value) -> Shape {
    match v {
        Value::Null => Shape::Null,
        Value::Bool(_) => Shape::Bool,
        Value::Negative(_) => Shape::Negative,
        Value::Unsigned(_) => Shape::Unsigned,
        Value::Float(_) => Shape::Float,
        Value::Text(_) => Shape::Text,
        Value::Array(_) => Shape::Array,
        Value::Object(_) => Shape::Object,
    }
}

fn wrong<T>(expected: Want, v: &Value) -> R<T> {
    err(RecordCause::WrongType {
        expected,
        found: shape(v),
    })
}

pub(super) fn object(v: &Value) -> R<&Object> {
    v.as_object().map_or_else(|| wrong(Want::Object, v), Ok)
}

pub(super) fn array(v: &Value) -> R<&[Value]> {
    v.as_array().map_or_else(|| wrong(Want::Array, v), Ok)
}

pub(super) fn text(v: &Value) -> R<&str> {
    v.as_str().map_or_else(|| wrong(Want::Text, v), Ok)
}

pub(super) fn boolean(v: &Value) -> R<bool> {
    v.as_bool().map_or_else(|| wrong(Want::Bool, v), Ok)
}

pub(super) fn unsigned(v: &Value) -> R<u64> {
    v.as_u64().map_or_else(|| wrong(Want::Unsigned, v), Ok)
}

pub(super) fn u32_of(v: &Value) -> R<u32> {
    u32::try_from(unsigned(v)?).or_else(|_| err(RecordCause::OutOfRange { what: "u32" }))
}

pub(super) fn u8_of(v: &Value) -> R<u8> {
    u8::try_from(unsigned(v)?).or_else(|_| err(RecordCause::OutOfRange { what: "u8" }))
}

pub(super) fn usize_of(v: &Value) -> R<usize> {
    usize::try_from(unsigned(v)?).or_else(|_| err(RecordCause::OutOfRange { what: "usize" }))
}

/// A float: finite and at most 1e12 in size (the value reader's rule, repeated so a tree built
/// by hand obeys it too).
pub(super) fn float(v: &Value) -> R<f64> {
    match v.as_f64() {
        Some(x) if x.is_finite() && x.abs() <= MAX_FLOAT => Ok(x),
        Some(_) => err(RecordCause::NonFinite),
        None => wrong(Want::Float, v),
    }
}

/// An `f32` field: a float that is exactly an `f32`, which is what solidcore writes. A float
/// that `as f32` would round is refused, never rounded.
pub(super) fn float32(v: &Value) -> R<f32> {
    let x = float(v)?;
    #[allow(clippy::cast_possible_truncation)]
    let y = x as f32;
    if f64::from(y).to_bits() == x.to_bits() {
        Ok(y)
    } else {
        err(RecordCause::OutOfRange { what: "f32" })
    }
}

/// Every item through `f`, each failure under its position.
pub(super) fn list<T>(v: &Value, mut f: impl FnMut(&Value) -> R<T>) -> R<Vec<T>> {
    array(v)?
        .iter()
        .enumerate()
        .map(|(i, x)| f(x).map_err(|e| e.within(Step::Item(i))))
        .collect()
}

/// An array of exactly `N` items through `f`.
pub(super) fn fixed<T, const N: usize>(v: &Value, f: impl FnMut(&Value) -> R<T>) -> R<[T; N]> {
    let n = array(v)?.len();
    if n != N {
        return err(RecordCause::Length {
            expected: N,
            found: n,
        });
    }
    list(v, f)?.try_into().or_else(|_| {
        err(RecordCause::Length {
            expected: N,
            found: n,
        })
    })
}

/// `N` floats.
pub(super) fn floats<const N: usize>(v: &Value) -> R<[f64; N]> {
    fixed(v, float)
}

/// `N` `f32`s.
pub(super) fn floats32<const N: usize>(v: &Value) -> R<[f32; N]> {
    fixed(v, float32)
}

/// `read` of the value at `step`'s place, failures under it.
pub(super) fn at<T>(step: Step, r: R<T>) -> R<T> {
    r.map_err(|e| e.within(step))
}

/// `f`'s result, a failure under `step`: for a block that uses `?` inside a variant's payload.
pub(super) fn within<T>(step: Step, f: impl FnOnce() -> R<T>) -> R<T> {
    at(step, f())
}

/// An object's fields, read by name. Built after the object is known to hold no field outside
/// `known`; each `req` and `opt` puts its field in the path of what it refuses.
pub(super) struct Fields<'a> {
    obj: &'a Object,
}

impl<'a> Fields<'a> {
    /// `v` as an object whose keys are all in `known`.
    pub(super) fn new(v: &'a Value, known: &[&'static str]) -> R<Self> {
        Self::of(object(v)?, known)
    }

    /// `obj`, whose keys must all be in `known`.
    pub(super) fn of(obj: &'a Object, known: &[&'static str]) -> R<Self> {
        if let Some(k) = obj.keys().find(|k| !known.contains(k)) {
            return err(RecordCause::Unknown {
                field: k.to_owned(),
            });
        }
        Ok(Self { obj })
    }

    /// The required field `name` through `read`.
    pub(super) fn req<T>(&self, name: &'static str, read: impl FnOnce(&Value) -> R<T>) -> R<T> {
        match self.obj.get(name) {
            Some(v) => at(Step::Field(name), read(v)),
            None => err(RecordCause::Missing { field: name }),
        }
    }

    /// The optional field `name` through `read`: absent and null are both `None`, as the
    /// schema's `Option` fields are written (null) or skipped (absent).
    pub(super) fn opt<T>(
        &self,
        name: &'static str,
        read: impl FnOnce(&Value) -> R<T>,
    ) -> R<Option<T>> {
        match self.obj.get(name) {
            None | Some(Value::Null) => Ok(None),
            Some(v) => at(Step::Field(name), read(v)).map(Some),
        }
    }
}

/// A variant spelled `{"kind": name, ...}`: the name and the object.
pub(super) fn tagged(v: &Value) -> R<(&str, &Object)> {
    let obj = object(v)?;
    let kind = match obj.get("kind") {
        Some(k) => at(Step::Field("kind"), text(k))?,
        None => return err(RecordCause::Missing { field: "kind" }),
    };
    Ok((kind, obj))
}

/// The error for a tag the schema does not name, at the `kind` field.
pub(super) fn unknown_kind<T>(found: &str) -> R<T> {
    Err(RecordError::new(RecordCause::UnknownVariant {
        found: found.to_owned(),
    })
    .within(Step::Field("kind")))
}

/// A variant spelled the way serde spells an externally tagged enum: bare text for a variant
/// with no payload, else an object of one entry, the variant's name and its payload.
pub(super) enum External<'a> {
    Unit(&'a str),
    Entry(&'a str, &'a Value),
}

pub(super) fn external(v: &Value) -> R<External<'_>> {
    match v {
        Value::Text(s) => Ok(External::Unit(s)),
        Value::Object(o) => {
            let mut it = o.iter();
            match (it.next(), it.next()) {
                (Some((k, x)), None) => Ok(External::Entry(k, x)),
                _ => err(RecordCause::VariantShape { entries: o.len() }),
            }
        }
        other => wrong(Want::Object, other),
    }
}

pub(super) fn unknown_variant<T>(found: &str) -> R<T> {
    err(RecordCause::UnknownVariant {
        found: found.to_owned(),
    })
}

/// The nesting cap's check.
pub(super) fn nest(depth: usize) -> R<()> {
    if depth > super::MAX_NEST {
        err(RecordCause::TooDeep {
            limit: super::MAX_NEST,
        })
    } else {
        Ok(())
    }
}
