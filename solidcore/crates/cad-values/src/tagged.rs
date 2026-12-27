//! Shared concrete deserializer for internally-tagged enums in `cad-values`.
//!
//! Derived `#[serde(tag = "...")]` deserializers buffer every variant through
//! `serde::private::de::ContentDeserializer<E>`, which monomorphizes the entire nested
//! B-rep/blend/sweep/thread graph per upstream deserializer error type. Reading tagged
//! maps into [`TaggedReader`] and decoding fields through [`TaggedValueDeserializer`]
//! collapses all nested deserialization to one concrete deserializer while keeping exact
//! serde JSON and binary semantics.

use std::fmt;

use serde::de::{
    self, Deserialize, DeserializeOwned, DeserializeSeed, Deserializer, EnumAccess, Expected,
    IntoDeserializer, MapAccess, SeqAccess, Unexpected, VariantAccess, Visitor,
};

/// Concrete error returned while decoding a buffered internally-tagged map.
#[derive(Debug)]
pub struct TaggedError(String);

impl fmt::Display for TaggedError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for TaggedError {}

impl de::Error for TaggedError {
    fn custom<T: fmt::Display>(msg: T) -> Self {
        Self(msg.to_string())
    }
}

/// Format-neutral buffered value captured while reading an internally-tagged object.
pub(crate) enum TaggedValue {
    Null,
    Bool(bool),
    I64(i64),
    U64(u64),
    F64(f64),
    Str(String),
    Bytes(Vec<u8>),
    Seq(Vec<TaggedValue>),
    Map(Vec<(String, TaggedValue)>),
}

impl<'de> Deserialize<'de> for TaggedValue {
    #[inline(never)]
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct ValueVisitor;

        impl<'de> Visitor<'de> for ValueVisitor {
            type Value = TaggedValue;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("any valid value")
            }

            fn visit_bool<E: de::Error>(self, v: bool) -> Result<TaggedValue, E> {
                Ok(TaggedValue::Bool(v))
            }

            fn visit_i64<E: de::Error>(self, v: i64) -> Result<TaggedValue, E> {
                Ok(TaggedValue::I64(v))
            }

            fn visit_u64<E: de::Error>(self, v: u64) -> Result<TaggedValue, E> {
                Ok(TaggedValue::U64(v))
            }

            fn visit_f64<E: de::Error>(self, v: f64) -> Result<TaggedValue, E> {
                Ok(TaggedValue::F64(v))
            }

            fn visit_str<E: de::Error>(self, v: &str) -> Result<TaggedValue, E> {
                Ok(TaggedValue::Str(v.to_owned()))
            }

            fn visit_string<E: de::Error>(self, v: String) -> Result<TaggedValue, E> {
                Ok(TaggedValue::Str(v))
            }

            fn visit_bytes<E: de::Error>(self, v: &[u8]) -> Result<TaggedValue, E> {
                Ok(TaggedValue::Bytes(v.to_vec()))
            }

            fn visit_byte_buf<E: de::Error>(self, v: Vec<u8>) -> Result<TaggedValue, E> {
                Ok(TaggedValue::Bytes(v))
            }

            fn visit_none<E: de::Error>(self) -> Result<TaggedValue, E> {
                Ok(TaggedValue::Null)
            }

            fn visit_some<D: Deserializer<'de>>(
                self,
                deserializer: D,
            ) -> Result<TaggedValue, D::Error> {
                TaggedValue::deserialize(deserializer)
            }

            fn visit_unit<E: de::Error>(self) -> Result<TaggedValue, E> {
                Ok(TaggedValue::Null)
            }

            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<TaggedValue, A::Error> {
                let mut out = Vec::new();
                while let Some(elem) = seq.next_element()? {
                    out.push(elem);
                }
                Ok(TaggedValue::Seq(out))
            }

            fn visit_map<A: MapAccess<'de>>(self, mut access: A) -> Result<TaggedValue, A::Error> {
                let mut out = Vec::new();
                while let Some((k, v)) = access.next_entry::<String, TaggedValue>()? {
                    out.push((k, v));
                }
                Ok(TaggedValue::Map(out))
            }
        }

        deserializer.deserialize_any(ValueVisitor)
    }
}

