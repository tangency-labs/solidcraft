//! `#[serde(with = "crate::ids::map_keys")]`: a map keyed by an [`ObjectId`]. A JSON object's key
//! is text, so a numbered id's key is its decimal number as text (`"7"`), as a design saved a map
//! keyed by a `u64`. Any other id's key is its 26 characters. Reading takes either spelling, and
//! only those: a decimal key has no sign, no leading zero and fits in a `u64`.

use std::fmt;
use std::marker::PhantomData;

use serde::de::{self, MapAccess, Visitor};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use super::ObjectId;

/// The key a map writes for `id`.
fn key(id: ObjectId) -> String {
    match id.number() {
        Some(number) => number.to_string(),
        None => id.encode(),
    }
}

/// The id a key names: canonical decimal for a numbered id, or the 26 characters.
fn read_key(text: &str) -> Option<ObjectId> {
    if text.len() == ObjectId::CHARS {
        return ObjectId::decode(text);
    }
    let canonical = !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit()) && (text == "0" || !text.starts_with('0'));
    if !canonical {
        return None;
    }
    text.parse::<u64>().ok().map(ObjectId::numbered)
}

/// A map keyed by ids that [`serialize`] writes. The bound is this crate's own trait, not
/// `IntoIterator`: with `objc2` in the build (Apple platforms, the workspace's features unified),
/// `&Retained<T>: IntoIterator` for any `&T: IntoIterator` gave the compiler an endless candidate
/// (`&Retained<Retained<…>>`) for the map the derive passes, and the crate's tests did not compile
/// there (#32666).
pub trait IdMap<V> {
    /// The entries, each id with its value, in the map's own order.
    fn id_entries<'a>(&'a self) -> impl Iterator<Item = (&'a ObjectId, &'a V)>
    where
        V: 'a;
}

impl<V> IdMap<V> for std::collections::BTreeMap<ObjectId, V> {
    fn id_entries<'a>(&'a self) -> impl Iterator<Item = (&'a ObjectId, &'a V)>
    where
        V: 'a,
    {
        self.iter()
    }
}

impl<V, H> IdMap<V> for std::collections::HashMap<ObjectId, V, H> {
    fn id_entries<'a>(&'a self) -> impl Iterator<Item = (&'a ObjectId, &'a V)>
    where
        V: 'a,
    {
        self.iter()
    }
}

pub fn serialize<M, V, S>(map: &M, s: S) -> Result<S::Ok, S::Error>
where
    M: IdMap<V>,
    V: Serialize,
    S: Serializer,
{
    s.collect_map(map.id_entries().map(|(id, value)| (key(*id), value)))
}

pub fn deserialize<'de, M, V, D>(d: D) -> Result<M, D::Error>
where
    M: FromIterator<(ObjectId, V)>,
    V: Deserialize<'de>,
    D: Deserializer<'de>,
{
    d.deserialize_map(KeyedVisitor(PhantomData))
}

/// A key: text in either spelling, or a number where the format gives one.
struct Key(ObjectId);

impl<'de> Deserialize<'de> for Key {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Key, D::Error> {
        d.deserialize_any(KeyVisitor)
    }
}

struct KeyVisitor;

impl Visitor<'_> for KeyVisitor {
    type Value = Key;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "an id as a key: a whole number, or {} characters of lowercase Crockford base32", ObjectId::CHARS)
    }

    fn visit_str<E: de::Error>(self, text: &str) -> Result<Key, E> {
        read_key(text).map(Key).ok_or_else(|| E::custom(format!("`{text}` is not an id")))
    }

    fn visit_u64<E: de::Error>(self, number: u64) -> Result<Key, E> {
        Ok(Key(ObjectId::numbered(number)))
    }
}

struct KeyedVisitor<M, V>(PhantomData<(M, V)>);

impl<'de, M, V> Visitor<'de> for KeyedVisitor<M, V>
where
    M: FromIterator<(ObjectId, V)>,
    V: Deserialize<'de>,
{
    type Value = M;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a map keyed by ids")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut access: A) -> Result<M, A::Error> {
        // The size hint comes from the input: capped, so a hostile one reserves little.
        let mut entries = Vec::with_capacity(access.size_hint().unwrap_or(0).min(1024));
        while let Some((Key(id), value)) = access.next_entry::<Key, V>()? {
            entries.push((id, value));
        }
        Ok(entries.into_iter().collect())
    }
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, HashMap};

    use serde::{Deserialize, Serialize};

    use super::*;

    #[derive(Debug, Default, PartialEq, Serialize, Deserialize)]
    struct Holder {
        #[serde(with = "crate::ids::map_keys")]
        parts: BTreeMap<ObjectId, String>,
    }

    #[derive(Debug, Default, PartialEq, Serialize, Deserialize)]
    struct Hashed {
        #[serde(with = "crate::ids::map_keys")]
        parts: HashMap<ObjectId, u32>,
    }

    /// A numbered id's key is its number as text, as a map keyed by a `u64` was saved; any other
    /// id's key is its 26 characters. Both read back as the same map.
    #[test]
    fn a_numbered_key_writes_as_its_number_and_any_other_as_text() {
        let random = ObjectId::from_random_bits(u128::MAX);
        let held =
            Holder { parts: BTreeMap::from([(ObjectId::NIL, "root".into()), (ObjectId::numbered(7), "seven".into()), (random, "new".into())]) };
        let text = serde_json::to_value(&held).unwrap();
        assert_eq!(text, serde_json::json!({"parts": {"0": "root", "7": "seven", random.encode(): "new"}}));
        assert_eq!(serde_json::from_value::<Holder>(text).unwrap(), held);
        // As a design saved a map keyed by a `u64`.
        let old: BTreeMap<u64, String> = BTreeMap::from([(0, "root".into()), (7, "seven".into())]);
        let saved = serde_json::to_string(&serde_json::json!({"parts": old})).unwrap();
        let read: Holder = serde_json::from_str(&saved).unwrap();
        assert_eq!(serde_json::to_string(&read).unwrap(), saved);
        let hashed = Hashed { parts: HashMap::from([(ObjectId::numbered(3), 1), (random, 2)]) };
        assert_eq!(serde_json::from_str::<Hashed>(&serde_json::to_string(&hashed).unwrap()).unwrap(), hashed);
    }

    /// A key reads in either spelling, the 26 characters of a numbered id included; nothing else
    /// is a key.
    #[test]
    fn a_key_reads_in_either_spelling_and_nothing_else() {
        let read =
            |key: &str| serde_json::from_value::<Holder>(serde_json::json!({"parts": {key: "x"}})).map(|h| h.parts.into_keys().collect::<Vec<_>>());
        assert_eq!(read("7").unwrap(), [ObjectId::numbered(7)]);
        assert_eq!(read("00000000000000000000000007").unwrap(), [ObjectId::numbered(7)]);
        assert_eq!(read("18446744073709551615").unwrap(), [ObjectId::numbered(u64::MAX)]);
        for bad in ["", "07", "+7", "-1", "1.5", " 7", "18446744073709551616", "0000000000007", "0000000000000000000000000A"] {
            assert!(read(bad).is_err(), "{bad:?}");
        }
    }
}
