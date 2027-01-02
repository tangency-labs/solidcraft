//! Recognize Sheet Metal (#6748): a body that is sheet metal already becomes the rule's sheet
//! with no picks, its own thickness and modelled bends measured exactly from its faces; a body of
//! two thicknesses, and a surface body, are no sheet to recognize.

use cad_geom::det::DetMath;
use solidcraft_derive::json;
use solidcraft_doc::FeatureKind;
use std::f64::consts::{FRAC_1_SQRT_2, FRAC_PI_2, PI};

use super::*;

/// An L 2 thick drawn as a sheet metal model draws it: outer lines 40 and 60 from the corner at
/// the origin, its corner rounded R 2 inside and R 4 outside, 100 long.
fn modelled_l(s: &mut Session) {
    bent_section(s, &[(0.0, 40.0), (0.0, 0.0), (60.0, 0.0)], 2.0, 2.0, 100.0);
}

/// The L measures 2 thick with one bend of inside radius 2. Its two sides' legs are as large
/// (36 and 56 by 100 each, between the bend's tangent lines and their ends), and its outside is
/// the larger by its bend's (π/2)·4 against (π/2)·2 by 100: the sheet's surface is the outside,
/// y = 0.
#[test]
fn a_modelled_l_measures_its_thickness_and_bend_radius() {
    let mut s = Session::default();
    modelled_l(&mut s);
    let m = run(&mut s, "sheet.measure_body", json!({"body": "Section"}));
    assert!((m["thickness_mm"].as_f64().unwrap_or(f64::NAN) - 2.0).abs() < 1e-9, "{m}");
    let radii: Vec<f64> = m["bend_radii_mm"].as_array().into_iter().flatten().filter_map(Value::as_f64).collect();
    assert!(radii.len() == 1 && radii.iter().all(|r| (r - 2.0).abs() < 1e-9), "{m}");
    assert!(m["surface"][1].as_f64().is_some_and(|y| y.abs() < 1e-9), "{m}");
}

/// The surface point Measure Sheet Metal Body gives lies inside one face of the sheet's surface,
/// off its edges, so given back as `face` it names that face again and reads the same point: on
/// the L, inside its outside leg (y = 0, x 4 … 60, z 0 … 100); on a 60 × 20 plate 1.6 thick,
/// inside its top or its bottom. The point was the middle of the face's first edge, which the
/// face shares with the face next to it (the L's at x = 4, the bend's tangent line): given back,
/// the face found there was whichever rounding put first.
#[test]
fn the_surface_point_is_inside_its_face_and_reads_the_same_face_again() {
    let point = |m: &Value| -> Vec<f64> { m["surface"].as_array().into_iter().flatten().filter_map(Value::as_f64).collect() };
    let inside = |v: f64, lo: f64, hi: f64| lo + 1e-6 < v && v < hi - 1e-6;
    let mut l = Session::default();
    modelled_l(&mut l);
    let mut plate = Session::default();
    run(&mut plate, "solid.box", json!({"length": 60, "width": 20, "height": 1.6, "corner": [0, 0, 0], "body_name": "Plate"}));
    for (s, name, t) in [(&mut l, "Section", 2.0), (&mut plate, "Plate", 1.6)] {
        let m = run(s, "sheet.measure_body", json!({"body": name}));
        let at = point(&m);
        let on_face = match at.as_slice() {
            [x, y, z] if name == "Section" => y.abs() < 1e-9 && inside(*x, 4.0, 60.0) && inside(*z, 0.0, 100.0),
            [x, y, z] => (z.abs() < 1e-9 || (z - 1.6).abs() < 1e-9) && inside(*x, 0.0, 60.0) && inside(*y, 0.0, 20.0),
            _ => false,
        };
        assert!(on_face, "{name}: {m}");
        let again = run(s, "sheet.measure_body", json!({"body": name, "face": m["surface"].clone()}));
        let back = point(&again);
        assert!(back.len() == 3 && back.iter().zip(&at).all(|(a, b)| (a - b).abs() < 1e-9), "{name}: {m} then {again}");
        assert!((again["thickness_mm"].as_f64().unwrap_or(f64::NAN) - t).abs() < 1e-9, "{name}: {again}");
    }
}

/// A cone's frustum of radii `a` and `b`, `h` high.
fn frustum(a: f64, b: f64, h: f64) -> f64 {
    PI * h / 3.0 * (a * a + a * b + b * b)
}

/// A bore of radius `r`, `h` long.
fn bored(r: f64, h: f64) -> f64 {
    PI * r * r * h
}

/// A 60 x 40 x 2 plate, its lower face at z = 0, less `cuts`, each a cone or (its radii alike) a
/// cylinder along z: its centre, its foot's z, the radii at its foot and its top, and its height.
/// With the rule `S2` (T 2, R 2, K 0.44).
fn cut_plate(s: &mut Session, cuts: &[([f64; 2], f64, [f64; 2], f64)]) {
    rule(s, "S2", 2.0, 0.44, 2.0, 0.5);
    run(s, "solid.box", json!({"corner": [0, 0, 0], "length": 60, "width": 40, "height": 2}));
    cut_round(s, cuts);
}

fn cut_round(s: &mut Session, cuts: &[([f64; 2], f64, [f64; 2], f64)]) {
    for ([x, y], z, [r0, r1], h) in cuts {
        if r0 == r1 {
            run(s, "solid.cylinder", json!({"radius": r0, "height": h, "base": [x, y, z], "operation": "cut"}));
        } else {
            let cone = json!({"radius": r0, "top_radius": r1, "height": h, "base": [x, y, z], "axis": "Z", "operation": "cut"});
            run(s, "solid.cone", cone);
        }
    }
}

/// The radii of the flat's round holes, smallest first; every hole must be a whole circle.
fn hole_radii(s: &mut Session) -> Vec<f64> {
    let mut radii: Vec<f64> = flat_circles(s).into_iter().map(|c| c.0).collect();
    radii.sort_by(f64::total_cmp);
    assert_eq!(flat(s)["cutout_shapes"].as_array().map(Vec::len), Some(radii.len()), "round holes only");
    radii
}

fn same_radii(got: &[f64], want: &[f64]) -> bool {
    got.len() == want.len() && got.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-6)
}

/// #38751: a hole's countersink stays, and the flat shows the hole as wide as it is where it is
/// narrowest, whichever face Recognize reads. Each plate, less its cuts' volumes by hand (frustum
/// π h (R² + R r + r²) / 3, bore π r² h), weighs the same recognized from its upper and from its
/// lower face. The issue's: 4800 - 6.355 - 23.130 = 4770.515, where the upper face gave 4743.451
/// with a hole of radius 3. A counterbore and a plain hole were right and stay so.
#[test]
fn a_countersunk_hole_is_recognized_alike_from_either_face() {
    let c = [30.0, 20.0];
    let bore = |at: [f64; 2], r: f64| (at, 0.0, [r, r], 2.0);
    // A cone opening upward at the upper face, and one opening downward at the lower.
    let down = |at: [f64; 2], r: f64, wide: f64, h: f64| (at, 2.0 - h, [r, wide], h);
    let up = |at: [f64; 2], r: f64, wide: f64, h: f64| (at, 0.0, [wide, r], h);
    let one = bored(1.7, 0.7) + frustum(1.7, 3.0, 1.3);
    let (left, right) = ([20.0, 20.0], [40.0, 20.0]);
    let cases = [
        ("countersunk", vec![bore(c, 1.7), down(c, 1.7, 3.0, 1.3)], one, vec![1.7]),
        ("a cone all through", vec![(c, 0.0, [1.7, 3.0], 2.0)], frustum(1.7, 3.0, 2.0), vec![1.7]),
        ("a chamfered rim", vec![bore(c, 5.0), down(c, 5.0, 5.3, 0.3)], bored(5.0, 1.7) + frustum(5.0, 5.3, 0.3), vec![5.0]),
        (
            "on both faces",
            vec![bore(c, 1.7), down(c, 1.7, 2.7, 1.0), up(c, 1.7, 2.0, 0.3)],
            bored(1.7, 0.7) + frustum(1.7, 2.7, 1.0) + frustum(1.7, 2.0, 0.3),
            vec![1.7],
        ),
        (
            "below a pocket for the head",
            vec![bore(c, 1.7), (c, 0.5, [1.7, 2.7], 1.0), (c, 1.5, [2.7, 2.7], 0.5)],
            bored(1.7, 0.5) + frustum(1.7, 2.7, 1.0) + bored(2.7, 0.5),
            vec![1.7],
        ),
        (
            "with a counterbore behind",
            vec![bore(c, 1.7), down(c, 1.7, 2.7, 1.0), (c, 0.0, [4.0, 4.0], 0.6)],
            bored(4.0, 0.6) + bored(1.7, 0.4) + frustum(1.7, 2.7, 1.0),
            vec![1.7],
        ),
        (
            "one from each face",
            vec![bore(left, 1.7), down(left, 1.7, 3.0, 1.3), bore(right, 1.7), up(right, 1.7, 3.0, 1.3)],
            2.0 * one,
            vec![1.7, 1.7],
        ),
        (
            "beside a counterbore and a plain hole",
            vec![bore(left, 1.7), down(left, 1.7, 3.0, 1.3), bore(right, 2.0), (right, 1.0, [4.0, 4.0], 1.0), bore([10.0, 30.0], 2.5)],
            one + bored(2.0, 1.0) + bored(4.0, 1.0) + bored(2.5, 2.0),
            vec![1.7, 2.0, 2.5],
        ),
        ("a counterbore", vec![bore(c, 1.7), (c, 1.0, [3.0, 3.0], 1.0)], bored(1.7, 1.0) + bored(3.0, 1.0), vec![1.7]),
        ("a plain hole", vec![bore(c, 3.0)], bored(3.0, 2.0), vec![3.0]),
    ];
    for (what, cuts, lost, radii) in cases {
        for z in [2.0, 0.0] {
            let mut s = Session::default();
            cut_plate(&mut s, &cuts);
            let r = run(&mut s, "sheet.recognize", json!({"body": "Body1", "rule": "S2", "face": [5, 5, z]}));
            let (v, want) = (volume(&mut s), 4800.0 - lost);
            assert!((v - want).abs() < 1e-6 * want, "{what}, read at z = {z}: {v}, not {want}");
            let got = hole_radii(&mut s);
            assert!(same_radii(&got, &radii), "{what}, read at z = {z}: {got:?}, not {radii:?}");
            assert!(r["warning"].is_null(), "{what}, read at z = {z}: {r}");
        }
    }
}

/// #38751 near the plate's edge: 2.5 mm in, the R 3 countersink runs off the plate and notches the
/// face's outline. At depth z its circle has radius 3 - z, so it loses the circle's part past the
/// edge, r² acos(2.5 / r) - 2.5 √(r² - 2.5²), over the first 0.5 mm. The hole itself is whole.
#[test]
fn a_countersink_off_the_sheets_edge_is_recognized_from_either_face() {
    let past = |z: f64| {
        let r = 3.0 - z;
        r * r * (2.5 / r).min(1.0).det_acos() - 2.5 * (r * r - 6.25).max(0.0).sqrt()
    };
    let n = 20000;
    let step = 0.5 / f64::from(n);
    let off: f64 = (0..n).map(|k| past((f64::from(k) + 0.5) * step) * step).sum();
    let want = 4800.0 - (bored(1.7, 0.7) + frustum(1.7, 3.0, 1.3) - off);
    for z in [2.0, 0.0] {
        let mut s = Session::default();
        cut_plate(&mut s, &[([2.5, 20.0], 0.0, [1.7, 1.7], 2.0), ([2.5, 20.0], 0.7, [1.7, 3.0], 1.3)]);
        run(&mut s, "sheet.recognize", json!({"body": "Body1", "rule": "S2", "face": [30, 5, z]}));
        let v = volume(&mut s);
        assert!((v - want).abs() < 1e-6 * want, "read at z = {z}: {v}, not {want}");
        let got = hole_radii(&mut s);
        assert!(same_radii(&got, &[1.7]), "read at z = {z}: {got:?}");
    }
}

/// #38751 with a rule of another thickness: the sheet is 3 mm of the rule's from either face, the
/// countersink as deep as it is and the bore running through the rest.
#[test]
fn a_countersunk_hole_is_recognized_from_either_face_with_another_thickness() {
    let want = 60.0 * 40.0 * 3.0 - frustum(1.7, 3.0, 1.3) - bored(1.7, 1.7);
    for z in [2.0, 0.0] {
        let mut s = Session::default();
        cut_plate(&mut s, &[([30.0, 20.0], 0.0, [1.7, 1.7], 2.0), ([30.0, 20.0], 0.7, [1.7, 3.0], 1.3)]);
        rule(&mut s, "S3", 3.0, 0.44, 3.0, 0.5);
        run(&mut s, "sheet.recognize", json!({"body": "Body1", "rule": "S3", "face": [5, 5, z]}));
        let v = volume(&mut s);
        assert!((v - want).abs() < 1e-6 * want, "read at z = {z}: {v}, not {want}");
        let got = hole_radii(&mut s);
        assert!(same_radii(&got, &[1.7]), "read at z = {z}: {got:?}");
    }
}

/// #38751 on a bent sheet: an L of a 60 mm base and a 30 mm wall, 40 wide, countersunk on its
/// inside and read from there, bends R 2. Folded, its section is 56 of base, 26 of wall and the
/// bend's quarter ring π (4² - 2²) / 4 = 3π: (164 + 3π) 40 less the hole. Unfolded, the bend is
/// π/2 (2 + 0.44 · 2) long: (164 + 2.88π) 40 less the hole. Refolded, and recognized again, it is
/// as it was.
#[test]
fn a_countersink_read_on_a_bent_sheet_stays_unfolded_refolded_and_recognized_again() {
    let mut s = Session::default();
    cut_plate(&mut s, &[]);
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 2, "width": 40, "height": 30, "operation": "join"}));
    cut_round(&mut s, &[([30.0, 20.0], 0.0, [1.7, 1.7], 2.0), ([30.0, 20.0], 0.7, [1.7, 3.0], 1.3)]);
    let hole = bored(1.7, 0.7) + frustum(1.7, 3.0, 1.3);
    let (folded, laid) = ((164.0 + 3.0 * PI) * 40.0 - hole, (164.0 + 2.88 * PI) * 40.0 - hole);
    let steps = [
        ("sheet.recognize", json!({"body": "Body1", "rule": "S2", "face": [50, 5, 2], "bends": [[2, 20, 2]]}), folded),
        ("sheet.unfold", json!({"body": "Body1"}), laid),
        ("sheet.refold", json!({"body": "Body1"}), folded),
        ("sheet.recognize", json!({"body": "Body1", "rule": "S2", "face": [50, 5, 2]}), folded),
    ];
    for (command, params, want) in steps {
        run(&mut s, command, params);
        let v = volume(&mut s);
        assert!((v - want).abs() < 1e-6 * want, "{command}: {v}, not {want}");
        let got = hole_radii(&mut s);
        assert!(same_radii(&got, &[1.7]), "{command}: {got:?}");
    }
}

/// #38751: a countersink that merges with a slot on the face read. The slot 6 wide from the hole's
/// middle takes half of the hole with it: 4800 - 12 · 6 · 2 less the other half. The one 3 wide
/// from 2 mm off the middle cuts the countersink but not the bore: at depth z they share, for
/// each y within 1.5 of the middle, √((3 - z)² - y²) - 2 where that is more than nothing.
#[test]
fn a_countersink_merged_with_a_slot_is_recognized_from_its_face() {
    let hole = bored(1.7, 0.7) + frustum(1.7, 3.0, 1.3);
    let n = 400;
    let middle = |k: i32, len: f64| (f64::from(k) + 0.5) * len / f64::from(n);
    let across = |z: f64, y: f64| (((3.0 - z) * (3.0 - z) - y * y).max(0.0).sqrt() - 2.0).max(0.0);
    let sum: f64 = (0..n).flat_map(|i| (0..n).map(move |j| (i, j))).map(|(i, j)| across(middle(i, 1.0), middle(j, 1.5))).sum();
    // Over 1 mm of depth, and over 1.5 mm to either side.
    let shared = 2.0 * 1.5 * sum / f64::from(n * n);
    let slots = [([30.0, 17.0], [12.0, 6.0], 144.0 + hole / 2.0), ([32.0, 18.5], [10.0, 3.0], 60.0 + hole - shared)];
    for ([x, y], [l, w], lost) in slots {
        let mut s = Session::default();
        cut_plate(&mut s, &[([30.0, 20.0], 0.0, [1.7, 1.7], 2.0), ([30.0, 20.0], 0.7, [1.7, 3.0], 1.3)]);
        run(&mut s, "solid.box", json!({"corner": [x, y, 0], "length": l, "width": w, "height": 2, "operation": "cut"}));
        let r = run(&mut s, "sheet.recognize", json!({"body": "Body1", "rule": "S2", "face": [55, 5, 2]}));
        let (v, want) = (volume(&mut s), 4800.0 - lost);
        assert!((v - want).abs() < 1e-6 * want, "slot at {x}: {v}, not {want}");
        assert!(r["warning"].is_null(), "slot at {x}: {r}");
    }
}

/// Checks that Recognize's warning in `r` names `openings` ("the opening", "2 openings (one") with
/// walls not kept, at a point `radius` from the axis at `c` and at height `z`.
fn names_opening(r: &Value, openings: &str, c: [f64; 2], radius: f64, z: f64) {
    let note = r["warning"].as_str().unwrap_or_default();
    let said = format!("some slanted or rounded walls of {openings} at (");
    let point = note.split_once(&said).and_then(|(_, rest)| rest.split_once(')'));
    let p: Vec<f64> = point.map(|(p, _)| p.split(", ").filter_map(|x| x.parse().ok()).collect()).unwrap_or_default();
    assert!(p.len() == 3 && note.contains("not kept: check"), "{r}");
    let off = (p[0] - c[0]).det_hypot(p[1] - c[1]);
    assert!((off - radius).abs() < 2e-3 && (p[2] - z).abs() < 2e-3, "{off} from the axis: {note}");
}

