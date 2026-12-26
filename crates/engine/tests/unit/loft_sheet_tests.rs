//! A loft between straight sections has planar side faces, so a lofted duct converts to sheet
//! metal (#13331).

use cad_geom::det::DetMath;
use serde_json::Value;
use solidcraft_derive::json;

use crate::Session;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    match s.execute(id, &p) {
        Ok(v) => v,
        Err(e) => panic!("{id} {p}: {e}"),
    }
}

/// The face types of body `b`, as `inspect.measure` counts them.
fn face_types(s: &mut Session, b: &str) -> Value {
    run(s, "inspect.measure", json!({ "bodies": [b] }))["bodies"][0]["face_types"].clone()
}

/// A square of half-width `half` sketched on the plane `z` up.
fn square(s: &mut Session, name: &str, half: f64, z: f64) {
    run(s, "sketch.create", json!({"plane": {"origin": [0, 0, z], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": name}));
    run(s, "sketch.rectangle.two_point", json!({"p0": [-half, -half], "p1": [half, half]}));
    run(s, "sketch.finish", json!({}));
}

/// #13331: a 110 mm square lofted to a 200 mm square 120 mm above it is a hopper whose four
/// sides each join two parallel lines, so they are planes; shelled 1.5 mm with both ends open,
/// it is a thin solid, which Recognize makes sheet metal with three corner bends (#6748: Convert
/// turns every face into a panel, Recognize reads a thin solid as a sheet metal part).
#[test]
fn a_loft_between_parallel_squares_converts_to_sheet_metal() {
    let mut s = crate::session();
    run(
        &mut s,
        "sheet.manage_rules",
        json!({"name": "Steel 1.5mm", "thickness": "1.5 mm", "bend_radius": "1.5 mm", "k_factor": "0.4", "active": true}),
    );
    square(&mut s, "Bottom", 55.0, 0.0);
    square(&mut s, "Top", 100.0, 120.0);
    run(&mut s, "solid.loft", json!({"sections": [{"sketch": "Bottom"}, {"sketch": "Top"}], "body_name": "Hopper"}));
    let types = face_types(&mut s, "Hopper");
    assert_eq!(types["plane"].as_u64(), Some(6), "{types}");
    run(&mut s, "solid.shell", json!({"body": "Hopper", "faces": [[0, 0, 120], [0, 0, 0]], "thickness": "1.5 mm", "direction": "inside"}));
    let types = face_types(&mut s, "Hopper");
    assert_eq!(types["plane"].as_u64(), Some(10), "{types}");
    run(
        &mut s,
        "sheet.recognize",
        json!({"body": "Hopper", "face": [0, -77.5, 60], "bends": [[77.5, 77.5, 60], [77.5, -77.5, 60], [-77.5, -77.5, 60]]}),
    );
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    // The three corners picked are bends of the rule's R 1.5, the fourth is cut open. Each bend
    // turns as far as its two sides' normals part: a side rises 120 while it runs out
    // 100 − 55 = 45, so its outward normal is (1, 0, −45/120) and the next side's (0, 1, −45/120),
    // and the bend is acos(0.375² / (1 + 0.375²)) = acos(0.140625 / 1.140625) = 82.9181°.
    let flat = run(&mut s, "sheet.flat_pattern", json!({"body": "Hopper"}));
    let bends = flat["bends"].as_array().cloned().unwrap_or_default();
    assert_eq!(bends.len(), 3, "{flat}");
    let turn = (0.140625f64 / 1.140625).det_acos().to_degrees();
    for b in &bends {
        assert!((b["radius"].as_f64().unwrap_or(f64::NAN) - 1.5).abs() < 1e-9, "{b}");
        assert!((b["angle_deg"].as_f64().unwrap_or(f64::NAN).abs() - turn).abs() < 1e-6, "{b} vs {turn}");
    }
}

/// Two equal squares loft to a square prism: six planes.
#[test]
fn a_loft_between_equal_squares_is_a_prism_of_planes() {
    let mut s = crate::session();
    square(&mut s, "Bottom", 55.0, 0.0);
    square(&mut s, "Top", 55.0, 120.0);
    run(&mut s, "solid.loft", json!({"sections": [{"sketch": "Bottom"}, {"sketch": "Top"}], "body_name": "Prism"}));
    let types = face_types(&mut s, "Prism");
    assert_eq!(types["plane"].as_u64(), Some(6), "{types}");
}

/// A loft between two equal 20 x 10 rectangles on planes 45° apart that share one of their long
/// sides on the planes' common line (the x axis) is a ruled wedge: each cross-section across x
/// is the triangle (0, 0), (10, 0), 10·(cos 45°, sin 45°), so the volume is 20 · ½ · 10 · 10 ·
/// sin 45° mm³. It may also be refused in words, but today it fails with a bare "SMLib failed
/// (status 1001)" ([T-156](https://tickets.solidcraft.io/t/156)). With the rectangles 5 mm off
/// the line it builds.
#[test]
fn a_loft_between_sections_sharing_an_edge_on_their_planes_common_line_is_a_wedge() {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "A"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [20, 10]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "construct.plane.at_angle", json!({"base": "XY", "axis": "X", "angle": "45 deg", "name": "Tilt"}));
    run(&mut s, "sketch.create", json!({"plane": "Tilt", "name": "B"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [20, 10]}));
    run(&mut s, "sketch.finish", json!({}));
    let loft = json!({"sections": [{"sketch": "A", "profiles": [0]}, {"sketch": "B", "profiles": [0]}], "operation": "new", "body_name": "Wedge"});
    match s.execute("solid.loft", &loft) {
        Ok(_) => {
            let want = 20.0 * 0.5 * 10.0 * 10.0 * std::f64::consts::FRAC_1_SQRT_2;
            let got = run(&mut s, "inspect.measure", json!({"bodies": ["Wedge"]}))["bodies"][0]["volume_mm3"].as_f64().unwrap();
            assert!((got - want).abs() < 1e-6 * want, "{got} vs {want}");
        }
        Err(e) => assert!(!e.to_string().contains("status 1001"), "{e}"),
    }
}

/// Three five-sided sections, corners typed to two decimals, whose short side (5.8, 0.05 and 0.39
/// long) turns round on the way: near the turn the sides next to it cross by less than 0.001 mm.
/// Nobody sees that, and SolidCraft 0.72.0 built a sound body, so it builds, and can be filleted.
/// The volume, 72 893.1 mm³, is the integral of the area between the corners' own curves.
#[test]
fn a_loft_whose_walls_cross_by_a_hair_builds() {
    let mut s = Session::default();
    let ends = [(0.0, [5.48, -21.56], [3.81, -27.33]), (30.0, [4.65, -24.42], [4.64, -24.47]), (60.0, [4.7, -24.26], [4.59, -24.63])];
    for (x, a, b) in ends {
        run(&mut s, "sketch.create", json!({"plane": {"origin": [x, 0, 0], "x_dir": [0, 1, 0], "y_dir": [0, 0, 1]}, "name": format!("S{x}")}));
        run(&mut s, "sketch.line", json!({"points": [a, b, [25.31, 0.74], [-4.46, 23.49], [-23.68, -9.32], a]}));
        run(&mut s, "sketch.finish", json!({}));
    }
    run(&mut s, "solid.loft", json!({"sections": [{"sketch": "S0"}, {"sketch": "S30"}, {"sketch": "S60"}], "body_name": "Bar"}));
    let bar = run(&mut s, "inspect.measure", json!({"bodies": ["Bar"]}))["bodies"][0].clone();
    assert_eq!(bar["closed"], json!(true), "{bar}");
    assert!((bar["volume_mm3"].as_f64().unwrap() - 72_893.1).abs() < 0.5, "{bar}");
    run(&mut s, "solid.fillet", json!({"edges": [[0, 10.425, 12.115]], "radius": 0.5}));
}

/// Three seven-sided sections, corners typed to two decimals, whose short side (0.22, 0.02 and 6
/// long) is turned round by up to 0.054 mm near x = 10. The walls next to it change places by only
/// 0.007 mm there, and that is what counts: it builds, as in 0.72.0. The volume, 91 545.1 mm³, is
/// the integral of the area between the corners' own curves.
#[test]
fn a_loft_whose_short_side_turns_further_than_its_walls_cross_builds() {
    let mut s = Session::default();
    let ends = [(0.0, [24.95, -0.1], [25.03, 0.1]), (15.750696, [24.98, -0.01], [24.99, 0.01]), (58.96575, [23.91, -2.8], [26.06, 2.8])];
    for (i, (x, a, b)) in ends.into_iter().enumerate() {
        run(&mut s, "sketch.create", json!({"plane": {"origin": [x, 0, 0], "x_dir": [0, 1, 0], "y_dir": [0, 0, 1]}, "name": format!("S{i}")}));
        let rest = [[9.09, 21.65], [-9.39, 21.65], [-24.99, 0.0], [-9.72, -21.65], [14.34, -21.65]];
        run(&mut s, "sketch.line", json!({"points": [a, b, rest[0], rest[1], rest[2], rest[3], rest[4], a]}));
        run(&mut s, "sketch.finish", json!({}));
    }
    run(&mut s, "solid.loft", json!({"sections": [{"sketch": "S0"}, {"sketch": "S1"}, {"sketch": "S2"}], "body_name": "Bar"}));
    let bar = run(&mut s, "inspect.measure", json!({"bodies": ["Bar"]}))["bodies"][0].clone();
    assert_eq!(bar["closed"], json!(true), "{bar}");
    assert!((bar["volume_mm3"].as_f64().unwrap() - 91_545.1).abs() < 0.5, "{bar}");
}

/// A slot 16 deep in a plate, its sides along each other and 2.1, 0.1, 0.06 and 10.2 apart at the
/// four sections, corners typed to two decimals. On the way through these widths the slot turns
/// inside out, by 0.39 mm at most. Its sides cross only for a moment as they change places, by a
/// hair, yet that is no hairline: it is refused.
#[test]
fn a_slot_that_turns_inside_out_is_refused_though_its_sides_cross_by_a_hair() {
    let mut s = Session::default();
    let slot = [
        (0.0, [[-21.48, -21.08], [-10.99, -8.98], [-9.38, -10.38], [-19.87, -22.48]]),
        (30.0, [[-20.31, -22.1], [-9.82, -9.99], [-9.74, -10.06], [-20.23, -22.16]]),
        (51.985958, [[-19.67, -22.65], [-9.18, -10.55], [-9.14, -10.59], [-19.62, -22.69]]),
        (81.985958, [[-23.51, -19.32], [-13.02, -7.22], [-5.29, -13.92], [-15.78, -26.02]]),
    ];
    for (i, (x, [a, b, c, d])) in slot.into_iter().enumerate() {
        run(&mut s, "sketch.create", json!({"plane": {"origin": [x, 0, 0], "x_dir": [0, 1, 0], "y_dir": [0, 0, 1]}, "name": format!("S{i}")}));
        let start = [22.67, -19.65];
        run(&mut s, "sketch.line", json!({"points": [start, [-22.67, 19.65], [-42.32, -3.03], a, b, c, d, [3.03, -42.32], start]}));
        run(&mut s, "sketch.finish", json!({}));
    }
    let loft = json!({"sections": [{"sketch": "S0"}, {"sketch": "S1"}, {"sketch": "S2"}, {"sketch": "S3"}], "body_name": "Slot"});
    let refused = s.execute("solid.loft", &loft).unwrap_err().to_string();
    assert!(refused.contains("loft walls cross"), "{refused}");
}

/// The same in a plate that turns by 44 degrees from each section to the next, so by the last one
/// the slot opens the other way than at the first: near x = 81 it is inside out by 0.135 mm along
/// its whole depth, and it is refused.
#[test]
fn a_slot_that_turns_inside_out_in_a_strongly_turning_loft_is_refused() {
    let mut s = Session::default();
    let sections = [
        [[-29.09, 16.69], [4.1, -33.29], [29.09, -16.69], [15.83, 3.28], [0.56, -6.85], [-6.09, 3.18], [9.17, 13.31], [-4.1, 33.29]],
        [[-32.53, -8.17], [26.05, -21.13], [32.53, 8.17], [3.49, 14.59], [-0.46, -3.3], [-0.97, -3.18], [2.99, 14.7], [-26.05, 21.13]],
        [[-17.76, -28.45], [33.42, 2.87], [17.76, 28.45], [-7.72, 12.86], [1.84, -2.77], [1.63, -2.89], [-7.94, 12.73], [-33.42, -2.87]],
        [[6.96, -32.81], [22.07, 25.25], [-6.96, 32.81], [-14.49, 3.87], [3.23, -0.75], [3.19, -0.93], [-14.54, 3.69], [-22.07, -25.25]],
    ];
    for (i, corners) in sections.into_iter().enumerate() {
        run(&mut s, "sketch.create", json!({"plane": {"origin": [30 * i, 0, 0], "x_dir": [0, 1, 0], "y_dir": [0, 0, 1]}, "name": format!("S{i}")}));
        let closed: Vec<[f64; 2]> = corners.iter().chain(corners.first()).copied().collect();
        run(&mut s, "sketch.line", json!({"points": closed}));
        run(&mut s, "sketch.finish", json!({}));
    }
    let loft = json!({"sections": [{"sketch": "S0"}, {"sketch": "S1"}, {"sketch": "S2"}, {"sketch": "S3"}], "body_name": "Turned"});
    let refused = s.execute("solid.loft", &loft).unwrap_err().to_string();
    assert!(refused.contains("loft walls cross"), "{refused}");
}

/// `loft-walls-cross-0.67.1.sc` was saved by the SolidCraft 0.67.1 release CLI: #30969's loft
/// through three rounded rectangles at x = 70, 120 and 200 (top 97.6, 182.6 and 357.6 mm, corner
/// radii 43, 67 and 67), whose top wall passes through itself between the first two sections. That
/// release built it, 4,631,961.9 mm³. Opened now, the user is told the loft came out differently,
/// the saved body is shown and kept, and Undo shows the rebuilt loft refused because its walls cross.
#[test]
fn a_loft_whose_walls_cross_saved_by_0_67_1_says_so_on_open() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/loft-walls-cross-0.67.1.sc");
    let mut opened = crate::session();
    opened.open_stale = Some(Box::new(|_| panic!("nothing view-only is shown")));
    run(&mut opened, "doc.open", json!({"path": path}));
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently") && said.contains("The body as it was saved is kept"), "{said}");
    let refused = |s: &Session| s.model.results.iter().filter_map(|r| r.error.as_deref()).any(|e| e.contains("loft walls cross"));
    let volumes = |s: &mut Session| -> Vec<f64> {
        let names: Vec<String> = s.model.state().bodies.iter().map(|b| b.name.clone()).collect();
        names.iter().map(|name| run(s, "inspect.measure", json!({"bodies": [name]}))["bodies"][0]["volume_mm3"].as_f64().unwrap()).collect()
    };
    let as_saved = |volumes: &[f64]| matches!(volumes, [only] if (only - 4_631_961.9).abs() < 0.1);
    // Opening forgives: the saved body is shown and kept, as a base feature. The Loft itself says
    // why it is no longer built.
    let shown = volumes(&mut opened);
    assert!(as_saved(&shown), "the saved body is shown: {shown:?}");
    assert!(refused(&opened), "the loft says its walls cross");
    // Undo shows the rebuild instead, where the refused loft leaves no body.
    run(&mut opened, "edit.undo", json!({}));
    assert!(refused(&opened), "the rebuilt loft is refused");
    let rebuilt = volumes(&mut opened);
    assert!(rebuilt.is_empty(), "the refused loft leaves no body: {rebuilt:?}");
    // Redo keeps the saved body again.
    run(&mut opened, "edit.redo", json!({}));
    let kept = volumes(&mut opened);
    assert!(as_saved(&kept), "the saved body is kept after redo: {kept:?}");
}

/// `loft-groove-floor-turns-0.70.0.sc` was saved by the SolidCraft 0.70.0 release CLI: #36702's
/// plate 60 x 30 with a V-groove 15 deep, its flat floor 10, 0.5 and 0.5 mm wide at x = 0, 30 and
/// 60. The smooth curve through those widths goes below zero between the last two sections, so
/// the groove's sides cross there. That release built it, 101,625.02 mm³. Opened now, the saved
/// body is shown and kept and the user is told why it is no longer built.
#[test]
fn a_loft_whose_flat_floor_turns_round_saved_by_0_70_0_says_so_on_open() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/loft-groove-floor-turns-0.70.0.sc");
    let mut opened = crate::session();
    opened.open_stale = Some(Box::new(|_| panic!("nothing view-only is shown")));
    run(&mut opened, "doc.open", json!({"path": path}));
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently") && said.contains("The body as it was saved is kept"), "{said}");
    assert!(opened.model.results.iter().filter_map(|r| r.error.as_deref()).any(|e| e.contains("loft walls cross")));
    let names: Vec<String> = opened.model.state().bodies.iter().map(|b| b.name.clone()).collect();
    let volumes: Vec<f64> = names
        .iter()
        .map(|name| run(&mut opened, "inspect.measure", json!({"bodies": [name]}))["bodies"][0]["volume_mm3"].as_f64().unwrap())
        .collect();
    assert!(matches!(volumes.as_slice(), [only] if (only - 101_625.02).abs() < 0.1), "the saved body is shown: {volumes:?}");
}

/// `loft-groove-floor-turned-0.70.0.sc` was saved by the SolidCraft 0.70.0 release CLI: the same
/// plate turned 17 degrees about x, so that no wall of the groove lies along an axis. Its volume
/// and the crossing are those of the plate above.
#[test]
fn a_turned_loft_whose_flat_floor_turns_round_saved_by_0_70_0_says_so_on_open() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/loft-groove-floor-turned-0.70.0.sc");
    let mut opened = crate::session();
    opened.open_stale = Some(Box::new(|_| panic!("nothing view-only is shown")));
    run(&mut opened, "doc.open", json!({"path": path}));
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently") && said.contains("The body as it was saved is kept"), "{said}");
    assert!(opened.model.results.iter().filter_map(|r| r.error.as_deref()).any(|e| e.contains("loft walls cross")));
    let names: Vec<String> = opened.model.state().bodies.iter().map(|b| b.name.clone()).collect();
    let volumes: Vec<f64> = names
        .iter()
        .map(|name| run(&mut opened, "inspect.measure", json!({"bodies": [name]}))["bodies"][0]["volume_mm3"].as_f64().unwrap())
        .collect();
    assert!(matches!(volumes.as_slice(), [only] if (only - 101_625.02).abs() < 0.1), "the saved body is shown: {volumes:?}");
}

