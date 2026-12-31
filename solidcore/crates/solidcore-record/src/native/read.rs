//! A tagged binary value read straight into the type it holds, with no JSON value in between
//! (the counterpart of [`write_serialized`](super::binary::write_serialized)): a body's record
//! is millions of values, and building them all first cost more than reading the record.
use std::collections::HashSet;

use serde::de::{self, DeserializeOwned, DeserializeSeed, Visitor};

use super::{MAX_ITEMS, Result, binary, invalid};

/// The deepest a file's values nest.
const MAX_DEPTH: usize = 48;
/// The largest float in size a file may hold.
const MAX_FLOAT: f64 = 1e12;

/// The value at the start of `input`, which it moves past, taking from `budget` one per value.
/// It reads what `serde_json::from_value` reads of the JSON value [`binary::read`] gives, and
/// refuses what either of them or [`check_value`](super::check_value) refuses, also inside
/// fields the type ignores.
pub(super) fn read_deserialized<T: DeserializeOwned>(
    input: &mut &[u8],
    budget: &mut usize,
) -> Result<T> {
    let mut reader = Reader { input, budget };
    T::deserialize(De {
        r: &mut reader,
        depth: 0,
    })
    .map_err(invalid)
}

/// Why a value could not be read (a serde error carries only its message).
#[derive(Debug)]
struct ReadError(String);

impl std::fmt::Display for ReadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ReadError {}

impl de::Error for ReadError {
    fn custom<T: std::fmt::Display>(msg: T) -> Self {
        ReadError(msg.to_string())
    }
}

impl From<super::Error> for ReadError {
    fn from(e: super::Error) -> Self {
        ReadError(e.0)
    }
}

fn refuse(what: &str) -> ReadError {
    ReadError(what.into())
}

type Read<T> = std::result::Result<T, ReadError>;

struct Reader<'r, 'de> {
    input: &'r mut &'de [u8],
    budget: &'r mut usize,
}

impl<'de> Reader<'_, 'de> {
    /// Count a value at `depth` and take its tag.
    fn start(&mut self, depth: usize) -> Read<u8> {
        if depth > MAX_DEPTH || *self.budget == 0 {
            return Err(refuse("value budget/depth"));
        }
        *self.budget -= 1;
        let tag = binary::bytes(self.input, 1)?;
        tag.first().copied().ok_or_else(|| refuse("tag"))
    }
    fn next_is_null(&self) -> bool {
        self.input.first() == Some(&0)
    }
    fn eight(&mut self) -> Read<[u8; 8]> {
        binary::bytes(self.input, 8)?
            .try_into()
            .map_err(|_| refuse("truncated value"))
    }
    fn float(&mut self) -> Read<f64> {
        let v = f64::from_le_bytes(self.eight()?);
        if !v.is_finite() || v.abs() > MAX_FLOAT {
            return Err(refuse("non-finite metadata"));
        }
        Ok(v)
    }
    fn text(&mut self) -> Read<&'de str> {
        Ok(binary::text_at(self.input)?)
    }
    /// How many values or entries a collection holds, within the budgets.
    fn items(&mut self) -> Read<usize> {
        let n = binary::length(self.input)?;
        if n > MAX_ITEMS || n > self.input.len() || n > *self.budget {
            return Err(refuse("collection budget"));
        }
        Ok(n)
    }
}

/// The value at a depth, not yet read.
struct De<'a, 'r, 'de> {
    r: &'a mut Reader<'r, 'de>,
    depth: usize,
}

impl<'de> De<'_, '_, 'de> {
    /// Read the value whose `tag` was taken.
    fn tagged<V: Visitor<'de>>(self, tag: u8, visitor: V) -> Read<V::Value> {
        match tag {
            0 => visitor.visit_unit(),
            1 => visitor.visit_bool(false),
            2 => visitor.visit_bool(true),
            // As JSON holds an integer: unsigned from 0 up, signed below.
            3 => {
                let v = i64::from_le_bytes(self.r.eight()?);
                match u64::try_from(v) {
                    Ok(u) => visitor.visit_u64(u),
                    Err(_) => visitor.visit_i64(v),
                }
            }
            4 => visitor.visit_u64(u64::from_le_bytes(self.r.eight()?)),
            5 => visitor.visit_f64(self.r.float()?),
            6 => visitor.visit_borrowed_str(self.r.text()?),
            7 => {
                let mut items = Items {
                    left: self.r.items()?,
                    r: self.r,
                    depth: self.depth + 1,
                };
                let value = visitor.visit_seq(&mut items)?;
                if items.left != 0 {
                    return Err(refuse("array longer than its type"));
                }
                Ok(value)
            }
            8 => {
                let mut entries = Entries {
                    left: self.r.items()?,
                    r: self.r,
                    depth: self.depth + 1,
                    keys: Keys::default(),
                };
                let value = visitor.visit_map(&mut entries)?;
                if entries.left != 0 {
                    return Err(refuse("object larger than its type"));
                }
                Ok(value)
            }
            _ => Err(refuse("unknown binary tag")),
        }
    }
}

