//! Two Contour Flange changes (#34077) each save a key that keeps what an older design was built
//! with; an older design has neither, and this one step gives every `sheet_contour` in it both as
//! it opens, so its flat pattern, bend table, face names and sides are as they were. A flange made
//! now saves neither.
//!
//! - `arcs: "roll"`: an arc between two lines it runs on into is a bend of its own radius, where
//!   it was a roll, laid flat at a K-factor of 0.5 whatever the rule's and listed in the roll
//!   table. The key keeps an arc a roll.
//! - `walk: "free_end"`: the curves are put in chain order by how their ends pair up, so the chain,
//!   and with it the side the sheet's material is on, no longer turns on the order the curves were
//!   picked in or on a first curve so short that both its ends join its neighbour. It walked from
//!   the first curve with a free end, and such a curve has none. The key keeps that walk.
//!
//! The last release warns about the newer format number, opens what it can read and keeps the
//! rest: it builds every arc as a roll and walks every chain from a free end.

use serde_json::Value;

pub fn step(v: &mut Value) -> crate::Result<()> {
    for feature in v.get_mut("features").and_then(Value::as_array_mut).into_iter().flatten() {
        if feature.get("type").and_then(Value::as_str) == Some("sheet_contour")
            && let Some(map) = feature.as_object_mut()
        {
            map.entry("arcs").or_insert_with(|| Value::String("roll".into()));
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
    fn an_older_contour_flange_keeps_its_arcs_as_rolls_and_its_free_end_walk() {
        let mut v = json!({"features": [
            {"type": "sheet_contour", "sketch": 3},
            {"type": "sheet_contour", "sketch": 4, "arcs": "roll", "walk": "free_end"},
            {"type": "sheet_base", "sketch": 1},
        ]});
        super::step(&mut v).unwrap();
        for i in 0..2 {
            assert_eq!(v["features"][i]["arcs"], "roll");
            assert_eq!(v["features"][i]["walk"], "free_end");
        }
        assert!(v["features"][2].get("arcs").is_none());
        assert!(v["features"][2].get("walk").is_none());
    }
}
