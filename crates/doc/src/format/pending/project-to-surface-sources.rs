//! Project to Surface saves a named model edge or a trimmed sketch profile by its
//! boundary curve ids and sides. New links keep their target face name when available.
//! Older designs retain their sketch-curve links and point picks. A curve projected onto a
//! cylinder is now also cut where it crosses the outline seen along the projection, which 0.70.0
//! missed on fitted curves: a circle across the cylinder's seam stopped at the seam. This step
//! marks every saved `on_surface` sketch link `by_tangent`, which projects it as 0.70.0 did, so an
//! older design keeps its curves and whatever was built on them. One marked `whole` already keeps
//! an older result and gets no second mark. The last release warns about the newer format, opens
//! what it can read and keeps the rest on save.
use serde_json::Value;

/// Each feature by itself; one it changes has one of these words (see `README.md`).
pub const EACH_FEATURE: &[&str] = &["on_surface"];

pub fn step(v: &mut Value) -> crate::Result<()> {
    let Some(Value::Array(features)) = v.get_mut("features") else {
        return Ok(());
    };
    for feature in features {
        let links = feature.get_mut("sketch").and_then(|s| s.get_mut("links")).and_then(Value::as_array_mut);
        for link in links.into_iter().flatten() {
            let Some(source) = link.get_mut("source").and_then(Value::as_object_mut) else { continue };
            let whole = source.get("whole").and_then(Value::as_bool) == Some(true);
            if source.get("type").and_then(Value::as_str) == Some("on_surface") && !whole {
                source.insert("by_tangent".into(), Value::Bool(true));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    #[test]
    fn saved_projections_onto_a_surface_keep_the_cuts_of_0_70_0() {
        let mut v = json!({"features": [
            {"type": "sketch", "sketch": {"links": [
                {"id": "j1", "source": {"type": "on_surface", "sketch": 3, "curve": "l0"}},
                {"id": "j2", "source": {"type": "on_surface", "sketch": 3, "curve": "l0", "whole": true}},
                {"id": "j3", "source": {"type": "sketch_curve", "sketch": 3, "curve": "l0"}}
            ]}},
            {"type": "sketch", "sketch": {"curves": []}},
            {"type": "extrude"}
        ]});
        super::step(&mut v).unwrap();
        let links = &v["features"][0]["sketch"]["links"];
        assert_eq!(links[0]["source"], json!({"type": "on_surface", "sketch": 3, "curve": "l0", "by_tangent": true}));
        assert_eq!(links[1]["source"], json!({"type": "on_surface", "sketch": 3, "curve": "l0", "whole": true}));
        assert_eq!(links[2]["source"], json!({"type": "sketch_curve", "sketch": 3, "curve": "l0"}));
        let mut empty = json!({"name": "Untitled"});
        super::step(&mut empty).unwrap();
        assert_eq!(empty, json!({"name": "Untitled"}));
    }
}
