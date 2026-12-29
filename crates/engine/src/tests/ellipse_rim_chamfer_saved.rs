use solidcraft_math::det::DetMath;

use super::*;

/// solidcraft#39078: `ellipse-plate-chamfer-0.71.0.sc`, saved by SolidCraft 0.71.0, is a flat sheet
/// cut by an ellipse, half axes 17 and 11.201, thickened by 2.152, its rim chamfered 0.4 all round.
/// Between 0.71.0 and its next version the chamfer was refused. At `s` in from the rim the section
/// of a plate of perimeter `P` is `A - P s + pi s^2`, so the chamfer takes `P c^2 / 2 - pi c^3 / 3`.
/// The design opens and rebuilds as saved, and the chamfer follows a thicker plate.
#[test]
fn a_chamfer_round_an_ellipse_cut_plate_rebuilds_as_0_71_0_saved_it() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/ellipse-plate-chamfer-0.71.0.sc");
    let (a, b, c) = (17.0_f64, 11.201_f64, 0.4_f64);
    let steps = 20_000;
    let turn = 2.0 * PI / f64::from(steps);
    let around = |t: f64| (a * a * t.det_sin() * t.det_sin() + b * b * t.det_cos() * t.det_cos()).sqrt() * turn;
    let perimeter: f64 = (0..steps).map(|i| around(turn * (f64::from(i) + 0.5))).sum();
    let plate = |thick: f64| PI * a * b * thick - (perimeter * c * c / 2.0 - PI * c * c * c / 3.0);
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    assert!(rel(volume(&mut s), plate(2.152)) < 1e-7, "shown as saved");
    let said = s.settle_recheck(true);
    assert!(said.is_empty() && !s.is_dirty(), "the same body: {said:?}");
    assert!(rel(volume(&mut s), plate(2.152)) < 1e-7, "rebuilt");
    run(&mut s, "parameters.change", json!({"name": "T", "expression": "3 mm"}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let thicker = volume(&mut s);
    assert!(rel(thicker, plate(3.0)) < 1e-7, "{thicker} against {}", plate(3.0));
}

/// The volume of the plate an ellipse of half axes 12 and 4 cuts, `thick` thick, with a round of
/// radius `r` along one rim. At `s` in from the rim the section of a plate of area `A` and perimeter
/// `P` is `A - P s + pi s^2`, up to the rim's tightest bend, 4^2 / 12 = 1.33. A round's section stands
/// `s = r - sqrt(r^2 - z^2)` in, whose integral over its height is `(1 - pi / 4) r^2` and whose
/// square's is `(5 / 3 - pi / 2) r^3`.
fn rounded_ellipse_plate(thick: f64, r: f64) -> f64 {
    let (a, b) = (12.0_f64, 4.0_f64);
    let steps = 20_000;
    let turn = 2.0 * PI / f64::from(steps);
    let around = |t: f64| (a * a * t.det_sin() * t.det_sin() + b * b * t.det_cos() * t.det_cos()).sqrt() * turn;
    let perimeter: f64 = (0..steps).map(|i| around(turn * (f64::from(i) + 0.5))).sum();
    PI * a * b * thick - perimeter * (1.0 - PI / 4.0) * r * r + PI * (5.0 / 3.0 - PI / 2.0) * r * r * r
}

/// #39533: a flat sheet cut by an ellipse, thickened, with a round all along one rim. The wall was
/// ruled between two fits of the ellipse with joints at slightly different places, which the ruling
/// moved onto each other, so the wall was creased along them and the round's definition covered a
/// strip at each crease twice: the 1 mm round measured 742.8152 mm3, not 742.8109 (5.8e-6 of it),
/// and the 0.5 mm one was 4.6e-7 off. The straight wall of #38786 mended it.
#[test]
fn a_round_along_an_ellipse_cut_plate_takes_off_what_it_should() {
    for r in [0.5, 1.0] {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "YZ", "name": "Q"}));
        run(&mut s, "sketch.line", json!({"points": [[-14, 0], [14, 0]]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "surface.extrude", json!({"sketch": "Q", "curves": ["l1"], "distance": 44, "body_name": "B"}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "K"}));
        run(&mut s, "sketch.ellipse", json!({"center": [22, 0], "major": [34, 0], "minor_radius": 4}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "surface.trim", json!({"body": "B", "curves": {"sketch": "K"}, "keep": [22, 0, 0], "name": "Cut"}));
        run(&mut s, "surface.thicken", json!({"bodies": ["B"], "thickness": 5, "body_name": "P"}));
        let plate = volume(&mut s);
        assert!(rel(plate, rounded_ellipse_plate(5.0, 0.0)) < 2e-7, "{plate}");
        run(&mut s, "solid.fillet", json!({"edges": [[14.93798659293585, -3.2339856152783604, 0]], "radius": r, "body": "P"}));
        let rounded = volume(&mut s);
        assert!(rel(rounded, rounded_ellipse_plate(5.0, r)) < 2e-7, "radius {r}: {rounded}");
    }
}

