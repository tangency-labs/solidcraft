//! Bounded JSON value deserialization, zero-allocation header peeking, and streaming numeric checks.
//!
//! Reading a design or drawing JSON file into an untyped `serde_json::Value` tree expands compact
//! objects and arrays by up to ~80× in heap memory (for example, each single-entry `BTreeMap`
//! allocates a full `LeafNode` of 11 slots). Current-version files use the zero-allocation
//! streaming helpers here to peek headers, validate numeric/depth bounds, and deserialize directly
//! into typed structs; legacy migrations, newer-format salvage, and opaque metadata maps use
//! [`from_str_bounded`] / [`deserialize_bounded_map`] so crafted inputs cannot exhaust memory.

use std::borrow::Cow;
use std::fmt;

use serde::de::{self, DeserializeSeed, Deserializer, IgnoredAny, MapAccess, SeqAccess, Visitor};
use serde::ser::{
    self, Serialize, SerializeMap, SerializeSeq, SerializeStruct, SerializeStructVariant, SerializeTuple, SerializeTupleStruct,
    SerializeTupleVariant, Serializer,
};
use serde_json::{Map, Value, value::RawValue};

use crate::format::{Family, MAX_REAL};
use crate::{DocError, Result};

/// Estimated heap memory budget for any untyped `serde_json::Value` tree built during file read
/// (legacy migrations, newer-format salvage, or opaque metadata maps). Generous enough for real
/// legacy files and large metadata arrays while stopping crafted 80× expansion bombs well before
/// exhausting system memory.
pub const MAX_VALUE_MEMORY_BYTES: usize = 256 << 20;

/// Tighter estimated heap memory budget for small structured sub-objects (configuration rules,
/// material cards, face anchors, offset metadata, importer options).
pub const MAX_SMALL_VALUE_BYTES: usize = 4 << 20;

/// Estimated heap memory budget for opaque importer options carried by a design link.
/// Sized so any valid options payload up to the 1 MiB plugin JSON write limit (`MAX_JSON_BYTES`)
/// always reopens even under worst-case `BTreeMap` `LeafNode` expansion (~100× for 1-entry objects).
pub const MAX_OPTIONS_VALUE_BYTES: usize = 128 << 20;

/// The error of a value past its budget; [`is_past_budget`] tells it from text that isn't JSON.
const PAST_BUDGET: &str = "JSON expands past its memory budget";

/// Whether [`from_str_bounded`] stopped at its budget, rather than at text it can't read.
pub(crate) fn is_past_budget(error: &serde_json::Error) -> bool {
    error.to_string().starts_with(PAST_BUDGET)
}

const VALUE_SIZE: usize = std::mem::size_of::<Value>();
/// A non-empty `BTreeMap<String, Value>` allocates a `LeafNode` of 11 key/value pairs (~632 B).
const MAP_FIRST_ENTRY_OVERHEAD: usize = 640;
/// Amortized per-entry `BTreeMap<String, Value>` node overhead (covers the `(String, Value)` slot
/// and split `LeafNode`/internal node overhead).
const MAP_EXTRA_ENTRY_OVERHEAD: usize = 96;

fn charge<E: de::Error>(remaining: &mut usize, bytes: usize) -> std::result::Result<(), E> {
    if bytes > *remaining {
        return Err(E::custom(PAST_BUDGET));
    }
    *remaining -= bytes;
    Ok(())
}

/// Deserialize a `serde_json::Value` from `s`, aborting before heap usage can exceed `budget`.
pub fn from_str_bounded(s: &str, budget: usize) -> std::result::Result<Value, serde_json::Error> {
    from_str_bounded_opts(s, budget, false)
}

fn from_str_bounded_opts(s: &str, budget: usize, reject_duplicate_keys: bool) -> std::result::Result<Value, serde_json::Error> {
    let mut remaining = budget;
    charge::<serde_json::Error>(&mut remaining, VALUE_SIZE)?;
    let mut de = serde_json::Deserializer::from_str(s);
    let value = BoundedValueSeed { remaining: &mut remaining, reject_duplicate_keys }.deserialize(&mut de)?;
    de.end()?;
    Ok(value)
}

/// Deserialize a `serde_json::Value` from UTF-8 `bytes`, aborting before heap usage can exceed `budget`.
pub fn from_slice_bounded(bytes: &[u8], budget: usize) -> std::result::Result<Value, serde_json::Error> {
    let mut remaining = budget;
    charge::<serde_json::Error>(&mut remaining, VALUE_SIZE)?;
    let mut de = serde_json::Deserializer::from_slice(bytes);
    let value = BoundedValueSeed { remaining: &mut remaining, reject_duplicate_keys: false }.deserialize(&mut de)?;
    de.end()?;
    Ok(value)
}

/// Deserialize a `serde_json::Value` with an explicit estimated heap byte budget.
pub fn deserialize_bounded_value<'de, D: Deserializer<'de>>(deserializer: D, budget: usize) -> std::result::Result<Value, D::Error> {
    let mut remaining = budget;
    charge::<D::Error>(&mut remaining, VALUE_SIZE)?;
    BoundedValueSeed { remaining: &mut remaining, reject_duplicate_keys: false }.deserialize(deserializer)
}

/// Deserialize a `serde_json::Map<String, Value>` with an explicit estimated heap byte budget.
pub fn deserialize_bounded_map<'de, D: Deserializer<'de>>(deserializer: D, budget: usize) -> std::result::Result<Map<String, Value>, D::Error> {
    let mut remaining = budget;
    deserializer.deserialize_map(BoundedMapVisitor { remaining: &mut remaining, reject_duplicate_keys: false })
}

/// Deserialize a typed value directly from JSON text while bounding any untyped `deserialize_any`
/// buffering (such as serde's `Content` buffers for `#[serde(flatten)]` and internally tagged
/// enums) to `budget` estimated heap bytes. Reserved for top-level streaming types (`Document`,
/// `Drawing`, `SketchWire`, `ImportWire`, `MeshImportWire`); all other types route through
/// [`from_str_bounded_typed`] so they share [`solidcraft_geom::path_de::ValuePathDeserializer`].
pub fn from_str_bounded_streaming<'de, T: de::Deserialize<'de>>(s: &'de str, budget: usize) -> std::result::Result<T, serde_json::Error> {
    let mut remaining = budget;
    let mut de = serde_json::Deserializer::from_str(s);
    let value = T::deserialize(BudgetedDeserializer { inner: &mut de, remaining: &mut remaining })?;
    de.end()?;
    Ok(value)
}

/// Deserialize a typed value from JSON text under a heap memory budget, decoding through the
/// workspace's shared [`solidcraft_geom::path_de::ValuePathDeserializer`] so document types do
/// not monomorphize `BudgetedDeserializer` or `serde_json::de::Deserializer<StrRead>`.
pub fn from_str_bounded_typed<T: de::DeserializeOwned>(s: &str, budget: usize) -> std::result::Result<T, serde_json::Error> {
    let value = from_str_bounded_opts(s, budget, true)?;
    solidcraft_geom::path_de::from_value_ref(&value)
}

/// Deserialize a typed value from a `serde_json::Value` through the workspace's shared
/// [`solidcraft_geom::path_de::ValuePathDeserializer`] without round-tripping through JSON text.
pub fn from_value_bounded_typed<T: de::DeserializeOwned>(value: &Value, _budget: usize) -> std::result::Result<T, serde_json::Error> {
    solidcraft_geom::path_de::from_value_ref(value)
}

/// Drop-in replacement for `crate::json_budget::from_value_bounded` routed through [`from_value_bounded_typed`].
pub fn from_value_bounded<T: de::DeserializeOwned>(value: Value) -> std::result::Result<T, serde_json::Error> {
    from_value_bounded_typed(&value, MAX_VALUE_MEMORY_BYTES)
}

/// Serde `deserialize_with` helper for [`crate::LinkImporter::options`].
pub(crate) fn deserialize_options_value<'de, D: Deserializer<'de>>(deserializer: D) -> std::result::Result<Value, D::Error> {
    deserialize_bounded_value(deserializer, MAX_OPTIONS_VALUE_BYTES)
}

struct BoundedValueSeed<'a> {
    remaining: &'a mut usize,
    reject_duplicate_keys: bool,
}

