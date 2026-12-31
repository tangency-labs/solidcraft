//! `first_box_picks` holds the ids of features saved before a face feature with no body named
//! took, of bodies whose boxes hold its pick, the one whose surface the pick is on. Those features
//! keep taking the first of them, as they were made (#31751); features added since take the body
//! picked. Only features that pick something (or copy features) and name no body are listed: the
//! rest of an older design is unchanged. The last release opens a design saved by this build with
//! a warning about its newer format number and keeps the list.

use serde_json::{Value, json};

/// The saved fields a feature places itself on a body by, or copies features that do.
const PICKS: [&str; 6] = ["faces", "face", "edges", "position", "points", "features"];

pub fn step(v: &mut Value) -> crate::Result<()> {
    let unnamed = |f: &&Value| f.get("body").is_none_or(Value::is_null) && PICKS.iter().any(|k| f.get(k).is_some_and(|v| !v.is_null()));
    let features = v.get("features").and_then(Value::as_array).into_iter().flatten();
    let ids: Vec<u64> = features.filter(unnamed).filter_map(|f| f.get("id").and_then(Value::as_u64)).collect();
    if let Some(design) = v.as_object_mut().filter(|_| !ids.is_empty()) {
        design.insert("first_box_picks".into(), json!(ids));
    }
    Ok(())
}
