//! Concrete path-tracking [`serde::Deserializer`] over `&serde_json::Value`.
//!
//! Command contracts validate `&serde_json::Value` directly. Tracking the path on `&Value`
//! itself avoids wrapping every visitor, seed, and map/seq adapter in generic `serde_path_to_error`
//! layers, keeping identical error paths and messages with a fraction of the monomorphized code.

use std::fmt::Write as _;

use serde::de::{
    self, DeserializeOwned, DeserializeSeed, Deserializer, EnumAccess, Expected, IntoDeserializer, MapAccess, SeqAccess, Unexpected, VariantAccess,
    Visitor,
};
use serde_json::{Error, Map, Number, Value};

/// A deserialization error together with the path in the input value where it occurred.
#[derive(Debug)]
pub struct PathError {
    path: String,
    inner: Error,
}

impl PathError {
    /// Path to the failing value (`""` for the root, `a.b`, `a[0].b`, etc.).
    pub fn path(&self) -> &str {
        &self.path
    }

    /// Underlying `serde_json::Error`.
    pub fn inner(&self) -> &Error {
        &self.inner
    }
}

/// Deserialize `T` from `value`, recording the path to the first deserialization error.
pub fn deserialize_value<T: DeserializeOwned>(value: &Value) -> Result<T, PathError> {
    let mut state = PathState::default();
    match T::deserialize(ValuePathDeserializer { value, state: &mut state }) {
        Ok(parsed) => Ok(parsed),
        Err(inner) => Err(PathError { path: state.recorded.unwrap_or_default(), inner }),
    }
}

#[derive(Clone, Copy)]
enum Seg<'de> {
    Seq(usize),
    Key(&'de str),
}

#[derive(Default)]
struct PathState<'de> {
    stack: Vec<Seg<'de>>,
    recorded: Option<String>,
}

impl<'de> PathState<'de> {
    fn format_segments(segs: &[Seg<'de>], extra: Option<Seg<'de>>) -> String {
        let mut out = String::new();
        let mut need_dot = false;
        for seg in segs.iter().copied().chain(extra) {
            match seg {
                Seg::Seq(index) => {
                    let _ = write!(out, "[{index}]");
                }
                Seg::Key(key) => {
                    if need_dot {
                        out.push('.');
                    }
                    out.push_str(key);
                }
            }
            need_dot = true;
        }
        out
    }

    #[cold]
    #[inline(never)]
    fn record(&mut self) {
        if self.recorded.is_none() {
            self.recorded = Some(Self::format_segments(&self.stack, None));
        }
    }

    #[cold]
    #[inline(never)]
    fn record_with(&mut self, extra: Seg<'de>) {
        if self.recorded.is_none() {
            self.recorded = Some(Self::format_segments(&self.stack, Some(extra)));
        }
    }
}

#[cold]
#[inline(never)]
fn unexpected_of(value: &Value) -> Unexpected<'_> {
    match value {
        Value::Null => Unexpected::Unit,
        Value::Bool(b) => Unexpected::Bool(*b),
        Value::Number(n) => {
            if let Some(u) = n.as_u64() {
                Unexpected::Unsigned(u)
            } else if let Some(i) = n.as_i64() {
                Unexpected::Signed(i)
            } else {
                Unexpected::Float(n.as_f64().unwrap_or(0.0))
            }
        }
        Value::String(s) => Unexpected::Str(s),
        Value::Array(_) => Unexpected::Seq,
        Value::Object(_) => Unexpected::Map,
    }
}

#[cold]
#[inline(never)]
fn invalid_type_err(value: &Value, exp: &dyn Expected, state: &mut PathState<'_>) -> Error {
    state.record();
    de::Error::invalid_type(unexpected_of(value), exp)
}

#[cold]
#[inline(never)]
fn invalid_length_err(len: usize, expected: &'static str, state: &mut PathState<'_>) -> Error {
    state.record();
    de::Error::invalid_length(len, &expected)
}

#[cold]
#[inline(never)]
fn invalid_enum_map_err(state: &mut PathState<'_>) -> Error {
    state.record();
    de::Error::invalid_value(Unexpected::Map, &"map with a single key")
}

