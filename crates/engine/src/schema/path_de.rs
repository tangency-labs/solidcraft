//! Concrete path-tracking [`serde::Deserializer`] over `&serde_json::Value`.
//!
//! Implemented in [`solidcraft_geom::path_de`] so `solidcraft-sketch`, `solidcraft-doc`,
//! `solidcraft-engine`, and downstream crates all share one concrete `Value` deserializer
//! instead of compiling separate monomorphized deserializer trees per crate.

pub use solidcraft_geom::path_de::{PathError, PathObjReader, ValuePathDeserializer, deserialize_value, from_value, from_value_ref};

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use std::collections::BTreeMap;

    use serde::Deserialize;
    use serde::de::DeserializeOwned;
    use serde_json::{Value, json};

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
    }
}
