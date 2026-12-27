use serde::de::{Deserialize, DeserializeOwned, Deserializer, Error};
use serde_json::{Map, Value};

pub(crate) fn take_map<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Map<String, Value>, D::Error> {
    Map::<String, Value>::deserialize(deserializer)
}

pub(crate) fn take_tag<E: Error>(map: &mut Map<String, Value>, key: &'static str) -> Result<String, E> {
    match map.remove(key) {
        Some(Value::String(s)) => Ok(s),
        Some(_) => Err(E::custom(format!("field `{key}` must be a string"))),
        None => Err(E::custom(format!("missing field `{key}`"))),
    }
}

pub(crate) fn req<T: DeserializeOwned, E: Error>(map: &mut Map<String, Value>, key: &'static str) -> Result<T, E> {
    let val = map.remove(key).ok_or_else(|| E::custom(format!("missing field `{key}`")))?;
    serde_json::from_value(val).map_err(E::custom)
}

pub(crate) fn opt<T: DeserializeOwned, E: Error>(map: &mut Map<String, Value>, key: &'static str) -> Result<Option<T>, E> {
    match map.remove(key) {
        Some(v) => serde_json::from_value(v).map_err(E::custom),
        None => Ok(None),
    }
}

pub(crate) fn opt_or<T: DeserializeOwned, E: Error>(map: &mut Map<String, Value>, key: &'static str, default: fn() -> T) -> Result<T, E> {
    match map.remove(key) {
        Some(v) => serde_json::from_value(v).map_err(E::custom),
        None => Ok(default()),
    }
}
