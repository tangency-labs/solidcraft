//! Corner joins may save `miter`: both flange panels are cut on the shared diagonal with the
//! authored gap across it. Older `butt` joins used that same mitered geometry, so migration marks
//! them `miter`; new `butt` joins end one panel square against the other. Older readers warn,
//! open the rest of the design and keep unknown corner data.

use serde_json::Value;

fn migrate_corner(corner: &mut Value) {
    let Some(corner) = corner.as_object_mut() else { return };
    if !corner.contains_key("covering") || !corner.contains_key("covered") {
        return;
    }
    if matches!(corner.get("kind"), Some(Value::String(kind)) if kind != "butt") {
        return;
    }
    corner.insert("kind".into(), Value::String("miter".into()));
}

/// Each feature by itself; one it changes has one of these words (see `README.md`).
pub const EACH_FEATURE: &[&str] = &["sheet_corner_join", "sheet_flange"];

pub fn step(value: &mut Value) -> crate::Result<()> {
    let Some(features) = value.get_mut("features").and_then(Value::as_array_mut) else { return Ok(()) };
    for feature in features {
        match feature.get("type").and_then(Value::as_str) {
            Some("sheet_corner_join") => migrate_corner(feature),
            Some("sheet_flange") => {
                if let Some(corners) = feature.get_mut("corners").and_then(Value::as_array_mut) {
                    corners.iter_mut().for_each(migrate_corner);
                }
            }
            _ => {}
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    #[test]
    fn old_butt_joins_keep_their_mitered_geometry() {
        let mut design = json!({
            "features": [
                {"type": "sheet_corner_join", "covering": "a", "covered": "b", "kind": "butt"},
                {"type": "sheet_corner_join", "covering": "a", "covered": "b"},
                {"type": "sheet_flange", "corners": [
                    {"covering": "a", "covered": "b", "kind": "butt"},
                    {"covering": "a", "covered": "b", "kind": "full_overlap"}
                ]}
            ]
        });
        super::step(&mut design).unwrap();
        assert_eq!(design["features"][0]["kind"], "miter");
        assert_eq!(design["features"][1]["kind"], "miter");
        assert_eq!(design["features"][2]["corners"][0]["kind"], "miter");
        assert_eq!(design["features"][2]["corners"][1]["kind"], "full_overlap");
    }
}
