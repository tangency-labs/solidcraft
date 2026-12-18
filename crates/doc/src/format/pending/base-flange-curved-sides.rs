//! A base flange names the side faces on its sketch's arcs, and the walls of the sketch's holes
//! drawn with lines, arcs and circles, after those curves (`F4:side:a1`) whatever folds tilt them,
//! as it already did those on lines (#29827). Builds before gave a tilted one a number
//! (`F5:face:8`), so a joint on it was lost when the fold's angle changed. Older designs' stored
//! names can hold those numbers, so this step marks each of their base flanges
//! `only_lines_name_sides`, which keeps them. Base flanges added later have no mark and save
//! nothing new. The last release opens a design with this change with a warning about the newer
//! format, ignores the mark and names tilted sides by number.
use serde_json::Value;

pub fn step(v: &mut Value) -> crate::Result<()> {
    for feature in v.get_mut("features").and_then(Value::as_array_mut).into_iter().flatten() {
        if feature.get("type").and_then(Value::as_str) == Some("sheet_base")
            && let Some(o) = feature.as_object_mut()
        {
            o.insert("only_lines_name_sides".into(), Value::Bool(true));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    #[test]
    fn only_older_base_flanges_are_marked() {
        let mut v = json!({"features": [{"type": "sketch"}, {"type": "sheet_base"}, {"type": "sheet_fold"}]});
        super::step(&mut v).unwrap();
        assert_eq!(v["features"], json!([{"type": "sketch"}, {"type": "sheet_base", "only_lines_name_sides": true}, {"type": "sheet_fold"}]));
        let mut empty = json!({"name": "Untitled"});
        super::step(&mut empty).unwrap();
        assert_eq!(empty, json!({"name": "Untitled"}));
    }
}