/// #38751: an opening whose slanted or rounded walls the sheet can't keep is cut as wide as the
/// face shows it, as before, and Recognize says so. A rounded rim: a bore of radius 5 with its
/// edge rounded 0.3 opens 5.3 wide, so the plate loses π 5.3² · 2.
#[test]
fn a_hole_whose_rounded_rim_is_not_kept_is_said() {
    let mut s = Session::default();
    cut_plate(&mut s, &[([30.0, 20.0], 0.0, [5.0, 5.0], 2.0)]);
    run(&mut s, "solid.fillet", json!({"edges": [[35, 20, 2]], "radius": 0.3}));
    let r = run(&mut s, "sheet.recognize", json!({"body": "Body1", "rule": "S2", "face": [5, 5, 2]}));
    let (v, want) = (volume(&mut s), 4800.0 - bored(5.3, 2.0));
    assert!((v - want).abs() < 1e-6 * want, "{v}, not {want}");
    names_opening(&r, "the opening", [30.0, 20.0], 5.3, 2.0);
}

/// A bore of radius 1 that widens to 1.5 and then to 3 at the upper face, about `c`.
fn two_cones(c: [f64; 2]) -> [([f64; 2], f64, [f64; 2], f64); 3] {
    [(c, 0.0, [1.0, 1.0], 2.0), (c, 0.5, [1.0, 1.5], 1.0), (c, 1.5, [1.5, 3.0], 0.5)]
}

/// #38751: two cones one after the other, which a sheet does not keep. Read from the face they open
/// on, each hole is cut 3 wide through the sheet, as before; read from the other face the outer
/// cone is kept and the inner one is not. Each way the warning names the inner cone, at its edge
/// nearest the face read.
#[test]
fn a_hole_of_two_cones_is_said_from_either_face() {
    let (one, two) = ([20.0, 20.0], [40.0, 20.0]);
    for (holes, openings) in [(vec![one], "the opening"), (vec![one, two], "2 openings (one")] {
        let cuts: Vec<_> = holes.iter().flat_map(|c| two_cones(*c)).collect();
        for z in [2.0, 0.0] {
            let mut s = Session::default();
            cut_plate(&mut s, &cuts);
            let r = run(&mut s, "sheet.recognize", json!({"body": "Body1", "rule": "S2", "face": [5, 5, z]}));
            let radius = if z > 0.0 { 3.0 } else { 1.0 };
            let got = hole_radii(&mut s);
            assert!(same_radii(&got, &vec![radius; holes.len()]), "read at z = {z}: {got:?}");
            if z > 0.0 {
                let (v, want) = (volume(&mut s), 4800.0 - 2.0 * PI * 9.0 * holes.len() as f64);
                assert!((v - want).abs() < 1e-6 * want, "{v}, not {want}");
            }
            // Whichever of the holes the warning gives a point of.
            let first = r["warning"].as_str().unwrap_or_default().split_once(" at (").map_or("", |x| x.1);
            let x: f64 = first.split(',').next().and_then(|x| x.parse().ok()).unwrap_or(f64::NAN);
            let c = if x > 30.0 { two } else { one };
            let (off, height) = if z > 0.0 { (1.5, 1.5) } else { (1.0, 0.5) };
            names_opening(&r, openings, c, off, height);
        }
    }
}

/// The same two cones 2.5 mm from the plate's edge: they open through the face's outline, not a
/// hole in it. The plate loses the R 3 circle through its thickness as before, less its part past
/// the edge, 9 acos(2.5 / 3) - 2.5 √(9 - 6.25), and the warning names the countersink, at its rim.
#[test]
fn a_countersink_off_the_sheets_edge_that_is_not_kept_is_said() {
    let mut s = Session::default();
    cut_plate(&mut s, &two_cones([2.5, 20.0]));
    let r = run(&mut s, "sheet.recognize", json!({"body": "Body1", "rule": "S2", "face": [30, 5, 2]}));
    let past = 9.0 * (2.5_f64 / 3.0).det_acos() - 2.5 * 2.75_f64.sqrt();
    let (v, want) = (volume(&mut s), 4800.0 - 2.0 * (9.0 * PI - past));
    assert!((v - want).abs() < 1e-6 * want, "{v}, not {want}");
    names_opening(&r, "the opening", [2.5, 20.0], 3.0, 2.0);
}

/// `sheet-recognize-countersink-0.70.0.sc` was saved by the released SolidCraft 0.70.0
/// (`solidcraft-cli run --save`): the plate of #38751 recognized from its upper face, its hole a
/// straight one of radius 3 (4800 - π 3² · 2). It opens as saved, says that it came out
/// differently, and Undo shows it with its countersink.
#[test]
fn a_countersink_recognized_by_0_70_0_as_a_wide_hole_says_it_came_out_differently() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/sheet-recognize-countersink-0.70.0.sc");
    let (saved, rebuilt) = (4800.0 - bored(3.0, 2.0), 4800.0 - bored(1.7, 0.7) - frustum(1.7, 3.0, 1.3));
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    assert!((volume(&mut s) - saved).abs() < 1e-3, "opened as 0.70.0 saved it: {}", volume(&mut s));
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("Body1 came out differently") && said.contains("Undo shows the rebuilt one"), "{said:?}");
    assert!((volume(&mut s) - saved).abs() < 1e-3, "kept as saved: {}", volume(&mut s));
    run(&mut s, "edit.undo", json!({}));
    assert!((volume(&mut s) - rebuilt).abs() < 1e-3, "rebuilt: {}", volume(&mut s));
}

/// `new_rule` makes a rule of the body's 2 mm and R 2, its K-factor the active rule's (0.44),
/// and the sheet takes it: the body comes back as it was, its volume unchanged, and its flat is
/// the outside lengths less one deduction, 40 + 60 − (2·4·tan 45° − (π/2)(2 + 0.44·2)), 100
/// wide.
#[test]
fn a_new_rule_from_the_body_gives_the_body_back() {
    let mut s = Session::default();
    rule(&mut s, "Test", 3.0, 0.44, 5.0, 0.5);
    modelled_l(&mut s);
    let before = volume(&mut s);
    run(&mut s, "sheet.recognize", json!({"body": "Section", "new_rule": "From the L"}));
    let made = s.doc.sheet.rules.iter().find(|r| r.name == "From the L").cloned();
    assert!(made.as_ref().is_some_and(|r| r.thickness == "2 mm" && r.bend_radius == "2 mm" && r.k_factor == "0.44"), "{made:?}");
    assert!((volume(&mut s) - before).abs() < 1e-6 * before, "{} vs {before}", volume(&mut s));
    let across = 100.0 - deduction(FRAC_PI_2, 2.0, 2.0, 0.44);
    assert!(same_size(flat_size(&mut s), (across, 100.0), 1e-6), "{:?} vs {across}", flat_size(&mut s));
    // A rule of that name is there now; `rule` and `new_rule` together are refused.
    let mut again = Session::default();
    modelled_l(&mut again);
    rule(&mut again, "Taken", 2.0, 0.44, 2.0, 0.5);
    for bad in [json!({"body": "Section", "new_rule": "Taken"}), json!({"body": "Section", "rule": "Taken", "new_rule": "Other"})] {
        assert!(again.execute("sheet.recognize", &bad).is_err(), "{bad}");
    }
    assert_eq!(again.doc.sheet.rules.len(), 1, "a refused call makes no rule");
}

/// The rule wins over the body: a 3 mm rule of R 3 recognizes the 2 mm L as its own sheet, the
/// rule's thickness taken in from the outside, bent R 3 at the outside's virtual sharp: 40 + 60
/// less 2·6·tan 45° − (π/2)(3 + 0.44·3).
#[test]
fn a_recognized_body_takes_the_rules_thickness_and_radius() {
    let mut s = Session::default();
    rule(&mut s, "Thick", 3.0, 0.44, 3.0, 0.5);
    modelled_l(&mut s);
    run(&mut s, "sheet.recognize", json!({"body": "Section"}));
    assert!((flat(&mut s)["thickness"].as_f64().unwrap_or(0.0) - 3.0).abs() < 1e-9);
    let across = 100.0 - deduction(FRAC_PI_2, 3.0, 3.0, 0.44);
    assert!(same_size(flat_size(&mut s), (across, 100.0), 1e-6), "{:?} vs {across}", flat_size(&mut s));
}

/// An L whose leg is 2 thick and whose wall is 3 is no one sheet: Recognize refuses it, naming
/// both thicknesses. A surface body has no thickness at all: Recognize refuses it, and Convert
/// takes it.
#[test]
fn a_body_of_two_thicknesses_or_none_is_no_sheet_to_recognize() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Two"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [60, 0], [60, 2], [3, 2], [3, 30], [0, 30]], "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Two", "distance": 100, "body_name": "Two"}));
    for id in ["sheet.recognize", "sheet.measure_body"] {
        let e = s.execute(id, &json!({"body": "Two"})).err().map(|e| e.to_string()).unwrap_or_default();
        assert!(e.contains("2.000 and 3.000 mm thick"), "{id}: {e}");
    }
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Open"}));
    let made = run(&mut s, "sketch.line", json!({"points": [[200, 40], [200, 0], [260, 0], [260, 30]]}));
    let curves = made["created"]["curves"].clone();
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.extrude", json!({"sketch": "Open", "curves": curves, "distance": 100, "body_name": "Open"}));
    let e = s.execute("sheet.recognize", &json!({"body": "Open"})).err().map(|e| e.to_string()).unwrap_or_default();
    assert!(e.contains("not sheet metal") && e.contains("Convert takes its surfaces"), "{e}");
    assert!(s.model.state().surface_sheets.is_empty(), "nothing recognized");
    run(&mut s, "sheet.convert", json!({"body": "Open", "bends": [[200, 0, 50], [260, 0, 50]]}));
    assert_eq!(s.model.state().surface_sheets.len(), 1);
}

/// A face picked on a placed component is read where the component shows it: the command's
/// picks go into the body's own frame before it runs (`frames::to_local`), and the body is read
/// there. The L of `a_modelled_l_measures_its_thickness_and_bend_radius` in a component moved 50
/// along x: the pick at (80, 2, 50) is its long leg's inside face, y = 2 (x 54 … 110 as shown, 4 …
/// 60 in the component). Read from that face, the sheet's surface is the inside, y = 2 (unpicked,
/// the outside, y = 0), 2 thick with one bend of inside radius 2; Recognize with the same pick and
/// `new_rule` makes the rule of the body's 2 mm and R 2, and the sheet.
#[test]
fn a_face_picked_on_a_placed_component_is_read_where_it_is_shown() {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
    modelled_l(&mut s);
    run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "translate": [50, 0, 0]}));
    let m = run(&mut s, "sheet.measure_body", json!({"body": "Section", "face": [80, 2, 50]}));
    assert!((m["thickness_mm"].as_f64().unwrap_or(f64::NAN) - 2.0).abs() < 1e-9, "{m}");
    let radii: Vec<f64> = m["bend_radii_mm"].as_array().into_iter().flatten().filter_map(Value::as_f64).collect();
    assert!(radii.len() == 1 && radii.iter().all(|r| (r - 2.0).abs() < 1e-9), "{m}");
    assert!(m["surface"][1].as_f64().is_some_and(|y| (y - 2.0).abs() < 1e-9), "{m}");
    run(&mut s, "sheet.recognize", json!({"body": "Section", "face": [80, 2, 50], "new_rule": "From the L"}));
    let made = s.doc.sheet.rules.iter().find(|r| r.name == "From the L").cloned();
    assert!(made.as_ref().is_some_and(|r| r.thickness == "2 mm" && r.bend_radius == "2 mm"), "{made:?}");
    assert_eq!(s.model.state().surface_sheets.len(), 1);
}

/// The surface point Measure Sheet Metal Body gives is where the body is shown, for every placement
/// of its component: the L of `a_modelled_l_measures_its_thickness_and_bend_radius` in a component
/// moved 50 along x and 30 along z (shown x 50 … 110, z 30 … 130), and its mirror image across XY
/// (z −130 … −30). Each point lies on the outside as shown (its leg y = 0, its leg x = 50, or its
/// bend's outside, radius 4 about x = 54, y = 4), within the placement's height, and picked again
/// as `face` it reads the same side and thickness. Which face of the outside it lies on is not
/// asked: the L's two legs are both the outside. The point was the component's own (x 0 … 60,
/// z 0 … 100), off the body as shown, and picked again it named no face of it.
#[test]
fn the_surface_point_of_a_placed_body_is_where_the_body_is_shown() {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
    modelled_l(&mut s);
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "translate": [50, 0, 30]}));
    run(&mut s, "component.mirror", json!({"components": ["Part"], "plane": "XY"}));
    for (name, z) in [("Section", 30.0..=130.0), ("Section (Part:2)", -130.0..=-30.0)] {
        let m = run(&mut s, "sheet.measure_body", json!({"body": name}));
        let point = |m: &Value| -> Vec<f64> { m["surface"].as_array().into_iter().flatten().filter_map(Value::as_f64).collect() };
        let outside = |x: f64, y: f64| {
            (y.abs() < 1e-9 && (54.0 - 1e-9..=110.0).contains(&x))
                || ((x - 50.0).abs() < 1e-9 && (4.0 - 1e-9..=40.0).contains(&y))
                || (x <= 54.0 && y <= 4.0 && ((x - 54.0).det_hypot(y - 4.0) - 4.0).abs() < 1e-9)
        };
        let at = point(&m);
        assert!(matches!(at.as_slice(), [x, y, z_at] if outside(*x, *y) && z.contains(z_at)), "{name}: {m}");
        let again = run(&mut s, "sheet.measure_body", json!({"body": name, "face": m["surface"].clone()}));
        let back = point(&again);
        assert!(matches!(back.as_slice(), [x, y, z_at] if outside(*x, *y) && z.contains(z_at)), "{name}: {m} then {again}");
        assert!((again["thickness_mm"].as_f64().unwrap_or(f64::NAN) - 2.0).abs() < 1e-9, "{name}: {again}");
    }
}

/// A list of faces given as anything but a list is refused, the design left as it was: Convert's
/// `faces`, `skip` and `engrave`, and Recognize's `skip`. A face name given alone as `faces` was
/// dropped, and with no face picked Convert took the whole body.
#[test]
fn a_list_of_faces_given_as_anything_else_is_refused() {
    let mut s = Session::default();
    modelled_l(&mut s);
    for (id, key) in [("sheet.convert", "faces"), ("sheet.convert", "skip"), ("sheet.convert", "engrave"), ("sheet.recognize", "skip")] {
        let before = s.doc.to_json();
        let mut p = json!({"body": "Section"});
        p[key] = json!("F1:top");
        let e = s.execute(id, &p).err().map(|e| e.to_string()).unwrap_or_default();
        assert!(e.contains(&format!("`{key}` must list faces")), "{id} {key}: {e}");
        assert_eq!(s.doc.to_json(), before, "{id} {key}");
        assert!(s.model.state().surface_sheets.is_empty(), "{id} {key}");
    }
}

/// A `length` x `width` channel `t` thick (R = T, K 0.5) with two inside walls `height` high on
/// its long edges, made with this build's sheet metal; with `holes` (centres, diameter `d`) cut
/// through its base in the flat and folded again. Written to STEP and inserted into a new design
/// as a plain solid, with the same rule `T` active.
fn channel_read_back(length: f64, width: f64, t: f64, height: f64, holes: &[[f64; 2]], d: f64) -> Session {
    let rule = json!({"name": "T", "thickness": format!("{t} mm"), "active": true, "bend_radius": format!("{t} mm"), "k_factor": 0.5});
    let mut a = Session::default();
    run(&mut a, "sheet.manage_rules", rule.clone());
    run(&mut a, "sketch.create", json!({"plane": "XY", "name": "Base"}));
    run(&mut a, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [length, width]}));
    run(&mut a, "sketch.finish", json!({}));
    run(&mut a, "sheet.flange", json!({"type": "base", "sketch": "Base"}));
    let edges = json!([[length / 2.0, 0, t], [length / 2.0, width, t]]);
    run(&mut a, "sheet.flange", json!({"type": "edge", "height": height, "angle": 90, "position": "inside", "edges": edges}));
    if !holes.is_empty() {
        run(&mut a, "sheet.unfold", json!({}));
        run(&mut a, "sketch.create", json!({"plane": "XY", "name": "Holes"}));
        for c in holes {
            run(&mut a, "sketch.circle.center", json!({"center": c, "diameter": d}));
        }
        run(&mut a, "sketch.finish", json!({}));
        run(&mut a, "solid.extrude", json!({"sketch": "Holes", "through_all": true, "direction": "symmetric", "operation": "cut"}));
        run(&mut a, "sheet.refold", json!({}));
    }
    let path = std::env::temp_dir().join(format!("solidcraft-channel-read-back-{}-{}.step", holes.len(), std::process::id()));
    run(&mut a, "file.export", json!({"path": path.to_string_lossy()}));
    let mut s = Session::default();
    run(&mut s, "file.insert_step", json!({"path": path.to_string_lossy()}));
    let _ = std::fs::remove_file(&path);
    run(&mut s, "sheet.manage_rules", rule);
    s
}

/// `a`'s difference from `b`, relative to `b`.
fn rel(a: f64, b: f64) -> f64 {
    (a - b).abs() / b.abs()
}

/// Recognizes the first body under rule `T`, with no face and no bends picked.
fn recognize_by_itself(s: &mut Session) {
    let body = s.model.state().bodies.first().map(|b| b.name.clone()).unwrap_or_default();
    run(s, "sheet.recognize", json!({"body": body, "rule": "T"}));
}

/// The bends' lengths, longest first.
fn bend_lengths(s: &mut Session) -> Vec<f64> {
    let mut bends: Vec<f64> = flat(s)["bends"].as_array().into_iter().flatten().map(|b| b["length"].as_f64().unwrap_or(f64::NAN)).collect();
    bends.sort_by(|x, y| y.total_cmp(x));
    bends
}

