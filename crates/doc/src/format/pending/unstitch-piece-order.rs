//! Unstitch now orders the pieces it makes without picked faces by each piece's own face name (or
//! exact bounds when faces carry only fallback index names), instead of raw kernel face order
//! (#42831), so a small edit to an earlier step does not swap `Body1` and `Body2`. A design saved
//! before this change records the IDs of its Unstitch features that take no picked faces in
//! `unstitch_names_unsettled` on open, so opening compares each active Unstitch's rebuilt pieces
//! with the saved model, pins the saved names in the feature's `body_names` (and `name_kept_by` if
//! an edge-unstitch kept another shell under the source body's name), and drops its ID once
//! settled; suppressed or post-marker Unstitches stay listed until brought back. No upgrade step is
//! needed. The last release opens a design carrying `unstitch_names_unsettled` with a warning about
//! the newer format and ignores the field.

#[cfg(test)]
mod tests {
    use serde_json::json;

    /// An older design with an all-faces or edge Unstitch records its ID in
    /// `unstitch_names_unsettled` when read, preserves remaining IDs while unsettled, and omits the
    /// field once settled; designs without such an Unstitch or saved by this build stay unmarked.
    #[test]
    fn old_unstitches_mark_unstitch_names_unsettled_while_new_and_picked_face_stay_unmarked() {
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
                assert_eq!(opened.unstitch_names_unsettled, vec![1], "{old_fmt} {label} unstitch must mark");
                let saved = opened.to_json();
                assert!(saved.contains("unstitch_names_unsettled"), "{old_fmt} {label} unsettled IDs saved");
                assert_eq!(crate::format::read(&saved).unwrap().unstitch_names_unsettled, vec![1]);
                let mut settled = opened;
                settled.unstitch_names_unsettled.clear();
                assert!(!settled.to_json().contains("unstitch_names_unsettled"));
            }

            let picked = crate::format::read(&doc_with(Some(old_fmt), picked_faces.clone())).unwrap();
            assert!(picked.unstitch_names_unsettled.is_empty(), "{old_fmt} picked-face unstitch stays unmarked");
            let plain = crate::format::read(&doc_with(Some(old_fmt), no_unstitch.clone())).unwrap();
            assert!(plain.unstitch_names_unsettled.is_empty(), "{old_fmt} without unstitch stays unmarked");
        }

        let current = crate::format::read(&doc_with(None, all_faces)).unwrap();
        assert!(current.unstitch_names_unsettled.is_empty(), "current build stays unmarked");
    }
}