impl<'de> DeserializeSeed<'de> for BoundedValueSeed<'_> {
    type Value = Value;

    fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> std::result::Result<Value, D::Error> {
        deserializer.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for BoundedValueSeed<'_> {
    type Value = Value;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("any valid JSON value within memory budget")
    }

    fn visit_bool<E: de::Error>(self, value: bool) -> std::result::Result<Value, E> {
        Ok(Value::Bool(value))
    }

    fn visit_i64<E: de::Error>(self, value: i64) -> std::result::Result<Value, E> {
        Ok(Value::Number(value.into()))
    }

    fn visit_u64<E: de::Error>(self, value: u64) -> std::result::Result<Value, E> {
        Ok(Value::Number(value.into()))
    }

    fn visit_f64<E: de::Error>(self, value: f64) -> std::result::Result<Value, E> {
        serde_json::Number::from_f64(value).map(Value::Number).ok_or_else(|| E::custom("non-finite JSON number"))
    }

    fn visit_str<E: de::Error>(self, value: &str) -> std::result::Result<Value, E> {
        charge(self.remaining, value.len())?;
        Ok(Value::String(value.to_owned()))
    }

    fn visit_string<E: de::Error>(self, value: String) -> std::result::Result<Value, E> {
        charge(self.remaining, value.len())?;
        Ok(Value::String(value))
    }

    fn visit_none<E: de::Error>(self) -> std::result::Result<Value, E> {
        Ok(Value::Null)
    }

    fn visit_some<D: Deserializer<'de>>(self, deserializer: D) -> std::result::Result<Value, D::Error> {
        self.deserialize(deserializer)
    }

    fn visit_unit<E: de::Error>(self) -> std::result::Result<Value, E> {
        Ok(Value::Null)
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> std::result::Result<Value, A::Error> {
        let mut vec = Vec::new();
        let mut accounted_cap = 0usize;
        while let Some(elem) =
            seq.next_element_seed(BoundedValueSeed { remaining: &mut *self.remaining, reject_duplicate_keys: self.reject_duplicate_keys })?
        {
            if vec.len() == vec.capacity() {
                let next_cap = if vec.capacity() == 0 { 4 } else { vec.capacity().saturating_mul(2) };
                let delta = next_cap.saturating_sub(accounted_cap).saturating_mul(VALUE_SIZE);
                charge(self.remaining, delta)?;
                accounted_cap = next_cap;
            }
            vec.push(elem);
            if vec.capacity() > accounted_cap {
                let delta = (vec.capacity() - accounted_cap).saturating_mul(VALUE_SIZE);
                charge(self.remaining, delta)?;
                accounted_cap = vec.capacity();
            }
        }
        Ok(Value::Array(vec))
    }

    fn visit_map<A: MapAccess<'de>>(self, map: A) -> std::result::Result<Value, A::Error> {
        BoundedMapVisitor { remaining: self.remaining, reject_duplicate_keys: self.reject_duplicate_keys }.visit_map(map).map(Value::Object)
    }
}

struct BoundedKeySeed<'a> {
    remaining: &'a mut usize,
    overhead: usize,
}

impl<'de> DeserializeSeed<'de> for BoundedKeySeed<'_> {
    type Value = String;

    fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> std::result::Result<String, D::Error> {
        deserializer.deserialize_str(self)
    }
}

impl Visitor<'_> for BoundedKeySeed<'_> {
    type Value = String;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a JSON object key within memory budget")
    }

    fn visit_str<E: de::Error>(self, v: &str) -> std::result::Result<String, E> {
        charge(self.remaining, self.overhead.saturating_add(v.len()))?;
        Ok(v.to_owned())
    }

    fn visit_string<E: de::Error>(self, v: String) -> std::result::Result<String, E> {
        charge(self.remaining, self.overhead.saturating_add(v.len()))?;
        Ok(v)
    }
}

struct BoundedMapVisitor<'a> {
    remaining: &'a mut usize,
    reject_duplicate_keys: bool,
}

impl<'de> Visitor<'de> for BoundedMapVisitor<'_> {
    type Value = Map<String, Value>;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a JSON object within memory budget")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut access: A) -> std::result::Result<Map<String, Value>, A::Error> {
        let mut map = Map::new();
        let mut first = true;
        loop {
            let overhead = if first { MAP_FIRST_ENTRY_OVERHEAD } else { MAP_EXTRA_ENTRY_OVERHEAD };
            let Some(key) = access.next_key_seed(BoundedKeySeed { remaining: &mut *self.remaining, overhead })? else { break };
            first = false;
            if self.reject_duplicate_keys && map.contains_key(&key) {
                return Err(de::Error::custom(format_args!("duplicate field `{key}`")));
            }
            let value =
                access.next_value_seed(BoundedValueSeed { remaining: &mut *self.remaining, reject_duplicate_keys: self.reject_duplicate_keys })?;
            map.insert(key, value);
        }
        Ok(map)
    }
}

pub(crate) struct BudgetedDeserializer<'a, D> {
    inner: D,
    remaining: &'a mut usize,
}

struct BudgetedSeed<'a, S> {
    inner: S,
    remaining: &'a mut usize,
}

impl<'de, S: DeserializeSeed<'de>> DeserializeSeed<'de> for BudgetedSeed<'_, S> {
    type Value = S::Value;

    fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> std::result::Result<S::Value, D::Error> {
        self.inner.deserialize(BudgetedDeserializer { inner: deserializer, remaining: self.remaining })
    }
}

struct BudgetedVisitor<'a, V> {
    inner: V,
    remaining: &'a mut usize,
}

struct BudgetedSeqAccess<'a, A> {
    inner: A,
    remaining: &'a mut usize,
}

impl<'de, A: SeqAccess<'de>> SeqAccess<'de> for BudgetedSeqAccess<'_, A> {
    type Error = A::Error;

    fn next_element_seed<T: DeserializeSeed<'de>>(&mut self, seed: T) -> std::result::Result<Option<T::Value>, A::Error> {
        let saved = *self.remaining;
        let res = self.inner.next_element_seed(BudgetedSeed { inner: seed, remaining: &mut *self.remaining })?;
        *self.remaining = saved;
        Ok(res)
    }

    fn size_hint(&self) -> Option<usize> {
        self.inner.size_hint()
    }
}

struct BudgetedMapAccess<'a, A> {
    inner: A,
    remaining: &'a mut usize,
}

impl<'de, A: MapAccess<'de>> MapAccess<'de> for BudgetedMapAccess<'_, A> {
    type Error = A::Error;

    fn next_key_seed<K: DeserializeSeed<'de>>(&mut self, seed: K) -> std::result::Result<Option<K::Value>, A::Error> {
        self.inner.next_key_seed(BudgetedSeed { inner: seed, remaining: &mut *self.remaining })
    }

    fn next_value_seed<V: DeserializeSeed<'de>>(&mut self, seed: V) -> std::result::Result<V::Value, A::Error> {
        self.inner.next_value_seed(BudgetedSeed { inner: seed, remaining: &mut *self.remaining })
    }

    fn size_hint(&self) -> Option<usize> {
        self.inner.size_hint()
    }
}

struct BudgetedEnumAccess<'a, A> {
    inner: A,
    remaining: &'a mut usize,
}

impl<'de, 'a, A: de::EnumAccess<'de>> de::EnumAccess<'de> for BudgetedEnumAccess<'a, A> {
    type Error = A::Error;
    type Variant = BudgetedVariantAccess<'a, A::Variant>;

    fn variant_seed<V: DeserializeSeed<'de>>(self, seed: V) -> std::result::Result<(V::Value, Self::Variant), A::Error> {
        let (val, variant) = self.inner.variant_seed(BudgetedSeed { inner: seed, remaining: &mut *self.remaining })?;
        Ok((val, BudgetedVariantAccess { inner: variant, remaining: self.remaining }))
    }
}

struct BudgetedVariantAccess<'a, A> {
    inner: A,
    remaining: &'a mut usize,
}

impl<'de, A: de::VariantAccess<'de>> de::VariantAccess<'de> for BudgetedVariantAccess<'_, A> {
    type Error = A::Error;

    fn unit_variant(self) -> std::result::Result<(), A::Error> {
        self.inner.unit_variant()
    }

    fn newtype_variant_seed<T: DeserializeSeed<'de>>(self, seed: T) -> std::result::Result<T::Value, A::Error> {
        self.inner.newtype_variant_seed(BudgetedSeed { inner: seed, remaining: self.remaining })
    }

    fn tuple_variant<V: Visitor<'de>>(self, len: usize, visitor: V) -> std::result::Result<V::Value, A::Error> {
        self.inner.tuple_variant(len, BudgetedVisitor { inner: visitor, remaining: self.remaining })
    }

    fn struct_variant<V: Visitor<'de>>(self, fields: &'static [&'static str], visitor: V) -> std::result::Result<V::Value, A::Error> {
        self.inner.struct_variant(fields, BudgetedVisitor { inner: visitor, remaining: self.remaining })
    }
}