/// `loft-groove-floor-rounded-0.69.0.sc` was saved by the SolidCraft 0.69.0 release CLI: a plate
/// turned 17 degrees in its sketches, its corners typed to 4 places, lofted through sections at
/// z = 0, 30 and 60 whose V-groove has a floor 10, 0.5 and 0.5 wide. The groove's sides cross.
/// The saved volume counts the crossed part as negative: the section's area is 1575 - 7.5 w, the
/// floor's width w = 19 t² - 28.5 t + 10 with mean 25/12, so 60 (1575 - 15.625) = 93 562.5.
#[test]
fn a_loft_of_a_groove_typed_as_rounded_numbers_saved_by_0_69_0_says_so_on_open() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/loft-groove-floor-rounded-0.69.0.sc");
    let mut opened = crate::session();
    opened.open_stale = Some(Box::new(|_| panic!("nothing view-only is shown")));
    run(&mut opened, "doc.open", json!({"path": path}));
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently") && said.contains("The body as it was saved is kept"), "{said}");
    assert!(opened.model.results.iter().filter_map(|r| r.error.as_deref()).any(|e| e.contains("loft walls cross")));
    let names: Vec<String> = opened.model.state().bodies.iter().map(|b| b.name.clone()).collect();
    let volumes: Vec<f64> = names
        .iter()
        .map(|name| run(&mut opened, "inspect.measure", json!({"bodies": [name]}))["bodies"][0]["volume_mm3"].as_f64().unwrap())
        .collect();
    assert!(matches!(volumes.as_slice(), [only] if (only - 93_562.5).abs() < 0.5), "the saved body is shown: {volumes:?}");
}

