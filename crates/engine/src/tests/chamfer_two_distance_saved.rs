use super::*;

/// The design of `chamfer-two-distance-inclined-hole-0.67.0.sc`: a 40 x 40 x 10 plate cut by a
/// hole of radius 5 leaning 30 degrees, its closed rim on the top chamfered 1 on the top (the
/// face facing up) and 0.8 on the hole's wall. The rim's wedge runs from 60 to 120 degrees.
fn inclined_hole_chamfered(s: &mut Session) {
    let (sn, cs) = (0.5_f64, 3f64.sqrt() / 2.0);
    run(s, "solid.box", json!({"corner": [-20, -20, -10], "length": 40, "width": 40, "height": 10}));
    run(s, "solid.cylinder", json!({"base": [-15.0 * sn, 0, -15.0 * cs], "axis": [sn, 0, cs], "radius": 5, "height": 30, "operation": "cut"}));
    run(s, "solid.chamfer", json!({"edges": [[0, 5.0, 0]], "distance": 1, "distance2": 0.8}));
}

/// T-7073: SolidCraft 0.67.0 saved `chamfer-two-distance-inclined-hole-0.67.0.sc` from the design
/// above, when a chamfer by two distances on a closed rim kept one pair of offsets taken at one
/// wedge (the plate's volume then was 15087.72649724808 mm3). This build holds both setbacks at
/// every station (the blend family's pending result version,
/// `blend-two-distance-chamfer-stationwise.txt`), so the saved chamfer is
/// not this build's result: opened, it is shown as saved, the rebuild says the plate came out
/// differently and keeps it, and Undo shows it rebuilt, as the design built fresh here.
#[test]
fn a_two_distance_rim_chamfer_saved_by_0_67_0_says_it_came_out_differently() {
    let saved_volume = 15087.72649724808;
    let mut fresh = Session::default();
    inclined_hole_chamfered(&mut fresh);
    let now = volume(&mut fresh);
    assert!((now - saved_volume).abs() > 1e-4, "held at every station, the chamfer differs: {now} vs {saved_volume}");

    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/chamfer-two-distance-inclined-hole-0.67.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    assert!((volume(&mut opened) - saved_volume).abs() < 1e-6, "shown as 0.67.0 saved it at first");
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said}");
    assert!((volume(&mut opened) - saved_volume).abs() < 1e-6, "kept as saved");
    run(&mut opened, "edit.undo", json!({}));
    assert!((volume(&mut opened) - now).abs() < 1e-6, "rebuilt as built here: {} vs {now}", volume(&mut opened));
}

/// #37260: `chamfer-rim-on-cylinder-and-cone-0.69.0.sc`, saved by SolidCraft 0.69.0, is a
/// cylinder of radius 5 and height 6 under a cone falling from 5 to 2.5 over 4 (625 pi / 3),
/// the rim between them, two arcs, chamfered 0.25 up the cone and 0.00125 down the cylinder.
/// 0.69.0 cut 4.19 times too much, and saved 654.4876648034586 mm3.
///
/// With `L = sqrt(22.25)` the chamfer takes the triangle (5, 6), (5, 5.99875),
/// (5 - 0.625 / L, 6 + 1 / L) of radius and height turned about the axis: its area is
/// 1.25 * 0.25 * 0.00125 / L and its centre's radius 5 - 0.625 / (3 L), which leaves
/// 654.4958908 mm3. The design opens as saved, the note says Body1 came out differently, and
/// Undo shows the right chamfer.
#[test]
fn a_short_setback_on_a_cylinder_and_cone_rim_saved_by_0_69_0_says_it_came_out_differently() {
    let l = 22.25_f64.sqrt();
    let taken = 2.0 * std::f64::consts::PI * (5.0 - 0.625 / (3.0 * l)) * (1.25 * 0.25 * 0.00125 / l);
    let rebuilt = 625.0 * std::f64::consts::PI / 3.0 - taken;
    let saved = 654.4876648034586;

    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/chamfer-rim-on-cylinder-and-cone-0.69.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    assert!((volume(&mut opened) - saved).abs() < 1e-6, "shown as 0.69.0 saved it at first");
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("Body1 came out differently"), "{said}");
    assert!((volume(&mut opened) - saved).abs() < 1e-6, "kept as saved");
    run(&mut opened, "edit.undo", json!({}));
    assert!(opened.model.results.iter().all(|r| r.error.is_none()), "{:?}", opened.model.results);
    assert!((volume(&mut opened) - rebuilt).abs() < 1e-5, "rebuilt: {} vs {rebuilt}", volume(&mut opened));
}