#[cold]
#[inline(never)]
fn invalid_unit_variant_err(expected: &'static str, state: &mut PathState<'_>) -> Error {
    state.record();
    de::Error::invalid_type(Unexpected::UnitVariant, &expected)
}

#[cold]
#[inline(never)]
fn missing_map_value_err(state: &mut PathState<'_>) -> Error {
    state.record();
    de::Error::custom("value is missing")
}

fn visit_number<'de, V: Visitor<'de>>(n: &Number, visitor: V, state: &mut PathState<'de>) -> Result<V::Value, Error> {
    let res = if let Some(u) = n.as_u64() {
        visitor.visit_u64(u)
    } else if let Some(i) = n.as_i64() {
        visitor.visit_i64(i)
    } else if let Some(f) = n.as_f64() {
        visitor.visit_f64(f)
    } else {
        visitor.visit_unit()
    };
    if res.is_err() {
        state.record();
    }
    res
}

fn visit_array_path<'de, V: Visitor<'de>>(array: &'de [Value], state: &mut PathState<'de>, visitor: V) -> Result<V::Value, Error> {
    let len = array.len();
    let mut seq = SeqPathAccess { iter: array.iter(), index: 0, state };
    let out = match visitor.visit_seq(&mut seq) {
        Ok(out) => out,
        Err(err) => {
            seq.state.record();
            return Err(err);
        }
    };
    if seq.iter.len() == 0 { Ok(out) } else { Err(invalid_length_err(len, "fewer elements in array", seq.state)) }
}

fn visit_map_path<'de, V: Visitor<'de>>(map: &'de Map<String, Value>, state: &mut PathState<'de>, visitor: V) -> Result<V::Value, Error> {
    let len = map.len();
    let mut access = MapPathAccess { iter: map.iter(), value: None, state };
    let out = match visitor.visit_map(&mut access) {
        Ok(out) => out,
        Err(err) => {
            access.state.record();
            return Err(err);
        }
    };
    if access.iter.len() == 0 { Ok(out) } else { Err(invalid_length_err(len, "fewer elements in map", access.state)) }
}

struct ValuePathDeserializer<'de, 'p> {
    value: &'de Value,
    state: &'p mut PathState<'de>,
}

macro_rules! deserialize_value_number {
    ($method:ident) => {
        fn $method<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
            match self.value {
                Value::Number(n) => visit_number(n, visitor, self.state),
                other => Err(invalid_type_err(other, &visitor, self.state)),
            }
        }
    };
}

impl<'de> Deserializer<'de> for ValuePathDeserializer<'de, '_> {
    type Error = Error;

