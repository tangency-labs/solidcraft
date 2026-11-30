//! From Object on a cylinder, cone, sphere or torus now sweeps the face at both ends.
//! Older builds started on a plane parallel to the sketch at the face's level under the
//! profiles' middle. This step marks every saved extrude with a non-null From Object
//! `from_curved_level`, preserving those bodies without changing slanted-face starts.
//! The last release opens a design with this field with a newer-format warning, ignores
//! the field and starts at the curved face's level, preserving unknown data when saving.
use serde_json::Value;

pub fn step(v: &mut Value) -> crate::Result<()> {
    let Some(Value::Array(features)) = v.get_mut("features") else {
        return Ok(());
    };
    for feature in features {
        if feature.get("type").and_then(Value::as_str) != Some("extrude") {
            continue;
        }
        let Some(extent) = feature.get_mut("extent").and_then(Value::as_object_mut) else { continue };
        if extent.get("from").is_some_and(|p| !p.is_null()) {
            extent.insert("from_curved_level".into(), Value::Bool(true));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    #[test]
    fn saved_extrudes_from_an_object_keep_starting_at_its_level() {
        let mut v = json!({"features": [
            {"type": "extrude", "extent": {"distance": "5", "from": [1.0, 2.0, 3.0]}},
            {"type": "extrude", "extent": {"distance": "5", "from": null}},
            {"type": "extrude", "extent": {"distance": "5", "to": [1.0, 2.0, 3.0]}},
            {"type": "revolve", "extent": {"from": [1.0, 2.0, 3.0]}}
        ]});
        super::step(&mut v).unwrap();
        let marked: Vec<bool> = v["features"].as_array().unwrap().iter().map(|f| f["extent"]["from_curved_level"] == json!(true)).collect();
        assert_eq!(marked, [true, false, false, false]);
        // This migration must not reset post-v58 slanted-face starts.
        assert!(v["features"].as_array().unwrap().iter().all(|f| f["extent"].get("from_level").is_none()));
        let once = v.clone();
        super::step(&mut v).unwrap();
        assert_eq!(v, once);
        let mut empty = json!({"name": "Untitled"});
        super::step(&mut empty).unwrap();
        assert_eq!(empty, json!({"name": "Untitled"}));
    }
}