/// #37260: `chamfer-small-angle-on-cone-0.69.0.sc`, saved by SolidCraft 0.69.0, is a frustum of
/// radius 6 falling to 3 over 4 up (84 pi), its top rim chamfered 1 along the top at 0.1 degrees.
/// 0.69.0 cut too far down the cone, and saved 263.8586330721433 mm3.
///
/// The faces meet at `w` with `cos w = -0.6`, `sin w = 0.8`, so the other setback is
/// `t = sin a / sin(w + a) = sin a / (0.8 cos a - 0.6 sin a)`. The chamfer takes the triangle
/// (3, 4), (2, 4), (3 + 0.6 t, 4 - 0.8 t) of radius and height turned about the axis: its area is
/// 0.4 t and its centre's radius (8 + 0.6 t) / 3, which leaves 263.8791397 mm3. The design opens
/// as saved, the note says P came out differently, and Undo shows the right chamfer.
#[test]
fn a_small_angle_chamfer_on_a_cone_saved_by_0_69_0_says_it_came_out_differently() {
    let a = 0.1_f64.to_radians();
    let (sin, cos) = (cad_geom::det::sin(a), cad_geom::det::cos(a));
    let t = sin / (0.8 * cos - 0.6 * sin);
    let rebuilt = 84.0 * std::f64::consts::PI - 2.0 * std::f64::consts::PI * (8.0 + 0.6 * t) / 3.0 * 0.4 * t;
    let saved = 263.8586330721433;

    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/chamfer-small-angle-on-cone-0.69.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    assert!((volume(&mut opened) - saved).abs() < 1e-6, "shown as 0.69.0 saved it at first");
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("P came out differently"), "{said}");
    assert!((volume(&mut opened) - saved).abs() < 1e-6, "kept as saved");
    run(&mut opened, "edit.undo", json!({}));
    assert!(opened.model.results.iter().all(|r| r.error.is_none()), "{:?}", opened.model.results);
    assert!((volume(&mut opened) - rebuilt).abs() < 1e-5, "rebuilt: {} vs {rebuilt}", volume(&mut opened));
}

/// #38176: `chamfer-half-cone-flat-0.69.0.sc`, saved by SolidCraft 0.69.0, is a cone from radius 12
/// to 11.9 over 30 cut in half through its axis, one long edge chamfered 1. 0.69.0 read the cone
/// as a straight face and took 17.392 off, which left 6712.056591463746 mm3.
///
/// The half cone is `pi 30 (12^2 + 12 * 11.9 + 11.9^2) / 6`. Square to the edge the cone is a circle
/// of radius `rho = 11.95` at the edge's middle, to 1e-5 of the section. The chamfer's foot on it is
/// the chord 1 from the edge, a turn `a = 2 asin(1 / (2 rho))`, so it takes the triangle of the edge
/// and the two feet, `sin(a) rho / 2`, and the circle's segment, `rho^2 (a - sin a) / 2`, along the
/// edge's 30. (Along the edge, radius 12 to 11.9, that changes by 1e-5 of itself about its middle.)
#[test]
fn a_chamfer_between_a_cone_and_a_flat_saved_by_0_69_0_says_it_came_out_differently() {
    let rho = 11.95_f64;
    let a = 2.0 * cad_geom::det::asin(0.5 / rho);
    let sin = cad_geom::det::sin(a);
    let taken = 30.0 * (0.5 * rho * sin + 0.5 * rho * rho * (a - sin));
    let rebuilt = std::f64::consts::PI * 5.0 * (144.0 + 12.0 * 11.9 + 11.9 * 11.9) - taken;
    let saved = 6712.056591463746;

    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/chamfer-half-cone-flat-0.69.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    assert!((volume(&mut opened) - saved).abs() < 1e-6, "shown as 0.69.0 saved it at first");
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("Cone came out differently"), "{said}");
    assert!((volume(&mut opened) - saved).abs() < 1e-6, "kept as saved");
    run(&mut opened, "edit.undo", json!({}));
    assert!(opened.model.results.iter().all(|r| r.error.is_none()), "{:?}", opened.model.results);
    assert!((volume(&mut opened) - rebuilt).abs() < 1e-3, "rebuilt: {} vs {rebuilt}", volume(&mut opened));
}

