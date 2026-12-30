//! A design can hold a `relief_groove` feature (#36469): a relief groove turned into a shaft at a picked shoulder
//! edge (`edge`, found again by the feature's `edge_names` and `edge_refs`, as a fillet's edges are; `body` where it
//! names one). It saves the keywords `form` (`E`, `F`, `G` or `H`), `load` (`normal` or `fatigue`), `standard` with
//! its edition (`iso_18388_2016`) and `designation` (`din_509` or `iso_18388`, the name the designation starts
//! with), the size by name (`size`; left out, the size the shaft's diameter takes), and the numbers given instead of
//! the size's (`radius`, `depth`, `width`, `face_depth`), each kept as an expression. Older designs have no such
//! feature, so nothing in them is rewritten. The last release opens a design that has one with a warning about the
//! newer format, keeps the feature as raw data it cannot read, and saves it back as it was
//! (`crates/doc/src/newer_file.rs`).

#[cfg(test)]
mod tests {
    use serde_json::json;

    use crate::relief_groove::{GrooveDesignation, GrooveForm, GrooveLoad, GrooveStandard};

    /// A Relief Groove opens with its pick, its keywords and its numbers as they were saved, and saves them again
    /// as they were. One saved with only its edge opens with the defaults: form E, normal loads, ISO 18388:2016, a
    /// DIN 509 designation, and no size, so the size the diameter takes.
    #[test]
    fn a_relief_groove_opens_as_it_was_saved() {
        let d = crate::Document::new("A");
        let mut file: serde_json::Value = serde_json::from_str(&d.to_json()).unwrap();
        let full = json!({"id": 1, "name": "Relief Groove1", "suppressed": false, "type": "relief_groove", "edge": [15.0, 0.0, 40.0],
            "body": "Shaft", "form": "F", "load": "fatigue", "standard": "iso_18388_2016", "designation": "iso_18388",
            "size": "1.2x0.2", "radius": "1.3 mm", "depth": "0.2", "width": "2.5", "face_depth": "0.1"});
        let plain = json!({"id": 2, "name": "Relief Groove2", "suppressed": false, "type": "relief_groove", "edge": [15.0, 0.0, 40.0]});
        file["features"] = json!([full, plain]);
        let opened = crate::format::read(&file.to_string()).unwrap();
        let kinds: Vec<&crate::FeatureKind> = opened.features.iter().map(|f| &f.kind).collect();
        let crate::FeatureKind::ReliefGroove { size, radius, face_depth, form, load, standard, designation, body, .. } = kinds[0] else {
            panic!("{:?}", kinds[0])
        };
        assert_eq!((size.as_deref(), radius.as_deref(), face_depth.as_deref()), (Some("1.2x0.2"), Some("1.3 mm"), Some("0.1")));
        assert_eq!(
            (*form, *load, *standard, *designation),
            (GrooveForm::F, GrooveLoad::Fatigue, GrooveStandard::Iso18388_2016, GrooveDesignation::Iso18388)
        );
        assert_eq!(body.as_deref(), Some("Shaft"));
        let crate::FeatureKind::ReliefGroove { size: None, radius: None, form, load, standard, designation, .. } = kinds[1] else {
            panic!("{:?}", kinds[1])
        };
        assert_eq!(
            (*form, *load, *standard, *designation),
            (GrooveForm::E, GrooveLoad::Normal, GrooveStandard::Iso18388_2016, GrooveDesignation::Din509)
        );
        let saved: serde_json::Value = serde_json::from_str(&opened.to_json()).unwrap();
        assert_eq!(saved["features"][1]["standard"], "iso_18388_2016", "the standard and its edition are always saved: {saved}");
        assert_eq!(saved["features"][1].get("size"), None, "no size is saved as none: {saved}");
        let again = crate::format::read(&opened.to_json()).unwrap();
        assert_eq!(again.features, opened.features);
    }
}