impl<'de, V: Visitor<'de>> Visitor<'de> for BudgetedVisitor<'_, V> {
    type Value = V::Value;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.inner.expecting(f)
    }

    fn visit_bool<E: de::Error>(self, v: bool) -> std::result::Result<V::Value, E> {
        self.inner.visit_bool(v)
    }

    fn visit_i8<E: de::Error>(self, v: i8) -> std::result::Result<V::Value, E> {
        self.inner.visit_i8(v)
    }

    fn visit_i16<E: de::Error>(self, v: i16) -> std::result::Result<V::Value, E> {
        self.inner.visit_i16(v)
    }

    fn visit_i32<E: de::Error>(self, v: i32) -> std::result::Result<V::Value, E> {
        self.inner.visit_i32(v)
    }

    fn visit_i64<E: de::Error>(self, v: i64) -> std::result::Result<V::Value, E> {
        self.inner.visit_i64(v)
    }

    fn visit_u8<E: de::Error>(self, v: u8) -> std::result::Result<V::Value, E> {
        self.inner.visit_u8(v)
    }

    fn visit_u16<E: de::Error>(self, v: u16) -> std::result::Result<V::Value, E> {
        self.inner.visit_u16(v)
    }

    fn visit_u32<E: de::Error>(self, v: u32) -> std::result::Result<V::Value, E> {
        self.inner.visit_u32(v)
    }

    fn visit_u64<E: de::Error>(self, v: u64) -> std::result::Result<V::Value, E> {
        self.inner.visit_u64(v)
    }

    fn visit_f32<E: de::Error>(self, v: f32) -> std::result::Result<V::Value, E> {
        self.inner.visit_f32(v)
    }

    fn visit_f64<E: de::Error>(self, v: f64) -> std::result::Result<V::Value, E> {
        self.inner.visit_f64(v)
    }

    fn visit_char<E: de::Error>(self, v: char) -> std::result::Result<V::Value, E> {
        self.inner.visit_char(v)
    }

    fn visit_str<E: de::Error>(self, v: &str) -> std::result::Result<V::Value, E> {
        self.inner.visit_str(v)
    }

    fn visit_borrowed_str<E: de::Error>(self, v: &'de str) -> std::result::Result<V::Value, E> {
        self.inner.visit_borrowed_str(v)
    }

    fn visit_string<E: de::Error>(self, v: String) -> std::result::Result<V::Value, E> {
        self.inner.visit_string(v)
    }

    fn visit_bytes<E: de::Error>(self, v: &[u8]) -> std::result::Result<V::Value, E> {
        self.inner.visit_bytes(v)
    }

    fn visit_borrowed_bytes<E: de::Error>(self, v: &'de [u8]) -> std::result::Result<V::Value, E> {
        self.inner.visit_borrowed_bytes(v)
    }

    fn visit_byte_buf<E: de::Error>(self, v: Vec<u8>) -> std::result::Result<V::Value, E> {
        self.inner.visit_byte_buf(v)
    }

    fn visit_none<E: de::Error>(self) -> std::result::Result<V::Value, E> {
        self.inner.visit_none()
    }

    fn visit_some<D: Deserializer<'de>>(self, deserializer: D) -> std::result::Result<V::Value, D::Error> {
        self.inner.visit_some(BudgetedDeserializer { inner: deserializer, remaining: self.remaining })
    }

    fn visit_unit<E: de::Error>(self) -> std::result::Result<V::Value, E> {
        self.inner.visit_unit()
    }

    fn visit_newtype_struct<D: Deserializer<'de>>(self, deserializer: D) -> std::result::Result<V::Value, D::Error> {
        self.inner.visit_newtype_struct(BudgetedDeserializer { inner: deserializer, remaining: self.remaining })
    }

    fn visit_seq<A: SeqAccess<'de>>(self, seq: A) -> std::result::Result<V::Value, A::Error> {
        self.inner.visit_seq(BudgetedSeqAccess { inner: seq, remaining: self.remaining })
    }

    fn visit_map<A: MapAccess<'de>>(self, map: A) -> std::result::Result<V::Value, A::Error> {
        let saved = *self.remaining;
        let res = self.inner.visit_map(BudgetedMapAccess { inner: map, remaining: &mut *self.remaining });
        *self.remaining = saved;
        res
    }

    fn visit_enum<A: de::EnumAccess<'de>>(self, data: A) -> std::result::Result<V::Value, A::Error> {
        self.inner.visit_enum(BudgetedEnumAccess { inner: data, remaining: self.remaining })
    }
}

impl<'de, D: Deserializer<'de>> Deserializer<'de> for BudgetedDeserializer<'_, D> {
    type Error = D::Error;

    fn deserialize_any<V: Visitor<'de>>(self, visitor: V) -> std::result::Result<V::Value, D::Error> {
        charge::<D::Error>(self.remaining, VALUE_SIZE)?;
        let value = BoundedValueSeed { remaining: &mut *self.remaining, reject_duplicate_keys: false }.deserialize(self.inner)?;
        value.deserialize_any(visitor).map_err(de::Error::custom)
    }

    fn deserialize_bool<V: Visitor<'de>>(self, visitor: V) -> std::result::Result<V::Value, D::Error> {
        self.inner.deserialize_bool(visitor)
    }

    fn deserialize_i8<V: Visitor<'de>>(self, visitor: V) -> std::result::Result<V::Value, D::Error> {
        self.inner.deserialize_i8(visitor)
    }

    fn deserialize_i16<V: Visitor<'de>>(self, visitor: V) -> std::result::Result<V::Value, D::Error> {
        self.inner.deserialize_i16(visitor)
    }

    fn deserialize_i32<V: Visitor<'de>>(self, visitor: V) -> std::result::Result<V::Value, D::Error> {
        self.inner.deserialize_i32(visitor)
    }

    fn deserialize_i64<V: Visitor<'de>>(self, visitor: V) -> std::result::Result<V::Value, D::Error> {
        self.inner.deserialize_i64(visitor)
    }

    fn deserialize_u8<V: Visitor<'de>>(self, visitor: V) -> std::result::Result<V::Value, D::Error> {
        self.inner.deserialize_u8(visitor)
    }

    fn deserialize_u16<V: Visitor<'de>>(self, visitor: V) -> std::result::Result<V::Value, D::Error> {
        self.inner.deserialize_u16(visitor)
    }

    fn deserialize_u32<V: Visitor<'de>>(self, visitor: V) -> std::result::Result<V::Value, D::Error> {
        self.inner.deserialize_u32(visitor)
    }

    fn deserialize_u64<V: Visitor<'de>>(self, visitor: V) -> std::result::Result<V::Value, D::Error> {
        self.inner.deserialize_u64(visitor)
    }

    fn deserialize_f32<V: Visitor<'de>>(self, visitor: V) -> std::result::Result<V::Value, D::Error> {
        self.inner.deserialize_f32(visitor)
    }

    fn deserialize_f64<V: Visitor<'de>>(self, visitor: V) -> std::result::Result<V::Value, D::Error> {
        self.inner.deserialize_f64(visitor)
    }

    fn deserialize_char<V: Visitor<'de>>(self, visitor: V) -> std::result::Result<V::Value, D::Error> {
        self.inner.deserialize_char(visitor)
    }

    fn deserialize_str<V: Visitor<'de>>(self, visitor: V) -> std::result::Result<V::Value, D::Error> {
        self.inner.deserialize_str(visitor)
    }

    fn deserialize_string<V: Visitor<'de>>(self, visitor: V) -> std::result::Result<V::Value, D::Error> {
        self.inner.deserialize_string(visitor)
    }

    fn deserialize_bytes<V: Visitor<'de>>(self, visitor: V) -> std::result::Result<V::Value, D::Error> {
        self.inner.deserialize_bytes(visitor)
    }

    fn deserialize_byte_buf<V: Visitor<'de>>(self, visitor: V) -> std::result::Result<V::Value, D::Error> {
        self.inner.deserialize_byte_buf(visitor)
    }

    fn deserialize_option<V: Visitor<'de>>(self, visitor: V) -> std::result::Result<V::Value, D::Error> {
        self.inner.deserialize_option(BudgetedVisitor { inner: visitor, remaining: self.remaining })
    }

    fn deserialize_unit<V: Visitor<'de>>(self, visitor: V) -> std::result::Result<V::Value, D::Error> {
        self.inner.deserialize_unit(visitor)
    }

    fn deserialize_unit_struct<V: Visitor<'de>>(self, name: &'static str, visitor: V) -> std::result::Result<V::Value, D::Error> {
        self.inner.deserialize_unit_struct(name, visitor)
    }

    fn deserialize_newtype_struct<V: Visitor<'de>>(self, name: &'static str, visitor: V) -> std::result::Result<V::Value, D::Error> {
        self.inner.deserialize_newtype_struct(name, BudgetedVisitor { inner: visitor, remaining: self.remaining })
    }

    fn deserialize_seq<V: Visitor<'de>>(self, visitor: V) -> std::result::Result<V::Value, D::Error> {
        self.inner.deserialize_seq(BudgetedVisitor { inner: visitor, remaining: self.remaining })
    }

    fn deserialize_tuple<V: Visitor<'de>>(self, len: usize, visitor: V) -> std::result::Result<V::Value, D::Error> {
        self.inner.deserialize_tuple(len, BudgetedVisitor { inner: visitor, remaining: self.remaining })
    }

    fn deserialize_tuple_struct<V: Visitor<'de>>(self, name: &'static str, len: usize, visitor: V) -> std::result::Result<V::Value, D::Error> {
        self.inner.deserialize_tuple_struct(name, len, BudgetedVisitor { inner: visitor, remaining: self.remaining })
    }

    fn deserialize_map<V: Visitor<'de>>(self, visitor: V) -> std::result::Result<V::Value, D::Error> {
        self.inner.deserialize_map(BudgetedVisitor { inner: visitor, remaining: self.remaining })
    }

    fn deserialize_struct<V: Visitor<'de>>(
        self,
        name: &'static str,
        fields: &'static [&'static str],
        visitor: V,
    ) -> std::result::Result<V::Value, D::Error> {
        self.inner.deserialize_struct(name, fields, BudgetedVisitor { inner: visitor, remaining: self.remaining })
    }

    fn deserialize_enum<V: Visitor<'de>>(
        self,
        name: &'static str,
        variants: &'static [&'static str],
        visitor: V,
    ) -> std::result::Result<V::Value, D::Error> {
        self.inner.deserialize_enum(name, variants, BudgetedVisitor { inner: visitor, remaining: self.remaining })
    }

    fn deserialize_identifier<V: Visitor<'de>>(self, visitor: V) -> std::result::Result<V::Value, D::Error> {
        self.inner.deserialize_identifier(visitor)
    }

    fn deserialize_ignored_any<V: Visitor<'de>>(self, visitor: V) -> std::result::Result<V::Value, D::Error> {
        self.inner.deserialize_ignored_any(visitor)
    }

    fn is_human_readable(&self) -> bool {
        self.inner.is_human_readable()
    }
}