/// #38856: `chamfer-two-rings-0.70.0.sc`, saved by SolidCraft 0.70.0, is a ring of 20 / 5 at z = 0
/// made with Torus, one of 22 / 4 at z = 5 made with Revolve and joined, and a chamfer of 0.3 on
/// the inner circle where they meet. 0.70.0 read the rings as straight faces, so the chamfer added
/// 3.7227 and left 14421.45362946802 mm3.
///
/// By hand, every area in the section through the axis turned about it (its area times `2 pi` times
/// its centroid's distance from the axis). The rings are two whole tori less the lens their circles
/// share: a segment of each circle beyond the line through their crossings, which is `a` from the
/// first centre and `b` from the second. The chamfer adds the triangle of the crossing (18.020899,
/// 4.591640) and its two feet, each the straight distance 0.3 from it on its own circle, (17.749087,
/// 4.464683) and (18.001485, 4.891011), area 0.041918732 at 17.923824, less the segments the
/// circles bulge into it: 0.000450122 at 17.884612 and 0.000562737 at 18.010069.
#[test]
fn a_chamfer_where_two_rings_meet_saved_by_0_70_0_says_it_came_out_differently() {
    use std::f64::consts::PI;
    let apart = 29f64.sqrt();
    let a = (25.0 - 16.0 + 29.0) / (2.0 * apart);
    let b = apart - a;
    // the first moment about the axis of the segment of a circle of radius `r` centred `rho` from
    // the axis, beyond a line `h` from its centre whose normal leans `out` away from the axis
    let segment = |rho: f64, r: f64, h: f64, out: f64| {
        let half = (r * r - h * h).sqrt();
        (r * r * cad_geom::det::acos(h / r) - h * half) * rho + out * 2.0 / 3.0 * half * half * half
    };
    let lens = 2.0 * PI * (segment(20.0, 5.0, a, 2.0 / apart) + segment(22.0, 4.0, b, -2.0 / apart));
    let rings = 2.0 * PI * PI * (20.0 * 25.0 + 22.0 * 16.0) - lens;
    let chamfer = 2.0 * PI * (0.041918732 * 17.923824 - 0.000450122 * 17.884612 - 0.000562737 * 18.010069);
    let rebuilt = rings + chamfer;
    let saved = 14421.45362946802;
    assert!((saved - rings - 3.7227).abs() < 1e-4, "0.70.0 added {}", saved - rings);

    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/chamfer-two-rings-0.70.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    assert!((volume(&mut opened) - saved).abs() < 1e-6, "shown as 0.70.0 saved it at first");
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("P came out differently"), "{said}");
    assert!((volume(&mut opened) - saved).abs() < 1e-6, "kept as saved");
    run(&mut opened, "edit.undo", json!({}));
    assert!(opened.model.results.iter().all(|r| r.error.is_none()), "{:?}", opened.model.results);
    assert!((volume(&mut opened) - rebuilt).abs() < 1e-4, "rebuilt: {} vs {rebuilt}", volume(&mut opened));
}

/// The design of `variable-round-on-an-arc-0.67.1.sc`: a cylinder of radius 5 and height 6 cut
/// by a box to the part with x >= 2.5, whose top rim is then an arc of 120 degrees (a rational
/// curve, whose parameter does not run with its angle), rounded with a variable radius from 0.5
/// at (2.5, -4.33, 6) to 0.8 at the other end.
fn arc_rim_variable_round(s: &mut Session) {
    let y = (25.0_f64 - 2.5 * 2.5).sqrt();
    run(s, "solid.cylinder", json!({"radius": 5, "height": 6, "operation": "new"}));
    run(s, "solid.box", json!({"corner": [-6, -6, -1], "length": 8.5, "width": 12, "height": 8, "operation": "cut"}));
    run(s, "solid.fillet", json!({"edges": [[5, 0, 6]], "type": "variable", "start": [2.5, -y, 6], "radius": 0.5, "radius2": 0.8}));
}

/// T-5031: SolidCraft 0.67.1 saved `variable-round-on-an-arc-0.67.1.sc` from the design above,
/// when a variable round's linear law ran linearly in the edge curve's parameter (the part's
/// volume then was 91.38762101234768 mm3: away from the arc's ends and the curve's knots, the
/// radius a share of the way along the parameter is not the radius that share of the way along
/// the arc). This build runs the law along the edge's arc length
/// (the blend family's pending result version, `blend-variable-round-arc-length.txt`), so the
/// saved round is not this build's result: opened, it is shown as saved, the rebuild says the
/// part came out differently and keeps it, and Undo shows it rebuilt, as the design built fresh
/// here.
#[test]
fn a_variable_round_on_an_arc_saved_by_0_67_1_says_it_came_out_differently() {
    let saved_volume = 91.38762101234768;
    let mut fresh = Session::default();
    arc_rim_variable_round(&mut fresh);
    let now = volume(&mut fresh);
    assert!((now - saved_volume).abs() > 1e-6, "run along the arc, the round differs: {now} vs {saved_volume}");

    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/variable-round-on-an-arc-0.67.1.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    assert!((volume(&mut opened) - saved_volume).abs() < 1e-9, "shown as 0.67.1 saved it at first");
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said}");
    assert!((volume(&mut opened) - saved_volume).abs() < 1e-9, "kept as saved");
    run(&mut opened, "edit.undo", json!({}));
    assert!((volume(&mut opened) - now).abs() < 1e-9, "rebuilt as built here: {} vs {now}", volume(&mut opened));
}

