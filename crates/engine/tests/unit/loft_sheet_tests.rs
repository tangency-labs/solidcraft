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

/// The line from x = −10 to 10 sketched `y` across on the plane `z` up.
fn line_section(s: &mut Session, name: &str, y: f64, z: f64) {
    run(s, "sketch.create", json!({"plane": {"origin": [0, 0, z], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": name}));
    run(s, "sketch.line", json!({"points": [[-10, y], [10, y]], "ids": ["l"]}));
    run(s, "sketch.finish", json!({}));
}

fn measure(s: &Session, body: &str) -> solidcraft_kernel::BodyMeasure {
    solidcraft_kernel::measure(&s.world_state().unwrap().body(body).unwrap().body).unwrap()
}

/// A Surface Loft kept between two of its sections still runs through all of them: lines 20
/// long at z = 0, 10 and 20, the middle one 5 out along y. The loft through three sections
/// spaced evenly (chord parameters 0, ½, 1 both ways round, by symmetry) is the quadratic
/// through them, z = 20t and y = 20t(1 − t), so its side is the parabola y = z − z²/20 swept
/// 20 along x. Kept between the first two sections it is that sheet for z from 0 to 10: area
/// 20 ∫₀¹⁰ √(1 + (1 − z/10)²) dz = 200 ∫₀¹ √(1 + w²) dw = 100 (√2 + asinh 1) = 229.559, half
/// the whole loft's, and not the plane a loft through those two alone makes, 20 √(10² + 5²) =
/// 223.607. Its far edge is the middle line, so it reaches z = 10 and y = 5 and stops there.
#[test]
fn a_surface_loft_kept_between_two_sections_is_the_whole_lofts_part_between_them() {
    let mut s = crate::session();
    line_section(&mut s, "A", 0.0, 0.0);
    line_section(&mut s, "B", 5.0, 10.0);
    line_section(&mut s, "C", 0.0, 20.0);
    let sections = json!([{"sketch": "A", "curves": ["l"]}, {"sketch": "B", "curves": ["l"]}, {"sketch": "C", "curves": ["l"]}]);
    run(&mut s, "surface.loft", json!({"sections": sections, "body_name": "Whole"}));
    run(&mut s, "surface.loft", json!({"sections": sections, "keep_between": [0, 1], "body_name": "Kept", "name": "KeptLoft"}));
    run(&mut s, "surface.loft", json!({"sections": [{"sketch": "A", "curves": ["l"]}, {"sketch": "B", "curves": ["l"]}], "body_name": "Two"}));
    let (whole, kept, two) = (measure(&s, "Whole"), measure(&s, "Kept"), measure(&s, "Two"));
    let exact = 100.0 * (2f64.sqrt() + 1f64.det_asinh());
    assert!((kept.area - exact).abs() < 1e-6 * exact, "kept area {} vs {exact}", kept.area);
    assert!((kept.area - whole.area / 2.0).abs() < 1e-9 * whole.area, "kept {} is half of whole {}", kept.area, whole.area);
    assert!((two.area - 20.0 * 125f64.sqrt()).abs() < 1e-6, "two-section loft {}", two.area);
    let top = kept.bbox.max;
    assert!((top.z - 10.0).abs() < 1e-6 && (top.y - 5.0).abs() < 1e-6, "kept reaches the middle line and stops: {:?}", kept.bbox);
    // Saved with the feature, and the first and last sections are the whole loft.
    assert!(s.doc.to_json().contains("\"keep_between\""), "the two sections are saved");
    run(&mut s, "surface.loft", json!({"sections": sections, "keep_between": [0, 2], "body_name": "All"}));
    assert!((measure(&s, "All").area - whole.area).abs() < 1e-9 * whole.area);
    for bad in [json!([1, 1]), json!([2, 1]), json!([0, 3]), json!([-1, 1]), json!([0]), json!("0, 1")] {
        let err = s.execute("surface.loft", &json!({"sections": sections, "keep_between": bad, "body_name": "Bad"}));
        assert!(err.is_err(), "keep_between {bad} is refused");
    }
}

/// A section drawn as one line beside one drawn as 16 (a zigzag, a corner at each joint): the
/// loft halves the one line into 16 walls, each narrower than an eighth of the line, and keeping
/// it between those two sections still finds each wall's part. The first and last sections are
/// the same line 10 to either side of the zigzag, so the loft is its own mirror image in the
/// zigzag's plane and the part kept is half the whole loft's area, in as many walls.
#[test]
fn a_surface_loft_kept_between_a_whole_line_and_one_drawn_in_pieces_builds() {
    let mut s = crate::session();
    let pieces: Vec<String> = (0..16).map(|k| format!("p{k}")).collect();
    let points: Vec<[i32; 2]> = (0..=16).map(|x| [x, x % 2]).collect();
    for (name, y, z) in [("A", 0, 0), ("B", 5, 10), ("C", 0, 20)] {
        run(&mut s, "sketch.create", json!({"name": name, "plane": {"origin": [0, y, z], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}}));
        let line = if name == "B" { json!({"points": points, "ids": pieces}) } else { json!({"points": [[0, 0], [16, 0]], "ids": ["l"]}) };
        run(&mut s, "sketch.line", line);
        run(&mut s, "sketch.finish", json!({}));
    }
    let sections = json!([{"sketch": "A", "curves": ["l"]}, {"sketch": "B", "curves": pieces}, {"sketch": "C", "curves": ["l"]}]);
    run(&mut s, "surface.loft", json!({"sections": sections, "body_name": "Whole"}));
    run(&mut s, "surface.loft", json!({"sections": sections, "keep_between": [0, 1], "body_name": "Kept"}));
    let (whole, kept) = (measure(&s, "Whole").area, measure(&s, "Kept").area);
    assert!((kept - whole / 2.0).abs() < 1e-6 * whole, "kept {kept} is half of whole {whole}");
    for body in ["Whole", "Kept"] {
        assert_eq!(s.world_state().unwrap().body(body).unwrap().body.face_count(), 16, "{body}");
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
    assert!(s.model.results.iter().all(|r| r.warning.is_none()), "{:?}", s.model.results);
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

/// Two designs saved by the SolidCraft 0.72.0 release CLI, a comb outline lofted 40 mm up to a round
/// section, whose walls crossed each other: `loft-comb-to-circle-0.72.0.sc` (#34009, 20 edges to a
/// circle, 13,440.95 mm³) and `loft-comb-to-ellipse-0.72.0.sc` (#39992, 16 edges to an ellipse,
/// 11,014.09 mm³). Their walls now stay apart. Opened, the saved body is shown and kept and the user
/// is told the loft came out differently, and Undo shows it rebuilt: 40 mm times the mean of the
/// areas of the sections between, 15,080 and 12,600 mm³ by adding them up apart from the kernel (how
/// a wide arc's points are spaced moves it by less than 1 %).
#[test]
fn a_loft_of_a_comb_to_a_round_section_saved_by_0_72_0_is_kept_as_saved() {
    for (file, saved, now) in [("loft-comb-to-circle-0.72.0.sc", 13_440.95, 15_080.0), ("loft-comb-to-ellipse-0.72.0.sc", 11_014.09, 12_600.0)] {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures").join(file);
        let mut opened = crate::session();
        opened.open_stale = Some(Box::new(|_| panic!("nothing view-only is shown")));
        run(&mut opened, "doc.open", json!({"path": path}));
        let volume = |s: &mut Session| run(s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap();
        let said = opened.settle_recheck(true).join(" ");
        assert!(said.contains("came out differently") && said.contains("Undo"), "{file}: {said}");
        let kept = volume(&mut opened);
        assert!((kept - saved).abs() < 0.01, "{file}, the saved body is shown: {kept}");
        run(&mut opened, "edit.undo", json!({}));
        let rebuilt = volume(&mut opened);
        assert!((rebuilt - now).abs() < 0.01 * now, "{file}, rebuilt: {rebuilt}");
        assert!(opened.model.results.iter().all(|r| r.error.is_none()), "{file}: {:?}", opened.model.results);
    }
}

/// A comb outline lofted through a circle to the comb again, 40 mm apart, folds its side faces
/// through each other on the +x side (sections of a mesh of the body 0.72.0 made cross themselves
/// 14.5 to 18.5 mm from either end): refused, saying what to do. Through a square its walls stay
/// apart, and it builds as before, 33,786.11 mm³ in 0.72.0.
#[test]
fn a_loft_through_three_sections_whose_walls_cross_is_refused() {
    let comb = json!({"points": [[-18, 0], [18, 0], [18, 16], [14, 16], [14, 6], [10, 6], [10, 16], [6, 16], [6, 6], [2, 6], [2, 16], [-2, 16], [-2, 6], [-6, 6], [-6, 16], [-10, 16], [-10, 6], [-14, 6], [-14, 16], [-18, 16]], "infer": false, "closed": true});
    let loft = |command: &str, middle: Value| {
        let mut s = crate::session();
        for (z, command, curve) in [(0, "sketch.line", &comb), (40, command, &middle), (80, "sketch.line", &comb)] {
            run(&mut s, "sketch.create", json!({"plane": "XY", "offset": z}));
            run(&mut s, command, curve.clone());
            run(&mut s, "sketch.finish", json!({}));
        }
        let made =
            s.execute("solid.loft", &json!({"sections": [{"sketch": "Sketch1"}, {"sketch": "Sketch2"}, {"sketch": "Sketch3"}], "operation": "new"}));
        (s, made)
    };
    let (_, made) = loft("sketch.circle.center", json!({"center": [0, 8], "radius": 10}));
    let said = made.map(|v| v.to_string()).unwrap_err().to_string();
    assert!(said.contains("loft walls cross") && said.contains("add an intermediate section"), "{said}");
    let (mut s, made) = loft("sketch.line", json!({"points": [[-10, -2], [10, -2], [10, 18], [-10, 18]], "infer": false, "closed": true}));
    assert!(made.is_ok(), "{made:?}");
    let volume = run(&mut s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap();
    assert!((volume - 33_786.11).abs() < 0.01, "{volume}");
}

/// A dovetail outline lofted through a circle to itself: beside the slot's mouth two walls pass
/// through each other by 0.14 mm on a body 94 mm across (the loop the 0.72.0 body's surfaces cut
/// off at heights about 16 mm from either end, measured apart from the kernel), less than 0.2 % of
/// its size. It is made, and its warning says so, with the place and what helps; the warning is kept
/// when the design is saved and opened. Through a square there is none.
#[test]
fn a_loft_whose_walls_cross_slightly_is_made_and_says_so() {
    let dovetail = json!({"points": [[-20, -10], [20, -10], [20, 8], [5.3, 8], [11.2, -7.2], [-11.2, -7.2], [-5.3, 8], [-20, 8]], "infer": false, "closed": true});
    let loft = |command: &str, middle: Value| {
        let mut s = crate::session();
        for (z, command, curve) in [(0, "sketch.line", &dovetail), (40, command, &middle), (80, "sketch.line", &dovetail)] {
            run(&mut s, "sketch.create", json!({"plane": "XY", "offset": z}));
            run(&mut s, command, curve.clone());
            run(&mut s, "sketch.finish", json!({}));
        }
        let made =
            run(&mut s, "solid.loft", json!({"sections": [{"sketch": "Sketch1"}, {"sketch": "Sketch2"}, {"sketch": "Sketch3"}], "operation": "new"}));
        (s, made)
    };
    let (s, made) = loft("sketch.circle.center", json!({"center": [3.5, 0], "radius": 12}));
    let said = made["warning"].as_str().unwrap_or_default();
    assert!(said.contains("walls cross each other slightly, by about 0.1") && said.contains("a simpler section between"), "{made}");
    let saved = s.model.saved(&s.doc).unwrap();
    let bytes = solidcraft_io::write_design_container_with_cache(&s.doc, solidcraft_io::DesignCompression::Fast, None, Some(&saved)).unwrap();
    let (doc, cache) = solidcraft_io::read_design_with_model(&bytes).unwrap();
    let model = solidcraft_doc::Model::adopt(&doc, &cache.expect("saved model cache")).unwrap();
    assert!(model.results.iter().any(|r| r.warning.as_deref() == Some(said)), "{:?}", model.results);
    let (_, made) = loft("sketch.line", json!({"points": [[-8.5, -12], [15.5, -12], [15.5, 12], [-8.5, 12]], "infer": false, "closed": true}));
    assert!(made["warning"].is_null(), "{made}");
}

/// A C outline 40 by 30 whose two lips, 3 thick, point at each other across a gap of 4 mm in the
/// first section and 0.4 mm in the two after it, 40 mm apart. The gap follows a parabola, lowest at
/// three quarters of the way: -0.05 mm, so the lips run into each other by that on a body 94 mm
/// across. It is made as in 0.72.0, 30,240 mm³, and its warning says so. With 0.6 mm the gap stays
/// open and there is none. Nor is there one where the lips overlap by less than 0.01 mm, which
/// nobody can see (#40474): 0.02 is said, 0.004 is not, and both are made.
#[test]
fn a_loft_whose_lips_run_slightly_into_each_other_is_made_and_says_so() {
    let loft = |gap: f64| {
        let mut s = crate::session();
        for (z, g) in [(0, 4.0), (40, gap), (80, gap)] {
            let (left, right) = (20.0 - g / 2.0, 20.0 + g / 2.0);
            let c = json!({"points": [[0, 0], [40, 0], [40, 29], [right, 29], [right, 26], [37, 26], [37, 3], [3, 3], [3, 27], [left, 27], [left, 30], [0, 30]], "infer": false, "closed": true});
            run(&mut s, "sketch.create", json!({"plane": "XY", "offset": z}));
            run(&mut s, "sketch.line", c);
            run(&mut s, "sketch.finish", json!({}));
        }
        let made =
            run(&mut s, "solid.loft", json!({"sections": [{"sketch": "Sketch1"}, {"sketch": "Sketch2"}, {"sketch": "Sketch3"}], "operation": "new"}));
        let volume = run(&mut s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap();
        (made, volume)
    };
    let (made, volume) = loft(0.4);
    assert!(made["warning"].as_str().unwrap_or_default().contains("walls cross each other slightly"), "{made}");
    assert!((volume - 30_240.0).abs() < 0.01, "{volume}");
    let (made, _) = loft(0.6);
    assert!(made["warning"].is_null(), "{made}");
    for (overlap, said) in [(0.02, true), (0.004, false)] {
        // The gap at its lowest is (9 g - 4) / 8 for the gap `g`; the volume is the integral of the
        // outline's area, 279 + 3 (34 - gap), over the 80 mm.
        let gap = (4.0 - 8.0 * overlap) / 9.0;
        let (made, volume) = loft(gap);
        assert_eq!(made["warning"].as_str().is_some_and(|w| w.contains("walls cross each other slightly")), said, "{overlap}: {made}");
        assert!((volume - (30_480.0 - 40.0 * (4.0 + 5.0 * gap))).abs() < 0.01, "{overlap}: {volume}");
    }
}

/// `loft-comb-circle-comb-0.72.0.sc` was saved by the SolidCraft 0.72.0 release CLI: the comb,
/// circle and comb above, whose walls cross, 25,929.89 mm³. Opened now, the saved body is shown and
/// kept and the user is told why it is no longer built.
#[test]
fn a_loft_through_three_sections_whose_walls_cross_saved_by_0_72_0_says_so_on_open() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/loft-comb-circle-comb-0.72.0.sc");
    let mut opened = crate::session();
    opened.open_stale = Some(Box::new(|_| panic!("nothing view-only is shown")));
    run(&mut opened, "doc.open", json!({"path": path}));
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently") && said.contains("The body as it was saved is kept"), "{said}");
    assert!(opened.model.results.iter().filter_map(|r| r.error.as_deref()).any(|e| e.contains("loft walls cross")));
    let volume = run(&mut opened, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap();
    assert!((volume - 25_929.89).abs() < 0.01, "the saved body is shown: {volume}");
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

/// A surface loft through 20 long lines along x at the given (y, z), whole and kept between each
/// pair of sections in `keeps`: the bodies' areas, the whole's first. `bent`: each section is two
/// lines instead, meeting 2 across from the middle of the one, so the loft has two walls.
fn kept_areas(at: &[[f64; 2]], keeps: &[[usize; 2]], bent: bool) -> (Session, Vec<f64>) {
    let mut s = crate::session();
    let mut sections = Vec::new();
    for (i, [y, z]) in at.iter().enumerate() {
        let name = format!("S{i}");
        if bent {
            run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, z], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": name}));
            run(&mut s, "sketch.line", json!({"points": [[-10, y], [0, y + 2.0], [10, y]], "ids": ["l", "m"]}));
            run(&mut s, "sketch.finish", json!({}));
            sections.push(json!({"sketch": name, "curves": ["l", "m"]}));
        } else {
            line_section(&mut s, &name, *y, *z);
            sections.push(json!({"sketch": name, "curves": ["l"]}));
        }
    }
    run(&mut s, "surface.loft", json!({"sections": sections, "body_name": "Whole"}));
    let mut areas = vec![measure(&s, "Whole").area];
    for [a, b] in keeps {
        let body = format!("K{a}{b}");
        run(&mut s, "surface.loft", json!({"sections": sections, "keep_between": [a, b], "body_name": body}));
        areas.push(measure(&s, &body).area);
    }
    (s, areas)
}

/// A loft whose last section is its first again, a ring. That line is both ends of the loft, and
/// each part is still the one between the two sections named, by their order: the sections are
/// their own mirror image in y with their order turned round, so the last part is as large as the
/// first and the third as the second, the four parts make up the whole, and the last lies on the
/// side the fourth section is on.
#[test]
fn a_surface_loft_that_comes_back_to_its_first_section_is_kept_by_the_sections_order() {
    let ring = [[0.0, 0.0], [10.0, 10.0], [0.0, 25.0], [-10.0, 10.0], [0.0, 0.0]];
    let (s, areas) = kept_areas(&ring, &[[0, 1], [1, 2], [2, 3], [3, 4], [1, 4], [2, 4]], false);
    let [whole, first, second, third, last, past_first, half] = areas[..] else { panic!("{areas:?}") };
    let same = |a: f64, b: f64, what: &str| assert!((a - b).abs() < 1e-6 * whole, "{what}: {a} vs {b}");
    same(last, first, "the last part is the first's mirror image");
    same(third, second, "the third part is the second's mirror image");
    same(first + second + third + last, whole, "the four parts are the whole");
    same(past_first, whole - first, "all but the first part");
    same(half, whole / 2.0, "the second half");
    let (near, far) = (measure(&s, "K34").bbox, measure(&s, "K24").bbox);
    assert!(near.min.y < -10.0 + 1e-6 && near.max.z < 12.0, "the last part, down from the fourth section: {near:?}");
    assert!(far.min.y < -10.0 + 1e-6 && (far.max.z - 25.0).abs() < 1.0, "the half past the third section: {far:?}");
}

/// A loft that runs out to its third section and back through its second again (the fourth is on
/// the same line), and one whose fourth section is 2e-4 off the second. A part that starts or ends
/// at one of the two is cut there and not at the other, by the sections' order, and each part with
/// the rest makes up the whole, one wall or two. The part between the two starts and ends on one
/// line.
#[test]
fn a_surface_loft_that_runs_out_and_back_is_kept_by_the_sections_order() {
    for (off, bent) in [(0.0, false), (2e-4, false), (0.0, true)] {
        let there_and_back = [[0.0, 0.0], [0.0, 10.0], [12.0, 20.0], [off, 10.0], [-15.0, 5.0]];
        let (s, areas) = kept_areas(&there_and_back, &[[0, 1], [1, 4], [0, 3], [3, 4], [1, 3]], bent);
        let [whole, first, rest, to_fourth, last, middle] = areas[..] else { panic!("{areas:?}") };
        let same = |a: f64, b: f64, what: &str| assert!((a - b).abs() < 1e-6 * whole, "{off}, {what}: {a} vs {b}");
        same(first + rest, whole, "cut at the second section");
        same(to_fourth + last, whole, "cut at the fourth section");
        same(first + middle + last, whole, "cut at both");
        assert!(first < to_fourth / 2.0 && last < rest / 2.0, "{off}: {areas:?}");
        let (first, middle) = (measure(&s, "K01").bbox, measure(&s, "K13").bbox);
        assert!(first.max.z < 10.0 + 1e-6 && middle.max.z > 19.0, "{off}: the first part stops at z = 10: {first:?}, {middle:?}");
    }
}

/// A closed section on the plane `z` up: a circle of radius `r`, or a square `r` to each side.
fn closed_section(s: &mut Session, name: &str, z: f64, r: f64, square: bool) {
    run(s, "sketch.create", json!({"plane": {"origin": [0, 0, z], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": name}));
    if square {
        run(s, "sketch.line", json!({"points": [[-r, -r], [r, -r], [r, r], [-r, r], [-r, -r]]}));
    } else {
        run(s, "sketch.circle.center", json!({"center": [0, 0], "radius": r}));
    }
    run(s, "sketch.finish", json!({}));
}

/// A surface loft through three sections (`extra` its other settings), whole and kept to each side
/// of the middle one: the two parts make up the whole and meet at the middle section's height.
fn kept_parts(s: &mut Session, sections: &Value, extra: &Value, what: &str) -> [f64; 3] {
    for (name, keep) in [("Whole", json!(null)), ("First", json!([0, 1])), ("Second", json!([1, 2]))] {
        let mut p = json!({"sections": sections, "keep_between": keep, "body_name": name});
        p.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        let made = s.execute("surface.loft", &p);
        assert!(made.is_ok(), "{what} {name}: {:?}", made.err().map(|e| e.to_string()));
    }
    let [whole, first, second] = ["Whole", "First", "Second"].map(|b| measure(s, b));
    assert!((first.area + second.area - whole.area).abs() < 1e-6 * whole.area, "{what}: {} + {} is {}", first.area, second.area, whole.area);
    let middle = 0.5 * (whole.bbox.min.z + whole.bbox.max.z);
    assert!((first.bbox.max.z - middle).abs() < 1e-5 && (second.bbox.min.z - middle).abs() < 1e-5, "{what}: the parts meet at z = {middle}");
    [whole.area, first.area, second.area]
}

/// Closed sections, their ends plain or square to their planes, one wall or four: the loft is its
/// own mirror image in the middle section's plane, so each part is half of it.
#[test]
fn a_closed_surface_loft_kept_to_each_side_of_its_middle_section_is_halved() {
    for (square, ends) in [(false, "g0"), (false, "g1"), (true, "g0"), (true, "g1")] {
        let mut s = crate::session();
        for (name, z, r) in [("A", 0.0, 10.0), ("B", 20.0, 14.0), ("C", 40.0, 10.0)] {
            closed_section(&mut s, name, z, r, square);
        }
        let sections = json!([{"sketch": "A", "profiles": [0]}, {"sketch": "B", "profiles": [0]}, {"sketch": "C", "profiles": [0]}]);
        let what = format!("square {square}, ends {ends}");
        let [whole, first, _] = kept_parts(&mut s, &sections, &json!({"continuity": [ends, ends]}), &what);
        assert!((first - whole / 2.0).abs() < 1e-6 * whole, "{what}: {first} is half of {whole}");
    }
}

/// The parabola sheet of `a_surface_loft_kept_between_two_sections_is_the_whole_lofts_part_between_them`
/// through lines drawn in 3D sketches: the same closed form, 100 (√2 + asinh 1).
#[test]
fn a_surface_loft_of_3d_sketch_sections_is_kept_between_two_of_them() {
    let mut s = crate::session();
    lines_in_3d(&mut s, 0.0);
    let sections = json!([{"sketch": "A", "curves": ["w1"]}, {"sketch": "B", "curves": ["w1"]}, {"sketch": "C", "curves": ["w1"]}]);
    let [_, first, _] = kept_parts(&mut s, &sections, &json!({}), "3D sketches");
    let exact = 100.0 * (2f64.sqrt() + 1f64.det_asinh());
    assert!((first - exact).abs() < 1e-6 * exact, "{first} vs {exact}");
}

/// Sections `A`, `B` and `C` in 3D sketches at z = 0, 10 and 20, the middle one 5 out: each a line
/// 20 long, or with `corner` two, whose joint is that much out of line.
fn lines_in_3d(s: &mut Session, corner: f64) {
    for (name, y, z) in [("A", 0.0, 0.0), ("B", 5.0, 10.0), ("C", 0.0, 20.0)] {
        run(s, "sketch.create3d", json!({"name": name}));
        if corner == 0.0 {
            run(s, "sketch.line3d", json!({"points": [[-10.0, y, z], [10.0, y, z]]}));
        } else {
            run(s, "sketch.line3d", json!({"points": [[-10.0, y, z], [0.0, y + corner, z]]}));
            run(s, "sketch.line3d", json!({"points": [[0.0, y + corner, z], [10.0, y, z]]}));
        }
        run(s, "sketch.finish", json!({}));
    }
}

/// With a connector through the 3D sketches' lines the part kept is the loft's own too, the
/// connector's, not the one without it: the two parts make up the whole and have its walls. On
/// straight lines with the points halfway or mirrored about the middle section, the sheet is the
/// mirrored one, so each part is half of it; lines that meet at a corner have a wall to each side.
#[test]
fn a_surface_loft_with_a_connector_through_3d_sketches_is_kept_between_two_of_its_sections() {
    let mut wholes = Vec::new();
    for (corner, curves, at, mirrored) in [
        (0.0, ["w1", "w1", "w1"], [0.5, 0.5, 0.5], true),
        (0.0, ["w1", "w1", "w1"], [0.3, 0.5, 0.3], true),
        (0.0, ["w1", "w1", "w1"], [0.2, 0.6, 0.7], false),
        (6.0, ["w1", "w1", "w1"], [0.4, 0.7, 0.5], false),
        (6.0, ["w1", "w2", "w1"], [0.6, 0.2, 0.6], true),
    ] {
        let mut s = crate::session();
        lines_in_3d(&mut s, corner);
        let ids = if corner == 0.0 { json!(["w1"]) } else { json!(["w1", "w2"]) };
        let sections = json!([{"sketch": "A", "curves": ids}, {"sketch": "B", "curves": ids}, {"sketch": "C", "curves": ids}]);
        let connector: Vec<Value> = curves.iter().zip(at).map(|(curve, at)| json!({"curve": curve, "at": at})).collect();
        let what = format!("corner {corner}, a connector on {curves:?} at {at:?}");
        let [whole, first, _] = kept_parts(&mut s, &sections, &json!({"connectors": [connector]}), &what);
        assert!(!mirrored || (first - whole / 2.0).abs() < 1e-6 * whole, "{what}: {first} is half of {whole}");
        let [all, a, b] =
            ["Whole", "First", "Second"].map(|b| face_types(&mut s, b).as_object().unwrap().values().filter_map(Value::as_u64).sum::<u64>());
        assert!(all == a && all == b && (corner == 0.0 || all > 1), "{what}: {all} walls, {a} and {b} in the parts");
        wholes.push(whole);
    }
    assert!((wholes[3] - wholes[4]).abs() > 1e-3, "the connector shapes the loft: {wholes:?}");
}

/// With a guide rail through the sections' ends the parts still make up the whole. They are not
/// halves: the railed loft is not quite its own mirror image.
#[test]
fn a_surface_loft_along_a_rail_is_kept_between_two_of_its_sections() {
    let mut s = crate::session();
    for (name, y, z) in [("A", 0.0, 0.0), ("B", 5.0, 10.0), ("C", 0.0, 20.0)] {
        line_section(&mut s, name, y, z);
    }
    run(&mut s, "sketch.create", json!({"plane": {"origin": [10, 0, 0], "x_dir": [0, 1, 0], "y_dir": [0, 0, 1]}, "name": "Rail"}));
    run(&mut s, "sketch.spline.fit_point", json!({"points": [[0, 0], [5, 10], [0, 20]]}));
    run(&mut s, "sketch.finish", json!({}));
    let sections = json!([{"sketch": "A", "curves": ["l"]}, {"sketch": "B", "curves": ["l"]}, {"sketch": "C", "curves": ["l"]}]);
    kept_parts(&mut s, &sections, &json!({"rails": [{"sketch": "Rail", "curves": ["s1"]}]}), "railed");
}

/// A wall whose sections' sides lie in one plane is a plane, trimmed to the wall: it is cut with
/// the curved ones and stays a plane. Squares standing on one line, wider in the middle, have a flat
/// bottom; equal squares are a prism of four flat walls, each part 4 × 20 mm wide by 20 mm high.
/// With the middle square lifted by 0.001 mm the bottom is only nearly flat: it is no plane, whole
/// or cut. Kept from the first section to the last, the loft is the whole one, in its STEP data too.
#[test]
fn a_surface_loft_with_flat_walls_is_kept_between_two_of_its_sections() {
    for (middle, lift, planes) in [(14.0, 0.0, 1), (10.0, 0.0, 4), (14.0, 0.001, 0)] {
        let mut s = crate::session();
        for (name, z, r, y) in [("A", 0.0, 10.0, 0.0), ("B", 20.0, middle, lift), ("C", 40.0, 10.0, 0.0)] {
            run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, z], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": name}));
            run(&mut s, "sketch.line", json!({"points": [[-r, y], [r, y], [r, 2.0 * r], [-r, 2.0 * r], [-r, y]]}));
            run(&mut s, "sketch.finish", json!({}));
        }
        let sections = json!([{"sketch": "A", "profiles": [0]}, {"sketch": "B", "profiles": [0]}, {"sketch": "C", "profiles": [0]}]);
        let what = format!("{planes} flat walls");
        let [whole, first, _] = kept_parts(&mut s, &sections, &json!({}), &what);
        assert!((first - whole / 2.0).abs() < 1e-6 * whole, "{what}: {first} is half of {whole}");
        if planes == 4 {
            assert!((first - 1600.0).abs() < 1e-6 * first, "{what}: {first}");
        }
        for body in ["Whole", "First", "Second"] {
            let types = face_types(&mut s, body);
            assert_eq!(types["plane"].as_u64().unwrap_or(0), planes, "{what}: {body} {types}");
        }
        run(&mut s, "surface.loft", json!({"sections": sections, "keep_between": [0, 2], "body_name": "All"}));
        let state = s.world_state().unwrap();
        let [whole, all] = ["Whole", "All"].map(|b| {
            let step = solidcraft_kernel::step_export(&[&state.body(b).unwrap().body], "test").unwrap();
            step.split_once("DATA;").unwrap().1.to_string()
        });
        assert_eq!(whole, all, "{what}: from the first section to the last");
    }
}
