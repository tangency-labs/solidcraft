//! A Surface Extrude, Revolve or Sweep made by this build saves `sheet_end_order: true` (#43236):
//! the free edges of its walls that start at the profile are numbered by what they are in the sweep
//! (its start, its end, the lines that leave the profile), so the faces Thicken makes from them
//! keep their names when the sheet turns or its direction is reversed. Builds before numbered them
//! by where they lie: a sketch on one end of a thickened sheet moved to the other. No step is
//! needed: a feature saved without the field (every older design) numbers them by where they lie,
//! as its stored names mean, so it builds as before. The last release opens a design that has the
//! field with a warning about the newer format, ignores the field and numbers them by where they
//! lie, so a reference to such a face can find another end there.

#[cfg(test)]
mod tests {
    use serde_json::json;

    /// A Surface Extrude that has the mark saves it and opens with it again; one without it saves
    /// none and opens without it, as a design saved before the change does.
    #[test]
    fn the_mark_is_saved_only_on_sheets_that_have_it() {
        let mut file: serde_json::Value = serde_json::from_str(&crate::Document::new("A").to_json()).unwrap();
        let feature = |id: u64, name: &str| {
            json!({"id": id, "name": name, "suppressed": false, "type": "surface_extrude", "sketch": 1, "curves": ["l1"],
                   "extent": {"distance": "10", "direction": "positive"}, "param_names": []})
        };
        let mut newer = feature(3, "SurfaceExtrude2");
        newer["sheet_end_order"] = json!(true);
        file["features"] = json!([feature(2, "SurfaceExtrude1"), newer]);
        let opened = crate::format::read(&file.to_string()).unwrap();
        let marked = |d: &crate::Document| d.features.iter().map(|f| f.sheet_end_order).collect::<Vec<_>>();
        assert_eq!(marked(&opened), [false, true]);
        let saved: serde_json::Value = serde_json::from_str(&opened.to_json()).unwrap();
        assert!(saved["features"][0].get("sheet_end_order").is_none(), "{saved}");
        assert_eq!(saved["features"][1]["sheet_end_order"], true);
        assert_eq!(crate::format::read(&opened.to_json()).unwrap().features, opened.features);
    }
}
