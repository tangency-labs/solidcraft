//! A Tab and Slot made by this build saves `plate_face_history: true` (#26957), and its plates
//! keep the face history of the cuts that make them: a face the feature only notches, or leaves
//! as it was, keeps the name it had. Builds before named every face of a plate the feature changed
//! from geometry, which did not find every face again: after tab-root reliefs one face of the tab
//! plate took an index name (`F5:face:18`), and a round picked on it was lost when a length
//! changed. No step is needed: a Tab and Slot saved without the field (every older design) names
//! its changed plates from geometry, as its stored names mean, so it builds as before. The last
//! release opens a design that has the field with a warning about the newer format, ignores the
//! field and names that feature's plates from geometry.

#[cfg(test)]
mod tests {
    use serde_json::json;

    /// A Tab and Slot that has the mark saves it and opens with it again; one without it saves
    /// none and opens without it, as a design saved before the change does.
    #[test]
    fn the_mark_is_saved_only_on_tab_and_slots_that_have_it() {
        let d = crate::Document::new("A");
        let mut file: serde_json::Value = serde_json::from_str(&d.to_json()).unwrap();
        let older_id = 1;
        let newer_id = 2;
        let feature = |id: u64, name: &str| {
            json!({"id": id, "name": name, "suppressed": false, "type": "tab_slot",
                   "tab_plates": [{"key": 1, "body": "Wall"}], "slot_plates": [{"key": 2, "body": "Bottom"}], "next_plate_key": 3,
                   "clearance": "0.1", "param_names": []})
        };
        let mut newer = feature(newer_id, "TabSlot2");
        newer["plate_face_history"] = json!(true);
        file["features"] = json!([feature(older_id, "TabSlot1"), newer]);
        let opened = crate::format::read(&file.to_string()).unwrap();
        let marked = |d: &crate::Document| d.features.iter().map(|f| (f.name.clone(), f.plate_face_history)).collect::<Vec<_>>();
        assert_eq!(marked(&opened), [("TabSlot1".to_string(), false), ("TabSlot2".to_string(), true)]);
        let saved: serde_json::Value = serde_json::from_str(&opened.to_json()).unwrap();
        let features = saved["features"].as_array().unwrap();
        assert!(features[0].get("plate_face_history").is_none(), "{saved}");
        assert_eq!(features[1]["plate_face_history"], true);
        let again = crate::format::read(&opened.to_json()).unwrap();
        assert_eq!(again.features, opened.features);
    }
}