/// #29648: `cone-rim-variable-round-refused-0.69.0.sc`, saved by SolidCraft 0.69.0: a cone 50 high
/// from radius 25 to 10, its top rim rounded 0.14, growing to 0.28 half way round and back. 0.69.0
/// refused that round and saved the cone without it, `pi h (R² + R r + r²) / 3`.
///
/// The round takes something off, but reaches less than 1 down: its setback along the side is
/// `0.28 cot(a / 2)`, under 0.38, with `tan a = 50 / 15`. So the rounded cone holds more than the
/// lowest 49 of it, whose top radius is 10.3.
///
/// The design opens as saved, then shows the round, the note naming the step that builds now, and Undo
/// shows it as saved.
#[test]
fn a_small_variable_round_on_a_cones_rim_refused_by_0_69_0_builds_when_opened() {
    let frustum = |height: f64, top: f64| PI * height / 3.0 * (25.0 * 25.0 + 25.0 * top + top * top);
    let (saved, lower) = (frustum(50.0, 10.0), frustum(49.0, 10.3));
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/cone-rim-variable-round-refused-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    assert!(rel(volume(&mut s), saved) < 1e-9, "shown as saved: {}", volume(&mut s));
    let said = s.settle_recheck(true).join(" ");
    crate::tests::rebuilt_then_undone(&mut s, &said, "Cone");
    assert!(rel(volume(&mut s), saved) < 1e-9, "kept as saved: {}", volume(&mut s));
    run(&mut s, "edit.redo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let rebuilt = volume(&mut s);
    assert!(rebuilt > lower && rebuilt < saved - 1e-3, "rebuilt: {rebuilt}, between {lower} and {saved}");
}

/// #38536: `fillet-spline-end-knot-too-many-0.69.0.sc`, saved by SolidCraft 0.69.0, is a 40 x 20
/// x 10 box P with one 40 mm top edge rounded by a spline radius: control radii 3, 2, 2, 1 on the
/// knots 0 0 0 1 1 1, so degree 1, which needs each end knot twice. With three of each, the 3 and
/// the 1 have no effect, and the radius is 2 all along: the round takes (1 - pi/4) 2^2 of each
/// section, 160 - 40 pi mm3 of the 8000. 0.69.0 read the radius as running from 3 to 1, and saved
/// 7962.832987241531 mm3. The design opens as saved, the note says P came out differently, and
/// Undo shows the round its law describes.
#[test]
fn a_spline_radius_with_an_end_knot_too_many_saved_by_0_69_0_says_it_came_out_differently() {
    let saved = 7962.832987241531;
    let rebuilt = 8000.0 - 160.0 + 40.0 * std::f64::consts::PI;
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/fillet-spline-end-knot-too-many-0.69.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    assert!((volume(&mut opened) - saved).abs() < 1e-6, "shown as 0.69.0 saved it at first");
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("P came out differently"), "{said}");
    assert!((volume(&mut opened) - saved).abs() < 1e-6, "kept as saved");
    run(&mut opened, "edit.undo", json!({}));
    assert!(opened.model.results.iter().all(|r| r.error.is_none()), "{:?}", opened.model.results);
    assert!((volume(&mut opened) - rebuilt).abs() < 1e-6, "rebuilt: {} vs {rebuilt}", volume(&mut opened));
}

