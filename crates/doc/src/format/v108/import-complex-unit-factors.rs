//! An `Import` feature made by this build, or read again by Update Links, saves
//! `complex_unit_factors: true` (#33773): a length or angle unit of its STEP text whose conversion
//! factor is a complex instance is read at its real size. Older designs have no such field, so
//! nothing in them is rewritten and their parts keep the size they had (an inch written so was
//! read as 1 mm), also where a later step scales the part to correct it. The last release opens a
//! design that has it with a warning about the newer format, reads such a unit as it did, keeps
//! the field it cannot read and saves it back as it was (`crates/doc/src/newer_file.rs`).

#[cfg(test)]
mod tests {
    use serde_json::json;

    /// An Import that has the mark saves it and opens with it again; one without it saves none
    /// and opens without it, as a design saved before the change does.
    #[test]
    fn complex_unit_factors_is_saved_only_on_imports_that_have_it() {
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
                "closed_surface_models": true,
                "param_names": []
            })
        };
        let mut newer = feature(2, "Import2");
        newer["complex_unit_factors"] = json!(true);
        file["features"] = json!([feature(1, "Import1"), newer]);
        let opened = crate::format::read(&file.to_string()).unwrap();
        let marked = |d: &crate::Document| d.features.iter().map(|f| (f.name.clone(), f.complex_unit_factors)).collect::<Vec<_>>();
        assert_eq!(marked(&opened), [("Import1".to_string(), false), ("Import2".to_string(), true)]);
        let saved: serde_json::Value = serde_json::from_str(&opened.to_json()).unwrap();
        let features = saved["features"].as_array().unwrap();
        assert!(features[0].get("complex_unit_factors").is_none(), "{saved}");
        assert_eq!(features[1]["complex_unit_factors"], true);
        let again = crate::format::read(&opened.to_json()).unwrap();
        assert_eq!(again.features, opened.features);
    }
}