/// #7582 (#7531): a 120 x 90 channel with two 30 mm inside walls (T 1, R 1, K 0.5), written to
/// STEP, inserted as a plain solid and recognized with only the body and the rule: both
/// modelled bends are found by themselves, each 120 long. Each bend starts R + T = 2 in from the
/// base's edge, BA = (π/2)(R + K T) = 0.75π, each wall's straight leg 30 − (R + T) = 28. Flat:
/// 120 x (90 − 4) of base, 2 x 120 x BA of bend, 2 x 120 x 28 of wall = 17605.486678 mm²,
/// 120 by 86 + 2(BA + 28) across. With K = 0.5 the folded volume is the flat area times T.
#[test]
fn a_channel_read_back_from_step_finds_its_bends_by_itself() {
    let (t, r) = (1.0, 1.0);
    let (ba, leg) = (FRAC_PI_2 * (r + 0.5 * t), 30.0 - (r + t));
    let area = 120.0 * (90.0 - 2.0 * (r + t)) + 2.0 * 120.0 * (ba + leg);
    let mut s = channel_read_back(120.0, 90.0, t, 30.0, &[], 0.0);
    recognize_by_itself(&mut s);
    assert!(rel(volume(&mut s), area * t) < 1e-9, "{} vs {}", volume(&mut s), area * t);
    let across = 90.0 - 2.0 * (r + t) + 2.0 * (ba + leg);
    assert!(same_size(flat_size(&mut s), (120.0, across), 1e-6), "{:?} vs 120 x {across}", flat_size(&mut s));
    let (got, _) = flat_area_and_bends(&mut s);
    assert!(rel(got, area) < 1e-9, "{got} vs {area}");
    let bends = bend_lengths(&mut s);
    assert!(bends.len() == 2 && bends.iter().all(|b| (b - 120.0).abs() < 1e-6), "{bends:?}");
}

/// #8512 (#7531): a 300 x 200 channel 1.5 thick with two 40 mm inside walls (R 1.5, K 0.5) and
/// 459 holes of 5 mm cut through its base in the flat, a 27 x 17 grid at a 10 mm pitch from
/// (20, 20), folded again, written to STEP and recognized with its bends found by themselves: a
/// body of many faces. Flat: the base 300 x (200 − 2(R + T)), the bends 2 x 300 x BA with
/// BA = (π/2)(R + K T) = 1.125π, the walls 2 x 300 x (40 − (R + T)), less 459 x π 2.5²:
/// 73508.131116 mm², 300 by 194 + 2(BA + 37) across. With K = 0.5 the folded volume is the flat
/// area times T. Both bends, 300 long, and every hole as a circle of R 2.5 come back.
#[test]
fn a_perforated_channel_read_back_from_step_finds_its_bends_and_holes() {
    let (t, r) = (1.5, 1.5);
    let (ba, leg) = (FRAC_PI_2 * (r + 0.5 * t), 40.0 - (r + t));
    let area = 300.0 * (200.0 - 2.0 * (r + t)) + 2.0 * 300.0 * (ba + leg) - 459.0 * std::f64::consts::PI * 2.5 * 2.5;
    let holes: Vec<[f64; 2]> = (0..27).flat_map(|i| (0..17).map(move |j| [20.0 + 10.0 * f64::from(i), 20.0 + 10.0 * f64::from(j)])).collect();
    let mut s = channel_read_back(300.0, 200.0, t, 40.0, &holes, 5.0);
    recognize_by_itself(&mut s);
    assert!(rel(volume(&mut s), area * t) < 1e-6, "{} vs {}", volume(&mut s), area * t);
    let across = 200.0 - 2.0 * (r + t) + 2.0 * (ba + leg);
    assert!(same_size(flat_size(&mut s), (300.0, across), 1e-6), "{:?} vs 300 x {across}", flat_size(&mut s));
    let bends = bend_lengths(&mut s);
    assert!(bends.len() == 2 && bends.iter().all(|b| (b - 300.0).abs() < 1e-6), "{bends:?}");
    let shapes = flat(&mut s)["cutout_shapes"].as_array().cloned().unwrap_or_default();
    let round = shapes.iter().filter(|c| c["circle"]["radius"].as_f64().is_some_and(|d| (d - 2.5).abs() < 1e-6)).count();
    assert!(shapes.len() == 459 && round == 459, "{} cut-outs, {round} of them circles of R 2.5", shapes.len());
}

/// #9682 (#9644): an L section 60 x 40 x 100, 2 thick, its bend modelled (inside R 2, outside
/// R 4), with a slot cut through the bend between 200° and 220° round its axis, 20 long, and
/// recognized under a rule of T 2, R 2, K 0.44: the slot is a cut-out of the bend zone, not lost.
/// The rule's radius is the modelled one, so the solid is kept: (56·2 + 36·2 + (π/4)(4² − 2²))
/// x 100 = 19342.477796, less the slot, a 20° wedge of the bend between r 2 and 4, 20 long:
/// 20·π(4² − 2²)·20/360 = 41.887902. Flat: BA = (π/2)(R + K T) = 1.44π, the legs 60 − 4 and
/// 40 − 4, so 100 x (56 + 36 + BA) less the slot's 20/90 of the zone across, 20 long:
/// 20·BA·20/90 = 20.106193, 9632.283149 mm², 56 + 36 + BA by 100. Unfolded, the sheet is that
/// flat drawn T deep.
#[test]
fn a_slot_through_a_modelled_bend_stays_a_cut_out_when_the_body_is_recognized() {
    let (t, ba) = (2.0, FRAC_PI_2 * (2.0 + 0.44 * 2.0));
    let pi = std::f64::consts::PI;
    let solid = (56.0 * 2.0 + 36.0 * 2.0 + pi / 4.0 * 12.0) * 100.0 - 20.0 * pi * 12.0 * 20.0 / 360.0;
    let area = 100.0 * (56.0 + 36.0 + ba) - 20.0 * ba * 20.0 / 90.0;
    let mut s = Session::default();
    run(&mut s, "sheet.manage_rules", json!({"name": "Rule", "thickness": "2.0 mm", "active": true, "bend_radius": "2.0 mm", "k_factor": 0.44}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "L"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 40], [0, 4]]}));
    run(&mut s, "sketch.arc.center_point", json!({"center": [4, 4], "start": [0, 4], "end": [4, 0]}));
    run(&mut s, "sketch.line", json!({"points": [[4, 0], [60, 0], [60, 2], [4, 2]]}));
    run(&mut s, "sketch.arc.center_point", json!({"center": [4, 4], "start": [2, 4], "end": [4, 2]}));
    run(&mut s, "sketch.line", json!({"points": [[2, 4], [2, 40], [0, 40]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "L", "distance": 100, "body_name": "Angle"}));
    // The wedge from the bend's axis (4, 4) out past r 8, at 200° and 220°.
    let at = |deg: f64| [4.0 + 8.0 * deg.to_radians().det_cos(), 4.0 + 8.0 * deg.to_radians().det_sin()];
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 40], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "Slot"}));
    run(&mut s, "sketch.line", json!({"points": [[4, 4], at(200.0), at(220.0)], "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Slot", "distance": 20, "operation": "cut"}));
    run(&mut s, "sheet.recognize", json!({"body": "Angle", "rule": "Rule"}));
    assert!(rel(volume(&mut s), solid) < 1e-6, "{} vs {solid}", volume(&mut s));
    assert!(same_size(flat_size(&mut s), (56.0 + 36.0 + ba, 100.0), 1e-6), "{:?} vs {} x 100", flat_size(&mut s), 56.0 + 36.0 + ba);
    let shapes = flat(&mut s)["cutout_shapes"].as_array().cloned().unwrap_or_default();
    assert_eq!(shapes.len(), 1, "{shapes:?}");
    run(&mut s, "sheet.unfold", json!({}));
    assert!(rel(volume(&mut s) / t, area) < 1e-6, "flat {} vs {area}", volume(&mut s) / t);
}

/// A 60 x 20 plate whose lower edge steps 0.2 µm halfway along, as a part drawn in another CAD
/// tool can, is recognized as its sheet and flattens to its own outline. Its planar regions are
/// read at a millionth of the part's size, so the step was within the loop tolerance and was
/// taken for the outline passing one point twice ("a loop whose turning its area does not
/// decide").
#[test]
fn a_plate_with_a_step_under_a_micron_in_one_edge_is_recognized() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Plate"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [30, 0], [30, 0.0002], [60, 0.0002], [60, 20], [0, 20]], "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Plate", "distance": 1.6, "body_name": "Plate"}));
    let before = volume(&mut s);
    eprintln!("DBG {before} {}", run(&mut s, "inspect.measure", json!({})));
    run(&mut s, "sheet.recognize", json!({"body": "Plate", "new_rule": "Plate"}));
    assert!((volume(&mut s) - before).abs() < 1e-6 * before, "{} vs {before}", volume(&mut s));
    assert!(same_size(flat_size(&mut s), (60.0, 20.0), 1e-3), "{:?}", flat_size(&mut s));
}

/// #24461: the 60 x 20 plate widened at its end by a 20 x 10 pad 1.6 thick that sits 0.2 µm
/// higher, as a pad drawn from a sketch a hair off the plate's face does. Both faces of the sheet
/// step 0.2 µm across the thickness at x = 60. It is one sheet 1.6 thick: recognized, it
/// flattens to the 70 x 20 outline of the same part with no step (60·20 + 10·10 = 1300 mm²), with
/// no pocket where the pad stands off.
#[test]
fn a_plate_widened_by_a_pad_a_hair_off_its_faces_is_recognized() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 60, "width": 20, "height": 1.6, "corner": [0, 0, 0], "body_name": "Plate"}));
    run(&mut s, "solid.box", json!({"length": 20, "width": 10, "height": 1.6, "corner": [50, 5, 0.0002], "operation": "join"}));
    run(&mut s, "sheet.recognize", json!({"body": "Plate", "new_rule": "Plate"}));
    assert!(same_size(flat_size(&mut s), (70.0, 20.0), 1e-6), "{:?}", flat_size(&mut s));
    let (area, bends) = flat_area_and_bends(&mut s);
    assert!((area - 1300.0).abs() < 1e-6 && bends.is_empty(), "{area} {bends:?}");
    let pockets = flat(&mut s)["pockets"].as_array().map_or(0, Vec::len);
    assert_eq!(pockets, 0);
}

/// #24461: a 60 x 20 plate 1.6 thick with a 20 x 10 patch of its top 0.2 µm proud, a pad joined
/// inside its outline a hair off its faces: one face of the sheet steps up and down again across
/// four edges round the patch, the other is flat. The patch is 1.6002 thick, the same sheet to
/// a millionth of the part's size: recognized, it flattens to the plate, 60 x 20 and 1200 mm²,
/// with no cut-out and no pocket.
#[test]
fn a_patch_a_hair_proud_of_a_plate_is_recognized() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 60, "width": 20, "height": 1.6, "corner": [0, 0, 0], "body_name": "Plate"}));
    run(&mut s, "solid.box", json!({"length": 20, "width": 10, "height": 1.6, "corner": [20, 5, 0.0002], "operation": "join"}));
    run(&mut s, "sheet.recognize", json!({"body": "Plate", "new_rule": "Plate"}));
    assert!(same_size(flat_size(&mut s), (60.0, 20.0), 1e-6), "{:?}", flat_size(&mut s));
    let (area, _) = flat_area_and_bends(&mut s);
    assert!((area - 1200.0).abs() < 1e-6, "{area}");
    let f = flat(&mut s);
    let count = |k: &str| f[k].as_array().map_or(0, Vec::len);
    assert_eq!((count("cutouts"), count("pockets")), (0, 0), "{f}");
}

/// #24461: a 60 x 30 plate with a 30 mm wall bent up at x = 60 (T 1.524, R 1.778, K 0.34), the
/// wall's outside above z 15 cut back 0.2 µm, written to STEP and recognized from the body. The
/// outside steps across the wall at z 15; the wall below the step runs on round the bend into
/// the plate, the wall above it lies 0.2 µm off the plane it runs on in. It is one sheet, and
/// flattens as the same part with no step does: same outline, same bend.
#[test]
fn a_bent_wall_cut_back_a_hair_above_its_bend_is_recognized() {
    let rule = json!({"name": "T", "thickness": "1.524 mm", "active": true, "bend_radius": "1.778 mm", "k_factor": 0.34});
    let read_back = |step: f64| {
        let mut a = Session::default();
        run(&mut a, "sheet.manage_rules", rule.clone());
        run(&mut a, "sketch.create", json!({"plane": "XY", "name": "Base"}));
        run(&mut a, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [60, 30]}));
        run(&mut a, "sketch.finish", json!({}));
        run(&mut a, "sheet.flange", json!({"type": "base", "sketch": "Base"}));
        run(&mut a, "sheet.flange", json!({"type": "edge", "height": 30, "angle": 90, "edges": [[60, 15, 1.524]]}));
        if step > 0.0 {
            run(&mut a, "solid.box", json!({"length": 10, "width": 40, "height": 20, "corner": [60.0 - step, -5, 15], "operation": "cut"}));
        }
        let path = std::env::temp_dir().join(format!("solidcraft-stepped-wall-{step}-{}.step", std::process::id()));
        run(&mut a, "file.export", json!({"path": path.to_string_lossy()}));
        let mut s = Session::default();
        run(&mut s, "file.insert_step", json!({"path": path.to_string_lossy()}));
        let _ = std::fs::remove_file(&path);
        run(&mut s, "sheet.manage_rules", rule.clone());
        recognize_by_itself(&mut s);
        let size = flat_size(&mut s);
        let (area, bends) = flat_area_and_bends(&mut s);
        let pockets = flat(&mut s)["pockets"].as_array().map_or(0, Vec::len);
        (size, area, bends, pockets)
    };
    let (want_size, want_area, want_bends, _) = read_back(0.0);
    let (size, area, bends, pockets) = read_back(0.0002);
    assert!(same_size(size, want_size, 1e-6), "{size:?} vs {want_size:?}");
    assert!((area - want_area).abs() < 1e-6 * want_area, "{area} vs {want_area}");
    assert!(bends.len() == 1 && want_bends.len() == 1 && (bends[0] - want_bends[0]).abs() < 1e-6, "{bends:?} vs {want_bends:?}");
    assert_eq!(pockets, 0);
}

/// A 100 x 60 plate 2 thick with a 27 x 24 opening (x 30 … 57, y −12 … 12), and a tongue 20 wide
/// bent up 90° from the opening's left edge, its bend modelled (inside R 2, outside R 4 about the
/// axis x 30, z 4), its leg 20 high, 2 mm slots beside it: #11903's tongue as a solid.
fn modelled_tongue(s: &mut Session) {
    run(s, "solid.box", json!({"corner": [0, -30, 0], "length": 100, "width": 60, "height": 2, "body_name": "Part"}));
    run(s, "solid.box", json!({"corner": [30, -12, -1], "length": 27, "width": 24, "height": 4, "operation": "cut"}));
    run(s, "sketch.create", json!({"plane": "XZ", "name": "Tongue"}));
    run(s, "sketch.line", json!({"points": [[34, -4], [34, -24], [32, -24], [32, -4]]}));
    run(
        s,
        "sketch.arc.three_point",
        json!({"start": [32, -4], "end": [30, -2], "through": [30.0 + 2.0 * FRAC_1_SQRT_2, -4.0 + 2.0 * FRAC_1_SQRT_2]}),
    );
    run(s, "sketch.line", json!({"points": [[30, -2], [30, 0]]}));
    run(s, "sketch.arc.three_point", json!({"start": [30, 0], "end": [34, -4], "through": [30.0 + 4.0 * FRAC_1_SQRT_2, -4.0 + 4.0 * FRAC_1_SQRT_2]}));
    run(s, "sketch.finish", json!({}));
    run(s, "solid.extrude", json!({"sketch": "Tongue", "distance": 20, "direction": "symmetric", "operation": "join"}));
}

/// #11903's Recognize route: a bend modelled on the edge of an opening is read as a bend, the
/// plate running on to its sharp into the opening as it does along its outline (refused before:
/// "meets a modelled bend along an edge that is not on a line of its outline"). Under a rule of
/// its own T 2 and R 2 (K 0.44, reliefs 2 x 1) the solid is kept as it is: the opening's edge runs
/// on past the bend's ends exactly along the start of the bend, so no plate lies beside the bend
/// and no relief is cut. One bend, 90°, 20 long, BA = (π/2)(R + K T), and one shell. The flat is
/// the plate, 100 x 60, with one cut-out, the opening less the tongue laid flat in it,
/// 20 x (20 + BA).
#[test]
fn a_tongue_bent_up_from_an_opening_is_recognized() {
    let mut s = Session::default();
    let rule = json!({"name": "Tongue", "thickness": "2 mm", "bend_radius": "2 mm", "k_factor": 0.44, "relief_width": "2 mm", "relief_depth": "1 mm", "active": true});
    run(&mut s, "sheet.manage_rules", rule);
    modelled_tongue(&mut s);
    let pi = std::f64::consts::PI;
    let solid = 100.0 * 60.0 * 2.0 - 27.0 * 24.0 * 2.0 + pi / 4.0 * (4.0 * 4.0 - 2.0 * 2.0) * 20.0 + 2.0 * 20.0 * 20.0;
    assert!(rel(volume(&mut s), solid) < 1e-9, "{} vs {solid}", volume(&mut s));
    run(&mut s, "sheet.recognize", json!({"body": "Part", "rule": "Tongue"}));
    assert!(rel(volume(&mut s), solid) < 1e-9, "{} vs {solid}", volume(&mut s));
    let m = run(&mut s, "inspect.measure", json!({}));
    assert_eq!(m["bodies"][0]["kernel"]["shells"], 1, "{m}");
    let ba = FRAC_PI_2 * (2.0 + 0.44 * 2.0);
    let f = flat(&mut s);
    let bends = f["bends"].as_array().cloned().unwrap_or_default();
    let num = |b: &Value, k: &str| b[k].as_f64().unwrap_or(f64::NAN);
    assert!(
        bends.len() == 1
            && (num(&bends[0], "length") - 20.0).abs() < 1e-6
            && (num(&bends[0], "angle_deg") - 90.0).abs() < 1e-9
            && (num(&bends[0], "radius") - 2.0).abs() < 1e-9
            && (num(&bends[0], "allowance") - ba).abs() < 1e-9,
        "{bends:?}"
    );
    assert!(same_size(flat_size(&mut s), (100.0, 60.0), 1e-6), "{:?}", flat_size(&mut s));
    assert_eq!(f["cutout_shapes"].as_array().map_or(0, Vec::len), 1, "{f}");
    let area = 100.0 * 60.0 - 27.0 * 24.0 + 20.0 * (20.0 + ba);
    run(&mut s, "sheet.unfold", json!({}));
    assert!(rel(volume(&mut s) / 2.0, area) < 1e-9, "flat {} vs {area}", volume(&mut s) / 2.0);
}