/// `chamfers-run-on-past-a-step-refused-0.69.0.sc`, saved by the 0.69.0 release CLI (#12979): an
/// upright of height 10 on the outline (0, 0), (10, 0), (10, 20), (0, 10), and a 10 x 10 block of
/// height 10 under it, their body chamfered 2 (`Bevels`) along the upright edge of each at x = 0.
/// The block was made 14 deep, where the chamfers build, and then 10, where the two edges run on
/// into each other at (0, 10, 0). The chamfers end there in a step on the upright's underside, and
/// 0.69.0 refused them.
///
/// The body is 10 * 10 * 10 and (10 + 20) / 2 * 10 * 10, together 2500. A chamfer of distance d
/// between faces whose normals are a apart takes d^2 sin(a) / 2 off each unit of length: here 10 at
/// a = pi/2 and 10 at a = pi/4. The design opens as saved, the rebuild says the chamfers build now
/// and shows both, and Undo shows it as saved.
#[test]
fn chamfers_running_on_past_a_step_refused_by_0_69_0_build_when_opened() {
    let whole = 2500.0;
    let bevelled = whole - 10.0 * 4.0 * (0.5 + 2.0_f64.sqrt() / 4.0);
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/chamfers-run-on-past-a-step-refused-0.69.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    assert!((volume(&mut opened) - whole).abs() < 1e-6, "shown as 0.69.0 saved it: {}", volume(&mut opened));
    assert!(opened.model.results.iter().any(|r| r.name == "Bevels" && r.error.is_some()), "0.69.0 refused the chamfers");
    let said = opened.settle_recheck(true).join(" ");
    crate::tests::rebuilt_then_undone(&mut opened, &said, "Blocks");
    assert!((volume(&mut opened) - whole).abs() < 1e-6, "kept as saved: {}", volume(&mut opened));
    run(&mut opened, "edit.redo", json!({}));
    assert!((volume(&mut opened) - bevelled).abs() < 1e-6, "rebuilt: {} vs {bevelled}", volume(&mut opened));
    assert!(opened.model.results.iter().all(|r| r.error.is_none()), "{:?}", opened.model.results);
}

/// `variable-round-over-hole-refused-0.69.0.sc`, saved by the 0.69.0 release CLI (#29652): a
/// 60 x 40 x 25 block with an upright hole 10 deep, its left top edge rounded 1.5 at the ends and
/// 3 half way. The hole was made with radius 0.5, clear of the round, and then with radius 2,
/// where the round runs over its rim 2 from the edge. 0.69.0 refused the round there.
///
/// The block with its hole holds 60 * 40 * 25 - 40 pi. The round takes 44.982999 off a whole block, of
/// which 0.085826 lies in the hole: its balls' union, integrated in solidcore-ops'
/// `a_variable_round_with_a_corner_in_its_law_runs_over_a_hole`. The design opens as saved, then shows
/// it with its round, the note naming the step that builds now, and Undo shows it as saved.
#[test]
fn a_variable_round_over_a_hole_refused_by_0_69_0_builds_when_opened() {
    let whole = 60_000.0 - 40.0 * PI;
    let removed = 44.982_999 - 0.085_826;
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/variable-round-over-hole-refused-0.69.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    assert!((volume(&mut opened) - whole).abs() < 1e-6, "shown as 0.69.0 saved it: {}", volume(&mut opened));
    assert!(opened.model.results.iter().any(|r| r.error.is_some()), "0.69.0 refused the round");
    let said = opened.settle_recheck(true).join(" ");
    crate::tests::rebuilt_then_undone(&mut opened, &said, "Part");
    assert!((volume(&mut opened) - whole).abs() < 1e-6, "kept as saved: {}", volume(&mut opened));
    run(&mut opened, "edit.redo", json!({}));
    assert!(opened.model.results.iter().all(|r| r.error.is_none()), "{:?}", opened.model.results);
    let took = whole - volume(&mut opened);
    assert!((took - removed).abs() < 1e-4 * removed, "the round took {took}, not {removed}");
}

/// The design of `chamfered-hole-cones-0.67.1.sc`: a 40 x 40 x 10 plate with an upright hole of
/// radius 5, its top rim chamfered 1 (a cone), then the edge between that cone and the hole's
/// wall chamfered 0.3 (a second cone).
fn upright_hole_chamfered_twice(s: &mut Session) {
    let c = std::f64::consts::FRAC_1_SQRT_2 * 5.0;
    run(s, "solid.box", json!({"corner": [-20, -20, -10], "length": 40, "width": 40, "height": 10}));
    run(s, "solid.cylinder", json!({"base": [0, 0, -15], "axis": [0, 0, 1], "radius": 5, "height": 30, "operation": "cut"}));
    run(s, "solid.chamfer", json!({"edges": [[c, c, 0]], "distance": 1}));
    run(s, "solid.chamfer", json!({"edges": [[c, c, -1]], "distance": 0.3}));
}

