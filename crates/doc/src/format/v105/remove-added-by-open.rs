//! A Remove feature that opening a design adds, to take away what this version's rebuild left
//! beside a body kept as it was saved, is saved with `added_by_open`, a copy of its list of bodies
//! (#38071). When it builds, a body of its list that is gone already is no error; the bodies that
//! are there are taken away. An older design opens without the mark, so its Remove features fail on a missing
//! body as before, whoever added them: nothing in it says which. The last release warns about the
//! newer format number, keeps the mark it can't read, and still shows an error on such a step
//! whose body is gone. When its user changes the bodies of the step there, the mark no longer
//! lists the same ones, and the step opens here without it, as one the user made.

#[cfg(test)]
mod tests {
    use crate::{BodyName, FeatureKind};

    /// The mark is saved on the Remove feature an open adds, on no other, and is read back.
    #[test]
    fn added_by_open_is_saved_only_on_the_remove_an_open_added() {
        let mut d = crate::Document::new("A");
        let own = FeatureKind::Remove { bodies: vec![BodyName("A".into())], body_features: Vec::new(), occurrences: Vec::new() };
        d.add_feature(own, Some("Own")).unwrap();
        d.add_remove_for_open(vec![BodyName("B".into())], "Remove B").unwrap();
        let saved: serde_json::Value = serde_json::from_str(&d.to_json()).unwrap();
        assert!(saved["features"][0].get("added_by_open").is_none(), "{saved}");
        assert_eq!(saved["features"][1]["added_by_open"], serde_json::json!(["B"]));
        let again = crate::format::read(&d.to_json()).unwrap();
        assert_eq!(again.features.iter().map(|f| f.added_by_open.is_some()).collect::<Vec<_>>(), [false, true]);
        assert_eq!(again.features, d.features);
    }

    /// A version that doesn't know the mark keeps it as it was when its user changes the bodies of
    /// the step: they are the user's choice, so the mark is gone. Bodies changed by this version
    /// (a rename, a piece split off) are saved in it.
    #[test]
    fn added_by_open_goes_when_an_older_version_changed_the_bodies() {
        let mut d = crate::Document::new("A");
        let id = d.add_remove_for_open(vec![BodyName("B".into())], "Remove B").unwrap();
        let mut saved: serde_json::Value = serde_json::from_str(&d.to_json()).unwrap();
        saved["features"][0]["bodies"] = serde_json::json!(["B", "C"]);
        let edited = crate::format::read(&saved.to_string()).unwrap();
        assert_eq!(edited.features[0].added_by_open, None);

        if let Some(FeatureKind::Remove { bodies, .. }) = d.feature_mut(id).map(|f| &mut f.kind) {
            bodies.push(BodyName("B (2)".into()));
        }
        let again = crate::format::read(&d.to_json()).unwrap();
        assert!(again.features[0].added_by_open.is_some());
        assert_eq!(again.features, d.features);
    }
}
