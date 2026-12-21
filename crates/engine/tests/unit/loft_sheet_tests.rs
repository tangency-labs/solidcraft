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