/// SolidCraft 0.67.1 saved `chamfered-hole-cones-0.67.1.sc` from the design above, when reading a
/// body back walked its chamfers' cones by a few units in the last place on every read (the
/// reader kept the cone it found in a face's NURBS form with a NURB made again from its numbers,
/// so each write wrote another form). This build keeps such a cone on its written form, so its
/// record reads back the same; the cones' surfaces are the ones the reader found before, and the
/// chamfers the same to rounding. Opened, the design is shown as saved, its recheck keeps it
/// without saying it came out differently, and built fresh it has the same volume.
#[test]
fn chamfered_hole_cones_saved_by_0_67_1_open_and_recheck_as_saved() {
    let saved_volume = 15196.832889955378;
    let mut fresh = Session::default();
    upright_hole_chamfered_twice(&mut fresh);
    let now = volume(&mut fresh);
    assert!((now - saved_volume).abs() < 1e-6 * saved_volume, "built here: {now} vs {saved_volume}");

    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/chamfered-hole-cones-0.67.1.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    assert!((volume(&mut opened) - saved_volume).abs() < 1e-6, "shown as 0.67.1 saved it");
    let said = opened.settle_recheck(true).join(" ");
    assert!(!said.contains("came out differently"), "{said}");
    assert!((volume(&mut opened) - saved_volume).abs() < 1e-6 * saved_volume, "kept: {}", volume(&mut opened));
}

/// A radius-100, height-20 cylinder, a separate 20 x 20 x 0.01 plate, and a 2 x 1
/// rectangle extruded radially from radius 90. The unnamed To point is at radius 100.4,
/// angle 0.4, z=10; the plate's top is 0.4000001 below it. In 0.67.1 the display
/// cylinder is farther away than the plate, so the parallel plate supplies no ray hit
/// and the extrusion ends at the point's radial level: volume 2 * (100.4 - 90).
/// The exact wall is only 0.4 away and wins here. Integrating its radial coordinate
/// across the rectangle gives sqrt(10000-1) + 10000*asin(1/100) - 180.
#[test]
fn an_unnamed_cylinder_limit_saved_by_0_67_1_says_it_came_out_differently() {
    let cylinder = std::f64::consts::PI * 100.0 * 100.0 * 20.0;
    let plate = 20.0 * 20.0 * 0.01;
    let saved = cylinder + plate + 2.0 * (100.4 - 90.0);
    let rebuilt = cylinder + plate + 9999.0_f64.sqrt() + 10000.0 * cad_geom::det::asin(0.01) - 180.0;
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/extrude-unnamed-cylinder-limit-0.67.1.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    assert!((volume(&mut opened) - saved).abs() < 1e-6, "shown as 0.67.1 saved it");
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said}");
    assert!((volume(&mut opened) - saved).abs() < 1e-6, "kept as saved");
    run(&mut opened, "edit.undo", json!({}));
    assert!((volume(&mut opened) - rebuilt).abs() < 1e-6, "exact cylinder limit: {} vs {rebuilt}", volume(&mut opened));
}

/// The design of `root-round-conic-outline-run-out-0.67.1.sc` (#7794): a 60 x 60 x 4 plate with an
/// upright 6 high on its top, the outline a straight wall from (-10, 0) to (10, 0), a short
/// straight wall of 1 (narrower than the round) up to (10, 1), a conic arc (a parabola, apex
/// (10, 10), weight 1/2) to (0, 10), and straight walls back round to the start. The root edge
/// along the first wall is rounded 2: a round wider than the short wall beside the conic one,
/// so the round runs out past the edge's end and its fill backs onto the walls round it.
fn conic_outline_on_a_plate(s: &mut Session) {
    run(s, "solid.box", json!({"corner": [-30, -30, -4], "length": 60, "width": 60, "height": 4}));
    run(s, "sketch.create", json!({"plane": "XY", "name": "D"}));
    run(s, "sketch.line", json!({"points": [[-10, 0], [10, 0], [10, 1]]}));
    run(s, "sketch.conic", json!({"start": [10, 1], "apex": [10, 10], "end": [0, 10], "rho": 0.5, "connect": false}));
    run(s, "sketch.line", json!({"points": [[0, 10], [-10, 10], [-10, 0]]}));
    run(s, "sketch.finish", json!({}));
    run(s, "solid.extrude", json!({"sketch": "D", "distance": 6, "operation": "join"}));
}

fn root_round_on_a_conic_outline(s: &mut Session) {
    conic_outline_on_a_plate(s);
    run(s, "solid.fillet", json!({"edges": [[0, 0, 0]], "radius": 2}));
}

