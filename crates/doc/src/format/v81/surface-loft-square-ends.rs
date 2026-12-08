//! A Surface Loft through planar sketch sections whose `continuity` has an end above `g0` leaves
//! that end square to the section's plane and meets the straight extrusion of the section with
//! that continuity exactly, as a solid loft does (#20545). Older builds left towards the next
//! section's centre, from sampled stations (or, for one `g1` end between two closed sections,
//! along the line between the sections' centres). This step marks every saved surface loft with
//! an end above `g0` `sampled_ends`, so a design saved before keeps the surface it was saved with
//! and what refers to its faces still finds them. A new surface loft has no mark, and a redefine
//! that picks other continuity drops it. The last release opens a design with this change with a
//! warning about the newer format, builds every surface loft's ends the sampled way, as it always
//! did, and keeps the field it cannot read when saving.
use serde_json::Value;

use crate::DocError;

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
        let above_g0 = feature
            .get("continuity")
            .and_then(Value::as_array)
            .is_some_and(|ends| ends.iter().any(|g| g.as_str().is_some_and(|g| !g.eq_ignore_ascii_case("g0"))));
        if above_g0 && let Some(f) = feature.as_object_mut() {
            f.insert("sampled_ends".into(), Value::Bool(true));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    #[test]
    fn saved_surface_lofts_with_continuity_keep_their_sampled_ends() {
        let mut v = json!({"features": [
            {"id": 2, "type": "surface_loft", "sections": [], "continuity": ["g1", "g0"]},
            {"id": 3, "type": "surface_loft", "sections": [], "continuity": ["g0", "g3"]},
            {"id": 4, "type": "surface_loft", "sections": [], "continuity": ["g0", "g0"]},
            {"id": 5, "type": "surface_loft", "sections": []},
            {"id": 6, "type": "loft", "sections": [], "continuity": ["g2", "g0"]},
            {"id": 7, "type": "surface_blend", "continuity": ["g1", "g1"]}
        ]});
        super::step(&mut v).unwrap();
        let marked: Vec<bool> = v["features"].as_array().unwrap().iter().map(|f| f["sampled_ends"] == json!(true)).collect();
        assert_eq!(marked, [true, true, false, false, false, false]);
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
