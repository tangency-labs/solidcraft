//! A Hole with a modelled parallel thread is drilled at the size the thread sets its wall to,
//! not drilled at its `diameter` and then moved there, so a second such hole across the first
//! one is threaded too (#28931). The thread is planned on the wall at that size, which meets a
//! drill point a little lower than the drilled wall when it is narrower, higher when it is
//! wider. The step marks every modelled tapped Hole of an older design `drilled_then_sized`,
//! which keeps the drill and the move, so the design rebuilds the solid it had; its edits keep
//! it. A Hole made now has no mark. The last release warns about the newer format, opens the
//! design and drills and moves every such hole as it always did; it does not know the field.
use serde_json::Value;

pub fn step(v: &mut Value) -> crate::Result<()> {
    let Some(Value::Array(features)) = v.get_mut("features") else {
        return Ok(());
    };
    for f in features.iter_mut().filter_map(Value::as_object_mut) {
        let tapped = f.get("thread").and_then(Value::as_str).is_some();
        if f.get("type").and_then(Value::as_str) == Some("hole") && tapped && f.get("modeled").and_then(Value::as_bool) == Some(true) {
            f.insert("drilled_then_sized".into(), Value::Bool(true));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    /// The step marks a modelled tapped Hole and nothing else.
    #[test]
    fn only_an_older_designs_modelled_tapped_holes_keep_their_drill() {
        let mut v = json!({"features": [
            {"type": "hole", "thread": "M8", "modeled": true},
            {"type": "hole", "thread": "M8"},
            {"type": "hole", "diameter": "8", "modeled": true},
            {"type": "thread", "designation": "M8", "modeled": true}
        ]});
        super::step(&mut v).unwrap();
        let marked: Vec<bool> = v["features"].as_array().unwrap().iter().map(|f| f.get("drilled_then_sized") == Some(&json!(true))).collect();
        assert_eq!(marked, [true, false, false, false]);
        let mut empty = json!({"name": "Untitled"});
        super::step(&mut empty).unwrap();
        assert_eq!(empty, json!({"name": "Untitled"}));
    }
}