/// The tongue of `a_tongue_bent_up_from_an_opening_is_recognized`, recognized and saved by 0.75.0
/// with two reliefs, 2 x 1 x T each, beside its bend: it opens as saved, says that it came out
/// differently, and Undo shows it without them.
#[test]
fn a_recognized_tongue_saved_with_reliefs_opens_as_saved_and_says_it_changed() {
    let solid = 100.0 * 60.0 * 2.0 - 27.0 * 24.0 * 2.0 + std::f64::consts::PI / 4.0 * (4.0 * 4.0 - 2.0 * 2.0) * 20.0 + 2.0 * 20.0 * 20.0;
    let saved = solid - 2.0 * 2.0 * 1.0 * 2.0;
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/sheet-recognized-tongue-relief-0.75.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    assert!(rel(volume(&mut s), saved) < 1e-9, "opened as saved: {} vs {saved}", volume(&mut s));
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said:?}");
    assert!(rel(volume(&mut s), saved) < 1e-9, "kept as saved: {} vs {saved}", volume(&mut s));
    run(&mut s, "edit.undo", json!({}));
    assert!(rel(volume(&mut s), solid) < 1e-9, "rebuilt: {} vs {solid}", volume(&mut s));
}

/// A tongue with a rounded end, bent up from the edge of an opening (#11903): a 70 x 110 plate 2
/// thick with a 40 x 55 opening, and a tongue 36 wide bent up 90° (R 2) from the opening's edge,
/// 40 high, its top corners rounded R 13. Under a rule of its own T 2 and R 2 (K 0.44, reliefs
/// 2 x 1) it folds back up where the body has it, as the same tongue with square corners does: the
/// solid is kept as it is (the opening's edge runs along the start of the bend, so no relief is
/// cut), one bend, 90°, 36 long, standing 40 high, and the flat is the plate, 70 x 110, with one
/// cut-out, the opening less the tongue laid flat in it, 36 x (36 + BA) less its rounded corners. The rounds put the tongue's face before
/// the plate's in the body's faces, so the tongue is the bend's `a` panel; read off it by how far
/// the plate reaches (on past the tongue's face both ways round the opening, furthest beyond it),
/// the bend turned away from the material, and Recognize refused: "the sheet folds face 1
/// 5.215e2 mm from where the body has it".
#[test]
fn a_tongue_with_a_rounded_end_bent_up_from_an_opening_is_recognized() {
    let mut s = Session::default();
    let rule = json!({"name": "Tab", "thickness": "2 mm", "bend_radius": "2 mm", "k_factor": 0.44, "relief_width": "2 mm", "relief_depth": "1 mm", "active": true});
    run(&mut s, "sheet.manage_rules", rule);
    run(&mut s, "solid.box", json!({"corner": [-35, 0, 0], "length": 70, "width": 110, "height": 2, "body_name": "Part"}));
    run(&mut s, "solid.box", json!({"corner": [-20, 40, -1], "length": 40, "width": 55, "height": 4, "operation": "cut"}));
    run(&mut s, "sketch.create", json!({"plane": "YZ", "name": "Tongue"}));
    run(&mut s, "sketch.arc.center_point", json!({"center": [40, 4], "start": [40, 0], "end": [44, 4]}));
    run(&mut s, "sketch.line", json!({"points": [[44, 4], [44, 40], [42, 40], [42, 4]]}));
    run(&mut s, "sketch.arc.center_point", json!({"center": [40, 4], "start": [40, 2], "end": [42, 4]}));
    run(&mut s, "sketch.line", json!({"points": [[40, 2], [40, 0]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Tongue", "distance": 36, "direction": "symmetric", "operation": "join"}));
    run(&mut s, "solid.fillet", json!({"edges": [[-18, 43, 40], [18, 43, 40]], "radius": 13, "body": "Part", "tangent_chain": false}));
    let pi = std::f64::consts::PI;
    let corner = 13.0 * 13.0 * (1.0 - pi / 4.0);
    let solid = 70.0 * 110.0 * 2.0 - 40.0 * 55.0 * 2.0 + pi / 4.0 * (4.0 * 4.0 - 2.0 * 2.0) * 36.0 + 2.0 * 36.0 * 36.0 - 2.0 * 2.0 * corner;
    assert!(rel(volume(&mut s), solid) < 1e-9, "{} vs {solid}", volume(&mut s));
    run(&mut s, "sheet.recognize", json!({"body": "Part", "rule": "Tab"}));
    assert!(rel(volume(&mut s), solid) < 1e-9, "{} vs {solid}", volume(&mut s));
    let m = run(&mut s, "inspect.measure", json!({}));
    assert_eq!(m["bodies"][0]["kernel"]["shells"], 1, "{m}");
    let (lo, hi) = bbox(&mut s);
    assert!(lo[2].abs() < 1e-6 && (hi[2] - 40.0).abs() < 1e-6, "{lo:?} {hi:?}");
    let ba = FRAC_PI_2 * (2.0 + 0.44 * 2.0);
    let f = flat(&mut s);
    let bends = f["bends"].as_array().cloned().unwrap_or_default();
    let num = |b: &Value, k: &str| b[k].as_f64().unwrap_or(f64::NAN);
    assert!(
        bends.len() == 1
            && (num(&bends[0], "length") - 36.0).abs() < 1e-6
            && (num(&bends[0], "angle_deg") - 90.0).abs() < 1e-9
            && (num(&bends[0], "radius") - 2.0).abs() < 1e-9
            && (num(&bends[0], "allowance") - ba).abs() < 1e-9,
        "{bends:?}"
    );
    assert!(same_size(flat_size(&mut s), (70.0, 110.0), 1e-6), "{:?}", flat_size(&mut s));
    assert_eq!(f["cutout_shapes"].as_array().map_or(0, Vec::len), 1, "{f}");
    let area = 70.0 * 110.0 - 40.0 * 55.0 + 36.0 * (36.0 + ba) - 2.0 * corner;
    run(&mut s, "sheet.unfold", json!({}));
    assert!(rel(volume(&mut s) / 2.0, area) < 1e-9, "flat {} vs {area}", volume(&mut s) / 2.0);
}

/// A 1 mm plate jogged up 8 by a hat of four 90° bends (R 1) running 100 across it, drawn along
/// (0, 0), (30, 0), (30, 8), (50, 8), (50, 0), (80, 0); four slits 2 wide cut across the jog (x 26 …
/// 54, 2 into each plate past its bends) part it into five strips, 20 and 18 wide, as a row of
/// lanced offsets on a shelf's back. Each strip joins the plates through its own four bends, so the
/// plates are joined five ways: rings of bends. Laid out through one strip, the far plate lands
/// where each other strip puts it, as they are bent alike: the rings close and lie flat as a tree
/// of panels does, and the body is recognized (refused before: "closes a ring of bends and
/// seams"). The solid is kept, in one shell, with twenty 90° bends of R 1; the flat is the jog laid
/// out, L = 84 + 4 BA long (each outside bend 2 (R + T) − BA short of its sharps, each inside one
/// 2 R − BA), by 100, less the four slits, 2 by L − 52 each: 92 L + 416. It folds back as it was.
#[test]
fn strips_jogged_alike_between_two_plates_close_their_rings_and_are_recognized() {
    let mut s = Session::default();
    let rule = json!({"name": "Jog", "thickness": "1 mm", "bend_radius": "1 mm", "k_factor": 0.44, "relief_width": "1 mm", "relief_depth": "0.5 mm", "active": true});
    run(&mut s, "sheet.manage_rules", rule);
    bent_section(&mut s, &[(0.0, 0.0), (30.0, 0.0), (30.0, 8.0), (50.0, 8.0), (50.0, 0.0), (80.0, 0.0)], 1.0, 1.0, 100.0);
    for z in [20, 40, 60, 80] {
        run(&mut s, "solid.box", json!({"corner": [26, -1, z], "length": 28, "width": 12, "height": 2, "operation": "cut"}));
    }
    let solid = volume(&mut s);
    run(&mut s, "sheet.recognize", json!({"body": "Section", "rule": "Jog"}));
    assert!(rel(volume(&mut s), solid) < 1e-9, "{} vs {solid}", volume(&mut s));
    let m = run(&mut s, "inspect.measure", json!({}));
    assert_eq!(m["bodies"][0]["kernel"]["shells"], 1, "{m}");
    let f = flat(&mut s);
    let bends = f["bends"].as_array().cloned().unwrap_or_default();
    let num = |b: &Value, k: &str| b[k].as_f64().unwrap_or(f64::NAN);
    assert!(bends.iter().all(|b| (num(b, "angle_deg") - 90.0).abs() < 1e-6 && (num(b, "radius") - 1.0).abs() < 1e-9), "{bends:?}");
    let mut lengths: Vec<f64> = bends.iter().map(|b| num(b, "length")).collect();
    lengths.sort_by(f64::total_cmp);
    let want: Vec<f64> = [18.0; 16].into_iter().chain([20.0; 4]).collect();
    assert!(lengths.len() == 20 && lengths.iter().zip(&want).all(|(l, w)| (l - w).abs() < 1e-6), "{lengths:?}");
    assert_eq!(f["cutout_shapes"].as_array().map_or(0, Vec::len), 4, "{f}");
    let ba = FRAC_PI_2 * (1.0 + 0.44 * 1.0);
    let long = 84.0 + 4.0 * ba;
    let area = 92.0 * long + 416.0;
    run(&mut s, "sheet.unfold", json!({}));
    assert!(rel(volume(&mut s), area) < 1e-9, "flat {} vs {area}", volume(&mut s));
    run(&mut s, "sheet.refold", json!({}));
    assert!(rel(volume(&mut s), solid) < 1e-9, "{} vs {solid}", volume(&mut s));
}

/// #11903's tongue read from the plate's inside face, the face it bends up from (the face its
/// bend's inside runs on from): the tongue's leg ends in a face level with the plate's and in
/// front of it, which Recognize took for material standing on the plate ("the face at … is raised
/// at …: not a plate of even thickness"). That face is only the end of a wall of the sheet (a rim
/// between the leg's two sides, 2 apart), and the leg's faces run round its bend to the plate's
/// other side: the tongue is read as from the plate's outside face, with the same values as
/// `a_tongue_bent_up_from_an_opening_is_recognized`: the solid kept as it is,
/// one shell, one bend of 90°, R 2, 20 long, BA = (π/2)(R + K T), and the flat 100 x 60, its area
/// the plate's less the opening, plus the tongue laid flat, 20 x (20 + BA).
#[test]
fn a_tongue_is_recognized_from_the_face_it_bends_up_from() {
    let mut s = Session::default();
    let rule = json!({"name": "Tongue", "thickness": "2 mm", "bend_radius": "2 mm", "k_factor": 0.44, "relief_width": "2 mm", "relief_depth": "1 mm", "active": true});
    run(&mut s, "sheet.manage_rules", rule);
    modelled_tongue(&mut s);
    let pi = std::f64::consts::PI;
    let solid = 100.0 * 60.0 * 2.0 - 27.0 * 24.0 * 2.0 + pi / 4.0 * (4.0 * 4.0 - 2.0 * 2.0) * 20.0 + 2.0 * 20.0 * 20.0;
    run(&mut s, "sheet.recognize", json!({"body": "Part", "face": [10, 0, 2], "rule": "Tongue"}));
    assert!(rel(volume(&mut s), solid) < 1e-9, "{} vs {solid}", volume(&mut s));
    let m = run(&mut s, "inspect.measure", json!({}));
    assert_eq!(m["bodies"][0]["kernel"]["shells"], 1, "{m}");
    let ba = FRAC_PI_2 * (2.0 + 0.44 * 2.0);
    let f = flat(&mut s);
    let bends = f["bends"].as_array().cloned().unwrap_or_default();
    let num = |b: &Value, k: &str| b[k].as_f64().unwrap_or(f64::NAN);
    assert!(
        bends.len() == 1
            && (num(&bends[0], "length") - 20.0).abs() < 1e-6
            && (num(&bends[0], "angle_deg") - 90.0).abs() < 1e-9
            && (num(&bends[0], "radius") - 2.0).abs() < 1e-9
            && (num(&bends[0], "allowance") - ba).abs() < 1e-9,
        "{bends:?}"
    );
    assert!(same_size(flat_size(&mut s), (100.0, 60.0), 1e-6), "{:?}", flat_size(&mut s));
    let area = 100.0 * 60.0 - 27.0 * 24.0 + 20.0 * (20.0 + ba);
    run(&mut s, "sheet.unfold", json!({}));
    assert!(rel(volume(&mut s) / 2.0, area) < 1e-9, "flat {} vs {area}", volume(&mut s) / 2.0);
}

/// A collar modelled as a plain solid, as #11903's B_SOLID: a 200 x 150 plate 2 thick with a
/// 100 x 80 opening, and a wall 2 thick and 22 high standing on each edge of the opening, on the
/// plate's side, the walls closed where they meet at its corners, every bend sharp. Read from the
/// plate's outside face (the opening there 100 x 80, its edges at the bends' sharps; the rule T 2,
/// R 1, K 0.44, its gap the default, T), each bend's zone runs from 3 (the outside setback, R + T)
/// short of its sharp for 2.953 (the allowance, BA = (π/2)(R + K T)), wholly on the plate's side
/// of the opening's edge. Laid flat in the opening, the walls would run into each other at its
/// corners: each corner is cut on its diagonal, as Convert cuts a ring of walls. A wall lies no
/// further out laid flat than unfolded about its sharp (BA − 2 (R + T) < 0), so the slit is the
/// gap wide and each bend ends a = 2 / √2 = √2 from its corner: 100 − 2 √2 = 97.171573 and
/// 80 − 2 √2 = 77.171573 long. Each wall's end is cut at 45° from there up its 22, giving up
/// 8 T (22 a + 22² / 2) = 4369.803 mm³, as the note says. One shell; laid flat, (π/2) T² (½ − K)
/// of the bends' length less, 131.451635 mm³; it folds back as it was. Before, it was refused
/// ("run into each other when laid flat"), and earlier still built in pieces (8 shells, 54049 mm³)
/// with no warning.
#[test]
fn a_collar_closed_at_its_corners_is_recognized_with_its_corners_cut_on_the_diagonal() {
    let mut s = Session::default();
    let rule = json!({"name": "Collar", "thickness": "2 mm", "bend_radius": "1 mm", "k_factor": 0.44, "active": true});
    run(&mut s, "sheet.manage_rules", rule);
    run(&mut s, "solid.box", json!({"corner": [-100, -75, 0], "length": 200, "width": 150, "height": 2, "body_name": "Part"}));
    run(&mut s, "solid.box", json!({"corner": [-50, -40, -1], "length": 100, "width": 80, "height": 4, "operation": "cut"}));
    for (corner, length, width) in [([-52, -42, 0], 104, 2), ([-52, 40, 0], 104, 2), ([-52, -42, 0], 2, 84), ([50, -42, 0], 2, 84)] {
        run(&mut s, "solid.box", json!({"corner": corner, "length": length, "width": width, "height": 22, "operation": "join"}));
    }
    // The plate less the opening, and the walls' 104 x 84 less 100 x 80 above it, 20 high.
    let solid = 200.0 * 150.0 * 2.0 - 100.0 * 80.0 * 2.0 + (104.0 * 84.0 - 100.0 * 80.0) * 20.0;
    assert!(rel(volume(&mut s), solid) < 1e-9, "{} vs {solid}", volume(&mut s));
    let bends = json!([[0, -40, 0], [0, 40, 0], [-50, 0, 0], [50, 0, 0]]);
    let r = run(&mut s, "sheet.recognize", json!({"body": "Part", "face": [-80, 0, 0], "bends": bends, "rule": "Collar"}));
    let note = r["warning"].as_str().unwrap_or_default();
    assert!(note.contains("4 corners where walls round an opening meet") && note.contains("4369.803 mm³ less"), "{r}");
    let m = run(&mut s, "inspect.measure", json!({}));
    assert_eq!(m["bodies"][0]["kernel"]["shells"], 1, "{m}");
    let folded = volume(&mut s);
    let f = flat(&mut s);
    let num = |b: &Value, k: &str| b[k].as_f64().unwrap_or(f64::NAN);
    let made = f["bends"].as_array().cloned().unwrap_or_default();
    assert!(made.iter().all(|b| (num(b, "angle_deg") - 90.0).abs() < 1e-6 && (num(b, "radius") - 1.0).abs() < 1e-9), "{made:?}");
    let mut lengths: Vec<f64> = made.iter().map(|b| num(b, "length")).collect();
    lengths.sort_by(f64::total_cmp);
    let want = [77.171572875254, 77.171572875254, 97.171572875254, 97.171572875254];
    assert!(lengths.len() == 4 && lengths.iter().zip(want).all(|(l, w)| (l - w).abs() < 1e-6), "{lengths:?}");
    run(&mut s, "sheet.unfold", json!({}));
    let laid = volume(&mut s);
    assert!((folded - laid - 131.451635014).abs() < 1e-6, "folded {folded}, flat {laid}");
    run(&mut s, "sheet.refold", json!({}));
    assert!((volume(&mut s) - folded).abs() < 1e-6, "{} vs {folded}", volume(&mut s));
}

/// #25155's collar (see `a_collar_closed_at_its_corners_is_recognized_with_its_corners_cut_on_the_diagonal`)
/// read from the plate's inside face, the one its walls stand on, each wall's foot there picked as
/// its bend (on the walls' outsides, 104 x 84 round). The walls' tops are level with that face and
/// in front of it, and Recognize took the walls for material standing on the plate: "the bend at
/// … is not between two faces of the sheet". The tops are only the walls' ends (rims 2 wide), and
/// the walls' insides run on through the opening to the plate's outside face: the walls are read
/// as walls of the sheet. From this face a bend's sharp is its inside one, R tan 45° = 1 from its
/// tangent line, and folded, the outside of the bend (3 from its axis) gets furthest past the side
/// it ends on a = 66.738° round, where 3 cos a sin² a = 1: by 3 sin a − 2 + cot a = 1.186008 (laid
/// flat, BA − 2 R = 0.953097). So each corner's slit, the gap (T) and 2 · 1.186008 · cos 45° wide,
/// crosses each bend a = 2 / √2 + 1.186008 = 2.600221 from the corner: the bends are 104 − 2 a =
/// 98.799558 and 84 − 2 a = 78.799558 long. Each wall's end, 20 high above this face, gives up
/// 20 a + 20² / 2 of its area: 8 T (20 a + 200) = 4032.071 mm³, as the note says. One shell; laid
/// flat, (π/2) T² (½ − K) of the bends' length less, 133.906578 mm³; it folds back as it was.
#[test]
fn a_collar_closed_at_its_corners_is_recognized_from_the_face_its_walls_stand_on() {
    let mut s = Session::default();
    let rule = json!({"name": "Collar", "thickness": "2 mm", "bend_radius": "1 mm", "k_factor": 0.44, "active": true});
    run(&mut s, "sheet.manage_rules", rule);
    run(&mut s, "solid.box", json!({"corner": [-100, -75, 0], "length": 200, "width": 150, "height": 2, "body_name": "Part"}));
    run(&mut s, "solid.box", json!({"corner": [-50, -40, -1], "length": 100, "width": 80, "height": 4, "operation": "cut"}));
    for (corner, length, width) in [([-52, -42, 0], 104, 2), ([-52, 40, 0], 104, 2), ([-52, -42, 0], 2, 84), ([50, -42, 0], 2, 84)] {
        run(&mut s, "solid.box", json!({"corner": corner, "length": length, "width": width, "height": 22, "operation": "join"}));
    }
    let bends = json!([[0, -42, 2], [0, 42, 2], [-52, 0, 2], [52, 0, 2]]);
    let r = run(&mut s, "sheet.recognize", json!({"body": "Part", "face": [-80, 0, 2], "bends": bends, "rule": "Collar"}));
    let note = r["warning"].as_str().unwrap_or_default();
    assert!(note.contains("4 corners where walls round an opening meet") && note.contains("4032.071 mm³ less"), "{r}");
    let m = run(&mut s, "inspect.measure", json!({}));
    assert_eq!(m["bodies"][0]["kernel"]["shells"], 1, "{m}");
    let folded = volume(&mut s);
    let f = flat(&mut s);
    let num = |b: &Value, k: &str| b[k].as_f64().unwrap_or(f64::NAN);
    let made = f["bends"].as_array().cloned().unwrap_or_default();
    assert!(made.iter().all(|b| (num(b, "angle_deg") - 90.0).abs() < 1e-6 && (num(b, "radius") - 1.0).abs() < 1e-9), "{made:?}");
    let mut lengths: Vec<f64> = made.iter().map(|b| num(b, "length")).collect();
    lengths.sort_by(f64::total_cmp);
    let want = [78.799557730443, 78.799557730443, 98.799557730443, 98.799557730443];
    assert!(lengths.len() == 4 && lengths.iter().zip(want).all(|(l, w)| (l - w).abs() < 1e-6), "{lengths:?}");
    run(&mut s, "sheet.unfold", json!({}));
    let laid = volume(&mut s);
    assert!((folded - laid - 133.906578340).abs() < 1e-6, "folded {folded}, flat {laid}");
    run(&mut s, "sheet.refold", json!({}));
    assert!((volume(&mut s) - folded).abs() < 1e-6, "{} vs {folded}", volume(&mut s));
}

/// Material standing on a plate stays refused from the face it stands on, whatever its faces in
/// front of the plate: a block (its top no wall's end), and a hollow square tube 0.8 thick on a
/// plate (its top only the ends of walls of the plate's thickness, but the walls' insides end on
/// the plate's own face, not its other side). So is the tube over an opening as long as its inside
/// but narrower: its long walls' insides run on through the opening to the plate's other side, but
/// its short walls' end on the strips of the plate's face left inside the tube. None is a sheet
/// bent up from the plate; the body is left as it was.
#[test]
fn material_standing_on_a_plate_is_not_read_as_walls_bent_up_from_it() {
    let mut s = Session::default();
    let rule = json!({"name": "P2", "thickness": "2 mm", "bend_radius": "2 mm", "k_factor": 0.44, "active": true});
    run(&mut s, "sheet.manage_rules", rule);
    run(&mut s, "solid.box", json!({"corner": [-50, -50, 0], "length": 100, "width": 100, "height": 2, "body_name": "Plate"}));
    run(&mut s, "solid.box", json!({"corner": [-10, -10, 2], "length": 20, "width": 20, "height": 10, "operation": "join"}));
    let solid = volume(&mut s);
    let e = s.execute("sheet.recognize", &json!({"body": "Plate", "face": [-40, 0, 2], "rule": "P2"})).unwrap_err().to_string();
    assert!(e.contains("is raised at"), "{e}");
    assert!(rel(volume(&mut s), solid) < 1e-9, "{} vs {solid}", volume(&mut s));

    for opening in [None, Some(json!({"corner": [-50, -30, -1], "length": 100, "width": 60, "height": 4, "operation": "cut"}))] {
        let mut s = Session::default();
        let rule = json!({"name": "GI_0.8T", "thickness": "0.8", "bend_radius": "0.5", "k_factor": "0.44", "gap": "0.5", "active": true});
        run(&mut s, "sheet.manage_rules", rule);
        run(&mut s, "solid.box", json!({"corner": [-100, -75, 0], "length": 200, "width": 150, "height": 0.8, "body_name": "Tube"}));
        if let Some(opening) = opening.clone() {
            run(&mut s, "solid.box", opening);
        }
        run(&mut s, "solid.box", json!({"corner": [-50.8, -40.8, 0.8], "length": 101.6, "width": 81.6, "height": 20, "operation": "join"}));
        run(&mut s, "solid.box", json!({"corner": [-50, -40, 0.8], "length": 100, "width": 80, "height": 30, "operation": "cut"}));
        let solid = volume(&mut s);
        let bends = json!([[0, -40.8, 0.8], [0, 40.8, 0.8], [-50.8, 0, 0.8], [50.8, 0, 0.8]]);
        let pick = json!({"body": "Tube", "face": [-80, 0, 0.8], "bends": bends, "rule": "GI_0.8T"});
        let e = s.execute("sheet.recognize", &pick).unwrap_err().to_string();
        assert!(e.contains("is not between two faces of the sheet"), "{opening:?}: {e}");
        assert!(rel(volume(&mut s), solid) < 1e-9, "{opening:?}: {} vs {solid}", volume(&mut s));
    }
}

/// STEP text of a solid with flat faces, each given as its outward normal and its corners in
/// order round it; edges shared by two faces written once.
fn polyhedron_step(faces: &[([f64; 3], Vec<[f64; 3]>)]) -> String {
    let mut s = Step::default();
    let mut edges: Vec<((usize, usize), usize, usize)> = Vec::new();
    let mut ids = Vec::new();
    for (normal, corners) in faces {
        let n = corners.len();
        let newell = (0..n).fold([0.0; 3], |acc, i| {
            let (p, q) = (corners[i], corners[(i + 1) % n]);
            [acc[0] + (p[1] - q[1]) * (p[2] + q[2]), acc[1] + (p[2] - q[2]) * (p[0] + q[0]), acc[2] + (p[0] - q[0]) * (p[1] + q[1])]
        });
        let mut ring = corners.clone();
        if newell[0] * normal[0] + newell[1] * normal[1] + newell[2] * normal[2] < 0.0 {
            ring.reverse();
        }
        let mut walk = Vec::new();
        for i in 0..n {
            let (a, b) = (ring[i], ring[(i + 1) % n]);
            let (va, vb) = (s.vertex([a[0], a[1]], a[2]), s.vertex([b[0], b[1]], b[2]));
            let key = (va.min(vb), va.max(vb));
            let (e, start) = match edges.iter().find(|(k, ..)| *k == key) {
                Some((_, e, start)) => (*e, *start),
                None => {
                    let e = s.line(a, b, va, vb);
                    edges.push((key, e, va));
                    (e, va)
                }
            };
            walk.push((e, start == va));
        }
        let lp = s.edge_loop(&walk);
        let bound = s.add(format!("FACE_OUTER_BOUND('',#{lp},.T.)"));
        let (a, b) = (ring[0], ring[1]);
        let l = ((b[0] - a[0]).det_powi(2) + (b[1] - a[1]).det_powi(2) + (b[2] - a[2]).det_powi(2)).sqrt();
        let x = [(b[0] - a[0]) / l, (b[1] - a[1]) / l, (b[2] - a[2]) / l];
        let frame = s.frame(a, *normal, x);
        let plane = s.add(format!("PLANE('',#{frame})"));
        ids.push(format!("#{}", s.add(format!("ADVANCED_FACE('',(#{bound}),#{plane},.T.)"))));
    }
    let shell = s.add(format!("CLOSED_SHELL('',({}))", ids.join(",")));
    let brep = s.add(format!("MANIFOLD_SOLID_BREP('Plate',#{shell})"));
    s.add(format!("SHAPE_REPRESENTATION('',(#{brep}),$)"));
    format!(
        "ISO-10303-21;\nHEADER;\nFILE_DESCRIPTION((''),'2;1');\nFILE_NAME('plate','',(''),(''),'','hand','');\nFILE_SCHEMA(('AUTOMOTIVE_DESIGN {{ 1 0 10303 214 1 1 1 1 }}'));\nENDSEC;\nDATA;\n{}\nENDSEC;\nEND-ISO-10303-21;\n",
        s.lines.join("\n")
    )
}

/// #24489: a 300 x 200 plate 1.524 thick whose edge y = 0 is widened over x 100..300 by a strip
/// 1.9018 out, reaching 0.5 back under the plate and standing 0.2 µm lower, as a sheet-metal wall
/// widened by a pad a hair off its faces is read back from STEP. The plate's edge face runs on
/// over the strip as a band 0.2 µm high between the plate's top and the strip's, the only face
/// joining them, and the strip's sides each have an edge 0.2 µm long: both under the part's
/// tolerance. It is one sheet: recognized, it keeps the strip, flattening to 300 x 201.9018 and
/// 300·200 + 200·1.9018 mm², its volume as it was.
#[test]
fn a_plate_widened_by_a_strip_a_hair_off_its_faces_keeps_the_strip() {
    let (t, d, out, back) = (1.524, 0.0002, -1.9018, 0.5);
    let rect = |n: [f64; 3], p: [[f64; 3]; 4]| (n, p.to_vec());
    let faces = vec![
        rect([0.0, 0.0, 1.0], [[0.0, 0.0, t], [300.0, 0.0, t], [300.0, 200.0, t], [0.0, 200.0, t]]),
        ([0.0, 0.0, -1.0], vec![[0.0, 0.0, 0.0], [100.0, 0.0, 0.0], [100.0, back, 0.0], [300.0, back, 0.0], [300.0, 200.0, 0.0], [0.0, 200.0, 0.0]]),
        ([0.0, -1.0, 0.0], vec![[0.0, 0.0, 0.0], [100.0, 0.0, 0.0], [100.0, 0.0, t - d], [300.0, 0.0, t - d], [300.0, 0.0, t], [0.0, 0.0, t]]),
        (
            [1.0, 0.0, 0.0],
            vec![
                [300.0, out, -d],
                [300.0, back, -d],
                [300.0, back, 0.0],
                [300.0, 200.0, 0.0],
                [300.0, 200.0, t],
                [300.0, 0.0, t],
                [300.0, 0.0, t - d],
                [300.0, out, t - d],
            ],
        ),
        (
            [-1.0, 0.0, 0.0],
            vec![[100.0, out, -d], [100.0, back, -d], [100.0, back, 0.0], [100.0, 0.0, 0.0], [100.0, 0.0, t - d], [100.0, out, t - d]],
        ),
        rect([-1.0, 0.0, 0.0], [[0.0, 0.0, 0.0], [0.0, 200.0, 0.0], [0.0, 200.0, t], [0.0, 0.0, t]]),
        rect([0.0, 1.0, 0.0], [[0.0, 200.0, 0.0], [300.0, 200.0, 0.0], [300.0, 200.0, t], [0.0, 200.0, t]]),
        rect([0.0, 0.0, 1.0], [[100.0, out, t - d], [300.0, out, t - d], [300.0, 0.0, t - d], [100.0, 0.0, t - d]]),
        rect([0.0, 0.0, -1.0], [[100.0, out, -d], [300.0, out, -d], [300.0, back, -d], [100.0, back, -d]]),
        rect([0.0, 1.0, 0.0], [[100.0, back, -d], [300.0, back, -d], [300.0, back, 0.0], [100.0, back, 0.0]]),
        rect([0.0, -1.0, 0.0], [[100.0, out, -d], [300.0, out, -d], [300.0, out, t - d], [100.0, out, t - d]]),
    ];
    let path = std::env::temp_dir().join(format!("solidcraft-strip-edge-{}.step", std::process::id()));
    std::fs::write(&path, polyhedron_step(&faces)).unwrap();
    let mut s = Session::default();
    run(&mut s, "file.insert_step", json!({"path": path.to_string_lossy()}));
    let _ = std::fs::remove_file(&path);
    let before = volume(&mut s);
    run(&mut s, "sheet.recognize", json!({"body": "Plate", "new_rule": "Plate"}));
    assert!((volume(&mut s) - before).abs() < 1e-6 * before, "{} vs {before}", volume(&mut s));
    assert!(same_size(flat_size(&mut s), (300.0, 200.0 - out), 1e-3), "{:?}", flat_size(&mut s));
    let (area, bends) = flat_area_and_bends(&mut s);
    assert!((area - (300.0 * 200.0 - 200.0 * out)).abs() < 1e-3 && bends.is_empty(), "{area} {bends:?}");
}

/// #24489: the modelled L's 40 mm wall widened at its end z = 0 by a strip 1.9018 out, reaching
/// 0.5 back over the wall, from 0.19 above its bend to its top, the strip standing `d` in from the
/// wall's outside. Off by 0.2 µm, the outside's strip is joined to the wall only by the band of
/// the wall's end face it leaves uncovered, 0.2 µm high: recognized, it flattens as the L with the
/// strip flush does, the strip kept, its volume as it was.
#[test]
fn a_bent_wall_widened_by_a_strip_a_hair_off_its_faces_keeps_the_strip() {
    let recognized = |d: f64| {
        let mut s = Session::default();
        modelled_l(&mut s);
        run(&mut s, "solid.box", json!({"length": 2, "width": 35.81, "height": 2.4018, "corner": [d, 4.19, -1.9018], "operation": "join"}));
        let before = volume(&mut s);
        run(&mut s, "sheet.recognize", json!({"body": "Section", "new_rule": "L"}));
        assert!((volume(&mut s) - before).abs() < 1e-6 * before, "{d}: {} vs {before}", volume(&mut s));
        (flat_size(&mut s), flat_area_and_bends(&mut s))
    };
    let (size, (area, bends)) = recognized(0.0002);
    let (flush_size, (flush_area, flush_bends)) = recognized(0.0);
    assert!(same_size(size, flush_size, 1e-3), "{size:?} vs {flush_size:?}");
    assert!((area - flush_area).abs() < 1e-2 && bends.len() == 1 && flush_bends.len() == 1, "{area} {bends:?} vs {flush_area} {flush_bends:?}");
}

/// #24293: a channel of plain solids, 3 thick, R 1.5 inside, walls 25 high and 80 long, and a tab
/// 18 high bent up from the web's end between the walls. The tab's sides stand 1.5 from the walls'
/// inner faces, so the nearest corners of a wall's end and of the tab are 1.5 √2 = 2.12132 apart.
/// Volume 21235.698886 mm³.
fn channel_with_end_tab(s: &mut Session) {
    let (r, c) = (std::f64::consts::FRAC_1_SQRT_2, 1.5_f64);
    // The point at angle 225° on a circle of radius `rad` round (cx, cy), swept `from` → `to`.
    let mid = |cx: f64, cy: f64, rad: f64, sx: f64, sy: f64| [cx + sx * rad * r, cy + sy * rad * r];
    let plane = json!({"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]});
    run(s, "sketch.create", json!({"plane": plane, "name": "ChannelProfile"}));
    let lines = |s: &mut Session, a: [f64; 2], b: [f64; 2]| {
        run(s, "sketch.line", json!({"points": [a, b]}));
    };
    let arc = |s: &mut Session, a: [f64; 2], b: [f64; 2], m: [f64; 2]| {
        run(s, "sketch.arc.three_point", json!({"start": a, "end": b, "through": m}));
    };
    lines(s, [15.5, 0.0], [-15.5, 0.0]);
    arc(s, [-15.5, 0.0], [-20.0, 4.5], mid(-15.5, 4.5, 4.5, -1.0, -1.0));
    lines(s, [-20.0, 4.5], [-20.0, 25.0]);
    lines(s, [-20.0, 25.0], [-17.0, 25.0]);
    lines(s, [-17.0, 25.0], [-17.0, 4.5]);
    arc(s, [-17.0, 4.5], [-15.5, 3.0], mid(-15.5, 4.5, c, -1.0, -1.0));
    lines(s, [-15.5, 3.0], [15.5, 3.0]);
    arc(s, [15.5, 3.0], [17.0, 4.5], mid(15.5, 4.5, c, 1.0, -1.0));
    lines(s, [17.0, 4.5], [17.0, 25.0]);
    lines(s, [17.0, 25.0], [20.0, 25.0]);
    lines(s, [20.0, 25.0], [20.0, 4.5]);
    arc(s, [20.0, 4.5], [15.5, 0.0], mid(15.5, 4.5, 4.5, 1.0, -1.0));
    run(s, "sketch.finish", json!({}));
    run(s, "solid.extrude", json!({"sketch": "ChannelProfile", "distance": 80.0, "operation": "new", "body_name": "Channel"}));
    let plane = json!({"origin": [0, 0, 0], "x_dir": [0, 1, 0], "y_dir": [0, 0, 1]});
    run(s, "sketch.create", json!({"plane": plane, "name": "TabProfile"}));
    arc(s, [0.0, 0.0], [4.5, 4.5], mid(0.0, 4.5, 4.5, 1.0, -1.0));
    lines(s, [4.5, 4.5], [4.5, 18.0]);
    lines(s, [4.5, 18.0], [1.5, 18.0]);
    lines(s, [1.5, 18.0], [1.5, 4.5]);
    arc(s, [1.5, 4.5], [0.0, 3.0], mid(0.0, 4.5, c, 1.0, -1.0));
    lines(s, [0.0, 3.0], [0.0, 0.0]);
    run(s, "sketch.finish", json!({}));
    run(s, "solid.extrude", json!({"sketch": "TabProfile", "distance": 31.0, "direction": "symmetric", "operation": "join", "targets": ["Channel"]}));
}

/// The channel with its end tab (see `channel_with_end_tab`) is sheet metal already, and
/// `new_rule` reads its sizes from it: thickness, radius and the gap its flanges stand apart at
/// a corner. Recognized, it keeps its volume (it took the rule's default gap, 3 mm, and cut 126.749
/// mm³ off the tab and the walls' ends with no warning), and the rule made has the body's gap, the
/// nearest corners' 1.5 √2.
#[test]
fn a_tab_between_two_walls_keeps_its_material_when_the_rule_is_made_from_the_body() {
    let mut s = Session::default();
    channel_with_end_tab(&mut s);
    let before = volume(&mut s);
    assert!((before - 21235.698886).abs() < 1e-5, "{before}");
    let r = run(&mut s, "sheet.recognize", json!({"body": "Channel", "new_rule": "Read"}));
    assert!(r["warning"].is_null(), "{r}");
    assert!((volume(&mut s) - before).abs() < 1e-6, "{} vs {before}", volume(&mut s));
    let made = s.doc.sheet.rules.iter().find(|r| r.name == "Read").cloned();
    let want = 1.5 * SQRT_2;
    let gap = made.as_ref().and_then(|r| r.gap.trim_end_matches(" mm").parse::<f64>().ok());
    assert!(gap.is_some_and(|g| (g - want).abs() < 1e-6), "{made:?}");
}

/// A rule whose gap is wider than the flanges stand apart in the body takes material off them:
/// it does, and says so, in the warning, with the volume (here a 5 mm gap, 415.249 mm³ off the
/// tab and the walls' ends, said nowhere).
#[test]
fn a_rule_gap_wider_than_the_body_has_at_a_corner_says_what_it_cuts_away() {
    let mut s = Session::default();
    channel_with_end_tab(&mut s);
    let before = volume(&mut s);
    run(&mut s, "sheet.manage_rules", json!({"name": "Wide", "thickness": "3 mm", "bend_radius": "1.5 mm", "gap": "5 mm", "active": true}));
    let r = run(&mut s, "sheet.recognize", json!({"body": "Channel", "rule": "Wide"}));
    let cut = before - volume(&mut s);
    assert!((cut - 415.249).abs() < 1e-3, "{cut}");
    let note = r["warning"].as_str().unwrap_or_default();
    assert!(note.contains("415.249 mm³ less"), "{r}");
}

/// A rule gap within the geometry's tolerance of the body's own, 1.5 √2 = 2.1213203 mm, leaves the
/// tab and the walls as they are. The tolerance is a millionth of the body's size, 1e-4 mm for
/// this 100 mm one, and a rule gap `d` off the body's moves a flange's end by `d / √2` (the mitre's
/// cut is linear in the gap): 2.1213 (2e-5 under) was refused ("not supported yet: an edge not read
/// exactly in the plane", a step 1.4e-5 wide at the walls' ends), and the gap itself and one 1e-9
/// either side were accepted.
#[test]
fn a_rule_gap_a_hair_off_the_bodys_own_at_a_corner_is_recognized() {
    let own = 1.5 * SQRT_2;
    for gap in [own, 2.1213, 2.1214, own - 1e-9, own + 1e-9] {
        let mut s = Session::default();
        channel_with_end_tab(&mut s);
        let before = volume(&mut s);
        let rule = json!({"name": "Given", "thickness": "3 mm", "bend_radius": "1.5 mm", "gap": format!("{gap} mm"), "active": true});
        run(&mut s, "sheet.manage_rules", rule);
        let r = run(&mut s, "sheet.recognize", json!({"body": "Channel", "rule": "Given"}));
        let cut = before - volume(&mut s);
        // Within the tolerance of the body's own gap the rule cuts nothing and says nothing.
        assert!(cut.abs() < 1e-6 && r["warning"].is_null(), "{gap}: {cut} {r}");
    }
}

/// A flange of [`set_back_plate`]: its side of the plate, height, angle and set-back.
type SetBack = (usize, f64, f64, f64);

/// The rule of [`set_back_plate`]: 2 mm, R 4.
fn set_back_rule() -> Value {
    json!({"name": "T", "thickness": 2.0, "bend_radius": 4.0, "k_factor": 0.44, "active": true})
}

/// A 100 x 80 plate 2 thick with `flanges` on its sides, each set back at both ends.
fn set_back_plate(flanges: &[SetBack]) -> Session {
    let mids = [[100.0, 40.0], [50.0, 80.0], [0.0, 40.0], [50.0, 0.0]];
    let mut a = Session::default();
    run(&mut a, "sheet.manage_rules", set_back_rule());
    run(&mut a, "sketch.create", json!({"plane": "XY", "name": "Plate"}));
    run(&mut a, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [100, 80]}));
    run(&mut a, "sketch.finish", json!({}));
    run(&mut a, "sheet.flange", json!({"type": "base", "sketch": "Plate", "flip": true}));
    for &(side, height, angle, back) in flanges {
        let [x, y] = mids[side];
        let edge = json!({"type": "edge", "edges": [[x, y, -2.0]], "height": height, "angle": angle, "position": "material_outside",
            "start_setback": back, "end_setback": back});
        run(&mut a, "sheet.flange", edge);
    }
    a
}

/// What `a` holds, written to STEP and read into a new design with [`set_back_rule`]; and its body.
fn set_back_import(a: &mut Session, tag: &str) -> (Session, String) {
    let path = std::env::temp_dir().join(format!("solidcraft-set-back-{tag}-{}.step", std::process::id()));
    run(a, "file.export", json!({"path": path.to_string_lossy()}));
    let mut s = Session::default();
    run(&mut s, "file.insert_step", json!({"path": path.to_string_lossy()}));
    let _ = std::fs::remove_file(&path);
    run(&mut s, "sheet.manage_rules", set_back_rule());
    let body = s.model.state().bodies.first().map(|b| b.name.clone()).unwrap_or_default();
    (s, body)
}

/// #40025: a 100 x 80 plate with flanges on edges that meet at its corners, each set back at both
/// ends, written to STEP and recognized under its own rule (R 4, K 0.44, reliefs T wide and T/2
/// deep): the same sheet comes back. The two bends at a corner were run to where their tangent
/// lines cross, 6 mm set back or not: the 60° and 120° pair lost 180.384 mm³ without a word, the
/// 90° pair was refused ("leaves a recess reaching into a bend"). A bend turning θ starts
/// x = R tan(θ/2) inside the edge and its outer sharp lies s = (R + T) tan(θ/2) before the wall's
/// flat, so a flange w wide and h high takes w x and two reliefs T (x + T/2) from the plate and
/// adds θ/2 ((R + T)² − R²) w of bend and T w (h − s) of wall.
#[test]
fn flanges_set_back_from_a_corner_keep_their_bends_when_recognized() {
    let (t, r): (f64, f64) = (2.0, 4.0);
    let pair = [(0, 30.0, 60.0, 6.0), (1, 25.0, 120.0, 6.0)];
    let square = [(0, 30.0, 90.0, 8.0), (1, 25.0, 90.0, 8.0)];
    let round = [(0, 30.0, 60.0, 8.0), (1, 25.0, 120.0, 8.0), (2, 30.0, 60.0, 8.0), (3, 25.0, 120.0, 8.0)];
    for (n, flanges) in [&pair[..], &square[..], &round[..]].into_iter().enumerate() {
        let mut a = set_back_plate(flanges);
        let (mut want, mut widths) = (t * 100.0 * 80.0, Vec::new());
        for &(side, height, angle, back) in flanges {
            let (turn, tan) = (angle.to_radians(), (angle / 2.0).to_radians().det_tan());
            let w = if side % 2 == 0 { 80.0 } else { 100.0 } - 2.0 * back;
            want -= t * (w * r * tan + 2.0 * t * (r * tan + t / 2.0));
            want += turn / 2.0 * ((r + t) * (r + t) - r * r) * w + t * w * (height - (r + t) * tan);
            widths.push(w);
        }
        widths.sort_by(|x, y| y.total_cmp(x));
        let made = flat(&mut a);
        let (mut s, body) = set_back_import(&mut a, &format!("flanges-{n}"));
        let before = volume(&mut s);
        assert!(rel(before, want) < 1e-9, "{n}: the plate made is {before}, not {want}");
        let out = run(&mut s, "sheet.recognize", json!({"body": body, "rule": "T"}));
        assert!(out["warning"].is_null(), "{n}: {out}");
        assert!(rel(volume(&mut s), want) < 1e-9, "{n}: {} for {want}", volume(&mut s));
        let bends = bend_lengths(&mut s);
        assert!(bends.len() == widths.len() && bends.iter().zip(&widths).all(|(b, w)| (b - w).abs() < 1e-6), "{n}: {bends:?} for {widths:?}");
        let sizes = |f: &Value| -> Vec<f64> {
            let mut v: Vec<f64> = f["flat_size_mm"].as_array().into_iter().flatten().filter_map(Value::as_f64).collect();
            v.sort_by(f64::total_cmp);
            v
        };
        let (was, now) = (sizes(&made), sizes(&flat(&mut s)));
        assert!(was.len() == 3 && was.iter().zip(&now).all(|(x, y)| (x - y).abs() < 1e-5), "{n}: {now:?} for {was:?}");
    }
}

/// #40025: flanges that meet at a corner though one is set back never come back as another body
/// without a word. A 120° wall that runs to the plate's end leans over the plate and stands against
/// the inner face of the 90° wall set back 6 mm beside it: the sheet folds back to that body, no more
/// and no less. Two 90° flanges set back 2 mm, less than the 4 mm a bend starts inside the edge: each
/// bend runs 2 mm past the other's tangent line, one over the other in the flat. The sheet ends both
/// on the lines, 2 · 2 (π / 4) (6² − 4²) = 20 π = 62.832 mm³ less: said, where it was silent.
#[test]
fn flanges_that_meet_though_set_back_come_back_or_are_said() {
    let (mut s, body) = set_back_import(&mut set_back_plate(&[(0, 30.0, 120.0, 0.0), (1, 25.0, 90.0, 6.0)]), "touch");
    let before = volume(&mut s);
    let out = run(&mut s, "sheet.recognize", json!({"body": body, "rule": "T"}));
    assert!(out["warning"].is_null() && rel(volume(&mut s), before) < 1e-9, "{} for {before}: {out}", volume(&mut s));

    let (mut s, body) = set_back_import(&mut set_back_plate(&[(0, 30.0, 90.0, 2.0), (1, 25.0, 90.0, 2.0)]), "overlap");
    let before = volume(&mut s);
    let out = run(&mut s, "sheet.recognize", json!({"body": body, "rule": "T"}));
    let less = before - volume(&mut s);
    assert!((less - 20.0 * std::f64::consts::PI).abs() < 1e-4, "{less}");
    assert!(out["warning"].as_str().is_some_and(|w| w.contains("the sheet has 62.832 mm³ less than the body")), "{out}");
}

/// Cuts a hole of radius `r` through the plate of [`set_back_plate`] at (40, 30), widened towards its
/// upper face by `cones`, each from where the last one ends to the radius `wide`, `deep` mm high, and
/// says what cutting it as wide as it opens all through takes more: π wide² 2 less the bore
/// π r² (2 − the cones' depth) and each frustum π deep (wide² + wide r + r²) / 3.
fn widened_hole(s: &mut Session, body: &str, r: f64, cones: &[(f64, f64)]) -> f64 {
    run(s, "solid.cylinder", json!({"radius": r, "height": 2, "base": [40, 30, -2], "operation": "cut", "targets": [body]}));
    let depth: f64 = cones.iter().map(|c| c.1).sum();
    let (mut from, mut z, mut cut) = (r, -depth, PI * r * r * (2.0 - depth));
    for &(wide, deep) in cones {
        let cone =
            json!({"radius": from, "top_radius": wide, "height": deep, "base": [40, 30, z], "axis": "Z", "operation": "cut", "targets": [body]});
        run(s, "solid.cone", cone);
        cut += PI * deep * (wide * wide + wide * from + from * from) / 3.0;
        (from, z) = (wide, z + deep);
    }
    2.0 * PI * from * from - cut
}

/// Review of #40299: a hole's chamfer (0.3 on a hole of 6) and its countersink (3.4 to 6, 1.3 deep) on
/// the face read stay beside set-back flanges, as they do without (#38751). A hole that widens in two
/// cones (2 to 3 over 1 mm, then to 6 over 0.5) is not kept: cut 6 wide all through it takes
/// π (18 − 0.5 − 4.75 / 3 − 15.75 / 6) = 41.757 mm³ more. It lies far from the flanges' corner: a
/// warning gives the volume, and the flanges, blamed for it when the body was refused, are not named.
/// Beside flanges whose walls touch it is the same.
#[test]
fn a_widened_hole_is_not_put_down_to_set_back_flanges() {
    let holes: [(f64, &[(f64, f64)], Option<&str>); 3] =
        [(3.0, &[(3.3, 0.3)], None), (1.7, &[(3.0, 1.3)], None), (1.0, &[(1.5, 1.0), (3.0, 0.5)], Some("41.757 mm³ less"))];
    for (n, (r, cones, said)) in holes.into_iter().enumerate() {
        for flanges in [[(0, 30.0, 90.0, 8.0), (1, 25.0, 90.0, 8.0)], [(0, 30.0, 120.0, 0.0), (1, 25.0, 90.0, 6.0)]] {
            let (mut s, body) = set_back_import(&mut set_back_plate(&flanges), &format!("wide-{n}"));
            let wider = widened_hole(&mut s, &body, r, cones);
            let before = volume(&mut s);
            let out = run(&mut s, "sheet.recognize", json!({"body": body, "rule": "T"}));
            let (less, lost) = (before - volume(&mut s), if said.is_some() { wider } else { 0.0 });
            assert!((less - lost).abs() < 1e-3, "{n}: {less}, not {lost}");
            match said {
                Some(said) => assert!(out["warning"].as_str().is_some_and(|w| w.contains(said) && !w.contains("flange")), "{n}: {out}"),
                None => assert!(out["warning"].is_null(), "{n}: {out}"),
            }
        }
    }
}

/// Review of #40299: cancelled anywhere in Recognize, also while the sheet is compared with the body and
/// the body is read a second time for that, the command ends with the cancel: never with a warning, nor
/// with the holes cut as wide as their countersinks open. The body stays as it was.
#[test]
fn a_cancelled_recognition_leaves_the_body_as_it_was() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    struct StopAt(usize, AtomicUsize);
    impl solidcraft_kernel::watch::Watch for StopAt {
        fn cancelled(&self) -> bool {
            self.1.fetch_add(1, Ordering::Relaxed) >= self.0
        }
        fn progress(&self, _stage: &'static str, _done: usize, _total: usize) {}
    }
    let flanges = [(0, 30.0, 90.0, 8.0), (1, 25.0, 90.0, 8.0), (3, 30.0, 90.0, 8.0)];
    let mut asked = usize::MAX;
    for part in 0..=4 {
        let (mut s, body) = set_back_import(&mut set_back_plate(&flanges), &format!("cancel-{part}"));
        let bore = json!({"radius": 1.7, "height": 2, "base": [50, 40, -2], "operation": "cut", "targets": [&body]});
        run(&mut s, "solid.cylinder", bore);
        let mut cone = json!({"radius": 1.7, "top_radius": 3, "height": 1.3, "base": [50, 40, -1.3], "axis": "Z", "operation": "cut"});
        cone["targets"] = json!([&body]);
        run(&mut s, "solid.cone", cone);
        let before = volume(&mut s);
        let params = json!({"body": body, "rule": "T", "skip": skipped_side_3()});
        // The first run is never stopped, and counts the questions.
        let watch = std::sync::Arc::new(StopAt(if part == 0 { usize::MAX } else { asked / 6 * part }, AtomicUsize::new(0)));
        let out = solidcraft_kernel::watch::watching(watch.clone(), || s.execute("sheet.recognize", &params));
        if part == 0 {
            out.unwrap();
            asked = watch.1.load(Ordering::Relaxed);
            continue;
        }
        let e = out.unwrap_err().to_string();
        assert!(e.contains("cancel"), "stopped at {part}/6 of {asked}: {e}");
        assert!(s.model.state().surface_sheets.is_empty() && volume(&mut s) == before, "stopped at {part}/6 of {asked}: the body stays");
    }
}

/// Points on the outer faces of the bend and the wall of [`set_back_plate`]'s 90° flange on side 3:
/// the bend's cylinder, 6 mm about (4, -6) in y and z, at 45°, and the wall 2 mm off the plate.
fn skipped_side_3() -> Value {
    let q = 6.0 * (1.0 - SQRT_2 / 2.0);
    json!([[50.0, q - 2.0, -q], [50.0, -2.0, -20.0]])
}

/// Review of #40299: a flange left out (`skip`) beside flanges kept set back is no sign that those
/// meet. Three 90° flanges set back 8 mm, the one on side 3 skipped, were refused "5351.469 mm³
/// less". It is 100 - 16 = 84 mm wide: a bend of (π / 4) (6² − 4²) 84 and a wall of 2 · 84 · (30 − 6),
/// 420 π + 4032 = 5351.469 mm³, and the sheet is the body less just that.
#[test]
fn a_flange_skipped_beside_set_back_ones_is_left_out() {
    let (mut s, body) = set_back_import(&mut set_back_plate(&[(0, 30.0, 90.0, 8.0), (1, 25.0, 90.0, 8.0), (3, 30.0, 90.0, 8.0)]), "skip");
    let before = volume(&mut s);
    let out = run(&mut s, "sheet.recognize", json!({"body": body, "rule": "T", "skip": skipped_side_3()}));
    let less = before - volume(&mut s);
    assert!((less - (420.0 * std::f64::consts::PI + 4032.0)).abs() < 1e-4, "{less}");
    assert!(out["warning"].is_null(), "{out}");
}

/// Review of #40299: a skipped flange hides nothing. Beside the walls of
/// [`flanges_that_meet_though_set_back_come_back_or_are_said`] that touch, it is all that goes, as in
/// [`a_flange_skipped_beside_set_back_ones_is_left_out`]; the bends that overlap are said to lack
/// 20 π = 62.832 mm³, not the skipped flange as well.
#[test]
fn flanges_that_meet_are_said_beside_a_skipped_one() {
    let touching = [(1, 30.0, 120.0, 0.0), (0, 25.0, 90.0, 6.0), (3, 30.0, 90.0, 8.0)];
    let (mut s, body) = set_back_import(&mut set_back_plate(&touching), "touch-skip");
    let before = volume(&mut s);
    let out = run(&mut s, "sheet.recognize", json!({"body": body, "rule": "T", "skip": skipped_side_3()}));
    let less = before - volume(&mut s);
    assert!((less - (420.0 * PI + 4032.0)).abs() < 1e-4 && out["warning"].is_null(), "{less}: {out}");

    let (mut s, body) = set_back_import(&mut set_back_plate(&[(0, 30.0, 90.0, 2.0), (1, 25.0, 90.0, 2.0), (3, 30.0, 90.0, 12.0)]), "overlap-skip");
    let out = run(&mut s, "sheet.recognize", json!({"body": body, "rule": "T", "skip": skipped_side_3()}));
    assert!(out["warning"].as_str().is_some_and(|w| w.contains("62.832 mm³ less than the body")), "{out}");
}

/// Review of #40299: a sharp edge bent at the rule's radius beside flanges kept set back changes
/// the volume by itself. A wall 60 wide with sharp corners stands on side 3 between x 20 and 80:
/// bent, each mm of its corner's 2 · 6 · 2 − 2² = 20 mm² becomes (π / 4) (6² − 4²) = 5 π, and two
/// reliefs 2 wide and 6 + 1 deep are cut from the plate: 60 (20 − 5 π) + 56 = 313.522 mm³. It was
/// refused for them, and `main` built it with the two other bends run to their corner.
#[test]
fn a_sharp_bend_beside_set_back_flanges_is_rounded() {
    let (mut s, body) = set_back_import(&mut set_back_plate(&[(0, 30.0, 60.0, 6.0), (1, 25.0, 120.0, 6.0)]), "sharp");
    let wall = json!({"corner": [20, 0, -30], "length": 60, "width": 2, "height": 30, "operation": "join", "targets": [body]});
    run(&mut s, "solid.box", wall);
    let before = volume(&mut s);
    let out = run(&mut s, "sheet.recognize", json!({"body": body, "rule": "T", "bends": [[50, 0, 0]]}));
    let less = before - volume(&mut s);
    let rounded = 60.0 * (20.0 - 5.0 * std::f64::consts::PI) + 56.0;
    assert!((less - rounded).abs() < 1e-3, "{less}");
    assert!(out["warning"].is_null(), "{out}");

    // Nor does it hide that two other bends overlap: 20 π mm³ less, as without the wall.
    let (mut s, body) = set_back_import(&mut set_back_plate(&[(0, 30.0, 90.0, 2.0), (1, 25.0, 90.0, 2.0)]), "sharp-overlap");
    let wall = json!({"corner": [20, 0, -30], "length": 60, "width": 2, "height": 30, "operation": "join", "targets": [body]});
    run(&mut s, "solid.box", wall);
    let before = volume(&mut s);
    let out = run(&mut s, "sheet.recognize", json!({"body": body, "rule": "T", "bends": [[50, 0, 0]]}));
    let less = before - volume(&mut s);
    assert!((less - (rounded + 20.0 * std::f64::consts::PI)).abs() < 1e-3, "{less}");
    assert!(out["warning"].as_str().is_some_and(|w| w.contains("mm³ less than the body") && w.contains("check its corners")), "{out}");
}

/// Review of #40299: a sharp edge explains only what its own bend reaches, not what the sheet's
/// largest does (a 160° flange's here). A wall 20 wide with sharp corners stands on side 0, 36 mm from
/// the corner at (100, 0), where the two other flanges collide. Bent, it takes 20 (20 − 5 π) + 56 =
/// 141.841 mm³, as above; what else is missing is the corner's, was not said, and is warned of. So it
/// is with the wall cut open.
#[test]
fn a_sharp_edge_explains_only_what_its_own_bend_reaches() {
    let mut rule = set_back_rule();
    rule["corner_relief_shape"] = json!("rectangular");
    let mut a = set_back_plate(&[(3, 20.0, 40.0, 3.0)]);
    run(&mut a, "sheet.manage_rules", rule.clone());
    for (edge, height, angle, start, end) in [([100.0, 40.0, -2.0], 30.0, 90.0, 50.0, 0.0), ([0.0, 40.0, -2.0], 40.0, 160.0, 10.0, 10.0)] {
        let flange = json!({"type": "edge", "edges": [edge], "height": height, "angle": angle, "position": "material_outside",
            "start_setback": start, "end_setback": end});
        run(&mut a, "sheet.flange", flange);
    }
    let mut corner = 0.0;
    for (tag, more) in [("own-bent", json!({"bends": [[100, 46, 0]]})), ("own-open", json!({}))] {
        let (mut s, body) = set_back_import(&mut a, tag);
        run(&mut s, "sheet.manage_rules", rule.clone());
        let wall = json!({"corner": [98, 36, -20], "length": 2, "width": 20, "height": 20, "operation": "join", "targets": [body]});
        run(&mut s, "solid.box", wall);
        let before = volume(&mut s);
        let mut pick = json!({"body": body, "rule": "T"});
        if let Some(bends) = more.get("bends") {
            pick["bends"] = bends.clone();
        }
        let out = run(&mut s, "sheet.recognize", pick);
        if tag == "own-bent" {
            corner = before - volume(&mut s) - (20.0 * (20.0 - 5.0 * PI) + 56.0);
            assert!(corner > 1.0, "{corner}");
        }
        assert!(out["warning"].as_str().is_some_and(|w| w.contains(&format!("has {corner:.3} mm³ less than the body"))), "{out}");
    }
}

/// The same tube with a straight seam and its top cut by a plane tilted 0.00005 rad from square
/// (review of #32848): the cut rim is an ellipse's arc that rises and falls 150 · 0.00005 =
/// 0.0075 mm round the tube, inside the band a coil's seam is taken for a straight line in. A
/// plane cuts it, no swept wall, so it keeps the curve through its points: the flat pattern's
/// top side is not one straight line.
#[test]
fn a_rim_a_slightly_tilted_plane_cuts_in_a_rolled_tube_keeps_its_curve() {
    let tilt = 0.000_05_f64;
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 150, "height": 200}));
    run(&mut s, "solid.cylinder", json!({"radius": 147, "height": 200, "operation": "cut", "targets": ["Body1"]}));
    run(&mut s, "solid.box", json!({"corner": [140, -0.05, -10], "length": 20, "width": 0.1, "height": 300, "operation": "cut"}));
    run(
        &mut s,
        "sketch.create",
        json!({"plane": {"origin": [0, 0, 190], "x_dir": [1, 0, 0], "y_dir": [0, cad_geom::det::DetMath::det_cos(tilt), cad_geom::det::DetMath::det_sin(tilt)]}, "name": "top"}),
    );
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-200, -200], "p1": [200, 200]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "top", "distance": 50, "operation": "cut"}));
    run(&mut s, "sheet.manage_rules", json!({"name": "R3", "thickness": 3, "k_factor": 0.44, "bend_radius": 3}));
    run(&mut s, "sheet.recognize", json!({"body": "Body1", "rule": "R3"}));
    let flat = run(&mut s, "sheet.flat_pattern", json!({"summary": true}));
    let segments: Vec<&Value> =
        flat["outline_shapes"].as_array().into_iter().flatten().flat_map(|o| o["segments"].as_array().into_iter().flatten()).collect();
    // The top side's points: along the tube they rise and fall with the rim, about twice
    // 0.0075 mm at the neutral radius, where one straight line would hold them to nothing.
    let top: Vec<f64> = segments
        .iter()
        .flat_map(|x| x["line"].as_array().into_iter().flatten())
        .filter_map(|p| p[0].as_f64())
        .filter(|along| *along > 100.0)
        .collect();
    let (low, high) = top.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(l, h), x| (l.min(*x), h.max(*x)));
    assert!(segments.len() > 6 && high - low > 0.01 && high - low < 0.02, "{} segments, {low} to {high}", segments.len());
}