/// Borrowed-when-unescaped JSON map key so streaming visitors avoid heap allocations for plain keys.
pub(crate) struct BorrowedKey<'de>(pub Cow<'de, str>);

impl<'de> de::Deserialize<'de> for BorrowedKey<'de> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
        struct KeyVisitor;
        impl<'de> Visitor<'de> for KeyVisitor {
            type Value = BorrowedKey<'de>;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a JSON object key")
            }
            fn visit_borrowed_str<E: de::Error>(self, v: &'de str) -> std::result::Result<Self::Value, E> {
                Ok(BorrowedKey(Cow::Borrowed(v)))
            }
            fn visit_str<E: de::Error>(self, v: &str) -> std::result::Result<Self::Value, E> {
                Ok(BorrowedKey(Cow::Owned(v.to_owned())))
            }
            fn visit_string<E: de::Error>(self, v: String) -> std::result::Result<Self::Value, E> {
                Ok(BorrowedKey(Cow::Owned(v)))
            }
        }
        deserializer.deserialize_str(KeyVisitor)
    }
}

/// Format header peeked directly from JSON text without allocating a `serde_json::Value` tree.
pub(crate) struct Header<'de> {
    pub version: u32,
    pub applied: Option<Vec<String>>,
    pub drawings: Option<&'de RawValue>,
    pub has_unit_word_params: bool,
    /// A top-level record list of a design is past its ceiling (`document too large`). Said by the
    /// caller, as a newer file's wording differs.
    pub too_large: bool,
}

enum FormatField {
    Absent,
    NotString,
    Str(String),
}

enum PendingField {
    Absent,
    Invalid,
    Valid(Vec<String>),
}

/// Validate JSON syntax and extract a family's version header (and optional top-level `drawings`
/// raw slice) in one zero-DOM streaming pass, matching [`Family::take_version`]'s exact errors.
/// With `ceilings` (a design), it also counts the top-level record lists (`features`, `params`,
/// `components`, `occurrences`, `timeline_groups`) against their ceilings, the one place those
/// live, and reports an oversized one in [`Header::too_large`] before anything is built.
pub(crate) fn peek_header<'de>(family: &Family<'_>, s: &'de str, capture_drawings: bool, ceilings: bool) -> Result<Header<'de>> {
    struct RawHeader<'de> {
        is_object: bool,
        format: FormatField,
        pending: PendingField,
        drawings: Option<&'de RawValue>,
        has_unit_word_params: bool,
    }
    struct FormatSeed;
    impl<'de> DeserializeSeed<'de> for FormatSeed {
        type Value = FormatField;
        fn deserialize<D: Deserializer<'de>>(self, d: D) -> std::result::Result<FormatField, D::Error> {
            struct V;
            impl<'de> Visitor<'de> for V {
                type Value = FormatField;
                fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                    f.write_str("a format string")
                }
                fn visit_str<E: de::Error>(self, v: &str) -> std::result::Result<FormatField, E> {
                    Ok(FormatField::Str(v.to_owned()))
                }
                fn visit_string<E: de::Error>(self, v: String) -> std::result::Result<FormatField, E> {
                    Ok(FormatField::Str(v))
                }
                fn visit_bool<E: de::Error>(self, _: bool) -> std::result::Result<FormatField, E> {
                    Ok(FormatField::NotString)
                }
                fn visit_i64<E: de::Error>(self, _: i64) -> std::result::Result<FormatField, E> {
                    Ok(FormatField::NotString)
                }
                fn visit_u64<E: de::Error>(self, _: u64) -> std::result::Result<FormatField, E> {
                    Ok(FormatField::NotString)
                }
                fn visit_f64<E: de::Error>(self, _: f64) -> std::result::Result<FormatField, E> {
                    Ok(FormatField::NotString)
                }
                fn visit_unit<E: de::Error>(self) -> std::result::Result<FormatField, E> {
                    Ok(FormatField::NotString)
                }
                fn visit_none<E: de::Error>(self) -> std::result::Result<FormatField, E> {
                    Ok(FormatField::NotString)
                }
                fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> std::result::Result<FormatField, A::Error> {
                    while seq.next_element::<IgnoredAny>()?.is_some() {}
                    Ok(FormatField::NotString)
                }
                fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> std::result::Result<FormatField, A::Error> {
                    while map.next_entry::<IgnoredAny, IgnoredAny>()?.is_some() {}
                    Ok(FormatField::NotString)
                }
            }
            d.deserialize_any(V)
        }
    }
    struct PendingSeed;
    impl<'de> DeserializeSeed<'de> for PendingSeed {
        type Value = PendingField;
        fn deserialize<D: Deserializer<'de>>(self, d: D) -> std::result::Result<PendingField, D::Error> {
            struct V;
            impl<'de> Visitor<'de> for V {
                type Value = PendingField;
                fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                    f.write_str("a short list of pending format names")
                }
                fn visit_bool<E: de::Error>(self, _: bool) -> std::result::Result<PendingField, E> {
                    Ok(PendingField::Invalid)
                }
                fn visit_i64<E: de::Error>(self, _: i64) -> std::result::Result<PendingField, E> {
                    Ok(PendingField::Invalid)
                }
                fn visit_u64<E: de::Error>(self, _: u64) -> std::result::Result<PendingField, E> {
                    Ok(PendingField::Invalid)
                }
                fn visit_f64<E: de::Error>(self, _: f64) -> std::result::Result<PendingField, E> {
                    Ok(PendingField::Invalid)
                }
                fn visit_str<E: de::Error>(self, _: &str) -> std::result::Result<PendingField, E> {
                    Ok(PendingField::Invalid)
                }
                fn visit_unit<E: de::Error>(self) -> std::result::Result<PendingField, E> {
                    Ok(PendingField::Invalid)
                }
                fn visit_none<E: de::Error>(self) -> std::result::Result<PendingField, E> {
                    Ok(PendingField::Invalid)
                }
                fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> std::result::Result<PendingField, A::Error> {
                    while map.next_entry::<IgnoredAny, IgnoredAny>()?.is_some() {}
                    Ok(PendingField::Invalid)
                }
                fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> std::result::Result<PendingField, A::Error> {
                    let mut names = Vec::new();
                    let mut valid = true;
                    while let Some(item) = seq.next_element_seed(FormatSeed)? {
                        if valid {
                            match item {
                                FormatField::Str(name) if name.len() <= 128 && names.len() < 1000 => names.push(name),
                                _ => {
                                    valid = false;
                                    names.clear();
                                }
                            }
                        }
                    }
                    Ok(if valid { PendingField::Valid(names) } else { PendingField::Invalid })
                }
            }
            d.deserialize_any(V)
        }
    }
    struct RootVisitor<'a> {
        capture_drawings: bool,
        ceilings: bool,
        over: &'a std::cell::Cell<bool>,
    }
    impl<'de> Visitor<'de> for RootVisitor<'_> {
        type Value = RawHeader<'de>;
        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("any valid JSON value")
        }
        fn visit_bool<E: de::Error>(self, _: bool) -> std::result::Result<Self::Value, E> {
            Ok(RawHeader {
                is_object: false,
                format: FormatField::Absent,
                pending: PendingField::Absent,
                drawings: None,
                has_unit_word_params: false,
            })
        }
        fn visit_i64<E: de::Error>(self, _: i64) -> std::result::Result<Self::Value, E> {
            Ok(RawHeader {
                is_object: false,
                format: FormatField::Absent,
                pending: PendingField::Absent,
                drawings: None,
                has_unit_word_params: false,
            })
        }
        fn visit_u64<E: de::Error>(self, _: u64) -> std::result::Result<Self::Value, E> {
            Ok(RawHeader {
                is_object: false,
                format: FormatField::Absent,
                pending: PendingField::Absent,
                drawings: None,
                has_unit_word_params: false,
            })
        }
        fn visit_f64<E: de::Error>(self, _: f64) -> std::result::Result<Self::Value, E> {
            Ok(RawHeader {
                is_object: false,
                format: FormatField::Absent,
                pending: PendingField::Absent,
                drawings: None,
                has_unit_word_params: false,
            })
        }
        fn visit_str<E: de::Error>(self, _: &str) -> std::result::Result<Self::Value, E> {
            Ok(RawHeader {
                is_object: false,
                format: FormatField::Absent,
                pending: PendingField::Absent,
                drawings: None,
                has_unit_word_params: false,
            })
        }
        fn visit_unit<E: de::Error>(self) -> std::result::Result<Self::Value, E> {
            Ok(RawHeader {
                is_object: false,
                format: FormatField::Absent,
                pending: PendingField::Absent,
                drawings: None,
                has_unit_word_params: false,
            })
        }
        fn visit_none<E: de::Error>(self) -> std::result::Result<Self::Value, E> {
            Ok(RawHeader {
                is_object: false,
                format: FormatField::Absent,
                pending: PendingField::Absent,
                drawings: None,
                has_unit_word_params: false,
            })
        }
        fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> std::result::Result<Self::Value, A::Error> {
            while seq.next_element_seed(DepthCheckedSkip(1))?.is_some() {}
            Ok(RawHeader {
                is_object: false,
                format: FormatField::Absent,
                pending: PendingField::Absent,
                drawings: None,
                has_unit_word_params: false,
            })
        }
        fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> std::result::Result<Self::Value, A::Error> {
            let mut format = FormatField::Absent;
            let mut pending = PendingField::Absent;
            let mut drawings = None;
            let mut has_unit_word_params = false;
            while let Some(key) = map.next_key::<BorrowedKey<'de>>()? {
                match key.0.as_ref() {
                    "format" => format = map.next_value_seed(FormatSeed)?,
                    "format_pending" => pending = map.next_value_seed(PendingSeed)?,
                    "drawings" if self.capture_drawings => drawings = Some(map.next_value::<&'de RawValue>()?),
                    "features" | "params" | "components" | "occurrences" | "timeline_groups" if self.ceilings => {
                        let max = match key.0.as_ref() {
                            "params" => crate::document::MAX_PARAMS,
                            "occurrences" => crate::assembly::MAX_OCCURRENCES,
                            _ => crate::document::MAX_FEATURES,
                        };
                        map.next_value_seed(CountedSkip { max, over: self.over })?;
                    }
                    "unit_word_params" => {
                        has_unit_word_params = true;
                        map.next_value_seed(DepthCheckedSkip(1))?;
                    }
                    _ => {
                        map.next_value_seed(DepthCheckedSkip(1))?;
                    }
                }
            }
            Ok(RawHeader { is_object: true, format, pending, drawings, has_unit_word_params })
        }
    }

    /// A top-level record list of a design, skipped but counted: past `max` entries the file is too
    /// large, said before anything is built from it or upgraded. The one place these ceilings live.
    struct CountedSkip<'a> {
        max: usize,
        over: &'a std::cell::Cell<bool>,
    }
    impl<'de> DeserializeSeed<'de> for CountedSkip<'_> {
        type Value = ();
        fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> std::result::Result<(), D::Error> {
            deserializer.deserialize_any(self)
        }
    }
    impl<'de> Visitor<'de> for CountedSkip<'_> {
        type Value = ();
        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("any JSON value within recursion limit")
        }
        fn visit_bool<E: de::Error>(self, _: bool) -> std::result::Result<(), E> {
            Ok(())
        }
        fn visit_i64<E: de::Error>(self, _: i64) -> std::result::Result<(), E> {
            Ok(())
        }
        fn visit_u64<E: de::Error>(self, _: u64) -> std::result::Result<(), E> {
            Ok(())
        }
        fn visit_f64<E: de::Error>(self, _: f64) -> std::result::Result<(), E> {
            Ok(())
        }
        fn visit_str<E: de::Error>(self, _: &str) -> std::result::Result<(), E> {
            Ok(())
        }
        fn visit_none<E: de::Error>(self) -> std::result::Result<(), E> {
            Ok(())
        }
        fn visit_unit<E: de::Error>(self) -> std::result::Result<(), E> {
            Ok(())
        }
        fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> std::result::Result<(), A::Error> {
            let mut count = 0usize;
            while seq.next_element_seed(DepthCheckedSkip(2))?.is_some() {
                count += 1;
                if count > self.max {
                    // Said by the caller once the header is known: skip the rest, uncounted.
                    self.over.set(true);
                    while seq.next_element_seed(DepthCheckedSkip(2))?.is_some() {}
                    return Ok(());
                }
            }
            Ok(())
        }
        fn visit_map<A: MapAccess<'de>>(self, map: A) -> std::result::Result<(), A::Error> {
            DepthCheckedSkip(1).visit_map(map)
        }
    }

    struct DepthCheckedSkip(usize);
    impl<'de> DeserializeSeed<'de> for DepthCheckedSkip {
        type Value = ();
        fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> std::result::Result<(), D::Error> {
            if self.0 > 128 {
                return Err(de::Error::custom("recursion limit exceeded"));
            }
            deserializer.deserialize_any(self)
        }
    }
    impl<'de> Visitor<'de> for DepthCheckedSkip {
        type Value = ();
        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("any JSON value within recursion limit")
        }
        fn visit_bool<E: de::Error>(self, _: bool) -> std::result::Result<(), E> {
            Ok(())
        }
        fn visit_i64<E: de::Error>(self, _: i64) -> std::result::Result<(), E> {
            Ok(())
        }
        fn visit_u64<E: de::Error>(self, _: u64) -> std::result::Result<(), E> {
            Ok(())
        }
        fn visit_f64<E: de::Error>(self, _: f64) -> std::result::Result<(), E> {
            Ok(())
        }
        fn visit_str<E: de::Error>(self, _: &str) -> std::result::Result<(), E> {
            Ok(())
        }
        fn visit_none<E: de::Error>(self) -> std::result::Result<(), E> {
            Ok(())
        }
        fn visit_unit<E: de::Error>(self) -> std::result::Result<(), E> {
            Ok(())
        }
        fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> std::result::Result<(), A::Error> {
            let next = self.0 + 1;
            while seq.next_element_seed(DepthCheckedSkip(next))?.is_some() {}
            Ok(())
        }
        fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> std::result::Result<(), A::Error> {
            let next = self.0 + 1;
            while map.next_key::<IgnoredAny>()?.is_some() {
                map.next_value_seed(DepthCheckedSkip(next))?;
            }
            Ok(())
        }
    }

    let (app, noun) = (family.app, family.noun);
    let mut de = serde_json::Deserializer::from_str(s);
    let over = std::cell::Cell::new(false);
    let parsed = de.deserialize_any(RootVisitor { capture_drawings, ceilings, over: &over }).and_then(|raw| de.end().map(|()| raw));
    let raw = parsed.map_err(|e| DocError::Invalid(format!("not a {app} {noun}: {e}")))?;
    let not_ours = |what: String| DocError::Invalid(format!("not a {app} {noun} ({what})"));
    if !raw.is_object {
        return Err(not_ours("expected a JSON object".into()));
    }
    let version = match raw.format {
        FormatField::Absent => family.untagged.ok_or_else(|| not_ours("no format".into()))?,
        FormatField::NotString => return Err(not_ours("format is not a string".into())),
        FormatField::Str(f) => family.version_of(&f).ok_or_else(|| not_ours(format!("format `{f}`")))?,
    };
    let applied = match raw.pending {
        PendingField::Absent => None,
        PendingField::Invalid => return Err(DocError::Invalid(format!("damaged {noun}: `format_pending` is not a short list of names"))),
        PendingField::Valid(names) => Some(names),
    };
    if version == 0 {
        return Err(not_ours("format 0".into()));
    }
    Ok(Header { version, applied, drawings: raw.drawings, has_unit_word_params: raw.has_unit_word_params, too_large: over.get() })
}

