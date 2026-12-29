//! A Mirror of bodies saves `remove_originals: true` when it takes the mirrored bodies away and
//! leaves their copies alone (#25943). It is not saved when off, so an older design, which has no
//! such field, keeps its originals and builds as before: no step is needed. The last release
//! opens a design that has the field with a warning about the newer format, ignores the field and
//! shows the originals beside their copies.

#[cfg(test)]
mod tests {
    use serde_json::json;

    /// A Mirror that removes its originals is saved and opened with the mark; one that keeps them
    /// saves none, and a design saved before the change opens with its originals kept.
    #[test]
    fn the_mark_is_saved_only_on_mirrors_that_remove_their_originals() {
        let mut file: serde_json::Value = serde_json::from_str(&crate::Document::new("A").to_json()).unwrap();
        let mirror = |id: u64, name: &str| {
            json!({"id": id, "name": name, "suppressed": false, "type": "mirror", "features": [], "bodies": ["Body1"],
                   "plane": {"type": "origin", "name": "YZ"}})
        };
        let mut newer = mirror(2, "Mirror2");
        newer["remove_originals"] = json!(true);
        file["features"] = json!([mirror(1, "Mirror1"), newer]);
        let opened = crate::format::read(&file.to_string()).unwrap();
        let removes = |d: &crate::Document| -> Vec<bool> {
            d.features.iter().map(|f| matches!(f.kind, crate::FeatureKind::Mirror { remove_originals: true, .. })).collect()
        };
        assert_eq!(removes(&opened), [false, true]);
        let saved: serde_json::Value = serde_json::from_str(&opened.to_json()).unwrap();
        let features = saved["features"].as_array().unwrap();
        assert!(features[0].get("remove_originals").is_none(), "{saved}");
        assert_eq!(features[1]["remove_originals"], true);
        assert_eq!(crate::format::read(&opened.to_json()).unwrap().features, opened.features);
    }
}