/// A rolled tube (R 150 outside, 3 thick, 200 long) with a slanted seam a coil cuts in it
/// (pitch 1500, 0.16 of a turn) unrolls with straight seam edges (#32628): a helix on a cylinder
/// is a straight line unrolled. The coil's walls are helical to 0.01 mm, and a curve through the
/// seam's points gave 18 arcs with radii of 12 to 41 m. Each slanted edge runs round the neutral
/// radius 148.5 as far as its helix turns: 2π · 148.5 / 1500 per mm along the tube.
#[test]
fn a_helical_seam_of_a_rolled_tube_unrolls_to_straight_lines() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 150, "height": 200}));
    run(&mut s, "solid.cylinder", json!({"radius": 147, "height": 200, "operation": "cut", "targets": ["Body1"]}));
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "sk"}));
    run(&mut s, "sketch.line", json!({"points": [[140, -10], [160, -10], [160, -9.9], [140, -9.9]], "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.coil", json!({"sketch": "sk", "pitch": 1500, "revolutions": 0.16, "operation": "cut", "targets": ["Body1"]}));
    run(&mut s, "sheet.manage_rules", json!({"name": "R3", "thickness": 3, "k_factor": 0.44, "bend_radius": 3}));
    run(&mut s, "sheet.recognize", json!({"body": "Body1", "rule": "R3"}));
    let flat = run(&mut s, "sheet.flat_pattern", json!({"summary": true}));
    let segments: Vec<&Value> =
        flat["outline_shapes"].as_array().into_iter().flatten().flat_map(|o| o["segments"].as_array().into_iter().flatten()).collect();
    assert!(segments.len() == 6 && segments.iter().all(|x| x.get("line").is_some()), "{}", flat["outline_shapes"]);
    let at = |x: &Value, end: usize, k: usize| x["line"][end][k].as_f64().unwrap_or(f64::NAN);
    let slanted: Vec<f64> = segments
        .iter()
        .map(|x| ((at(x, 1, 0) - at(x, 0, 0)).abs(), (at(x, 1, 1) - at(x, 0, 1)).abs()))
        .filter(|(along, round)| *along > 1.0 && *round > 1.0)
        .map(|(along, round)| round / along)
        .collect();
    let slope = std::f64::consts::TAU * 148.5 / 1500.0;
    assert!(slanted.len() == 2 && slanted.iter().all(|k| (k - slope).abs() < 1e-3), "{slanted:?} against {slope}");
}

/// A Z of legs 40, 50 and 60 (outer lines), 2 thick, one corner bent R 2 and the other R 6. Drawn
/// as `modelled_l` is, each corner's two arcs about one centre.
fn z_of_two_radii(s: &mut Session) {
    run(s, "sketch.create", json!({"plane": "XY", "name": "TwoRadii"}));
    let k = FRAC_1_SQRT_2;
    let line = |s: &mut Session, a: [f64; 2], b: [f64; 2]| {
        run(s, "sketch.line", json!({"points": [a, b]}));
    };
    let arc = |s: &mut Session, a: [f64; 2], b: [f64; 2], through: [f64; 2]| {
        run(s, "sketch.arc.three_point", json!({"start": a, "end": b, "through": through}));
    };
    // Down x = 0 to the corner at the origin (material toward +x), along y = 0 to the corner at
    // (50, 0), then down x = 50: the first bend's outside, and the second's inside, on y = 0.
    line(s, [0.0, 40.0], [0.0, 4.0]);
    arc(s, [0.0, 4.0], [4.0, 0.0], [4.0 - 4.0 * k, 4.0 - 4.0 * k]);
    line(s, [4.0, 0.0], [44.0, 0.0]);
    arc(s, [44.0, 0.0], [50.0, -6.0], [44.0 + 6.0 * k, -6.0 + 6.0 * k]);
    line(s, [50.0, -6.0], [50.0, -60.0]);
    line(s, [50.0, -60.0], [52.0, -60.0]);
    line(s, [52.0, -60.0], [52.0, -6.0]);
    arc(s, [52.0, -6.0], [44.0, 2.0], [44.0 + 8.0 * k, -6.0 + 8.0 * k]);
    line(s, [44.0, 2.0], [4.0, 2.0]);
    arc(s, [4.0, 2.0], [2.0, 4.0], [4.0 - 2.0 * k, 4.0 - 2.0 * k]);
    line(s, [2.0, 4.0], [2.0, 40.0]);
    line(s, [2.0, 40.0], [0.0, 40.0]);
    run(s, "sketch.finish", json!({}));
    run(s, "solid.extrude", json!({"sketch": "TwoRadii", "distance": 100.0, "operation": "new", "body_name": "Z"}));
}

/// With `keep_radii` each corner of the Z unfolds at the radius it is modelled with: the folded
/// body is the one modelled, nothing is said, and the flat is its straights, 36 + 40 + 54, and its
/// two bends' neutral arcs, (π/2)(2 + 0.44·2) and (π/2)(6 + 0.44·2). Without it the R 6 corner
/// bends at the rule's R 2, as it always has, and a note says so: the straights beside it grow by
/// 6 − 2 each and its arc is (π/2)(2 + 0.44·2).
#[test]
fn keep_radii_unfolds_each_bend_at_its_own_radius() {
    let arc_of = |r: f64| FRAC_PI_2 * (r + 0.44 * 2.0);
    for (keep, want, radii) in [(true, 130.0 + arc_of(2.0) + arc_of(6.0), [2.0, 6.0]), (false, 138.0 + 2.0 * arc_of(2.0), [2.0, 2.0])] {
        let mut s = Session::default();
        rule(&mut s, "R2", 2.0, 0.44, 2.0, 0.5);
        z_of_two_radii(&mut s);
        let before = volume(&mut s);
        let r = run(&mut s, "sheet.recognize", json!({"body": "Z", "rule": "R2", "keep_radii": keep}));
        assert_eq!(r["warning"].is_null(), keep, "{r}");
        assert_eq!((volume(&mut s) - before).abs() < 1e-6 * before, keep, "{} vs {before}", volume(&mut s));
        let (a, b) = flat_size(&mut s);
        assert!((a.max(b) - want).abs() < 1e-6 && (a.min(b) - 100.0).abs() < 1e-6, "{a} x {b}, not {want} x 100");
        let mut got: Vec<f64> = flat(&mut s)["bends"].as_array().into_iter().flatten().filter_map(|b| b["radius"].as_f64()).collect();
        got.sort_by(f64::total_cmp);
        assert!(got.len() == 2 && got.iter().zip(radii).all(|(g, w)| (g - w).abs() < 1e-9), "{got:?}");
    }
    let mut s = Session::default();
    z_of_two_radii(&mut s);
    assert!(s.execute("sheet.recognize", &json!({"body": "Z", "keep_radii": "yes"})).is_err());
}

/// #36249: a 40 x 1 wall with a half-annular hem (R 0.5 to 1.5) and an optional
/// 4 x 1 returning layer. Extrusion is 20 mm; revolution is 90° about z = -6.
fn wall_with_fold(extruded: bool, revolved: bool, hem: bool, returning: bool) -> Session {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Section"}));
    run(&mut s, "sketch.line", json!({"points": [[40, 0], [0, 0]]}));
    if hem {
        run(&mut s, "sketch.arc.three_point", json!({"start": [0, 0], "through": [-0.5, 0.5], "end": [0, 1]}));
        let points = if returning { json!([[0, 1], [4, 1], [4, 2], [0, 2]]) } else { json!([[0, 1], [0, 2]]) };
        run(&mut s, "sketch.line", json!({"points": points}));
        run(&mut s, "sketch.arc.three_point", json!({"start": [0, 2], "through": [-1.5, 0.5], "end": [0, -1]}));
    } else {
        run(&mut s, "sketch.line", json!({"points": [[0, 0], [0, -1]]}));
    }
    run(&mut s, "sketch.line", json!({"points": [[0, -1], [40, -1], [40, 0]]}));
    run(&mut s, "sketch.finish", json!({}));
    if extruded {
        run(&mut s, "solid.extrude", json!({"sketch": "Section", "distance": 20, "direction": "negative", "body_name": "Part"}));
    }
    if revolved {
        let operation = if extruded { "join" } else { "new" };
        run(
            &mut s,
            "solid.revolve",
            json!({"sketch": "Section", "axis": {"origin": [0, 0, -6], "dir": [1, 0, 0]}, "angle": 90,
                   "operation": operation, "body_name": "Part"}),
        );
    }
    s
}

/// The XZ sketch's positive second coordinate points towards -Z. Thus the wall's
/// revolution has radii 6..7, and the return's has radii 4..5. Their volumes are
/// 40*(7²-6²)*π/4 = 130π and 4*(5²-4²)*π/4 = 9π.
/// The half-annular fold has area π*(1.5²-0.5²)/2 = π; its centroid is 5.5 from
/// the axis, so Pappus gives π*5.5*π/2 = 2.75π². The extrusion is (44+π)*20.
/// Total = 880 + 159π + 2.75π² = 1406.655 mm³ (rounded), including the fold.
#[test]
fn a_fold_following_a_bend_refuses_without_changing_the_solid() {
    let pi = std::f64::consts::PI;
    for (extruded, returning) in [(true, true), (false, true), (true, false)] {
        let mut s = wall_with_fold(extruded, true, true, returning);
        let return_area = if returning { 4.0 } else { 0.0 };
        let straight = if extruded { (40.0 + return_area + pi) * 20.0 } else { 0.0 };
        let expected = straight + 130.0 * pi + return_area * 9.0 * pi / 4.0 + 2.75 * pi * pi;
        assert!((volume(&mut s) - expected).abs() < 1e-5, "{extruded}/{returning}: {} vs {expected}", volume(&mut s));
        let features = s.doc.features.len();
        // Both the active rule and a new rule measured from the body must refuse.
        for params in [json!({"body": "Part"}), json!({"body": "Part", "new_rule": "Read"})] {
            let error = s.execute("sheet.recognize", &params).unwrap_err().to_string();
            assert!(error.contains("a hem or fold follows a bend at face `"), "{error}");
            assert!(error.contains("at (") && error.contains("cannot be unfolded"), "{error}");
            assert!(error.contains("Pick this face in Skip Faces to leave it out."), "one face, its two sides named once: {error}");
            assert!((volume(&mut s) - expected).abs() < 1e-5, "{error}");
            assert_eq!(s.doc.features.len(), features);
            assert!(s.doc.sheet.rules.is_empty(), "no rule created on refusal");
            assert!(s.model.state().surface_sheets.is_empty(), "no sheet created on refusal");
        }
    }
}

/// Without the hem: 40*20 + 130π = 1208.407 mm³. Without the bend:
/// (40+4+π)*20 = 942.832 mm³. Both are developable and keep all their material.
#[test]
fn a_bend_without_a_hem_and_a_flat_hem_still_recognize() {
    let pi = std::f64::consts::PI;
    for (revolved, hem, expected) in [(true, false, 800.0 + 130.0 * pi), (false, true, (44.0 + pi) * 20.0)] {
        let mut s = wall_with_fold(true, revolved, hem, true);
        assert!((volume(&mut s) - expected).abs() < 1e-5);
        run(&mut s, "sheet.recognize", json!({"body": "Part", "new_rule": "Read"}));
        assert_eq!(s.model.state().surface_sheets.len(), 1);
        let saved = solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap();
        assert!(saved.features.iter().any(|f| matches!(f.kind, FeatureKind::SheetRecognize { .. }) && f.require_sheet_faces));
        assert!((volume(&mut s) - expected).abs() < 1e-5, "{} vs {expected}", volume(&mut s));
    }
}

/// A disc of radius 20, 2 thick, its top edge rounded to radius 1. The round is a torus the top
/// face runs on into, but no wall 2 thick: 2 into the material from inside it lies no face. It is
/// an edge of the plate, not a fold, so the disc is still recognised, from its larger face, the
/// bottom: volume pi * 20^2 * 2 = 800 pi.
#[test]
fn a_disc_with_a_rounded_edge_still_recognizes() {
    let mut s = Session::default();
    rule(&mut s, "Two", 2.0, 0.44, 2.0, 0.5);
    run(&mut s, "solid.cylinder", json!({"radius": 20, "height": 2, "body_name": "Disc"}));
    run(&mut s, "solid.fillet", json!({"edges": [[20, 0, 2]], "radius": 1, "body": "Disc"}));
    run(&mut s, "sheet.recognize", json!({"body": "Disc", "rule": "Two"}));
    assert_eq!(s.model.state().surface_sheets.len(), 1);
    assert!((volume(&mut s) - 800.0 * std::f64::consts::PI).abs() < 1e-3, "{}", volume(&mut s));
}

/// A loft with planar sides is still a sheet: the parallel faces y = 0 and y = 1
/// enclose a trapezium of height 20 and widths 40 and 20. Volume = (40+20)/2*20*1.
#[test]
fn a_lofted_transition_with_planar_sides_still_recognizes() {
    let mut s = Session::default();
    for (name, z, left, right) in [("Wide", 0, 0, 40), ("Narrow", 20, 10, 30)] {
        run(&mut s, "sketch.create", json!({"plane": "XY", "offset": z, "name": name}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [left, 0], "p1": [right, 1]}));
        run(&mut s, "sketch.finish", json!({}));
    }
    run(&mut s, "solid.loft", json!({"sections": [{"sketch": "Wide"}, {"sketch": "Narrow"}], "body_name": "Transition"}));
    assert!((volume(&mut s) - 600.0).abs() < 1e-5);
    run(&mut s, "sheet.recognize", json!({"body": "Transition", "new_rule": "Read"}));
    assert_eq!(s.model.state().surface_sheets.len(), 1);
    assert!((volume(&mut s) - 600.0).abs() < 1e-5);
}

