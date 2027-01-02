use super::*;

/// #44858: designs saved by 0.76.0 (format 105, pre-#40540 geometry face names on Stitch) and by
/// 0.77.0 (format 107, #40540 history face names on Stitch) must both rebuild to the exact same
/// geometry when the 3D sketch before the Stitch changes height. Stitches read from format 105 or
/// older are marked `Feature::geometry_face_names = true` (preserved across re-saves), while
/// format 107+ and newly created Stitches stay unmarked and keep exact face history (#20633).
#[test]
fn stitched_designs_from_0_76_and_0_77_keep_their_volume_after_height_change() {
    let cases = [
        ("stitched-pyramid-fillet", "FacetB (2)", 12406.89, 13647.17),
        ("stitched-prism-fillet", "FacetB (3)", 29249.77, 32974.17),
        ("stitched-hexagon-chamfer", "Facet (8)", 51294.60, 57573.71),
    ];
    let fixtures = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures");

    let measure_vol = |s: &mut Session, body: &str| run(s, "inspect.measure", json!({"bodies": [body]}))["bodies"][0]["volume_mm3"].as_f64().unwrap();
    let raise_top_3mm = |s: &mut Session| {
        let sk_id = s.doc.find_feature("S").unwrap().id;
        for w in &mut s.doc_mut().sketch_mut(sk_id).unwrap().wires {
            for p in w.pts.iter_mut().chain(w.fit.iter_mut()) {
                if p.z > 1e-6 {
                    p.z += 3.0;
                }
            }
        }
        s.refresh();
    };

    for (stem, body, saved_want, moved_want) in cases {
        for (ver, expect_geometry) in [("0.76.0", true), ("0.77.0", false)] {
            let path = fixtures.join(format!("{stem}-{ver}.sc"));
            let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path:?}: {e}"));
            let mut s = crate::session_new(solidcraft_doc::format::read(&text).unwrap());
            let stitch = s.doc.find_feature("Stitch1").unwrap();
            assert_eq!(stitch.geometry_face_names, expect_geometry, "{stem}-{ver}");
            assert!(s.model.results.iter().all(|r| r.error.is_none()), "{stem}-{ver}: {:?}", s.model.results);

            let saved_vol = measure_vol(&mut s, body);
            assert!((saved_vol - saved_want).abs() < 0.05, "{stem}-{ver} saved: {saved_vol} vs {saved_want}");

            // Re-saving preserves the mark on 0.76.0 designs and leaves 0.77.0 designs unmarked.
            let resaved_json = s.doc.to_json();
            let mut resaved = crate::session_new(solidcraft_doc::format::read(&resaved_json).unwrap());
            assert_eq!(resaved.doc.find_feature("Stitch1").unwrap().geometry_face_names, expect_geometry, "{stem}-{ver} resaved");

            // Raising every top point in sketch S by 3 mm must keep the fillet/chamfer on the
            // originally picked edge in both 0.76.0 (marked) and 0.77.0 (unmarked) designs.
            raise_top_3mm(&mut resaved);
            assert!(resaved.model.results.iter().all(|r| r.error.is_none()), "{stem}-{ver} after +3mm: {:?}", resaved.model.results);
            let moved_vol = measure_vol(&mut resaved, body);
            assert!((moved_vol - moved_want).abs() < 0.05, "{stem}-{ver} after +3mm: {moved_vol} vs {moved_want}");
        }
    }
}

