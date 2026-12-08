//! An extrude Through All may save `through_all_by_direction: true` in its `extent`: the reach
//! goes to the side Direction names, whatever the sign of the saved distance. Since 0.40.0-rc.4
//! (format 52) a negative saved distance turns a Through All to the other side, as it turns an
//! entered distance (#10415); designs of format 51 and older were built without that, so a
//! reversed Through All with a negative distance now cuts on its empty side and the features
//! after it lose their faces (#13198). Such a design gets the field on every Through All extrude
//! as it opens, and keeps its shape; designs of format 52 and later are left as they are. The
//! last release opens a design that has the field with a newer-format warning, ignores it, and
//! takes the side from the distance's sign.

use serde_json::Value;

use crate::Result;

/// The first format whose Through All took the side of a negative saved distance.
const SIGNED_THROUGH_ALL: u32 = 52;

pub fn step(v: &mut Value) -> Result<()> {
    // The file's own format is still in it: upgrades never rewrite `format`, and a file without
    // one is format 1.
    let version = match v.get("format").and_then(Value::as_str) {
        Some(format) => crate::format::version_of(format),
        None => Some(1),
    };
    if version.is_none_or(|n| n >= SIGNED_THROUGH_ALL) {
        return Ok(());
    }
    for feature in v.get_mut("features").and_then(Value::as_array_mut).into_iter().flatten() {
        if feature.get("type").and_then(Value::as_str) != Some("extrude") {
            continue;
        }
        if let Some(extent) = feature.get_mut("extent").and_then(Value::as_object_mut)
            && extent.get("through_all").and_then(Value::as_bool) == Some(true)
            && extent.get("to").is_none_or(Value::is_null)
        {
            extent.insert("through_all_by_direction".into(), Value::Bool(true));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use serde_json::json;

    fn design(format: &str) -> serde_json::Value {
        json!({"format": format, "features": [
            {"type": "extrude", "extent": {"distance": "-44 mm", "direction": "negative", "through_all": true}},
            {"type": "extrude", "extent": {"distance": "-44 mm", "direction": "negative"}},
            {"type": "extrude", "extent": {"distance": "0", "through_all": true, "to": [0.0, 0.0, 30.0]}},
            {"type": "surface_extrude", "extent": {"distance": "-5 mm", "through_all": true}},
            {"type": "sketch"}
        ]})
    }

    fn marked(v: &serde_json::Value) -> Vec<bool> {
        v["features"].as_array().unwrap().iter().map(|f| f["extent"]["through_all_by_direction"] == json!(true)).collect()
    }

    #[test]
    fn only_through_all_extrudes_saved_before_format_52_take_the_side_from_direction() {
        let mut old = design("solidcraft/51");
        super::step(&mut old).unwrap();
        assert_eq!(marked(&old), [true, false, false, false, false]);
        assert_eq!(old["features"][0]["extent"]["distance"], json!("-44 mm"));
        let mut new = design("solidcraft/52");
        super::step(&mut new).unwrap();
        assert_eq!(new, design("solidcraft/52"));
        let mut empty = json!({"name": "Untitled"});
        super::step(&mut empty).unwrap();
        assert_eq!(empty, json!({"name": "Untitled"}));
    }
}
