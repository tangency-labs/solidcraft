//! A Patch of a sketch made by this build saves `edges_along: true` (#37049), and names each of its
//! edges by the sketch curve it runs along (`F2:along:l3|F2:face:0`), and with it the wall Thicken
//! makes there (`F3:blend(F2:along:l3|F2:face:0)`). Builds before told the edges apart by a number for
//! where they lie (`F2:face:0~3`), which an edit of the sketch could give to another edge: a round
//! moved to another side. A Patch saved without the field (every older design) keeps the numbers, as
//! the names stored after it mean, so it builds as before and no step is needed. It doesn't get the
//! field when it is edited either: an assembly that links the design and a drawing file of its own
//! hold names made from the numbers too, and the design can't see those files. A Patch with the field
//! that is given body edges in place of its sketch loses it, as those edges are numbered. The last
//! release opens a design that has the field with a warning about the newer format and ignores the
//! field. It does not find an edge or a wall by such a name: a round there fails and asks for its edge
//! again, an extension takes the edge at the picked point.

#[cfg(test)]
mod tests {
    use serde_json::json;

    /// A Patch that has the mark saves it and opens with it again; one without it saves none and
    /// opens without it, as a design saved before the change does.
    #[test]
    fn the_mark_is_saved_only_on_patches_that_have_it() {
        let mut file: serde_json::Value = serde_json::from_str(&crate::Document::new("A").to_json()).unwrap();
        let feature = |id: u64| json!({"id": id, "name": format!("Patch{id}"), "suppressed": false, "type": "patch", "sketch": 9});
        let mut newer = feature(2);
        newer["edges_along"] = json!(true);
        file["features"] = json!([feature(1), newer]);
        let opened = crate::format::read(&file.to_string()).unwrap();
        let marked = |d: &crate::Document| d.features.iter().map(|f| f.edges_along).collect::<Vec<_>>();
        assert_eq!(marked(&opened), [false, true]);
        let saved: serde_json::Value = serde_json::from_str(&opened.to_json()).unwrap();
        assert!(saved["features"][0].get("edges_along").is_none(), "{saved}");
        assert_eq!(saved["features"][1]["edges_along"], true);
        assert_eq!(crate::format::read(&opened.to_json()).unwrap().features, opened.features);
    }
}
