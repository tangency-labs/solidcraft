//! A sheet metal feature that names no body works on the one sheet its pick lies on, or lies
//! nearest to, and is refused where that is not one sheet (#24409). Before, it took a sheet by the
//! order they were made in: Perforate the newest, Unfold and Refold the last, a flange, a hem, a
//! path flange, a fold and a jog the first with an edge or a face near the pick. This step marks
//! every such feature of an older design (`sheet_by_order`), which takes its sheet that way until
//! the design opens; the feature then names its body where its pick alone would not find it, and
//! the mark goes. The last release warns about the newer format number and reads the named body.
use serde_json::Value;

/// The features that work on one sheet and may leave its body out. A tab, a bead and a corner join
/// may too, and were refused already where two sheets would take them.
const ON_ONE_SHEET: [&str; 7] = ["sheet_flange", "sheet_hem", "sheet_path", "sheet_fold", "sheet_jog", "sheet_perforate", "sheet_unfold"];

/// Each feature is marked by itself, so a large design is upgraded without holding it whole.
pub const EACH_FEATURE: &[&str] = &ON_ONE_SHEET;

pub fn step(v: &mut Value) -> crate::Result<()> {
    for feature in v.get_mut("features").and_then(Value::as_array_mut).into_iter().flatten().filter_map(Value::as_object_mut) {
        let named = feature.get("body").is_some_and(|b| !b.is_null());
        if !named && feature.get("type").and_then(Value::as_str).is_some_and(|t| ON_ONE_SHEET.contains(&t)) {
            feature.insert("sheet_by_order".into(), Value::Bool(true));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    #[test]
    fn sheet_features_saved_with_no_body_are_marked() {
        let mut v = json!({"features": [
            {"type": "sheet_perforate", "diameter": "3", "pitch": "6"},
            {"type": "sheet_perforate", "diameter": "3", "pitch": "6", "body": "Lid"},
            {"type": "sheet_unfold", "body": null},
            {"type": "sheet_bead", "sketch": 1, "curves": ["l1"]},
            {"type": "box", "corner": [0, 0, 0], "length": 1, "width": 1, "height": 1}
        ]});
        super::step(&mut v).unwrap();
        let marked: Vec<bool> = v["features"].as_array().unwrap().iter().map(|f| f["sheet_by_order"] == json!(true)).collect();
        assert_eq!(marked, [true, false, true, false, false]);
        let mut empty = json!({"name": "Untitled"});
        super::step(&mut empty).unwrap();
        assert_eq!(empty, json!({"name": "Untitled"}));
    }
}
