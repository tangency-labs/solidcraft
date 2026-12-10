//! A Hole's modelled tapped thread is cut with continuous flanks, as a Thread feature's is: each
//! flank is one face along the thread, not one per half turn. A Hole saves `half_turn_flanks`
//! only when it is true: the step marks every modelled tapped Hole of an older design, so it keeps
//! the faces it was made with (the faces later features named) and its edits keep them. A Hole
//! made now has no mark. The last release warns about the newer format, opens the design and cuts
//! the tapped thread with half-turn faces as it always did; it does not know the field.
use serde_json::Value;

pub fn step(v: &mut Value) -> crate::Result<()> {
    let Some(Value::Array(features)) = v.get_mut("features") else {
        return Ok(());
    };
    for f in features.iter_mut().filter_map(Value::as_object_mut) {
        let tapped = f.get("thread").and_then(Value::as_str).is_some();
        if f.get("type").and_then(Value::as_str) == Some("hole") && tapped && f.get("modeled").and_then(Value::as_bool) == Some(true) {
            f.insert("half_turn_flanks".into(), Value::Bool(true));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    /// The step marks a modelled tapped Hole and nothing else; a design this build saves names the
    /// change, so the step never runs on it.
    #[test]
    fn only_an_older_designs_modelled_tapped_holes_keep_their_half_turn_flanks() {
        let mut v = json!({"features": [
            {"type": "hole", "thread": "M8", "modeled": true},
            {"type": "hole", "thread": "M8"},
            {"type": "hole", "diameter": "8", "modeled": true},
            {"type": "thread", "designation": "M8", "modeled": true}
        ]});
        super::step(&mut v).unwrap();
        let marked: Vec<bool> = v["features"].as_array().unwrap().iter().map(|f| f.get("half_turn_flanks") == Some(&json!(true))).collect();
        assert_eq!(marked, [true, false, false, false]);
        let mut saved: serde_json::Value = serde_json::from_str(&crate::Document::default().to_json()).unwrap();
        saved["features"] = json!([
            {"id": 1, "name": "Hole1", "type": "hole", "position": [20, 0, 10], "direction": [0, 0, -1], "diameter": "8.5", "thread": "M10", "modeled": true}
        ]);
        saved["next_id"] = json!(2);
        let half_turn = |text: &str| {
            crate::Document::from_json(text).unwrap().features.iter().map(|f| matches!(f.kind, crate::FeatureKind::Hole { half_turn_flanks: true, .. })).collect::<Vec<bool>>()
        };
        assert_eq!(half_turn(&saved.to_string()), [false]);
        // The same design as the last release saved it: no change named.
        saved["format"] = json!(crate::format::format_string(84));
        saved.as_object_mut().unwrap().remove("format_pending");
        assert_eq!(half_turn(&saved.to_string()), [true]);
    }
}
