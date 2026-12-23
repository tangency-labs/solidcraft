//! An `Import` feature made by this build saves `supplemental_left_out: true` (#37224): what only
//! a `CONSTRUCTIVE_GEOMETRY_REPRESENTATION` refers to in the embedded STEP text (construction
//! planes and the like) is read as no body. Older designs have no such field, so nothing in them
//! is rewritten and they keep every body they were saved with. The last release opens a design
//! that has it with a warning about the newer format, reads that geometry as bodies as it did,
//! keeps the field it cannot read and saves it back as it was (`crates/doc/src/newer_file.rs`).

#[cfg(test)]
mod tests {
    use serde_json::json;

    /// An Import that has the mark saves it and opens with it again; one without it saves none
    /// and opens without it, as a design saved before the change does.
    #[test]
    fn supplemental_left_out_is_saved_only_on_imports_that_have_it() {
        let d = crate::Document::new("A");
        let mut file: serde_json::Value = serde_json::from_str(&d.to_json()).unwrap();
        let feature = |id: u64, name: &str| {
            json!({
                "id": id,
                "name": name,
                "suppressed": false,
                "type": "import",
                "file": "block.step",
                "step": "ISO-10303-21;\nEND-ISO-10303-21;",
                "param_names": []
            })
        };
        let mut newer = feature(2, "Import2");
        newer["supplemental_left_out"] = json!(true);
        file["features"] = json!([feature(1, "Import1"), newer]);
        let opened = crate::format::read(&file.to_string()).unwrap();
        let marked = |d: &crate::Document| d.features.iter().map(|f| (f.name.clone(), f.supplemental_left_out)).collect::<Vec<_>>();
        assert_eq!(marked(&opened), [("Import1".to_string(), false), ("Import2".to_string(), true)]);
        let saved: serde_json::Value = serde_json::from_str(&opened.to_json()).unwrap();
        let features = saved["features"].as_array().unwrap();
        assert!(features[0].get("supplemental_left_out").is_none(), "{saved}");
        assert_eq!(features[1]["supplemental_left_out"], true);
        let again = crate::format::read(&opened.to_json()).unwrap();
        assert_eq!(again.features, opened.features);
    }
}
