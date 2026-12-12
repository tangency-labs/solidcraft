//! A Fillet saved with `fit: keep_edge` and no `overflow` reads as `overflow: keep_edges`.
//! Formats 75 to 78 wrote `keep_edge` for a concave round taller than the wall it rises on that
//! ends on the wall's top edge, tangent to the floor only. Format 79 reads `keep_edge` as the
//! exact fit, and `keep_edges` now builds that round: a fillet without `overflow` reads as
//! `roll_past` (`format/v89/fillet-overflow.rs`), which carries such a wall on and grows its top
//! to meet the round (#27370). A fillet that states its `overflow` keeps it. Saved again, the
//! fillet has no `fit` and states `overflow: keep_edges`. The last release warns about the newer
//! format and opens what it can read: its round past such a wall ends on the wall's top edge,
//! whatever the fillet's `overflow`.
use serde_json::Value;

pub fn step(v: &mut Value) -> crate::Result<()> {
    for feature in v.get_mut("features").and_then(Value::as_array_mut).into_iter().flatten() {
        let keeps_the_edge = feature.get("type").and_then(Value::as_str) == Some("fillet")
            && feature.get("fit").and_then(Value::as_str) == Some("keep_edge")
            && feature.get("overflow").is_none();
        if keeps_the_edge && let Some(fillet) = feature.as_object_mut() {
            fillet.insert("overflow".into(), Value::from("keep_edges"));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    #[test]
    fn a_keep_edge_fillet_without_overflow_keeps_its_edges() {
        let mut v = json!({"features": [
            {"type": "fillet", "edges": [[1, 0, 0]], "radius": "2", "fit": "keep_edge"},
            {"type": "fillet", "edges": [[1, 0, 0]], "radius": "2", "fit": "keep_edge", "overflow": "roll_past"},
            {"type": "fillet", "edges": [[1, 0, 0]], "radius": "2"},
            {"type": "fillet", "edges": [[1, 0, 0]], "radius": "2", "fit": "reduce"},
            {"type": "chamfer", "edges": [[1, 0, 0]], "distance": "1", "fit": "keep_edge"}
        ]});
        super::step(&mut v).unwrap();
        let overflows: Vec<_> = v["features"].as_array().unwrap().iter().map(|f| f.get("overflow").cloned()).collect();
        assert_eq!(overflows, [Some(json!("keep_edges")), Some(json!("roll_past")), None, None, None]);
        let once = v.clone();
        super::step(&mut v).unwrap();
        assert_eq!(v, once);
        let mut empty = json!({"name": "Untitled"});
        super::step(&mut empty).unwrap();
        assert_eq!(empty, json!({"name": "Untitled"}));
    }
}