/// #7794: the volume of that design in closed form. The plate is 60 x 60 x 4 = 14400. The upright's
/// outline is the 20 x 10 rectangle less the corner between the conic arc and the corner (10,
/// 10): the arc is a parabola, so the region between it and the chord of its ends (10, 1) and
/// (0, 10) is 2/3 of the triangle of the chord and the apex, 45, and the corner holds the other
/// 1/3, 15; the outline is 185 and the upright 6 x 185 = 1110. The round adds, along the
/// root edge's 20, the section between the two walls and its arc, (1 - pi/4) r^2 = 4 - pi,
/// at each point: both ends are closed by flat walls (x = -10, and the short wall at x = 10 the
/// conic one runs on from), so nothing is lost at the ends. This checks the planar backing
/// faces; it does not exercise the net/net reach arm.
#[test]
fn a_root_round_run_out_beside_a_conic_outline_wall_fills_the_corner_exactly() {
    let want = 14400.0 + 6.0 * 185.0 + 20.0 * (4.0 - std::f64::consts::PI);
    let mut s = Session::default();
    root_round_on_a_conic_outline(&mut s);
    let vol = volume(&mut s);
    assert!((vol - want).abs() < 1e-6, "got {vol}, want {want}");
    let state = s.model.state();
    let b = &state.body("Body1").unwrap().body;
    assert_eq!(b.shell_count(), 1);
    assert!(b.validity().is_empty(), "{:?}", b.validity());
}

/// The remote glyph shares the plate top used by the round's run-out backing face.
/// Its four rho=1/2 conics are parabolas between the midpoints of a 20 x 20 square,
/// with the corners as apexes. Each adds 2/3 of its chord/apex triangle (area 50)
/// to the midpoint diamond (area 200): A = 200 + 4 * 100/3 = 1000/3.
/// Translating its centre to (0, -17) keeps it away from the round; height 3 adds 1000.
/// Main (release 0.68.0) builds one closed shell at 16527.168146928205 mm3, the same want.
#[test]
fn a_root_round_run_out_with_a_remote_tangent_conic_glyph_fills_the_corner_exactly() {
    let mut s = Session::default();
    conic_outline_on_a_plate(&mut s);
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Glyph"}));
    let arcs =
        [([10, -17], [10, -7], [0, -7]), ([0, -7], [-10, -7], [-10, -17]), ([-10, -17], [-10, -27], [0, -27]), ([0, -27], [10, -27], [10, -17])];
    for (start, apex, end) in arcs {
        run(&mut s, "sketch.conic", json!({"start": start, "apex": apex, "end": end, "rho": 0.5, "connect": false}));
    }
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Glyph", "distance": 3, "operation": "join"}));
    run(&mut s, "solid.fillet", json!({"edges": [[0, 0, 0]], "radius": 2}));
    let want = 14400.0 + 6.0 * 185.0 + 20.0 * (4.0 - std::f64::consts::PI) + 3.0 * (1000.0 / 3.0);
    let vol = volume(&mut s);
    assert!((vol - want).abs() < 1e-6, "got {vol}, want {want}");
    let state = s.model.state();
    let b = &state.body("Body1").unwrap().body;
    assert_eq!(b.shell_count(), 1);
    assert!(b.validity().is_empty(), "{:?}", b.validity());
}

/// SolidCraft 0.67.1 saved `root-round-conic-outline-run-out-0.67.1.sc` from the design above,
/// the volume the closed form gives, 15527.168146928205. This build's fill gives the same, so
/// opened, the design is shown as saved, its recheck keeps it without saying it came out
/// differently, and built fresh it has the same volume.
#[test]
fn a_root_round_on_a_conic_outline_saved_by_0_67_1_opens_and_rechecks_as_saved() {
    let saved_volume = 15527.168146928205;
    let mut fresh = Session::default();
    root_round_on_a_conic_outline(&mut fresh);
    assert!((volume(&mut fresh) - saved_volume).abs() < 1e-6, "built here: {}", volume(&mut fresh));

    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/root-round-conic-outline-run-out-0.67.1.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    assert!((volume(&mut opened) - saved_volume).abs() < 1e-6, "shown as 0.67.1 saved it");
    let said = opened.settle_recheck(true).join(" ");
    assert!(!said.contains("came out differently"), "{said}");
    assert!((volume(&mut opened) - saved_volume).abs() < 1e-6, "kept: {}", volume(&mut opened));
}

/// The two parabolas enclose area 400/3, hence the plate and upright have
/// volume 14400 + 6 * 400/3 = 15200. A root round only adds material.
/// Its added material lies in the outward parallel strip of width r = 2,
/// up to height r. Each parabola has speed at most sqrt(2) when parametrised
/// by x, so the whole outline has perimeter at most 40 sqrt(2). The outer
/// parallel region of this convex outline has area P*r + pi*r^2 (Steiner),
/// giving the upper bound r^2*40*sqrt(2) + pi*r^3, including both ends.
#[test]
fn a_root_round_on_one_of_two_conic_walls_is_one_valid_shell() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [-30, -30, -4], "length": 60, "width": 60, "height": 4}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Lens"}));
    for (start, apex, end) in [([-10, 0], [0, 10], [10, 0]), ([10, 0], [0, -10], [-10, 0])] {
        run(&mut s, "sketch.conic", json!({"start": start, "apex": apex, "end": end, "rho": 0.5, "connect": false}));
    }
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Lens", "distance": 6, "operation": "join"}));
    run(&mut s, "solid.fillet", json!({"edges": [[0, 5, 0]], "radius": 2}));
    let vol = volume(&mut s);
    assert!(vol > 15200.0 && vol < 15200.0 + 160.0 * 2.0_f64.sqrt() + 8.0 * std::f64::consts::PI, "{vol}");
    let state = s.model.state();
    let b = &state.body("Body1").unwrap().body;
    assert_eq!(b.shell_count(), 1);
    assert!(b.validity().is_empty(), "{:?}", b.validity());
}

