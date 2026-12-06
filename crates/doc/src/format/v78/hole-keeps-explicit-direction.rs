//! A hole at a position keeps the direction it was given, even one that points away from the
//! face it starts on: it removes only the material it really meets that way (often none, and
//! then it says so). Older builds mirrored such a direction into the face. This step marks
//! every hole of a design saved before this change `mirror_outward`, which keeps that
//! mirroring, so the design rebuilds its holes as they were; holes made from now on leave it
//! off. A design saved with this change lists it in `format_pending`, so the step does not run
//! on it again. The last release opens such a design with its notice that a newer SolidCraft
//! saved it, ignores the field it does not know, and so still mirrors an away direction into
//! the part where it can (a hole at a cone's apex or a sphere's pole it leaves alone, as it
//! always did): that hole drills there instead.
use serde_json::Value;

pub fn step(v: &mut Value) -> crate::Result<()> {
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
        ], "name": "Old"});
        super::step(&mut v).unwrap();
        let marked: Vec<bool> = v["features"].as_array().unwrap().iter().map(|f| f["mirror_outward"] == json!(true)).collect();
        assert_eq!(marked, [true, false]);
        let mut empty = json!({"name": "Untitled"});
        super::step(&mut empty).unwrap();
        assert_eq!(empty, json!({"name": "Untitled"}));
    }
}
