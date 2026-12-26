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
    assert!(s.model.results.iter().all(|r| r.warning.is_none()), "{:?}", s.model.results);
    let bar = run(&mut s, "inspect.measure", json!({"bodies": ["Bar"]}))["bodies"][0].clone();
    assert_eq!(bar["closed"], json!(true), "{bar}");
    assert!((bar["volume_mm3"].as_f64().unwrap() - 72_893.1).abs() < 0.5, "{bar}");
    run(&mut s, "solid.fillet", json!({"edges": [[0, 10.425, 12.115]], "radius": 0.5}));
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