    fn deserialize_any<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
        let ValuePathDeserializer { value, state } = self;
        match value {
            Value::Null => visitor.visit_unit().inspect_err(|_| state.record()),
            Value::Bool(v) => visitor.visit_bool(*v).inspect_err(|_| state.record()),
            Value::Number(n) => visit_number(n, visitor, state),
            Value::String(v) => visitor.visit_borrowed_str(v).inspect_err(|_| state.record()),
            Value::Array(v) => visit_array_path(v, state, visitor),
            Value::Object(v) => visit_map_path(v, state, visitor),
        }
    }

    deserialize_value_number!(deserialize_i8);
    deserialize_value_number!(deserialize_i16);
    deserialize_value_number!(deserialize_i32);
    deserialize_value_number!(deserialize_i64);
    deserialize_value_number!(deserialize_i128);
    deserialize_value_number!(deserialize_u8);
    deserialize_value_number!(deserialize_u16);
    deserialize_value_number!(deserialize_u32);
    deserialize_value_number!(deserialize_u64);
    deserialize_value_number!(deserialize_u128);
    deserialize_value_number!(deserialize_f32);
    deserialize_value_number!(deserialize_f64);

    fn deserialize_bool<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
        match self.value {
            Value::Bool(v) => visitor.visit_bool(*v).inspect_err(|_| self.state.record()),
            other => Err(invalid_type_err(other, &visitor, self.state)),
        }
    }

    fn deserialize_char<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
        self.deserialize_str(visitor)
    }

    fn deserialize_str<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
        match self.value {
            Value::String(v) => visitor.visit_borrowed_str(v).inspect_err(|_| self.state.record()),
            other => Err(invalid_type_err(other, &visitor, self.state)),
        }
    }

    fn deserialize_string<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
        self.deserialize_str(visitor)
    }

    fn deserialize_bytes<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
        match self.value {
            Value::String(v) => visitor.visit_borrowed_str(v).inspect_err(|_| self.state.record()),
            Value::Array(v) => visit_array_path(v, self.state, visitor),
            other => Err(invalid_type_err(other, &visitor, self.state)),
        }
    }

    fn deserialize_byte_buf<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
        self.deserialize_bytes(visitor)
    }

    fn deserialize_option<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
        let ValuePathDeserializer { value, state } = self;
        let res = match value {
            Value::Null => visitor.visit_none(),
            _ => visitor.visit_some(ValuePathDeserializer { value, state }),
        };
        if res.is_err() {
            state.record();
        }
        res
    }

    fn deserialize_unit<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
        match self.value {
            Value::Null => visitor.visit_unit().inspect_err(|_| self.state.record()),
            other => Err(invalid_type_err(other, &visitor, self.state)),
        }
    }

    fn deserialize_unit_struct<V: Visitor<'de>>(self, _name: &'static str, visitor: V) -> Result<V::Value, Error> {
        self.deserialize_unit(visitor)
    }

    fn deserialize_newtype_struct<V: Visitor<'de>>(self, _name: &'static str, visitor: V) -> Result<V::Value, Error> {
        let ValuePathDeserializer { value, state } = self;
        let res = visitor.visit_newtype_struct(ValuePathDeserializer { value, state });
        if res.is_err() {
            state.record();
        }
        res
    }

    fn deserialize_seq<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
        match self.value {
            Value::Array(v) => visit_array_path(v, self.state, visitor),
            other => Err(invalid_type_err(other, &visitor, self.state)),
        }
    }

    fn deserialize_tuple<V: Visitor<'de>>(self, _len: usize, visitor: V) -> Result<V::Value, Error> {
        self.deserialize_seq(visitor)
    }

    fn deserialize_tuple_struct<V: Visitor<'de>>(self, _name: &'static str, _len: usize, visitor: V) -> Result<V::Value, Error> {
        self.deserialize_seq(visitor)
    }

    fn deserialize_map<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
        match self.value {
            Value::Object(v) => visit_map_path(v, self.state, visitor),
            other => Err(invalid_type_err(other, &visitor, self.state)),
        }
    }

    fn deserialize_struct<V: Visitor<'de>>(self, _name: &'static str, _fields: &'static [&'static str], visitor: V) -> Result<V::Value, Error> {
        match self.value {
            Value::Object(v) => visit_map_path(v, self.state, visitor),
            Value::Array(v) => visit_array_path(v, self.state, visitor),
            other => Err(invalid_type_err(other, &visitor, self.state)),
        }
    }

    fn deserialize_enum<V: Visitor<'de>>(self, _name: &'static str, _variants: &'static [&'static str], visitor: V) -> Result<V::Value, Error> {
        let ValuePathDeserializer { value, state } = self;
        let res = match value {
            Value::Object(map) => {
                let mut iter = map.iter();
                match (iter.next(), iter.next()) {
                    (Some((variant, val)), None) => visitor.visit_enum(EnumPathAccess { variant: variant.as_str(), value: Some(val), state }),
                    _ => return Err(invalid_enum_map_err(state)),
                }
            }
            Value::String(variant) => visitor.visit_enum(EnumPathAccess { variant: variant.as_str(), value: None, state }),
            other => return Err(invalid_type_err(other, &"string or map", state)),
        };
        if res.is_err() {
            state.record();
        }
        res
    }

    fn deserialize_identifier<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
        self.deserialize_str(visitor)
    }

    fn deserialize_ignored_any<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
        visitor.visit_unit()
    }
}

struct SeqPathAccess<'de, 'p> {
    iter: std::slice::Iter<'de, Value>,
    index: usize,
    state: &'p mut PathState<'de>,
}

impl<'de> SeqAccess<'de> for SeqPathAccess<'de, '_> {
    type Error = Error;

