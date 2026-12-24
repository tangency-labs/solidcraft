//! A curve projected onto a surface keeps only the side of the face the projection meets first,
//! cut where the curve turns behind it (#34822). 0.69.0 and older kept or left out each curve
//! whole, so a line across a whole cylinder came out as a closed ring round it. This step marks
//! every saved `on_surface` sketch link `whole`, which projects it the old way, so an older design
//! keeps the ring and whatever was built on it (a pipe along it). A link made from now on saves no
//! mark. The last release warns about the newer format number and opens the design; it does not
//! know the mark and projects every such link whole, so a link made by this build can come out as
//! the ring there.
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
            if source.get("type").and_then(Value::as_str) == Some("on_surface") {
                source.insert("whole".into(), Value::Bool(true));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    #[test]
    fn saved_projections_onto_a_surface_are_marked_whole() {
        let mut v = json!({"features": [
            {"type": "sketch", "sketch": {"links": [
                {"id": "j1", "source": {"type": "on_surface", "sketch": 3, "curve": "l0"}},
                {"id": "j2", "source": {"type": "sketch_curve", "sketch": 3, "curve": "l0"}}
            ]}},
            {"type": "sketch", "sketch": {"curves": []}},
            {"type": "extrude"}
        ]});
        super::step(&mut v).unwrap();
        let links = &v["features"][0]["sketch"]["links"];
        assert_eq!(links[0]["source"], json!({"type": "on_surface", "sketch": 3, "curve": "l0", "whole": true}));
        assert_eq!(links[1]["source"], json!({"type": "sketch_curve", "sketch": 3, "curve": "l0"}));
        let mut empty = json!({"name": "Untitled"});
        super::step(&mut empty).unwrap();
        assert_eq!(empty, json!({"name": "Untitled"}));
    }
}
