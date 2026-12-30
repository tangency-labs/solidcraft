use super::*;

/// #35136: `graze-corner-intersect-0.69.0.sc`, saved by SolidCraft 0.69.0, is a bar 0.301 wide and
/// 2.3705 high with its top at z = 0, intersected with a tool that ends 7.0755 along it. The
/// tool's corner stands 5.9e-8 above the bar's top, between a slope and an arc of radius 100 that
/// both fall away from it. 0.69.0 took no part of the tool's end for a cut there, and kept the bar
/// far past the tool's end: 70.35 mm³, with no error.
///
/// The right volume is the tool's length in the bar times the section under both the bar's top
/// and the tool's, integrated from the sketch and not read from a build: 5.046569102.
///
/// The design opens as saved, the note says A came out differently, and Undo shows the right body.
#[test]
fn an_intersect_0_69_0_kept_too_much_of_beside_a_grazing_corner_is_put_right() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/graze-corner-intersect-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let volume = |s: &mut Session| run(s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap();
    let saved = 70.351_832_644_221_67;
    let shown = volume(&mut s);
    assert!(rel(shown, saved) < 1e-9, "shown as saved: {shown}");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("A came out differently"), "{said}");
    let kept = volume(&mut s);
    assert!(rel(kept, saved) < 1e-9, "kept as saved: {kept}");
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let rebuilt = volume(&mut s);
    assert!((rebuilt - 5.046_569_102).abs() < 1e-5, "rebuilt: {rebuilt}");
}

/// #37653: `cone-foot-corners-uncut-0.71.0.sc`, saved by SolidCraft 0.71.0 from the commands of the
/// issue: a triangular prism intersected with a coned blank whose small circle, of radius 3.25,
/// just touches its flats. The cone trims all three corners, but 0.71.0 left two of them whole:
/// 162.6186 mm³, with no error.
///
/// The right volume is what the triangle and the cone share, integrated over the angle round the
/// axis from the sketches and not read from a build: 154.266456.
///
/// The design opens as saved, the note says N came out differently, and Undo shows the right body.
#[test]
fn corners_0_71_0_left_whole_beside_a_cone_that_touches_the_flats_are_trimmed() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/cone-foot-corners-uncut-0.71.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let volume = |s: &mut Session| run(s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap();
    let saved = 162.618_602_470_218_24;
    let shown = volume(&mut s);
    assert!(rel(shown, saved) < 1e-9, "shown as saved: {shown}");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("N came out differently"), "{said}");
    let kept = volume(&mut s);
    assert!(rel(kept, saved) < 1e-9, "kept as saved: {kept}");
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let rebuilt = volume(&mut s);
    assert!((rebuilt - 154.266_456).abs() < 1e-3, "rebuilt: {rebuilt}");
}