/// `loft-groove-floor-typed-0.71.0.sc` was saved by the SolidCraft 0.71.0 release CLI: the turned
/// plate above with the corners of its three sketches typed to two decimals, so that the groove's
/// floor turns a little from section to section. Its walls cross as they do there.
#[test]
fn a_loft_of_typed_corners_whose_flat_floor_turns_round_saved_by_0_71_0_says_so_on_open() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/loft-groove-floor-typed-0.71.0.sc");
    let mut opened = crate::session();
    opened.open_stale = Some(Box::new(|_| panic!("nothing view-only is shown")));
    run(&mut opened, "doc.open", json!({"path": path}));
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently") && said.contains("The body as it was saved is kept"), "{said}");
    assert!(opened.model.results.iter().filter_map(|r| r.error.as_deref()).any(|e| e.contains("loft walls cross")));
    let volume = run(&mut opened, "inspect.measure", json!({"bodies": ["A"]}))["bodies"][0]["volume_mm3"].as_f64().unwrap();
    assert!((volume - 101_624.22).abs() < 0.1, "the saved body is shown: {volume}");
}

/// `loft-groove-round-a-bend-0.72.0.sc` was saved by the SolidCraft 0.72.0 release CLI: a block 40
/// by 20 with an upright groove 10 deep, lofted through three sections round a bend of 90 degrees,
/// the groove 30, 1 and 1 wide. The groove's sides pass through each other by up to 0.55 mm (#40787).
/// The saved volume is that between the curves through the corners, 68 277.5 summed by hand.
/// `loft-groove-round-a-bend-0.73.0.sc` is the same loft saved by the 0.73.0 release CLI.
#[test]
fn a_loft_round_a_bend_whose_groove_crosses_itself_saved_by_0_72_0_and_0_73_0_says_so_on_open() {
    for release in ["0.72.0", "0.73.0"] {
        let file = format!("src/tests/fixtures/loft-groove-round-a-bend-{release}.sc");
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(file);
        let mut opened = crate::session();
        opened.open_stale = Some(Box::new(|_| panic!("nothing view-only is shown")));
        run(&mut opened, "doc.open", json!({"path": path}));
        let said = opened.settle_recheck(true).join(" ");
        assert!(said.contains("came out differently") && said.contains("The body as it was saved is kept"), "{release}: {said}");
        assert!(opened.model.results.iter().filter_map(|r| r.error.as_deref()).any(|e| e.contains("loft walls cross")), "{release}");
        let volume = run(&mut opened, "inspect.measure", json!({"bodies": ["Loft"]}))["bodies"][0]["volume_mm3"].as_f64().unwrap();
        assert!((volume - 68_277.5).abs() < 0.5, "{release}: the saved body is shown: {volume}");
    }
}

