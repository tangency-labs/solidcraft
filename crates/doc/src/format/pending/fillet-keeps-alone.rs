//! A Fillet with `overflow: keep_edges` saves `keeps_alone: true` where it is from before a round of
//! several edges could keep the far edge of a face it is wider than (scx PF7336, behaviour decision
//! 214): it keeps such an edge only where the blend is of one edge, as it was built. This step sets it on
//! every such fillet of an older design, so none changes shape. A new fillet, and one whose
//! `overflow` someone sets, saves nothing and keeps the edge whatever else is picked. The last release
//! warns about the newer format number, opens what it can read and keeps the rest: it ignores
//! `keeps_alone` and builds every fillet by the older rule.
use serde_json::Value;

pub const EACH_FEATURE: &[&str] = &["keep_edges"];

pub fn step(v: &mut Value) -> crate::Result<()> {
    for feature in v.get_mut("features").and_then(Value::as_array_mut).into_iter().flatten() {
        if feature.get("type").and_then(Value::as_str) != Some("fillet") {
            continue;
        }
        if feature.get("overflow").and_then(Value::as_str) == Some("keep_edges")
            && let Some(fields) = feature.as_object_mut()
        {
            fields.insert("keeps_alone".into(), Value::Bool(true));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    #[test]
    fn only_older_fillets_that_keep_edges_are_marked() {
        let mut v = json!({"features": [
            {"type": "fillet", "edges": [[1, 0, 0]], "radius": "2", "overflow": "keep_edges"},
            {"type": "fillet", "edges": [[1, 0, 0]], "radius": "2", "overflow": "roll_past"},
            {"type": "fillet", "edges": [[1, 0, 0]], "radius": "2"},
            {"type": "chamfer", "edges": [[1, 0, 0]], "distance": "1", "overflow": "keep_edges"},
            {"type": "surface_fair", "keep_edges": true}
        ]});
        super::step(&mut v).unwrap();
        let marked: Vec<_> = v["features"].as_array().unwrap().iter().map(|f| f.get("keeps_alone").cloned()).collect();
        assert_eq!(marked, [Some(json!(true)), None, None, None, None]);
        let once = v.clone();
        super::step(&mut v).unwrap();
        assert_eq!(v, once);
        let mut empty = json!({"name": "Untitled"});
        super::step(&mut empty).unwrap();
        assert_eq!(empty, json!({"name": "Untitled"}));
    }
}
