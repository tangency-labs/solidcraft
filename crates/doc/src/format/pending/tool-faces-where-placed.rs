//! A Split Body, a Solid Sweep or a Tab and Slot (`split`, `solid_sweep`, `tab_slot`) made by this
//! build saves `tool_faces_where_placed: true`, and names the faces it makes after the tool body
//! where that stands, also when its component was moved. Builds before compared the two where they
//! are stored: a face cut by a body of a moved component got a number for a name (`F6:face:3`), or
//! the name of another face of that body, which later features' stored names may hold. No step is
//! needed: a feature saved without the field (every older design) is named as before, as its stored
//! names mean, so it builds as before. Nor is the field saved on a feature made now in front of saved
//! steps whose places lie on the faces they find by its older names (a cut of an older design,
//! deleted and made again). The last release opens a design that has the field with a warning about
//! the newer format, ignores the field and compares the two where they are stored.

#[cfg(test)]
mod tests {
    use serde_json::json;

    /// A Split Body that has the mark saves it and opens with it again; one without it saves none
    /// and opens without it, as a design saved before the change does.
    #[test]
    fn the_mark_is_saved_only_on_splits_that_have_it() {
        let d = crate::Document::new("A");
        let mut file: serde_json::Value = serde_json::from_str(&d.to_json()).unwrap();
        let feature = |id: u64, name: &str| {
            json!({"id": id, "name": name, "suppressed": false, "type": "split", "body": "Block",
                   "plane": {"type": "origin", "name": "YZ"},
                   "tool": {"body": "Sheet", "point": [60.0, 20.0, 1.0]}, "tool_sheet": "body"})
        };
        let mut newer = feature(2, "Split2");
        newer["tool_faces_where_placed"] = json!(true);
        file["features"] = json!([feature(1, "Split1"), newer]);
        let opened = crate::format::read(&file.to_string()).unwrap();
        let marked = |d: &crate::Document| d.features.iter().map(|f| (f.name.clone(), f.tool_faces_where_placed)).collect::<Vec<_>>();
        assert_eq!(marked(&opened), [("Split1".to_string(), false), ("Split2".to_string(), true)]);
        let saved: serde_json::Value = serde_json::from_str(&opened.to_json()).unwrap();
        let features = saved["features"].as_array().unwrap();
        assert!(features[0].get("tool_faces_where_placed").is_none(), "{saved}");
        assert_eq!(features[1]["tool_faces_where_placed"], true);
        let again = crate::format::read(&opened.to_json()).unwrap();
        assert_eq!(again.features, opened.features);
    }
}
