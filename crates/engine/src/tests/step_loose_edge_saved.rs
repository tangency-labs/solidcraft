use super::*;

/// The faces, edges and vertices of the body named `name`, its area and volume (0 for a sheet),
/// and its edges' tolerances.
fn body_of(s: &mut Session, name: &str) -> ([usize; 3], [f64; 2], Vec<f64>) {
    let m = run(s, "inspect.measure", json!({}));
    let one = m["bodies"].as_array().unwrap().iter().find(|b| b["name"] == name).unwrap_or_else(|| panic!("no body {name}: {m}"));
    let size = [one["area_mm2"].as_f64().unwrap(), one["volume_mm3"].as_f64().unwrap_or(0.0)];
    let state = s.model.state();
    let body = &state.body(name).unwrap().body;
    let tolerances = (0..body.edge_count()).map(|e| body.edge_tolerance(e).unwrap()).collect();
    ([body.face_count(), body.edge_count(), body.vertex_count()], size, tolerances)
}

/// #36256: `step-loose-edge-patch-0.69.0.sc`, saved by the SolidCraft 0.69.0 release CLI, holds
/// an imported sheet (patch) and a plate 0.2 thick made of it (Thick). The STEP file is one small
/// spline face of NIST's public test part FTC 7 (`nist_ftc_07_asme1_rd.stp`). One of its arcs lies
/// further from its trim than half of the 1e-3 mm the reader allows a trim, so the reader gives
/// that edge twice the gap the kernel proves. 0.69.0 proved it by bisection, and this build proves
/// it on the control points (the exchange family's pending result version,
/// `exchange-edge-gap-composed-past-cutoff.txt`). Both stop within a hundredth of that allowance,
/// 1e-5 mm over the gap, so the two tolerances are at most 2e-5 mm apart.
///
/// Opened, the design is shown as saved and then rebuilt from its STEP file. A tolerance is no
/// difference in shape, so nothing is said. Recomputed with Certify geometry as the design has it
/// (off; the rebuild on open runs on a thread of its own, which certifies in tests), the bodies
/// have the saved ones' faces, edges, vertices, area and volume. The loose arc's tolerance moves
/// in both bodies, and with it that of the plate's edge 11, whose tolerance holds the arc's.
#[test]
fn an_import_with_a_loose_edge_saved_by_0_69_0_reopens_the_same() {
    solidcraft_kernel::rigor::following_designs(reopens_the_same);
}

fn reopens_the_same() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/step-loose-edge-patch-0.69.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    let saved = ["patch", "Plate"].map(|name| body_of(&mut opened, name));
    assert_eq!((saved[0].0, saved[1].0), ([1, 4, 4], [6, 12, 8]));
    let said = opened.settle_recheck(true);
    assert!(said.is_empty(), "nothing came out differently: {said:?}");
    // (else the recompute takes the read the rebuild made)
    solidcraft_kernel::forget_recent_step_imports();
    run(&mut opened, "timeline.compute_all", json!({}));
    let rebuilt = ["patch", "Plate"].map(|name| body_of(&mut opened, name));
    let moving: [&[usize]; 2] = [&[2], &[1, 11]];
    for (((counts, size, tolerances), (counts_now, size_now, tolerances_now)), moving) in saved.iter().zip(&rebuilt).zip(moving) {
        assert_eq!(counts, counts_now);
        assert!(size.iter().zip(size_now).all(|(a, b)| (a - b).abs() <= 1e-9 * a), "{size:?} rebuilt {size_now:?}");
        let moves: Vec<f64> = tolerances.iter().zip(tolerances_now).map(|(a, b)| (a - b).abs()).collect();
        assert!(moves.iter().all(|m| *m <= 2e-5), "{tolerances:?} rebuilt {tolerances_now:?}");
        // (the thickened edges' tolerances come out a rounding apart, 3e-10 mm)
        let moved: Vec<usize> = (0..moves.len()).filter(|e| moves[*e] > 1e-8).collect();
        assert_eq!(moved, moving, "{tolerances:?} rebuilt {tolerances_now:?}");
    }
    assert!(opened.model.results.iter().all(|r| r.error.is_none()), "{:?}", opened.model.results);
}

