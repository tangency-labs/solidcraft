//! A curve projected onto a surface is cut where it turns behind the face, and that turn is told on
//! the curve projected as well as on its projection (#36676). 0.70.0 told it on the fitted
//! projection alone, and so left out the part of a circle past a cylinder's seam, or let a curve
//! run on round the back. This step marks every saved `on_surface` sketch link `fitted_turns`,
//! which projects it as 0.70.0 did, so the curve and what was built on it (a pipe along it) stay as
//! saved. A link marked `whole` keeps what 0.69.0 and older made and gets no mark; one made from now
//! on saves none. The last release warns about the newer format number and opens the design; it does
//! not know the mark and projects every such link its own way, the way the mark asks for.
use serde_json::Value;

pub const EACH_FEATURE: &[&str] = &["on_surface"];

pub fn step(v: &mut Value) -> crate::Result<()> {
    let Some(Value::Array(features)) = v.get_mut("features") else {
        return Ok(());
    };
    for feature in features {
        let links = feature.get_mut("sketch").and_then(|s| s.get_mut("links")).and_then(Value::as_array_mut);
        for link in links.into_iter().flatten() {
            let Some(source) = link.get_mut("source").and_then(Value::as_object_mut) else { continue };
            if source.get("type").and_then(Value::as_str) == Some("on_surface") && source.get("whole") != Some(&Value::Bool(true)) {
                source.insert("fitted_turns".into(), Value::Bool(true));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    #[test]
    fn saved_projections_onto_a_surface_are_marked_unless_whole() {
        let mut v = json!({"features": [
            {"type": "sketch", "sketch": {"links": [
                {"id": "j1", "source": {"type": "on_surface", "sketch": 3, "curve": "l0"}},
                {"id": "j2", "source": {"type": "on_surface", "sketch": 3, "curve": "l1", "whole": true}},
                {"id": "j3", "source": {"type": "sketch_curve", "sketch": 3, "curve": "l0"}}
            ]}},
            {"type": "sketch", "sketch": {"curves": []}},
            {"type": "extrude"}
        ]});
        super::step(&mut v).unwrap();
        let links = &v["features"][0]["sketch"]["links"];
        assert_eq!(links[0]["source"], json!({"type": "on_surface", "sketch": 3, "curve": "l0", "fitted_turns": true}));
        assert_eq!(links[1]["source"], json!({"type": "on_surface", "sketch": 3, "curve": "l1", "whole": true}));
        assert_eq!(links[2]["source"], json!({"type": "sketch_curve", "sketch": 3, "curve": "l0"}));
        let mut empty = json!({"name": "Untitled"});
        super::step(&mut empty).unwrap();
        assert_eq!(empty, json!({"name": "Untitled"}));
    }
}
