//! A fillet's `turn: "auto"` now mitres its rounds where they turn at a sharp side edge, and
//! sweeps a turn only where the mitre does not build (T-4834: rim rounds of a tray or a square
//! tube meet in a mitre at the inside corners too). `turn: "swept"` is what `auto` was: each turn
//! swept where the swept turn builds and mitred where it does not, never refused where the
//! mitre builds. This step saves `swept` on each `auto` fillet of a design saved before this
//! change, so it rebuilds as it did; fillets added later mitre. A fillet saved with `swept`
//! before kept its swept turns only where they all built, and builds the same there. The last
//! release opens a design with this change with a warning about the newer format: it reads
//! `auto` as its swept-where-it-builds turn and `swept` as a turn swept at every corner.
use serde_json::Value;

pub fn step(v: &mut Value) -> crate::Result<()> {
    for feature in v.get_mut("features").and_then(Value::as_array_mut).into_iter().flatten() {
        if feature.get("type").and_then(Value::as_str) != Some("fillet") {
            continue;
        }
        if let Some(turn) = feature.get_mut("turn").filter(|t| t.as_str() == Some("auto")) {
            *turn = Value::from("swept");
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    #[test]
    fn older_auto_fillets_keep_sweeping_where_the_swept_turn_builds() {
        let mut v = json!({"features": [
            {"type": "fillet", "edges": [[1, 0, 0]], "radius": "2", "turn": "auto"},
            {"type": "fillet", "edges": [[1, 0, 0]], "radius": "2"},
            {"type": "fillet", "edges": [[1, 0, 0]], "radius": "2", "turn": "swept"},
            {"type": "fillet", "edges": [[1, 0, 0]], "radius": "2", "turn": "mitre"},
            {"type": "chamfer", "edges": [[1, 0, 0]], "distance": "1", "turn": "auto"}
        ]});
        super::step(&mut v).unwrap();
        let turns: Vec<_> = v["features"].as_array().unwrap().iter().map(|f| f.get("turn").cloned()).collect();
        assert_eq!(turns, [Some(json!("swept")), None, Some(json!("swept")), Some(json!("mitre")), Some(json!("auto"))]);
        let once = v.clone();
        super::step(&mut v).unwrap();
        assert_eq!(v, once);
        let mut empty = json!({"name": "Untitled"});
        super::step(&mut empty).unwrap();
        assert_eq!(empty, json!({"name": "Untitled"}));
    }
}
