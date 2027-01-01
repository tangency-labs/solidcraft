//! A loft's connector is taken on the sketch curve it names. Before, its point was taken at the
//! place of the section nearest it, whichever curve that was on: where a section crosses itself
//! exactly there, that could be another curve, and the walls joined the wrong points (#36244).
//! This step marks every saved connector `nearest`, so a design saved before keeps the shape it
//! was saved with, also through an edit that leaves its connectors and sections as they were. A
//! connector given anew, moved or on other sections has no mark. The last release opens a design
//! with this change with a warning about the newer format and takes every connector at the nearest
//! place, as it always did.
use serde_json::Value;

use crate::DocError;

pub const EACH_FEATURE: &[&str] = &["connectors"];

pub fn step(v: &mut Value) -> crate::Result<()> {
    let Some(Value::Array(features)) = v.get_mut("features") else {
        return Ok(());
    };
    if features.len() > crate::document::MAX_FEATURES {
        return Err(DocError::Invalid("document too large".into()));
    }
    for f in features.iter_mut().filter_map(Value::as_object_mut) {
        if !matches!(f.get("type").and_then(Value::as_str), Some("loft" | "surface_loft")) {
            continue;
        }
        let Some(Value::Array(connectors)) = f.get_mut("connectors") else { continue };
        for c in connectors.iter_mut().filter_map(Value::as_object_mut) {
            // A connector that says already how it is taken keeps it.
            if c.get("nearest").is_none_or(Value::is_null) {
                c.insert("nearest".into(), Value::Bool(true));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    /// Saved connectors of lofts and surface lofts are marked, whatever else is in the list; one
    /// that already says, other features and lofts without connectors are left as they are.
    #[test]
    fn saved_loft_connectors_are_taken_at_the_nearest_place() {
        let points = json!([{"curve": "w1", "at": 0.5}, {"curve": "w2", "at": 1.0}]);
        let mut v = json!({"features": [
            {"id": 1, "type": "loft", "connectors": [{"points": points}, {"points": points, "nearest": false}, 7]},
            {"id": 2, "type": "surface_loft", "connectors": [{"points": points}]},
            {"id": 3, "type": "loft"},
            {"id": 4, "type": "sweep", "connectors": [{"points": points}]},
            7
        ]});
        super::step(&mut v).unwrap();
        let said = |f: usize, c: usize| v["features"][f]["connectors"][c]["nearest"].clone();
        assert_eq!([said(0, 0), said(0, 1), said(1, 0), said(3, 0)], [json!(true), json!(false), json!(true), Value::Null]);
        assert!(v["features"][2].get("connectors").is_none());
        let once = v.clone();
        super::step(&mut v).unwrap();
        assert_eq!(v, once, "a second run changes nothing");
        super::step(&mut json!({})).unwrap();
    }
}