/// #38112: `chamfer-past-an-earlier-chamfer-0.69.0.sc`, saved by SolidCraft 0.69.0, is a block 40 x
/// 30 x 10 whose back half stands 15 higher (21000), the step's upright edge at x = 40 chamfered
/// 2, then in a second Chamfer the step's foot and the front half's top edge at x = 40, 2 each.
///
/// The upright's takes 2 * 15 = 30, and its flat is the plane x - y = 23. The other two end on that
/// plane: the foot's fill, a section of 2 with its centroid at y = 14 1/3, runs 37 1/3 to it and
/// adds 74 2/3, and the front's, its centroid at x = 39 1/3, runs 16 1/3 and takes 32 2/3. That was
/// 0.69.0's 21012, with a notch in the floor beside the fill's end: the tetrahedron (36, 13, 10),
/// (38, 13, 10), (38, 15, 10) and (37, 14, 11), where the three flats meet, 2/3. The corner closes
/// now, as it does with the three edges in one Chamfer. The design opens as saved, the note says
/// that Base came out differently, and Undo shows the closed corner.
#[test]
fn a_chamfer_past_an_earlier_chamfer_saved_by_0_69_0_says_it_came_out_differently() {
    let (saved, rebuilt) = (21012.0, 21012.0 + 2.0 / 3.0);
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/chamfer-past-an-earlier-chamfer-0.69.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    assert!((volume(&mut opened) - saved).abs() < 1e-6, "shown as 0.69.0 saved it: {}", volume(&mut opened));
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("Base came out differently"), "{said}");
    assert!((volume(&mut opened) - saved).abs() < 1e-6, "kept as saved: {}", volume(&mut opened));
    run(&mut opened, "edit.undo", json!({}));
    assert!(opened.model.results.iter().all(|r| r.error.is_none()), "{:?}", opened.model.results);
    assert!((volume(&mut opened) - rebuilt).abs() < 1e-6, "rebuilt: {} vs {rebuilt}", volume(&mut opened));
}

/// #42206: `chamfer-inside-corner-past-a-short-side-0.74.0.sc`, saved by the 0.74.0 release CLI, is a
/// block 12 high whose upright edge at (-1.95413, 2.13902) lies in an inside corner of 138.53
/// degrees between a wall 20.224 long and a side 1.5 long to (-0.98995, 0.98995), where the next
/// side, to the origin, turns from it by 5 degrees towards the material. That edge is chamfered 2.
/// 0.74.0 rolled the chamfer over that slight crease as a round is, set back 1.9605 along the wall,
/// and added 12.1153.
///
/// The outline's area is 1183.84515881 (the shoelace formula), the block 14206.14190578. The flat
/// runs through the points 2 from the edge along the wall, (-3.93200, 2.43570), and along the side
/// carried on, (-0.66856, 0.60693), and on until it meets the next side at (-0.52837, 0.52837),
/// 0.65277 past the crease. With the edge and the side's end that is a quadrilateral of area
/// 1.33865879, so the chamfer adds 16.06390545. The design opens as saved, the note says that P
/// came out differently, and Undo shows it with the chamfer in its place.
#[test]
fn an_inside_corner_chamfer_past_a_short_side_saved_by_0_74_0_says_it_came_out_differently() {
    let (saved, rebuilt) = (14218.2572240464, 14206.14190578 + 16.06390545);
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/chamfer-inside-corner-past-a-short-side-0.74.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    assert!((volume(&mut opened) - saved).abs() < 1e-6, "shown as 0.74.0 saved it: {}", volume(&mut opened));
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("P came out differently"), "{said}");
    assert!((volume(&mut opened) - saved).abs() < 1e-6, "kept as saved: {}", volume(&mut opened));
    run(&mut opened, "edit.undo", json!({}));
    assert!(opened.model.results.iter().all(|r| r.error.is_none()), "{:?}", opened.model.results);
    assert!((volume(&mut opened) - rebuilt).abs() < 1e-6, "rebuilt: {} vs {rebuilt}", volume(&mut opened));
}
