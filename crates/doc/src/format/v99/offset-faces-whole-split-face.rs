//! Offset Faces that picks every piece of a face split into pieces (the strips a pattern of cuts
//! leaves on a round side) now saves the face's own name for those picks, not each piece's name,
//! and a rebuild offsets every piece the face has then (#29170): a pattern count that changes no
//! longer leaves picks of strips that are gone or renamed. A face's own name saved by Offset Faces
//! from now on (a whole face picked before an earlier feature split it) stands for every piece too.
//! An older design's Offset Faces meant one piece by such a name, so this step marks them
//! (`piece_face_names`) and they rebuild as before. The last release warns about the newer format
//! number, opens what it can read and keeps the rest (`crates/doc/src/newer_file.rs`): it reads a
//! face's own name as a pick of one piece, so such an Offset Faces asks for its faces to be picked
//! again, and it saves the marker back as it came.
use serde_json::Value;

/// Each feature by itself; one it changes has one of these words (see `README.md`).
pub const EACH_FEATURE: &[&str] = &["offset_face"];

pub fn step(v: &mut Value) -> crate::Result<()> {
    for feature in v.get_mut("features").and_then(Value::as_array_mut).into_iter().flatten() {
        let offset = feature.get("type").and_then(Value::as_str) == Some("offset_face");
        let named = feature.get("face_names").and_then(Value::as_array).is_some_and(|a| !a.is_empty());
        if offset
            && named
            && let Some(o) = feature.as_object_mut()
        {
            o.insert("piece_face_names".into(), Value::Bool(true));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    #[test]
    fn older_offset_faces_with_face_names_are_marked_once() {
        let mut v = json!({"features": [
            {"type": "offset_face", "face_names": ["F1:side"], "faces": [[1, 2, 3]]},
            {"type": "offset_face", "face_names": [], "faces": []},
            {"type": "shell", "face_names": ["F1:top"], "faces": [[1, 2, 3]]},
            {"type": "box", "corner": [0, 0, 0], "length": 1, "width": 1, "height": 1}
        ]});
        super::step(&mut v).unwrap();
        assert_eq!(v["features"][0]["piece_face_names"], true);
        for i in 1..4 {
            assert!(v["features"][i].get("piece_face_names").is_none(), "{i}");
        }
        let once = v.clone();
        super::step(&mut v).unwrap();
        assert_eq!(v, once);
        let mut empty = json!({"name": "Untitled"});
        super::step(&mut empty).unwrap();
        assert_eq!(empty, json!({"name": "Untitled"}));
    }
}
