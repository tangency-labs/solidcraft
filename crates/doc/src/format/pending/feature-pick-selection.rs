//! A feature that takes its edges or faces from a named selection saves the selection's name in
//! `pick_selection` (#40203), next to the picks and their names, which it has as a feature with
//! picked ones has them. No step is needed: a feature saved without the field (every older design)
//! has edges and faces picked one by one and builds as before, and a design without links saves as
//! before. A link to a selection the design hasn't got is dropped as it opens; an empty name, a link that
//! ended while every edge or face was gone, stays, so the feature still changes nothing. The last release
//! opens a design that has the field with a warning about the newer format, ignores the field and
//! keeps the picks: the same body, but there a later change of the selection does not reach the
//! feature, and an edge or face that is gone fails it instead of being skipped.

#[cfg(test)]
mod tests {
    use serde_json::json;

    /// The link is saved, opens again, and is left out by a feature that has none; one to a
    /// selection the design hasn't got opens as picked edges.
    #[test]
    fn the_link_is_saved_only_where_there_is_one_and_needs_its_selection() {
        let d = crate::Document::new("A");
        let mut file: serde_json::Value = serde_json::from_str(&d.to_json()).unwrap();
        let chamfer = |id: u64, link: Option<&str>| {
            let mut f = json!({"id": id, "name": format!("Chamfer{id}"), "suppressed": false, "type": "chamfer",
                "edges": [[0.0, 0.0, 0.0]], "distance": "2 mm", "edge_names": ["F1:-x|F1:-y"]});
            if let Some(name) = link {
                f["pick_selection"] = json!(name);
            }
            f
        };
        file["features"] = json!([chamfer(1, None), chamfer(2, Some("Rim")), chamfer(3, Some("Gone")), chamfer(4, Some(""))]);
        file["named_selections"] = json!([{"name": "Rim", "items": []}]);
        let opened = crate::Document::from_json(&file.to_string()).unwrap();
        let links = |d: &crate::Document| d.features.iter().map(|f| f.pick_selection.clone()).collect::<Vec<_>>();
        assert_eq!(links(&opened), [None, Some("Rim".to_string()), None, Some(String::new())]);
        assert_eq!(opened.features[2].edge_names, ["F1:-x|F1:-y"], "the edges stay");
        let saved: serde_json::Value = serde_json::from_str(&opened.to_json()).unwrap();
        let features = saved["features"].as_array().unwrap();
        assert!(features[0].get("pick_selection").is_none(), "{saved}");
        assert_eq!(features[1]["pick_selection"], "Rim");
        assert_eq!(crate::Document::from_json(&opened.to_json()).unwrap().features, opened.features);
    }
}
