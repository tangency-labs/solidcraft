//! A Frame Member made by this build saves `equal_piece_by_place: true` (#44401): where a fitted end
//! leaves two pieces equally far from it (a tube deeper than the one it ends at), it keeps the one
//! lying higher, then the one farther along +Y, then +X, whichever way its line was drawn. Builds
//! before let rounding tell the two apart, which changed with the line's direction. No step is
//! needed: a frame member saved without the field (every older design) keeps the piece it was built
//! with. The last release opens a design that has the field with a warning about the newer format,
//! ignores the field, and may keep the other of the two pieces.

#[cfg(test)]
mod tests {
    use serde_json::json;

    /// A frame member that has the mark saves it and opens with it again; one without it saves none
    /// and opens without it, as a design saved before the change does.
    #[test]
    fn the_mark_is_saved_only_on_frame_members_that_have_it() {
        let mut d = crate::Document::new("A");
        let base = crate::FeatureKind::Sketch { plane: crate::PlaneRef::Origin { name: "XY".into() }, sketch: solidcraft_sketch::Sketch::new() };
        d.add_feature(base, Some("Frame")).unwrap();
        let ids = [d.allocate_id().unwrap(), d.allocate_id().unwrap()];
        let mut file: serde_json::Value = serde_json::from_str(&d.to_json()).unwrap();
        let sketch = file["features"][0]["id"].clone();
        for (id, name, marked) in [(ids[0], "Older", false), (ids[1], "Newer", true)] {
            let mut member = json!({"id": id, "name": name, "suppressed": false, "type": "frame_member", "path_sketch": sketch,
                "corner": "auto", "fit_ends": true, "lines": [], "names": {}, "param_names": [],
                "profile": {"source": "library", "profile": {"kind": "rect_tube", "width": "60 mm", "height": "60 mm", "wall": "3 mm"}}});
            if marked {
                member["equal_piece_by_place"] = json!(true);
            }
            file["features"].as_array_mut().unwrap().push(member);
        }
        let opened = crate::format::read(&file.to_string()).unwrap();
        assert_eq!(opened.features.iter().map(|f| f.equal_piece_by_place).collect::<Vec<_>>(), [false, false, true]);
        let saved: serde_json::Value = serde_json::from_str(&opened.to_json()).unwrap();
        assert!(saved["features"][1].get("equal_piece_by_place").is_none(), "{saved}");
        assert_eq!(saved["features"][2]["equal_piece_by_place"], true);
        assert_eq!(crate::format::read(&opened.to_json()).unwrap().features, opened.features);
    }
}
