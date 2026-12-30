//! Symmetric with To Object now builds both sides: to the object, and as far the other way from
//! the start. Older builds built the side toward the object only, as One Side does, so this step
//! saves those extrudes and surface extrudes as One Side (`direction: positive`; To Object gives
//! the way it runs) and their bodies stay as they were. The last release warns about the newer
//! format and builds a symmetric extrude To Object on one side, as it always did.
use serde_json::Value;

pub const EACH_FEATURE: &[&str] = &["symmetric"];

pub fn step(v: &mut Value) -> crate::Result<()> {
    let Some(features) = v.get_mut("features").and_then(Value::as_array_mut) else { return Ok(()) };
    for feature in features {
        if !matches!(feature.get("type").and_then(Value::as_str), Some("extrude" | "surface_extrude")) {
            continue;
        }
        let Some(extent) = feature.get_mut("extent").and_then(Value::as_object_mut) else { continue };
        let set = |key: &str| extent.get(key).is_some_and(|v| !v.is_null());
        // With a second distance the direction never chose the sides.
        if set("to") && !set("distance2") && extent.get("direction").and_then(Value::as_str) == Some("symmetric") {
            extent.insert("direction".into(), Value::String("positive".into()));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    #[test]
    fn saved_symmetric_extrudes_to_an_object_become_one_side() {
        let to = json!([1.0, 2.0, 3.0]);
        let mut v = json!({"features": [
            {"type": "extrude", "extent": {"distance": "0", "direction": "symmetric", "to": to}},
            {"type": "surface_extrude", "extent": {"distance": "0", "direction": "symmetric", "to": to}},
            {"type": "extrude", "extent": {"distance": "5", "direction": "symmetric", "to": null}},
            {"type": "extrude", "extent": {"distance": "5", "direction": "symmetric"}},
            {"type": "extrude", "extent": {"distance": "0", "direction": "symmetric", "to": to, "distance2": "4"}},
            {"type": "extrude", "extent": {"distance": "0", "direction": "negative", "to": to}},
            {"type": "revolve", "direction": "symmetric", "to": to}
        ]});
        super::step(&mut v).unwrap();
        let directions: Vec<_> = v["features"].as_array().unwrap().iter().map(|f| f["extent"]["direction"].as_str()).collect();
        assert_eq!(directions, [Some("positive"), Some("positive"), Some("symmetric"), Some("symmetric"), Some("symmetric"), Some("negative"), None]);
        let once = v.clone();
        super::step(&mut v).unwrap();
        assert_eq!(v, once);
        let mut empty = json!({"name": "Untitled"});
        super::step(&mut empty).unwrap();
        assert_eq!(empty, json!({"name": "Untitled"}));
    }
}
