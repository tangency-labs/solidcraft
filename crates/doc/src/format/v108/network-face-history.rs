//! A Boundary Surface through a curve network (`surface_network`) made by this build saves
//! `network_face_history: true`, and names its face from history, by its place
//! (`F<feature>:face:0`): the name is exact, so Create Sketch attaches a sketch to a flat one, and
//! it follows the face when a parameter moves it. Builds before named that face from geometry: the
//! same name where it lies on no other body, else the name of the other body's face it lies on
//! (`F1:+z` for a sheet on a box's top), which later features' stored names may hold. No step is
//! needed: a feature saved without the field (every older design) names its face from geometry,
//! as its stored names mean, so it builds as before. The last release opens a design that has the
//! field with a warning about the newer format, ignores the field and names that face from
//! geometry.

#[cfg(test)]
mod tests {
    use serde_json::json;

    /// A Boundary Surface through a curve network that has the mark saves it and opens with it
    /// again; one without it saves none and opens without it, as a design saved before the change
    /// does.
    #[test]
    fn the_mark_is_saved_only_on_boundary_networks_that_have_it() {
        let d = crate::Document::new("A");
        let mut file: serde_json::Value = serde_json::from_str(&d.to_json()).unwrap();
        let feature = |id: u64, name: &str| {
            json!({"id": id, "name": name, "suppressed": false, "type": "surface_network",
                   "u": [{"curves": ["l1"], "sketch": 9}, {"curves": ["l3"], "sketch": 9}],
                   "v": [{"curves": ["l2"], "sketch": 9}, {"curves": ["l4"], "sketch": 9}]})
        };
        let mut newer = feature(2, "Boundary2");
        newer["network_face_history"] = json!(true);
        file["features"] = json!([feature(1, "Boundary1"), newer]);
        let opened = crate::format::read(&file.to_string()).unwrap();
        let marked = |d: &crate::Document| d.features.iter().map(|f| (f.name.clone(), f.network_face_history)).collect::<Vec<_>>();
        assert_eq!(marked(&opened), [("Boundary1".to_string(), false), ("Boundary2".to_string(), true)]);
        let saved: serde_json::Value = serde_json::from_str(&opened.to_json()).unwrap();
        let features = saved["features"].as_array().unwrap();
        assert!(features[0].get("network_face_history").is_none(), "{saved}");
        assert_eq!(features[1]["network_face_history"], true);
        let again = crate::format::read(&opened.to_json()).unwrap();
        assert_eq!(again.features, opened.features);
    }
}
