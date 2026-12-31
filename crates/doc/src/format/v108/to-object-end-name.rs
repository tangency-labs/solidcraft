//! An extrude To Object may save `to_guessed_end: true` in its `extent`: its end on a face that is not
//! parallel to the sketch has no name of its own, and where that end meets another face of the
//! result (a mirrored or patterned copy's does), or the extrude has a To offset, every face of the
//! body is named from geometry. Builds with this change name the end as the extrude's cap there (`F8:top`) and keep the body's
//! history, so its faces have other names than what a design saved before it picked on them. Such a
//! design gets the field on every extrude To Object as it opens, and its features find their faces.
//! The last release opens a design that has the field with a newer-format warning, ignores it (it
//! always named them so), and keeps it when saving.

use serde_json::Value;

pub const EACH_FEATURE: &[&str] = &["\"to\""];

pub fn step(v: &mut Value) -> crate::Result<()> {
    let Some(Value::Array(features)) = v.get_mut("features") else {
        return Ok(());
    };
    for feature in features {
        if feature.get("type").and_then(Value::as_str) != Some("extrude") {
            continue;
        }
        let Some(extent) = feature.get_mut("extent").and_then(Value::as_object_mut) else { continue };
        if extent.get("to").is_some_and(|to| !to.is_null()) {
            extent.insert("to_guessed_end".into(), Value::Bool(true));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    #[test]
    fn saved_extrudes_to_object_keep_the_names_of_their_faces() {
        let mut v = json!({"features": [
            {"type": "extrude", "extent": {"distance": "0", "to": [42.0, -25.0, 20.0]}},
            {"type": "extrude", "extent": {"distance": "5"}},
            {"type": "extrude", "extent": {"distance": "5", "to": null}},
            {"type": "revolve", "extent": {"to": [1.0, 2.0, 3.0]}},
            {"type": "sketch"}
        ]});
        super::step(&mut v).unwrap();
        let marked: Vec<bool> = v["features"].as_array().unwrap().iter().map(|f| f["extent"]["to_guessed_end"] == json!(true)).collect();
        assert_eq!(marked, [true, false, false, false, false]);
        let once = v.clone();
        super::step(&mut v).unwrap();
        assert_eq!(v, once);
        let mut empty = json!({"name": "Untitled"});
        super::step(&mut empty).unwrap();
        assert_eq!(empty, json!({"name": "Untitled"}));
    }
}
