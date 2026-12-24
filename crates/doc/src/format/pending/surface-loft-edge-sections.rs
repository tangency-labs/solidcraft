//! A Surface Loft with a section picked from a body's edges, both ends `g0`, runs through the
//! edges' own curves exactly (#36112). Older builds blended it through points sampled along each
//! section, in one face that rounded the chain's corners. This step marks every such saved surface
//! loft `sampled_sections`, so a design saved before keeps the surface it was saved with and what
//! refers to its face and edges still finds them. A new surface loft has no mark, and a redefine
//! that does not say it drops it; an edit in the Surface Loft dialog keeps it. The last release
//! opens a design with this change with a warning about the newer format and builds every such
//! loft sampled, as it always did.
use serde_json::Value;

use crate::DocError;

/// Each surface loft is marked on its own.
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
        let above_g0 = feature
            .get("continuity")
            .and_then(Value::as_array)
            .is_some_and(|ends| ends.iter().any(|g| g.as_str().is_some_and(|g| !g.eq_ignore_ascii_case("g0"))));
        let edges = feature.get("sections").and_then(Value::as_array).is_some_and(|s| s.iter().any(|s| s.get("body").is_some_and(|b| !b.is_null())));
        // Whatever it says: before this, the field did not reach a loft through a body's edges.
        if edges
            && !above_g0
            && let Some(f) = feature.as_object_mut()
        {
            f.insert("sampled_sections".into(), Value::Bool(true));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    #[test]
    fn saved_surface_lofts_through_a_bodys_edges_keep_their_sampled_sections() {
        let edge = json!({"body": "Box", "edges": [[0, 0, 0]]});
        let flat = json!({"sketch": 1, "curves": ["l1"]});
        let mut v = json!({"features": [
            {"id": 10, "type": "surface_loft", "sections": [edge, flat]},
            {"id": 11, "type": "surface_loft", "sections": [flat, edge], "continuity": ["g0", "G0"], "sampled_sections": false},
            // Above g0 it is still the blend; sketch sections are the step before's.
            {"id": 12, "type": "surface_loft", "sections": [edge, flat], "continuity": ["g1", "g0"]},
            {"id": 13, "type": "surface_loft", "sections": [flat, flat]},
            {"id": 14, "type": "loft", "sections": [edge, flat]},
            {"id": 15, "type": "surface_loft"}
        ]});
        super::step(&mut v).unwrap();
        let marked: Vec<u64> = v["features"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|f| f["sampled_sections"] == Value::Bool(true))
            .map(|f| f["id"].as_u64().unwrap())
            .collect();
        assert_eq!(marked, [10, 11]);
        let once = v.clone();
        super::step(&mut v).unwrap();
        assert_eq!(v, once, "running the step again changes nothing");
        let too_many = vec![json!({"id": 1, "type": "box"}); crate::document::MAX_FEATURES + 1];
        assert!(super::step(&mut json!({"features": too_many})).is_err());
    }
}
