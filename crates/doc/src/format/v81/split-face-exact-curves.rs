//! Split Face by a sketch splits along a spline, an ellipse or a conic as its exact shape, one
//! exact edge per span, where it split along the polyline the curve is drawn with (a 4-span spline
//! made 94 straight edges). A split by a sketch saved before this change (each curve on its own,
//! no `loops`, no `wires`) gets `drawn_polylines`, so it rebuilds with the edges it was saved
//! with and what is built on them still finds them; new splits split exactly. The last release
//! opens a design with this change with a warning about the newer format: it splits every curve
//! along its polyline, as it always did, and keeps the field it cannot read.
use serde_json::Value;

pub fn step(v: &mut Value) -> crate::Result<()> {
    for feature in v.get_mut("features").and_then(Value::as_array_mut).into_iter().flatten() {
        if feature.get("type").and_then(Value::as_str) != Some("split_face") || feature.get("sketch").is_none_or(Value::is_null) {
            continue;
        }
        let loops = feature.get("loops").and_then(Value::as_bool).unwrap_or(false);
        let wires = feature.get("wires").and_then(Value::as_array).is_some_and(|w| !w.is_empty());
        if !loops
            && !wires
            && let Some(f) = feature.as_object_mut()
        {
            f.insert("drawn_polylines".into(), Value::Bool(true));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    #[test]
    fn older_sketch_splits_keep_their_drawn_polylines() {
        let mut v = json!({"features": [
            {"type": "split_face", "faces": [[0, 0, 10]], "plane": {"origin": "XY"}, "sketch": 2},
            {"type": "split_face", "faces": [[0, 0, 10]], "plane": {"origin": "XY"}, "sketch": 2, "loops": true},
            {"type": "split_face", "faces": [[0, 0, 10]], "plane": {"origin": "XY"}, "sketch": 2, "wires": ["w1"]},
            {"type": "split_face", "faces": [[0, 0, 10]], "plane": {"origin": "XY"}},
            {"type": "split_body", "body": "Body1", "sketch": 2}
        ]});
        super::step(&mut v).unwrap();
        let kept: Vec<_> = v["features"].as_array().unwrap().iter().map(|f| f.get("drawn_polylines").cloned()).collect();
        assert_eq!(kept, [Some(json!(true)), None, None, None, None]);
        let once = v.clone();
        super::step(&mut v).unwrap();
        assert_eq!(v, once, "running the step again changes nothing");
    }
}
