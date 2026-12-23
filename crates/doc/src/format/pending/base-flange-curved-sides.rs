//! A base flange made by this build saves `curves_name_sides: true` (#29827), and names the side
//! faces on its sketch's arcs, and the walls of the sketch's holes drawn with lines, arcs and
//! circles, after those curves (`F4:side:a1`) whatever folds tilt them, as it already did those on
//! lines. Builds before gave a tilted one a number (`F5:face:8`), so a joint on it was lost when the
//! fold's angle changed. No step is needed: a base flange saved without the field (every older
//! design, one an older build added, and a feature given to `timeline.add` from an older script)
//! keeps the numbers, which names stored with it can hold. The last release opens a design that has
//! the field with a warning about the newer format, ignores the field and names tilted sides by
//! number.

#[cfg(test)]
mod tests {
    use serde_json::json;

    /// A base flange that has the mark saves it and opens with it again; one without it, as in every
    /// older design, opens without it and saves none.
    #[test]
    fn the_mark_is_saved_only_on_base_flanges_that_have_it() {
        let mut d = crate::Document::new("A");
        let outline = crate::FeatureKind::Sketch { plane: crate::PlaneRef::Origin { name: "XY".into() }, sketch: solidcraft_sketch::Sketch::new() };
        let sketch = crate::SketchId(d.add_feature(outline, Some("Outline")).unwrap());
        for name in ["Older", "Newer"] {
            let base = crate::FeatureKind::SheetBase { sketch, profiles: crate::ProfileSel::All, rule: None, flip: false };
            let id = d.add_feature(base, Some(name)).unwrap();
            d.feature_mut(id).unwrap().curves_name_sides = name == "Newer";
        }
        let mut file: serde_json::Value = serde_json::from_str(&d.to_json()).unwrap();
        let saved: Vec<_> = file["features"].as_array().unwrap().iter().map(|f| f.get("curves_name_sides").cloned()).collect();
        assert_eq!(saved, [None, None, Some(json!(true))]);
        let marked = |file: &serde_json::Value| {
            crate::format::read(&file.to_string()).unwrap().features.iter().map(|f| f.curves_name_sides).collect::<Vec<_>>()
        };
        assert_eq!(marked(&file), [false, false, true]);
        // Saved before the change: no mark, nor the change's name.
        file["features"][2].as_object_mut().unwrap().remove("curves_name_sides");
        file["format_pending"].as_array_mut().unwrap().retain(|n| n != "base-flange-curved-sides");
        assert_eq!(marked(&file), [false; 3]);
    }
}