/// Direct field reader for an internally-tagged enum's key/value entries.
pub struct TaggedReader {
    entries: Vec<(String, TaggedValue)>,
}

impl TaggedReader {
    #[inline(never)]
    pub fn deserialize_from<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct ObjVisitor;

        impl<'de> Visitor<'de> for ObjVisitor {
            type Value = TaggedReader;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a map")
            }

            fn visit_map<A: MapAccess<'de>>(self, mut access: A) -> Result<TaggedReader, A::Error> {
                let mut entries: Vec<(String, TaggedValue)> = Vec::new();
                while let Some(key) = access.next_key::<String>()? {
                    if entries.iter().any(|(k, _)| k == &key) {
                        return Err(de::Error::custom(format!("duplicate field `{key}`")));
                    }
                    let val = access.next_value::<TaggedValue>()?;
                    entries.push((key, val));
                }
                Ok(TaggedReader { entries })
            }
        }

        deserializer.deserialize_map(ObjVisitor)
    }

    #[inline(never)]
    fn take_opt(&mut self, key: &'static str) -> Option<TaggedValue> {
        let pos = self.entries.iter().position(|(k, _)| k == key)?;
        Some(self.entries.swap_remove(pos).1)
    }

    #[inline(never)]
    fn take_req(&mut self, key: &'static str) -> Result<TaggedValue, TaggedError> {
        self.take_opt(key)
            .ok_or_else(|| de::Error::missing_field(key))
    }

    #[inline(never)]
    pub fn take_tag(&mut self, tag_field: &'static str) -> Result<String, TaggedError> {
        match self.take_req(tag_field)? {
            TaggedValue::Str(s) => Ok(s),
            other => Err(invalid_type(&other, &"a string")),
        }
    }

    #[inline(never)]
    pub fn req<T: DeserializeOwned>(&mut self, key: &'static str) -> Result<T, TaggedError> {
        let val = self.take_req(key)?;
        T::deserialize(TaggedValueDeserializer(val))
    }

    #[inline(never)]
    pub fn def<T: DeserializeOwned + Default>(
        &mut self,
        key: &'static str,
    ) -> Result<T, TaggedError> {
        let Some(val) = self.take_opt(key) else {
            return Ok(T::default());
        };
        T::deserialize(TaggedValueDeserializer(val))
    }

    #[inline(never)]
    pub fn deny_unknown(&self, expected: &'static [&'static str]) -> Result<(), TaggedError> {
        if let Some((k, _)) = self.entries.first() {
            return Err(de::Error::unknown_field(k, expected));
        }
        Ok(())
    }

    #[cold]
    #[inline(never)]
    pub fn unknown_variant(tag: &str, expected: &'static [&'static str]) -> TaggedError {
        de::Error::unknown_variant(tag, expected)
    }

    #[cold]
    #[inline(never)]
    pub fn map_err<E: de::Error>(err: TaggedError) -> E {
        de::Error::custom(err)
    }
}

#[cold]
#[inline(never)]
fn unexpected_of(v: &TaggedValue) -> Unexpected<'_> {
    match v {
        TaggedValue::Null => Unexpected::Unit,
        TaggedValue::Bool(b) => Unexpected::Bool(*b),
        TaggedValue::I64(n) => Unexpected::Signed(*n),
        TaggedValue::U64(n) => Unexpected::Unsigned(*n),
        TaggedValue::F64(n) => Unexpected::Float(*n),
        TaggedValue::Str(s) => Unexpected::Str(s),
        TaggedValue::Bytes(b) => Unexpected::Bytes(b),
        TaggedValue::Seq(_) => Unexpected::Seq,
        TaggedValue::Map(_) => Unexpected::Map,
    }
}

