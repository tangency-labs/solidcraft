//! A Surface Loft puts the columns of its sections with a rational curve (an arc, a conic) on the
//! knots their curves need too (#35142), as it does the others since #34057. Before, such a column
//! was skinned on the exact union of its curves' knots. This step marks every saved surface loft
//! `union_rational_knots`, so a design saved before keeps the net it was saved with and what was
//! made on it: an Edit Face's field moves a side only on the net it was made on. A loft marked
//! `union_knots` (`surface-loft-union-knots.rs`) keeps the union in every column already and is left
//! as it is. A new surface loft has neither mark. An edit that leaves the sections as they were
//! keeps the mark; one that changes them drops it. The last release opens a design with this change
//! with a warning about the newer format, skins every loft as it always did, and keeps the field it
//! cannot read when saving.
use serde_json::Value;

use crate::DocError;

/// Each feature by itself; one it changes has this word (see `README.md`).
pub const EACH_FEATURE: &[&str] = &["surface_loft"];

pub fn step(v: &mut Value) -> crate::Result<()> {
    let Some(Value::Array(features)) = v.get_mut("features") else {
        return Ok(());
    };
    if features.len() > crate::document::MAX_FEATURES {
        return Err(DocError::Invalid("document too large".into()));
    }
    for feature in features.iter_mut() {
        if feature.get("type").and_then(Value::as_str) != Some("surface_loft") {
            continue;
        }
        let Some(f) = feature.as_object_mut() else { continue };
        let every = f.get("union_knots").and_then(Value::as_bool) == Some(true);
        // A loft that says already how it is skinned (a design written with the field) keeps it.
        if every || f.get("union_rational_knots").is_some_and(|v| !v.is_null()) {
            continue;
        }
        f.insert("union_rational_knots".into(), Value::Bool(true));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    /// Every saved surface loft that does not keep the union of all its knots is marked; one that
    /// already says the field keeps what it says (null is no answer); a solid loft and other
    /// features are not touched. Running the step again changes nothing.
    #[test]
    fn saved_surface_lofts_keep_the_union_of_their_rational_sections_knots() {
        let mut v = json!({"features": [
            {"id": 1, "type": "sketch"},
            {"id": 10, "type": "surface_loft"},
            {"id": 11, "type": "surface_loft", "union_knots": true},
            {"id": 12, "type": "surface_loft", "union_knots": false},
            {"id": 13, "type": "surface_loft", "union_rational_knots": false},
            {"id": 14, "type": "surface_loft", "union_rational_knots": null},
            {"id": 15, "type": "loft"}
        ]});
        super::step(&mut v).unwrap();
        let said: Vec<serde_json::Value> = v["features"].as_array().unwrap().iter().map(|f| f["union_rational_knots"].clone()).collect();
        assert_eq!(said, [json!(null), json!(true), json!(null), json!(true), json!(false), json!(true), json!(null)]);
        let once = v.clone();
        super::step(&mut v).unwrap();
        assert_eq!(v, once, "running the step again changes nothing");
        let mut empty = json!({"name": "Untitled"});
        super::step(&mut empty).unwrap();
        assert_eq!(empty, json!({"name": "Untitled"}));
        let too_many = vec![json!({"id": 1, "type": "box"}); crate::document::MAX_FEATURES + 1];
        assert!(super::step(&mut json!({"features": too_many})).is_err());
    }
}
