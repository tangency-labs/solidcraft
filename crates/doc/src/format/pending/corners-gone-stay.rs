//! A corner that a construction plane, axis or point was picked on, or another step that keeps one, asks
//! to be picked again once it is gone (#42922). Until then the nearest corner was taken, wherever it
//! was. This step marks the corners saved before (`gone: "nearest"`), and one that is gone keeps the
//! place it had, with a warning; the first edit of the design writes that place down (`gone: "here"`)
//! or takes the mark off a corner that is still there. The last release warns about the newer format
//! number, opens the design with every point where it was, and saves it without the marks.
use serde_json::Value;

/// Each feature by itself; one it changes has this word (see `README.md`).
pub const EACH_FEATURE: &[&str] = &["\"vertex\""];

pub fn step(v: &mut Value) -> crate::Result<()> {
    for feature in v.get_mut("features").and_then(Value::as_array_mut).into_iter().flatten() {
        mark(feature);
    }
    Ok(())
}

/// Marks every corner in `v` that has the names of its edges.
fn mark(v: &mut Value) {
    match v {
        Value::Array(items) => items.iter_mut().for_each(mark),
        Value::Object(fields) => {
            let corner = fields.get("type").and_then(Value::as_str) == Some("vertex")
                && fields.get("at").is_some_and(Value::is_array)
                && fields.get("edges").is_some_and(Value::is_array);
            if corner {
                fields.entry("gone").or_insert_with(|| "nearest".into());
            } else {
                fields.values_mut().for_each(mark);
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    #[test]
    fn older_corners_with_names_are_marked_once() {
        let corner = json!({"type": "vertex", "at": [1, 2, 3], "edges": ["F2:side:a|F2:top", "F2:side:b|F2:top"]});
        let mut v = json!({"features": [
            {"type": "construction_point", "def": {"type": "at", "point": corner}},
            {"type": "construction_plane", "plane": {"type": "through_point", "base": {"type": "xy"}, "point": corner}},
            {"type": "construction_point", "def": {"type": "at", "point": {"type": "vertex", "at": [1, 2, 3]}}},
            {"type": "construction_point", "def": {"type": "at", "point": {"type": "edge", "at": [1, 2, 3], "name": "F2:side:a|F2:top"}}}
        ]});
        super::step(&mut v).unwrap();
        assert_eq!(v["features"][0]["def"]["point"]["gone"], "nearest");
        assert_eq!(v["features"][1]["plane"]["point"]["gone"], "nearest");
        assert_eq!(v["features"][2]["def"]["point"].get("gone"), None);
        assert_eq!(v["features"][3]["def"]["point"].get("gone"), None);
        let once = v.clone();
        super::step(&mut v).unwrap();
        assert_eq!(v, once);
    }
}
