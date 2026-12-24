//! A Draft made by this build saves `rounds_follow: true` (tangency-labs/solidcore#3754): a full
//! round between its drafted walls (a rib's half-round top) follows them, given a new round
//! tangent to both, and where that draft fails it is drafted again with the round kept. Builds
//! before kept every such round as it was, with a crease on each side of it. No step is needed: a
//! Draft saved without the field (every older design) keeps its full rounds as they are, so a later
//! step on those creases (a Fillet or a Chamfer of them) still finds them and the design builds as
//! it did. The last release opens a design that has the field with a warning about the newer
//! format, ignores the field and drafts with the rounds kept.

#[cfg(test)]
mod tests {
    use serde_json::json;

    /// A Draft that has the mark saves it and opens with it again; one without it saves none and
    /// opens without it, as a design saved before the change does.
    #[test]
    fn the_mark_is_saved_only_on_drafts_that_have_it() {
        let d = crate::Document::new("A");
        let mut file: serde_json::Value = serde_json::from_str(&d.to_json()).unwrap();
        let feature = |id: u64, name: &str| {
            json!({"id": id, "name": name, "suppressed": false, "type": "draft", "faces": [[5, 1, 1]], "angle": "2 deg",
                   "neutral": {"type": "origin", "name": "XY"}, "pull": [0, 0, 1], "param_names": []})
        };
        let mut newer = feature(2, "Draft2");
        newer["rounds_follow"] = json!(true);
        file["features"] = json!([feature(1, "Draft1"), newer]);
        let opened = crate::format::read(&file.to_string()).unwrap();
        let marked = |d: &crate::Document| {
            d.features
                .iter()
                .map(|f| (f.name.clone(), matches!(f.kind, crate::FeatureKind::Draft { rounds_follow: true, .. })))
                .collect::<Vec<_>>()
        };
        assert_eq!(marked(&opened), [("Draft1".to_string(), false), ("Draft2".to_string(), true)]);
        let saved: serde_json::Value = serde_json::from_str(&opened.to_json()).unwrap();
        let features = saved["features"].as_array().unwrap();
        assert!(features[0].get("rounds_follow").is_none(), "{saved}");
        assert_eq!(features[1]["rounds_follow"], true);
        let again = crate::format::read(&opened.to_json()).unwrap();
        assert_eq!(again.features, opened.features);
    }
}
