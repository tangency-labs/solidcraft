//! A feature mirror or pattern now builds a copy of a finite To Object extrude from the same
//! point in the timeline as the original (#15226), so the copy's cap keeps the end the original
//! was built with. That cap and the original's are pieces of the face they both ended on, where
//! the build before named the copy's cap the face's whole name: a stored name of that build now
//! matches a piece of every copy. This step marks the features of an older design
//! (`plain_face_names`), and the lookup resolves such a stored bare name to the one piece its
//! saved point lies on — the face the build that saved it picked there — asking for a reselection
//! only when the point lies on no piece or on several. Names saved after this change name the
//! piece itself and are not marked, so they keep resolving by their name alone. The last release
//! warns about the newer format number, opens what it can read and keeps the rest
//! (`crates/doc/src/newer_file.rs`): it resolves the stored name as it always did, and saves the
//! marker back as it came.
use serde_json::Value;

pub fn step(v: &mut Value) -> crate::Result<()> {
    for feature in v.get_mut("features").and_then(Value::as_array_mut).into_iter().flatten() {
        let plain = feature.get("face_names").and_then(Value::as_array).is_some_and(|a| !a.is_empty());
        if plain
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
    fn older_features_with_face_names_are_marked_once() {
        let mut v = json!({"features": [
            {"type": "offset_face", "face_names": ["F1:side"], "faces": [[1, 2, 3]]},
            {"type": "extrude", "face_names": [], "faces": []},
            {"type": "box", "corner": [0, 0, 0], "length": 1, "width": 1, "height": 1},
            {"type": "offset_face", "face_names": ["F1:side"], "plain_face_names": true}
        ]});
        super::step(&mut v).unwrap();
        assert_eq!(v["features"][0]["plain_face_names"], true);
        for i in 1..3 {
            assert!(v["features"][i].get("plain_face_names").is_none(), "{i}");
        }
        assert_eq!(v["features"][3]["plain_face_names"], true);
        let once = v.clone();
        super::step(&mut v).unwrap();
        assert_eq!(v, once);
        let mut empty = json!({"name": "Untitled"});
        super::step(&mut empty).unwrap();
        assert_eq!(empty, json!({"name": "Untitled"}));
    }
}
