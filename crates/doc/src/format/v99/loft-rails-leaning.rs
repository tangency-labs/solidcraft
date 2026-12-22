//! A Loft or Surface Loft along three or more guide rails keeps the points the rails guide on them
//! beside every section. Before, where a section was not square to the loft (one drawn in a 3D
//! sketch, or a flat one the loft runs across at a slant), the loft beside it leant off the rails
//! and its walls tilted there. This step marks every saved loft along three or more rails
//! `rails_leaning`, so a design saved before keeps the shape it was saved with, and what refers to
//! its faces and edges still finds them, as #20545's `sampled_ends` does for sampled ends. A new
//! loft has no mark. An edit that leaves its sections, rails, ends and connectors as they were keeps
//! it, one that changes any of them drops it and says so: the loft is then on its rails. The last
//! release opens a design with this change with a warning about the newer format, builds every such
//! loft leaning, as it always did, and keeps the field it cannot read when saving.
use serde_json::Value;

use crate::DocError;

/// Each feature by itself; one it changes has one of these words (see `README.md`).
pub const EACH_FEATURE: &[&str] = &["rails"];

pub fn step(v: &mut Value) -> crate::Result<()> {
    let Some(Value::Array(features)) = v.get_mut("features") else {
        return Ok(());
    };
    if features.len() > crate::document::MAX_FEATURES {
        return Err(DocError::Invalid("document too large".into()));
    }
    for f in features.iter_mut().filter_map(Value::as_object_mut) {
        let loft = matches!(f.get("type").and_then(Value::as_str), Some("loft" | "surface_loft"));
        let many = f.get("rails").and_then(Value::as_array).is_some_and(|r| r.len() > 2);
        // A loft that says already how it is built (a design written with the field) keeps it.
        let said = f.get("rails_leaning").is_some_and(|v| !v.is_null());
        if loft && many && !said {
            f.insert("rails_leaning".into(), Value::Bool(true));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    /// Saved lofts and surface lofts along three or more rails are marked; ones with fewer, other
    /// features and a loft that already says how it is built are left as they are.
    #[test]
    fn saved_lofts_along_three_or_more_rails_keep_leaning() {
        let rail = json!({"sketch": 3, "curves": ["l1"]});
        let mut v = json!({"features": [
            {"id": 1, "type": "loft", "rails": [rail, rail, rail]},
            {"id": 2, "type": "surface_loft", "rails": [rail, rail, rail, rail]},
            {"id": 3, "type": "loft", "rails": [rail, rail]},
            {"id": 4, "type": "surface_loft"},
            {"id": 5, "type": "sweep", "rails": [rail, rail, rail]},
            {"id": 6, "type": "loft", "rails": [rail, rail, rail], "rails_leaning": false},
            7
        ]});
        super::step(&mut v).unwrap();
        let said: Vec<Value> = v["features"].as_array().unwrap().iter().map(|f| f["rails_leaning"].clone()).collect();
        assert_eq!(said, [json!(true), json!(true), Value::Null, Value::Null, Value::Null, json!(false), Value::Null]);
        let once = v.clone();
        super::step(&mut v).unwrap();
        assert_eq!(v, once, "a second run changes nothing");
        super::step(&mut json!({})).unwrap();
    }
}