/// #44858: a generic multi-facet 3D-sketch Patch stitched in format 105 (pre-#40540), then shelled
/// and filleted, is marked `geometry_face_names: true` on open and rebuilds with the exact same
/// volume, face count, and centre of mass; forcing `geometry_face_names = false` on the same
/// format-105 design scrambles the tied `F<patch>:face:0#<k>` names and breaks rebuild or shifts
/// the geometry. A newly created Stitch stays unmarked and keeps exact face history (#20633).
#[test]
fn a_saved_stitch_of_multi_facet_3d_patch_keeps_its_shell_and_fillet_names() {
    let mut s = crate::session();
    let sk = run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Wireframe"}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.options", json!({"sketch_3d": true}));
    let edges = [
        ([0.0, 0.0, 0.0], [40.0, 0.0, 0.0]),
        ([40.0, 0.0, 0.0], [40.0, 30.0, 0.0]),
        ([40.0, 30.0, 0.0], [0.0, 30.0, 0.0]),
        ([0.0, 30.0, 0.0], [0.0, 0.0, 0.0]),
        ([0.0, 0.0, 20.0], [40.0, 0.0, 20.0]),
        ([40.0, 0.0, 20.0], [40.0, 30.0, 20.0]),
        ([40.0, 30.0, 20.0], [0.0, 30.0, 20.0]),
        ([0.0, 30.0, 20.0], [0.0, 0.0, 20.0]),
        ([0.0, 0.0, 0.0], [0.0, 0.0, 20.0]),
        ([40.0, 0.0, 0.0], [40.0, 0.0, 20.0]),
        ([40.0, 30.0, 0.0], [40.0, 30.0, 20.0]),
        ([0.0, 30.0, 0.0], [0.0, 30.0, 20.0]),
    ];
    for (a, b) in edges {
        run(&mut s, "sketch.line3d", json!({"points": [a, b]}));
    }
    run(&mut s, "sketch.finish", json!({}));

    let info = run(&mut s, "sketch.inspect", json!({"sketch": sk}));
    assert_eq!(info["profiles_3d"].as_array().unwrap().len(), 6, "{info}");

    run(&mut s, "surface.patch", json!({"sketch": sk, "profiles_3d": [0, 1, 2, 3, 4, 5], "name": "Facets"}));
    // A Patch of format 105 has no curves saved for the names of its faces (#45098).
    let patch_id = s.doc.find_feature("Facets").unwrap().id;
    if let solidcraft_doc::FeatureKind::Patch { facets, .. } = &mut s.doc_mut().feature_mut(patch_id).unwrap().kind {
        assert_eq!(facets.len(), 6);
        facets.clear();
    }
    s.refresh();
    let mut sheets: Vec<String> = s.model.state().bodies.iter().map(|b| b.name.clone()).collect();
    assert_eq!(sheets.len(), 6, "{sheets:?}");
    sheets.reverse();
    sheets.rotate_left(1);
    run(&mut s, "surface.stitch", json!({"bodies": sheets, "tolerance": "0.01", "body_name": "Box", "name": "SewBox"}));

    // A newly created Stitch stays unmarked (geometry_face_names == false) with exact face names.
    let stitch_id = s.doc.find_feature("SewBox").unwrap().id;
    assert!(!s.doc.feature(stitch_id).unwrap().geometry_face_names);
    let exact_faces = run(&mut s, "model.faces", json!({"body": "Box"}));
    let exact_list = exact_faces["faces"].as_array().unwrap();
    assert!(exact_list.iter().all(|f| f["exact"] == json!(true)), "{exact_faces}");

    // Simulate pre-#40540 geometry naming (as in format 105 / 0.75.0 & 0.76.0).
    s.doc_mut().feature_mut(stitch_id).unwrap().geometry_face_names = true;
    s.refresh();
    let legacy_faces = run(&mut s, "model.faces", json!({"body": "Box"}));
    let legacy_list = legacy_faces["faces"].as_array().unwrap();
    assert!(legacy_list.iter().all(|f| f["exact"] == json!(false)), "{legacy_faces}");

    let centroid = |f: &Value| {
        let c = f["centroid"].as_array().unwrap();
        [c[0].as_f64().unwrap(), c[1].as_f64().unwrap(), c[2].as_f64().unwrap()]
    };
    let shifted_face = legacy_list
        .iter()
        .find_map(|lf| {
            let lc = centroid(lf);
            let lname = lf["name"].as_str().unwrap();
            let ef = exact_list.iter().find(|ef| {
                let ec = centroid(ef);
                (ec[0] - lc[0]).abs() < 1e-3 && (ec[1] - lc[1]).abs() < 1e-3 && (ec[2] - lc[2]).abs() < 1e-3
            })?;
            (ef["name"].as_str().unwrap() != lname).then_some(lc)
        })
        .expect("at least one stitched 3D-patch facet must change its #k name between geometry and history naming");

    let fillet_edge = if (shifted_face[2] - 20.0).abs() < 1e-3 {
        [20.0, 0.0, 0.0]
    } else if shifted_face[2].abs() < 1e-3 {
        [20.0, 0.0, 20.0]
    } else if (shifted_face[0] - 40.0).abs() < 1e-3 {
        [0.0, 15.0, 0.0]
    } else if shifted_face[0].abs() < 1e-3 {
        [40.0, 15.0, 0.0]
    } else if (shifted_face[1] - 30.0).abs() < 1e-3 {
        [20.0, 0.0, 0.0]
    } else {
        [20.0, 30.0, 0.0]
    };

    run(&mut s, "solid.shell", json!({"body": "Box", "faces": [shifted_face], "thickness": 3, "name": "Hollow"}));
    run(&mut s, "solid.fillet", json!({"edges": [fillet_edge], "radius": 2, "name": "OuterRound"}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);

    let measure = |s: &mut Session| {
        let m = run(s, "inspect.measure", json!({"bodies": ["Box"]}));
        let b = &m["bodies"][0];
        let vol = b["volume_mm3"].as_f64().unwrap();
        let faces = b["faces"].as_u64().unwrap();
        let com = b["center_of_mass"].as_array().unwrap().iter().map(|v| v.as_f64().unwrap()).collect::<Vec<_>>();
        (vol, faces, com)
    };
    let (saved_vol, saved_faces, saved_com) = measure(&mut s);

    // Strip the flag and stamp format solidcraft/105 (exact shape of a file saved by 0.75.0 / 0.76.0).
    let mut old_val: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    old_val["format"] = json!("solidcraft/105");
    old_val.as_object_mut().unwrap().remove("format_pending");
    for f in old_val["features"].as_array_mut().unwrap() {
        if f["name"] == "SewBox" {
            f.as_object_mut().unwrap().remove("geometry_face_names");
        }
    }

    // 1. Opening the format-105 design marks Stitch with geometry_face_names = true and rebuilds identically.
    let mut reopened = crate::session_new(solidcraft_doc::format::read(&old_val.to_string()).unwrap());
    assert!(reopened.doc.find_feature("SewBox").unwrap().geometry_face_names);
    assert!(reopened.model.results.iter().all(|r| r.error.is_none()), "{:?}", reopened.model.results);
    let (rebuilt_vol, rebuilt_faces, rebuilt_com) = measure(&mut reopened);
    assert!(rel(rebuilt_vol, saved_vol) < 1e-9, "rebuilt {rebuilt_vol} vs saved {saved_vol}");
    assert_eq!(rebuilt_faces, saved_faces);
    for axis in 0..3 {
        assert!((rebuilt_com[axis] - saved_com[axis]).abs() < 1e-6, "COM[{axis}] {rebuilt_com:?} vs {saved_com:?}");
    }

    // 2. Without the mark (forcing geometry_face_names = false, as unpatched #40540 did on
    //    format-105 designs), the stored F<patch>:face:0#<k> references fail or shift geometry.
    let mut unmarked_val = old_val;
    unmarked_val["format"] = json!("solidcraft/107");
    let mut unmarked = crate::session_new(solidcraft_doc::format::read(&unmarked_val.to_string()).unwrap());
    assert!(!unmarked.doc.find_feature("SewBox").unwrap().geometry_face_names);
    let has_error = unmarked.model.results.iter().any(|r| r.error.is_some());
    let changed_geometry = if has_error {
        true
    } else {
        let (v, fc, com) = measure(&mut unmarked);
        let com_shift = (0..3).any(|axis| (com[axis] - saved_com[axis]).abs() > 0.5);
        rel(v, saved_vol) > 1e-3 || fc != saved_faces || com_shift
    };
    assert!(has_error || changed_geometry, "unmarked format-105 multi-facet Patch+Stitch must fail or shift geometry");
}