/// #39533: `ellipse-plate-round-0.71.0.sc`, saved by SolidCraft 0.71.0, is the plate of
/// [`a_round_along_an_ellipse_cut_plate_takes_off_what_it_should`] with its 1 mm round. It opens as
/// saved and rebuilds as the same faces and edges, both with the right volume.
///
/// Test change: main holds the saved body to 742.8152, what 0.71.0 measured, 5.8e-6 too large
/// because its measure counted a strip at each crease of the wall twice (the comment above). Here it
/// is held to the volume worked out from the sizes, 742.810899, as the rebuilt one is.
#[test]
fn a_round_along_an_ellipse_cut_plate_saved_by_0_71_0_rebuilds_with_the_right_volume() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/ellipse-plate-round-0.71.0.sc");
    let right = rounded_ellipse_plate(5.0, 1.0);
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let counts = |s: &mut Session| {
        let total = run(s, "inspect.measure", json!({}))["total"].clone();
        ["faces", "edges", "vertices"].map(|what| total[what].as_u64().unwrap())
    };
    let (saved, parts) = (volume(&mut s), counts(&mut s));
    assert!(rel(saved, right) < 2e-7, "shown as saved: {saved} against {right}");
    let said = s.settle_recheck(true);
    assert!(said.is_empty() && !s.is_dirty(), "the same body within its tolerance: {said:?}");
    let rebuilt = volume(&mut s);
    assert!(rel(rebuilt, right) < 2e-7, "{rebuilt} against {right}");
    assert_eq!(counts(&mut s), parts, "the faces, edges and vertices it was saved with");
}

/// #39533: a thickened plate whose corner arcs run through points given to four decimals takes a
/// round of 0.3769 along its whole rim. Two of its arcs turn a little over 90 degrees and so are two
/// spans: a mending of #39533 that moved every spline rim straight across, arcs too, lost the round at
/// the end of one of them. The straight wall of #38786 leaves arcs alone. On an outline of area `A` and
/// length `L` that turns once and smoothly the round takes `(1 - pi / 4) r^2 L - 2 pi (5 / 6 - pi / 4) r^3`.
#[test]
fn a_round_along_a_plate_with_arcs_given_to_four_decimals_takes_off_what_it_should() {
    // each arc's start, middle and end, counter-clockwise round the plate
    let arcs: [[[f64; 2]; 3]; 4] = [
        [[42.446, 0.0], [44.266, 0.7538], [45.0198, 2.5738]],
        [[45.0198, 12.2317], [44.266, 14.0516], [42.446, 14.8055]],
        [[0.0, 14.8055], [-1.82, 14.0516], [-2.5738, 12.2317]],
        [[-2.5738, 2.5738], [-1.82, 0.7538], [0.0, 0.0]],
    ];
    let (thick, r) = (4.615, 0.3769);
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "K"}));
    let mut picks = Vec::new();
    let mut from = arcs[3][2];
    for [a, m, b] in arcs {
        run(&mut s, "sketch.line", json!({"points": [from, a]}));
        run(&mut s, "sketch.arc.three_point", json!({"start": a, "through": m, "end": b}));
        picks.push([(from[0] + a[0]) / 2.0, (from[1] + a[1]) / 2.0, thick]);
        picks.push([m[0], m[1], thick]);
        from = b;
    }
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.patch", json!({"sketch": "K", "body_name": "S"}));
    run(&mut s, "surface.thicken", json!({"bodies": ["S"], "thickness": thick, "body_name": "P"}));
    // A * thick and L worked out from the arcs' circles
    let (plate, length) = (3225.7046774, 120.3796005);
    let made = volume(&mut s);
    assert!(rel(made, plate) < 1e-8, "{made} against {plate}");
    run(&mut s, "solid.fillet", json!({"edges": picks, "radius": r, "body": "P"}));
    let rounded = volume(&mut s);
    let want = plate - (1.0 - PI / 4.0) * r * r * length + 2.0 * PI * (5.0 / 6.0 - PI / 4.0) * r * r * r;
    assert!(rel(rounded, want) < 1e-8, "{rounded} against {want}");
}
