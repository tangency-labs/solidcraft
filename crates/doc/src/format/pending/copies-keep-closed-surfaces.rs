//! A Pattern, a Mirror of features, a Move with Copy and a transfer to another component save
//! `keeps_closed_surfaces: true` when they are made (#39649): the bodies they make of a closed
//! surface body are closed surface bodies, as it is, until Stitch makes solids of them. Older
//! designs have no such field, so nothing in them is rewritten and those features make the closed
//! solids they made, which later cuts and joins may use; an edit keeps it so. The last release
//! opens a design that has it with a warning about the newer format, makes solids of those bodies
//! as it did, keeps the field it cannot read and saves it back as it was.

#[cfg(test)]
mod tests {
    use serde_json::json;

    /// A Move that has the mark saves it and opens with it again; one without it saves none and
    /// opens without it, as a design saved before the change does. One made now has it, if it copies.
    #[test]
    fn keeps_closed_surfaces_is_saved_only_on_features_that_have_it() {
        let d = crate::Document::new("A");
        let mut file: serde_json::Value = serde_json::from_str(&d.to_json()).unwrap();
        let feature = |id: u64, name: &str| {
            json!({
                "id": id,
                "name": name,
                "suppressed": false,
                "type": "move",
                "bodies": ["R"],
                "translate": ["0", "0", "40"],
                "copy": true,
                "param_names": []
            })
        };
        let mut newer = feature(2, "Move2");
        newer["keeps_closed_surfaces"] = json!(true);
        file["features"] = json!([feature(1, "Move1"), newer]);
        file["next_id"] = json!(3);
        let mut opened = crate::format::read(&file.to_string()).unwrap();
        let marked = |d: &crate::Document| d.features.iter().map(|f| (f.name.clone(), f.keeps_closed_surfaces)).collect::<Vec<_>>();
        assert_eq!(marked(&opened), [("Move1".to_string(), false), ("Move2".to_string(), true)]);
        let saved: serde_json::Value = serde_json::from_str(&opened.to_json()).unwrap();
        let features = saved["features"].as_array().unwrap();
        assert!(features[0].get("keeps_closed_surfaces").is_none(), "{saved}");
        assert_eq!(features[1]["keeps_closed_surfaces"], true);
        let again = crate::format::read(&opened.to_json()).unwrap();
        assert_eq!(again.features, opened.features);

        let mut kind = opened.features[0].kind.clone();
        let made = opened.add_feature(kind.clone(), None).unwrap();
        assert!(opened.feature(made).unwrap().keeps_closed_surfaces, "a copy made now");
        if let crate::FeatureKind::Move { copy, .. } = &mut kind {
            *copy = false;
        }
        let made = opened.add_feature(kind, None).unwrap();
        assert!(!opened.feature(made).unwrap().keeps_closed_surfaces, "a Move in place needs no mark");
    }
}
