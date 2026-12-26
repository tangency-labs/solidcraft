//! A Sweep whose guide rails only carry the profile along unchanged keeps the path's exact walls,
//! one for each line or arc. Before, the kernel fitted every railed sweep between sampled
//! stations, so such a sweep had one wall along the whole path, and later steps picked it as one
//! face. This step marks every saved sweep with guide rails `rails_sampled`, so a design saved
//! before keeps the walls it was saved with, and what refers to its faces and edges still finds
//! them. A new sweep has no mark. An edit that leaves what its shape is made from as it was keeps
//! it, one that changes any of it drops it and says so. The last release opens a design with this
//! change with a warning about the newer format, builds every railed sweep sampled, as it always
//! did, and keeps the field it cannot read when saving.
use serde_json::Value;

use crate::DocError;

/// Each feature by itself; one it changes has this word (see `README.md`).
pub const EACH_FEATURE: &[&str] = &["sweep"];

pub fn step(v: &mut Value) -> crate::Result<()> {
    let Some(Value::Array(features)) = v.get_mut("features") else {
        return Ok(());
    };
    if features.len() > crate::document::MAX_FEATURES {
        return Err(DocError::Invalid("document too large".into()));
    }
    for f in features.iter_mut().filter_map(Value::as_object_mut) {
        let sweep = f.get("type").and_then(Value::as_str) == Some("sweep");
        let railed = f.get("rails").and_then(Value::as_array).is_some_and(|r| !r.is_empty());
        // A sweep that says already how it is built (a design written with the field) keeps it.
        let said = f.get("rails_sampled").is_some_and(|v| !v.is_null());
        if sweep && railed && !said {
            f.insert("rails_sampled".into(), Value::Bool(true));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    /// Saved sweeps with guide rails are marked; ones without, other features and a sweep that
    /// already says how it is built are left as they are.
    #[test]
    fn saved_sweeps_with_rails_keep_their_sampled_walls() {
        let rail = json!({"sketch": 3, "curves": ["l1"]});
        let mut v = json!({"features": [
            {"id": 1, "type": "sweep", "rails": [rail]},
            {"id": 2, "type": "sweep", "rails": [rail, rail]},
            {"id": 3, "type": "sweep", "rails": []},
            {"id": 4, "type": "sweep"},
            {"id": 5, "type": "surface_sweep", "rails": [rail]},
            {"id": 6, "type": "sweep", "rails": [rail], "rails_sampled": false},
            7
        ]});
        super::step(&mut v).unwrap();
        let said: Vec<Value> = v["features"].as_array().unwrap().iter().map(|f| f["rails_sampled"].clone()).collect();
        assert_eq!(said, [json!(true), json!(true), Value::Null, Value::Null, Value::Null, json!(false), Value::Null]);
        let once = v.clone();
        super::step(&mut v).unwrap();
        assert_eq!(v, once, "a second run changes nothing");
        super::step(&mut json!({})).unwrap();
    }
}
