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

/// The part is whole, no feature failed. Its volume is as read, and its pocket's rim either lies
/// loose over the floor, as the file has it (7 faces), or has the four walls the file leaves out:
/// 11 faces, and 2 (40 x 30 + 40 x 10 + 30 x 10) + 2 (20 + 10) x 0.3 = 3818 mm^2 in all.
fn whole(s: &mut Session, when: &str) {
    let m = run(s, "inspect.measure", json!({}));
    let volume = m["total"]["volume_mm3"].as_f64().unwrap();
    assert!((volume - 11940.0).abs() < 1e-6, "{when}: {volume}, {m}");
    if m["total"]["faces"] == json!(11) {
        let area = m["total"]["area_mm2"].as_f64().unwrap();
        assert!((area - 3818.0).abs() < 1e-6, "{when}: {area}, {m}");
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{when}: {:?}", s.model.results);
        return;
    }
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

/// #38418: `join-to-a-box-with-its-top-above-its-edges-refused-0.70.0.sc`, saved by SolidCraft 0.70.0
/// (`solidcraft-cli run --allow-errors --save`), imports the 20 x 20 x 10 mm box of
/// `box_top_face_above_its_edges.step`, whose top plane stands 0.0055 mm above its edges, and
/// combines it with a square post `Lid`, `Side` wide, from z = 5 to 25 at its middle. At 30 mm the post
/// swallows that top and 0.70.0 joined the two. At 5 mm it refused them, and that is what it saved:
/// the box (400 x 10.0055) and the post (500) apart. The box follows its STEP file, so the design
/// opens with it as rebuilt, the post joined to it and used up, and the notes say so (#41275): one part of
/// 4000 + 25 x 15 = 4375 mm^3, less than 400 x 0.0055 = 2.2 more. No saved body is put beside it, so there is nothing to undo.
#[test]
fn a_join_to_an_import_0_70_0_refused_for_its_loose_edges_builds_when_opened() {
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/join-to-a-box-with-its-top-above-its-edges-refused-0.70.0.sc");
    solidcraft_kernel::forget_recent_step_imports();
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let holds = |s: &mut Session, bodies: usize, volume: f64, give: f64, when: &str| {
        let m = run(s, "inspect.measure", json!({}));
        assert_eq!(m["bodies"].as_array().unwrap().len(), bodies, "{when}: {m}");
        let got = m["total"]["volume_mm3"].as_f64().unwrap();
        assert!((got - volume).abs() < give, "{when}: {got} against {volume}");
    };
    assert!(s.model.results.iter().any(|r| r.name == "Combine1" && r.error.is_some()), "0.70.0 refused the join");
    holds(&mut s, 2, 4502.2, 1e-6, "shown as saved");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently") && said.contains("it is shown as rebuilt, not kept as saved"), "{said}");
    assert!(
        said.contains("Combine1 failed when this design was saved and builds in this version") && said.contains("not kept as saved: Lid"),
        "{said}"
    );
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    holds(&mut s, 1, 4375.0, 2.3, "rebuilt");
    assert!(s.undo.is_empty());
}

/// #38418: `loose-cylinder.step` is a cylinder of radius 5 and height 10 whose wall (radius 5.02) and
/// top (z = 10.02) each stand 0.02 mm off the rim, in a file stating 0.0001 mm. The kernel's check takes
/// it at that accuracy, and every release cuts it in half; read at a coarser one the cut was refused.
/// The same holds for a wall and a top 0.2 mm off in a file stating 0.001 mm.
///
/// By hand the whole is `pi 5.02^2 10.02 = 793.28` at most (wall and top met) and `pi 5^2 10 = 785.40` at
/// least (both at the rim). The box takes the half with x > 0, up to the axis, so half of it is left.
/// The rim is where the wall and the top part, so at 0.2 mm the half is only held between the halves of
/// those two bounds.
#[test]
fn a_loose_cylinder_the_check_takes_at_its_files_accuracy_is_cut_in_half() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/loose-cylinder.step");
    let near = std::fs::read_to_string(&path).unwrap();
    let far =
        near.replace("5.0200000000", "5.2000000000").replace("10.0200000000", "10.2000000000").replace("MEASURE(0.0001000)", "MEASURE(0.0010000)");
    assert!(!far.contains("0200000000") && far.contains("0.0010000"), "every one of the three is in the file");
    cut_a_loose_cylinder_in_half(&near, 0.02, 1e-2);
    let (most, least) = (PI * 5.2 * 5.2 * 10.2, PI * 250.0);
    cut_a_loose_cylinder_in_half(&far, 0.2, 0.5 * (most - least));
}

/// #38516, review: `loose-box.step` is a box 18.1573 x 15.7673 x 18.4637 mm in a file stating
/// 0.001 mm, its plane at x = 0 standing 0.265 mm off its edges. Four times that gap is over the
/// 1 mm a record may hold, so a coarser accuracy can't help it, and at one the intersect with a
/// box in its corner was refused. By hand 4.73019^2 x 18.4637 = 413.120 mm^3 are left.
#[test]
fn a_loose_box_in_a_file_of_a_micrometre_keeps_its_corner() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/loose-box.step");
    solidcraft_kernel::rigor::following_designs(|| {
        solidcraft_kernel::forget_recent_step_imports();
        let mut s = Session::default();
        run(&mut s, "file.insert_step", json!({"path": path}));
        run(
            &mut s,
            "solid.box",
            json!({"corner": [0, 0, 0], "length": 4.73019, "width": 4.73019, "height": 29.54192, "operation": "intersect", "targets": ["box"]}),
        );
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
        let left = volume(&mut s);
        assert!((left - 4.73019 * 4.73019 * 18.4637).abs() < 1e-3, "{left}");
    });
}

/// The cylinder of the first test above from the STEP text `step`, its wall and top `off` the rim, cut in
/// half: the half left is half of the whole, to `give`.
fn cut_a_loose_cylinder_in_half(step: &str, off: f64, give: f64) {
    let path = solidcraft_io::vfs::temp_dir().join(format!("solidcraft-loose-cylinder-{off}-{}.step", std::process::id()));
    std::fs::write(&path, step).unwrap();
    let (most, least) = (PI * (5.0 + off) * (5.0 + off) * (10.0 + off), PI * 250.0);
    solidcraft_kernel::rigor::following_designs(|| {
        solidcraft_kernel::forget_recent_step_imports();
        let mut s = Session::default();
        run(&mut s, "file.insert_step", json!({"path": path}));
        let whole = volume(&mut s);
        run(&mut s, "solid.box", json!({"corner": [0, -10, -1], "length": 15, "width": 20, "height": 12, "operation": "cut", "targets": ["box"]}));
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
        let half = volume(&mut s);
        assert!(whole > least && whole < most + 1e-6, "{whole}");
        assert!((half - 0.5 * whole).abs() < give, "{half} of {whole}");
    });
    let _ = std::fs::remove_file(&path);
}
