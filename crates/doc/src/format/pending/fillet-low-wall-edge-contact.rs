//! A Fillet's `overflow` can be `roll_past_keep_wall_edges`: it rolls past as `roll_past` does,
//! but a concave round past a wall lower than its contact line ends on the wall's top edge,
//! tangent to the floor only (the edge-contact round). `roll_past` now carries such a wall on and
//! grows its top to meet the round (#27370); every earlier release built the edge-contact round
//! there, whatever the fillet's `overflow`. So a fillet saved before this change that reads as
//! `roll_past` (stated, or with no `overflow`, `format/v89/fillet-overflow.rs`) gets
//! `roll_past_keep_wall_edges` and rebuilds as it was saved; `keep_edges` builds the edge-contact
//! round already and stays. A fillet with `fit: keep_edge` and no `overflow` (formats 75 to 78)
//! gets `roll_past_keep_wall_edges` too: those releases built it with the edge-contact round past
//! a low wall, as `keep_edges` does, but rolled past a short face beside a convex edge, as
//! `roll_past` does (0.55.0 saved a 40 x 30 x 10 box's top edge rounded r 15 at the roll-past
//! 10,125.1038 mm3, and 0.69.0 opens it the same); only `roll_past_keep_wall_edges` builds both.
//! The last release warns
//! about the newer format and opens what it can read: it can't read a fillet with
//! `roll_past_keep_wall_edges`, keeps it on the timeline as a feature that reports an error,
//! builds the part without it, and saving keeps it.
use serde_json::Value;

pub const EACH_FEATURE: &[&str] = &["fillet"];

pub fn step(v: &mut Value) -> crate::Result<()> {
    for feature in v.get_mut("features").and_then(Value::as_array_mut).into_iter().flatten() {
        if feature.get("type").and_then(Value::as_str) != Some("fillet") {
            continue;
        }
        let overflow = match feature.get("overflow").map(Value::as_str) {
            None | Some(Some("roll_past")) => "roll_past_keep_wall_edges",
            _ => continue,
        };
        if let Some(fillet) = feature.as_object_mut() {
            fillet.insert("overflow".into(), Value::from(overflow));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    #[test]
    fn fillets_rolling_past_keep_their_walls_top_edges_and_keep_edge_fillets_roll_past_too() {
        let mut v = json!({"features": [
            {"type": "fillet", "edges": [[1, 0, 0]], "radius": "2", "fit": "keep_edge"},
            {"type": "fillet", "edges": [[1, 0, 0]], "radius": "2", "fit": "keep_edge", "overflow": "roll_past"},
            {"type": "fillet", "edges": [[1, 0, 0]], "radius": "2"},
            {"type": "fillet", "edges": [[1, 0, 0]], "radius": "2", "overflow": "roll_past"},
            {"type": "fillet", "edges": [[1, 0, 0]], "radius": "2", "overflow": "keep_edges"},
            {"type": "fillet", "edges": [[1, 0, 0]], "radius": "2", "fit": "reduce"},
            {"type": "fillet", "edges": [[1, 0, 0]], "radius": "2", "fit": "taper", "overflow": "keep_edges"},
            {"type": "chamfer", "edges": [[1, 0, 0]], "distance": "1", "fit": "keep_edge"}
        ]});
        super::step(&mut v).unwrap();
        let overflows: Vec<_> = v["features"].as_array().unwrap().iter().map(|f| f.get("overflow").cloned()).collect();
        let legacy = Some(json!("roll_past_keep_wall_edges"));
        let keep = Some(json!("keep_edges"));
        assert_eq!(overflows, [legacy.clone(), legacy.clone(), legacy.clone(), legacy.clone(), keep.clone(), legacy, keep, None]);
        let once = v.clone();
        super::step(&mut v).unwrap();
        assert_eq!(v, once);
        let mut empty = json!({"name": "Untitled"});
        super::step(&mut empty).unwrap();
        assert_eq!(empty, json!({"name": "Untitled"}));
    }
}