/// The released 0.69.0 saved the recognised part without the toroidal fold. Opening and
/// rebuilding must keep that result, while saying where its material is missing.
#[test]
fn a_sheet_recognition_saved_by_0_69_0_rebuilds_with_missing_material_warning() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/sheet-recognize-hem-on-bend-0.69.0.sc");
    let expected = 880.0 + 159.0 * std::f64::consts::PI;
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    assert!((volume(&mut opened) - expected).abs() < 1e-5);
    let said = opened.settle_recheck(true).join(" ");
    assert!(!said.contains("came out differently"), "{said}");
    assert!((volume(&mut opened) - expected).abs() < 1e-5);
    assert!(opened.model.results.iter().all(|r| r.error.is_none()));
    assert!(opened.model.results.iter().filter_map(|r| r.warning.as_deref()).any(|w| w.contains("Material is missing")));
    // A fresh evaluation proves this is the rebuilt result, rather than the saved display.
    let mut rebuilt = Session::new(solidcraft_doc::Document::clone(&opened.doc));
    assert!((volume(&mut rebuilt) - expected).abs() < 1e-5);
    assert!(rebuilt.model.results.iter().all(|r| r.error.is_none()));
    let warning = rebuilt.model.results.iter().filter_map(|r| r.warning.as_deref()).collect::<Vec<_>>().join(" ");
    assert!(warning.contains("Material is missing") && warning.contains("at face `") && warning.contains("at ("), "{warning}");
    assert!(warning.contains("torus") && warning.contains("cannot be unfolded"), "{warning}");
    let feature = rebuilt.doc.features.iter().find(|f| matches!(f.kind, FeatureKind::SheetRecognize { .. })).unwrap();
    assert!(!feature.require_sheet_faces);
    let id = feature.id;
    // An unrelated edit keeps the compatibility marker; changing the recognition opts in.
    run(&mut rebuilt, "timeline.edit", json!({"feature": id, "set": {}}));
    assert!(!rebuilt.doc.feature(id).unwrap().require_sheet_faces);
    // So does sending its own definition back, as its window does on OK with nothing changed.
    let FeatureKind::SheetRecognize { body, .. } = &rebuilt.doc.feature(id).unwrap().kind else { panic!("not the recognition") };
    let own = json!({"feature": id, "command": "sheet.recognize", "params": {"body": body.0.clone(), "rule": "T1"}});
    run(&mut rebuilt, "timeline.redefine", own);
    assert!(!rebuilt.doc.feature(id).unwrap().require_sheet_faces);
    assert!((volume(&mut rebuilt) - expected).abs() < 1e-5);
    run(&mut rebuilt, "sheet.manage_rules", json!({"name": "Other", "thickness": "1 mm", "bend_radius": "1 mm"}));
    for (command, params) in [
        ("timeline.edit", json!({"feature": id, "set": {"rule": "Other"}})),
        ("timeline.redefine", json!({"feature": id, "command": "sheet.recognize", "params": {"body": "Part", "rule": "Other"}})),
    ] {
        let error = rebuilt.execute(command, &params).unwrap_err().to_string();
        assert!(error.contains("cannot be unfolded"), "{command}: {error}");
        let location = error.split_once("at face `").unwrap().1.split_once(". This torus").unwrap().0;
        assert!(warning.contains(location), "same face and point: {error}; {warning}");
        assert!((volume(&mut rebuilt) - expected).abs() < 1e-5);
        assert!(!rebuilt.doc.feature(id).unwrap().require_sheet_faces);
    }
}

