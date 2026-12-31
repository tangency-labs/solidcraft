//! Unstitch now orders the pieces it makes without picked faces by each piece's own face name (or
//! exact bounds when faces carry only fallback index names), instead of raw kernel face order
//! (#42831), so a small edit to an earlier step does not swap `Body1` and `Body2`. A design saved
//! before this change with an Unstitch that takes no picked faces is marked
//! `unstitch_named_before: true` on open, so opening compares the rebuilt pieces with the saved
//! model and pins the saved names in the feature's `body_names` (and `name_kept_by` if an
//! edge-unstitch kept another shell under the source body's name). No upgrade step is needed. The
//! last release opens a design carrying `unstitch_named_before` with a warning about the newer
//! format and ignores the flag.

#[cfg(test)]
mod tests {
    use serde_json::json;

    /// An older design with an all-faces or edge Unstitch marks `unstitch_named_before` when read,
    /// preserves the mark while unsettled, and clears it once saved false; designs without such an
    /// Unstitch or saved by this build stay unmarked.
    #[test]
    fn old_unstitches_mark_unstitch_named_before_while_new_and_picked_face_stay_unmarked() {
        let doc_with = |fmt: Option<&str>, features: serde_json::Value| {
            let d = crate::Document::new("A");
            let mut file: serde_json::Value = serde_json::from_str(&d.to_json()).unwrap();
            if let Some(fmt) = fmt {
                file["format"] = json!(fmt);
                file.as_object_mut().unwrap().remove("format_pending");
            }
            file["features"] = features;
            file.to_string()
        };
        let all_faces = json!([{"id": 1, "name": "Unstitch1", "suppressed": false, "type": "unstitch", "body": "P"}]);
        let by_edges = json!([{"id": 1, "name": "Unstitch1", "suppressed": false, "type": "unstitch", "body": "P", "edges": [[0.0, 0.0, 5.0]]}]);
        let picked_faces = json!([{"id": 1, "name": "Unstitch1", "suppressed": false, "type": "unstitch", "body": "P", "faces": [[1.0, 2.0, 3.0]]}]);
        let no_unstitch = json!([{"id": 1, "name": "Box1", "suppressed": false, "type": "box", "corner": [0.0, 0.0, 0.0], "length": "10", "width": "10", "height": "10"}]);

        for old_fmt in ["solidcraft/105", "solidcraft/108"] {
            for (label, features) in [("all-faces", &all_faces), ("by-edges", &by_edges)] {
                let opened = crate::format::read(&doc_with(Some(old_fmt), features.clone())).unwrap();
                assert!(opened.unstitch_named_before, "{old_fmt} {label} unstitch must mark");
                let saved = opened.to_json();
                assert!(saved.contains("unstitch_named_before"), "{old_fmt} {label} unsettled mark saved");
                assert!(crate::format::read(&saved).unwrap().unstitch_named_before);
                let mut settled = opened;
                settled.unstitch_named_before = false;
                assert!(!settled.to_json().contains("unstitch_named_before"));
            }

            let picked = crate::format::read(&doc_with(Some(old_fmt), picked_faces.clone())).unwrap();
            assert!(!picked.unstitch_named_before, "{old_fmt} picked-face unstitch stays unmarked");
            let plain = crate::format::read(&doc_with(Some(old_fmt), no_unstitch.clone())).unwrap();
            assert!(!plain.unstitch_named_before, "{old_fmt} without unstitch stays unmarked");
        }

        let current = crate::format::read(&doc_with(None, all_faces)).unwrap();
        assert!(!current.unstitch_named_before, "current build stays unmarked");
    }
}
