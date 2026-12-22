//! A Pattern of features that copies a Combine and skips a copy stores its copies' names by their
//! places in the pattern, a skipped copy's place left empty, as a pattern without a Combine does
//! (#31067). Older builds stored such a pattern's names one after another but read them by place,
//! so each rebuild gave the copies other names. This step marks those patterns
//! `pattern_names_in_order`: their names are read one after another, so the copies keep the names
//! they were saved with, and the session then stores them by place and clears the mark. Where the
//! Combine's target is not copied, older builds stored the names by place already, with an empty
//! one for a skipped copy: a pattern with an empty name is left as it is. The last
//! release warns about the newer format number, opens the design and reads the names by place: a
//! rebuild there can rename the copies, as it does with its own designs.
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

/// Whether the pattern `id` or a pattern it copies has a skip, and whether one copies a Combine
/// that changes its target.
fn skips_and_combines(kinds: &BTreeMap<u64, &Value>, id: u64) -> (bool, bool) {
    let (mut skips, mut combines) = (false, false);
    let (mut stack, mut seen) = (vec![id], BTreeSet::new());
    while let Some(id) = stack.pop() {
        let Some(f) = kinds.get(&id).filter(|_| seen.insert(id)) else { continue };
        let kind = f.get("type").and_then(Value::as_str);
        combines |= kind == Some("combine") && f.get("operation").and_then(Value::as_str) != Some("new_body");
        if kind == Some("pattern") {
            let skipped = |key: &str| f.pointer(&format!("/pattern/{key}")).and_then(Value::as_array).is_some_and(|s| !s.is_empty());
            skips |= skipped("skip") || skipped("skip_members");
            stack.extend(f.get("features").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_u64));
        }
    }
    (skips, combines)
}

pub fn step(v: &mut Value) -> crate::Result<()> {
    let Some(Value::Array(features)) = v.get("features") else { return Ok(()) };
    let kinds: BTreeMap<u64, &Value> = features.iter().filter_map(|f| Some((f.get("id")?.as_u64()?, f))).collect();
    let filled = |f: &Value, key: &str| f.get(key).and_then(Value::as_array).is_some_and(|a| !a.is_empty());
    let by_place = |f: &Value| {
        let names = f.get("body_names").and_then(Value::as_array);
        names.is_some_and(|names| names.iter().any(|name| name.as_str().is_some_and(|name| name.trim().is_empty())))
    };
    let marked: Vec<bool> = features
        .iter()
        .map(|f| {
            f.get("type").and_then(Value::as_str) == Some("pattern")
                && !filled(f, "bodies")
                && filled(f, "body_names")
                && !by_place(f)
                && f.get("join").and_then(Value::as_bool) != Some(true)
                && f.get("id").and_then(Value::as_u64).is_some_and(|id| skips_and_combines(&kinds, id) == (true, true))
        })
        .collect();
    let Some(Value::Array(features)) = v.get_mut("features") else { return Ok(()) };
    for (feature, _) in features.iter_mut().zip(marked).filter(|(_, marked)| *marked) {
        if let Value::Object(o) = feature {
            o.insert("pattern_names_in_order".into(), Value::Bool(true));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    #[test]
    fn saved_patterns_of_a_combine_with_a_skip_keep_reading_their_names_in_order() {
        let skip = json!({"type": "rectangular", "skip": [[[0, 1, 0]]]});
        let pattern = |id: u64, features: &[u64], kind: &serde_json::Value| json!({"type": "pattern", "id": id, "features": features, "pattern": kind, "body_names": ["Plate (2)"]});
        let mut joined = pattern(7, &[1, 2], &skip);
        joined["join"] = json!(true);
        let mut unnamed = pattern(8, &[1, 2], &skip);
        unnamed["body_names"] = json!([]);
        let mut by_place = pattern(12, &[1, 2], &skip);
        by_place["body_names"] = json!(["", "Peg (2)", "Peg (3)"]);
        let mut v = json!({"features": [
            {"type": "box", "id": 1, "body_names": ["Plate"]},
            {"type": "combine", "id": 2, "operation": "cut"},
            {"type": "combine", "id": 3, "operation": "new_body"},
            pattern(4, &[1, 2], &skip),
            pattern(5, &[1, 2], &json!({"type": "rectangular"})),
            pattern(6, &[1, 3], &skip),
            joined,
            unnamed,
            pattern(9, &[1], &skip),
            pattern(10, &[5], &skip),
            pattern(11, &[11, 1, 2], &json!({"type": "rectangular", "skip_members": [[[[0, 1, 0]], 1, {"type": "single"}]]})),
            by_place,
        ]});
        super::step(&mut v).unwrap();
        let marked: Vec<u64> = v["features"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|f| f["pattern_names_in_order"] == json!(true))
            .map(|f| f["id"].as_u64().unwrap())
            .collect();
        assert_eq!(marked, [4, 10, 11]);
        let mut empty = json!({"name": "Untitled"});
        super::step(&mut empty).unwrap();
        assert_eq!(empty, json!({"name": "Untitled"}));
    }
}
