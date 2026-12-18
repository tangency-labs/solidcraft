//! A Contour Flange puts its curves in chain order by how their ends pair up, so the chain, and
//! with it the side the sheet's material is on, no longer turns on the order the curves were
//! picked in or on a first curve so short that both its ends join its neighbour (#34077). It
//! walked from the first curve with a free end, and such a curve has none. The feature saves
//! `walk: "free_end"` to keep that walk. An older design has none, and this step gives every
//! `sheet_contour` in it `walk: "free_end"` as it opens, so its sides are as they were; a flange
//! made now saves nothing and pairs the ends. The last release warns about the newer format
//! number, opens what it can read and keeps the rest: it walks every chain from a free end.

use serde_json::Value;

pub fn step(v: &mut Value) -> crate::Result<()> {
    for feature in v.get_mut("features").and_then(Value::as_array_mut).into_iter().flatten() {
        if feature.get("type").and_then(Value::as_str) == Some("sheet_contour")
            && let Some(map) = feature.as_object_mut()
        {
            map.entry("walk").or_insert_with(|| Value::String("free_end".into()));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use serde_json::json;

    #[test]
    fn an_older_contour_flange_keeps_its_free_end_walk() {
        let mut v = json!({"features": [
            {"type": "sheet_contour", "sketch": 3},
            {"type": "sheet_contour", "sketch": 4, "walk": "free_end"},
            {"type": "sheet_base", "sketch": 1},
        ]});
        super::step(&mut v).unwrap();
        assert_eq!(v["features"][0]["walk"], "free_end");
        assert_eq!(v["features"][1]["walk"], "free_end");
        assert!(v["features"][2].get("walk").is_none());
    }
}
