//! Since #40540 (format 107), a Stitch (`stitch`) keeps the face history of its sewn bodies so a
//! flat face holds a sketch that follows it (#20633). Designs saved before #40540 (format 105 or
//! older, such as 0.75.0 and 0.76.0) named stitched bodies from geometry: tied facets of a
//! multi-profile 3D-sketch Patch were numbered by spatial place (`PieceCentres`), not by Stitch
//! operand order, and faces without a geometric match were named `F<stitch>:face:<k>`. As a design
//! of format 105 or older is read, each Stitch is now marked `geometry_face_names: true` and uses
//! `ModelBody::new`, keeping those old names; the mark is saved with the design so later saves
//! preserve it (#44858). Designs from 0.77.0 (107), 0.78.0 (108) and new designs stay unmarked and
//! keep exact face history. No upgrade step is needed. The last release warns about the newer
//! format number, ignores `geometry_face_names`, and names stitched faces from history.

#[cfg(test)]
mod tests {
    use serde_json::json;

    /// A Stitch read from format 105 or older is marked `geometry_face_names: true` and keeps the
    /// mark when saved and re-opened; one from format 107 or 108 stays unmarked and saves no field.
    #[test]
    fn old_stitches_keep_geometry_face_names_while_107_and_newer_stay_unmarked() {
        let stitch = json!({
            "id": 1,
            "name": "Stitch1",
            "suppressed": false,
            "type": "stitch",
            "bodies": ["Sheet1", "Sheet2"],
            "tolerance": "0.01",
        });
        let doc_at = |fmt: &str| {
            let d = crate::Document::new("A");
            let mut file: serde_json::Value = serde_json::from_str(&d.to_json()).unwrap();
            file["format"] = json!(fmt);
            file.as_object_mut().unwrap().remove("format_pending");
            file["features"] = json!([stitch]);
            file.to_string()
        };

        for old_fmt in ["solidcraft/104", "solidcraft/105"] {
            let opened = crate::format::read(&doc_at(old_fmt)).unwrap();
            assert!(opened.features[0].geometry_face_names, "{old_fmt} must mark Stitch");
            let saved: serde_json::Value = serde_json::from_str(&opened.to_json()).unwrap();
            assert_eq!(saved["features"][0]["geometry_face_names"], true, "{old_fmt}: {saved}");
            let again = crate::format::read(&opened.to_json()).unwrap();
            assert!(again.features[0].geometry_face_names, "{old_fmt} re-open must preserve mark");
        }

        for new_fmt in ["solidcraft/107", "solidcraft/108"] {
            let opened = crate::format::read(&doc_at(new_fmt)).unwrap();
            assert!(!opened.features[0].geometry_face_names, "{new_fmt} must leave Stitch unmarked");
            let saved: serde_json::Value = serde_json::from_str(&opened.to_json()).unwrap();
            assert!(saved["features"][0].get("geometry_face_names").is_none(), "{new_fmt}: {saved}");
        }
    }
}
