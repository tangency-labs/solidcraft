//! A pick that names no body takes the body it lies on also when it misses that body's box by a
//! rounding error (#37153). Until then a body whose box holds the pick was taken instead, such as a
//! larger copy around it. This step marks the features saved before (`exact_box_pick`), and they
//! keep the body they were made on; features added since, or picked again, take the body picked.
//! Only features that pick something and name no body are marked; copies of a marked feature are
//! made on the body it was made on, in a new pattern or mirror too. The last
//! release warns about the newer format number, opens the design, and saves the mark back as it came.
use serde_json::Value;

/// The saved fields a feature places itself on a body by.
const PICKS: [&str; 5] = ["faces", "face", "edges", "position", "points"];

/// Each feature by itself; one it changes has one of these words (see `README.md`).
pub const EACH_FEATURE: &[&str] = &["\"faces\"", "\"face\"", "\"edges\"", "\"position\"", "\"points\""];

pub fn step(v: &mut Value) -> crate::Result<()> {
    for feature in v.get_mut("features").and_then(Value::as_array_mut).into_iter().flatten() {
        let picks = PICKS.iter().any(|k| feature.get(k).is_some_and(|v| !v.is_null()));
        if picks
            && feature.get("body").is_none_or(Value::is_null)
            && let Some(o) = feature.as_object_mut()
        {
            o.insert("exact_box_pick".into(), Value::Bool(true));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    #[test]
    fn older_picks_with_no_body_are_marked_once() {
        let mut v = json!({"features": [
            {"type": "offset_face", "faces": [[1, 2, 3]]},
            {"type": "shell", "body": null, "faces": [[1, 2, 3]]},
            {"type": "offset_face", "body": "Part", "faces": [[1, 2, 3]]},
            {"type": "box", "corner": [0, 0, 0], "length": 1, "width": 1, "height": 1}
        ]});
        super::step(&mut v).unwrap();
        let marked: Vec<bool> = v["features"].as_array().unwrap().iter().map(|f| f.get("exact_box_pick").is_some()).collect();
        assert_eq!(marked, [true, true, false, false]);
        let once = v.clone();
        super::step(&mut v).unwrap();
        assert_eq!(v, once);
    }
}
