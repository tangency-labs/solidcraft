//! A side made from sketch lines that meet a hair off straight (the solver leaves such joints) is
//! named by those lines: the first its name, the others names it answers to as well (#35622).
//! 0.72.0 and before found no line under such a side and guessed its name from its middle, so a
//! change of size could give the side another name, and a fillet on it lost its edge. An older
//! design's stored names mean the guessed ones, so this step marks each of its sketches that has
//! curves `guessed_side_names`, which keeps them for every feature built from that sketch. Sketches
//! added later have no mark. The last release opens a design with this change with a warning about
//! the newer format, ignores the mark, and guesses.
use serde_json::Value;

/// Only sketches are marked.
pub const EACH_FEATURE: &[&str] = &["sketch"];

pub fn step(v: &mut Value) -> crate::Result<()> {
    let Some(Value::Array(features)) = v.get_mut("features") else {
        return Ok(());
    };
    for feature in features {
        if let Value::Object(o) = feature
            && o.get("type").and_then(Value::as_str) == Some("sketch")
            && o.get("sketch").and_then(|s| s.get("curves")).and_then(Value::as_array).is_some_and(|curves| !curves.is_empty())
        {
            o.insert("guessed_side_names".into(), Value::Bool(true));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    #[test]
    fn older_sketches_keep_the_guessed_names_of_their_sides() {
        let others = [json!({"type": "sketch", "sketch": {"curves": []}}), json!({"type": "extrude", "sketch": 1}), json!({"type": "box"})];
        let design = |sketch: serde_json::Value| json!({"features": [&[sketch], &others[..]].concat()});
        let mut v = design(json!({"type": "sketch", "sketch": {"curves": [{}]}}));
        super::step(&mut v).unwrap();
        assert_eq!(v, design(json!({"type": "sketch", "sketch": {"curves": [{}]}, "guessed_side_names": true})));
        let once = v.clone();
        super::step(&mut v).unwrap();
        assert_eq!(v, once);
        let mut empty = json!({"name": "Untitled"});
        super::step(&mut empty).unwrap();
        assert_eq!(empty, json!({"name": "Untitled"}));
    }
}