/// An array's items.
struct Items<'a, 'r, 'de> {
    r: &'a mut Reader<'r, 'de>,
    depth: usize,
    left: usize,
}

impl<'de> de::SeqAccess<'de> for &mut Items<'_, '_, 'de> {
    type Error = ReadError;
    fn next_element_seed<T: DeserializeSeed<'de>>(&mut self, seed: T) -> Read<Option<T::Value>> {
        let Some(left) = self.left.checked_sub(1) else {
            return Ok(None);
        };
        self.left = left;
        seed.deserialize(De {
            r: &mut *self.r,
            depth: self.depth,
        })
        .map(Some)
    }
    fn size_hint(&self) -> Option<usize> {
        Some(self.left)
    }
}

/// The keys an object had so far, to refuse one twice. A file writes them in order, so the last
/// one is enough until an object holds them in another.
#[derive(Default)]
struct Keys<'de> {
    last: Option<&'de str>,
    ordered: Vec<&'de str>,
    seen: Option<HashSet<&'de str>>,
}

impl<'de> Keys<'de> {
    fn is_new(&mut self, key: &'de str) -> bool {
        if let Some(seen) = &mut self.seen {
            return seen.insert(key);
        }
        if self.last.is_none_or(|last| last < key) {
            self.last = Some(key);
            self.ordered.push(key);
            return true;
        }
        let mut seen: HashSet<&'de str> = self.ordered.drain(..).collect();
        let new = seen.insert(key);
        self.seen = Some(seen);
        new
    }
}

/// An object's entries.
struct Entries<'a, 'r, 'de> {
    r: &'a mut Reader<'r, 'de>,
    depth: usize,
    left: usize,
    keys: Keys<'de>,
}

impl<'de> de::MapAccess<'de> for &mut Entries<'_, '_, 'de> {
    type Error = ReadError;
    fn next_key_seed<K: DeserializeSeed<'de>>(&mut self, seed: K) -> Read<Option<K::Value>> {
        let Some(left) = self.left.checked_sub(1) else {
            return Ok(None);
        };
        self.left = left;
        let key = self.r.text()?;
        if !self.keys.is_new(key) {
            return Err(refuse("duplicate key"));
        }
        seed.deserialize(de::value::BorrowedStrDeserializer::new(key))
            .map(Some)
    }
    fn next_value_seed<V: DeserializeSeed<'de>>(&mut self, seed: V) -> Read<V::Value> {
        seed.deserialize(De {
            r: &mut *self.r,
            depth: self.depth,
        })
    }
    fn size_hint(&self) -> Option<usize> {
        Some(self.left)
    }
}

/// An enum's variant: its name alone, or an object of its name and its data.
struct Variant<'a, 'r, 'de> {
    name: &'de str,
    data: Option<De<'a, 'r, 'de>>,
}

impl<'a, 'r, 'de> de::EnumAccess<'de> for Variant<'a, 'r, 'de> {
    type Error = ReadError;
    type Variant = VariantData<'a, 'r, 'de>;
    fn variant_seed<V: DeserializeSeed<'de>>(self, seed: V) -> Read<(V::Value, Self::Variant)> {
        let name = de::value::BorrowedStrDeserializer::<ReadError>::new(self.name);
        Ok((seed.deserialize(name)?, VariantData(self.data)))
    }
}

struct VariantData<'a, 'r, 'de>(Option<De<'a, 'r, 'de>>);

impl<'a, 'r, 'de> VariantData<'a, 'r, 'de> {
    fn data(self) -> Read<De<'a, 'r, 'de>> {
        self.0.ok_or_else(|| refuse("a variant without its data"))
    }
}