/// Skip deliberately removes a flange. This sharp L has a 60 by 100 base, 2 thick,
/// and a 40 high flange. Recognising only the base was supported before face accounting.
#[test]
fn sheet_recognition_can_still_skip_a_flange() {
    for new_rule in [false, true] {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "L"}));
        run(&mut s, "sketch.line", json!({"points": [[0, 40], [0, 0], [60, 0], [60, 2], [2, 2], [2, 40]], "closed": true}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "L", "distance": 100, "body_name": "L"}));
        rule(&mut s, "Two", 2.0, 0.44, 2.0, 0.5);
        let mut params = json!({"body": "L", "face": [30, 0, 50], "skip": [[0, 20, 50]]});
        if new_rule {
            params["new_rule"] = json!("Read");
        }
        run(&mut s, "sheet.recognize", params);
        assert_eq!(s.model.state().surface_sheets.len(), 1);
        assert!(s.model.results.iter().all(|r| r.error.is_none()));
        assert!(same_size(flat_size(&mut s), (60.0, 100.0), 1e-6), "{:?}", flat_size(&mut s));
    }
}

/// The way out the refusal names: with the outer side of the fold on the bend skipped, the rest of
/// the part is the sheet, 880 + 159π = 1379.513 mm³ (see the test of the refusal, less the fold's
/// 2.75π²). Asking only how thick the body is makes no sheet, and is answered as before.
#[test]
fn the_fold_a_refusal_names_can_be_skipped_and_the_thickness_still_read() {
    let mut s = wall_with_fold(true, true, true, true);
    assert_eq!(run(&mut s, "sheet.measure_body", json!({"body": "Part"}))["thickness_mm"].as_f64(), Some(1.0));
    // On the outer side of the fold, half way round the bend: 1.5 out from the middle of the
    // section, which turns 5.5 from the axis.
    let turned = 5.5 * FRAC_1_SQRT_2;
    run(&mut s, "sheet.recognize", json!({"body": "Part", "new_rule": "Read", "skip": [[-1.5, turned, turned - 6.0]]}));
    assert_eq!(s.model.state().surface_sheets.len(), 1);
    let expected = 880.0 + 159.0 * std::f64::consts::PI;
    assert!((volume(&mut s) - expected).abs() < 1e-5, "{} vs {expected}", volume(&mut s));
}