/// A loft through `sections` in upright planes round the z axis: the angle of each plane, and its
/// corners by their distance from (`radius`, 0) and their height.
fn loft_round_a_bend<const N: usize>(radius: f64, sections: &[(f64, [[f64; 2]; N])]) -> Result<f64, String> {
    let mut s = crate::session();
    for (i, (angle, corners)) in sections.iter().enumerate() {
        let (sin, cos) = angle.det_sin_cos();
        let plane = json!({"origin": [radius * cos, radius * sin, 0], "x_dir": [cos, sin, 0], "y_dir": [0, 0, 1]});
        run(&mut s, "sketch.create", json!({"name": format!("S{i}"), "plane": plane}));
        let closed: Vec<_> = corners.iter().chain(corners.first()).collect();
        run(&mut s, "sketch.line", json!({"points": closed}));
        run(&mut s, "sketch.finish", json!({}));
    }
    let picked: Vec<_> = (0..sections.len()).map(|i| json!({"sketch": format!("S{i}")})).collect();
    s.execute("solid.loft", &json!({"sections": picked, "body_name": "Loft"})).map_err(|e| e.to_string())?;
    let measured = run(&mut s, "inspect.measure", json!({"bodies": ["Loft"]}));
    Ok(measured["bodies"][0]["volume_mm3"].as_f64().unwrap())
}

