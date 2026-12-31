//! A Fold saved before folds kept the side that stays (format 61 and older), with no fixed point,
//! folds the side it folded when it was saved again (#10606). Those builds kept the larger side
//! of the base itself, and on a flange the side toward the flange's own bend; since then a fold
//! with no side keeps the side with more of the sheet joined to it, so such a design opened with
//! the other side folded and lost what was picked after the fold. This step marks every saved
//! Fold with neither `stays` nor `fixed` `side_as_before`, which decides its side the old way as
//! the design opens; the side is then kept in `stays` and the mark dropped. A Fold a later build
//! saved without a side is one it could not fold either way, and gets the old rule too. The last
//! release opens a design saved by this build with a warning about its newer format number, and
//! reads the side the saved `stays` names.
use serde_json::Value;

pub fn step(v: &mut Value) -> crate::Result<()> {
    let Some(Value::Array(features)) = v.get_mut("features") else {
        return Ok(());
    };
    for feature in features.iter_mut().filter_map(Value::as_object_mut) {
        let set = |key: &str| feature.get(key).is_some_and(|x| !x.is_null());
        if feature.get("type").and_then(Value::as_str) == Some("sheet_fold") && !set("stays") && !set("fixed") {
            feature.insert("side_as_before".into(), Value::Bool(true));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    #[test]
    fn folds_saved_with_no_side_or_fixed_point_keep_the_old_side() {
        let mut v = json!({"features": [
            {"type": "sheet_fold", "a": [14.0, 26.0, 2.0], "b": [14.0, -16.5, 2.0], "angle": "20", "position": "centerline"},
            {"type": "sheet_fold", "a": [0.0, 0.0, 0.0], "b": [1.0, 0.0, 0.0], "angle": "90", "position": "start", "stays": "left"},
            {"type": "sheet_fold", "a": [0.0, 0.0, 0.0], "b": [1.0, 0.0, 0.0], "angle": "90", "position": "start", "fixed": [0.0, 5.0, 0.0]},
            {"type": "sheet_fold", "a": [0.0, 0.0, 0.0], "b": [1.0, 0.0, 0.0], "angle": "90", "position": "start", "fixed": null},
            {"type": "sheet_jog", "a": [0.0, 0.0, 0.0], "b": [1.0, 0.0, 0.0]}
        ]});
        super::step(&mut v).unwrap();
        let marked: Vec<bool> = v["features"].as_array().unwrap().iter().map(|f| f["side_as_before"] == json!(true)).collect();
        assert_eq!(marked, [true, false, false, true, false]);
        let mut empty = json!({"name": "Untitled"});
        super::step(&mut empty).unwrap();
        assert_eq!(empty, json!({"name": "Untitled"}));
    }
}
