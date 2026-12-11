//! A Fillet's `fit: keep_edge` is read and saved by name again, as formats 75 to 78 saved it: a
//! concave round whose contact line lies above the top of the flat wall it rises on ends on the
//! wall's top edge, tangent to the floor only. The default exact fit carries the wall's plane on
//! and grows the top face to meet the round. This undoes `fillet-keep-edge-reads-exact` (format
//! 79), which read `keep_edge` as the exact fit, and whose exact fit built the edge-contact round
//! past such a wall. A design of format 79 or later without this change keeps that round: this
//! step saves `fit: keep_edge` on each of its fillets of a constant radius and the exact fit that
//! `keep_edge` can take (rolling corners, no setbacks, no per-edge radii), which rounds every
//! other edge as the exact fit does. A design of format 78 or older keeps its fit, and its round
//! can differ from the one 0.54.0 built: that exact fit carried on only some of these walls (for
//! a round of 2 past a wall 1 high, not for one of 1.5), and square to the wall whatever the
//! angle of its top. A `keep_edge` fillet of any format builds as it did. A reduce fillet past
//! such a wall carries the wall on now, whatever its format. The last release warns about the
//! newer format number and opens what it can read (`crates/doc/src/newer_file.rs`): it reads
//! `keep_edge` as its exact fit, which builds the same edge-contact round.

use serde_json::Value;

use crate::Result;

/// The first format whose exact fit built the edge-contact round past a low wall.
const EXACT_KEPT_THE_EDGE: u32 = 79;

pub fn step(v: &mut Value) -> Result<()> {
    // The file's own format is still in it: upgrades never rewrite `format`, and a file without
    // one is format 1.
    let version = match v.get("format").and_then(Value::as_str) {
        Some(format) => crate::format::version_of(format),
        None => Some(1),
    };
    if version.is_none_or(|n| n < EXACT_KEPT_THE_EDGE) {
        return Ok(());
    }
    for feature in v.get_mut("features").and_then(Value::as_array_mut).into_iter().flatten() {
        if exact_that_keep_edge_takes(feature)
            && let Some(fillet) = feature.as_object_mut()
        {
            fillet.insert("fit".into(), Value::from("keep_edge"));
        }
    }
    Ok(())
}

/// Whether `feature` is a fillet of a constant radius and the exact fit, with rolling corners, no
/// setbacks and no per-edge radii.
fn exact_that_keep_edge_takes(feature: &Value) -> bool {
    let named = |key: &str, default: &str| feature.get(key).is_none_or(|x| x.as_str() == Some(default));
    let empty = |key: &str| feature.get(key).is_none_or(|x| x.as_array().is_some_and(Vec::is_empty));
    feature.get("type").and_then(Value::as_str) == Some("fillet")
        && feature.get("style").is_none_or(|s| s.get("type").and_then(Value::as_str) == Some("constant"))
        && named("fit", "exact")
        && named("corner", "rolling")
        && empty("setbacks")
        && empty("edge_radii")
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use serde_json::{Value, json};

    fn design(format: Option<&str>) -> Value {
        let mut v = json!({"features": [
            {"type": "fillet", "edges": [[1, 0, 0]], "radius": "2"},
            {"type": "fillet", "edges": [[1, 0, 0]], "radius": "2", "fit": "exact", "turn": "auto", "style": {"type": "constant"}},
            {"type": "fillet", "edges": [[1, 0, 0]], "radius": "2", "fit": "reduce"},
            {"type": "fillet", "edges": [[1, 0, 0]], "radius": "2", "fit": "taper"},
            {"type": "fillet", "edges": [[1, 0, 0]], "radius": "2", "style": {"type": "chord"}},
            {"type": "fillet", "edges": [[1, 0, 0]], "radius": "2", "corner": "g2"},
            {"type": "fillet", "edges": [[1, 0, 0]], "radius": "2", "setbacks": [{"vertex": [0, 0, 0], "distance": "3"}]},
            {"type": "fillet", "edges": [[1, 0, 0]], "radius": "2", "edge_radii": ["2"], "tangent_chain": false},
            {"type": "chamfer", "edges": [[1, 0, 0]], "distance": "1"}
        ]});
        if let Some(format) = format {
            v["format"] = json!(format);
        }
        v
    }

    fn fits(v: &Value) -> Vec<Option<&str>> {
        v["features"].as_array().unwrap().iter().map(|f| f.get("fit").and_then(Value::as_str)).collect()
    }

    #[test]
    fn exact_fillets_saved_from_format_79_on_keep_the_edge() {
        let unchanged = [None, Some("exact"), Some("reduce"), Some("taper"), None, None, None, None, None];
        let kept = [Some("keep_edge"), Some("keep_edge"), Some("reduce"), Some("taper"), None, None, None, None, None];
        for format in ["solidcraft/79", "solidcraft/84", "solidcraft/85"] {
            let mut v = design(Some(format));
            super::step(&mut v).unwrap();
            assert_eq!(fits(&v), kept, "{format}");
            let once = v.clone();
            super::step(&mut v).unwrap();
            assert_eq!(v, once, "{format}");
        }
        for format in [Some("solidcraft/78"), Some("solidcraft/40"), None] {
            let mut v = design(format);
            super::step(&mut v).unwrap();
            assert_eq!(fits(&v), unchanged, "{format:?}");
        }
        let mut empty = json!({"format": "solidcraft/84", "name": "Untitled"});
        super::step(&mut empty).unwrap();
        assert_eq!(empty, json!({"format": "solidcraft/84", "name": "Untitled"}));
    }
}
