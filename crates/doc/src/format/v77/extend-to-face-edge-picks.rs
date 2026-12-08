//! An extrude with `extend_to_face` may save `to_snapped_face: true` in its `extent`: a To pick on
//! the edge between a wall the extrusion runs along and a face that can end it ends on the
//! surface of the face the pick snapped to. Builds with this change take the face at the edge
//! that ends the cut instead; designs saved before it were built the older way, so a design
//! without this change gets the field on every extrude with `extend_to_face` and a To pick as it
//! opens, and keeps its bodies. The last release opens a design that has the field with a
//! newer-format warning, ignores it (it never took the face that ends the cut), and keeps it
//! when saving.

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
        if extent.get("extend_to_face").and_then(Value::as_bool) == Some(true) && extent.get("to").is_some_and(|p| !p.is_null()) {
            extent.insert("to_snapped_face".into(), Value::Bool(true));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    #[test]
    fn saved_extended_to_picks_keep_the_face_they_snapped_to() {
        let mut v = json!({"features": [
            {"type": "extrude", "extent": {"distance": "0", "to": [6.0, 0.0, -4.0], "extend_to_face": true}},
            {"type": "extrude", "extent": {"distance": "0", "to": [6.0, 0.0, -4.0]}},
            {"type": "extrude", "extent": {"distance": "5", "to": null, "extend_to_face": true}},
            {"type": "revolve", "extent": {"to": [1.0, 2.0, 3.0], "extend_to_face": true}},
            {"type": "sketch"}
        ]});
        super::step(&mut v).unwrap();
        let marked: Vec<bool> = v["features"].as_array().unwrap().iter().map(|f| f["extent"]["to_snapped_face"] == json!(true)).collect();
        assert_eq!(marked, [true, false, false, false, false]);
        let once = v.clone();
        super::step(&mut v).unwrap();
        assert_eq!(v, once);
        let mut empty = json!({"name": "Untitled"});
        super::step(&mut empty).unwrap();
        assert_eq!(empty, json!({"name": "Untitled"}));
    }
}
