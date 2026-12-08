//! A Frame Member made by this build saves `section_face_order: true` (#23812), and names each
//! tube face by what the face was built from, after the tube's own line: `<line>:face:<k>` for
//! the side swept from section segment `k` (outer loop, then holes), then the start cap and the
//! end cap, and `<line>:corner_start` and the like for its cut ends. Builds before numbered the
//! faces `face:<k>` in the kernel's face order, which can change with a tube's length, and gave
//! every tube of a feature the same names: resizing the frame sketch moved the names to other
//! faces or moved a tube off the point a reference was picked at, and a feature that picked a
//! tube face (an extrude stopping at it, a sketch on it) lost it. No step is needed: a frame member saved
//! without the field (every older design, and a feature given with face names an older build
//! stored) keeps the kernel's order, which its stored names mean, so it builds as before. The
//! last release opens a design that has the field with a warning about the newer format, ignores
//! the field and numbers that member in the kernel's order.

#[cfg(test)]
mod tests {
    use serde_json::json;

    /// A frame member that has the mark saves it and opens with it again; one without it saves
    /// none and opens without it, as a design saved before the change does.
    #[test]
    fn the_mark_is_saved_only_on_frame_members_that_have_it() {
        let mut d = crate::Document::new("A");
        let base = crate::FeatureKind::Sketch { plane: crate::PlaneRef::Origin { name: "XY".into() }, sketch: solidcraft_sketch::Sketch::new() };
        d.add_feature(base, Some("Frame")).unwrap();
        let older_id = d.allocate_id().unwrap();
        let newer_id = d.allocate_id().unwrap();
        let mut file: serde_json::Value = serde_json::from_str(&d.to_json()).unwrap();
        let sketch = file["features"][0]["id"].clone();
        let member = |id: serde_json::Value, name: &str| {
            json!({"id": id, "name": name, "suppressed": false, "type": "frame_member", "path_sketch": sketch,
                   "corner": "mitre", "lines": [], "names": {}, "param_names": [],
                   "profile": {"source": "library", "profile": {"kind": "rect_tube", "width": "40 mm", "height": "40 mm", "wall": "3 mm"}}})
        };
        let mut newer = member(json!(newer_id), "Member2");
        newer["section_face_order"] = json!(true);
        file["features"].as_array_mut().unwrap().extend([member(json!(older_id), "Member1"), newer]);
        let opened = crate::format::read(&file.to_string()).unwrap();
        let marked = |d: &crate::Document| d.features.iter().map(|f| (f.name.clone(), f.section_face_order)).collect::<Vec<_>>();
        let want = [("Frame".to_string(), false), ("Member1".to_string(), false), ("Member2".to_string(), true)];
        assert_eq!(marked(&opened), want);
        let saved: serde_json::Value = serde_json::from_str(&opened.to_json()).unwrap();
        let features = saved["features"].as_array().unwrap();
        assert!(features[0].get("section_face_order").is_none() && features[1].get("section_face_order").is_none(), "{saved}");
        assert_eq!(features[2]["section_face_order"], true);
        let again = crate::format::read(&opened.to_json()).unwrap();
        assert_eq!(again.features, opened.features);
        // A design of format 74, before this change, opens with no mark on its frame members.
        file["features"][2].as_object_mut().unwrap().remove("section_face_order");
        file["format"] = json!("solidcraft/74");
        file.as_object_mut().unwrap().remove("format_pending");
        assert!(crate::format::read(&file.to_string()).unwrap().features.iter().all(|f| !f.section_face_order));
    }
}
