//! A Fillet made by this build saves `keeps_split_lines: true` (#37950): where a line that splits a
//! flat face ends on the rounded edge, the round leaves the two faces two. Builds before joined
//! them into one face with the name the face had before it was split, and features made on that
//! face were saved with that name. No step is needed: a Fillet saved without the field (every older
//! design) goes on joining them, so it builds as before and later features find their faces. The
//! last release opens a design that has the field with a warning about the newer format, ignores
//! the field and joins the faces.

#[cfg(test)]
mod tests {
    use serde_json::json;

    /// A Fillet that has the mark saves it and opens with it again; one without it saves none and
    /// opens without it, as a design saved before the change does.
    #[test]
    fn the_mark_is_saved_only_on_fillets_that_have_it() {
        let d = crate::Document::new("A");
        let mut file: serde_json::Value = serde_json::from_str(&d.to_json()).unwrap();
        let feature = |id: u64, name: &str| {
            json!({"id": id, "name": name, "suppressed": false, "type": "fillet", "edges": [[1.0, 2.0, 3.0]],
                   "radius": "1", "param_names": []})
        };
        let mut newer = feature(2, "Fillet2");
        newer["keeps_split_lines"] = json!(true);
        file["features"] = json!([feature(1, "Fillet1"), newer]);
        let opened = crate::format::read(&file.to_string()).unwrap();
        let marked: Vec<_> = opened.features.iter().map(|f| (f.name.as_str(), f.keeps_split_lines)).collect();
        assert_eq!(marked, [("Fillet1", false), ("Fillet2", true)]);
        let saved: serde_json::Value = serde_json::from_str(&opened.to_json()).unwrap();
        let features = saved["features"].as_array().unwrap();
        assert!(features[0].get("keeps_split_lines").is_none(), "{saved}");
        assert_eq!(features[1]["keeps_split_lines"], true);
        let again = crate::format::read(&opened.to_json()).unwrap();
        assert_eq!(again.features, opened.features);
    }
}
