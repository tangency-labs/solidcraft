//! JSON kept as it was written: the keys of its objects stay in the file's order.
//!
//! A body solidcore saved is kept in a design as its JSON record, and a sketch placed on one of
//! its faces knows the face by the digest of the import's records (`FaceSource::Imported`). A tree
//! that sorts its keys writes other bytes, whose digest no saved sketch has.

use serde::de::{Deserialize, Deserializer, Error as _, MapAccess, SeqAccess, Visitor};
use serde::ser::{Serialize, SerializeMap as _, SerializeSeq as _, Serializer};

/// A JSON value, written again as it was read.
#[derive(Clone, Debug, PartialEq)]
pub enum KeptJson {
    Null,
    Bool(bool),
    Number(serde_json::Number),
    Text(String),
    Array(Vec<KeptJson>),
    /// The entries in the order they were written.
    Object(Vec<(String, KeptJson)>),
}

impl Serialize for KeptJson {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            KeptJson::Null => serializer.serialize_unit(),
            KeptJson::Bool(b) => serializer.serialize_bool(*b),
            KeptJson::Number(n) => n.serialize(serializer),
            KeptJson::Text(s) => serializer.serialize_str(s),
            KeptJson::Array(items) => {
                let mut seq = serializer.serialize_seq(Some(items.len()))?;
                for item in items {
                    seq.serialize_element(item)?;
                }
                seq.end()
            }
            KeptJson::Object(entries) => {
                let mut map = serializer.serialize_map(Some(entries.len()))?;
                for (key, value) in entries {
                    map.serialize_entry(key, value)?;
                }
                map.end()
            }
        }
    }
}

impl<'de> Deserialize<'de> for KeptJson {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<KeptJson, D::Error> {
        struct Kept;
        impl<'de> Visitor<'de> for Kept {
            type Value = KeptJson;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("a JSON value")
            }
            fn visit_unit<E>(self) -> Result<KeptJson, E> {
                Ok(KeptJson::Null)
            }
            fn visit_none<E>(self) -> Result<KeptJson, E> {
                Ok(KeptJson::Null)
            }
            fn visit_some<D: Deserializer<'de>>(self, deserializer: D) -> Result<KeptJson, D::Error> {
                KeptJson::deserialize(deserializer)
            }
            fn visit_bool<E>(self, b: bool) -> Result<KeptJson, E> {
                Ok(KeptJson::Bool(b))
            }
            fn visit_u64<E>(self, n: u64) -> Result<KeptJson, E> {
                Ok(KeptJson::Number(n.into()))
            }
            fn visit_i64<E>(self, n: i64) -> Result<KeptJson, E> {
                Ok(KeptJson::Number(n.into()))
            }
            fn visit_f64<E: serde::de::Error>(self, x: f64) -> Result<KeptJson, E> {
                serde_json::Number::from_f64(x).map(KeptJson::Number).ok_or_else(|| E::custom("a number that is not finite"))
            }
            fn visit_str<E>(self, s: &str) -> Result<KeptJson, E> {
                Ok(KeptJson::Text(s.to_owned()))
            }
            fn visit_string<E>(self, s: String) -> Result<KeptJson, E> {
                Ok(KeptJson::Text(s))
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<KeptJson, A::Error> {
                let mut items = Vec::new();
                while let Some(item) = seq.next_element()? {
                    items.push(item);
                }
                Ok(KeptJson::Array(items))
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<KeptJson, A::Error> {
                let mut entries: Vec<(String, KeptJson)> = Vec::new();
                while let Some((key, value)) = map.next_entry::<String, KeptJson>()? {
                    if entries.len() >= MAX_ENTRIES {
                        return Err(A::Error::custom(format!("an object of more than {MAX_ENTRIES} entries")));
                    }
                    entries.push((key, value));
                }
                Ok(KeptJson::Object(entries))
            }
        }
        deserializer.deserialize_any(Kept)
    }
}

/// Most entries of one object: a body record's objects have a dozen fields at most.
const MAX_ENTRIES: usize = 10_000;

#[cfg(test)]
mod tests {
    use super::KeptJson;

    /// What is read is written again byte for byte: the keys in their order, and each number as
    /// solidcore wrote it.
    #[test]
    fn json_is_written_as_it_was_read() {
        let text = r#"{"version":5,"tolerance":0.00002,"a":[null,true,-0.0,1.0,-3,18446744073709551615,1.1355228327509406],"Z":{"y":"é\n","b":{}}}"#;
        let kept: KeptJson = serde_json::from_str(text).unwrap();
        assert_eq!(serde_json::to_string(&kept).unwrap(), text);
        // A design holds it inside tagged objects too, which serde reads by way of its own tree.
        let value: serde_json::Value = serde_json::from_str(text).unwrap();
        let sorted: KeptJson = serde_json::from_value(value.clone()).unwrap();
        assert_eq!(serde_json::to_value(&sorted).unwrap(), value);
    }
}
