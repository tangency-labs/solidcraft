//! A join that keeps touching bodies apart saves the names given to the pieces it splits off in
//! the feature's own `split_names`, apart from its `body_names`. Release 0.62.0 kept those names
//! in the join's `body_names` (#30840), so this step copies a join's `body_names` into its
//! `split_names` when a design saved before this change has them: a piece renamed there keeps its
//! name, and what refers to it by that name still finds it. That is every join (`operation:
//! join`, touching bodies kept apart) but a body Pattern, whose `body_names` name its copies and
//! never its pieces. Its `body_names` stay as they were. A primitive saved before 0.62.0 that
//! made a body of its own before it was turned into a join may keep that body's name there; its
//! piece takes it, as 0.62.0 gave it. A join with no `body_names` names its pieces after their
//! targets (`A (1)`), as before. The last release warns about the newer format, opens the design
//! and names those pieces after their targets.
//!
//! The model cache keeps, per join, the names of the pieces it split off (`split_off`), so a
//! rename after the design opens finds the join that names a piece. A cache without it is read
//! as before; the last release ignores it.
use serde_json::Value;

pub fn step(v: &mut Value) -> crate::Result<()> {
    for feature in v.get_mut("features").and_then(Value::as_array_mut).into_iter().flatten() {
        let joins = feature.get("operation").and_then(Value::as_str) == Some("join")
            && feature.get("touching").and_then(Value::as_str).is_none_or(|t| t == "separate")
            && feature.get("type").and_then(Value::as_str) != Some("pattern");
        let unnamed = feature.get("split_names").and_then(Value::as_array).is_none_or(Vec::is_empty);
        let Some(names) = feature.get("body_names").filter(|n| n.as_array().is_some_and(|n| !n.is_empty())).cloned() else { continue };
        if let Some(feature) = feature.as_object_mut().filter(|_| joins && unnamed) {
            feature.insert("split_names".into(), names);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    #[test]
    fn a_joins_piece_names_saved_by_0_62_0_become_its_split_names() {
        let mut v = json!({"features": [
            {"type": "box", "operation": "new_body", "body_names": ["A"]},
            {"type": "box", "operation": "join", "body_names": ["Stopper"]},
            {"type": "combine", "operation": "join", "touching": "separate", "body_names": ["Lug", "Ear"]},
            {"type": "box", "operation": "join", "touching": "one_body", "body_names": ["Tool"]},
            {"type": "pattern", "operation": "join", "body_names": ["Copy"]},
            {"type": "box", "operation": "cut", "body_names": ["Piece"]},
            {"type": "box", "operation": "join"},
            {"type": "box", "operation": "join", "body_names": ["Old"], "split_names": ["New"]}
        ]});
        super::step(&mut v).unwrap();
        let split: Vec<_> = v["features"].as_array().unwrap().iter().map(|f| f.get("split_names").cloned()).collect();
        assert_eq!(split, [None, Some(json!(["Stopper"])), Some(json!(["Lug", "Ear"])), None, None, None, None, Some(json!(["New"]))]);
        // the names stay where 0.62.0 kept them too
        assert_eq!(v["features"][1]["body_names"], json!(["Stopper"]));
        let once = v.clone();
        super::step(&mut v).unwrap();
        assert_eq!(v, once);
        let mut empty = json!({"name": "Untitled"});
        super::step(&mut empty).unwrap();
        assert_eq!(empty, json!({"name": "Untitled"}));
    }
}