#[cold]
#[inline(never)]
fn invalid_type(v: &TaggedValue, exp: &dyn Expected) -> TaggedError {
    de::Error::invalid_type(unexpected_of(v), exp)
}

#[inline(never)]
fn check_remaining_seq(remaining: usize, total: usize) -> Result<(), TaggedError> {
    if remaining == 0 {
        Ok(())
    } else {
        Err(de::Error::invalid_length(
            total,
            &"fewer elements in sequence",
        ))
    }
}

fn visit_seq<'de, V: Visitor<'de>>(
    items: Vec<TaggedValue>,
    visitor: V,
) -> Result<V::Value, TaggedError> {
    let total = items.len();
    let mut seq = TaggedSeqAccess {
        iter: items.into_iter(),
    };
    let out = visitor.visit_seq(&mut seq)?;
    check_remaining_seq(seq.iter.len(), total)?;
    Ok(out)
}

fn visit_map<'de, V: Visitor<'de>>(
    entries: Vec<(String, TaggedValue)>,
    visitor: V,
) -> Result<V::Value, TaggedError> {
    let mut map = TaggedMapAccess {
        iter: entries.into_iter(),
        value: None,
    };
    visitor.visit_map(&mut map)
}

struct TaggedValueDeserializer(TaggedValue);

impl TaggedValueDeserializer {
    fn deserialize_num<'de, V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, TaggedError> {
        match self.0 {
            TaggedValue::U64(n) => visitor.visit_u64(n),
            TaggedValue::I64(n) => visitor.visit_i64(n),
            TaggedValue::F64(n) => visitor.visit_f64(n),
            other => Err(invalid_type(&other, &visitor)),
        }
    }
}

macro_rules! forward_num {
    ($method:ident) => {
        fn $method<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, TaggedError> {
            self.deserialize_num(visitor)
        }
    };
}

impl<'de> Deserializer<'de> for TaggedValueDeserializer {
    type Error = TaggedError;

    fn deserialize_any<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, TaggedError> {
        match self.0 {
            TaggedValue::Null => visitor.visit_unit(),
            TaggedValue::Bool(b) => visitor.visit_bool(b),
            TaggedValue::I64(n) => visitor.visit_i64(n),
            TaggedValue::U64(n) => visitor.visit_u64(n),
            TaggedValue::F64(n) => visitor.visit_f64(n),
            TaggedValue::Str(s) => visitor.visit_string(s),
            TaggedValue::Bytes(b) => visitor.visit_byte_buf(b),
            TaggedValue::Seq(a) => visit_seq(a, visitor),
            TaggedValue::Map(m) => visit_map(m, visitor),
        }
    }

    forward_num!(deserialize_i8);
    forward_num!(deserialize_i16);
    forward_num!(deserialize_i32);
    forward_num!(deserialize_i64);
    forward_num!(deserialize_i128);
    forward_num!(deserialize_u8);
    forward_num!(deserialize_u16);
    forward_num!(deserialize_u32);
    forward_num!(deserialize_u64);
    forward_num!(deserialize_u128);
    forward_num!(deserialize_f32);
    forward_num!(deserialize_f64);

    fn deserialize_bool<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, TaggedError> {
        match self.0 {
            TaggedValue::Bool(b) => visitor.visit_bool(b),
            other => Err(invalid_type(&other, &visitor)),
        }
    }

    fn deserialize_char<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, TaggedError> {
        self.deserialize_str(visitor)
    }

    fn deserialize_str<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, TaggedError> {
        match self.0 {
            TaggedValue::Str(s) => visitor.visit_string(s),
            other => Err(invalid_type(&other, &visitor)),
        }
    }

    fn deserialize_string<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, TaggedError> {
        self.deserialize_str(visitor)
    }