    fn next_element_seed<T: DeserializeSeed<'de>>(&mut self, seed: T) -> Result<Option<T::Value>, Error> {
        let Some(value) = self.iter.next() else {
            return Ok(None);
        };
        let index = self.index;
        self.index += 1;
        self.state.stack.push(Seg::Seq(index));
        let res = seed.deserialize(ValuePathDeserializer { value, state: self.state });
        if res.is_err() {
            self.state.record();
        }
        self.state.stack.pop();
        res.map(Some)
    }

    fn size_hint(&self) -> Option<usize> {
        match self.iter.size_hint() {
            (lower, Some(upper)) if lower == upper => Some(upper),
            _ => None,
        }
    }
}

struct MapPathAccess<'de, 'p> {
    iter: serde_json::map::Iter<'de>,
    value: Option<(&'de str, &'de Value)>,
    state: &'p mut PathState<'de>,
}

impl<'de> MapAccess<'de> for MapPathAccess<'de, '_> {
    type Error = Error;

    fn next_key_seed<K: DeserializeSeed<'de>>(&mut self, seed: K) -> Result<Option<K::Value>, Error> {
        let Some((key, value)) = self.iter.next() else {
            return Ok(None);
        };
        let key_str = key.as_str();
        self.value = Some((key_str, value));
        seed.deserialize(MapKeyDeserializer { key: key_str }).map(Some).inspect_err(|_| {
            self.state.record_with(Seg::Key(key_str));
        })
    }

    fn next_value_seed<V: DeserializeSeed<'de>>(&mut self, seed: V) -> Result<V::Value, Error> {
        let Some((key, value)) = self.value.take() else {
            return Err(missing_map_value_err(self.state));
        };
        self.state.stack.push(Seg::Key(key));
        let res = seed.deserialize(ValuePathDeserializer { value, state: self.state });
        if res.is_err() {
            self.state.record();
        }
        self.state.stack.pop();
        res
    }

    fn size_hint(&self) -> Option<usize> {
        match self.iter.size_hint() {
            (lower, Some(upper)) if lower == upper => Some(upper),
            _ => None,
        }
    }
}

struct EnumPathAccess<'de, 'p> {
    variant: &'de str,
    value: Option<&'de Value>,
    state: &'p mut PathState<'de>,
}

impl<'de, 'p> EnumAccess<'de> for EnumPathAccess<'de, 'p> {
    type Error = Error;
    type Variant = VariantPathAccess<'de, 'p>;

    fn variant_seed<V: DeserializeSeed<'de>>(self, seed: V) -> Result<(V::Value, Self::Variant), Error> {
        let EnumPathAccess { variant, value, state } = self;
        match seed.deserialize(variant.into_deserializer()) {
            Ok(v) => Ok((v, VariantPathAccess { variant, value, state })),
            Err(err) => {
                state.record();
                Err(err)
            }
        }
    }
}

struct VariantPathAccess<'de, 'p> {
    variant: &'de str,
    value: Option<&'de Value>,
    state: &'p mut PathState<'de>,
}

impl<'de> VariantAccess<'de> for VariantPathAccess<'de, '_> {
    type Error = Error;

    fn unit_variant(self) -> Result<(), Error> {
        match self.value {
            None | Some(Value::Null) => Ok(()),
            Some(other) => {
                self.state.stack.push(Seg::Key(self.variant));
                let err = invalid_type_err(other, &"unit", self.state);
                self.state.stack.pop();
                Err(err)
            }
        }
    }

    fn newtype_variant_seed<T: DeserializeSeed<'de>>(self, seed: T) -> Result<T::Value, Error> {
        self.state.stack.push(Seg::Key(self.variant));
        let res = match self.value {
            Some(value) => seed.deserialize(ValuePathDeserializer { value, state: self.state }),
            None => Err(invalid_unit_variant_err("newtype variant", self.state)),
        };
        if res.is_err() {
            self.state.record();
        }
        self.state.stack.pop();
        res
    }

    fn tuple_variant<V: Visitor<'de>>(self, _len: usize, visitor: V) -> Result<V::Value, Error> {
        self.state.stack.push(Seg::Key(self.variant));
        let res = match self.value {
            Some(Value::Array(v)) => {
                if v.is_empty() {
                    visitor.visit_unit().inspect_err(|_| self.state.record())
                } else {
                    visit_array_path(v, self.state, visitor)
                }
            }
            Some(other) => Err(invalid_type_err(other, &"tuple variant", self.state)),
            None => Err(invalid_unit_variant_err("tuple variant", self.state)),
        };
        self.state.stack.pop();
        res
    }

    fn struct_variant<V: Visitor<'de>>(self, _fields: &'static [&'static str], visitor: V) -> Result<V::Value, Error> {
        self.state.stack.push(Seg::Key(self.variant));
        let res = match self.value {
            Some(Value::Object(v)) => visit_map_path(v, self.state, visitor),
            Some(other) => Err(invalid_type_err(other, &"struct variant", self.state)),
            None => Err(invalid_unit_variant_err("struct variant", self.state)),
        };
        self.state.stack.pop();
        res
    }
}