/// Zero-allocation streaming visitor that enforces the same depth (`<= 64`) and float range
/// (`<= MAX_REAL`) rules for every design and drawing number, storing the exact `DocError` into `error`.
pub(crate) struct NumberDepthSeed<'a> {
    pub noun: &'static str,
    pub depth: usize,
    pub error: &'a mut Option<DocError>,
}

impl<'de> DeserializeSeed<'de> for NumberDepthSeed<'_> {
    type Value = ();

    fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> std::result::Result<(), D::Error> {
        if self.depth > 64 {
            *self.error = Some(DocError::Invalid(format!("damaged {}: nested too deeply", self.noun)));
            return Err(de::Error::custom("nested too deeply"));
        }
        deserializer.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for NumberDepthSeed<'_> {
    type Value = ();

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("any valid JSON value")
    }

    fn visit_bool<E: de::Error>(self, _: bool) -> std::result::Result<(), E> {
        Ok(())
    }

    fn visit_i64<E: de::Error>(self, _: i64) -> std::result::Result<(), E> {
        Ok(())
    }

    fn visit_u64<E: de::Error>(self, _: u64) -> std::result::Result<(), E> {
        Ok(())
    }

    fn visit_f64<E: de::Error>(self, x: f64) -> std::result::Result<(), E> {
        if !(x.is_finite() && x.abs() <= MAX_REAL) {
            *self.error = Some(DocError::Invalid(format!("damaged {}: the number {x} is out of range", self.noun)));
            return Err(de::Error::custom("number out of range"));
        }
        Ok(())
    }

    fn visit_str<E: de::Error>(self, _: &str) -> std::result::Result<(), E> {
        Ok(())
    }

    fn visit_unit<E: de::Error>(self) -> std::result::Result<(), E> {
        Ok(())
    }

    fn visit_none<E: de::Error>(self) -> std::result::Result<(), E> {
        Ok(())
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> std::result::Result<(), A::Error> {
        while seq.next_element_seed(NumberDepthSeed { noun: self.noun, depth: self.depth + 1, error: self.error })?.is_some() {}
        Ok(())
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> std::result::Result<(), A::Error> {
        while map.next_key::<IgnoredAny>()?.is_some() {
            map.next_value_seed(NumberDepthSeed { noun: self.noun, depth: self.depth + 1, error: self.error })?;
        }
        Ok(())
    }
}

/// Stream-check depth and float ranges in a JSON slice without allocating any `Value`.
pub(crate) fn check_numbers_str(s: &str, noun: &'static str, depth: usize) -> Result<()> {
    let mut error = None;
    let mut de = serde_json::Deserializer::from_str(s);
    let res = NumberDepthSeed { noun, depth, error: &mut error }.deserialize(&mut de).and_then(|()| de.end());
    if let Some(err) = error {
        return Err(err);
    }
    res.map_err(|e| DocError::Invalid(format!("damaged {noun}: {e}")))
}

/// Zero-allocation `serde::Serializer` checking that every serialized float in a typed `Document`
/// (outside top-level `metadata`, `components[*].metadata`, `links.<id>.inherited_metadata`, and
/// `user_materials[*].physical_card`) is finite and within `±MAX_REAL`, and that nesting stays
/// within depth 64.
pub(crate) fn check_typed_design_numbers(doc: &crate::Document) -> Result<()> {
    doc.serialize(NumberCheckSerializer { depth: 0, mode: CheckMode::Root }).map_err(|e| e.0)
}

#[derive(Debug)]
struct CheckError(DocError);

impl fmt::Display for CheckError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(&self.0, f)
    }
}

