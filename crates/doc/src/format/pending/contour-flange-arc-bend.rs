//! A Contour Flange arc between two lines it runs on into is a bend of its own radius (#34077),
//! where it was a roll, laid flat at a K-factor of 0.5 whatever the rule's and listed in the roll
//! table. The feature saves `arcs: "roll"` to keep an arc a roll. An older design has none, and
//! this step gives every `sheet_contour` in it `arcs: "roll"` as it opens, so its flat pattern, its
//! bend table and its face names are as they were; a flange made now saves nothing and builds the
//! bends. The last release warns about the newer format number, opens what it can read and keeps
//! the rest: it builds every arc as a roll.

use serde_json::Value;

pub fn step(v: &mut Value) -> crate::Result<()> {
    for feature in v.get_mut("features").and_then(Value::as_array_mut).into_iter().flatten() {
        if feature.get("type").and_then(Value::as_str) == Some("sheet_contour")
            && let Some(map) = feature.as_object_mut()
        {
            map.entry("arcs").or_insert_with(|| Value::String("roll".into()));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use serde_json::json;

    #[test]
    fn an_older_contour_flange_keeps_its_arcs_as_rolls() {
        let mut v = json!({"features": [
            {"type": "sheet_contour", "sketch": 3},
            {"type": "sheet_contour", "sketch": 4, "arcs": "roll"},
            {"type": "sheet_base", "sketch": 1},
        ]});
        super::step(&mut v).unwrap();
        assert_eq!(v["features"][0]["arcs"], "roll");
        assert_eq!(v["features"][1]["arcs"], "roll");
        assert!(v["features"][2].get("arcs").is_none());
    }
}
