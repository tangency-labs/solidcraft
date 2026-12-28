//! Split Face by a closed 3D curve that lies on the faces, with no direction given, is refused
//! where the cut would also run across the faces away from the curve (a curve that goes more than
//! about a quarter turn round a cylinder to each side). A split by a sketch saved before this
//! change with no direction gets `cuts_off_curve`, so it rebuilds with the pieces it was saved
//! with, now with a warning where the cut leaves the curve. The step sees the split alone, so
//! `Document::from_json` takes the field off again where the sketch's planar curves split. The last
//! release opens a design with this change with a warning about the newer format: it makes such a
//! cut without a word, as it always did, and keeps the field it cannot read.
use serde_json::Value;

/// Each feature by itself; one it changes has this word (see `README.md`).
pub const EACH_FEATURE: &[&str] = &["split_face"];

pub fn step(v: &mut Value) -> crate::Result<()> {
    for feature in v.get_mut("features").and_then(Value::as_array_mut).into_iter().flatten() {
        let given = |k: &str| feature.get(k).is_some_and(|x| !x.is_null());
        if feature.get("type").and_then(Value::as_str) != Some("split_face") || !given("sketch") || given("direction") {
            continue;
        }
        if let Some(f) = feature.as_object_mut() {
            f.insert("cuts_off_curve".into(), Value::Bool(true));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    #[test]
    fn older_splits_by_a_sketch_with_no_direction_keep_a_cut_off_the_curve() {
        let mut v = json!({"features": [
            {"type": "split_face", "faces": [[0, 0, 10]], "plane": {"origin": "XY"}, "sketch": 2, "wires": ["w1"]},
            {"type": "split_face", "faces": [[0, 0, 10]], "plane": {"origin": "XY"}, "sketch": 2, "direction": [0, 0, 1]},
            {"type": "split_face", "faces": [[0, 0, 10]], "plane": {"origin": "XY"}},
            {"type": "split_body", "body": "Body1", "sketch": 2}
        ]});
        super::step(&mut v).unwrap();
        let kept: Vec<_> = v["features"].as_array().unwrap().iter().map(|f| f.get("cuts_off_curve").cloned()).collect();
        assert_eq!(kept, [Some(json!(true)), None, None, None]);
        let once = v.clone();
        super::step(&mut v).unwrap();
        assert_eq!(v, once, "running the step again changes nothing");
    }
}
