//! A Surface Extrude, Surface Revolve or Surface Sweep made by this build saves
//! `free_form_side_history: true`, and names a wall it sweeps from a spline, an ellipse or a conic
//! after that curve, from history (`F<feature>:side:<curve>`), as it names a line's or an arc's
//! wall (a Surface Revolve only through a full turn): the name is exact, so Create Sketch attaches a
//! sketch to a flat face of a sheet thickened from it, and the sketch follows the face when a
//! parameter moves it. Builds before named such a
//! wall from geometry: after the face of another body it lies on, where it lies on one (the side
//! of a solid extruded from the same spline), else by its place (`F<feature>:face:<k>`), and later
//! features' stored names may hold that name. No step is needed: a feature saved without the field
//! (every older design) names those walls from geometry, as its stored names mean, so it builds as
//! before. The last release opens a design that has the field with a warning about the newer
//! format, ignores the field and names those walls from geometry.

#[cfg(test)]
mod tests {
    use serde_json::json;

    /// A Surface Extrude, Revolve or Sweep that has the mark saves it and opens with it again; one
    /// without it saves none and opens without it, as a design saved before the change does.
    #[test]
    fn the_mark_is_saved_only_on_surface_features_that_have_it() {
        let d = crate::Document::new("A");
        let mut file: serde_json::Value = serde_json::from_str(&d.to_json()).unwrap();
        let feature = |id: u64, name: &str| {
            json!({"id": id, "name": name, "suppressed": false, "type": "surface_extrude", "sketch": 9, "curves": ["s1"],
                   "extent": {"distance": "30"}, "whole_curves": true})
        };
        let mut newer = feature(2, "SurfaceExtrude2");
        newer["free_form_side_history"] = json!(true);
        file["features"] = json!([feature(1, "SurfaceExtrude1"), newer]);
        let opened = crate::format::read(&file.to_string()).unwrap();
        let marked = |d: &crate::Document| d.features.iter().map(|f| (f.name.clone(), f.free_form_side_history)).collect::<Vec<_>>();
        assert_eq!(marked(&opened), [("SurfaceExtrude1".to_string(), false), ("SurfaceExtrude2".to_string(), true)]);
        let saved: serde_json::Value = serde_json::from_str(&opened.to_json()).unwrap();
        let features = saved["features"].as_array().unwrap();
        assert!(features[0].get("free_form_side_history").is_none(), "{saved}");
        assert_eq!(features[1]["free_form_side_history"], true);
        let again = crate::format::read(&opened.to_json()).unwrap();
        assert_eq!(again.features, opened.features);
    }
}