    fn deserialize_bytes<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, TaggedError> {
        match self.0 {
            TaggedValue::Bytes(b) => visitor.visit_byte_buf(b),
            TaggedValue::Str(s) => visitor.visit_string(s),
            TaggedValue::Seq(a) => visit_seq(a, visitor),
            other => Err(invalid_type(&other, &visitor)),
        }
    }

    fn deserialize_byte_buf<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, TaggedError> {
        self.deserialize_bytes(visitor)
    }

    fn deserialize_option<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, TaggedError> {
        match self.0 {
            TaggedValue::Null => visitor.visit_none(),
            other => visitor.visit_some(TaggedValueDeserializer(other)),
        }
    }

    fn deserialize_unit<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, TaggedError> {
        match self.0 {
            TaggedValue::Null => visitor.visit_unit(),
            other => Err(invalid_type(&other, &visitor)),
        }
    }

    fn deserialize_unit_struct<V: Visitor<'de>>(
        self,
        _name: &'static str,
        visitor: V,
    ) -> Result<V::Value, TaggedError> {
        self.deserialize_unit(visitor)
    }

    fn deserialize_newtype_struct<V: Visitor<'de>>(
        self,
        _name: &'static str,
        visitor: V,
    ) -> Result<V::Value, TaggedError> {
        visitor.visit_newtype_struct(self)
    }

    fn deserialize_seq<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, TaggedError> {
        match self.0 {
            TaggedValue::Seq(a) => visit_seq(a, visitor),
            other => Err(invalid_type(&other, &visitor)),
        }
    }

    fn deserialize_tuple<V: Visitor<'de>>(
        self,
        _len: usize,
        visitor: V,
    ) -> Result<V::Value, TaggedError> {
        self.deserialize_seq(visitor)
    }

    fn deserialize_tuple_struct<V: Visitor<'de>>(
        self,
        _name: &'static str,
        _len: usize,
        visitor: V,
    ) -> Result<V::Value, TaggedError> {
        self.deserialize_seq(visitor)
    }

    fn deserialize_map<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, TaggedError> {
        match self.0 {
            TaggedValue::Map(m) => visit_map(m, visitor),
            other => Err(invalid_type(&other, &visitor)),
        }
    }

    fn deserialize_struct<V: Visitor<'de>>(
        self,
        _name: &'static str,
        _fields: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value, TaggedError> {
        match self.0 {
            TaggedValue::Map(m) => visit_map(m, visitor),
            TaggedValue::Seq(a) => visit_seq(a, visitor),
            other => Err(invalid_type(&other, &visitor)),
        }
    }

    fn deserialize_enum<V: Visitor<'de>>(
        self,
        _name: &'static str,
        _variants: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value, TaggedError> {
        match self.0 {
            TaggedValue::Str(variant) => visitor.visit_enum(TaggedEnumAccess {
                variant,
                payload: None,
            }),
            TaggedValue::Map(mut entries) => {
                if entries.len() != 1 {
                    return Err(de::Error::invalid_value(
                        Unexpected::Map,
                        &"map with a single key",
                    ));
                }
                let Some((variant, payload)) = entries.pop() else {
                    return Err(de::Error::invalid_value(
                        Unexpected::Map,
                        &"map with a single key",
                    ));
                };
                visitor.visit_enum(TaggedEnumAccess {
                    variant,
                    payload: Some(payload),
                })
            }
            other => Err(invalid_type(&other, &"string or map")),
        }
    }

    fn deserialize_identifier<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, TaggedError> {
        self.deserialize_str(visitor)
    }

    fn deserialize_ignored_any<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, TaggedError> {
        visitor.visit_unit()
    }
}

struct TaggedSeqAccess {
    iter: std::vec::IntoIter<TaggedValue>,
}

impl<'de> SeqAccess<'de> for TaggedSeqAccess {
    type Error = TaggedError;

