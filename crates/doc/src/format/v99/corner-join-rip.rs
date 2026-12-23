//! Corner joins no longer save `miter`: it cut the same metal as `butt` did up to 0.69.0, a rip
//! with both panels cut back square by half the gap, so there is one kind for it again and it is
//! `butt`. A corner that `corner-join-miter` marked, or that a build after it saved, reads back as
//! `butt` with the same metal. The `butt` those builds saved ended one panel against the other
//! with no overlap; that kind is gone, and such a corner opens as a rip.

use serde_json::Value;

fn migrate_corner(corner: &mut Value) {
    let Some(kind) = corner.get_mut("kind") else { return };
    if kind.as_str() == Some("miter") {
        *kind = Value::String("butt".into());
    }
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
    fn saved_miter_joins_read_back_as_rips_and_the_overlaps_are_kept() {
        let mut design = json!({
            "features": [
                {"type": "sheet_corner_join", "covering": "a", "covered": "b", "kind": "miter", "gap": 0.8},
                {"type": "sheet_corner_join", "covering": "a", "covered": "b"},
                {"type": "sheet_flange", "corners": [
                    {"covering": "a", "covered": "b", "kind": "miter"},
                    {"covering": "a", "covered": "b", "kind": "butt"},
                    {"covering": "a", "covered": "b", "kind": "partial_overlap", "overlap": 1.0},
                    {"covering": "a", "covered": "b", "kind": "full_overlap"}
                ]},
                {"type": "other", "kind": "miter"}
            ]
        });
        super::step(&mut design).unwrap();
        assert_eq!(design["features"][0], json!({"type": "sheet_corner_join", "covering": "a", "covered": "b", "kind": "butt", "gap": 0.8}));
        assert_eq!(design["features"][1].get("kind"), None);
        let kinds = design["features"][2]["corners"].as_array().unwrap().iter().map(|c| c["kind"].clone()).collect::<Vec<_>>();
        assert_eq!(kinds, ["butt", "butt", "partial_overlap", "full_overlap"]);
        assert_eq!(design["features"][3]["kind"], "miter", "another feature's miter is not a corner's");
    }
}
