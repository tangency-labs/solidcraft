//! A design can hold a `keyway` feature (#37696): a parallel key's seat cut into a picked shaft (`shaft`),
//! from the end its start face lies at (`shaft_start`), and its keyway cut into a picked bore (`bore`), or
//! both with one size and one angle. It saves the standard (`standard`, `din6885_1`), the size by name
//! (`size`; left out, the size the diameter takes), the numbers given instead of the size's (`width`,
//! `shaft_depth`, `hub_depth`), the keyseat's `length` and `offset`, the `angle`, each kept as an expression,
//! and the keywords `ends` and `hub_fit`. Older designs have no such feature, so nothing in them is
//! rewritten. The last release opens a design that has one with a warning about the newer format, keeps the
//! feature as raw data it cannot read, and saves it back as it was (`crates/doc/src/newer_file.rs`).

#[cfg(test)]
mod tests {
    use serde_json::json;

    use crate::keyway::{HubFit, KeyEnds, KeyStandard};

    /// A Keyway opens with its picks, its keywords and its numbers as they were saved, and saves them again as
    /// they were. One saved with only a shaft and a length opens with the defaults: the one standard, rounded
    /// ends, the clearance fit, and no size, so the size the diameter takes.
    #[test]
    fn a_keyway_opens_as_it_was_saved() {
        let d = crate::Document::new("A");
        let mut file: serde_json::Value = serde_json::from_str(&d.to_json()).unwrap();
        let full = json!({"id": 1, "name": "Keyway1", "suppressed": false, "type": "keyway", "shaft": [10.0, 0.0, 2.0],
            "shaft_start": [5.0, 0.0, 0.0], "bore": [10.0, 0.0, 20.0], "standard": "din6885_1", "size": "6x6", "length": "25 mm",
            "offset": "8", "angle": "90 deg", "ends": "open_start", "hub_fit": "interference"});
        let plain = json!({"id": 2, "name": "Keyway2", "suppressed": false, "type": "keyway", "shaft": [10.0, 0.0, 2.0], "length": "25"});
        file["features"] = json!([full, plain]);
        let opened = crate::format::read(&file.to_string()).unwrap();
        let kinds: Vec<&crate::FeatureKind> = opened.features.iter().map(|f| &f.kind).collect();
        let crate::FeatureKind::Keyway { size, length, angle, ends, hub_fit, standard, .. } = kinds[0] else { panic!("{:?}", kinds[0]) };
        assert_eq!((size.as_deref(), length.as_deref(), angle.as_deref()), (Some("6x6"), Some("25 mm"), Some("90 deg")));
        assert_eq!((*ends, *hub_fit, *standard), (KeyEnds::OpenStart, HubFit::Interference, KeyStandard::Din6885Part1));
        let crate::FeatureKind::Keyway { size: None, bore: None, ends, hub_fit, .. } = kinds[1] else { panic!("{:?}", kinds[1]) };
        assert_eq!((*ends, *hub_fit), (KeyEnds::Rounded, HubFit::Clearance));
        let saved: serde_json::Value = serde_json::from_str(&opened.to_json()).unwrap();
        assert_eq!(saved["features"][0]["standard"], "din6885_1", "{saved}");
        assert_eq!(saved["features"][1].get("size"), None, "no size is saved as none: {saved}");
        let again = crate::format::read(&opened.to_json()).unwrap();
        assert_eq!(again.features, opened.features);
    }
}