impl std::error::Error for CheckError {}

impl ser::Error for CheckError {
    fn custom<T: fmt::Display>(msg: T) -> Self {
        Self(DocError::Invalid(format!("design file: {msg}")))
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum CheckMode {
    Root,
    Components,
    Component,
    Links,
    Link,
    UserMaterials,
    UserMaterial,
    Skip,
    Normal,
}

#[derive(Clone, Copy)]
struct NumberCheckSerializer {
    depth: usize,
    mode: CheckMode,
}

impl NumberCheckSerializer {
    fn check_depth(self) -> std::result::Result<(), CheckError> {
        if self.mode != CheckMode::Skip && self.depth > 64 {
            return Err(CheckError(DocError::Invalid("damaged design: nested too deeply".into())));
        }
        Ok(())
    }

    fn check_float(self, v: f64) -> std::result::Result<(), CheckError> {
        self.check_depth()?;
        if self.mode != CheckMode::Skip && !(v.is_finite() && v.abs() <= MAX_REAL) {
            return Err(CheckError(DocError::Invalid(format!("damaged design: the number {v} is out of range"))));
        }
        Ok(())
    }

    fn child(self, mode: CheckMode) -> Self {
        Self { depth: self.depth + 1, mode }
    }
}

struct SeqCheck {
    depth: usize,
    mode: CheckMode,
    count: usize,
}

impl SerializeSeq for SeqCheck {
    type Ok = ();
    type Error = CheckError;

    fn serialize_element<T: ?Sized + Serialize>(&mut self, value: &T) -> std::result::Result<(), CheckError> {
        if self.mode == CheckMode::Skip {
            return Ok(());
        }
        let child_mode = match self.mode {
            CheckMode::UserMaterials => {
                self.count += 1;
                if self.count > crate::MAX_USER_MATERIALS {
                    return Err(CheckError(DocError::Invalid("document exceeds 1000 user materials".into())));
                }
                CheckMode::UserMaterial
            }
            CheckMode::Components => CheckMode::Component,
            _ => CheckMode::Normal,
        };
        value.serialize(NumberCheckSerializer { depth: self.depth + 1, mode: child_mode })
    }

    fn end(self) -> std::result::Result<(), CheckError> {
        Ok(())
    }
}

impl SerializeTuple for SeqCheck {
    type Ok = ();
    type Error = CheckError;

    fn serialize_element<T: ?Sized + Serialize>(&mut self, value: &T) -> std::result::Result<(), CheckError> {
        SerializeSeq::serialize_element(self, value)
    }

    fn end(self) -> std::result::Result<(), CheckError> {
        Ok(())
    }
}

impl SerializeTupleStruct for SeqCheck {
    type Ok = ();
    type Error = CheckError;

    fn serialize_field<T: ?Sized + Serialize>(&mut self, value: &T) -> std::result::Result<(), CheckError> {
        SerializeSeq::serialize_element(self, value)
    }

    fn end(self) -> std::result::Result<(), CheckError> {
        Ok(())
    }
}

impl SerializeTupleVariant for SeqCheck {
    type Ok = ();
    type Error = CheckError;

    fn serialize_field<T: ?Sized + Serialize>(&mut self, value: &T) -> std::result::Result<(), CheckError> {
        SerializeSeq::serialize_element(self, value)
    }

    fn end(self) -> std::result::Result<(), CheckError> {
        Ok(())
    }
}

#[derive(Clone, Copy)]
enum MapKeyTag {
    Normal,
    Metadata,
    Components,
    Links,
    InheritedMetadata,
    UserMaterials,
    PhysicalCard,
}

struct MapKeyProbe;

impl Serializer for MapKeyProbe {
    type Ok = MapKeyTag;
    type Error = CheckError;
    type SerializeSeq = ser::Impossible<MapKeyTag, CheckError>;
    type SerializeTuple = ser::Impossible<MapKeyTag, CheckError>;
    type SerializeTupleStruct = ser::Impossible<MapKeyTag, CheckError>;
    type SerializeTupleVariant = ser::Impossible<MapKeyTag, CheckError>;
    type SerializeMap = ser::Impossible<MapKeyTag, CheckError>;
    type SerializeStruct = ser::Impossible<MapKeyTag, CheckError>;
    type SerializeStructVariant = ser::Impossible<MapKeyTag, CheckError>;

    fn serialize_str(self, v: &str) -> std::result::Result<MapKeyTag, CheckError> {
        Ok(match v {
            "metadata" => MapKeyTag::Metadata,
            "components" => MapKeyTag::Components,
            "links" => MapKeyTag::Links,
            "inherited_metadata" => MapKeyTag::InheritedMetadata,
            "user_materials" => MapKeyTag::UserMaterials,
            "physical_card" => MapKeyTag::PhysicalCard,
            _ => MapKeyTag::Normal,
        })
    }

    fn serialize_bool(self, _: bool) -> std::result::Result<MapKeyTag, CheckError> {
        Ok(MapKeyTag::Normal)
    }
    fn serialize_i8(self, _: i8) -> std::result::Result<MapKeyTag, CheckError> {
        Ok(MapKeyTag::Normal)
    }
    fn serialize_i16(self, _: i16) -> std::result::Result<MapKeyTag, CheckError> {
        Ok(MapKeyTag::Normal)
    }
    fn serialize_i32(self, _: i32) -> std::result::Result<MapKeyTag, CheckError> {
        Ok(MapKeyTag::Normal)
    }
    fn serialize_i64(self, _: i64) -> std::result::Result<MapKeyTag, CheckError> {
        Ok(MapKeyTag::Normal)
    }
    fn serialize_u8(self, _: u8) -> std::result::Result<MapKeyTag, CheckError> {
        Ok(MapKeyTag::Normal)
    }
    fn serialize_u16(self, _: u16) -> std::result::Result<MapKeyTag, CheckError> {
        Ok(MapKeyTag::Normal)
    }
    fn serialize_u32(self, _: u32) -> std::result::Result<MapKeyTag, CheckError> {
        Ok(MapKeyTag::Normal)
    }
    fn serialize_u64(self, _: u64) -> std::result::Result<MapKeyTag, CheckError> {
        Ok(MapKeyTag::Normal)
    }
    fn serialize_f32(self, _: f32) -> std::result::Result<MapKeyTag, CheckError> {
        Ok(MapKeyTag::Normal)
    }
    fn serialize_f64(self, _: f64) -> std::result::Result<MapKeyTag, CheckError> {
        Ok(MapKeyTag::Normal)
    }
    fn serialize_char(self, _: char) -> std::result::Result<MapKeyTag, CheckError> {
        Ok(MapKeyTag::Normal)
    }
    fn serialize_bytes(self, _: &[u8]) -> std::result::Result<MapKeyTag, CheckError> {
        Ok(MapKeyTag::Normal)
    }
    fn serialize_none(self) -> std::result::Result<MapKeyTag, CheckError> {
        Ok(MapKeyTag::Normal)
    }
    fn serialize_some<T: ?Sized + Serialize>(self, v: &T) -> std::result::Result<MapKeyTag, CheckError> {
        v.serialize(self)
    }
    fn serialize_unit(self) -> std::result::Result<MapKeyTag, CheckError> {
        Ok(MapKeyTag::Normal)
    }
    fn serialize_unit_struct(self, _: &'static str) -> std::result::Result<MapKeyTag, CheckError> {
        Ok(MapKeyTag::Normal)
    }
    fn serialize_unit_variant(self, _: &'static str, _: u32, _: &'static str) -> std::result::Result<MapKeyTag, CheckError> {
        Ok(MapKeyTag::Normal)
    }
    fn serialize_newtype_struct<T: ?Sized + Serialize>(self, _: &'static str, v: &T) -> std::result::Result<MapKeyTag, CheckError> {
        v.serialize(self)
    }
    fn serialize_newtype_variant<T: ?Sized + Serialize>(
        self,
        _: &'static str,
        _: u32,
        _: &'static str,
        _: &T,
    ) -> std::result::Result<MapKeyTag, CheckError> {
        Err(ser::Error::custom("map key must be a string"))
    }
    fn serialize_seq(self, _: Option<usize>) -> std::result::Result<Self::SerializeSeq, CheckError> {
        Err(ser::Error::custom("map key must be a string"))
    }
    fn serialize_tuple(self, _: usize) -> std::result::Result<Self::SerializeTuple, CheckError> {
        Err(ser::Error::custom("map key must be a string"))
    }
    fn serialize_tuple_struct(self, _: &'static str, _: usize) -> std::result::Result<Self::SerializeTupleStruct, CheckError> {
        Err(ser::Error::custom("map key must be a string"))
    }
    fn serialize_tuple_variant(
        self,
        _: &'static str,
        _: u32,
        _: &'static str,
        _: usize,
    ) -> std::result::Result<Self::SerializeTupleVariant, CheckError> {
        Err(ser::Error::custom("map key must be a string"))
    }
    fn serialize_map(self, _: Option<usize>) -> std::result::Result<Self::SerializeMap, CheckError> {
        Err(ser::Error::custom("map key must be a string"))
    }
    fn serialize_struct(self, _: &'static str, _: usize) -> std::result::Result<Self::SerializeStruct, CheckError> {
        Err(ser::Error::custom("map key must be a string"))
    }
    fn serialize_struct_variant(
        self,
        _: &'static str,
        _: u32,
        _: &'static str,
        _: usize,
    ) -> std::result::Result<Self::SerializeStructVariant, CheckError> {
        Err(ser::Error::custom("map key must be a string"))
    }
}

struct MapCheck {
    depth: usize,
    mode: CheckMode,
    pending_key: MapKeyTag,
}

impl MapCheck {
    fn child_mode(&self, tag: MapKeyTag) -> CheckMode {
        match (self.mode, tag) {
            (CheckMode::Skip, _) => CheckMode::Skip,
            (CheckMode::Root, MapKeyTag::Metadata) => CheckMode::Skip,
            (CheckMode::Root, MapKeyTag::Components) => CheckMode::Components,
            (CheckMode::Component, MapKeyTag::Metadata) => CheckMode::Skip,
            (CheckMode::Root, MapKeyTag::Links) => CheckMode::Links,
            (CheckMode::Links, _) => CheckMode::Link,
            (CheckMode::Link, MapKeyTag::InheritedMetadata) => CheckMode::Skip,
            (CheckMode::Root, MapKeyTag::UserMaterials) => CheckMode::UserMaterials,
            (CheckMode::UserMaterial, MapKeyTag::PhysicalCard) => CheckMode::Skip,
            _ => CheckMode::Normal,
        }
    }
}

impl SerializeMap for MapCheck {
    type Ok = ();
    type Error = CheckError;

    fn serialize_key<T: ?Sized + Serialize>(&mut self, key: &T) -> std::result::Result<(), CheckError> {
        self.pending_key = match self.mode {
            CheckMode::Root | CheckMode::Component | CheckMode::Link | CheckMode::UserMaterial => key.serialize(MapKeyProbe)?,
            _ => MapKeyTag::Normal,
        };
        Ok(())
    }

    fn serialize_value<T: ?Sized + Serialize>(&mut self, value: &T) -> std::result::Result<(), CheckError> {
        let mode = self.child_mode(self.pending_key);
        if mode == CheckMode::Skip {
            return Ok(());
        }
        value.serialize(NumberCheckSerializer { depth: self.depth + 1, mode })
    }

    fn end(self) -> std::result::Result<(), CheckError> {
        Ok(())
    }
}

impl SerializeStruct for MapCheck {
    type Ok = ();
    type Error = CheckError;

    fn serialize_field<T: ?Sized + Serialize>(&mut self, key: &'static str, value: &T) -> std::result::Result<(), CheckError> {
        let tag = match key {
            "metadata" => MapKeyTag::Metadata,
            "components" => MapKeyTag::Components,
            "links" => MapKeyTag::Links,
            "inherited_metadata" => MapKeyTag::InheritedMetadata,
            "user_materials" => MapKeyTag::UserMaterials,
            "physical_card" => MapKeyTag::PhysicalCard,
            _ => MapKeyTag::Normal,
        };
        let mode = self.child_mode(tag);
        if mode == CheckMode::Skip {
            return Ok(());
        }
        value.serialize(NumberCheckSerializer { depth: self.depth + 1, mode })
    }

    fn end(self) -> std::result::Result<(), CheckError> {
        Ok(())
    }
}

impl SerializeStructVariant for MapCheck {
    type Ok = ();
    type Error = CheckError;

    fn serialize_field<T: ?Sized + Serialize>(&mut self, key: &'static str, value: &T) -> std::result::Result<(), CheckError> {
        SerializeStruct::serialize_field(self, key, value)
    }

    fn end(self) -> std::result::Result<(), CheckError> {
        Ok(())
    }
}

impl Serializer for NumberCheckSerializer {
    type Ok = ();
    type Error = CheckError;
    type SerializeSeq = SeqCheck;
    type SerializeTuple = SeqCheck;
    type SerializeTupleStruct = SeqCheck;
    type SerializeTupleVariant = SeqCheck;
    type SerializeMap = MapCheck;
    type SerializeStruct = MapCheck;
    type SerializeStructVariant = MapCheck;

    fn serialize_bool(self, _: bool) -> std::result::Result<(), CheckError> {
        self.check_depth()
    }
    fn serialize_i8(self, _: i8) -> std::result::Result<(), CheckError> {
        self.check_depth()
    }
    fn serialize_i16(self, _: i16) -> std::result::Result<(), CheckError> {
        self.check_depth()
    }
    fn serialize_i32(self, _: i32) -> std::result::Result<(), CheckError> {
        self.check_depth()
    }
    fn serialize_i64(self, _: i64) -> std::result::Result<(), CheckError> {
        self.check_depth()
    }
    fn serialize_u8(self, _: u8) -> std::result::Result<(), CheckError> {
        self.check_depth()
    }
    fn serialize_u16(self, _: u16) -> std::result::Result<(), CheckError> {
        self.check_depth()
    }
    fn serialize_u32(self, _: u32) -> std::result::Result<(), CheckError> {
        self.check_depth()
    }
    fn serialize_u64(self, _: u64) -> std::result::Result<(), CheckError> {
        self.check_depth()
    }
    fn serialize_f32(self, v: f32) -> std::result::Result<(), CheckError> {
        self.check_float(f64::from(v))
    }
    fn serialize_f64(self, v: f64) -> std::result::Result<(), CheckError> {
        self.check_float(v)
    }
    fn serialize_char(self, _: char) -> std::result::Result<(), CheckError> {
        self.check_depth()
    }
    fn serialize_str(self, _: &str) -> std::result::Result<(), CheckError> {
        self.check_depth()
    }
    fn serialize_bytes(self, _: &[u8]) -> std::result::Result<(), CheckError> {
        self.check_depth()
    }
    fn serialize_none(self) -> std::result::Result<(), CheckError> {
        self.check_depth()
    }
    fn serialize_some<T: ?Sized + Serialize>(self, value: &T) -> std::result::Result<(), CheckError> {
        if self.mode == CheckMode::Skip {
            return Ok(());
        }
        value.serialize(self)
    }
    fn serialize_unit(self) -> std::result::Result<(), CheckError> {
        self.check_depth()
    }
    fn serialize_unit_struct(self, _: &'static str) -> std::result::Result<(), CheckError> {
        self.check_depth()
    }
    fn serialize_unit_variant(self, _: &'static str, _: u32, _: &'static str) -> std::result::Result<(), CheckError> {
        self.check_depth()
    }
    fn serialize_newtype_struct<T: ?Sized + Serialize>(self, _: &'static str, value: &T) -> std::result::Result<(), CheckError> {
        if self.mode == CheckMode::Skip {
            return Ok(());
        }
        value.serialize(self)
    }
    fn serialize_newtype_variant<T: ?Sized + Serialize>(
        self,
        _: &'static str,
        _: u32,
        _: &'static str,
        value: &T,
    ) -> std::result::Result<(), CheckError> {
        if self.mode == CheckMode::Skip {
            return Ok(());
        }
        self.check_depth()?;
        value.serialize(self.child(CheckMode::Normal))
    }
    fn serialize_seq(self, _: Option<usize>) -> std::result::Result<SeqCheck, CheckError> {
        self.check_depth()?;
        Ok(SeqCheck { depth: self.depth, mode: self.mode, count: 0 })
    }
    fn serialize_tuple(self, _: usize) -> std::result::Result<SeqCheck, CheckError> {
        self.check_depth()?;
        Ok(SeqCheck { depth: self.depth, mode: self.mode, count: 0 })
    }
    fn serialize_tuple_struct(self, _: &'static str, _: usize) -> std::result::Result<SeqCheck, CheckError> {
        self.check_depth()?;
        Ok(SeqCheck { depth: self.depth, mode: self.mode, count: 0 })
    }
    fn serialize_tuple_variant(self, _: &'static str, _: u32, _: &'static str, _: usize) -> std::result::Result<SeqCheck, CheckError> {
        if self.mode == CheckMode::Skip {
            return Ok(SeqCheck { depth: self.depth, mode: CheckMode::Skip, count: 0 });
        }
        self.check_depth()?;
        let next = self.child(CheckMode::Normal);
        next.check_depth()?;
        Ok(SeqCheck { depth: next.depth, mode: CheckMode::Normal, count: 0 })
    }
    fn serialize_map(self, _: Option<usize>) -> std::result::Result<MapCheck, CheckError> {
        self.check_depth()?;
        Ok(MapCheck { depth: self.depth, mode: self.mode, pending_key: MapKeyTag::Normal })
    }
    fn serialize_struct(self, _: &'static str, _: usize) -> std::result::Result<MapCheck, CheckError> {
        self.check_depth()?;
        Ok(MapCheck { depth: self.depth, mode: self.mode, pending_key: MapKeyTag::Normal })
    }
    fn serialize_struct_variant(self, _: &'static str, _: u32, _: &'static str, _: usize) -> std::result::Result<MapCheck, CheckError> {
        if self.mode == CheckMode::Skip {
            return Ok(MapCheck { depth: self.depth, mode: CheckMode::Skip, pending_key: MapKeyTag::Normal });
        }
        self.check_depth()?;
        let next = self.child(CheckMode::Normal);
        next.check_depth()?;
        Ok(MapCheck { depth: next.depth, mode: CheckMode::Normal, pending_key: MapKeyTag::Normal })
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn bounded_value_rejects_high_expansion_object_array_early() {
        // Each `{"a":0},` is 8 bytes in JSON but allocates a full BTreeMap LeafNode (~664 B, ~83×).
        let mut crafted = String::from("[");
        for i in 0..20_000 {
            if i > 0 {
                crafted.push(',');
            }
            crafted.push_str(r#"{"a":0}"#);
        }
        crafted.push(']');
        assert!(from_str_bounded(&crafted, 1 << 20).unwrap_err().to_string().contains("memory budget"));
        assert!(from_str_bounded(r#"{"a":[1,2,3],"b":"ok"}"#, 1 << 20).is_ok());
    }

    #[test]
    fn bounded_value_rejects_trailing_garbage() {
        assert!(from_str_bounded("{} trailing", 1 << 20).is_err());
    }

    #[test]
    fn bounded_value_accounts_for_vec_capacity_growth() {
        // 5-element Vec<Value> grows from cap 4 to cap 8 (8 * VALUE_SIZE = 256 B) plus root VALUE_SIZE (32 B).
        assert!(from_str_bounded("[0,1,2,3,4]", VALUE_SIZE * 8).is_err());
        assert!(from_str_bounded("[0,1,2,3,4]", VALUE_SIZE * 9).is_ok());
    }

    #[test]
    fn bounded_value_rejects_oversized_map_key_before_allocating() {
        let key = "k".repeat(2048);
        let json = format!(r#"{{"{key}":0}}"#);
        assert!(from_str_bounded(&json, 1024).unwrap_err().to_string().contains("memory budget"));
    }

    #[test]
    fn options_budget_accepts_worst_case_one_mib_json() {
        // Worst-case expansion under 1 MiB JSON: repeated 7-byte 1-entry objects `{"":0},`.
        let count = (1024 * 1024 - 2) / 7;
        let mut s = String::with_capacity(1024 * 1024);
        s.push('[');
        for i in 0..count {
            if i > 0 {
                s.push(',');
            }
            s.push_str(r#"{"":0}"#);
        }
        s.push(']');
        assert!(s.len() <= 1024 * 1024);
        assert!(from_str_bounded(&s, MAX_OPTIONS_VALUE_BYTES).is_ok());
    }

    #[test]
    fn bounded_typed_rejects_flattened_expansion_bomb() {
        #[derive(serde::Deserialize)]
        #[serde(tag = "type", rename_all = "snake_case")]
        enum Inner {
            Ping { v: u64 },
        }
        #[derive(serde::Deserialize)]
        struct Outer {
            id: u64,
            #[serde(flatten)]
            inner: Inner,
        }
        let mut bomb = String::from(r#"{"id":1,"type":"ping","v":2,"junk":["#);
        for i in 0..5_000 {
            if i > 0 {
                bomb.push(',');
            }
            bomb.push_str(r#"{"":0}"#);
        }
        bomb.push_str("]}");
        let err = from_str_bounded_typed::<Outer>(&bomb, 1 << 20).err().unwrap();
        assert!(err.to_string().contains("memory budget"), "{err}");
        let err_streaming = from_str_bounded_streaming::<Outer>(&bomb, 1 << 20).err().unwrap();
        assert!(err_streaming.to_string().contains("memory budget"), "{err_streaming}");
        let ok = from_str_bounded_typed::<Outer>(r#"{"id":1,"type":"ping","v":2}"#, 1 << 20).unwrap();
        assert_eq!(ok.id, 1);
        assert!(matches!(ok.inner, Inner::Ping { v: 2 }));
        let ok_streaming = from_str_bounded_streaming::<Outer>(r#"{"id":1,"type":"ping","v":2}"#, 1 << 20).unwrap();
        assert_eq!(ok_streaming.id, 1);
        assert!(matches!(ok_streaming.inner, Inner::Ping { v: 2 }));
    }

    #[test]
    fn derive_deserialize_path_doc_and_tagged_round_trip() {
        use solidcraft_derive::{DeserializeDoc, DeserializePath, DeserializeTagged};

        fn default_scale() -> f64 {
            2.5
        }

        fn parse_double<'de, D: Deserializer<'de>>(d: D) -> std::result::Result<u32, D::Error> {
            let v: u32 = serde::Deserialize::deserialize(d)?;
            Ok(v.saturating_mul(2))
        }

        #[derive(Debug, PartialEq, Eq, DeserializePath)]
        #[serde(rename_all = "snake_case")]
        enum Mode {
            Fast,
            #[serde(alias = "best")]
            Accurate,
        }

        #[derive(Debug, PartialEq, DeserializePath)]
        #[serde(rename_all = "snake_case")]
        enum Shape {
            Empty,
            Radius(f64),
            Box { w: f64, h: f64 },
        }

        #[derive(Debug, PartialEq, DeserializePath)]
        #[serde(deny_unknown_fields)]
        struct Params {
            #[serde(rename = "kind", alias = "mode")]
            mode: Mode,
            #[serde(default)]
            tags: Vec<String>,
            #[serde(default = "default_scale")]
            scale: f64,
            opt: Option<i32>,
            #[serde(default, deserialize_with = "parse_double")]
            doubled: u32,
            shape: Shape,
        }

        #[derive(Debug, PartialEq, DeserializeTagged)]
        #[serde(tag = "type", rename_all = "snake_case")]
        enum TaggedCmd {
            Ping { v: u64 },
            Empty,
        }

        #[derive(Debug, PartialEq, DeserializeDoc)]
        struct DocRecord {
            id: u64,
            #[serde(flatten)]
            cmd: TaggedCmd,
        }

        let val = serde_json::json!({
            "mode": "best",
            "tags": ["a", "b"],
            "opt": 7,
            "doubled": 3,
            "shape": { "box": { "w": 4.0, "h": 5.0 } }
        });
        let parsed: Params = solidcraft_geom::path_de::deserialize_value(&val).unwrap();
        assert_eq!(parsed.mode, Mode::Accurate);
        assert_eq!(parsed.tags, vec!["a", "b"]);
        assert_eq!(parsed.scale, 2.5);
        assert_eq!(parsed.opt, Some(7));
        assert_eq!(parsed.doubled, 6);
        assert_eq!(parsed.shape, Shape::Box { w: 4.0, h: 5.0 });

        let bad_val = serde_json::json!({
            "kind": "fast",
            "shape": { "box": { "w": "oops", "h": 5.0 } }
        });
        let err = solidcraft_geom::path_de::deserialize_value::<Params>(&bad_val).unwrap_err();
        assert_eq!(err.path(), "shape.box.w");

        let unknown_val = serde_json::json!({
            "kind": "fast",
            "shape": "empty",
            "extra": 1
        });
        assert!(solidcraft_geom::path_de::deserialize_value::<Params>(&unknown_val).is_err());

        let rec: DocRecord = from_str_bounded_typed(r#"{"id":9,"type":"ping","v":42}"#, 1 << 20).unwrap();
        assert_eq!(rec, DocRecord { id: 9, cmd: TaggedCmd::Ping { v: 42 } });
        let rec_empty: DocRecord = from_str_bounded_typed(r#"{"id":10,"type":"empty"}"#, 1 << 20).unwrap();
        assert_eq!(rec_empty, DocRecord { id: 10, cmd: TaggedCmd::Empty });

        // Duplicate canonical + alias spellings must be rejected.
        let dup_alias = serde_json::json!({
            "kind": "fast",
            "mode": "best",
            "shape": "empty"
        });
        assert!(solidcraft_geom::path_de::deserialize_value::<Params>(&dup_alias).is_err());

        // Typed JSON reads must reject duplicate object keys.
        let dup_key = from_str_bounded_typed::<DocRecord>(r#"{"id":1,"id":2,"type":"empty"}"#, 1 << 20);
        assert!(dup_key.is_err());

        // Adjacently tagged unit variants accept absent or null content and reject non-null content.
        #[derive(Debug, PartialEq, DeserializePath)]
        #[serde(tag = "t", content = "c", deny_unknown_fields)]
        enum Adj {
            Unit,
            Val(u32),
        }
        assert_eq!(solidcraft_geom::path_de::deserialize_value::<Adj>(&serde_json::json!({"t": "Unit"})).unwrap(), Adj::Unit);
        assert_eq!(solidcraft_geom::path_de::deserialize_value::<Adj>(&serde_json::json!({"t": "Unit", "c": null})).unwrap(), Adj::Unit);
        assert!(solidcraft_geom::path_de::deserialize_value::<Adj>(&serde_json::json!({"t": "Unit", "c": 5})).is_err());
        assert_eq!(solidcraft_geom::path_de::deserialize_value::<Adj>(&serde_json::json!({"t": "Val", "c": 9})).unwrap(), Adj::Val(9));
    }
}