struct MapKeyDeserializer<'de> {
    key: &'de str,
}

enum ParsedKeyNum {
    U64(u64),
    I64(i64),
    F64(f64),
}

fn has_valid_json_number_prefix(key: &str) -> bool {
    let rest = key.strip_prefix('-').unwrap_or(key);
    matches!(rest.as_bytes(), [b'0'] | [b'0', b'.' | b'e' | b'E', ..] | [b'1'..=b'9', ..])
}

fn parse_json_key_number(key: &str) -> Result<ParsedKeyNum, Error> {
    if !has_valid_json_number_prefix(key) {
        return Err(de::Error::custom("key must be a number"));
    }
    if let Ok(u) = key.parse::<u64>() {
        return Ok(ParsedKeyNum::U64(u));
    }
    if let Ok(i) = key.parse::<i64>() {
        return Ok(ParsedKeyNum::I64(i));
    }
    if let Ok(f) = key.parse::<f64>()
        && f.is_finite()
    {
        return Ok(ParsedKeyNum::F64(f));
    }
    Err(de::Error::custom("key must be a number"))
}

impl<'de> MapKeyDeserializer<'de> {
    fn deserialize_num<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
        match parse_json_key_number(self.key)? {
            ParsedKeyNum::U64(u) => visitor.visit_u64(u),
            ParsedKeyNum::I64(i) => visitor.visit_i64(i),
            ParsedKeyNum::F64(f) => visitor.visit_f64(f),
        }
    }
}

macro_rules! deserialize_key_number {
    ($method:ident) => {
        fn $method<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
            self.deserialize_num(visitor)
        }
    };
}