impl<'de> de::VariantAccess<'de> for VariantData<'_, '_, 'de> {
    type Error = ReadError;
    fn unit_variant(self) -> Read<()> {
        match self.0 {
            None => Ok(()),
            Some(data) => de::Deserialize::deserialize(data),
        }
    }
    fn newtype_variant_seed<T: DeserializeSeed<'de>>(self, seed: T) -> Read<T::Value> {
        seed.deserialize(self.data()?)
    }
    fn tuple_variant<V: Visitor<'de>>(self, len: usize, visitor: V) -> Read<V::Value> {
        de::Deserializer::deserialize_tuple(self.data()?, len, visitor)
    }
    fn struct_variant<V: Visitor<'de>>(
        self,
        fields: &'static [&'static str],
        visitor: V,
    ) -> Read<V::Value> {
        de::Deserializer::deserialize_struct(self.data()?, "", fields, visitor)
    }
}

impl<'de> de::Deserializer<'de> for De<'_, '_, 'de> {
    type Error = ReadError;

    fn deserialize_any<V: Visitor<'de>>(self, visitor: V) -> Read<V::Value> {
        let tag = self.r.start(self.depth)?;
        self.tagged(tag, visitor)
    }
    fn deserialize_option<V: Visitor<'de>>(self, visitor: V) -> Read<V::Value> {
        if self.r.next_is_null() {
            self.r.start(self.depth)?;
            visitor.visit_none()
        } else {
            visitor.visit_some(self)
        }
    }
    fn deserialize_newtype_struct<V: Visitor<'de>>(
        self,
        _: &'static str,
        visitor: V,
    ) -> Read<V::Value> {
        visitor.visit_newtype_struct(self)
    }
    fn deserialize_enum<V: Visitor<'de>>(
        self,
        _: &'static str,
        _: &'static [&'static str],
        visitor: V,
    ) -> Read<V::Value> {
        match self.r.start(self.depth)? {
            6 => visitor.visit_enum(Variant {
                name: self.r.text()?,
                data: None,
            }),
            8 => {
                if self.r.items()? != 1 {
                    return Err(refuse("a variant is an object of one entry"));
                }
                let name = self.r.text()?;
                visitor.visit_enum(Variant {
                    name,
                    data: Some(De {
                        depth: self.depth + 1,
                        r: self.r,
                    }),
                })
            }
            _ => Err(refuse("not a variant")),
        }
    }

    serde::forward_to_deserialize_any! {
        bool i8 i16 i32 i64 i128 u8 u16 u32 u64 u128 f32 f64 char str string bytes byte_buf
        unit unit_struct seq tuple tuple_struct map struct identifier ignored_any
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde::{Deserialize, Serialize};
    use serde_json::{Value, json};
    use std::collections::BTreeMap;

    #[derive(Debug, PartialEq, Serialize, Deserialize)]
    enum Shape {
        Empty,
        Round(f64),
        Pair(u8, i64),
        Named { a: Option<bool>, b: Vec<String> },
    }

    #[derive(Debug, PartialEq, Serialize, Deserialize)]
    #[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
    enum Tagged {
        Plain,
        With {
            at: [f64; 3],
            next: Option<Box<Tagged>>,
        },
    }

    #[derive(Debug, PartialEq, Serialize, Deserialize)]
    struct Wrapped(f64);

    #[derive(Debug, PartialEq, Serialize, Deserialize)]
    struct Everything {
        unit: (),
        shapes: Vec<Shape>,
        tagged: Vec<Tagged>,
        map: BTreeMap<String, i64>,
        whole: Wrapped,
        #[serde(default)]
        missing: Option<u32>,
    }

    /// What reading `value`'s bytes gives, directly and through a JSON value: each the value, or
    /// `None` when it is refused.
    fn both<T: DeserializeOwned + PartialEq + std::fmt::Debug>(value: &Value) -> Option<T> {
        let mut bytes = Vec::new();
        binary::write(value, &mut bytes, 0).unwrap();
        both_of(&bytes)
    }

    fn both_of<T: DeserializeOwned + PartialEq + std::fmt::Debug>(bytes: &[u8]) -> Option<T> {
        let (mut a, mut b) = (bytes, bytes);
        let (mut left_a, mut left_b) = (1000, 1000);
        let direct = read_deserialized::<T>(&mut a, &mut left_a).ok();
        let through = binary::read(&mut b, 0, &mut left_b)
            .and_then(|v| super::super::check_value(&v).map(|()| v))
            .ok()
            .and_then(|v| serde_json::from_value::<T>(v).ok());
        assert_eq!(direct, through, "{bytes:?}");
        if direct.is_some() {
            assert_eq!((a, left_a), (b, left_b), "the same bytes and budget taken");
        }
        direct
    }

    fn everything() -> Everything {
        Everything {
            unit: (),
            shapes: vec![
                Shape::Empty,
                Shape::Round(-0.0),
                Shape::Pair(7, -3),
                Shape::Named {
                    a: None,
                    b: vec!["é".into(), String::new()],
                },
            ],
            tagged: vec![
                Tagged::Plain,
                Tagged::With {
                    at: [0.1, 1e12, 5e-324],
                    next: Some(Box::new(Tagged::Plain)),
                },
            ],
            map: BTreeMap::from([("a".into(), i64::MIN), ("b".into(), i64::MAX)]),
            whole: Wrapped(3.0),
            missing: None,
        }
    }

    #[test]
    fn every_form_reads_as_through_a_json_value() {
        let value = serde_json::to_value(everything()).unwrap();
        assert_eq!(both::<Everything>(&value), Some(everything()));
        assert!(both::<Value>(&value).is_some());
        // An integer where a float belongs, a field left out, one the type does not know.
        let mut other = value.clone();
        other["whole"] = json!(3);
        other.as_object_mut().unwrap().remove("missing");
        other["extra"] = json!({"deep": [1, 2.5, null]});
        assert_eq!(both::<Everything>(&other), Some(everything()));
    }

    #[test]
    fn what_does_not_fit_its_type_is_refused_as_through_a_json_value() {
        for (at, bad) in [
            ("/unit", json!(1)),
            ("/shapes/0", json!("Nothing")),
            ("/shapes/0", json!("Round")),
            ("/shapes/0", json!({"Empty": 1})),
            ("/shapes/0", json!({"Empty": null, "Round": 1.0})),
            ("/shapes/0", json!({})),
            ("/shapes/0", json!(4)),
            ("/shapes/2", json!({"Pair": [7]})),
            ("/shapes/2", json!({"Pair": [7, -3, 1]})),
            ("/shapes/2", json!({"Pair": [256, -3]})),
            ("/tagged/1/at", json!([1.0, 2.0])),
            ("/tagged/1/at", json!([1.0, 2.0, 3.0, 4.0])),
            ("/tagged/1/next", json!({"kind": "other"})),
            ("/tagged/1/more", json!(1)),
            ("/map", json!([1])),
            ("/whole", json!("3")),
            ("/whole", Value::Null),
        ] {
            let mut value = serde_json::to_value(everything()).unwrap();
            let (parent, key) = at.rsplit_once('/').unwrap();
            match value.pointer_mut(parent).unwrap() {
                Value::Array(items) => items[key.parse::<usize>().unwrap()] = bad.clone(),
                object => object[key] = bad.clone(),
            }
            assert_eq!(both::<Everything>(&value), None, "{at}: {bad}");
        }
        assert_eq!(both::<Shape>(&json!({"Empty": null})), Some(Shape::Empty));
    }

    #[test]
    fn budgets_and_repeated_keys_are_refused_in_fields_the_type_ignores_too() {
        #[derive(Debug, PartialEq, Deserialize)]
        struct Nothing {}
        // An object of `extra`, its value these bytes.
        let object = |value: &[u8]| {
            let mut bytes = vec![8, 1, 0, 0, 0, 5, 0, 0, 0];
            bytes.extend_from_slice(b"extra");
            bytes.extend_from_slice(value);
            bytes
        };
        let float = |v: f64| [&[5u8][..], &v.to_le_bytes()].concat();
        let keys = |keys: &[&str]| {
            let mut bytes = vec![8];
            bytes.extend((keys.len() as u32).to_le_bytes());
            for key in keys {
                bytes.extend((key.len() as u32).to_le_bytes());
                bytes.extend_from_slice(key.as_bytes());
                bytes.push(0);
            }
            bytes
        };
        let deep = |n: usize| [[7u8, 1, 0, 0, 0].repeat(n), vec![0]].concat();
        for good in [float(1e12), keys(&["b", "a", "c"]), deep(47)] {
            assert_eq!(both_of::<Nothing>(&object(&good)), Some(Nothing {}));
        }
        for bad in [
            float(1.1e12),
            float(f64::NAN),
            float(f64::INFINITY),
            keys(&["a", "a"]),
            keys(&["b", "a", "b"]),
            keys(&["b", "a", "c", "a"]),
            deep(48),
            vec![9],
            vec![6, 1, 0, 0, 0, 0xff],
            vec![6, 9, 0, 0, 0],
            vec![7, 0xff, 0xff, 0xff, 0xff],
            vec![5, 0],
        ] {
            assert_eq!(both_of::<Nothing>(&object(&bad)), None, "{bad:?}");
            assert_eq!(both_of::<Value>(&object(&bad)), None, "{bad:?}");
        }
    }
}