/// Two lofts round a bend with a short side that turns round between the sections, so that the long
/// sides beside it pass through each other. In the first by no more than 0.0055 mm, which nobody
/// sees: it builds with the volume it has in SolidCraft 0.72.0, 123 504.76. In the second the short
/// side is 6 mm long and turns right round, and the long sides pass each other by over 0.3 mm: it is
/// refused (#40787). Both depths were measured on 0.72.0's own walls, apart from the kernel's check.
#[test]
fn a_loft_round_a_bend_is_refused_only_where_its_walls_cross_enough_to_see() {
    let thin = |a, b| [a, b, [2.75, 25.0], [-24.6, 0.0], [-5.98, -25.0]];
    let volume = loft_round_a_bend(
        45.0,
        &[
            (0.0, thin([21.83, 0.26], [27.46, -0.26])),
            (1.0816293256275138, thin([24.7, -0.01], [24.59, 0.01])),
            (1.3892066611417875, thin([24.88, -0.02], [24.4, 0.02])),
            (2.2469505842808752, thin([24.63, 0.0], [24.65, 0.0])),
        ],
    )
    .expect("a crossing of 0.0055 mm is kept");
    assert!((volume - 123_504.76).abs() < 0.1, "{volume}");
    let turned = |a, b| [a, b, [11.027, 23.776], [-19.119, 14.695], [-19.521, -14.695], [4.015, -23.776]];
    let refused = loft_round_a_bend(
        90.0,
        &[
            (0.0, turned([26.383, -2.55], [23.223, 2.55])),
            (1.6147435231707457, turned([24.797, 0.009], [24.808, -0.009])),
            (2.809573757939824, turned([23.223, 2.55], [26.383, -2.55])),
        ],
    )
    .expect_err("the long sides pass through each other");
    assert!(refused.contains("loft walls cross"), "{refused}");
}

