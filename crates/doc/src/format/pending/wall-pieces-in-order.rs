//! The pieces of a round wall that stand in one row are numbered in their order round its axis
//! (#45240), from the gap in the wall: `F2:side#1`, `F2:side#2`. Builds before numbered them along the
//! world axis they spread furthest on, so a boss moved round a disc took a fillet beside it to its
//! other side. A feature with an operation (join, cut and so on), a Combine or
//! a Hole saves `wall_pieces_in_order: true` when it is made. A wall in several stretches (two bosses
//! on one disc) keeps the numbers along the world axis, and so do the walls it borders. Once something
//! refers to a piece of a round wall numbered so, the `piece_axes` of such a feature have an entry for
//! the wall on a body without two flat faces that are not parallel as well, with no `faces`: the wall
//! stays numbered along its spread, as builds before read such an entry too. No
//! step is needed: a feature saved without the field (every older design) keeps the old numbers,
//! which its stored names mean. The last release opens a design that has the field with a warning
//! about the newer format, ignores the field, and can number two such pieces the other way round.

#[cfg(test)]
mod tests {
    use serde_json::json;

    /// A feature that has the mark saves it and opens with it again; one without it saves none and
    /// opens without it, as a design saved before the change does.
    #[test]
    fn the_mark_is_saved_only_on_features_that_have_it() {
        let mut d = crate::Document::new("A");
        for name in ["Older", "Newer"] {
            let sketch = crate::FeatureKind::Sketch { plane: crate::PlaneRef::Origin { name: "XY".into() }, sketch: solidcraft_sketch::Sketch::new() };
            d.add_feature(sketch, Some(name)).unwrap();
        }
        d.features[1].wall_pieces_in_order = true;
        let saved: serde_json::Value = serde_json::from_str(&d.to_json()).unwrap();
        assert!(saved["features"][0].get("wall_pieces_in_order").is_none(), "{saved}");
        assert_eq!(saved["features"][1]["wall_pieces_in_order"], json!(true));
        assert_eq!(crate::format::read(&d.to_json()).unwrap().features, d.features);
    }
}
