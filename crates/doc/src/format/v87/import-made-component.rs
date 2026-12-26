//! The feature of a file inserted into a design (STEP, IGES or a mesh file) saves the id of the
//! component it made: `made_component`, in place of the mark `inserted: true` (#29633). Deleting
//! the feature removes that component only while the feature is still in it, so a feature moved
//! into another component goes alone and leaves that component as it was. Older designs are
//! rewritten as they open: a marked feature records the component it is in, which is the one it
//! made unless it was moved before the design was saved; a moved one cannot be told apart and
//! records the component it is in. The last release opens a design with the field with a notice
//! that it comes from a newer format, keeps the field when it saves, and deletes such a feature
//! alone, leaving the components it made.
use serde_json::Value;

pub fn step(v: &mut Value) -> crate::Result<()> {
    let Some(Value::Array(features)) = v.get_mut("features") else {
        return Ok(());
    };
    for feature in features {
        let Some(object) = feature.as_object_mut() else { continue };
        let Some(marked) = object.remove("inserted") else { continue };
        let component = object.get("component").and_then(Value::as_u64).filter(|c| *c != 0);
        if let (Value::Bool(true), Some(component)) = (marked, component) {
            object.insert("made_component".into(), Value::from(component));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    #[test]
    fn a_marked_insert_records_the_component_it_is_in() {
        let mut v = json!({"features": [
            {"type": "import", "file": "parts.step", "component": 2, "inserted": true},
            {"type": "mesh_import", "file": "bracket.stl", "component": 5, "inserted": true},
            {"type": "import", "file": "Block independent base", "component": 7},
            {"type": "import", "file": "opened.step", "inserted": true},
            {"type": "import", "file": "odd.step", "component": 3, "inserted": false},
            {"type": "extrude", "component": 2}
        ]});
        super::step(&mut v).unwrap();
        let features = v["features"].as_array().unwrap();
        let made: Vec<&serde_json::Value> = features.iter().map(|f| &f["made_component"]).collect();
        assert_eq!(made, [&json!(2), &json!(5), &json!(null), &json!(null), &json!(null), &json!(null)]);
        assert!(features.iter().all(|f| f.get("inserted").is_none()), "the old mark goes: {features:?}");
        let mut empty = json!({"name": "Untitled"});
        super::step(&mut empty).unwrap();
        assert_eq!(empty, json!({"name": "Untitled"}));
    }
}
