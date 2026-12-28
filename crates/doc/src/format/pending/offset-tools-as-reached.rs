//! A tool face that keeps its offset (`Face::keeps_offset`) is now continued past its edges where a
//! cut by it would end inside what it cuts, as every spline face is (#32919). 0.74.0 took such a face,
//! which Thicken makes, only as far as it reaches: a cut that ended inside one face was refused, but
//! where it went through another, that one was cut and the first left whole. This step marks every
//! saved feature that can use a face so `offset_tool_as_reached: true`: Split Body, Split Face and Trim by
//! a face, Mutual Trim, the fillet and the chamfer between two surfaces, Surface Extend up to an
//! object, and the extrudes to or from one. A marked feature takes the face as 0.74.0 did, so what
//! it made stays, also in a design saved without its shapes, and says so where that leaves the face short
//! (`OFFSET_TOOL_AS_REACHED`); one that fails so is built with the face continued. The faces of a new Surface
//! Offset (`keeps_definition`) are continued whatever else the feature cuts by: 0.74.0 had a plain net
//! there, and continued it. A pattern or mirror makes each feature it copies again as that feature's own
//! mark says. An edit that picks the tool again takes the mark away. On any other tool face the mark says
//! nothing, and a feature made from now on has none. The last release warns about the newer format number
//! and opens the design; it does not know the mark and takes every such face the way the mark asks for.
use serde_json::Value;

/// Each feature by itself; one it changes has one of these words (see `README.md`).
pub const EACH_FEATURE: &[&str] = &["split", "surface_trim", "surface_fillet", "surface_chamfer", "surface_extend", "\"to\"", "\"to2\"", "\"from\""];

/// Whether `feature` can take another body's face as a tool that is continued past its edges.
fn cuts_by_a_face(feature: &Value) -> bool {
    let given = |v: &Value, key: &str| v.get(key).is_some_and(|x| !x.is_null());
    match feature.get("type").and_then(Value::as_str) {
        Some("split" | "split_face") => given(feature, "tool"),
        Some("surface_trim") => given(feature, "tool") || given(feature, "with"),
        Some("surface_fillet" | "surface_chamfer") => true,
        Some("surface_extend") => given(feature, "up_to"),
        Some("extrude" | "surface_extrude") => feature.get("extent").is_some_and(|e| ["to", "to2", "from"].iter().any(|key| given(e, key))),
        _ => false,
    }
}

pub fn step(v: &mut Value) -> crate::Result<()> {
    for feature in v.get_mut("features").and_then(Value::as_array_mut).into_iter().flatten() {
        if cuts_by_a_face(feature)
            && let Some(o) = feature.as_object_mut()
        {
            o.insert("offset_tool_as_reached".into(), Value::Bool(true));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    #[test]
    fn saved_features_that_cut_by_a_face_are_marked_and_nothing_else() {
        let face = json!({"body": "T", "point": [0, 0, 0]});
        let marked = [
            json!({"type": "split", "body": "B", "tool": face}),
            json!({"type": "split_face", "faces": [[0, 0, 1]], "tool": face}),
            json!({"type": "surface_trim", "body": "S", "tool": face, "keep": [0, 0, 0]}),
            json!({"type": "surface_trim", "body": "S", "with": "T", "keep": [0, 0, 0]}),
            json!({"type": "surface_fillet", "a": face, "b": face, "radius": "2"}),
            json!({"type": "surface_chamfer", "a": face, "b": face, "distance": "2"}),
            json!({"type": "surface_extend", "body": "S", "up_to": {"face": face}}),
            json!({"type": "extrude", "extent": {"distance": "5", "to": [0, 0, 9]}}),
            json!({"type": "extrude", "extent": {"distance": "5", "from": [0, 0, 1]}}),
            json!({"type": "surface_extrude", "extent": {"distance": "5", "to2": [0, 0, 9]}}),
        ];
        let left = [
            json!({"type": "split", "body": "B", "plane": "xy", "tool": null}),
            json!({"type": "split_face", "faces": [[0, 0, 1]], "sketch": 3}),
            json!({"type": "surface_trim", "body": "S", "tool_body": "T", "keep": [0, 0, 0]}),
            json!({"type": "surface_extend", "body": "S", "distance": "5"}),
            json!({"type": "extrude", "extent": {"distance": "5"}}),
            json!({"type": "thicken", "distance": "2"}),
        ];
        let mut v = json!({"features": marked.iter().chain(&left).collect::<Vec<_>>()});
        super::step(&mut v).unwrap();
        for (now, was) in v["features"].as_array().unwrap().iter().zip(marked.iter().chain(&left)) {
            let mut want = was.clone();
            if marked.contains(was) {
                want["offset_tool_as_reached"] = Value::Bool(true);
                let text = was.to_string();
                assert!(super::EACH_FEATURE.iter().any(|word| text.contains(word)), "{text}");
            }
            assert_eq!(*now, want);
        }
        let mut empty = json!({"name": "Untitled"});
        super::step(&mut empty).unwrap();
        assert_eq!(empty, json!({"name": "Untitled"}));
    }
}