    fn next_element_seed<T: DeserializeSeed<'de>>(
        &mut self,
        seed: T,
    ) -> Result<Option<T::Value>, TaggedError> {
        match self.iter.next() {
            Some(v) => seed.deserialize(TaggedValueDeserializer(v)).map(Some),
            None => Ok(None),
        }
    }

    fn size_hint(&self) -> Option<usize> {
        Some(self.iter.len())
    }
}

struct TaggedMapAccess {
    iter: std::vec::IntoIter<(String, TaggedValue)>,
    value: Option<TaggedValue>,
}

impl<'de> MapAccess<'de> for TaggedMapAccess {
    type Error = TaggedError;

    fn next_key_seed<K: DeserializeSeed<'de>>(
        &mut self,
        seed: K,
    ) -> Result<Option<K::Value>, TaggedError> {
        match self.iter.next() {
            Some((k, v)) => {
                self.value = Some(v);
                seed.deserialize(k.into_deserializer()).map(Some)
            }
            None => Ok(None),
        }
    }

    fn next_value_seed<V: DeserializeSeed<'de>>(
        &mut self,
        seed: V,
    ) -> Result<V::Value, TaggedError> {
        let Some(v) = self.value.take() else {
            return Err(de::Error::custom("value is missing"));
        };
        seed.deserialize(TaggedValueDeserializer(v))
    }

    fn size_hint(&self) -> Option<usize> {
        Some(self.iter.len())
    }
}

struct TaggedEnumAccess {
    variant: String,
    payload: Option<TaggedValue>,
}

impl<'de> EnumAccess<'de> for TaggedEnumAccess {
    type Error = TaggedError;
    type Variant = TaggedVariantAccess;

    fn variant_seed<V: DeserializeSeed<'de>>(
        self,
        seed: V,
    ) -> Result<(V::Value, Self::Variant), TaggedError> {
        let variant = seed.deserialize(self.variant.into_deserializer())?;
        Ok((
            variant,
            TaggedVariantAccess {
                payload: self.payload,
            },
        ))
    }
}

struct TaggedVariantAccess {
    payload: Option<TaggedValue>,
}

impl<'de> VariantAccess<'de> for TaggedVariantAccess {
    type Error = TaggedError;

    fn unit_variant(self) -> Result<(), TaggedError> {
        match self.payload {
            None | Some(TaggedValue::Null) => Ok(()),
            Some(other) => Err(invalid_type(&other, &"unit")),
        }
    }

    fn newtype_variant_seed<T: DeserializeSeed<'de>>(
        self,
        seed: T,
    ) -> Result<T::Value, TaggedError> {
        match self.payload {
            Some(v) => seed.deserialize(TaggedValueDeserializer(v)),
            None => Err(de::Error::invalid_type(
                Unexpected::UnitVariant,
                &"newtype variant",
            )),
        }
    }

    fn tuple_variant<V: Visitor<'de>>(
        self,
        _len: usize,
        visitor: V,
    ) -> Result<V::Value, TaggedError> {
        match self.payload {
            Some(TaggedValue::Seq(a)) => {
                if a.is_empty() {
                    visitor.visit_unit()
                } else {
                    visit_seq(a, visitor)
                }
            }
            Some(other) => Err(invalid_type(&other, &"tuple variant")),
            None => Err(de::Error::invalid_type(
                Unexpected::UnitVariant,
                &"tuple variant",
            )),
        }
    }

    fn struct_variant<V: Visitor<'de>>(
        self,
        _fields: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value, TaggedError> {
        match self.payload {
            Some(TaggedValue::Map(m)) => visit_map(m, visitor),
            Some(TaggedValue::Seq(a)) => visit_seq(a, visitor),
            Some(other) => Err(invalid_type(&other, &"struct variant")),
            None => Err(de::Error::invalid_type(
                Unexpected::UnitVariant,
                &"struct variant",
            )),
        }
    }
}
