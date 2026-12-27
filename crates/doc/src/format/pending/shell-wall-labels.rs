//! A face made by a Boolean no longer takes the labels of a face it has nothing to do with (#30903).
//! In a shelled part an inner wall split into pieces could get such a label: one piece was named
//! after another wall (`F7:inner(F1:+z)#[...]`) and the other had the whole wall's name, where both
//! are pieces of `F7:inner(F2:side)` now. This step marks the features of an older design that name
//! an inner wall, by a picked face or edge (`plain_face_names`, which older formats have too): the
//! whole wall's name then means the one piece its saved point lies on, and a wrong name the wall,
//! or the rim beside it, with the same faces around it. An Offset Faces that saved a wall's own name
//! for all its pieces (`offset-faces-whole-split-face.rs`) is left as it is, as it follows every
//! piece already, unless it names a piece at such a wall too: that name may be a wrong one, and a
//! whole wall's name beside it then stands for the one other piece. The last release warns about the newer format
//! number, opens what it can read and keeps the rest (`crates/doc/src/newer_file.rs`).
use serde_json::Value;

/// Each feature by itself; one it changes has one of these words (see `README.md`).
pub const EACH_FEATURE: &[&str] = &[":inner("];

pub fn step(v: &mut Value) -> crate::Result<()> {
    for feature in v.get_mut("features").and_then(Value::as_array_mut).into_iter().flatten() {
        let names = || feature.get("face_names").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str);
        let follows_every_piece = feature.get("type").and_then(Value::as_str) == Some("offset_face")
            && feature.get("piece_face_names").and_then(Value::as_bool) != Some(true)
            && names().any(|name| !name.is_empty() && !name.contains('#'))
            && !names().any(|name| name.contains('#') && name.contains(":inner("));
        let edges = || feature.get("edge_names").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str);
        if names().chain(edges()).any(|name| name.contains(":inner("))
            && !follows_every_piece
            && let Some(o) = feature.as_object_mut()
        {
            o.insert("plain_face_names".into(), Value::Bool(true));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    #[test]
    fn older_picks_of_a_shells_inner_wall_are_marked_once() {
        let wrong = "F7:inner(F1:+z)#[F1:-z,F7:inner(F2:side),F7:inner(F2:top)]";
        let mut v = json!({"features": [
            {"type": "offset_face", "face_names": ["F7:inner(F2:side)"], "piece_face_names": true},
            {"type": "offset_face", "face_names": [wrong]},
            {"type": "hole", "face_names": ["F7:inner(F2:side)"]},
            {"type": "offset_face", "face_names": ["F7:inner(F2:side)"]},
            {"type": "shell", "face_names": ["F1:-z"]},
            {"type": "chamfer", "edge_names": [format!("F1:-z|{wrong}")]},
            {"type": "fillet", "edge_names": ["F1:-z|F1:+x"]},
            {"type": "box", "corner": [0, 0, 0], "length": 1, "width": 1, "height": 1},
            {"type": "offset_face", "face_names": ["F7:inner(F2:side)", wrong]},
            {"type": "fillet", "edge_names": ["F1:-x#[F4:side,F7:inner(F2:+x)]|F7:inner(F2:-x)"]}
        ]});
        super::step(&mut v).unwrap();
        for (i, marked) in [true, true, true, false, false, true, false, false, true, true].into_iter().enumerate() {
            assert_eq!(v["features"][i].get("plain_face_names").is_some(), marked, "{i}");
        }
        let once = v.clone();
        super::step(&mut v).unwrap();
        assert_eq!(v, once);
        let mut empty = json!({"name": "Untitled"});
        super::step(&mut empty).unwrap();
        assert_eq!(empty, json!({"name": "Untitled"}));
    }
}
