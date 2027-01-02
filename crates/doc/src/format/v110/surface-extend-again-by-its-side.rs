//! A sheet that was extended, or whose normal was reversed, names its sides by their place around
//! the rim as the sheet it was made from does (#40636), so a further Surface Extend can save
//! `F2:side:l1#[rim:4:base]~1` in `edge_names`, where it saved `F2:side:l1~1` and marked it with
//! `numbered_edges` as settled for good. This step takes that mark from every extension of an older
//! design. As the design opens, each numbered pick is looked at once more: it gets the lasting name of
//! the edge its number finds, or keeps the number, with the mark, where the sheet has no such rim or
//! the pick may be on another edge already. The sheet keeps its shape either way. The last release
//! warns about the newer format number and doesn't find the lasting name on a sheet extended before:
//! it uses the edge at the picked point and says so.
use serde_json::Value;

/// Each feature by itself; one it changes has this word (see `README.md`).
pub const EACH_FEATURE: &[&str] = &["numbered_edges"];

pub fn step(v: &mut Value) -> crate::Result<()> {
    for feature in v.get_mut("features").and_then(Value::as_array_mut).into_iter().flatten().filter_map(Value::as_object_mut) {
        if feature.get("type").and_then(Value::as_str) == Some("surface_extend") {
            feature.remove("numbered_edges");
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    #[test]
    fn numbered_picks_of_older_extensions_are_looked_at_again() {
        let extend =
            |name: &str| json!({"type": "surface_extend", "body": "S", "edges": [[27.0, 0.0, 0.0]], "distance": "4.53", "edge_names": [name]});
        let mut marked = extend("F2:side:l1~1");
        marked["numbered_edges"] = json!(true);
        let mut v = json!({"features": [extend("F2:side:l1#[rim:4:base]~2"), marked]});
        super::step(&mut v).unwrap();
        assert_eq!(v, json!({"features": [extend("F2:side:l1#[rim:4:base]~2"), extend("F2:side:l1~1")]}));
        let mut empty = json!({"name": "Untitled"});
        super::step(&mut empty).unwrap();
        assert_eq!(empty, json!({"name": "Untitled"}));
    }
}