/// A 60 x 40 x 20 box 2 thick, open at the top, its upright edges and the edges round its floor
/// rounded R 5 outside, and the upright rounds cut away above Z 5. Its four corners stay: each an
/// eighth of a ball between R 3 and R 5, which can't be laid flat. All four are named at once, and
/// with all four skipped the rest is the sheet.
///
/// The floor is 50 x 30 x 2, the walls above the bends 15 x 2 on a length of 2 (50 + 30), and the
/// bends π/4 (5² - 3²) on the same length: 3000 + 4800 + 640π. The corners are 4 · π/6 (5³ - 3³).
#[test]
fn a_drawn_box_names_all_its_corners_at_once() {
    let mut s = Session::default();
    rule(&mut s, "Two", 2.0, 0.44, 3.0, 0.5);
    run(&mut s, "solid.box", json!({"length": 60, "width": 40, "height": 20, "body_name": "Box"}));
    run(&mut s, "solid.fillet", json!({"edges": [[0, 0, 10], [60, 0, 10], [0, 40, 10], [60, 40, 10]], "radius": 5, "body": "Box"}));
    run(&mut s, "solid.fillet", json!({"edges": [[30, 0, 0]], "radius": 5, "body": "Box"}));
    run(&mut s, "solid.shell", json!({"faces": [[30, 20, 20]], "thickness": 2}));
    for corner in [[-1, -1, 5], [55, -1, 5], [-1, 35, 5], [55, 35, 5]] {
        run(&mut s, "solid.box", json!({"corner": corner, "length": 6, "width": 6, "height": 20, "operation": "cut"}));
    }
    let pi = std::f64::consts::PI;
    let sheet = 7800.0 + 640.0 * pi;
    let whole = sheet + 4.0 * pi / 6.0 * 98.0;
    assert!((volume(&mut s) - whole).abs() < 1e-5, "{} vs {whole}", volume(&mut s));
    assert_eq!(run(&mut s, "sheet.measure_body", json!({"body": "Box"}))["thickness_mm"].as_f64(), Some(2.0));

    // The middle of each corner's outer side.
    let q = 5.0 - 5.0 / 3.0_f64.sqrt();
    let corners = [[q, q, q], [60.0 - q, q, q], [q, 40.0 - q, q], [60.0 - q, 40.0 - q, q]];
    // With one of them skipped the other three are named.
    for (skip, others) in [(&corners[..0], 3), (&corners[..1], 2)] {
        let error = s.execute("sheet.recognize", &json!({"body": "Box", "rule": "Two", "skip": skip})).unwrap_err().to_string();
        let (first, rest) = error.split_once(" The same goes for: ").unwrap_or_else(|| panic!("{error}"));
        assert!(first.contains("Cannot recognise sheet metal: a hem or fold follows a bend at face `"), "{error}");
        assert_eq!(rest.matches("` (").count(), others, "{error}");
        assert!(rest.ends_with("Pick all of these faces in Skip Faces to leave them out."), "{error}");
        assert!((volume(&mut s) - whole).abs() < 1e-5, "{}", volume(&mut s));
    }
    run(&mut s, "sheet.recognize", json!({"body": "Box", "rule": "Two", "skip": corners}));
    assert_eq!(s.model.state().surface_sheets.len(), 1);
    assert!((volume(&mut s) - sheet).abs() < 1e-5, "{} vs {sheet}", volume(&mut s));
}

/// An L of walls `a` and `b` long and `t` thick round a bend of inside radius `r`, 100 long, its
/// first wall's outside on y = 0 and its coordinates rounded to `decimals`. Each arc goes through its
/// middle, moved `off` out from the bend's axis.
fn rounded_l(s: &mut Session, [t, r, a, b]: [f64; 4], decimals: i32, off: f64) {
    let ten = 10f64.det_powi(decimals);
    let at = |x: f64, y: f64| [(x * ten).round() / ten, (y * ten).round() / ten];
    let (o, w) = (r + t, a + r + t);
    let mid = |radius: f64| at(a + (radius + off) * FRAC_1_SQRT_2, o - (radius + off) * FRAC_1_SQRT_2);
    run(s, "sketch.create", json!({"plane": "XY", "name": "L"}));
    run(s, "sketch.line", json!({"points": [at(0.0, t), at(0.0, 0.0), at(a, 0.0)]}));
    run(s, "sketch.arc.three_point", json!({"start": at(a, 0.0), "through": mid(o), "end": at(w, o)}));
    run(s, "sketch.line", json!({"points": [at(w, o), at(w, o + b), at(w - t, o + b), at(w - t, o)]}));
    run(s, "sketch.arc.three_point", json!({"start": at(w - t, o), "through": mid(r), "end": at(a, t)}));
    run(s, "sketch.line", json!({"points": [at(a, t), at(0.0, t)]}));
    run(s, "sketch.finish", json!({}));
    run(s, "solid.extrude", json!({"sketch": "L", "distance": 100, "body_name": "L"}));
}

/// #40049: a wide round (R 5 thicknesses and more) drawn with coordinates rounded to 3 or 4
/// decimals meets its walls a hair off smoothly. The sheet lost the round and a wall without a word;
/// it is the whole L, as from 9 decimals: (a + b)t + π/4((r + t)² - r²) by 100, laid flat a + b +
/// π/2(r + t/2) by 100, both walls where they were drawn.
///
/// The arc's middle is at most 0.0005·√2 off along the diagonal, so its radius is at most that over
/// 1 - cos 45° off, 0.0025 mm: 0.0025·(π/2)·t·100 < 0.8 mm³ and 0.004 mm of the flat, for t = 2.
#[test]
fn a_wide_round_drawn_with_rounded_coordinates_keeps_both_its_walls() {
    for l @ [t, r, a, b] in [[1.5, 12.0, 29.0, 70.0], [1.0, 12.0, 30.0, 40.0], [1.5, 10.0, 25.0, 60.0], [2.0, 14.0, 35.0, 50.0]] {
        let solid = ((a + b) * t + std::f64::consts::FRAC_PI_4 * ((r + t) * (r + t) - r * r)) * 100.0;
        let across = a + b + FRAC_PI_2 * (r + t / 2.0);
        for decimals in [3, 4, 9] {
            let mut s = Session::default();
            rule(&mut s, "T", t, 0.44, r, 0.5);
            rounded_l(&mut s, l, decimals, 0.0);
            run(&mut s, "sheet.recognize", json!({"body": "L", "rule": "T"}));
            assert!((volume(&mut s) - solid).abs() < 0.8, "{l:?}, {decimals} decimals: {} vs {solid}", volume(&mut s));
            assert!(same_size(flat_size(&mut s), (across, 100.0), 0.004), "{l:?}, {decimals} decimals: {:?} vs {across}", flat_size(&mut s));
            // Two walls and the round, each with two sides, and the rims of the one outline.
            assert_eq!(run(&mut s, "inspect.measure", json!({}))["bodies"][0]["kernel"]["shells"], json!(1), "{l:?}, {decimals} decimals");
            let (lo, hi) = bbox(&mut s);
            let ends = [lo[0], lo[1], hi[0] - (a + r + t), hi[1] - (r + t + b)];
            assert!(ends.iter().all(|d| d.abs() < 0.01), "{l:?}, {decimals} decimals: {lo:?} {hi:?}");
        }
    }
}

/// #40049: a wide round that misses its walls by more than a hair (its arcs' middles 0.1 mm out,
/// more than a degree at the walls) is refused, says where, and leaves the body as it was.
#[test]
fn a_wide_round_that_only_nearly_runs_into_its_walls_is_refused() {
    let mut s = Session::default();
    rule(&mut s, "T", 1.5, 0.44, 12.0, 0.5);
    rounded_l(&mut s, [1.5, 12.0, 29.0, 70.0], 9, 0.1);
    let before = volume(&mut s);
    let e = s.execute("sheet.recognize", &json!({"body": "L", "rule": "T"})).unwrap_err().to_string();
    assert!(e.contains("the bend's round meets the face beside it at") && e.contains("not smoothly"), "{e}");
    assert_eq!(volume(&mut s), before);
    assert!(s.model.state().surface_sheets.is_empty(), "no sheet created on refusal");
}