/// `loft-shifted-sections-0.69.0.sc` was saved by the SolidCraft 0.69.0 release CLI: the
/// three-section loft of #33625 (4 mm square at z = 1000, R 2 circle at z = 1010, 12 mm square at
/// z = 1016). 0.69.0 spaced its sections by homogeneous control points, so lying at z = 1000 shrank
/// the loft to 378.038785 mm³. A saved design keeps its shape: opened now it rebuilds to that,
/// without a word. The same loft made new beside it has the volume it has at z = 0.
#[test]
fn a_shifted_loft_saved_by_0_69_0_keeps_its_shape_and_a_new_one_does_not_shrink() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/loft-shifted-sections-0.69.0.sc");
    let mut opened = crate::session();
    run(&mut opened, "doc.open", json!({"path": path}));
    let vol = |s: &mut Session, body: &str| run(s, "inspect.measure", json!({"bodies": [body]}))["bodies"][0]["volume_mm3"].as_f64().unwrap();
    let said = opened.settle_recheck(true).join(" ");
    assert!(!said.contains("differently"), "{said}");
    let saved = 378.03878487781975;
    let mut rebuilt = Session::new(solidcraft_doc::Document::from_json(&opened.doc.to_json()).unwrap());
    for s in [&mut opened, &mut rebuilt] {
        let kept = vol(s, "Loft");
        assert!((kept - saved).abs() < 1e-9 * saved, "as 0.69.0 made it: {kept} vs {saved}");
    }
    let sections = json!([{"sketch": "S1"}, {"sketch": "S2"}, {"sketch": "S3"}]);
    run(&mut opened, "solid.loft", json!({"sections": sections, "body_name": "New"}));
    let shifted = vol(&mut opened, "New");

    let mut origin = crate::session();
    square(&mut origin, "S1", 2.0, 0.0);
    run(&mut origin, "sketch.create", json!({"plane": {"origin": [0, 0, 10], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "S2"}));
    run(&mut origin, "sketch.circle.center", json!({"center": [0, 0], "radius": 2}));
    run(&mut origin, "sketch.finish", json!({}));
    square(&mut origin, "S3", 6.0, 16.0);
    run(&mut origin, "solid.loft", json!({"sections": sections, "body_name": "Loft"}));
    let at_origin = vol(&mut origin, "Loft");
    assert!((shifted - at_origin).abs() < 1e-5 * at_origin, "new at z = 1000 {shifted}, at z = 0 {at_origin}");
    assert!((shifted - saved).abs() > 10.0, "0.69.0's was {saved}, a new one is {shifted}");
}
