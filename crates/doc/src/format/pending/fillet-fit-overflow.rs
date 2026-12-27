//! A constant fillet honours `overflow` with Reduce and Taper too. Older designs rolled past
//! the far edge for both fits even when they saved `keep_edges`, so they open with `roll_past`.
//! The last release warns about the newer format, keeps the saved choice and still rolls past
//! for those fits.
use serde_json::Value;

pub const EACH_FEATURE: &[&str] = &["fillet"];

pub fn step(v: &mut Value) -> crate::Result<()> {
    let Some(Value::Array(features)) = v.get_mut("features") else { return Ok(()) };
    for f in features.iter_mut().filter_map(Value::as_object_mut) {
        if f.get("type").and_then(Value::as_str) == Some("fillet")
            && matches!(f.get("fit").and_then(Value::as_str), Some("reduce" | "taper"))
            && f.get("overflow").is_none_or(|o| o == "keep_edges")
        {
            f.insert("overflow".into(), Value::from("roll_past"));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    #[test]
    fn only_older_reduce_and_taper_fillets_change_to_roll_past() {
        let mut v = json!({"features": [
            {"type": "fillet", "fit": "reduce", "overflow": "keep_edges"},
            {"type": "fillet", "fit": "taper", "overflow": "keep_edges"},
            {"type": "fillet", "fit": "reduce"},
            {"type": "fillet", "fit": "taper", "overflow": "roll_past"},
            {"type": "fillet", "fit": "exact", "overflow": "keep_edges"},
            {"type": "fillet", "overflow": "keep_edges"},
            {"type": "chamfer", "overflow": "keep_edges"}
        ]});
        let mut expected = v.clone();
        for i in 0..3 {
            expected["features"][i]["overflow"] = json!("roll_past");
        }
        super::step(&mut v).unwrap();
        assert_eq!(v, expected);
    }
}
