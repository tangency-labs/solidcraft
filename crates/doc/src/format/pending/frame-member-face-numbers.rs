//! A Frame Member names each tube face `face:<k>` by what the face was built from (#23812): the
//! side swept from section segment `k` (outer loop, then holes), then the start cap and the end
//! cap. Builds before numbered the faces in the kernel's face order, which can change with a
//! tube's length: resizing the frame sketch moved the names to other faces, and a feature that
//! picked a tube face (an extrude stopping at it, a sketch on it) lost it or found another one.
//! Older designs' stored face names mean the kernel's order, so this step marks each of their
//! frame members `kernel_face_order`, which keeps that order for them. Frame Members added later
//! number their faces by what they were built from. The last release opens a design with this
//! change with a warning about the newer format, and keeps what it cannot read.
use serde_json::Value;

pub fn step(v: &mut Value) -> crate::Result<()> {
    let Some(Value::Array(features)) = v.get_mut("features") else {
        return Ok(());
    };
    for feature in features {
        if let Value::Object(o) = feature
            && o.get("type").and_then(Value::as_str) == Some("frame_member")
        {
            o.insert("kernel_face_order".into(), Value::Bool(true));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    #[test]
    fn older_frame_members_keep_the_kernels_face_order() {
        let mut v = json!({"features": [{"type": "sketch"}, {"type": "frame_member", "name": "Member1"}, {"type": "extrude"}]});
        super::step(&mut v).unwrap();
        let features = v["features"].as_array().unwrap();
        assert_eq!(features[1]["kernel_face_order"], true);
        assert!(features[0].get("kernel_face_order").is_none() && features[2].get("kernel_face_order").is_none(), "{v}");
        let once = v.clone();
        super::step(&mut v).unwrap();
        assert_eq!(v, once);
        let mut empty = json!({"name": "Untitled"});
        super::step(&mut empty).unwrap();
        assert_eq!(empty, json!({"name": "Untitled"}));
    }

    /// A design saved before the change opens with the mark on its frame members, and keeps it
    /// when it is saved and opened again; a frame member added since has none.
    #[test]
    fn an_older_designs_frame_members_keep_the_mark_through_saving() {
        let mut d = crate::Document::new("A");
        let base = crate::FeatureKind::Sketch { plane: crate::PlaneRef::Origin { name: "XY".into() }, sketch: solidcraft_sketch::Sketch::new() };
        d.add_feature(base, Some("Frame")).unwrap();
        let member_id = d.allocate_id().unwrap();
        let mut file: serde_json::Value = serde_json::from_str(&d.to_json()).unwrap();
        // A frame member of format 74, before this change, as that build saved it: no mark.
        let id = file["features"][0]["id"].clone();
        let member = json!({"id": member_id, "name": "Member1", "suppressed": false, "type": "frame_member", "path_sketch": id,
                            "corner": "mitre", "lines": [], "names": {}, "param_names": [],
                            "profile": {"source": "library", "profile": {"kind": "rect_tube", "width": "40 mm", "height": "40 mm", "wall": "3 mm"}}});
        file["features"].as_array_mut().unwrap().push(member);
        assert!(file["features"].as_array().unwrap().iter().all(|f| f.get("kernel_face_order").is_none()));
        file["format"] = json!("solidcraft/74");
        file.as_object_mut().unwrap().remove("format_pending");
        let opened = crate::format::read(&file.to_string()).unwrap();
        let marked = |d: &crate::Document| d.features.iter().map(|f| (f.name.clone(), f.kernel_face_order)).collect::<Vec<_>>();
        assert_eq!(marked(&opened), [("Frame".to_string(), false), ("Member1".to_string(), true)]);
        let saved: serde_json::Value = serde_json::from_str(&opened.to_json()).unwrap();
        assert_eq!(saved["features"][1]["kernel_face_order"], true);
        let again = crate::format::read(&opened.to_json()).unwrap();
        assert_eq!(again.features, opened.features);
        // A frame member made now saves no mark.
        let mut now = again.clone();
        let mut fresh = now.features[1].clone();
        fresh.kernel_face_order = false;
        fresh.name = "Member2".into();
        fresh.id = now.allocate_id().unwrap();
        now.features.push(fresh);
        let saved: serde_json::Value = serde_json::from_str(&now.to_json()).unwrap();
        assert!(saved["features"][2].get("kernel_face_order").is_none(), "{}", saved["features"][2]);
        assert!(!crate::format::read(&now.to_json()).unwrap().features[2].kernel_face_order);
    }
}