impl<'de> Deserializer<'de> for MapKeyDeserializer<'de> {
    type Error = Error;

    fn deserialize_any<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
        visitor.visit_borrowed_str(self.key)
    }

    deserialize_key_number!(deserialize_i8);
    deserialize_key_number!(deserialize_i16);
    deserialize_key_number!(deserialize_i32);
    deserialize_key_number!(deserialize_i64);
    deserialize_key_number!(deserialize_u8);
    deserialize_key_number!(deserialize_u16);
    deserialize_key_number!(deserialize_u32);
    deserialize_key_number!(deserialize_u64);
    deserialize_key_number!(deserialize_f32);
    deserialize_key_number!(deserialize_f64);

    fn deserialize_i128<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
        if !has_valid_json_number_prefix(self.key) {
            return Err(de::Error::custom("key must be a number"));
        }
        let n = self.key.parse::<i128>().map_err(|_| de::Error::custom("key must be a number"))?;
        visitor.visit_i128(n)
    }

    fn deserialize_u128<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
        if self.key.starts_with('-') || !has_valid_json_number_prefix(self.key) {
            return Err(de::Error::custom("key must be a number"));
        }
        let n = self.key.parse::<u128>().map_err(|_| de::Error::custom("key must be a number"))?;
        visitor.visit_u128(n)
    }

    fn deserialize_bool<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
        match self.key {
            "true" => visitor.visit_bool(true),
            "false" => visitor.visit_bool(false),
            other => Err(de::Error::invalid_type(Unexpected::Str(other), &visitor)),
        }
    }

    fn deserialize_option<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
        visitor.visit_some(self)
    }

    fn deserialize_newtype_struct<V: Visitor<'de>>(self, _name: &'static str, visitor: V) -> Result<V::Value, Error> {
        visitor.visit_newtype_struct(self)
    }

    fn deserialize_enum<V: Visitor<'de>>(self, name: &'static str, variants: &'static [&'static str], visitor: V) -> Result<V::Value, Error> {
        self.key.into_deserializer().deserialize_enum(name, variants, visitor)
    }

    serde::forward_to_deserialize_any! {
        char str string bytes byte_buf unit unit_struct seq tuple tuple_struct
        map struct identifier ignored_any
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use std::collections::BTreeMap;

    use serde::Deserialize;
    use serde_json::json;

    use super::*;

    fn assert_parity<T: DeserializeOwned + std::fmt::Debug>(value: &Value) {
        let ours = deserialize_value::<T>(value);
        let theirs = serde_path_to_error::deserialize::<_, T>(value);
        match (ours, theirs) {
            (Ok(_), Ok(_)) => {}
            (Err(a), Err(b)) => {
                let b_path = b.path().to_string();
                let b_path = if b_path == "." { "" } else { b_path.as_str() };
                assert_eq!(a.path(), b_path, "path mismatch for {value}");
                assert_eq!(a.inner().to_string(), b.inner().to_string(), "message mismatch for {value}");
            }
            (a, b) => panic!("result mismatch for {value}: ours={a:?}, theirs={b:?}"),
        }
    }

    #[derive(Debug, Deserialize)]
    #[allow(dead_code)]
    struct Item {
        name: String,
        count: u32,
        flag: Option<bool>,
    }

    #[derive(Debug, Deserialize)]
    #[allow(dead_code)]
    enum Choice {
        Unit,
        Newtype(u32),
        Tuple(u32, String),
        Struct { x: f64 },
    }

    #[derive(Debug, Deserialize)]
    #[serde(untagged)]
    #[allow(dead_code)]
    enum Untagged {
        Num(f64),
        Text(String),
    }

    #[derive(Debug, Deserialize)]
    #[allow(dead_code)]
    struct Root {
        items: Vec<Item>,
        choice: Choice,
        untagged: Untagged,
        by_id: BTreeMap<u32, String>,
    }

    #[test]
    fn matches_serde_path_to_error_across_paths_and_types() {
        let cases = [
            json!("not an object"),
            json!({"items": [{"name": "ok", "count": "bad"}], "choice": "Unit", "untagged": 1.0, "by_id": {}}),
            json!({"items": [{"name": "ok"}], "choice": "Unit", "untagged": 1.0, "by_id": {}}),
            json!({"items": [], "choice": "Bogus", "untagged": 1.0, "by_id": {}}),
            json!({"items": [], "choice": {"Newtype": "bad"}, "untagged": 1.0, "by_id": {}}),
            json!({"items": [], "choice": {"Tuple": [1, 2]}, "untagged": 1.0, "by_id": {}}),
            json!({"items": [], "choice": {"Struct": {"x": "bad"}}, "untagged": 1.0, "by_id": {}}),
            json!({"items": [], "choice": {"Unit": 123}, "untagged": 1.0, "by_id": {}}),
            json!({"items": [], "choice": {"A": 1, "B": 2}, "untagged": 1.0, "by_id": {}}),
            json!({"items": [], "choice": "Unit", "untagged": [1, 2], "by_id": {}}),
            json!({"items": [], "choice": "Unit", "untagged": 1.0, "by_id": {"42": 99}}),
            json!({"items": [{"name": "ok", "count": 1, "flag": null}], "choice": "Unit", "untagged": "hi", "by_id": {"7": "v"}}),
        ];
        for case in &cases {
            assert_parity::<Root>(case);
        }
        let bad_key = json!({"items": [], "choice": "Unit", "untagged": 1.0, "by_id": {"notnum": "ok"}});
        let err = deserialize_value::<Root>(&bad_key).unwrap_err();
        assert_eq!(err.path(), "by_id.notnum");
        assert_eq!(err.inner().to_string(), "key must be a number");

        let leading_zero = json!({"items": [], "choice": "Unit", "untagged": 1.0, "by_id": {"01": "ok"}});
        let err = deserialize_value::<Root>(&leading_zero).unwrap_err();
        assert_eq!(err.path(), "by_id.01");
        assert_eq!(err.inner().to_string(), "key must be a number");
        assert_parity::<Root>(&json!({"items": [], "choice": "Unit", "untagged": 1.0, "by_id": {"0": "ok"}}));
    }
}
