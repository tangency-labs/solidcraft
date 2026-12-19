//! A cut made by this build saves `name_kept_by` (#29302): `[]` until it first splits a body. If it
//! then splits one body, the id of the feature that made the body and the least name of the faces
//! it cut on the piece that kept the body's name, its largest piece (`[[id, "name"]]`, at most one
//! entry); from then on the name stays on that piece, whatever an upstream edit does to the sizes.
//! If it first splits several bodies, or one of several bodies one feature made, the field is
//! dropped and the cut names their pieces by their faces. Older designs have no such field, and their cuts keep naming pieces by their faces
//! (`lineage::order_lumps`), as their stored names mean, so no step is needed. The last release
//! opens a design that has the field with a warning about the newer format, ignores the field and
//! may give the name to the piece its own order picks.

#[cfg(test)]
mod tests {
    use serde_json::json;

    /// A cut that has a record (empty, not chosen yet) saves it and opens with it again; one
    /// without saves none and opens without it, as a design saved before the change does.
    #[test]
    fn the_record_is_saved_only_on_cuts_that_have_it() {
        let d = crate::Document::new("A");
        let mut file: serde_json::Value = serde_json::from_str(&d.to_json()).unwrap();
        let feature = |id: u64, name: &str| {
            json!({"id": id, "name": name, "suppressed": false, "type": "box", "operation": "cut",
                   "corner": [0.0, 0.0, 0.0], "length": "1 mm", "width": "1 mm", "height": "1 mm", "param_names": []})
        };
        let mut chosen = feature(3, "Cut3");
        chosen["name_kept_by"] = json!([[1, "F3:face:0"]]);
        let mut newer = feature(2, "Cut2");
        newer["name_kept_by"] = json!([]);
        file["features"] = json!([feature(1, "Cut1"), newer, chosen]);
        let opened = crate::format::read(&file.to_string()).unwrap();
        let records = |d: &crate::Document| d.features.iter().map(|f| f.name_kept_by.clone()).collect::<Vec<_>>();
        assert_eq!(records(&opened), [None, Some(vec![]), Some(vec![(1, "F3:face:0".to_string())])]);
        let saved: serde_json::Value = serde_json::from_str(&opened.to_json()).unwrap();
        let features = saved["features"].as_array().unwrap();
        assert!(features[0].get("name_kept_by").is_none(), "{saved}");
        assert_eq!(features[1]["name_kept_by"], json!([]));
        assert_eq!(features[2]["name_kept_by"], json!([[1, "F3:face:0"]]));
        let again = crate::format::read(&opened.to_json()).unwrap();
        assert_eq!(again.features, opened.features);
    }
}