/// #37028: `oblique-cone-0.75.0.sc`, saved with its model by the SolidCraft 0.75.0 release CLI,
/// holds one imported body: a cone between a circle of radius 1200 and one of radius 50, 300 mm up
/// and 400 mm aside, its side one spline face. The STEP file is written from numbers, as the
/// kernel's test `an_oblique_cone_s_rims_are_proved_on_its_spline_face_without_bisecting_them`
/// writes it.
///
/// The file states 1e-7 mm, and the large rim's gap from its trim is 4.9995e-8 mm, nearer to half
/// of that than any proof rounds. 0.75.0 took 13 s to read it and left the rim the file's
/// tolerance. This build proves the gap to within a hundredth of 1e-7 mm and gives the rim twice
/// the bound (`exchange-edge-gap-closed-at-its-cutoff.txt`) and the 1e-9 mm of room every proved
/// gap has (#42762): at most 2 (5e-8 + 1e-9 + 1e-9) = 1.04e-7 mm, 4e-9 mm more than the file's.
/// The other two edges keep theirs.
///
/// Opened, the design is shown as saved and then rebuilt from its STEP file: nothing is said, and
/// the body keeps its faces, edges, vertices, area and volume. The section at each height is a
/// circle whose radius runs evenly from one to the other, so the volume is
/// `π h (R² + R r + r²) / 3`.
#[test]
fn an_oblique_cone_saved_by_0_75_0_reopens_the_same() {
    solidcraft_kernel::rigor::following_designs(the_cone_reopens_the_same);
}

fn the_cone_reopens_the_same() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/oblique-cone-0.75.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    let saved = body_of(&mut opened, "oblique cone");
    let said = opened.settle_recheck(true);
    assert!(said.is_empty(), "nothing came out differently: {said:?}");
    // (else the recompute takes the read the rebuild made)
    solidcraft_kernel::forget_recent_step_imports();
    run(&mut opened, "timeline.compute_all", json!({}));
    let rebuilt = body_of(&mut opened, "oblique cone");
    let volume = std::f64::consts::PI * 300.0 * (1200.0 * 1200.0 + 1200.0 * 50.0 + 50.0 * 50.0) / 3.0;
    for (counts, size, _) in [&saved, &rebuilt] {
        assert_eq!(*counts, [3, 3, 2]);
        assert!((size[1] - volume).abs() <= 1e-9 * volume, "{} for {volume}", size[1]);
        assert!((size[0] - saved.1[0]).abs() <= 1e-9 * saved.1[0], "{} for {}", size[0], saved.1[0]);
    }
    assert_eq!(saved.2, [1e-7; 3]);
    let raised: Vec<f64> = rebuilt.2.iter().copied().filter(|t| *t != 1e-7).collect();
    assert!(raised.len() <= 1 && raised.iter().all(|t| (1e-7..=1.04e-7).contains(t)), "{:?}", rebuilt.2);
    assert!(opened.model.results.iter().all(|r| r.error.is_none()), "{:?}", opened.model.results);
}

/// #17740: `import-face-of-no-area-0.77.0.sc`, saved by the SolidCraft 0.77.0 release CLI, holds
/// an imported prism over a circular segment (radius 7.3 mm, 1.9 rad, height 10 mm). Its top rim
/// is one arc on the top and two on the wall, with a face of no area between them. 0.77.0 turned
/// that face over by the rounding of its area, and warned of it ("1 faces turned over"). This build
/// reads it as the file has it (the exchange family's pending result version,
/// `exchange-face-of-no-area-kept-as-written.txt`). A face of no area adds nothing to the part, so
/// the rebuilt body has the saved one's faces, edges, vertices, area and volume, the volume of the
/// prism, and nothing is said on open.
#[test]
fn an_import_with_a_face_of_no_area_saved_by_0_77_0_reopens_the_same() {
    solidcraft_kernel::rigor::following_designs(|| {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/import-face-of-no-area-0.77.0.sc");
        let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
        run(&mut opened, "doc.open", json!({"path": path}));
        let (counts, size, _) = body_of(&mut opened, "segment");
        assert_eq!(counts, [5, 8, 5]);
        let said = opened.settle_recheck(true);
        assert!(said.is_empty(), "nothing came out differently: {said:?}");
        // (else the recompute takes the read the rebuild made)
        solidcraft_kernel::forget_recent_step_imports();
        run(&mut opened, "timeline.compute_all", json!({}));
        let (counts_now, size_now, _) = body_of(&mut opened, "segment");
        assert_eq!(counts, counts_now);
        assert!(size.iter().zip(size_now).all(|(a, b)| (a - b).abs() <= 1e-9 * a), "{size:?} rebuilt {size_now:?}");
        // (the segment's area r^2 (a - sin a) / 2 times the height, with sin 1.9 written out)
        let prism = 0.5 * 7.3 * 7.3 * (1.9 - 0.946_300_087_687_414_5) * 10.0;
        assert!((size_now[1] - prism).abs() <= 1e-9 * prism, "volume {} against {prism}", size_now[1]);
        assert!(opened.model.results.iter().all(|r| r.error.is_none()), "{:?}", opened.model.results);
    });
}
