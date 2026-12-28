//! A Convert Mesh may save `parts_apart: true` (#40036): parts of its mesh that run through each
//! other keep their own faces, and the volume they share counts twice, as every build before 0.72.0
//! made them. 0.72.0 (format 101) unites such parts, which numbers the solid's faces anew under the
//! same names, so a feature on one of them moved to another face or was lost. A design from before
//! format 101 gets the field on each Standard conversion when it is read (`keep_mesh_parts_apart` in
//! `format.rs`, which knows the design's format) and keeps its body and its faces' names. Designs of
//! format 101 name the faces of the united solid; they and new conversions are left without it, so no
//! step is needed. The last release opens a design that has the field with a newer-format warning and
//! unites the parts, as it does for every design.

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    /// A design from before 0.72.0's format keeps parts apart in its Standard conversions, and
    /// still does when it is saved and opened again; one of 0.72.0 unites them, as a new one does.
    #[test]
    fn designs_from_before_parts_were_united_keep_them_apart() {
        let mut doc = crate::Document::default();
        for convert in [
            json!({"type": "mesh_convert", "body": "A", "tolerance": "0.05 mm"}),
            json!({"type": "mesh_convert", "body": "B", "tolerance": "0.05 mm", "repair": true}),
            json!({"type": "mesh_convert", "body": "C", "tolerance": "0.05 mm", "method": "reconstruct"}),
        ] {
            doc.add_feature(serde_json::from_value(convert).unwrap(), None).unwrap();
        }
        let apart = |text: &str| -> Vec<bool> {
            let v: Value = serde_json::from_str(&crate::format::read(text).unwrap().to_json()).unwrap();
            v["features"].as_array().unwrap().iter().map(|f| f["parts_apart"] == true).collect()
        };
        let saved_in = |format: u32| {
            let mut v: Value = serde_json::from_str(&doc.to_json()).unwrap();
            v["format"] = json!(crate::format::format_string(format));
            v.as_object_mut().unwrap().remove("format_pending");
            v.to_string()
        };
        for format in [79, 92, 99, 100] {
            assert_eq!(apart(&saved_in(format)), [true, true, false], "format {format}");
            let again = crate::format::read(&saved_in(format)).unwrap().to_json();
            assert_eq!(apart(&again), [true, true, false], "format {format}, saved again");
        }
        assert_eq!(apart(&saved_in(101)), [false; 3]);
        assert_eq!(apart(&doc.to_json()), [false; 3]);
    }
}
