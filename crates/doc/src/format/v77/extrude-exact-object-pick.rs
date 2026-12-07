//! An extrude's To, From or To2 Object pick that lies on its face stays where it was made when the face is
//! found again by its name. Older builds moved such a pick clear of the face's edges, by a few pick tolerances (a
//! share of the body's size), so a pick close to an edge ended that far from it. This step marks every
//! saved extrude with a To, From or To2 Object `pick_clamped`, which keeps that reading, so designs saved
//! before rebuild the bodies they had. Extrudes without such a pick build the same either way.
//! The last release opens a design that has the field with a newer-format warning, ignores it, and
//! moves the pick as before.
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
        if ["to", "from", "to2"].iter().any(|k| extent.get(*k).is_some_and(|p| !p.is_null())) {
            extent.insert("pick_clamped".into(), Value::Bool(true));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    #[test]
    fn saved_extrudes_with_an_object_pick_keep_moving_it() {
        let mut v = json!({"features": [
            {"type": "extrude", "extent": {"distance": "5", "to": [1.0, 2.0, 3.0]}},
            {"type": "extrude", "extent": {"distance": "5", "from": [1.0, 2.0, 3.0]}},
            {"type": "extrude", "extent": {"distance": "5", "to2": [1.0, 2.0, 3.0]}},
            {"type": "extrude", "extent": {"distance": "5", "to": null}},
            {"type": "revolve", "extent": {"to": [1.0, 2.0, 3.0]}}
        ]});
        super::step(&mut v).unwrap();
        let marked: Vec<bool> = v["features"].as_array().unwrap().iter().map(|f| f["extent"]["pick_clamped"] == json!(true)).collect();
        assert_eq!(marked, [true, true, true, false, false]);
        let mut empty = json!({"name": "Untitled"});
        super::step(&mut empty).unwrap();
        assert_eq!(empty, json!({"name": "Untitled"}));
    }
}
