//! A hole at a position keeps the direction it was given, even one that points away from the
//! face it starts on: it removes nothing and says so. Older builds mirrored such a direction
//! into the face. This step marks every hole of a design saved before format 18 `mirror_outward`, which keeps
//! that mirroring, so the design rebuilds its holes as they were; holes made from now on leave
//! it off. The last release asks for an update instead of opening a design that carries this
//! change.
use serde_json::Value;

pub fn step(v: &mut Value) -> crate::Result<()> {
    // Only a design saved before format 18 mirrored by design; later ones are marked by nothing.
    let saved = v.get("format").and_then(Value::as_str).and_then(crate::format::version_of);
    if saved.is_none_or(|n| n >= 18) {
        return Ok(());
    }
    let Some(Value::Array(features)) = v.get_mut("features") else {
        return Ok(());
    };
    for feature in features {
        if feature.get("type").and_then(Value::as_str) != Some("hole") {
            continue;
        }
        if let Some(object) = feature.as_object_mut() {
            object.insert("mirror_outward".into(), Value::Bool(true));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    #[test]
    fn saved_holes_keep_mirroring_an_outward_direction() {
        let mut v = json!({"features": [
            {"type": "hole", "position": [0.0, 0.0, 10.0]},
            {"type": "extrude"}
        ], "format": "solidcraft/17"});
        super::step(&mut v).unwrap();
        let marked: Vec<bool> = v["features"].as_array().unwrap().iter().map(|f| f["mirror_outward"] == json!(true)).collect();
        assert_eq!(marked, [true, false]);
        let mut later = json!({"features": [{"type": "hole"}], "format": "solidcraft/18"});
        super::step(&mut later).unwrap();
        assert!(later["features"][0].get("mirror_outward").is_none());
        let mut empty = json!({"name": "Untitled"});
        super::step(&mut empty).unwrap();
        assert_eq!(empty, json!({"name": "Untitled"}));
    }
}
