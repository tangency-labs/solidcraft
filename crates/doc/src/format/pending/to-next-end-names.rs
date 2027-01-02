//! An extrude To Next may save `to_next_guessed_ends: true` in its `extent`: where it makes a new
//! body, or ends on a body moved into its component's frame, the result's faces are named from
//! geometry as soon as one body of the model stands in a moved component. Builds with this change
//! name them from exact history there too, which gives the end face the name of the face it lies
//! on; what a design saved before it picked on such an end (a fillet, a shell) holds the older
//! name. So a design without this change gets the field on every extrude To Next as it opens, and
//! its features find their faces. The last release opens a design that has the field with a
//! newer-format warning, ignores it (it always named them so), and keeps it when saving.

use serde_json::Value;

pub const EACH_FEATURE: &[&str] = &["to_next"];

pub fn step(v: &mut Value) -> crate::Result<()> {
    let Some(Value::Array(features)) = v.get_mut("features") else {
        return Ok(());
    };
    for feature in features {
        if feature.get("type").and_then(Value::as_str) != Some("extrude") {
            continue;
        }
        let Some(extent) = feature.get_mut("extent").and_then(Value::as_object_mut) else { continue };
        if extent.get("to_next").and_then(Value::as_bool) == Some(true) {
            extent.insert("to_next_guessed_ends".into(), Value::Bool(true));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    #[test]
    fn saved_extrudes_to_next_keep_the_names_of_their_ends() {
        let mut v = json!({"features": [
            {"type": "extrude", "extent": {"distance": "0", "to_next": true}},
            {"type": "extrude", "extent": {"distance": "5"}},
            {"type": "surface_extrude", "to_next": true, "extent": {"distance": "0"}},
            {"type": "sketch"}
        ]});
        super::step(&mut v).unwrap();
        let marked: Vec<bool> = v["features"].as_array().unwrap().iter().map(|f| f["extent"]["to_next_guessed_ends"] == json!(true)).collect();
        assert_eq!(marked, [true, false, false, false]);
        let once = v.clone();
        super::step(&mut v).unwrap();
        assert_eq!(v, once);
        let mut empty = json!({"name": "Untitled"});
        super::step(&mut empty).unwrap();
        assert_eq!(empty, json!({"name": "Untitled"}));
    }
}
