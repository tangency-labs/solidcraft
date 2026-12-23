//! A Remove feature that opening a design adds, to take away what this version's rebuild left
//! beside a body kept as it was saved, is saved with `added_by_open: true` (#38071). When it
//! builds, a body of its list that is gone already is no error; the bodies that are there are
//! taken away. An older design opens without the mark, so its Remove features fail on a missing
//! body as before, whoever added them: nothing in it says which. The last release warns about the
//! newer format number, keeps the mark it can't read, and still shows an error on such a step
//! whose body is gone.

#[cfg(test)]
mod tests {
    use crate::{BodyName, FeatureKind};

    /// The mark is saved on the Remove feature an open adds, on no other, and is read back.
    #[test]
    fn added_by_open_is_saved_only_on_the_remove_an_open_added() {
        let mut d = crate::Document::new("A");
        let own = FeatureKind::Remove { bodies: vec![BodyName("A".into())], body_features: Vec::new() };
        d.add_feature(own, Some("Own")).unwrap();
        d.add_remove_for_open(vec![BodyName("B".into())], "Remove B").unwrap();
        let saved: serde_json::Value = serde_json::from_str(&d.to_json()).unwrap();
        assert!(saved["features"][0].get("added_by_open").is_none(), "{saved}");
        assert_eq!(saved["features"][1]["added_by_open"], true);
        let again = crate::format::read(&d.to_json()).unwrap();
        assert_eq!(again.features.iter().map(|f| f.added_by_open).collect::<Vec<_>>(), [false, true]);
        assert_eq!(again.features, d.features);
    }
}
