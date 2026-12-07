//! An edge weld's cap is as wide as its `w` size when it saves one (T344); without `w` it spans
//! the whole stack. Older builds never read an edge weld's `w`, but the weld panel saved one on
//! every edge weld it made (its hidden 6 mm default), so this step drops `w` from the edge welds
//! of a design saved before this change: they keep spanning their stacks. The last release reads
//! a design with this change as before (it ignores an edge weld's `w`) and warns about the newer
//! format.
use serde_json::Value;

pub fn step(v: &mut Value) -> crate::Result<()> {
    for weld in v.get_mut("welds").and_then(Value::as_array_mut).into_iter().flatten() {
        let Some(settings) = weld.get_mut("settings") else { continue };
        if settings.get("weld_type").and_then(Value::as_str) != Some("edge") {
            continue;
        }
        if let Some(size) = settings.get_mut("size").and_then(Value::as_object_mut) {
            size.remove("w");
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    #[test]
    fn older_edge_welds_lose_the_hidden_width_and_span_their_stacks() {
        let mut v = json!({"welds": [
            {"id": 1, "settings": {"weld_type": "edge", "size": {"w": 6.0, "h": 1.0}}},
            {"id": 2, "settings": {"weld_type": "seam", "size": {"w": 6.0}}},
            {"id": 3, "settings": {"weld_type": "surfacing", "size": {"t": 2.0, "w": 6.0}}},
            {"id": 4, "settings": {"weld_type": "edge"}}
        ]});
        super::step(&mut v).unwrap();
        let sizes: Vec<_> = v["welds"].as_array().unwrap().iter().map(|w| w["settings"].get("size").cloned()).collect();
        assert_eq!(sizes, [Some(json!({"h": 1.0})), Some(json!({"w": 6.0})), Some(json!({"t": 2.0, "w": 6.0})), None]);
        let once = v.clone();
        super::step(&mut v).unwrap();
        assert_eq!(v, once);
        let mut empty = json!({"name": "Untitled"});
        super::step(&mut empty).unwrap();
        assert_eq!(empty, json!({"name": "Untitled"}));
    }
}
