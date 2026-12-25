use super::*;

/// #37093, `tests/step-regressions/cr_edgetol_0001.step`: a 40 x 30 x 10 mm block with a 20 x 10 mm
/// pocket 0.3 mm deep whose walls the file leaves out, so the pocket's rim lies 0.3 mm off its
/// floor, within the 0.9 mm tolerance the import gives those four edges. Saved and reopened with
/// Certify geometry off, as in the app, a recompute reads the file again and raised the four
/// edges to 1.2 mm, past the 1 mm a body's record can hold: the part measured as nothing (no
/// volume, no faces). It keeps its shape through a recompute, a second save and a second
/// reopening, with the setting off and on: 40 x 30 x 10 - 20 x 10 x 0.3 = 11940 mm^3, 7 faces,
/// its rim edges at 0.9 mm.
#[test]
fn an_import_with_a_loose_edge_is_still_there_after_reopening_and_recomputing() {
    solidcraft_kernel::rigor::following_designs(|| {
        for certify in [false, true] {
            reopen_and_recompute_twice(certify);
        }
    });
}

/// The part is whole: its volume, faces and rim tolerances as read, no feature failed.
fn whole(s: &mut Session, when: &str) {
    let m = run(s, "inspect.measure", json!({}));
    let volume = m["total"]["volume_mm3"].as_f64().unwrap();
    assert!((volume - 11940.0).abs() < 1e-6, "{when}: {volume}, {m}");
    assert_eq!(m["total"]["faces"], json!(7), "{when}: {m}");
    let state = s.model.state();
    let rim = state.bodies[0].body.try_record().unwrap().edges.iter().filter(|e| (e.tolerance - 0.9).abs() < 1e-9).count();
    assert_eq!(rim, 4, "{when}: the rim's edges keep the tolerance they were read with");
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{when}: {:?}", s.model.results);
}

/// `loose-edge-import-measures-as-nothing-0.69.0.sc`: the same file inserted, saved, reopened,
/// recomputed and saved again by 0.69.0, whose Measure then gave no volume and no faces. The
/// STEP text in the design is whole, so opened here a recompute gives the part back.
#[test]
fn an_import_0_69_0_saved_as_nothing_comes_back() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/loose-edge-import-measures-as-nothing-0.69.0.sc");
    solidcraft_kernel::rigor::following_designs(|| {
        solidcraft_kernel::forget_recent_step_imports();
        let mut s = Session::default();
        run(&mut s, "doc.open", json!({"path": path}));
        s.settle_recheck(true);
        run(&mut s, "timeline.compute_all", json!({}));
        whole(&mut s, "saved by 0.69.0, recomputed");
    });
}

fn reopen_and_recompute_twice(certify: bool) {
    let step = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/step-regressions/cr_edgetol_0001.step");
    let dir = tempfile::tempdir().unwrap();
    let mut s = Session::default();
    run(&mut s, "document.certify_geometry", json!({"on": certify}));
    run(&mut s, "file.insert_step", json!({"path": step}));
    whole(&mut s, "inserted");
    for time in ["first", "second"] {
        let path = dir.path().join(format!("{time}.sc"));
        run(&mut s, "file.save", json!({"path": path}));
        s = Session::default();
        // as in a new run of the app: else the recompute takes the read the insert made
        solidcraft_kernel::forget_recent_step_imports();
        run(&mut s, "doc.open", json!({"path": path}));
        assert_eq!(s.doc.certify_geometry, certify);
        whole(&mut s, &format!("certify {certify}, {time} reopening"));
        run(&mut s, "timeline.compute_all", json!({}));
        whole(&mut s, &format!("certify {certify}, {time} reopening, recomputed"));
    }
}