/// #37653: `cone-foot-shelled-0.76.0.sc`, saved by SolidCraft 0.76.0: a box with one side a hair
/// outside a cone's small circle, all four corners trimmed by the cone, then hollowed with its top
/// open. 0.76.0 built it right, so it opens as saved and computes again to the same shell.
///
/// The box is 13.7 high and turned by 35 degrees, its sides 8.00003, 8.43, 8.16, and 8.95 from the
/// axis. The cone has radius 8 at z = 0 and widens by 2 per mm. Cut across at z, the part is the
/// box's rectangle within the circle of the cone's radius there. The hollow, from z = 1.37 up, is
/// the rectangle with sides 1.37 further in, within the circle 1.37 sqrt(1 + 2^2) smaller.
/// Integrated over the height and not read from a build, that leaves 1387.400440.
#[test]
fn a_coned_box_0_76_0_hollowed_right_opens_and_computes_again_the_same() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/cone-foot-shelled-0.76.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let volume = |s: &mut Session| run(s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap();
    let shown = volume(&mut s);
    assert!(rel(shown, 1_387.400_440_293_454_7) < 1e-9, "shown as saved: {shown}");
    let said = s.settle_recheck(true).join(" ");
    assert!(!said.contains("came out differently"), "{said}");
    run(&mut s, "timeline.compute_all", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let rebuilt = volume(&mut s);
    assert!(rel(rebuilt, 1_387.400_440) < 1e-6, "rebuilt: {rebuilt}");
}

/// Prisms over corners typed with four decimals, intersected with a coned blank whose small circle
/// lies a hair inside their flats: by 0.0000002 to 0.0000024 mm in a triangle about the origin, and
/// by 0.0000006 to 0.0000074 mm in a hexagon about (1000, 250). Every corner is trimmed.
///
/// The volumes are what the prism and the cone share, integrated over the angle round the axis from
/// the points below and not read from a build: 593.248998 and 17474.128120.
#[test]
fn a_prism_over_typed_corners_is_trimmed_at_every_one_by_a_cone_that_touches_its_flats() {
    let triangle = json!([[7.9254, -6.0982], [1.3185, 9.9127], [-9.2439, -3.8145], [7.9254, -6.0982]]);
    let hexagon = json!([
        [999.0663, 273.0751],
        [979.5495, 260.729],
        [980.4832, 237.6538],
        [1000.9337, 226.9249],
        [1020.4505, 239.271],
        [1019.5168, 262.3462],
        [999.0663, 273.0751]
    ]);
    let round = |r: f64, wide: f64, z: f64, top: f64| json!([[0, 0], [r, 0], [wide, z], [wide, top], [0, top], [0, 0]]);
    for (corners, middle, height, profile, expected) in [
        (triangle, json!([0, 0, 0]), 4.918, round(5.0, 10.499_999_999_999_998, 3.175_426_481, 4.918), 593.248_998),
        (hexagon, json!([1000, 250, 0]), 12.661, round(20.0, 24.248_711_305_964_28, 2.452_994_616, 12.661), 17_474.128_120),
    ] {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Tri"}));
        run(&mut s, "sketch.line", json!({"points": corners}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "Tri", "distance": height, "operation": "new", "body_name": "N"}));
        run(&mut s, "sketch.create", json!({"plane": {"origin": middle, "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}, "name": "Prof"}));
        run(&mut s, "sketch.line", json!({"points": profile}));
        run(&mut s, "sketch.finish", json!({}));
        let axis = json!({"origin": middle, "dir": [0, 0, 1]});
        run(&mut s, "solid.revolve", json!({"sketch": "Prof", "axis": axis, "angle": "360 deg", "operation": "intersect", "targets": ["N"]}));
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
        let got = run(&mut s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap();
        assert!(rel(got, expected) < 1e-6, "{got}, by hand {expected}");
    }
}

/// #37653: a box with one side a hair outside a cone's small circle, all four corners trimmed by
/// the cone, then hollowed with its top open. The shell comes out the same whichever way round the
/// box stands. The cone's surface starts at +X, so turning the box takes that start from side to
/// side: on or beside the near side the shell was refused, for a boolean may start a cone anywhere.
///
/// The box is 7 high, its sides 4.00003, 4.9, 4.6, and 4.9 from the axis. The cone has radius 4 at
/// z = 0 and widens by 1.25 per mm. Cut across at z, the part is the box's rectangle within the
/// circle of the cone's radius there, 567.804435 in all. The hollow, from z = 0.4 up, is the
/// rectangle with sides 0.4 further in, within the circle 0.4 sqrt(1 + 1.25^2) smaller. That leaves
/// 117.174017.
#[test]
fn a_coned_box_is_hollowed_the_same_wherever_the_cone_s_surface_starts() {
    let thirteenth = |a: f64, b: f64| (a / 13.0, b / 13.0);
    // turned by 0, 23, 37, 53, 90, 180, -90, -37 and -23 degrees
    let turns =
        [(1.0, 0.0), thirteenth(12.0, 5.0), (0.8, 0.6), (0.6, 0.8), (0.0, 1.0), (-1.0, 0.0), (0.0, -1.0), (0.8, -0.6), thirteenth(12.0, -5.0)];
    for (cos, sin) in turns {
        let corner = |x: f64, y: f64| json!([x * cos - y * sin, x * sin + y * cos]);
        let sides = [corner(4.00003, 4.9), corner(-4.6, 4.9), corner(-4.6, -4.9), corner(4.00003, -4.9), corner(4.00003, 4.9)];
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY"}));
        run(&mut s, "sketch.line", json!({"points": sides}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "Sketch1", "distance": 7, "operation": "new", "body_name": "N"}));
        run(&mut s, "sketch.create", json!({"plane": "XZ"}));
        run(&mut s, "sketch.line", json!({"points": [[0, 0], [4, 0], [9, -4], [9, -20], [0, -20], [0, 0]]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.revolve", json!({"sketch": "Sketch2", "axis": "Z", "angle": "360 deg", "operation": "intersect", "targets": ["N"]}));
        let volume = |s: &mut Session| run(s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap();
        let whole = volume(&mut s);
        assert!((whole - 567.804_435).abs() < 1e-3, "{cos} {sin}: {whole}");
        run(&mut s, "solid.shell", json!({"faces": [[0, 0, 7]], "thickness": 0.4}));
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{cos} {sin}: {:?}", s.model.results);
        let hollow = volume(&mut s);
        assert!((hollow - 117.174_017).abs() < 1e-3, "{cos} {sin}: {hollow}");
    }
}

/// #37653: a cone's seam is moved off a side beside its small circle only where the cut needs it.
/// A shell made afterwards depends on where the seam ends, and here, with every side's hollow
/// inside the cone's, it was refused once the seam had been moved.
///
/// The box is 7 high, its sides 4.00004, 4.2, 4.3, and 4.1 from the axis. The cone has radius 4 at
/// z = 0 and widens by 1.5 per mm. Cut across at z, the part is the box's rectangle within the
/// circle of the cone's radius there, 475.293534 in all. The hollow, from z = 0.7 up, is the
/// rectangle with sides 0.7 further in, within the circle 0.7 sqrt(1 + 1.5^2) smaller. That leaves
/// 176.651803.
#[test]
fn a_box_cut_by_a_cone_0_00004_inside_its_side_is_hollowed() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    let sides = json!([[4.00004, 4.2], [-4.3, 4.2], [-4.3, -4.1], [4.00004, -4.1], [4.00004, 4.2]]);
    run(&mut s, "sketch.line", json!({"points": sides}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Sketch1", "distance": 7, "operation": "new", "body_name": "N"}));
    run(&mut s, "sketch.create", json!({"plane": "XZ"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [4, 0], [10, -4], [10, -20], [0, -20], [0, 0]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.revolve", json!({"sketch": "Sketch2", "axis": "Z", "angle": "360 deg", "operation": "intersect", "targets": ["N"]}));
    let volume = |s: &mut Session| run(s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap();
    let whole = volume(&mut s);
    assert!((whole - 475.293_534).abs() < 1e-3, "{whole}");
    run(&mut s, "solid.shell", json!({"faces": [[0, 0, 7]], "thickness": 0.7}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let hollow = volume(&mut s);
    assert!((hollow - 176.651_803).abs() < 1e-3, "{hollow}");
}
