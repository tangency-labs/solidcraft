//! Save a resistance seam's nugget (T353): `spot_look` now also sets a seam weld's look (`ball`
//! the nugget alone, `marks_ball` the marks and the nugget), and `nugget_depth` is the fraction of
//! each sheet the nugget reaches into. Older builds drew a seam's marks whatever its `spot_look`,
//! and `weld.create` could save `ball` or `marks_ball` on a seam, so this step sets those seams'
//! look to `marks`: a design saved before shows its seams as it did. Spot welds keep their look.
//! The last release refuses `nugget_depth` as an unknown field; it warns about the newer format
//! and keeps the weld data it cannot read when saving.
use serde_json::Value;

use crate::DocError;

pub fn step(v: &mut Value) -> crate::Result<()> {
    let Some(Value::Array(welds)) = v.get_mut("welds") else {
        return Ok(());
    };
    if welds.len() > crate::weld::MAX_WELDS {
        return Err(DocError::Invalid("too many welds".into()));
    }
    for settings in welds.iter_mut().filter_map(|w| w.get_mut("settings")) {
        let seam = settings.get("weld_type").and_then(Value::as_str) == Some("seam");
        let nugget = matches!(settings.get("spot_look").and_then(Value::as_str), Some("ball" | "marks_ball"));
        if seam
            && nugget
            && let Some(s) = settings.as_object_mut()
        {
            s.insert("spot_look".into(), Value::String("marks".into()));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    #[test]
    fn saved_seams_keep_their_marks_and_spots_their_look() {
        let mut v = json!({"welds": [
            {"id": 1, "settings": {"weld_type": "seam", "spot_look": "ball"}},
            {"id": 2, "settings": {"weld_type": "seam", "spot_look": "marks_ball"}},
            {"id": 3, "settings": {"weld_type": "seam", "spot_look": "dent"}},
            {"id": 4, "settings": {"weld_type": "spot", "spot_look": "ball"}},
            {"id": 5, "settings": {"weld_type": "spot", "spot_look": "marks_ball"}},
            {"id": 6, "settings": {"weld_type": "seam"}},
            {"id": 7}
        ]});
        super::step(&mut v).unwrap();
        let looks: Vec<&serde_json::Value> = v["welds"].as_array().unwrap().iter().map(|w| &w["settings"]["spot_look"]).collect();
        assert_eq!(looks, [&json!("marks"), &json!("marks"), &json!("dent"), &json!("ball"), &json!("marks_ball"), &json!(null), &json!(null)]);
        let once = v.clone();
        super::step(&mut v).unwrap();
        assert_eq!(v, once, "running the step again changes nothing");
        let mut empty = json!({"name": "Untitled"});
        super::step(&mut empty).unwrap();
        assert_eq!(empty, json!({"name": "Untitled"}));
        let too_many = vec![json!({"id": 1}); crate::weld::MAX_WELDS + 1];
        assert!(super::step(&mut json!({"welds": too_many})).is_err());
    }
}
