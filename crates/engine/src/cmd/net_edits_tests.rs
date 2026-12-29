//! `surface.rebuild`: B-spline faces refitted to a degree and a number of spans within a
//! tolerance; `surface.convert_to_nurbs`: faces put on their exact NURBS forms. Every expected
//! value is worked out from the shapes built here, not read off a run.

use super::*;
use crate::Session;
use serde_json::json;
use solidcraft_geom::prelude::*;

fn run(s: &mut Session, c: &str, p: Value) -> Value {
    s.execute(c, &p).unwrap_or_else(|e| panic!("{c}: {e}"))
}

fn refused(s: &mut Session, p: Value) -> String {
    match s.execute("surface.rebuild", &p) {
        Ok(r) => panic!("surface.rebuild {p} was not refused: {r}"),
        Err(e) => e.to_string(),
    }
}

fn volume(s: &Session, name: &str) -> f64 {
    solidcraft_kernel::measure(&s.world_state().unwrap().body(name).unwrap().body).unwrap().volume
}

fn area(s: &Session, name: &str) -> f64 {
    solidcraft_kernel::measure(&s.world_state().unwrap().body(name).unwrap().body).unwrap().area
}

fn face_count(s: &Session, name: &str) -> usize {
    s.world_state().unwrap().body(name).unwrap().body.face_count()
}

/// The body's face names, in face order.
fn names(s: &mut Session, body: &str) -> Vec<String> {
    let faces = run(s, "model.faces", json!({"body": body}));
    faces["faces"].as_array().unwrap().iter().map(|f| f["name"].as_str().unwrap_or_default().to_string()).collect()
}

/// The net of the face at `at`: (count u, count v).
fn count(s: &mut Session, body: &str, at: [f64; 3]) -> (u64, u64) {
    let net = run(s, "model.control_net", json!({"body": body, "face": at}));
    (net["count"]["u"].as_u64().unwrap(), net["count"]["v"].as_u64().unwrap())
}

/// A fit-point spline through `points` in a new sketch on `plane`; its curve id.
fn spline(s: &mut Session, plane: Value, name: &str, points: Value, periodic: bool) -> String {
    run(s, "sketch.create", json!({"plane": plane, "name": name}));
    let made = run(s, "sketch.spline.fit_point", json!({"points": points, "periodic": periodic}));
    run(s, "sketch.finish", json!({}));
    made["created"]["curves"][0].as_str().unwrap().to_string()
}

/// The lens: a closed periodic fit spline through (60,0), (70,8), (80,0), (70,-8), extruded 20
/// up. Its four fit points make a rhombus with equal chords, so the spline's knots are uniform: a
/// clamped cubic of four even spans holds it exactly, 4 + 3 = 7 control points round, 2 up the
/// straight extrusion. The section is the periodic cubic through the rhombus: the closed form of
/// its area is 244 mm², so the solid holds 4880 mm³.
fn lens(s: &mut Session) {
    spline(s, json!("XY"), "Lens sketch", json!([[60, 0], [70, 8], [80, 0], [70, -8]]), true);
    run(s, "solid.extrude", json!({"sketch": "Lens sketch", "distance": 20, "body_name": "Lens"}));
}

/// A point on the lens's side wall: the spline passes through (70, 8).
const LENS_WALL: [f64; 3] = [70.0, 8.0, 10.0];

/// T1: the lens's wall rebuilt to the net that already holds it exactly: 7 × 2, a bound at
/// roundoff, the volume and the three faces with their names as they were.
#[test]
fn a_periodic_wall_rebuilt_to_its_own_spans_keeps_the_solid_exactly() {
    let mut s = Session::default();
    lens(&mut s);
    let before = names(&mut s, "Lens");
    let r = run(&mut s, "surface.rebuild", json!({"faces": [LENS_WALL], "degree": {"u": 3, "v": 1}, "spans": {"u": 4, "v": 1}, "tolerance": 1e-6}));
    assert_eq!(r["body"], json!("Lens"), "{r}");
    let face = &r["faces"][0];
    assert_eq!(face["after"]["count"], json!({"u": 7, "v": 2}), "{r}");
    assert_eq!(face["after"]["degree"], json!({"u": 3, "v": 1}), "{r}");
    assert!(face["bound_mm"].as_f64().unwrap() <= 1e-9, "{r}");
    assert!((volume(&s, "Lens") - 4880.0).abs() <= 1e-6, "{}", volume(&s, "Lens"));
    assert_eq!(face_count(&s, "Lens"), 3);
    assert_eq!(names(&mut s, "Lens"), before);
    assert_eq!(count(&mut s, "Lens", LENS_WALL), (7, 2));
    assert!(r["edges"].as_array().unwrap().iter().any(|e| e["kind"] == "seam"), "{r}");
}

/// T2: a lone sheet from an open spline through four points, extruded 10: the spline is a clamped
/// cubic of three spans (six control points), which a rebuild to three spans gives back exactly,
/// with the area as it was and its four free edges.
#[test]
fn a_lone_sheet_rebuilt_to_its_own_spans_keeps_its_area_and_free_edges() {
    let mut s = Session::default();
    let curve = spline(&mut s, json!("XY"), "Open", json!([[0, 0], [10, 5], [20, 0], [30, 5]]), false);
    run(&mut s, "surface.extrude", json!({"sketch": "Open", "curves": [curve], "distance": 10, "body_name": "Sheet"}));
    let area_before = area(&s, "Sheet");
    let r = run(&mut s, "surface.rebuild", json!({"faces": [[10, 5, 5]], "degree": {"u": 3, "v": 1}, "spans": {"u": 3, "v": 1}, "tolerance": 1e-6}));
    assert_eq!(r["faces"][0]["after"]["count"], json!({"u": 6, "v": 2}), "{r}");
    assert!(r["faces"][0]["bound_mm"].as_f64().unwrap() <= 1e-9, "{r}");
    assert!((area(&s, "Sheet") - area_before).abs() <= 1e-9 * area_before, "{} vs {area_before}", area(&s, "Sheet"));
    let free = r["edges"].as_array().unwrap().iter().filter(|e| e["kind"] == "free").count();
    assert_eq!(free, 4, "{r}");
}

/// `n + 1` points of y = 3 sin(2πx/19) over x = 0…100 at height `z` (a sketch on an XY plane
/// raised to z).
fn wave(n: usize) -> Value {
    let points: Vec<Value> = (0..=n)
        .map(|i| {
            let x = 100.0 * i as f64 / n as f64;
            json!([x, 3.0 * cad_geom::det::sin(2.0 * std::f64::consts::PI * x / 19.0)])
        })
        .collect();
    Value::Array(points)
}

/// Two dense waves, 201 points at z = 0 and 151 at z = 20, lofted into one sheet: ruled (degree 1)
/// across, a cubic of many spans along.
fn dense_loft(s: &mut Session) {
    run(s, "construct.plane.offset", json!({"base": "XY", "offset": 20, "name": "Upper"}));
    let a = spline(s, json!("XY"), "Low", wave(200), false);
    let b = spline(s, json!("Upper"), "High", wave(150), false);
    run(s, "surface.loft", json!({"sections": [{"sketch": "Low", "curves": [a]}, {"sketch": "High", "curves": [b]}], "body_name": "Wave"}));
}

/// T3: the dense loft (129 control points along once its sections are made compatible) rebuilt to
/// 100 cubic spans along (103 control points) and its one ruled span across, within 0.001 mm.
/// A cubic spline of span h misses y = 3 sin(2πx/19) by about (5/384) h⁴ max|y⁗|, with
/// max|y⁗| = 3 (2π/19)⁴ = 0.0359 mm⁻³: 4.7e-4 mm at h = 1 mm, half the tolerance, so the rebuild
/// is kept with a bound above 0 and within it. At 20 spans (h = 5 mm) the same estimate is
/// 0.29 mm, and the rebuild is refused, past the tolerance.
#[test]
fn a_dense_loft_rebuilds_lighter_within_its_tolerance_and_is_refused_past_it() {
    let mut s = Session::default();
    dense_loft(&mut s);
    let on = [50.0, 3.0 * cad_geom::det::sin(2.0 * std::f64::consts::PI * 50.0 / 19.0), 0.0];
    let r = run(&mut s, "surface.rebuild", json!({"faces": [on], "degree": {"u": 1, "v": 3}, "spans": {"u": 1, "v": 100}, "tolerance": 0.001}));
    assert_eq!(r["faces"][0]["before"]["count"], json!({"u": 2, "v": 129}), "{r}");
    assert_eq!(r["faces"][0]["after"]["count"], json!({"u": 2, "v": 103}), "{r}");
    let bound = r["faces"][0]["bound_mm"].as_f64().unwrap();
    eprintln!("T3: bound at 100 spans {bound:e} mm in {} ms", r["ms"]);
    assert!(bound > 0.0 && bound <= 0.001, "{r}");
    run(&mut s, "edit.undo", json!({}));
    let why = refused(&mut s, json!({"faces": [on], "degree": {"u": 1, "v": 3}, "spans": {"u": 1, "v": 20}, "tolerance": 0.001}));
    assert!(why.contains("past_tolerance"), "{why}");
}

/// T4: a solid whose top wall is a 21-point wave (y = 10 + 3 sin(2πx/19), x = 0…100) closed by
/// three straight sides and extruded 20. The wave wall rebuilt to 40 spans within 0.05 mm: the
/// caps follow its new edges, the faces and edges stay as many as they were, and the volume moves
/// by no more than the wall's area times the bound the kernel certifies.
#[test]
fn a_wave_wall_rebuilt_in_a_solid_takes_its_caps_with_it() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Wave sketch"}));
    let top: Vec<Value> = (0..=20)
        .map(|i| {
            let x = 5.0 * i as f64;
            json!([x, 10.0 + 3.0 * cad_geom::det::sin(2.0 * std::f64::consts::PI * x / 19.0)])
        })
        .collect();
    let (first, last) = (top[0].clone(), top[20].clone());
    run(&mut s, "sketch.spline.fit_point", json!({"points": top}));
    run(&mut s, "sketch.line", json!({"points": [last, [100, 0], [0, 0], first]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Wave sketch", "distance": 20, "body_name": "Block"}));
    let (faces, edges) = {
        let st = s.world_state().unwrap();
        let b = &st.body("Block").unwrap().body;
        (b.face_count(), b.edges(b.size() * 1e-2).unwrap().len())
    };
    let v0 = volume(&s, "Block");
    let wall = [50.0, 10.0 + 3.0 * cad_geom::det::sin(2.0 * std::f64::consts::PI * 50.0 / 19.0), 10.0];
    let r = run(&mut s, "surface.rebuild", json!({"faces": [wall], "degree": {"u": 3, "v": 1}, "spans": {"u": 40, "v": 1}, "tolerance": 0.05}));
    let face = &r["faces"][0];
    let bound = face["bound_mm"].as_f64().unwrap();
    let side = face["area_mm2_before"].as_f64().unwrap();
    assert!(bound <= 0.05, "{r}");
    assert!((volume(&s, "Block") - v0).abs() <= 1.01 * bound * side, "{} vs {v0}, bound {bound}", volume(&s, "Block"));
    assert!(r["edges"].as_array().unwrap().iter().any(|e| e["kind"] == "followed"), "{r}");
    let st = s.world_state().unwrap();
    let b = &st.body("Block").unwrap().body;
    assert_eq!((b.face_count(), b.edges(b.size() * 1e-2).unwrap().len()), (faces, edges));
}

/// Two lofts of one wave, z = 0…20 and z = 20…40, stitched into one sheet along the wave at
/// z = 20.
fn two_lofts(s: &mut Session) {
    let points: Vec<Value> = (0..=8)
        .map(|i| {
            let x = 5.0 * i as f64;
            json!([x, 3.0 * cad_geom::det::sin(2.0 * std::f64::consts::PI * x / 19.0)])
        })
        .collect();
    run(s, "construct.plane.offset", json!({"base": "XY", "offset": 20, "name": "Mid"}));
    run(s, "construct.plane.offset", json!({"base": "XY", "offset": 40, "name": "High"}));
    let c0 = spline(s, json!("XY"), "S0", Value::Array(points.clone()), false);
    let c1 = spline(s, json!("Mid"), "S1", Value::Array(points.clone()), false);
    let c2 = spline(s, json!("High"), "S2", Value::Array(points), false);
    run(s, "surface.loft", json!({"sections": [{"sketch": "S0", "curves": [c0]}, {"sketch": "S1", "curves": [c1.clone()]}], "body_name": "L1"}));
    run(s, "surface.loft", json!({"sections": [{"sketch": "S1", "curves": [c1]}, {"sketch": "S2", "curves": [c2]}], "body_name": "L2"}));
    run(s, "surface.stitch", json!({"bodies": ["L1", "L2"]}));
}

/// T5: the stitched sheet's shared edge. Rebuilding one face to four spans along the wave moves
/// its boundary off the other face, which is not rebuilt: refused (held_edge, decided before any
/// bound). Both rebuilt with the same net, the edge is one curve of both (inner). Four cubic spans
/// over x = 0…40 (h = 10 mm) miss the wave by about (5/384) h⁴ · 3 (2π/19)⁴ = 4.7 mm, so the
/// tolerance is 5 mm: the bound is not what this test is about.
#[test]
fn a_shared_edge_is_held_by_both_faces_or_refused() {
    let mut s = Session::default();
    two_lofts(&mut s);
    let low = [20.0, 3.0 * cad_geom::det::sin(2.0 * std::f64::consts::PI * 20.0 / 19.0), 10.0];
    let high = [20.0, low[1], 30.0];
    let net = json!({"degree": {"u": 3, "v": 3}, "spans": {"u": 4, "v": 4}, "tolerance": 5.0});
    let mut one = net.clone();
    one["faces"] = json!([low]);
    let why = refused(&mut s, one);
    assert!(why.contains("held_edge"), "{why}");
    let mut both = net;
    both["faces"] = json!([low, high]);
    let r = run(&mut s, "surface.rebuild", both);
    assert!(r["edges"].as_array().unwrap().iter().any(|e| e["kind"] == "inner"), "{r}");
}

/// solidcraft#32569's review: with `continuity: g0` the rebuild still reports each edge's largest
/// normal angle after it. The stitched lofts are one vertical sheet, tangent across the shared
/// edge (both faces stand on the one wave). Both rebuilt to 4 x 4 cubic spans: each refit is fitted
/// to samples whose x and y do not depend on z, on the same knots along the wave, so both faces
/// stand on one fitted curve again and their normals along the edge agree to rounding: the inner
/// edge's angle is at most 1e-6 degrees. An edge of one face (the sheet's border) has no angle.
#[test]
fn a_g0_rebuild_reports_the_angle_after_at_each_edge() {
    let mut s = Session::default();
    two_lofts(&mut s);
    let low = [20.0, 3.0 * cad_geom::det::sin(2.0 * std::f64::consts::PI * 20.0 / 19.0), 10.0];
    let high = [20.0, low[1], 30.0];
    let r = run(
        &mut s,
        "surface.rebuild",
        json!({"faces": [low, high], "degree": {"u": 3, "v": 3}, "spans": {"u": 4, "v": 4}, "tolerance": 5.0, "continuity": "g0"}),
    );
    let edges = r["edges"].as_array().unwrap();
    let inner: Vec<&Value> = edges.iter().filter(|e| e["kind"] == "inner").collect();
    assert_eq!(inner.len(), 1, "{r}");
    let angle = inner[0]["angle_after_deg"].as_f64().unwrap_or_else(|| panic!("an inner edge's angle: {r}"));
    eprintln!("g0: the inner edge's normals {angle:e} degrees apart after");
    assert!((0.0..=1e-6).contains(&angle), "{r}");
    assert!(edges.iter().filter(|e| e["kind"] == "free").all(|e| e["angle_after_deg"].is_null()), "{r}");
}

/// T6 (#34063): a fit spline turned a quarter turn about Y is a rational surface (each section
/// one quarter circle, weights 1, √2/2, 1), rebuilt to a non-rational 7 × 7 cubic net. The refit
/// is a least-squares fit at the surface's own parameters (four samples a control point and one
/// more, its ends held), and the bound compares the two at the same parameters. That fit of one
/// rational quarter circle of radius 14 by four cubic spans misses it by at most 0.0023 mm
/// (computed on its own: the same least squares in plain arithmetic, sampled finely), and the
/// profile is one smooth cubic spline: 0.1 mm holds the bound with room.
#[test]
fn a_rational_face_is_rebuilt_to_a_polynomial_net() {
    let mut s = Session::default();
    let curve = spline(&mut s, json!("XY"), "Profile", json!([[10, 0], [14, 5], [12, 10]]), false);
    run(&mut s, "surface.revolve", json!({"sketch": "Profile", "curves": [curve], "axis": "y", "angle": "90 deg", "body_name": "Turned"}));
    let r = run(&mut s, "surface.rebuild", json!({"faces": [[14, 5, 0]], "degree": {"u": 3, "v": 3}, "spans": {"u": 4, "v": 4}, "tolerance": 0.1}));
    let face = &r["faces"][0];
    assert_eq!(face["after"]["count"], json!({"u": 7, "v": 7}), "{r}");
    let bound = face["bound_mm"].as_f64().unwrap();
    assert!(bound > 0.0 && bound <= 0.1, "{r}");
    let net = run(&mut s, "model.control_net", json!({"body": "Turned", "face": [14, 5, 0]}));
    assert!(net["weights"].is_null(), "a non-rational net: {net}");
}

/// The issue's revolve (#34063): a fit spline through (10, 0), (15, −10), (12, −20) on the XZ
/// plane (world (10, 0, 0), (15, 0, 10), (12, 0, 20): the plane's second axis is −Z) turned a
/// whole turn about Z: one rational face, its seam where the turn closes, its two boundary
/// circles of radius 10 (z = 0) and 12 (z = 20).
fn whole_turn(s: &mut Session) {
    let curve = spline(s, json!("XZ"), "S", json!([[10, 0], [15, -10], [12, -20]]), false);
    run(s, "surface.revolve", json!({"sketch": "S", "curves": [curve], "axis": "Z", "body_name": "R"}));
}

/// The certified bound a `past_tolerance` refusal names (`... its certified bound is 1.234e-1`).
fn refused_bound(why: &str) -> f64 {
    let at = why.find("certified bound is ").unwrap_or_else(|| panic!("no bound in {why}"));
    let rest = &why[at + "certified bound is ".len()..];
    let end = rest.find(|c: char| !(c.is_ascii_digit() || matches!(c, '.' | 'e' | '-' | '+'))).unwrap_or(rest.len());
    rest[..end].parse().unwrap_or_else(|_| panic!("a bound in {why}"))
}

/// #34063: the issue's example. The whole turn is accepted now (not refused as rational), and the
/// refit is held to the same bound at the same parameters as any face's. A whole circle written
/// as four rational quarter arcs is not twice differentiable at their joins (its second
/// derivative in the parameter jumps there), which a cubic spline of uniform spans is, so the fit
/// at the same parameters closes on it only as the square of the span: eight cubic spans round
/// the boundary circle of radius 10 miss it by 0.11599 mm, 32 spans by 0.00520 mm (each computed on
/// its own, the same least squares as the refit in plain arithmetic; a boundary row of the refit
/// is the fit of that boundary's samples alone). So at 8 × 8 spans and 0.001 mm it is refused
/// past its tolerance, with a bound of at least 0.1159 mm; at 32 spans round and 8 along within
/// 0.05 mm it is rebuilt to a non-rational 35 × 11 net, its bound at least 0.0051 mm and within
/// the tolerance, its seam kept one edge.
#[test]
fn the_issue_s_whole_turn_is_rebuilt_or_refused_with_its_bound() {
    let mut s = Session::default();
    whole_turn(&mut s);
    let why =
        refused(&mut s, json!({"faces": [[15, 0, 10]], "body": "R", "degree": {"u": 3, "v": 3}, "spans": {"u": 8, "v": 8}, "tolerance": 0.001}));
    assert!(why.contains("past_tolerance"), "{why}");
    let bound = refused_bound(&why);
    eprintln!("#34063: the whole turn at 8 x 8 spans: bound {bound:e} mm");
    // the message rounds it to four figures
    assert!(bound >= 0.1159, "{why}");
    let r = run(
        &mut s,
        "surface.rebuild",
        json!({"faces": [[15, 0, 10]], "body": "R", "degree": {"u": 3, "v": 3}, "spans": {"u": 32, "v": 8}, "tolerance": 0.05}),
    );
    let face = &r["faces"][0];
    assert_eq!(face["after"]["count"], json!({"u": 35, "v": 11}), "{r}");
    assert_eq!(face["after"]["degree"], json!({"u": 3, "v": 3}), "{r}");
    let bound = face["bound_mm"].as_f64().unwrap();
    eprintln!("#34063: the whole turn at 32 x 8 spans: bound {bound:e} mm in {} ms", r["ms"]);
    assert!((0.0051..=0.05).contains(&bound), "{r}");
    assert!(r["edges"].as_array().unwrap().iter().any(|e| e["kind"] == "seam"), "{r}");
    let net = run(&mut s, "model.control_net", json!({"body": "R", "face": [15, 0, 10]}));
    assert!(net["weights"].is_null(), "a non-rational net: {net}");
}

/// #34063: the whole turn rebuilt with one straight span along the profile is refused past its
/// tolerance, with its bound. Every point of a straight span between the two end circles (radii
/// 10 and 12) is within radius 12 of the axis (a segment's distance from a line is at most its
/// ends'), while the profile reaches radius 15 at its middle fit point: the refit misses the face
/// by at least 3 mm there, past 1 mm.
#[test]
fn the_whole_turn_with_a_straight_profile_is_past_its_tolerance() {
    let mut s = Session::default();
    whole_turn(&mut s);
    let why = refused(&mut s, json!({"faces": [[15, 0, 10]], "body": "R", "degree": {"u": 3, "v": 1}, "spans": {"u": 8, "v": 1}, "tolerance": 1.0}));
    assert!(why.contains("past_tolerance"), "{why}");
}

/// T7: the lens with a Ø6 hole cut across it: its wall is trimmed, and refused (trimmed).
#[test]
fn a_trimmed_face_is_refused() {
    let mut s = Session::default();
    lens(&mut s);
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Hole"}));
    // the XZ plane's second sketch axis is -Z: the hole's centre is at z = 10
    run(&mut s, "sketch.circle.center", json!({"center": [70, -10], "radius": 3}));
    run(&mut s, "sketch.finish", json!({}));
    let cut = run(&mut s, "solid.extrude", json!({"sketch": "Hole", "through_all": true, "direction": "symmetric", "operation": "cut"}));
    assert_eq!(cut["changed_bodies"], json!(["Lens"]), "{cut}");
    let why = refused(&mut s, json!({"faces": [[70, 8, 15]], "degree": {"u": 3, "v": 1}, "spans": {"u": 4, "v": 1}, "tolerance": 1e-6}));
    assert!(why.contains("trimmed"), "{why}");
}

/// T8: a box's face is a plane, with no net of its own: refused (not_spline).
#[test]
fn a_plane_is_refused() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "center": [0, 0, 5], "body_name": "Block"}));
    let why = refused(&mut s, json!({"faces": [[0, 0, 10]], "degree": {"u": 3, "v": 3}, "spans": {"u": 2, "v": 2}, "tolerance": 0.1}));
    assert!(why.contains("not_spline"), "{why}");
}

/// T10: hostile parameters are refused, each with its own message, and leave the design as it
/// was.
#[test]
fn hostile_rebuild_parameters_are_refused_and_change_nothing() {
    let mut s = Session::default();
    lens(&mut s);
    let features = s.doc.features.len();
    let good = json!({"faces": [LENS_WALL], "degree": {"u": 3, "v": 1}, "spans": {"u": 4, "v": 1}, "tolerance": 0.01});
    let with = |key: &str, v: Value| {
        let mut p = good.clone();
        p[key] = v;
        p
    };
    let mut without_tolerance = good.clone();
    without_tolerance.as_object_mut().unwrap().remove("tolerance");
    for (p, says) in [
        (without_tolerance, "tolerance"),
        (with("tolerance", json!(0)), "tolerance"),
        (with("tolerance", json!(-1)), "tolerance"),
        (with("tolerance", json!(101)), "tolerance"),
        (with("tolerance", json!("1e400")), "tolerance"),
        (with("tolerance", json!("no_such_parameter")), "tolerance"),
        (with("tolerance", json!(true)), "tolerance"),
        (with("degree", json!({"u": 0, "v": 1})), "degree"),
        (with("degree", json!({"u": 17, "v": 1})), "degree"),
        (with("degree", json!({"u": 3})), "degree"),
        (with("degree", json!({"u": 3, "v": 1, "w": 2})), "degree"),
        (with("degree", json!({"u": -1, "v": 1})), "degree"),
        (with("degree", json!({"u": 1e20, "v": 1})), "degree"),
        (with("spans", json!({"u": 0, "v": 1})), "spans"),
        (with("spans", json!({"u": 4095, "v": 1})), "spans"),
        (with("spans", json!({"u": 4294967296u64, "v": 1})), "spans"),
        (with("spans", json!([4, 1])), "spans"),
        (with("faces", json!([])), "faces"),
        (with("faces", json!(vec![LENS_WALL; crate::schema::net_edits::MAX_REBUILD_FACES + 1])), "faces"),
        (with("faces", json!([[1, 2]])), "faces"),
        (with("faces", json!([{"index": 0}])), "faces"),
        (with("faces", json!([{"name": ""}])), "faces"),
        (with("faces", json!("all")), "faces"),
        (with("faces", json!([[1000, 1000, 1000]])), "no face"),
        (with("faces", json!([{"name": "no such face"}])), "face"),
        (with("continuity", json!("g1")), "continuity"),
        (with("continuity", json!(2)), "continuity"),
        (with("body", json!("Nope")), "Nope"),
        (with("body", json!(5)), "body"),
        (with("body", json!("")), "body"),
    ] {
        let why = refused(&mut s, p.clone());
        assert!(why.contains(says), "{p}: {why}");
        assert_eq!(s.doc.features.len(), features, "{p} added a feature");
    }
    // Faces on two bodies.
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "center": [0, 0, 5], "body_name": "Block"}));
    let features = s.doc.features.len();
    let why = refused(&mut s, with("faces", json!([LENS_WALL, [0, 0, 10]])));
    assert!(why.contains("one body"), "{why}");
    assert_eq!(s.doc.features.len(), features);
}

/// solidcraft#32946's review: a bare tolerance is a length in the design's unit, as the
/// contract says. In an inch design, 0.01 is 0.254 mm (and the wall, held exactly by 8 spans, is
/// rebuilt within it), and a bare 5 is 127 mm, past the 100 mm limit, refused.
#[test]
fn a_bare_tolerance_is_in_the_design_s_unit() {
    let mut s = Session::default();
    lens(&mut s);
    let wall = run(&mut s, "model.control_net", json!({"body": "Lens", "face": LENS_WALL}))["face_name"].as_str().unwrap().to_string();
    run(&mut s, "document.units", json!({"units": "in"}));
    let asked = |tolerance: Value| json!({"faces": [{"name": wall}], "degree": {"u": 3, "v": 1}, "spans": {"u": 8, "v": 1}, "tolerance": tolerance});
    let why = refused(&mut s, asked(json!(5)));
    assert!(why.contains("tolerance"), "{why}");
    let r = run(&mut s, "surface.rebuild", asked(json!(0.01)));
    let mm = r["tolerance_mm"].as_f64().unwrap();
    assert!((mm - 0.254).abs() <= 1e-12, "{r}");
}

/// solidcraft#32569's review: a rebuild's report, its certified bound with it, is kept with the
/// saved model. The lens's wall rebuilt to 8 spans, the design written with its saved model and
/// opened again from it: nothing is evaluated (so nothing is proved again), and the rebuild's
/// report is the one the rebuild made, bound for bound.
#[test]
fn a_rebuild_s_report_is_kept_with_the_saved_model() {
    let mut s = Session::default();
    lens(&mut s);
    let r = run(&mut s, "surface.rebuild", json!({"faces": [LENS_WALL], "degree": {"u": 3, "v": 1}, "spans": {"u": 8, "v": 1}, "tolerance": 1e-6}));
    let id = r["feature"].as_u64().unwrap();
    let made = s.model.result(id).and_then(|res| res.state.net_edit_report(id)).cloned().expect("the rebuild's report");
    let saved = s.model.saved(&s.doc).unwrap();
    let bytes = solidcraft_io::write_design_container_with_cache(&s.doc, solidcraft_io::DesignCompression::Fast, None, Some(&saved)).unwrap();
    let (doc, cache) = solidcraft_io::read_design_with_model(&bytes).unwrap();
    let reopened = solidcraft_doc::Model::adopt(&doc, &cache.expect("the saved model")).unwrap();
    assert_eq!(reopened.last_recomputed, 0, "nothing evaluated on open");
    let kept = reopened.result(id).and_then(|res| res.state.net_edit_report(id)).cloned();
    assert_eq!(kept, Some(made));
}

/// T13: the rebuild is one feature that replays: picked by the wall's name and rebuilt to 8
/// spans, whose knots hold the lens's 4 exactly (8 + 3 = 11 control points round), the net is
/// the extrusion's own again after undo (13 x 2, the periodic section as the extrusion clamps
/// it) and 11 x 2 after redo and after a cold reopen, every face keeping its name and the solid
/// its volume.
#[test]
fn a_rebuild_replays_with_its_face_names() {
    let mut s = Session::default();
    lens(&mut s);
    let named = names(&mut s, "Lens");
    let own = count(&mut s, "Lens", LENS_WALL);
    assert_eq!(own, (13, 2), "the extrusion's own net");
    let wall = run(&mut s, "model.control_net", json!({"body": "Lens", "face": LENS_WALL}))["face_name"].as_str().unwrap().to_string();
    let r = run(
        &mut s,
        "surface.rebuild",
        json!({"faces": [{"name": wall}], "degree": {"u": 3, "v": 1}, "spans": {"u": 8, "v": 1}, "tolerance": 1e-6, "name": "Even wall"}),
    );
    assert_eq!(r["faces"][0]["face_name"], json!(wall), "{r}");
    assert_eq!(r["faces"][0]["after"]["count"], json!({"u": 11, "v": 2}), "{r}");
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(count(&mut s, "Lens", LENS_WALL), own);
    run(&mut s, "edit.redo", json!({}));
    assert_eq!(count(&mut s, "Lens", LENS_WALL), (11, 2));
    assert_eq!(names(&mut s, "Lens"), named);
    let mut cold = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    assert_eq!(count(&mut cold, "Lens", LENS_WALL), (11, 2));
    assert!((volume(&cold, "Lens") - 4880.0).abs() <= 1e-6);
    assert_eq!(names(&mut cold, "Lens"), named);
}

/// T14: the lens in a component moved 10 mm along X and turned 30 degrees about Z, rebuilt to 8
/// spans with the component or the root active: picked where it is shown, the wall goes into
/// the component's frame as every face command's pick does, and the net is 11 x 2 there, the
/// extrusion's own 13 x 2 after undo, 11 x 2 after redo and after a cold reopen, the solid
/// keeping its volume.
#[test]
fn a_face_of_a_moved_component_is_rebuilt_where_it_is_shown() {
    for root in [false, true] {
        let mut s = Session::default();
        run(&mut s, "component.create", json!({"name": "LensPart", "grounded": false}));
        lens(&mut s);
        run(&mut s, "component.activate", json!({"component": "root"}));
        let turn = json!({"occurrence": "LensPart:1", "space": "world", "translate": [10, 0, 0], "axis": [0, 0, 1], "angle": "30 deg"});
        run(&mut s, "occurrence.move", turn);
        run(&mut s, "component.activate", json!({"component": "LensPart"}));
        let frame = s.active_component_frame();
        if root {
            run(&mut s, "component.activate", json!({"component": "root"}));
        }
        let at = solidcraft_doc::apply_point(&frame, Vec3::new(LENS_WALL[0], LENS_WALL[1], LENS_WALL[2]));
        let shown = [at.x, at.y, at.z];
        let r = run(&mut s, "surface.rebuild", json!({"faces": [shown], "degree": {"u": 3, "v": 1}, "spans": {"u": 8, "v": 1}, "tolerance": 1e-6}));
        assert_eq!(r["body"], json!("Lens"), "root active {root}: {r}");
        assert_eq!(r["faces"][0]["after"]["count"], json!({"u": 11, "v": 2}), "root active {root}: {r}");
        assert!((volume(&s, "Lens") - 4880.0).abs() <= 1e-6, "root active {root}: {}", volume(&s, "Lens"));
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(count(&mut s, "Lens", shown), (13, 2), "root active {root}");
        run(&mut s, "edit.redo", json!({}));
        assert_eq!(count(&mut s, "Lens", shown), (11, 2), "root active {root}");
        let mut cold = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
        assert_eq!(count(&mut cold, "Lens", shown), (11, 2), "root active {root}");
        assert!((volume(&cold, "Lens") - 4880.0).abs() <= 1e-6);
    }
}

/// T15: a point picks a face of a shown body only. A second lens made on the first's place
/// shares its wall; with the first hidden, the wall picked without a body is the shown lens's.
#[test]
fn a_hidden_body_does_not_take_a_pick() {
    let mut s = Session::default();
    lens(&mut s);
    run(&mut s, "solid.extrude", json!({"sketch": "Lens sketch", "distance": 20, "operation": "new", "body_name": "Shadow"}));
    run(&mut s, "browser.visibility", json!({"items": ["Lens"], "visible": false}));
    let r = run(&mut s, "surface.rebuild", json!({"faces": [LENS_WALL], "degree": {"u": 3, "v": 1}, "spans": {"u": 4, "v": 1}, "tolerance": 1e-6}));
    assert_eq!(r["body"], json!("Shadow"), "{r}");
}

/// T15c: a rebuilt body can be hidden while its rebuild is edited. The sheet through four points
/// holds a clamped cubic of three spans (T2): six points along it and two up. Rebuilt so, hidden,
/// and edited with nothing changed, the feature is the same as before; edited to six spans it has
/// 6 + 3 = 9 points, the same curve with knots put in, so the area stays. The sheet stays hidden all
/// along. It is the same on a moved part, its face given where the part stands. An edit that names
/// no body is still refused, as a pick on screen is.
#[test]
fn a_rebuild_is_edited_while_its_body_is_hidden() {
    for by in [0.0, 100.0] {
        let mut s = Session::default();
        run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
        let curve = spline(&mut s, json!("XY"), "Open", json!([[0, 0], [10, 5], [20, 0], [30, 5]]), false);
        run(&mut s, "surface.extrude", json!({"sketch": "Open", "curves": [curve], "distance": 10, "body_name": "Sheet"}));
        run(&mut s, "component.activate", json!({"component": "root"}));
        if by != 0.0 {
            run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "space": "world", "translate": [by, 0, 0]}));
        }
        run(&mut s, "component.activate", json!({"component": "Part"}));
        let at = [20.0 + by, 0.0, 5.0];
        let area_before = area(&s, "Sheet");
        let asked =
            |spans: u32| json!({"faces": [at], "body": "Sheet", "degree": {"u": 3, "v": 1}, "spans": {"u": spans, "v": 1}, "tolerance": 1e-6});
        let id = run(&mut s, "surface.rebuild", asked(3))["feature"].as_u64().unwrap();
        let kept = serde_json::to_value(s.doc.feature(id).unwrap()).unwrap();
        run(&mut s, "browser.visibility", json!({"items": ["Sheet"], "visible": false}));
        let edit = |params: Value| json!({"feature": id, "command": "surface.rebuild", "params": params});

        run(&mut s, "timeline.redefine", edit(asked(3)));
        assert_eq!(serde_json::to_value(s.doc.feature(id).unwrap()).unwrap(), kept, "moved by {by}: nothing was changed");
        assert_eq!(count(&mut s, "Sheet", at), (6, 2), "moved by {by}");

        run(&mut s, "timeline.redefine", edit(asked(6)));
        assert_eq!(count(&mut s, "Sheet", at), (9, 2), "moved by {by}");
        let area_after = area(&s, "Sheet");
        assert!((area_after - area_before).abs() <= 1e-9 * area_before, "moved by {by}: {area_after} vs {area_before}");
        assert!(!s.body_visible("Sheet"), "moved by {by}: still hidden");

        let mut unnamed = asked(3);
        unnamed.as_object_mut().unwrap().remove("body");
        let e = s.execute("timeline.redefine", &edit(unnamed)).unwrap_err().to_string();
        assert!(e.contains("no face of a shown body"), "moved by {by}: {e}");
        assert_eq!(count(&mut s, "Sheet", at), (9, 2), "moved by {by}: the refused edit changed nothing");
    }
}

/// T15d: a body given by name is the one rebuilt, hidden or not, also where a shown one has a face
/// at the same point; and a point off it is refused by its name.
#[test]
fn a_hidden_body_given_by_name_takes_its_pick() {
    let mut s = Session::default();
    lens(&mut s);
    run(&mut s, "solid.extrude", json!({"sketch": "Lens sketch", "distance": 20, "operation": "new", "body_name": "Shadow"}));
    run(&mut s, "browser.visibility", json!({"items": ["Lens"], "visible": false}));
    let asked = |at: [f64; 3]| json!({"faces": [at], "body": "Lens", "degree": {"u": 3, "v": 1}, "spans": {"u": 4, "v": 1}, "tolerance": 1e-6});
    let off = refused(&mut s, asked([70.0, 8.0, 60.0]));
    assert!(off.contains("no face of `Lens` at [70, 8, 60]"), "{off}");
    let shadow = count(&mut s, "Shadow", LENS_WALL);
    let r = run(&mut s, "surface.rebuild", asked(LENS_WALL));
    assert_eq!(r["body"], json!("Lens"), "{r}");
    // four spans of a cubic round the wall, one straight up it
    assert_eq!(count(&mut s, "Lens", LENS_WALL), (7, 2));
    assert_eq!(count(&mut s, "Shadow", LENS_WALL), shadow, "the shown one is left alone");
}

/// A bar 10 high between two walls 10 apart, its part placed again `dy` along Y: the bodies `Bar`
/// and `Bar (Part:2)`. The wall of curve `s1` goes through (20, 0) and that of `s2`, the same curve
/// 10 further along Y, through (20, 10).
fn two_bars(s: &mut Session, dy: f64) {
    run(s, "component.create", json!({"name": "Part", "grounded": false}));
    run(s, "sketch.create", json!({"plane": "XY", "name": "Section"}));
    run(s, "sketch.spline.fit_point", json!({"points": [[0, 0], [10, 5], [20, 0], [30, 5]]}));
    run(s, "sketch.spline.fit_point", json!({"points": [[0, 10], [10, 15], [20, 10], [30, 15]]}));
    run(s, "sketch.line", json!({"points": [[0, 0], [0, 10]]}));
    run(s, "sketch.line", json!({"points": [[30, 5], [30, 15]]}));
    run(s, "sketch.finish", json!({}));
    run(s, "solid.extrude", json!({"sketch": "Section", "distance": 10, "body_name": "Bar"}));
    run(s, "component.activate", json!({"component": "root"}));
    run(s, "occurrence.copy", json!({"occurrence": "Part:1", "translate": [0, dy, 0]}));
}

/// The rebuild of the bar's walls at `faces`, picked on `body`.
fn bar_walls(faces: &[[f64; 3]], body: &str) -> Value {
    json!({"faces": faces, "body": body, "degree": {"u": 3, "v": 1}, "spans": {"u": 3, "v": 1}, "tolerance": 1e-6})
}

/// The picks a rebuild keeps, in its body's own frame.
fn kept_picks(s: &Session, id: u64) -> Vec<[f64; 3]> {
    match &s.doc.feature(id).unwrap().kind {
        FeatureKind::SurfaceRebuild { faces, .. } => faces.iter().map(|f| [f.0.x, f.0.y, f.0.z]).collect(),
        other => panic!("not a rebuild: {other:?}"),
    }
}

fn same_points(a: &[[f64; 3]], b: &[[f64; 3]]) -> bool {
    a.len() == b.len() && a.iter().flatten().zip(b.iter().flatten()).all(|(x, y)| (x - y).abs() <= 1e-9)
}

/// T15e: where two placements of a part meet, a name picks the wall of the placement it names,
/// whichever of them is hidden. The second bar stands 10 further along Y, so at (20, 10, 5) the
/// first one's `s2` meets the second one's `s1`: (20, 10, 5) and (20, 0, 5) in the bar's own frame.
/// The rebuild edited with nothing changed, both placements hidden by then, stays as it was.
#[test]
fn a_named_placement_keeps_its_pick_where_another_one_meets_it() {
    let (first, second) = ("Bar", "Bar (Part:2)");
    let at = [20.0, 10.0, 5.0];
    let cases: [&[&str]; 4] = [&[], &[first], &[second], &[first, second]];
    for hidden in cases {
        for (name, wall, own) in [(first, ":s2", [20.0, 10.0, 5.0]), (second, ":s1", [20.0, 0.0, 5.0])] {
            let mut s = Session::default();
            two_bars(&mut s, 10.0);
            if !hidden.is_empty() {
                run(&mut s, "browser.visibility", json!({"items": hidden, "visible": false}));
            }
            let r = run(&mut s, "surface.rebuild", bar_walls(&[at], name));
            let face = r["faces"][0]["face_name"].as_str().unwrap_or_default();
            assert!(face.ends_with(wall), "{name} named, {hidden:?} hidden: {r}");
            let id = r["feature"].as_u64().unwrap();
            assert!(same_points(&kept_picks(&s, id), &[own]), "{name} named, {hidden:?} hidden: {:?}", kept_picks(&s, id));

            let kept = serde_json::to_value(s.doc.feature(id).unwrap()).unwrap();
            run(&mut s, "browser.visibility", json!({"items": [first, second], "visible": false}));
            run(&mut s, "timeline.redefine", json!({"feature": id, "command": "surface.rebuild", "params": bar_walls(&[at], name)}));
            let edited = serde_json::to_value(s.doc.feature(id).unwrap()).unwrap();
            assert_eq!(edited, kept, "{name} named, {hidden:?} hidden: nothing was changed");
        }
    }
}

/// T15f: where the placement named has no face at a pick, another placement of the part that has
/// one there takes it, as before; a hidden one only where the part's own name, `Bar`, is given
/// (T15g). The second bar stands 100 along Y: its `s2` at (20, 110, 5) is (20, 10, 5) in the bar's own
/// frame. A point on neither is refused by the bar's name.
#[test]
fn a_pick_off_the_named_placement_is_another_placement_s() {
    let cases: [&[&str]; 3] = [&[], &["Bar"], &["Bar", "Bar (Part:2)"]];
    for hidden in cases {
        let mut s = Session::default();
        two_bars(&mut s, 100.0);
        if !hidden.is_empty() {
            run(&mut s, "browser.visibility", json!({"items": hidden, "visible": false}));
        }
        let off = refused(&mut s, bar_walls(&[[20.0, 50.0, 5.0]], "Bar"));
        assert!(off.contains("no face of `Bar` at [20, 50, 5]"), "{hidden:?} hidden: {off}");
        let r = run(&mut s, "surface.rebuild", bar_walls(&[[20.0, 0.0, 5.0], [20.0, 110.0, 5.0]], "Bar"));
        let picks = kept_picks(&s, r["feature"].as_u64().unwrap());
        assert!(same_points(&picks, &[[20.0, 0.0, 5.0], [20.0, 10.0, 5.0]]), "{hidden:?} hidden: {picks:?}");
        run(&mut s, "edit.undo", json!({}));
        if hidden.is_empty() {
            let r = run(&mut s, "surface.rebuild", bar_walls(&[[20.0, 10.0, 5.0]], "Bar (Part:2)"));
            let picks = kept_picks(&s, r["feature"].as_u64().unwrap());
            assert!(same_points(&picks, &[[20.0, 10.0, 5.0]]), "{picks:?}");
        }
    }
}

/// T15g: a further placement given by its name is the only hidden one that takes a pick. The bars
/// stand as in T15f. At (20, 10, 5) only the first has a wall: with `Bar (Part:2)` named it takes the
/// pick while it is shown and is refused by the name given once it is hidden, for Rebuild and Convert to
/// NURBS, and nothing is added. The second one's own wall, at (20, 110, 5), is found, hidden or not.
#[test]
fn a_hidden_placement_does_not_take_the_pick_of_another_one_named() {
    let (first, second) = ("Bar", "Bar (Part:2)");
    let cases: [(&[&str], bool); 4] = [(&[], true), (&[second], true), (&[first], false), (&[first, second], false)];
    for command in ["surface.rebuild", "surface.convert_to_nurbs"] {
        for (hidden, found) in cases {
            let why = format!("{command}, {hidden:?} hidden");
            let mut s = Session::default();
            two_bars(&mut s, 100.0);
            if !hidden.is_empty() {
                run(&mut s, "browser.visibility", json!({"items": hidden, "visible": false}));
            }
            let asked = |at: [f64; 3]| match command {
                "surface.rebuild" => bar_walls(&[at], second),
                _ => json!({"faces": [at], "body": second}),
            };
            let features = s.doc.features.len();
            let off = s.execute(command, &asked([20.0, 10.0, 5.0]));
            if found {
                off.unwrap_or_else(|e| panic!("{why}: {e}"));
                run(&mut s, "edit.undo", json!({}));
            } else {
                let e = off.expect_err(&why).to_string();
                assert!(e.contains("no face of `Bar (Part:2)` at [20, 10, 5]"), "{why}: {e}");
            }
            assert_eq!(s.doc.features.len(), features, "{why}");
            run(&mut s, command, asked([20.0, 110.0, 5.0]));
        }
    }
}

/// T15b: the body a point picks is decided on the exact faces, not the display meshes. A point
/// exactly on the lens's curved wall lies off the wall's display triangles (by `sag`); a copy of
/// the lens moved half that out along the wall's normal has its mesh nearer the point than the
/// lens's own, but its wall does not hold the point. The lens is the one rebuilt.
#[test]
fn a_point_on_a_curved_face_picks_its_body_not_a_nearer_mesh() {
    // This premise measures display sag; face queries deliberately use the exact surface.
    let mesh_gap = |body: &solidcraft_doc::ModelBody, point: Vec3| {
        let mesh = body.mesh();
        mesh.triangles
            .iter()
            .filter_map(|triangle| mesh.tri(triangle))
            .map(|[a, b, c]| cad_geom::simplify::closest_on_triangle(point, a, b, c).dist(point))
            .min_by(f64::total_cmp)
            .unwrap()
    };
    let mut s = Session::default();
    lens(&mut s);
    // a point on the wall between the fit points (60, 0) and (70, 8), where the mesh cuts the
    // curve's chord, and the wall's outward normal there
    let (on, out, sag) = {
        let world = s.world_state().unwrap();
        let b = world.body("Lens").unwrap();
        let wall = solidcraft_doc::appearance::one_face_at(b, Vec3::new(LENS_WALL[0], LENS_WALL[1], LENS_WALL[2])).unwrap();
        let q = [63.0, 6.0, 10.0];
        let c = b.body.closest_to_point(&[wall], &[], q).unwrap().unwrap();
        let on = Vec3::new(c.to[0], c.to[1], c.to[2]);
        let n = [q[0] - c.to[0], q[1] - c.to[1], q[2] - c.to[2]];
        let len = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
        let sag = mesh_gap(b, on);
        (on, [n[0] / len, n[1] / len, n[2] / len], sag)
    };
    assert!(sag > 1e-5, "the point lies off the wall's display triangles: {sag}");
    run(&mut s, "solid.extrude", json!({"sketch": "Lens sketch", "distance": 20, "operation": "new", "body_name": "Shadow"}));
    let shift = sag / 2.0;
    run(&mut s, "solid.move", json!({"bodies": ["Shadow"], "translate": [out[0] * shift, out[1] * shift, out[2] * shift]}));
    {
        let world = s.world_state().unwrap();
        let mesh = |name: &str| mesh_gap(world.body(name).unwrap(), on);
        assert!(mesh("Shadow") < mesh("Lens"), "the copy's mesh is the nearer: {} against {}", mesh("Shadow"), mesh("Lens"));
    }
    let r = run(
        &mut s,
        "surface.rebuild",
        json!({"faces": [[on.x, on.y, on.z]], "degree": {"u": 3, "v": 1}, "spans": {"u": 4, "v": 1}, "tolerance": 1e-6}),
    );
    assert_eq!(r["body"], json!("Lens"), "{r}");
}

/// T16: a point picked on a shown body is read in that body's own frame, even where a hidden
/// body in another frame lies at the same place. A component's lens, moved 100 back in its own
/// frame and its component 100 on, is shown where a root lens is; with either hidden, the wall
/// picked there is the shown lens's and is rebuilt.
#[test]
fn a_hidden_body_in_another_frame_does_not_move_a_pick() {
    for hide_root in [true, false] {
        let mut s = Session::default();
        run(&mut s, "component.create", json!({"name": "LensPart", "grounded": false}));
        lens(&mut s);
        run(&mut s, "solid.move", json!({"bodies": ["Lens"], "translate": [-100, 0, 0]}));
        run(&mut s, "component.activate", json!({"component": "root"}));
        run(&mut s, "occurrence.move", json!({"occurrence": "LensPart:1", "space": "world", "translate": [100, 0, 0]}));
        spline(&mut s, json!("XY"), "Shadow sketch", json!([[60, 0], [70, 8], [80, 0], [70, -8]]), true);
        run(&mut s, "solid.extrude", json!({"sketch": "Shadow sketch", "distance": 20, "body_name": "Shadow"}));
        let (hidden, shown) = if hide_root { ("Shadow", "Lens") } else { ("Lens", "Shadow") };
        run(&mut s, "browser.visibility", json!({"items": [hidden], "visible": false}));
        let r =
            run(&mut s, "surface.rebuild", json!({"faces": [LENS_WALL], "degree": {"u": 3, "v": 1}, "spans": {"u": 8, "v": 1}, "tolerance": 1e-6}));
        assert_eq!(r["body"], json!(shown), "{hidden} hidden: {r}");
        assert_eq!(r["faces"][0]["after"]["count"], json!({"u": 11, "v": 2}), "{hidden} hidden: {r}");
    }
}

/// A knot edit `c` that is refused: its message.
fn knots_refused(s: &mut Session, c: &str, p: Value) -> String {
    match s.execute(c, &p) {
        Ok(r) => panic!("{c} {p} was not refused: {r}"),
        Err(e) => e.to_string(),
    }
}

/// #26034 step 4: knots inserted into the lens's wall (`lens`: u along the spline, degree 3 on
/// the domain [0, 4]) are Boehm's insertion, so the surface does not move: two more points along
/// u, a bound at roundoff, every edge held where it was or the seam, the volume 4880 mm³. Removing
/// every removable knot then leaves the 7 × 2 net that holds the lens exactly (four even C2
/// spans clamped: 4 + 3), whatever knots the extrusion wrote the wall on, with the volume and the
/// face names as they were. A clamped net of degree p on n points has n − p spans where no inner
/// knot repeats, so 7 × 2 at degree 3 × 1 is 4 spans by 1. Each edit is one undo step, and
/// a cold reopen of the saved design evaluates both again to the same 7 × 2 wall.
#[test]
fn the_lens_wall_s_knots_inserted_then_removed_come_back_to_seven_by_two() {
    let mut s = Session::default();
    lens(&mut s);
    let before = names(&mut s, "Lens");
    let (u, v) = count(&mut s, "Lens", LENS_WALL);
    let r = run(&mut s, "surface.insert_knot", json!({"face": LENS_WALL, "direction": "u", "value": 0.5, "times": 2}));
    let face = &r["faces"][0];
    assert_eq!(face["after"]["count"], json!({"u": u + 2, "v": v}), "{r}");
    assert!(face["bound_mm"].as_f64().unwrap() <= 1e-9, "{r}");
    assert!(r["edges"].as_array().unwrap().iter().all(|e| e["kind"] == "held" || e["kind"] == "seam"), "{r}");
    assert!((volume(&s, "Lens") - 4880.0).abs() <= 1e-6, "{}", volume(&s, "Lens"));
    let r = run(&mut s, "surface.remove_knots", json!({"face": LENS_WALL, "tolerance": 1e-6}));
    assert_eq!(r["faces"][0]["after"]["count"], json!({"u": 7, "v": 2}), "{r}");
    assert!(r["faces"][0]["bound_mm"].as_f64().unwrap() <= 1e-6, "{r}");
    assert!((volume(&s, "Lens") - 4880.0).abs() <= 1e-6, "{}", volume(&s, "Lens"));
    assert_eq!(names(&mut s, "Lens"), before);
    assert_eq!(count(&mut s, "Lens", LENS_WALL), (7, 2));
    assert_eq!(r["faces"][0]["after"]["spans"], json!({"u": 4, "v": 1}), "{r}");
    assert!(r["warning"].is_null(), "{r}");
    // each edit one undo step; both saved and evaluated again from the file alone
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(count(&mut s, "Lens", LENS_WALL), (u + 2, v));
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(count(&mut s, "Lens", LENS_WALL), (u, v));
    run(&mut s, "edit.redo", json!({}));
    run(&mut s, "edit.redo", json!({}));
    assert_eq!(count(&mut s, "Lens", LENS_WALL), (7, 2));
    let mut cold = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    assert_eq!(count(&mut cold, "Lens", LENS_WALL), (7, 2));
    assert!((volume(&cold, "Lens") - 4880.0).abs() <= 1e-6, "{}", volume(&cold, "Lens"));
    assert_eq!(names(&mut cold, "Lens"), before);
}

/// #26034 step 4: a named knot comes out as it went in (0.5 inserted once along u and removed
/// once: the count back, the bound at roundoff), and the refusals say what would work: a knot that
/// is not one of the face's names the nearest, one at an end of its vector the ends, and a face on
/// a rational surface (a revolve) Rebuild Surface.
#[test]
fn a_named_knot_is_removed_and_the_refusals_name_their_cause() {
    let mut s = Session::default();
    lens(&mut s);
    let (u, _) = count(&mut s, "Lens", LENS_WALL);
    run(&mut s, "surface.insert_knot", json!({"face": LENS_WALL, "direction": "u", "value": 0.5}));
    let r = run(&mut s, "surface.remove_knots", json!({"face": LENS_WALL, "knots": [{"direction": "u", "value": 0.5}], "tolerance": 1e-6}));
    assert_eq!(r["faces"][0]["after"]["count"]["u"], json!(u), "{r}");
    assert!(r["faces"][0]["bound_mm"].as_f64().unwrap() <= 1e-9, "{r}");
    // the wall's u knots run from 0 to 4; the refusal names the one inside nearest 0.25, of those
    // model.control_net lists
    let net = run(&mut s, "model.control_net", json!({"body": "Lens", "face": LENS_WALL}));
    let inside: Vec<f64> =
        net["distinct_knots"]["u"].as_array().unwrap().iter().map(|k| k["value"].as_f64().unwrap()).filter(|&k| k > 0.0 && k < 4.0).collect();
    let nearest = inside.iter().copied().min_by(|a, b| (a - 0.25).abs().total_cmp(&(b - 0.25).abs())).unwrap();
    let named = |value: f64| json!({"face": LENS_WALL, "knots": [{"direction": "u", "value": value}], "tolerance": 1e-6});
    let why = knots_refused(&mut s, "surface.remove_knots", named(0.25));
    assert!(why.contains("(not_a_knot)") && why.contains(&format!("the nearest is {nearest} ")), "{why}");
    for value in [0.0, 4.0] {
        let why = knots_refused(&mut s, "surface.insert_knot", json!({"face": LENS_WALL, "direction": "u", "value": value}));
        assert!(why.contains("(knot_outside)") && why.contains("from 0 to 4"), "{why}");
    }
    let curve = spline(&mut s, json!("XY"), "Profile", json!([[10, 0], [14, 5], [12, 10]]), false);
    run(&mut s, "surface.revolve", json!({"sketch": "Profile", "curves": [curve], "axis": "y", "angle": "90 deg", "body_name": "Turned"}));
    let why = knots_refused(&mut s, "surface.insert_knot", json!({"body": "Turned", "face": [14, 5, 0], "direction": "u", "value": 0.5}));
    assert!(why.contains("(rational)") && why.contains("Rebuild Surface"), "{why}");
}

/// A Remove Knots with no knots named asks for no removable knot to be left, so with none to take
/// it leaves the body as it is, with a warning, and a saved one stays good when an edit upstream
/// takes away the knots it took. The lens's wall rebuilt to four even spans is 7 × 2 and needs
/// every knot; 0.5 inserted makes 8 × 2 and the removal gives 7 × 2 back. With the insertion
/// suppressed there is nothing to remove: the removal warns, the wall stays 7 × 2 and the solid
/// 4880 mm³, also after a cold reopen; unsuppressed, it removes again with no warning. A knot
/// named is still refused when it is not there.
#[test]
fn a_removal_with_nothing_to_remove_warns_and_changes_nothing() {
    let mut s = Session::default();
    lens(&mut s);
    run(&mut s, "surface.rebuild", json!({"faces": [LENS_WALL], "degree": {"u": 3, "v": 1}, "spans": {"u": 4, "v": 1}, "tolerance": 1e-6}));
    let r = run(&mut s, "surface.insert_knot", json!({"face": LENS_WALL, "direction": "u", "value": 0.5}));
    assert_eq!(r["faces"][0]["after"]["count"], json!({"u": 8, "v": 2}), "{r}");
    assert_eq!(r["faces"][0]["after"]["spans"], json!({"u": 5, "v": 1}), "{r}");
    let inserted = r["feature"].clone();
    let r = run(&mut s, "surface.remove_knots", json!({"face": LENS_WALL, "tolerance": 1e-6}));
    assert_eq!(r["faces"][0]["after"]["count"], json!({"u": 7, "v": 2}), "{r}");
    let removal = r["feature"].as_u64().unwrap();
    let warned = |s: &Session| {
        let res = s.model.result(removal).unwrap();
        assert!(res.error.is_none(), "{:?}", res.error);
        res.warning.clone().is_some_and(|w| w.contains("no knot of the face can be removed"))
    };
    assert!(!warned(&s));
    run(&mut s, "timeline.suppress", json!({"feature": inserted, "suppressed": true}));
    let mut cold = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    for s in [&mut s, &mut cold] {
        assert!(warned(s));
        assert_eq!(count(s, "Lens", LENS_WALL), (7, 2));
        assert!((volume(s, "Lens") - 4880.0).abs() <= 1e-6, "{}", volume(s, "Lens"));
    }
    // asked for with nothing to remove: the same warning, the net the same before and after
    let r = run(&mut s, "surface.remove_knots", json!({"face": LENS_WALL, "tolerance": 1e-6}));
    assert!(r["warning"].as_str().is_some_and(|w| w.contains("no knot of the face can be removed")), "{r}");
    let face = &r["faces"][0];
    assert_eq!((&face["before"], &face["bound_mm"]), (&face["after"], &json!(0.0)), "{r}");
    assert_eq!(face["after"], json!({"degree": {"u": 3, "v": 1}, "count": {"u": 7, "v": 2}, "spans": {"u": 4, "v": 1}}), "{r}");
    let named = json!({"face": LENS_WALL, "knots": [{"direction": "u", "value": 0.5}], "tolerance": 1e-6});
    let why = knots_refused(&mut s, "surface.remove_knots", named);
    assert!(why.contains("(not_a_knot)"), "{why}");
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "timeline.suppress", json!({"feature": inserted, "suppressed": false}));
    assert!(!warned(&s));
    assert_eq!(count(&mut s, "Lens", LENS_WALL), (7, 2));
}

/// Knots go into converted flat faces one after another, as often as asked: each edit leaves the
/// face, and the converted wall beside it, its surface's whole box (`trimmed: false`), so the next
/// takes it. An 8 mm tall prism on the quadrilateral (3.1, 2.7) (23.3, 4.9) (17.7, 15.1) (5.3, 11.9),
/// 162.7 mm² by the shoelace sum, and one on the triangle with two sides of 20 at 60°, 100√3 mm²: a
/// knot along u and along v of the top and one along u of the wall, then every knot of the top
/// removed (its net 2 × 2 again) and one more. The solid keeps its volume, also after a cold reopen, and
/// a hole of radius 1 drilled through takes 8π mm³ out.
#[test]
fn converted_faces_take_one_knot_edit_after_another() {
    let quadrilateral = json!([[3.1, 2.7], [23.3, 4.9], [17.7, 15.1], [5.3, 11.9]]);
    let triangle = json!([[0, 0], [20, 0], ["20*cos(60)", "20*sin(60)"]]);
    for (what, points, area, wall) in
        [("quadrilateral", quadrilateral, 162.7, [13.2, 3.8, 4.0]), ("triangle", triangle, 100.0 * 3.0_f64.sqrt(), [10.0, 0.0, 4.0])]
    {
        let top = [10.0, 6.0, 8.0];
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY"}));
        run(&mut s, "sketch.line", json!({"points": points, "closed": true}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"distance": 8, "body_name": "P"}));
        convert(&mut s, json!({"faces": [top, wall], "body": "P"}));
        let whole = |s: &mut Session, step: &str| {
            for at in [top, wall] {
                let net = run(s, "model.control_net", json!({"body": "P", "face": at}));
                assert_eq!(net["trimmed"], json!(false), "{what}, {step}: {net}");
            }
            assert!(near(volume(s, "P"), 8.0 * area), "{what}, {step}: {}", volume(s, "P"));
        };
        let insert = |s: &mut Session, at: [f64; 3], direction: &str, part: f64| {
            let net = run(s, "model.control_net", json!({"body": "P", "face": at}));
            let knots: Vec<f64> = serde_json::from_value(net["knots"][direction].clone()).unwrap();
            let value = knots[0] + part * (knots[knots.len() - 1] - knots[0]);
            run(s, "surface.insert_knot", json!({"body": "P", "face": at, "direction": direction, "value": value}));
            whole(s, &format!("{direction} at {part} in {at:?}"));
        };
        insert(&mut s, top, "u", 0.3);
        insert(&mut s, top, "v", 0.3);
        insert(&mut s, wall, "u", 0.6);
        let r = run(&mut s, "surface.remove_knots", json!({"body": "P", "face": top, "tolerance": 1e-6}));
        assert_eq!(r["faces"][0]["after"]["count"], json!({"u": 2, "v": 2}), "{what}: {r}");
        whole(&mut s, "all removed");
        insert(&mut s, top, "u", 0.7);
        let mut cold = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
        whole(&mut cold, "reopened");
        let hole = json!({"base": [10, 6, -1], "radius": 1, "height": 20, "axis": [0, 0, 1], "operation": "cut", "targets": ["P"]});
        run(&mut s, "solid.cylinder", hole);
        let want = 8.0 * (area - std::f64::consts::PI);
        assert!(near(volume(&s, "P"), want), "{what}: {}, not {want}", volume(&s, "P"));
    }
}

/// The lens in a component moved 10 mm along X and turned 30 degrees about Z, a knot inserted
/// and then every removable one removed, with the component or the root active: picked where it
/// is shown, the wall is edited in the component's frame. The insertion adds one point along u;
/// the removal leaves the 7 × 2 net that holds the lens exactly, the solid keeping its 4880 mm³
/// where it is shown; undo, redo and a cold reopen agree.
///
/// Where it is shown, by hand: between two of its points the lens's spline is (70, 0) plus
/// (10 c, 8 s) with c = 1 - 3t²/2 + t³/2 and s = 3t/2 - t³/2, t from 0 to 1, and the other three
/// quarters are its mirror images (the periodic cubic through 1, 0, -1, 0 at whole parameters). The
/// centre is shown at (10 + 70 cos 30°, 70 sin 30°), and along a direction in which the turned axes
/// have the parts a and b the lens reaches the greatest a c + b s from it, where the derivative
/// 3 (a - b) t²/2 - 3 a t + 3 b/2 is zero: a = 10 cos 30°, b = 8 sin 30° along X, a = 10 sin 30°,
/// b = 8 cos 30° along Y. The exact box is compared, not `outline_bounds`: that one is a hull of
/// control points, which a knot edit changes with the face where it was.
#[test]
fn a_face_of_a_moved_component_has_its_knots_edited_where_it_is_shown() {
    let (sin, cos) = (0.5, 0.75_f64.sqrt());
    let reach = |a: f64, b: f64| {
        let t = (a - (a * a - b * (a - b)).sqrt()) / (a - b);
        a * (1.0 - 1.5 * t * t + 0.5 * t * t * t) + b * (1.5 * t - 0.5 * t * t * t)
    };
    let (x, y) = (reach(10.0 * cos, 8.0 * sin), reach(10.0 * sin, 8.0 * cos));
    let (cx, cy) = (10.0 + 70.0 * cos, 70.0 * sin);
    let expected = [cx - x, cy - y, 0.0, cx + x, cy + y, 20.0];
    for root in [false, true] {
        let mut s = Session::default();
        run(&mut s, "component.create", json!({"name": "LensPart", "grounded": false}));
        lens(&mut s);
        run(&mut s, "component.activate", json!({"component": "root"}));
        let turn = json!({"occurrence": "LensPart:1", "space": "world", "translate": [10, 0, 0], "axis": [0, 0, 1], "angle": "30 deg"});
        run(&mut s, "occurrence.move", turn);
        run(&mut s, "component.activate", json!({"component": "LensPart"}));
        let frame = s.active_component_frame();
        if root {
            run(&mut s, "component.activate", json!({"component": "root"}));
        }
        let at = solidcraft_doc::apply_point(&frame, Vec3::new(LENS_WALL[0], LENS_WALL[1], LENS_WALL[2]));
        let shown = [at.x, at.y, at.z];
        let stands = |s: &Session| {
            let b = s.world_state().unwrap().body("Lens").unwrap().body.exact_bounds().unwrap();
            let b = [b.min.x, b.min.y, b.min.z, b.max.x, b.max.y, b.max.z];
            assert!(b.iter().zip(&expected).all(|(a, e)| (a - e).abs() <= 1e-6), "root active {root}: {b:?} {expected:?}");
        };
        stands(&s);
        let (u, v) = count(&mut s, "Lens", shown);
        let r = run(&mut s, "surface.insert_knot", json!({"face": shown, "direction": "u", "value": 0.5}));
        assert_eq!(r["body"], json!("Lens"), "root active {root}: {r}");
        assert_eq!(r["faces"][0]["after"]["count"], json!({"u": u + 1, "v": v}), "root active {root}: {r}");
        let r = run(&mut s, "surface.remove_knots", json!({"face": shown, "tolerance": 1e-6}));
        assert_eq!(r["faces"][0]["after"]["count"], json!({"u": 7, "v": 2}), "root active {root}: {r}");
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(count(&mut s, "Lens", shown), (u + 1, v), "root active {root}");
        run(&mut s, "edit.redo", json!({}));
        let mut cold = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
        for s in [&mut s, &mut cold] {
            assert_eq!(count(s, "Lens", shown), (7, 2), "root active {root}");
            assert!((volume(s, "Lens") - 4880.0).abs() <= 1e-6, "root active {root}: {}", volume(s, "Lens"));
            stands(s);
        }
    }
}

/// #36719's sheet: the control-point cubics (0, 0) (10, 10) (20, -10) (30, 0) at z = 0 and (0, 5)
/// (10, -3) (20, 7) (30, 0) at z = 30 lofted into `Skin`, one face on a net of 4 points along the
/// cubics (degree 3, one span) by 2 across.
fn skin(s: &mut Session) {
    run(s, "construct.plane.offset", json!({"base": "XY", "offset": 30, "name": "Up"}));
    let mut sections = Vec::new();
    for (plane, name, points) in
        [("XY", "S1", json!([[0, 0], [10, 10], [20, -10], [30, 0]])), ("Up", "S2", json!([[0, 5], [10, -3], [20, 7], [30, 0]]))]
    {
        run(s, "sketch.create", json!({"plane": plane, "name": name}));
        let curve = run(s, "sketch.spline.control_point", json!({"points": points}))["curves"][0].clone();
        run(s, "sketch.finish", json!({}));
        sections.push(json!({"sketch": name, "curves": [curve]}));
    }
    run(s, "surface.loft", json!({"sections": sections, "body_name": "Skin"}));
}

/// `Skin`'s net as `model.control_net` reads it.
fn skin_net(s: &mut Session) -> Value {
    run(s, "model.control_net", json!({"body": "Skin", "face": {"index": 0}}))
}

/// Which of u and v runs along the cubics of `Skin`'s net (the one of degree 3), and the middle
/// of its knots.
fn along_the_cubics(net: &Value) -> (&'static str, f64) {
    let along = if net["degree"]["u"] == 3 { "u" } else { "v" };
    assert_eq!(net["degree"][along], json!(3), "{net}");
    let k: Vec<f64> = serde_json::from_value(net["knots"][along].clone()).unwrap();
    (along, 0.5 * (k[0] + k[k.len() - 1]))
}

/// The points of `Skin`'s net on its section at z = 0, by x, and how many it has across.
fn lower_section(net: &Value) -> (Vec<[f64; 3]>, usize) {
    let rows: Vec<Vec<[f64; 3]>> = serde_json::from_value(net["control_points"].clone()).unwrap();
    let all: Vec<[f64; 3]> = rows.into_iter().flatten().collect();
    let mut low: Vec<[f64; 3]> = all.iter().copied().filter(|p| near(p[2], 0.0)).collect();
    low.sort_by(|a, b| a[0].total_cmp(&b[0]));
    let across = all.len() / low.len();
    (low, across)
}

/// The lower cubic with a knot inserted once at its middle, by Boehm: its ends, and the midpoints
/// of its three legs.
const HALVED: [[f64; 3]; 5] = [[0.0, 0.0, 0.0], [5.0, 5.0, 0.0], [15.0, 0.0, 0.0], [25.0, -5.0, 0.0], [30.0, 0.0, 0.0]];

fn is_lower_section(net: &Value, want: &[[f64; 3]]) {
    let (low, across) = lower_section(net);
    assert!(low.len() == want.len() && across == 2, "{} by {across}, not {} by 2: {net}", low.len(), want.len());
    assert!(low.iter().zip(want).all(|(a, b)| a.iter().zip(b).all(|(x, y)| near(*x, *y))), "{low:?}");
}

/// A knot edit of a lofted sheet leaves the face's u and v and its sense as they were (a loft's
/// record uses its face backward, so read back through SMLib they would come out swapped, #36719):
/// a knot inserted along the cubics gives the lower one its halved points, on the same direction,
/// and taking every removable knot out gives the loft's own net back. Undo and a cold reopen agree.
#[test]
fn a_knot_edit_of_a_loft_keeps_its_u_and_v() {
    let mut s = Session::default();
    skin(&mut s);
    let before = skin_net(&mut s);
    let (along, middle) = along_the_cubics(&before);
    let loft = lower_section(&before).0;
    run(&mut s, "surface.insert_knot", json!({"face": [0, 0, 0], "direction": along, "value": middle}));
    let halved = skin_net(&mut s);
    assert_eq!((&halved["degree"], &halved["same_sense"]), (&before["degree"], &before["same_sense"]), "{halved}");
    is_lower_section(&halved, &HALVED);
    run(&mut s, "surface.remove_knots", json!({"face": [0, 0, 0], "tolerance": 1e-6}));
    let mut cold = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    for s in [&mut s, &mut cold] {
        let back = skin_net(s);
        for key in ["degree", "count", "same_sense"] {
            assert_eq!(back[key], before[key], "{key}: {back}");
        }
        is_lower_section(&back, &loft);
    }
    run(&mut s, "edit.undo", json!({}));
    is_lower_section(&skin_net(&mut s), &HALVED);
}

/// The Rebuilds of the design as releases before `keeps_directions` saved them: they hand a loft's
/// face back with its u and v swapped and its sense turned (#36719).
fn rebuilds_saved_before(s: &mut Session) {
    let mut doc = solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap();
    let mut found = 0;
    for f in &mut doc.features {
        if let solidcraft_doc::FeatureKind::SurfaceRebuild { keeps_directions, .. } = &mut f.kind {
            *keeps_directions = false;
            found += 1;
        }
    }
    assert!(found > 0, "no Rebuild");
    *s = Session::new(doc);
}

/// A Rebuild to the same net and a knot edit after it both leave a loft's u, v and sense as they
/// were: the knot goes in along the loft's own direction at the loft's own value and gives the
/// lower cubic its halved points, and an Edit Face after them names its point (the third along the
/// cubics, (15, 0, 0)) on that same net. With the Rebuild as older releases saved it, the face it
/// hands on is swapped and turned, and a knot named on it keeps those.
#[test]
fn a_knot_edit_after_a_rebuild_keeps_the_loft_s_u_and_v() {
    let mut s = Session::default();
    skin(&mut s);
    let loft = skin_net(&mut s);
    let (along, middle) = along_the_cubics(&loft);
    let rebuild =
        json!({"body": "Skin", "faces": [[0, 0, 0]], "degree": loft["degree"], "spans": {"u": 1, "v": 1}, "tolerance": 0.001, "name": "First"});
    run(&mut s, "surface.rebuild", rebuild);
    run(&mut s, "surface.insert_knot", json!({"face": [0, 0, 0], "direction": along, "value": middle}));
    let halved = skin_net(&mut s);
    assert_eq!((&halved["degree"], &halved["same_sense"]), (&loft["degree"], &loft["same_sense"]), "{halved}");
    is_lower_section(&halved, &HALVED);
    let low = if near(halved["control_points"][0][0][2].as_f64().unwrap(), 0.0) { 0 } else { 1 };
    let at = if along == "v" { [low, 2] } else { [2, low] };
    run(&mut s, "surface.edit_face", json!({"face": [0, 0, 0], "body": "Skin", "moves": [{"at": at, "by": [0, 1, 0]}]}));
    let edited = skin_net(&mut s);
    assert_eq!((&edited["degree"], &edited["same_sense"]), (&loft["degree"], &loft["same_sense"]), "{edited}");
    let mut moved = HALVED;
    moved[2][1] += 1.0;
    is_lower_section(&edited, &moved);

    let mut s = Session::default();
    skin(&mut s);
    let rebuild = json!({"body": "Skin", "faces": [[0, 0, 0]], "degree": loft["degree"], "spans": {"u": 1, "v": 1}, "tolerance": 0.001});
    run(&mut s, "surface.rebuild", rebuild);
    rebuilds_saved_before(&mut s);
    let handed_on = skin_net(&mut s);
    assert_ne!((&handed_on["degree"], &handed_on["same_sense"]), (&loft["degree"], &loft["same_sense"]), "{handed_on}");
    let (across, middle) = along_the_cubics(&handed_on);
    assert_ne!(across, along);
    run(&mut s, "surface.insert_knot", json!({"face": [0, 0, 0], "direction": across, "value": middle}));
    let halved = skin_net(&mut s);
    assert_eq!((&halved["degree"], &halved["same_sense"]), (&handed_on["degree"], &handed_on["same_sense"]), "{halved}");
    is_lower_section(&halved, &HALVED);
}

/// A saved knot stays along the cubics whatever an edit before it does to the face's u and v: a
/// Rebuild to the same net, which keeps them, or gives a loft's face back swapped as older
/// releases saved it (#36719), suppressed after the knot was named on it, or put before a knot
/// named on the loft; and a Reverse Normal, which turns the sense and keeps u and v, suppressed. Each time the lower cubic has its halved points and
/// two sections across, not five points across and four along; and a named removal after it
/// takes the same knot out again.
#[test]
fn a_saved_knot_stays_along_its_direction_when_an_edit_before_it_changes() {
    let same_net = |s: &mut Session| {
        let net = skin_net(s);
        let spans = json!({"u": 1, "v": 1});
        run(
            s,
            "surface.rebuild",
            json!({"body": "Skin", "faces": [[0, 0, 0]], "degree": net["degree"], "spans": spans, "tolerance": 0.001, "name": "First"}),
        );
    };
    let same_net_saved_before = |s: &mut Session| {
        same_net(s);
        rebuilds_saved_before(s);
    };
    let reverse = |s: &mut Session| {
        run(s, "surface.reverse_normal", json!({"body": "Skin", "name": "First"}));
    };
    let insert = |s: &mut Session| {
        let net = skin_net(s);
        let (along, middle) = along_the_cubics(&net);
        run(s, "surface.insert_knot", json!({"face": [0, 0, 0], "direction": along, "value": middle}));
        (along, middle)
    };
    let clean = |s: &Session, what: &str| {
        for r in &s.model.results {
            assert!(r.error.is_none(), "{what}: {:?}", r.error);
        }
    };
    for (what, first) in [("rebuild", &same_net as &dyn Fn(&mut Session)), ("rebuild saved before", &same_net_saved_before), ("reverse", &reverse)] {
        // the edit before, suppressed and back
        let mut s = Session::default();
        skin(&mut s);
        let loft = lower_section(&skin_net(&mut s)).0;
        first(&mut s);
        insert(&mut s);
        is_lower_section(&skin_net(&mut s), &HALVED);
        for suppressed in [true, false] {
            run(&mut s, "timeline.suppress", json!({"feature": "First", "suppressed": suppressed}));
            clean(&s, what);
            is_lower_section(&skin_net(&mut s), &HALVED);
        }
        // a named removal of the same knot, the edit before suppressed again
        let net = skin_net(&mut s);
        let (along, middle) = along_the_cubics(&net);
        run(&mut s, "surface.remove_knots", json!({"face": [0, 0, 0], "knots": [{"direction": along, "value": middle}], "tolerance": 1e-6}));
        run(&mut s, "timeline.suppress", json!({"feature": "First", "suppressed": true}));
        clean(&s, what);
        is_lower_section(&skin_net(&mut s), &loft);
        // the edit put before a knot named on the loft itself
        let mut s = Session::default();
        skin(&mut s);
        insert(&mut s);
        let at = s.doc.features.len() - 1;
        run(&mut s, "timeline.rollback", json!({"position": at}));
        first(&mut s);
        run(&mut s, "timeline.rollback", json!({"position": "end"}));
        clean(&s, what);
        is_lower_section(&skin_net(&mut s), &HALVED);
    }
}

/// `Skin` as a bicubic patch on 30 x 30 mm, one span each way with one point 5 mm up, u along x and
/// v along y, both from 0 to 1.
fn patch(s: &mut Session) {
    let points: Vec<Vec<[f64; 3]>> =
        (0..4).map(|i| (0..4).map(|j| [10.0 * f64::from(i), 10.0 * f64::from(j), if (i, j) == (1, 2) { 5.0 } else { 0.0 }]).collect()).collect();
    let made = run(s, "surface.from_net", json!({"net": {"control_points": points, "degree": {"u": 3, "v": 3}}, "body_name": "Skin"}));
    assert_eq!(made["body"], json!("Skin"), "{made}");
}

/// The rebuild of `Skin` to a bicubic net of `spans`, exact for a patch of one span each way.
fn patch_spans([u, v]: [u32; 2]) -> Value {
    json!({"body": "Skin", "faces": [[0, 0, 0]], "degree": {"u": 3, "v": 3}, "spans": {"u": u, "v": v}, "tolerance": 0.001})
}

/// A knot edit saved on a patch follows it through a Rebuild and a Reverse Normal before it,
/// suppressed one by one and both: neither swaps anything here, so the knot stays along u, on the
/// net of two spans each way (6 x 5 points) or of one (5 x 4).
#[test]
fn a_saved_knot_on_a_net_changed_and_turned_over_stays_along_its_direction() {
    let mut s = Session::default();
    patch(&mut s);
    let mut spans = patch_spans([2, 2]);
    spans["name"] = json!("Refine");
    run(&mut s, "surface.rebuild", spans);
    run(&mut s, "surface.reverse_normal", json!({"body": "Skin", "name": "Turn"}));
    let id = run(&mut s, "surface.insert_knot", json!({"face": [0, 0, 0], "direction": "u", "value": 0.25}))["feature"].as_u64().unwrap();
    assert_eq!(skin_net(&mut s)["count"], json!({"u": 6, "v": 5}));
    for (feature, suppressed, [u, v]) in [("Turn", true, [6, 5]), ("Refine", true, [5, 4]), ("Turn", false, [5, 4]), ("Refine", false, [6, 5])] {
        run(&mut s, "timeline.suppress", json!({"feature": feature, "suppressed": suppressed}));
        let error = s.model.result(id).unwrap().error.clone();
        assert!(error.is_none(), "{feature} {suppressed}: {error:?}");
        assert_eq!(skin_net(&mut s)["count"], json!({"u": u, "v": v}), "{feature} {suppressed}");
    }
}

/// How many points the net of `body`'s one face has along each of `sides`, two vectors from one
/// corner of the net to the next: each is matched to the side of the net nearest its line, so it
/// doesn't matter which of the two the net calls u. Of a body of two faces, the first with a point
/// off the plane z = 0.
fn points_along(s: &mut Session, body: &str, sides: [[f64; 3]; 2]) -> [usize; 2] {
    let faces = s.model.state().body(body).unwrap().body.face_count();
    let net = (0..faces)
        .filter_map(|index| s.execute("model.control_net", &json!({"body": body, "face": {"index": index}})).ok())
        .find(|net| net["control_points"].as_array().unwrap().iter().flat_map(|r| r.as_array().unwrap()).any(|p| !near(p[2].as_f64().unwrap(), 0.0)))
        .unwrap();
    let rows: Vec<Vec<[f64; 3]>> = serde_json::from_value(net["control_points"].clone()).unwrap();
    assert_eq!(net["count"], json!({"u": rows.len(), "v": rows[0].len()}));
    let corner = rows[0][0];
    let along = |p: [f64; 3], side: [f64; 3]| {
        let d = [0, 1, 2].map(|i| p[i] - corner[i]);
        let dot = |a: [f64; 3], b: [f64; 3]| a.iter().zip(b).map(|(x, y)| x * y).sum::<f64>();
        dot(d, side).abs() / (dot(d, d) * dot(side, side)).sqrt()
    };
    let (u, v) = (rows[rows.len() - 1][0], rows[0][rows[0].len() - 1]);
    let kept = along(u, sides[0]) + along(v, sides[1]) > along(u, sides[1]) + along(v, sides[0]);
    if kept { [rows.len(), rows[0].len()] } else { [rows[0].len(), rows.len()] }
}

fn suppress(s: &mut Session, feature: &str, suppressed: bool) {
    run(s, "timeline.suppress", json!({"feature": feature, "suppressed": suppressed}));
}

/// The design with its Rebuilds as one saved before they kept a face's directions: each hands a sheet's
/// backward face back with u and v swapped and its sense turned (#36719). That is the swap itself, as
/// a Trim or an Extend still makes it. `Skin`'s sense says that they swap here.
#[track_caller]
fn rebuilds_swap(s: &Session) -> Session {
    let mut older = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    rebuilds_saved_before(&mut older);
    let sense = |s: &Session| crate::kernel::nets::face_net(&s.model.state().body("Skin").unwrap().body, 0, usize::MAX).unwrap().same_sense;
    assert_ne!(sense(&older), sense(s), "the Rebuilds swap nothing here");
    older
}

/// Inserts a knot at 0.342 on `body`, picked at `at`, along the first of `sides`: along u or v,
/// whichever makes the points along them `want`. Its feature's id.
#[track_caller]
fn insert_along(s: &mut Session, body: &str, at: Value, sides: [[f64; 3]; 2], want: [usize; 2]) -> u64 {
    for along in ["u", "v"] {
        let made = run(s, "surface.insert_knot", json!({"body": body, "face": at, "direction": along, "value": 0.342}));
        if points_along(s, body, sides) == want {
            return made["feature"].as_u64().unwrap();
        }
        run(s, "edit.undo", json!({}));
    }
    panic!("neither direction gives {want:?} points");
}

/// The knot edit `id` is refused by name.
#[track_caller]
fn is_refused(s: &Session, id: u64, what: &str) {
    let why = s.model.result(id).unwrap().error.clone().unwrap_or_else(|| panic!("{what}: not refused"));
    assert!(why.contains("(net_turned)"), "{what}: {why}");
}

/// The design with what its knot edits keep of the sides and of the body's own directions taken
/// out, as one saved before they were kept.
fn saved_before(s: &Session) -> Session {
    let mut design: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    let mut taken = 0;
    for f in design["features"].as_array_mut().unwrap() {
        if let Some(on) = f.get_mut("made_on").and_then(Value::as_object_mut) {
            assert!(on.remove("own").is_some() && on.remove("turned_over").is_some(), "{on:?}");
            taken += 1;
        }
    }
    assert!(taken > 0, "no knot edit in {design}");
    Session::new(solidcraft_doc::Document::from_json(&design.to_string()).unwrap())
}

/// #42447's first sheet: a bicubic net whose u and v are about 12 degrees apart at each corner.
/// Rebuilt to two spans each way it has 5 x 5 points, and a knot along the side to (103.7, 0, 0.1)
/// makes that side 6. A Reverse Normal before the Rebuild, which makes a Rebuild of an older design
/// swap u and v and a new one not, is switched on after the knot was put in, or off: the knot stays
/// along its side, picked at each of the four corners. In a design that kept neither the sides nor the
/// body's own directions it may be refused by name instead, never put in along the other side.
#[test]
fn a_saved_knot_at_an_acute_corner_stays_along_its_side() {
    let points = json!([
        [[0, 0, 0], [33.82295, 7.18929, 3.624], [67.64589, 14.37858, 0.2002], [101.46884, 21.56787, 1.228]],
        [[34.57857, 0, 1.9414], [68.40152, 6.48711, 4.1227], [102.22446, 14.47811, 3.3782], [136.04741, 21.56787, 4.1256]],
        [[69.15714, 0, 5.0117], [102.98009, 6.86431, 4.8208], [136.80304, 13.44452, 1.5503], [170.62598, 21.56787, 3.2393]],
        [[103.73571, 0, 0.0902], [137.55866, 7.18929, 4.9856], [171.38161, 14.37858, 1.8997], [205.20455, 21.56787, 2.5589]]
    ]);
    let sides = [[103.73571, 0.0, 0.0902], [101.46884, 21.56787, 1.228]];
    for (corner, swaps) in [[0, 0], [0, 3], [3, 0], [3, 3]].into_iter().flat_map(|c| [(c, false), (c, true)]) {
        for made_turned in [false, true] {
            let what = format!("at {corner:?}, made with it turned {made_turned}, a Rebuild that swaps {swaps}");
            let mut s = Session::default();
            run(&mut s, "surface.from_net", json!({"net": {"control_points": points, "degree": {"u": 3, "v": 3}}, "body_name": "Skin"}));
            run(&mut s, "surface.reverse_normal", json!({"body": "Skin", "name": "Turn"}));
            let mut rebuild = patch_spans([2, 2]);
            rebuild["tolerance"] = json!(0.01);
            run(&mut s, "surface.rebuild", rebuild);
            if swaps {
                s = rebuilds_swap(&s);
            }
            suppress(&mut s, "Turn", !made_turned);
            assert_eq!(points_along(&mut s, "Skin", sides), [5, 5], "{what}");
            insert_along(&mut s, "Skin", points[corner[0]][corner[1]].clone(), sides, [6, 5]);
            let mut before = saved_before(&s);
            for (kept, s) in [(true, &mut s), (false, &mut before)] {
                for turned in [!made_turned, made_turned] {
                    suppress(s, "Turn", !turned);
                    let error = s.model.results.iter().find_map(|r| r.error.clone());
                    let want = match error {
                        None => [6, 5],
                        Some(why) => {
                            assert!(!kept && turned != made_turned && why.contains("(net_turned)"), "{what}, kept {kept}, turned {turned}: {why}");
                            [5, 5]
                        }
                    };
                    assert_eq!(points_along(s, "Skin", sides), want, "{what}, kept {kept}, turned {turned}");
                }
            }
        }
    }
}

/// #42447's second case: the 30 x 30 patch with a Move and a Reverse Normal before its Rebuild,
/// each on or off when the knot is put in and each switched after. The Move turns the body about
/// its corner at the origin, by 60 and 90 degrees and upside down: about u, about v and about the
/// line midway between them, which alone runs u and v as a swap does. An inserted knot along the
/// side that starts to (30, 0, 0) makes it 6 points of 5; the rebuilt knot removed there makes it 4.
/// It is that side always, never the other and never refused, with a Rebuild that swaps u and v under
/// the Reverse Normal, as an older design's does, and with one that doesn't.
#[test]
fn a_saved_knot_follows_a_body_turned_and_reversed() {
    let half = 0.75_f64.sqrt();
    // the axis, the angle, and where (1, 0, 0) and (0, 1, 0) go
    let turns = [
        ([0, 0, 1], "60 deg", [[0.5, half, 0.0], [-half, 0.5, 0.0]]),
        ([0, 0, 1], "90 deg", [[0.0, 1.0, 0.0], [-1.0, 0.0, 0.0]]),
        ([1, 0, 0], "180 deg", [[1.0, 0.0, 0.0], [0.0, -1.0, 0.0]]),
        ([0, 1, 0], "180 deg", [[-1.0, 0.0, 0.0], [0.0, 1.0, 0.0]]),
        ([1, 1, 0], "180 deg", [[0.0, 1.0, 0.0], [1.0, 0.0, 0.0]]),
        ([1, 1, 1], "120 deg", [[0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]),
    ];
    let states = [[false, false], [true, false], [false, true], [true, true]];
    for ((axis, angle, moved), swaps) in turns.into_iter().flat_map(|turn| [(turn, false), (turn, true)]) {
        for insert in [true, false] {
            for made in states {
                let what = format!("{angle} about {axis:?}, insert {insert}, made {made:?}, a Rebuild that swaps {swaps}");
                let mut s = Session::default();
                patch(&mut s);
                run(&mut s, "solid.move", json!({"bodies": ["Skin"], "axis": axis, "angle": angle, "name": "Swing"}));
                run(&mut s, "surface.reverse_normal", json!({"body": "Skin", "name": "Turn"}));
                run(&mut s, "surface.rebuild", patch_spans([2, 2]));
                if swaps {
                    s = rebuilds_swap(&s);
                }
                let set = |s: &mut Session, [swing, turn]: [bool; 2]| {
                    suppress(s, "Swing", !swing);
                    suppress(s, "Turn", !turn);
                    if swing { moved } else { [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0]] }
                };
                let sides = set(&mut s, made);
                assert_eq!(points_along(&mut s, "Skin", sides), [5, 5], "{what}");
                let edit = |s: &mut Session, along: &str| {
                    if insert {
                        run(s, "surface.insert_knot", json!({"face": [0, 0, 0], "direction": along, "value": 0.342}));
                    } else {
                        let knots = json!([{"direction": along, "value": 0.5}]);
                        run(s, "surface.remove_knots", json!({"face": [0, 0, 0], "knots": knots, "tolerance": 1e-6}));
                    }
                };
                let want = if insert { [6, 5] } else { [4, 5] };
                edit(&mut s, "u");
                if points_along(&mut s, "Skin", sides) != want {
                    run(&mut s, "edit.undo", json!({}));
                    edit(&mut s, "v");
                }
                assert_eq!(points_along(&mut s, "Skin", sides), want, "{what}");
                for now in states {
                    let sides = set(&mut s, now);
                    for r in &s.model.results {
                        assert!(r.error.is_none(), "{what}, now {now:?}: {:?}", r.error);
                    }
                    assert_eq!(points_along(&mut s, "Skin", sides), want, "{what}, now {now:?}");
                }
            }
        }
    }
}

/// The second case in a design that kept neither the sides nor the body's own directions, its Rebuild
/// one that swaps. The body turned 30 degrees runs nearer its old directions than half the angle between
/// them, so the knot follows it; turned 60 degrees it does not, and is refused by name. With the
/// Reverse Normal as well u and v are swapped, and it is refused at both, never put in along the other side.
#[test]
fn a_saved_knot_that_kept_no_side_is_refused_on_a_body_turned_and_reversed() {
    let half = 0.75_f64.sqrt();
    for (angle, sides, told) in [("30 deg", [[half, 0.5, 0.0], [-0.5, half, 0.0]], true), ("60 deg", [[0.5, half, 0.0], [-half, 0.5, 0.0]], false)] {
        let mut s = Session::default();
        patch(&mut s);
        run(&mut s, "solid.move", json!({"bodies": ["Skin"], "axis": [0, 0, 1], "angle": angle, "name": "Swing"}));
        run(&mut s, "surface.reverse_normal", json!({"body": "Skin", "name": "Turn"}));
        run(&mut s, "surface.rebuild", patch_spans([2, 2]));
        let mut s = rebuilds_swap(&s);
        suppress(&mut s, "Swing", true);
        suppress(&mut s, "Turn", true);
        let id = insert_along(&mut s, "Skin", json!([0, 0, 0]), [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0]], [6, 5]);
        let mut s = saved_before(&s);
        assert!(s.model.result(id).unwrap().error.is_none(), "{angle}");
        suppress(&mut s, "Swing", false);
        if told {
            assert!(s.model.result(id).unwrap().error.is_none(), "{angle}");
            assert_eq!(points_along(&mut s, "Skin", sides), [6, 5], "{angle}");
        } else {
            is_refused(&s, id, angle);
        }
        suppress(&mut s, "Turn", false);
        is_refused(&s, id, angle);
        assert_eq!(points_along(&mut s, "Skin", sides), [5, 5], "{angle}");
    }
}

/// A knot on the mirrored copy of the patch, mirrored in x = 0 after its Rebuild: the copy's side
/// starts to (-30, 0, 0). A Reverse Normal of the sheet it copies is switched on before the Rebuild,
/// or off. The knot stays along that side; where the Rebuild swaps u and v by it, as an older design's
/// does, the copy doesn't say how its source was turned, and the knot is refused by name.
#[test]
fn a_saved_knot_on_a_mirrored_copy_stays_along_its_side_or_is_refused() {
    let sides = [[-1.0, 0.0, 0.0], [0.0, 1.0, 0.0]];
    for (made_turned, swaps) in [(false, false), (true, false), (false, true), (true, true)] {
        let mut s = Session::default();
        patch(&mut s);
        run(&mut s, "surface.reverse_normal", json!({"body": "Skin", "name": "Turn"}));
        run(&mut s, "surface.rebuild", patch_spans([2, 2]));
        run(&mut s, "solid.mirror", json!({"bodies": ["Skin"], "plane": "YZ"}));
        if swaps {
            s = rebuilds_swap(&s);
        }
        let copy = s.model.state().bodies.iter().map(|b| b.name.clone()).find(|n| n != "Skin").unwrap();
        suppress(&mut s, "Turn", !made_turned);
        let id = insert_along(&mut s, &copy, json!([-30, 0, 0]), sides, [6, 5]);
        for turned in [made_turned, !made_turned, made_turned] {
            suppress(&mut s, "Turn", !turned);
            let what = format!("made {made_turned}, now {turned}, a Rebuild that swaps {swaps}");
            let want = if swaps && turned != made_turned {
                is_refused(&s, id, &what);
                [5, 5]
            } else {
                assert!(s.model.result(id).unwrap().error.is_none(), "{what}: {:?}", s.model.result(id));
                [6, 5]
            };
            assert_eq!(points_along(&mut s, &copy, sides), want, "{what}");
            assert_eq!(points_along(&mut s, "Skin", sides), [5, 5], "{what}");
        }
    }
}

/// A Reverse Normal before the Rebuild is switched on and the Rebuild's spans are traded in the
/// same go, 2 x 1 to 1 x 2: with a Rebuild that swaps u and v by it, as an older design's does, the net
/// reads as it did though they were swapped, so the knot is refused by name; with one of the two alone
/// it stays. The rebuilt patch has a points along x and b along y; the knot along x makes them a + 1
/// and b, whichever net it is on, and with a new Rebuild always.
#[test]
fn a_saved_knot_is_never_put_in_the_other_way_when_u_and_v_are_swapped_and_their_spans_traded() {
    let sides = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0]];
    for swaps in [false, true] {
        let mut s = Session::default();
        patch(&mut s);
        run(&mut s, "surface.reverse_normal", json!({"body": "Skin", "name": "Turn"}));
        let rebuild = run(&mut s, "surface.rebuild", patch_spans([2, 1]))["feature"].clone();
        if swaps {
            s = rebuilds_swap(&s);
        }
        suppress(&mut s, "Turn", true);
        assert_eq!(points_along(&mut s, "Skin", sides), [5, 4]);
        run(&mut s, "surface.insert_knot", json!({"face": [0, 0, 0], "direction": "u", "value": 0.25, "name": "K"}));
        assert_eq!(points_along(&mut s, "Skin", sides), [6, 4]);
        for (turned, spans) in [(true, [1, 2]), (true, [2, 1]), (false, [1, 2]), (false, [2, 1])] {
            let what = format!("turned {turned}, {spans:?}, a Rebuild that swaps {swaps}");
            suppress(&mut s, "Turn", !turned);
            run(&mut s, "timeline.redefine", json!({"feature": rebuild, "command": "surface.rebuild", "params": patch_spans(spans)}));
            suppress(&mut s, "K", true);
            let [a, b] = points_along(&mut s, "Skin", sides);
            assert_eq!(a + b, 9, "{what}");
            suppress(&mut s, "K", false);
            if swaps && turned && spans == [1, 2] {
                let id = s.doc.features.iter().find(|f| f.name == "K").unwrap().id;
                is_refused(&s, id, &what);
                continue;
            }
            for r in &s.model.results {
                assert!(r.error.is_none(), "{what}: {:?}", r.error);
            }
            assert_eq!(points_along(&mut s, "Skin", sides), [a + 1, b], "{what}");
        }
    }
}

/// `Skin` as a loft through `sections` cubics, the same one 1 mm further along y on each and `rise`
/// further up: through four, 4 x 4 points and cubic both ways; through three, 3 across and 4 along
/// them. Its feature, and its parameters with the sections reversed.
fn risen_loft(s: &mut Session, sections: i32) -> (Value, Value) {
    run(s, "parameters.add", json!({"name": "rise", "expression": "10 mm"}));
    let mut through = Vec::new();
    for i in 0..sections {
        let (sketch, plane) = (format!("S{i}"), if i == 0 { "XY".to_string() } else { format!("P{i}") });
        if i > 0 {
            run(s, "construct.plane.offset", json!({"base": "XY", "offset": format!("{i} * rise"), "name": plane}));
        }
        run(s, "sketch.create", json!({"plane": plane, "name": sketch}));
        let points = json!([[0, i], [10, 10 + i], [20, i - 10], [30, i]]);
        let curve = run(s, "sketch.spline.control_point", json!({"points": points}))["curves"][0].clone();
        run(s, "sketch.finish", json!({}));
        through.push(json!({"sketch": sketch, "curves": [curve]}));
    }
    let made = run(s, "surface.loft", json!({"sections": through.clone(), "body_name": "Skin"}));
    through.reverse();
    (made["feature"].clone(), json!({"sections": through, "body_name": "Skin"}))
}

/// A loft turned the other way round turns its face's sense by itself, with no swap and no Reverse
/// Normal: its sections put below the first instead of above it, or picked in the reverse order. The
/// sense alone is no word for a swap: the knot is refused by name, never put in along the other
/// direction. An older Rebuild after the loft swaps u and v of the one and not of the other, and the
/// sense then reads the same: refused as well, on a net of 5 x 5 points, which is the same both ways,
/// and on one of 5 x 4. Set back, the knot is where it was.
#[test]
fn a_saved_knot_on_a_loft_turned_the_other_way_round_is_never_put_in_the_other_way() {
    // no Rebuild, or its spans and whether it swaps
    for rebuild in [None, Some(([2, 2], true)), Some(([1, 2], true)), Some(([2, 2], false))] {
        for way in ["u", "v"] {
            for insert in [true, false] {
                if !insert && rebuild.is_none_or(|(spans, _)| spans != [2, 2]) {
                    continue; // no knot to remove along both
                }
                let what = format!("{rebuild:?}, along {way}, insert {insert}");
                let mut s = Session::default();
                let (loft, reversed) = risen_loft(&mut s, 4);
                assert_eq!(skin_net(&mut s)["count"], json!({"u": 4, "v": 4}));
                if let Some((spans, swaps)) = rebuild {
                    run(&mut s, "surface.rebuild", patch_spans(spans));
                    if swaps {
                        s = rebuilds_swap(&s);
                    }
                }
                let plain = lower_section(&skin_net(&mut s));
                let id = if insert {
                    run(&mut s, "surface.insert_knot", json!({"face": [0, 0, 0], "direction": way, "value": 0.342}))
                } else {
                    let knots = json!([{"direction": way, "value": 0.5}]);
                    run(&mut s, "surface.remove_knots", json!({"face": [0, 0, 0], "knots": knots, "tolerance": 1e-6}))
                }["feature"]
                    .as_u64()
                    .unwrap();
                let made = lower_section(&skin_net(&mut s));
                assert!((made.0.len(), made.1) != (plain.0.len(), plain.1), "{what}");
                for reorder in [false, true] {
                    if reorder {
                        run(&mut s, "timeline.redefine", json!({"feature": loft, "command": "surface.loft", "params": reversed}));
                    } else {
                        run(&mut s, "parameters.change", json!({"name": "rise", "expression": "-10 mm"}));
                    }
                    is_refused(&s, id, &format!("{what}, reorder {reorder}"));
                    run(&mut s, "edit.undo", json!({}));
                    assert!(s.model.result(id).unwrap().error.is_none(), "{what}: {:?}", s.model.result(id));
                    let back = lower_section(&skin_net(&mut s));
                    assert_eq!((back.0.len(), back.1), (made.0.len(), made.1), "{what}, reorder {reorder}");
                }
            }
        }
    }
}

/// The loft through three sections put below the first instead of above it, and turned a quarter in the
/// plane of its first cubic's length and its height by an Align: the loft turns the sense and the Align
/// makes the directions read as a swap's, but the net is 3 x 4 as it was, so nothing was swapped. The
/// knot is refused by name, never put in along the other direction; set back, it is as it was.
#[test]
fn a_saved_knot_is_refused_where_a_turned_loft_reads_as_swapped_but_its_net_does_not() {
    for (angle, way) in [("90 deg", "u"), ("-90 deg", "u"), ("90 deg", "v"), ("-90 deg", "v")] {
        let mut s = Session::default();
        risen_loft(&mut s, 3);
        assert_eq!(skin_net(&mut s)["count"], json!({"u": 3, "v": 4}));
        let align = json!({"bodies": ["Skin"], "from_plane": "XZ", "to_plane": "XZ", "angle": angle, "flip": true, "name": "Over"});
        run(&mut s, "solid.align", align);
        suppress(&mut s, "Over", true);
        let id = run(&mut s, "surface.insert_knot", json!({"face": [0, 0, 0], "direction": way, "value": 0.342}))["feature"].as_u64().unwrap();
        let made = skin_net(&mut s)["count"].clone();
        run(&mut s, "parameters.change", json!({"name": "rise", "expression": "-10 mm"}));
        suppress(&mut s, "Over", false);
        is_refused(&s, id, &format!("{angle}, along {way}"));
        suppress(&mut s, "Over", true);
        run(&mut s, "parameters.change", json!({"name": "rise", "expression": "10 mm"}));
        assert!(s.model.result(id).unwrap().error.is_none(), "{:?}", s.model.result(id));
        assert_eq!(skin_net(&mut s)["count"], made, "{angle}, along {way}");
    }
}

/// An Align from a plane to itself turns the body over: about y at 0 degrees, and at 90 or -90 about the
/// line midway between u and v, whose directions then read as a swap's though nothing was swapped. On
/// the patch stitched to a flat sheet beside it, the knot along the side to (30, 0, 0) follows the first,
/// and is refused by name on the others, never put in along the other side.
#[test]
fn a_saved_knot_on_a_stitched_sheet_turned_by_an_align_is_never_put_in_the_other_way() {
    let flat: Vec<Vec<[f64; 3]>> = (0..4).map(|i| (0..4).map(|j| [10.0 * f64::from(i), -10.0 * f64::from(j), 0.0]).collect()).collect();
    for angle in ["0 deg", "90 deg", "-90 deg"] {
        let mut s = Session::default();
        patch(&mut s);
        run(&mut s, "surface.from_net", json!({"net": {"control_points": flat, "degree": {"u": 3, "v": 3}}, "body_name": "Flat"}));
        run(&mut s, "surface.stitch", json!({"bodies": ["Skin", "Flat"], "body_name": "Both", "allow_open": true}));
        let body = s.model.state().bodies[0].name.clone();
        assert_eq!(s.model.state().bodies.len(), 1);
        run(&mut s, "solid.align", json!({"bodies": [body], "from_plane": "XY", "to_plane": "XY", "angle": angle, "name": "Over"}));
        suppress(&mut s, "Over", true);
        let id = insert_along(&mut s, &body, json!([30, 30, 0]), [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0]], [5, 4]);
        suppress(&mut s, "Over", false);
        if angle == "0 deg" {
            assert!(s.model.result(id).unwrap().error.is_none(), "{:?}", s.model.result(id));
            assert_eq!(points_along(&mut s, &body, [[-1.0, 0.0, 0.0], [0.0, 1.0, 0.0]]), [5, 4]);
        } else {
            is_refused(&s, id, angle);
        }
    }
}

/// A swap that a new design makes: the patch and a flat sheet beside it stitched and reversed, and the
/// flat one's far edge extended after the knot was put in, which hands the patch back with u and v
/// swapped and its sense turned. The knot stays along the side to (30, 0, 0). With an Align as well that
/// turns the body over about the line midway between them, the directions read as they were: only the
/// sense tells, which no Reverse Normal turned since, and the knot is refused by name.
#[test]
fn a_saved_knot_follows_a_sheet_that_an_extend_of_its_neighbour_swapped_or_is_refused() {
    let flat: Vec<Vec<[f64; 3]>> = (0..4).map(|i| (0..4).map(|j| [10.0 * f64::from(i), -10.0 * f64::from(j), 0.0]).collect()).collect();
    let sides = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0]];
    // the sense of the patch, the face with a point off the plane z = 0
    let sense = |s: &Session, body: &str| {
        let state = s.model.state();
        let body = &state.body(body).unwrap().body;
        let nets = (0..body.face_count()).filter_map(|f| crate::kernel::nets::face_net(body, f, usize::MAX).ok());
        nets.filter(|net| net.points.iter().any(|p| !near(p[2], 0.0))).map(|net| net.same_sense).next().unwrap()
    };
    for angle in ["90 deg", "-90 deg"] {
        let mut s = Session::default();
        patch(&mut s);
        run(&mut s, "surface.from_net", json!({"net": {"control_points": flat, "degree": {"u": 3, "v": 3}}, "body_name": "Flat"}));
        run(&mut s, "surface.stitch", json!({"bodies": ["Skin", "Flat"], "body_name": "Both", "allow_open": true}));
        let body = s.model.state().bodies[0].name.clone();
        run(&mut s, "surface.reverse_normal", json!({"body": body}));
        run(&mut s, "surface.extend", json!({"body": body, "edges": [[15, -30, 0]], "distance": 5, "name": "Longer"}));
        run(&mut s, "solid.align", json!({"bodies": [body], "from_plane": "XY", "to_plane": "XY", "angle": angle, "name": "Over"}));
        suppress(&mut s, "Over", true);
        let swapped = sense(&s, &body);
        suppress(&mut s, "Longer", true);
        assert_ne!(sense(&s, &body), swapped, "the Extend swaps nothing here");
        let id = insert_along(&mut s, &body, json!([30, 30, 0]), sides, [5, 4]);
        suppress(&mut s, "Longer", false);
        assert!(s.model.result(id).unwrap().error.is_none(), "{angle}: {:?}", s.model.result(id));
        assert_eq!(points_along(&mut s, &body, sides), [5, 4], "{angle}");
        suppress(&mut s, "Over", false);
        is_refused(&s, id, angle);
    }
}

/// An Align that turns the patch over about the line midway between u and v and a Reverse Normal before
/// an older Rebuild, both switched on after the knot was put in: the Rebuild swaps u and v, the
/// Reverse Normal hides it in the sense and the Align in the directions, so all of it reads as it was
/// but for the side. Refused by name, and with a Rebuild that swaps nothing too, where the Align alone
/// reads as a swap.
#[test]
fn a_saved_knot_is_refused_where_an_align_hides_a_swap() {
    for (angle, swaps) in [("90 deg", true), ("-90 deg", true), ("90 deg", false), ("-90 deg", false)] {
        let mut s = Session::default();
        patch(&mut s);
        run(&mut s, "solid.align", json!({"bodies": ["Skin"], "from_plane": "XY", "to_plane": "XY", "angle": angle, "name": "Over"}));
        run(&mut s, "surface.reverse_normal", json!({"body": "Skin", "name": "Turn"}));
        run(&mut s, "surface.rebuild", patch_spans([2, 2]));
        if swaps {
            s = rebuilds_swap(&s);
        }
        suppress(&mut s, "Over", true);
        suppress(&mut s, "Turn", true);
        let sides = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0]];
        let id = insert_along(&mut s, "Skin", json!([0, 0, 0]), sides, [6, 5]);
        suppress(&mut s, "Over", false);
        suppress(&mut s, "Turn", false);
        is_refused(&s, id, &format!("{angle}, a Rebuild that swaps {swaps}"));
        suppress(&mut s, "Over", true);
        assert!(s.model.result(id).unwrap().error.is_none(), "{:?}", s.model.result(id));
        assert_eq!(points_along(&mut s, "Skin", sides), [6, 5], "{angle}, a Rebuild that swaps {swaps}");
    }
}

/// A knot on the first copy of a circular pattern of the patch about z, whose count changes, so that
/// no Move says how the copy was turned. From 60 to 90 degrees, less than half the angle between u and
/// v, it follows the copy, along the side now to (0, 30, 0); from 120 to 60 it is refused by name.
#[test]
fn a_saved_knot_on_a_pattern_s_copy_follows_it_or_is_refused() {
    let half = 0.75_f64.sqrt();
    let copies = |n: usize| {
        let names: Vec<String> = (1..n).map(|i| format!("C{i}")).collect();
        json!({"bodies": ["Skin"], "axis": "Z", "count": n, "body_names": names})
    };
    for (made, now, sides, told) in [(6, 4, [[0.5, half, 0.0], [-half, 0.5, 0.0]], true), (3, 6, [[-0.5, half, 0.0], [-half, -0.5, 0.0]], false)] {
        let mut s = Session::default();
        patch(&mut s);
        let pattern = run(&mut s, "solid.pattern.circular", copies(made))["feature"].clone();
        let id = insert_along(&mut s, "C1", json!([0, 0, 0]), sides, [5, 4]);
        run(&mut s, "timeline.redefine", json!({"feature": pattern, "command": "solid.pattern.circular", "params": copies(now)}));
        if told {
            assert!(s.model.result(id).unwrap().error.is_none(), "{:?}", s.model.result(id));
            assert_eq!(points_along(&mut s, "C1", [[0.0, 1.0, 0.0], [-1.0, 0.0, 0.0]]), [5, 4]);
        } else {
            is_refused(&s, id, "from 120 to 60 degrees");
        }
    }
}

/// The sheet itself drawn again, so that no Move says how it was turned. Its points turned 30 degrees
/// about the origin, with a Reverse Normal before the Rebuild off and on: nearer the old directions
/// than half the angle between them, so the knot stays along the side that is now to (26, 15, 0).
/// Turned 60 degrees it is refused by name, and so it is with the net's rows and columns traded: what
/// was u is v by the design's own word, and neither of the two is the other's successor. With a Rebuild
/// that swaps u and v by the Reverse Normal, as an older design's does, and with one that doesn't.
#[test]
fn a_saved_knot_on_a_sheet_drawn_again_follows_its_side_or_is_refused() {
    let half = 0.75_f64.sqrt();
    let net = |at: &dyn Fn(f64, f64) -> [f64; 2]| {
        let row = |i: u32| -> Vec<[f64; 3]> {
            (0..4u32)
                .map(|j| {
                    let [x, y] = at(10.0 * f64::from(i), 10.0 * f64::from(j));
                    [x, y, if (i, j) == (1, 2) { 5.0 } else { 0.0 }]
                })
                .collect()
        };
        json!({"net": {"control_points": (0..4).map(row).collect::<Vec<_>>(), "degree": {"u": 3, "v": 3}}, "body_name": "Skin"})
    };
    for swaps in [false, true] {
        let mut s = Session::default();
        let sheet = run(&mut s, "surface.from_net", net(&|x, y| [x, y]))["feature"].clone();
        run(&mut s, "surface.reverse_normal", json!({"body": "Skin", "name": "Turn"}));
        run(&mut s, "surface.rebuild", patch_spans([2, 2]));
        if swaps {
            s = rebuilds_swap(&s);
        }
        suppress(&mut s, "Turn", true);
        let id = insert_along(&mut s, "Skin", json!([0, 0, 0]), [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0]], [6, 5]);
        let redraw = |s: &mut Session, params: Value| {
            run(s, "timeline.redefine", json!({"feature": sheet, "command": "surface.from_net", "params": params}));
        };
        for (c, d, told) in [(half, 0.5, true), (0.5, half, false)] {
            redraw(&mut s, net(&|x, y| [c * x - d * y, d * x + c * y]));
            for turned in [true, false] {
                let what = format!("({c}, {d}), turned {turned}, a Rebuild that swaps {swaps}");
                suppress(&mut s, "Turn", !turned);
                if told {
                    let error = s.model.result(id).unwrap().error.clone();
                    assert!(error.is_none(), "{what}: {error:?}");
                    assert_eq!(points_along(&mut s, "Skin", [[c, d, 0.0], [-d, c, 0.0]]), [6, 5], "{what}");
                } else {
                    is_refused(&s, id, &what);
                }
            }
        }
        redraw(&mut s, net(&|x, y| [y, x]));
        is_refused(&s, id, "rows and columns traded");
    }
}

/// A net that is the same both ways does not say that its u and v were swapped. `Skin` as a loft
/// through four cubics, 4 x 4 points and cubic both ways: an older Rebuild to the same net swaps its u
/// and v and turns its sense (#36719), and with a Reverse Normal before it or after it the sense is as it
/// was, and the net too; a new Rebuild swaps nothing. A knot named without them, or with them, stays
/// along the cubics, or across them, wherever they are put in or taken out. Named along u and along v.
#[test]
fn a_saved_knot_on_a_net_the_same_both_ways_keeps_its_direction() {
    // On or not: a Reverse Normal before the Rebuild, the Rebuild, a Reverse Normal after it.
    let cases = [
        ([false, true, false], [true, true, false]),
        ([true, true, false], [false, true, false]),
        ([false, false, false], [false, true, true]),
        ([false, false, false], [false, true, false]),
        ([false, true, false], [false, false, false]),
        ([false, false, false], [true, false, false]),
    ];
    let sections = [
        [[0, 0], [10, 10], [20, -10], [30, 0]],
        [[0, 6], [10, -4], [20, 12], [30, 2]],
        [[0, -3], [10, 9], [20, 1], [30, 8]],
        [[0, 4], [10, 0], [20, -6], [30, -2]],
    ];
    for way in ["u", "v"] {
        for (made, now, swaps) in cases.into_iter().flat_map(|(made, now)| [(made, now, false), (made, now, true)]) {
            let mut s = Session::default();
            let mut through = Vec::new();
            for (i, points) in sections.iter().enumerate() {
                let (sketch, plane) = (format!("S{i}"), if i == 0 { "XY".to_string() } else { format!("P{i}") });
                if i > 0 {
                    run(&mut s, "construct.plane.offset", json!({"base": "XY", "offset": 10 * i, "name": plane}));
                }
                run(&mut s, "sketch.create", json!({"plane": plane, "name": sketch}));
                let curve = run(&mut s, "sketch.spline.control_point", json!({"points": points}))["curves"][0].clone();
                run(&mut s, "sketch.finish", json!({}));
                through.push(json!({"sketch": sketch, "curves": [curve]}));
            }
            run(&mut s, "surface.loft", json!({"sections": through, "body_name": "Skin"}));
            let reverse = json!({"body": "Skin"});
            let before = [("surface.reverse_normal", reverse.clone()), ("surface.rebuild", patch_spans([1, 1])), ("surface.reverse_normal", reverse)]
                .map(|(command, params)| {
                    run(&mut s, command, params);
                    s.doc.features.last().map(|f| f.id)
                });
            if swaps {
                // the first Reverse Normal leaves the Rebuild nothing to swap
                let first = json!(before[0]);
                run(&mut s, "timeline.suppress", json!({"feature": first, "suppressed": true}));
                s = rebuilds_swap(&s);
                run(&mut s, "timeline.suppress", json!({"feature": first, "suppressed": false}));
            }
            let mut on = [true; 3];
            let mut set = |s: &mut Session, want: [bool; 3]| {
                for (feature, (on, want)) in before.iter().zip(on.iter().zip(want)) {
                    if *on != want {
                        run(s, "timeline.suppress", json!({"feature": feature, "suppressed": !want}));
                    }
                }
                on = want;
            };
            // the points on the section at z = 0: 5 with the knot along the cubics, 4 with it across them
            let along = |s: &mut Session| {
                let net = skin_net(s);
                let (low, across) = lower_section(&net);
                assert_eq!(low.len() * across, 20, "{net}");
                low.len()
            };
            let what = format!("{way}: {made:?} to {now:?}, a Rebuild that swaps {swaps}");
            set(&mut s, made);
            run(&mut s, "surface.insert_knot", json!({"face": [0, 0, 0], "direction": way, "value": 0.37}));
            let id = s.doc.features.last().map(|f| f.id).unwrap();
            let was = along(&mut s);
            set(&mut s, now);
            let error = s.model.result(id).unwrap().error.clone();
            assert!(error.is_none(), "{what}: {error:?}");
            assert_eq!(along(&mut s), was, "{what}");
            set(&mut s, made);
            let error = s.model.result(id).unwrap().error.clone();
            assert!(error.is_none(), "{what} and back: {error:?}");
            assert_eq!(along(&mut s), was, "{what} and back");
        }
    }
}

/// A Rebuild before a knot edit that is edited to trade its spans, 2 x 1 to 1 x 2, makes a net that
/// reads as the old one with u and v swapped. Nothing was swapped: an inserted knot stays along u
/// (5 x 5 points, where u taken as v gives 4 x 6), and a removal named along u finds no such knot
/// there and is refused, where it would take the one along v.
#[test]
fn a_saved_knot_keeps_its_direction_when_a_rebuild_before_it_trades_u_and_v() {
    for (command, value) in [("surface.insert_knot", 0.25), ("surface.remove_knots", 0.5)] {
        let mut s = Session::default();
        patch(&mut s);
        let rebuild = run(&mut s, "surface.rebuild", patch_spans([2, 1]))["feature"].clone();
        assert_eq!(skin_net(&mut s)["count"], json!({"u": 5, "v": 4}));
        let insert = command == "surface.insert_knot";
        let edit = if insert {
            json!({"face": [0, 0, 0], "direction": "u", "value": value})
        } else {
            json!({"face": [0, 0, 0], "knots": [{"direction": "u", "value": value}], "tolerance": 1e-6})
        };
        let id = run(&mut s, command, edit)["feature"].as_u64().unwrap();
        assert_eq!(skin_net(&mut s)["count"], if insert { json!({"u": 6, "v": 4}) } else { json!({"u": 4, "v": 4}) }, "{command}");
        run(&mut s, "timeline.redefine", json!({"feature": rebuild, "command": "surface.rebuild", "params": patch_spans([1, 2])}));
        let error = s.model.result(id).unwrap().error.clone();
        assert_eq!(skin_net(&mut s)["count"], json!({"u": if insert { 5 } else { 4 }, "v": 5}), "{command}");
        if insert {
            assert!(error.is_none(), "{error:?}");
        } else {
            assert!(error.as_ref().is_some_and(|why| why.contains("Remove Knots") && why.contains("(not_a_knot)")), "{error:?}");
        }
    }
}

/// A knot edit and its sheet are shown where they were when either goes into a component turned a
/// quarter turn about Z without the other, or both do: the sheet's points in the world are the same,
/// in the same order, also after a cold reopen. The net is the same both ways, so directions that
/// turned with the knot edit while the sheet stayed, or stayed while the sheet turned, would read as
/// a swap that can't be told, and the move would be refused.
#[test]
fn a_saved_knot_and_its_sheet_move_into_a_turned_component_apart_or_together() {
    let world_net = |s: &Session| crate::kernel::nets::face_net(&s.world_state().unwrap().body("Skin").unwrap().body, 0, usize::MAX).unwrap().points;
    for insert in [true, false] {
        for moved in ["the edit", "the sheet", "both"] {
            let what = format!("insert {insert}, {moved} moved");
            let mut s = Session::default();
            patch(&mut s);
            run(&mut s, "surface.rebuild", patch_spans([2, 2]));
            let sheet: Vec<u64> = s.doc.features.iter().map(|f| f.id).collect();
            let made = if insert {
                run(&mut s, "surface.insert_knot", json!({"face": [0, 0, 0], "direction": "u", "value": 0.25}))
            } else {
                let knots = json!([{"direction": "u", "value": 0.5}]);
                run(&mut s, "surface.remove_knots", json!({"face": [0, 0, 0], "knots": knots, "tolerance": 1e-6}))
            };
            let edit = made["feature"].as_u64().unwrap();
            let want = if insert { 30 } else { 20 };
            let before = world_net(&s);
            assert_eq!(before.len(), want, "{what}");
            let part = run(&mut s, "component.create", json!({"name": "Part", "activate": false}))["component"].as_u64().unwrap();
            let placed = s.doc.occurrence_of(part).map(|o| o.id).unwrap();
            let turn =
                json!({"occurrence": placed, "translate": [0, 50, 0], "axis": [0, 0, 1], "angle": "90 deg", "capture": true, "move_grounded": true});
            run(&mut s, "occurrence.move", turn);
            let features: Vec<u64> = match moved {
                "the edit" => vec![edit],
                "the sheet" => sheet,
                _ => sheet.into_iter().chain([edit]).collect(),
            };
            run(&mut s, "component.move_features", json!({"features": features, "component": part}));
            let cold = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
            for s in [&s, &cold] {
                for r in &s.model.results {
                    assert!(r.error.is_none(), "{what}: {:?}", r.error);
                }
                let after = world_net(s);
                assert_eq!(after.len(), want, "{what}");
                for (a, b) in after.iter().zip(&before) {
                    assert!(a.iter().zip(b).all(|(x, y)| (x - y).abs() <= 1e-9), "{what}: {a:?}, was {b:?}");
                }
            }
        }
    }
}

/// A named Remove Knots on a face with no net, a box's flat top, is refused for that, in the words an
/// Insert Knot there is, not for the net that was not saved with it.
#[test]
fn a_named_knot_on_a_flat_face_is_refused_for_the_face() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Block"}));
    let at = [5, 5, 10];
    let insert = knots_refused(&mut s, "surface.insert_knot", json!({"face": at, "direction": "u", "value": 0.5}));
    let knots = json!([{"direction": "u", "value": 0.5}]);
    let remove = knots_refused(&mut s, "surface.remove_knots", json!({"face": at, "knots": knots, "tolerance": 0.01}));
    assert!(remove.contains("(not_spline)") && !remove.contains("not saved"), "{remove}");
    assert_eq!(remove.replace("Remove Knots", "Insert Knot").replace("surface.remove_knots", "surface.insert_knot"), insert);
}

/// A session that keeps failed features (#34504) keeps a knot edit, or a Rebuild, that fails: its
/// reply has the feature's id and why it failed, with no face or edge edited, and the sheet is as it
/// was. Off, the same edit is refused in the same words.
#[test]
fn a_net_edit_kept_in_its_failed_state_says_why() {
    let edits = [
        ("surface.insert_knot", json!({"face": [0, 0, 0], "direction": "u", "value": 0}), "knot_outside"),
        ("surface.remove_knots", json!({"face": [0, 0, 0], "knots": [{"direction": "u", "value": 0.3}], "tolerance": 0.01}), "not_a_knot"),
        (
            "surface.rebuild",
            json!({"faces": [[0, 0, 0]], "degree": {"u": 1, "v": 1}, "spans": {"u": 1, "v": 1}, "tolerance": 1e-6}),
            "past_tolerance",
        ),
    ];
    for (command, params, code) in edits {
        let mut s = Session::default();
        patch(&mut s);
        run(&mut s, "surface.rebuild", patch_spans([2, 2]));
        let was = skin_net(&mut s);
        let refused = knots_refused(&mut s, command, params.clone());
        assert!(refused.contains(code), "{command}: {refused}");
        s.set_keep_failed_features(true);
        let reply = run(&mut s, command, params);
        let id = reply["feature"].as_u64().unwrap();
        let why = reply["error"].as_str().unwrap_or_else(|| panic!("{command}: {reply}"));
        assert!(why.contains(code), "{command}: {reply}");
        assert_eq!(s.model.result(id).unwrap().error.as_deref(), Some(why), "{command}");
        assert_eq!((&reply["body"], &reply["faces"], &reply["edges"]), (&json!("Skin"), &json!([]), &json!([])), "{command}");
        assert_eq!(skin_net(&mut s), was, "{command}");
    }
}

fn convert(s: &mut Session, p: Value) -> Value {
    run(s, "surface.convert_to_nurbs", p)
}

fn convert_refused(s: &mut Session, p: Value) -> String {
    match s.execute("surface.convert_to_nurbs", &p) {
        Ok(r) => panic!("surface.convert_to_nurbs {p} was not refused: {r}"),
        Err(e) => e.to_string(),
    }
}

/// Whether `a` is `b` to a relative 1e-6 (the kernel's areas are integrals at its accuracy).
fn near(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-6 * b.abs().max(1.0)
}

/// The issue's cylinder: an R 10 circle surface-extruded 20 mm.
fn issue_cylinder(s: &mut Session) {
    run(s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    run(s, "sketch.circle.center", json!({"center": [0, 0], "radius": 10}));
    run(s, "sketch.finish", json!({}));
    run(s, "surface.extrude", json!({"sketch": "S", "distance": 20, "body_name": "C"}));
}

/// `round` along the cylinder's round direction and `along` along its axis, as `{u, v}`: the net's
/// degree 2 is the round one.
fn round_and_along(net: &Value, round: u32, along: u32) -> Value {
    if net["degree"] == json!({"u": 2, "v": 1}) { json!({"u": round, "v": along}) } else { json!({"u": along, "v": round}) }
}

/// #34062's repro: the cylinder face of an R 10 circle extruded 20 mm converts to a rational
/// spline whose net reads (`surface: rational_spline`): four quarter arcs of degree 2 round the
/// axis (4 spans, 4·2 + 1 = 9 points) and one straight span of degree 1 along it, which the reply
/// gives with `exact`. Its area is 2π·10·20 = 1256.637 mm² before and after and its face name is
/// kept. Undo gives the cylinder back (no net), redo and a cold reopen the spline.
#[test]
fn the_issue_s_cylinder_converts_to_a_rational_spline_whose_net_reads() {
    let mut s = Session::default();
    issue_cylinder(&mut s);
    let at = json!({"face": [10, 0, 10], "body": "C"});
    let named = names(&mut s, "C");
    let why = s.execute("model.control_net", &at).unwrap_err().to_string();
    assert!(why.contains("cylinder"), "{why}");
    let r = convert(&mut s, json!({"faces": [[10, 0, 10]], "body": "C"}));
    let want = 2.0 * std::f64::consts::PI * 10.0 * 20.0;
    let f = &r["faces"][0];
    assert_eq!((f["was"].as_str(), f["now"].as_str(), f["already"].as_bool()), (Some("cylinder"), Some("rational_spline"), Some(false)), "{r}");
    assert!(near(f["area_mm2_before"].as_f64().unwrap(), want) && near(f["area_mm2_after"].as_f64().unwrap(), want), "{r}");
    assert!(r["warning"].is_null(), "{r}");
    let net = run(&mut s, "model.control_net", at.clone());
    assert_eq!(net["surface"], json!("rational_spline"), "{net}");
    assert_eq!(net["degree"], round_and_along(&net, 2, 1), "{net}");
    assert_eq!(net["count"], round_and_along(&net, 9, 2), "{net}");
    assert_eq!((&f["degree"], &f["spans"], &f["exact"]), (&net["degree"], &round_and_along(&net, 4, 1), &json!(true)), "{r}");
    // the face is all of its net
    assert_eq!((&f["trimmed"], &net["trimmed"]), (&json!(false), &json!(false)), "{r}");
    assert!(near(area(&s, "C"), want));
    assert_eq!(names(&mut s, "C"), named);
    run(&mut s, "edit.undo", json!({}));
    assert!(s.execute("model.control_net", &at).is_err());
    run(&mut s, "edit.redo", json!({}));
    assert_eq!(run(&mut s, "model.control_net", at.clone())["surface"], json!("rational_spline"));
    let mut cold = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    assert_eq!(run(&mut cold, "model.control_net", at)["surface"], json!("rational_spline"));
    assert_eq!(names(&mut cold, "C"), named);
}

/// Rebuild Surface takes the converted cylinder (#34756; before it a rational face was refused by
/// its code) and refits it to a non-rational net within its certified bound. Along the axis the
/// face is straight, so one span of degree 1 is exact; round it is the circle of radius 10 as four
/// rational quarter arcs, whose cubic fit at the same parameters misses it by 0.11599 mm at 8
/// uniform spans and 0.00520 mm at 32 (as at `the_issue_s_whole_turn_is_rebuilt_or_refused_with_its_bound`,
/// whose boundary is this circle). So 8 spans at 0.01 mm are refused past the tolerance with a
/// bound of at least 0.1159 mm, and the face stays the rational one; 32 spans at 0.05 mm give a
/// net of 32 + 3 = 35 by 2 points without weights, its bound from 0.0051 mm to the tolerance.
#[test]
fn rebuild_takes_the_converted_cylinder_within_its_bound() {
    let mut s = Session::default();
    issue_cylinder(&mut s);
    let at = json!({"face": [10, 0, 10], "body": "C"});
    convert(&mut s, json!({"faces": [[10, 0, 10]], "body": "C"}));
    let net = run(&mut s, "model.control_net", at.clone());
    let ask = |spans: u32, tolerance: f64| json!({"faces": [[10, 0, 10]], "degree": round_and_along(&net, 3, 1), "spans": round_and_along(&net, spans, 1), "tolerance": tolerance});
    let why = refused(&mut s, ask(8, 0.01));
    assert!(why.contains("past_tolerance"), "{why}");
    assert!(refused_bound(&why) >= 0.1159, "{why}");
    assert_eq!(run(&mut s, "model.control_net", at.clone())["surface"], json!("rational_spline"));
    let r = run(&mut s, "surface.rebuild", ask(32, 0.05));
    let face = &r["faces"][0];
    assert_eq!(face["after"]["count"], round_and_along(&net, 35, 2), "{r}");
    let bound = face["bound_mm"].as_f64().unwrap();
    assert!((0.0051..=0.05).contains(&bound), "{r}");
    let rebuilt = run(&mut s, "model.control_net", at);
    assert_eq!(rebuilt["surface"], json!("spline"), "{rebuilt}");
    assert!(rebuilt["weights"].is_null(), "{rebuilt}");
}

/// A hidden cylinder given by name converts, and its conversion edited with nothing changed stays
/// as it was; without the name it is refused, as a pick on screen is.
#[test]
fn a_hidden_body_given_by_name_converts() {
    let mut s = Session::default();
    issue_cylinder(&mut s);
    run(&mut s, "browser.visibility", json!({"items": ["C"], "visible": false}));
    let why = convert_refused(&mut s, json!({"faces": [[10, 0, 10]]}));
    assert!(why.contains("no face of a shown body"), "{why}");
    let asked = json!({"faces": [[10, 0, 10]], "body": "C"});
    let r = convert(&mut s, asked.clone());
    assert_eq!((&r["body"], &r["faces"][0]["now"]), (&json!("C"), &json!("rational_spline")), "{r}");
    let id = r["feature"].as_u64().unwrap();
    let kept = serde_json::to_value(s.doc.feature(id).unwrap()).unwrap();
    run(&mut s, "timeline.redefine", json!({"feature": id, "command": "surface.convert_to_nurbs", "params": asked}));
    assert_eq!(serde_json::to_value(s.doc.feature(id).unwrap()).unwrap(), kept, "nothing was changed");
    assert!(!s.body_visible("C"), "still hidden");
}

/// The issue's cylinder in a component moved 10 mm along X and turned 30 degrees about Z, converted
/// with the component or the root active: picked where it is shown, the face converts in the
/// component's frame and stays where it is shown. Its area is 2π·10·20 mm², and the net read in the
/// world has its points of weight 1 (the quarter arcs' ends, on the circle; the arcs' corners have
/// weight √½) 10 mm from the moved axis: 5 round (the seam's twice) by 2 along, 10 in all. Undo
/// takes the net away, redo and a cold reopen give it back.
#[test]
fn a_face_of_a_moved_component_converts_where_it_is_shown() {
    for root in [false, true] {
        let mut s = Session::default();
        run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
        issue_cylinder(&mut s);
        run(&mut s, "component.activate", json!({"component": "root"}));
        let turn = json!({"occurrence": "Part:1", "space": "world", "translate": [10, 0, 0], "axis": [0, 0, 1], "angle": "30 deg"});
        run(&mut s, "occurrence.move", turn);
        run(&mut s, "component.activate", json!({"component": "Part"}));
        let frame = s.active_component_frame();
        if root {
            run(&mut s, "component.activate", json!({"component": "root"}));
        }
        let p = solidcraft_doc::apply_point(&frame, Vec3::new(10.0, 0.0, 10.0));
        let axis = solidcraft_doc::apply_point(&frame, Vec3::ZERO);
        // the pick is not where the cylinder was made, so a pick read in the wrong frame misses it
        assert!(p.dist(Vec3::new(10.0, 0.0, 10.0)) > 1.0, "{p:?}");
        let at = json!({"face": [p.x, p.y, p.z], "body": "C"});
        let r = convert(&mut s, json!({"faces": [[p.x, p.y, p.z]]}));
        assert_eq!(r["body"], json!("C"), "root active {root}: {r}");
        let f = &r["faces"][0];
        assert_eq!((f["was"].as_str(), f["now"].as_str()), (Some("cylinder"), Some("rational_spline")), "root active {root}: {r}");
        assert!(near(f["area_mm2_after"].as_f64().unwrap(), 400.0 * std::f64::consts::PI), "root active {root}: {r}");
        let on_the_circle = |net: &Value| {
            let rows = net["control_points"].as_array().unwrap().iter().zip(net["weights"].as_array().unwrap());
            let mut seen = 0;
            for (points, weights) in rows {
                for (q, w) in points.as_array().unwrap().iter().zip(weights.as_array().unwrap()) {
                    if (w.as_f64().unwrap() - 1.0).abs() < 1e-12 {
                        let (x, y) = (q[0].as_f64().unwrap() - axis.x, q[1].as_f64().unwrap() - axis.y);
                        assert!((x * x + y * y - 100.0).abs() < 1e-9, "root active {root}: {q}");
                        seen += 1;
                    }
                }
            }
            seen
        };
        assert_eq!(on_the_circle(&run(&mut s, "model.control_net", at.clone())), 10, "root active {root}");
        run(&mut s, "edit.undo", json!({}));
        assert!(s.execute("model.control_net", &at).is_err(), "root active {root}");
        run(&mut s, "edit.redo", json!({}));
        let mut cold = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
        for s in [&mut s, &mut cold] {
            assert_eq!(on_the_circle(&run(s, "model.control_net", at.clone())), 10, "root active {root}");
        }
    }
}

/// A 10 mm cube (centred on the Z axis, 0 to 10 up) with an R 2 hole through it: its top is a
/// plane with a hole, of area 10² − π·2² = 87.434 mm², and the hole's wall a cylinder of
/// 2π·2·10 = 125.664 mm². Both convert (the top a polynomial spline on its own box, its hole
/// kept; the wall a rational one) and the solid keeps its volume 1000 − π·2²·10 = 874.336 mm³ and
/// its area 600 − 2·4π + 40π = 700.531 mm². Converted again, nothing changes and the warning says
/// both were splines already.
#[test]
fn a_plane_with_a_hole_and_the_hole_s_wall_convert_and_the_solid_keeps_its_volume() {
    use std::f64::consts::PI;
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "center": [0, 0, 5], "body_name": "Block"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Hole"}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 2}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Hole", "through_all": true, "direction": "symmetric", "operation": "cut"}));
    let picks = json!({"faces": [[4, 4, 10], [2, 0, 5]], "body": "Block"});
    let r = convert(&mut s, picks.clone());
    let kinds: Vec<(Option<&str>, Option<&str>)> = r["faces"].as_array().unwrap().iter().map(|f| (f["was"].as_str(), f["now"].as_str())).collect();
    assert_eq!(kinds, [(Some("plane"), Some("spline")), (Some("cylinder"), Some("rational_spline"))], "{r}");
    for (f, want) in r["faces"].as_array().unwrap().iter().zip([100.0 - 4.0 * PI, 40.0 * PI]) {
        assert!(near(f["area_mm2_after"].as_f64().unwrap(), want), "{r}");
        assert_eq!(f["exact"], json!(true), "{r}");
    }
    // the plane with its hole is trimmed on its box, and the wall is a part of the cutting tool's
    // cylinder, which ran past the cube both ways
    assert_eq!((&r["faces"][0]["trimmed"], &r["faces"][1]["trimmed"]), (&json!(true), &json!(true)), "{r}");
    // the plane is bilinear: one span each way
    let one = json!({"u": 1, "v": 1});
    assert_eq!((&r["faces"][0]["degree"], &r["faces"][0]["spans"]), (&one, &one), "{r}");
    assert!(near(volume(&s, "Block"), 1000.0 - 40.0 * PI));
    assert!(near(area(&s, "Block"), 600.0 - 8.0 * PI + 40.0 * PI));
    let top = run(&mut s, "model.control_net", json!({"face": [4, 4, 10], "body": "Block"}));
    assert_eq!((top["surface"].as_str(), top["degree"]["u"].as_u64(), top["degree"]["v"].as_u64()), (Some("spline"), Some(1), Some(1)), "{top}");
    let again = convert(&mut s, picks);
    assert!(again["faces"].as_array().unwrap().iter().all(|f| f["already"] == json!(true)), "{again}");
    assert!(again["warning"].as_str().is_some_and(|w| w.contains("2 of 2")), "{again}");
    assert!(near(volume(&s, "Block"), 1000.0 - 40.0 * PI));
}

/// A half cylinder (R 10, 20 tall, cut along its axis plane x = 0): its round side is half a
/// turn, π·10·20 = 628.319 mm²; a hemisphere (R 5): 2π·5² = 157.080 mm²; a torus (R 10, r 2):
/// 4π²·10·2 = 789.568 mm²; a cone (R 10, 10 tall, to its apex): π·10·√200 = 444.288 mm². Each
/// converts to rational splines of the same area, the solid's volume kept.
///
/// The cut leaves the cylinder's seam inside the half, so the kernel splits the round side there
/// into two faces (436.779 + 191.539 mm² on 0.66.0, the seam about 35° round from +x). The seam's
/// place is the kernel's, so the side is picked at 0° and ±80°: with the seam anywhere between
/// −80° and 80°, the picks hit every piece (picks on one face count once), the distinct faces
/// converted make up the whole side, and their areas sum to π·10·20.
#[test]
fn a_half_cylinder_a_hemisphere_a_torus_and_a_cone_convert_with_their_areas() {
    use cad_geom::det::DetMath;
    use std::f64::consts::PI;
    let (c80, s80) = (10.0 * 80.0_f64.to_radians().det_cos(), 10.0 * 80.0_f64.to_radians().det_sin());
    let cases: [(&str, Value, Option<Value>, Value, f64); 4] = [
        (
            "solid.cylinder",
            json!({"radius": 10, "height": 20, "body_name": "Half"}),
            Some(json!({"length": 30, "width": 30, "height": 40, "center": [-15, 0, 10], "operation": "cut"})),
            json!([[10, 0, 10], [c80, s80, 10], [c80, -s80, 10]]),
            PI * 10.0 * 20.0,
        ),
        (
            "solid.sphere",
            json!({"radius": 5, "body_name": "Half"}),
            Some(json!({"length": 20, "width": 20, "height": 10, "center": [0, 0, -5], "operation": "cut"})),
            json!([[3, 0, 4]]),
            2.0 * PI * 25.0,
        ),
        ("solid.torus", json!({"major": 10, "minor": 2, "body_name": "Half"}), None, json!([[12, 0, 0]]), 4.0 * PI * PI * 20.0),
        // √200 = 10√2, the cone's slant height.
        ("solid.cone", json!({"radius": 10, "height": 10, "body_name": "Half"}), None, json!([[5, 0, 5]]), PI * 100.0 * std::f64::consts::SQRT_2),
    ];
    for (make, p, cut, at, want) in cases {
        let mut s = Session::default();
        run(&mut s, make, p);
        if let Some(c) = cut {
            run(&mut s, "solid.box", c);
        }
        let v = volume(&s, "Half");
        let r = convert(&mut s, json!({"faces": at, "body": "Half"}));
        let faces = r["faces"].as_array().unwrap();
        let mut seen = std::collections::BTreeSet::new();
        assert!(faces.iter().all(|f| seen.insert(f["face"].as_u64().unwrap())), "{make}: a face twice: {r}");
        assert!(faces.iter().all(|f| f["now"].as_str() == Some("rational_spline")), "{make}: {r}");
        let sum = |key: &str| faces.iter().map(|f| f[key].as_f64().unwrap()).sum::<f64>();
        assert!(near(sum("area_mm2_before"), want) && near(sum("area_mm2_after"), want), "{make}: {r}");
        assert!(near(volume(&s, "Half"), v), "{make}");
    }
}

/// Two planar sheets in the XY plane, `Low` 20 × 10 at the origin and `Next` 20 × 10 from x = 30,
/// with `Next`'s face converted: a polynomial spline over its own box.
fn converted_sheets(s: &mut Session) {
    let sheet = |s: &mut Session, name: &str, p0: [f64; 2], p1: [f64; 2]| {
        let sk = format!("{name} sketch");
        run(s, "sketch.create", json!({"plane": "XY", "name": sk}));
        run(s, "sketch.rectangle.two_point", json!({"p0": p0, "p1": p1}));
        run(s, "sketch.finish", json!({}));
        run(s, "surface.patch", json!({"sketch": sk, "body_name": name}));
    };
    sheet(s, "Low", [0.0, 0.0], [20.0, 10.0]);
    sheet(s, "Next", [30.0, 0.0], [50.0, 10.0]);
    let r = convert(s, json!({"faces": [[40, 5, 0]], "body": "Next"}));
    assert_eq!(r["faces"][0]["now"].as_str(), Some("spline"), "{r}");
}

/// A converted planar sheet is a polynomial spline over its own box: Rebuild Surface takes it,
/// to its own degree 1 and one span, so it stays the 20 × 10 sheet of 200 mm².
#[test]
fn rebuild_takes_a_converted_sheet() {
    let mut s = Session::default();
    converted_sheets(&mut s);
    let r = run(&mut s, "surface.rebuild", json!({"faces": [[40, 5, 0]], "degree": {"u": 1, "v": 1}, "spans": {"u": 1, "v": 1}, "tolerance": 0.001}));
    assert!(near(r["faces"][0]["area_mm2_after"].as_f64().unwrap(), 200.0), "{r}");
}

/// Match Surface takes a converted sheet straight from the conversion (no Rebuild between): its
/// boundary at x = 30 is moved onto `Low`'s edge at x = 20, its far edge kept at x = 50, so its
/// outline runs 20 to 50 in x.
#[test]
fn match_takes_a_converted_sheet_without_a_rebuild() {
    let mut s = Session::default();
    converted_sheets(&mut s);
    run(&mut s, "surface.match", json!({"body": "Next", "faces": [[40, 5, 0]], "target": "Low", "edges": [[20, 5, 0]], "order": "g1"}));
    let b = s.world_state().unwrap().body("Next").unwrap().body.outline_bounds();
    assert!((b.min.x - 20.0).abs() < 1e-3 && (b.max.x - 50.0).abs() < 1e-3, "{b:?}");
}

/// Hostile and impossible conversions are refused with their own message and leave the design
/// as it was: no faces, a face that is not a list, a point on no face, faces on two bodies; and,
/// with the contract check strict, an unknown key (with the check off, the session's default, a
/// command ignores keys it does not take, as every command does).
#[test]
fn hostile_conversions_are_refused_and_change_nothing() {
    let mut s = Session::default();
    issue_cylinder(&mut s);
    run(&mut s, "solid.box", json!({"length": 4, "width": 4, "height": 4, "center": [50, 0, 2], "body_name": "Block"}));
    let features = s.doc.features.len();
    for (p, says) in [
        (json!({"faces": []}), "faces"),
        (json!({"faces": "C"}), "faces"),
        (json!({"faces": [[500, 500, 500]]}), "no face"),
        (json!({"faces": [[10, 0, 10], [50, 0, 4]]}), "one body"),
    ] {
        let why = convert_refused(&mut s, p.clone());
        assert!(why.contains(says), "{p}: {why}");
        assert_eq!(s.doc.features.len(), features, "{p}");
    }
    s.param_check = crate::schema::ParamCheck::Strict;
    let why = convert_refused(&mut s, json!({"faces": [[10, 0, 10]], "tolerance": 1}));
    assert!(why.contains("unknown key `tolerance`"), "{why}");
    assert_eq!(s.doc.features.len(), features);
}

/// CodeRabbit on #34892: a B-spline face whose net is too large to show (a rebuild to 256 × 256
/// spans of degree 1 has 257² = 66 049 points, past the 65 536 shown) is still on a B-spline
/// surface, so the conversion's reply says `already`; a plane (no net) and a face that does not
/// read are not.
#[test]
fn a_spline_too_large_to_show_is_already_a_spline() {
    use crate::kernel::nets::NetRefused;
    assert!(on_spline::<()>(&Ok(())));
    assert!(on_spline::<()>(&Err(NetRefused::TooLarge { count: 66_049, max: 65_536 })));
    assert!(!on_spline::<()>(&Err(NetRefused::NotSpline { kind: "plane" })));
    assert!(!on_spline::<()>(&Err(NetRefused::NoRecord)));
}

// ---- surface.from_net ------------------------------------------------------------------------

fn from_net_refused(s: &mut Session, p: Value) -> String {
    match s.execute("surface.from_net", &p) {
        Ok(r) => panic!("surface.from_net {p} was not refused: {r}"),
        Err(e) => e.to_string(),
    }
}

/// The 10 × 10 square in z = 0 as a bilinear net.
fn square_net() -> Value {
    json!({"degree": {"u": 1, "v": 1}, "control_points": [[[0, 0, 0], [0, 10, 0]], [[10, 0, 0], [10, 10, 0]]]})
}

/// F1: a bilinear net makes a sheet of one face, four edges and four corners: the square's 100
/// mm², its points and clamped knots as given, one undo step.
#[test]
fn a_bilinear_net_makes_a_square_sheet() {
    let mut s = Session::default();
    let r = run(&mut s, "surface.from_net", json!({"net": square_net(), "body_name": "Square"}));
    assert_eq!(r["body"], json!("Square"), "{r}");
    assert_eq!(r["created_bodies"], json!(["Square"]), "{r}");
    assert_eq!(r["surface"], json!("spline"), "{r}");
    assert_eq!(r["degree"], json!({"u": 1, "v": 1}), "{r}");
    assert_eq!(r["count"], json!({"u": 2, "v": 2}), "{r}");
    assert_eq!(r["knots"], json!({"u": [0.0, 0.0, 1.0, 1.0], "v": [0.0, 0.0, 1.0, 1.0]}), "{r}");
    assert_eq!(r["clamped_input"], json!({"u": false, "v": false}), "{r}");
    assert_eq!(r["closed"], json!({"u": false, "v": false}), "{r}");
    assert_eq!(r["poles"], json!([]), "{r}");
    assert_eq!(r["creases"], json!([]), "{r}");
    assert_eq!((r["faces"].as_u64(), r["edges"].as_u64(), r["vertices"].as_u64()), (Some(1), Some(4), Some(4)), "{r}");
    assert!((r["area_mm2"].as_f64().unwrap() - 100.0).abs() <= 1e-9, "{r}");
    assert!((area(&s, "Square") - 100.0).abs() <= 1e-9);
    assert_eq!(face_count(&s, "Square"), 1);
    run(&mut s, "edit.undo", json!({}));
    assert!(s.world_state().unwrap().body("Square").is_none());
}

/// F2: the rational quarter cylinder of radius 10 and length 10 (weights 1, √½, 1): a quarter of
/// the cylinder's side, 2π·10·10 / 4 = 50π mm².
#[test]
fn a_rational_quarter_cylinder_has_its_exact_area() {
    let mut s = Session::default();
    let w = std::f64::consts::FRAC_1_SQRT_2;
    let net = json!({
        "degree": {"u": 2, "v": 1},
        "control_points": [[[10, 0, 0], [10, 0, 10]], [[10, 10, 0], [10, 10, 10]], [[0, 10, 0], [0, 10, 10]]],
        "weights": [[1.0, 1.0], [w, w], [1.0, 1.0]]
    });
    let r = run(&mut s, "surface.from_net", json!({"net": net}));
    assert_eq!(r["surface"], json!("rational_spline"), "{r}");
    assert_eq!(r["count"], json!({"u": 3, "v": 2}), "{r}");
    let want = 50.0 * std::f64::consts::PI;
    assert!((r["area_mm2"].as_f64().unwrap() - want).abs() <= 1e-6, "{r}");
}

/// F3: a face's net read out by `model.control_net` and given back whole makes a sheet on the
/// same surface: the lens wall's 7 × 2 net, its knots, closed round u.
#[test]
fn a_control_net_reply_given_back_makes_the_same_surface() {
    let mut s = Session::default();
    lens(&mut s);
    let net = run(&mut s, "model.control_net", json!({"body": "Lens", "face": LENS_WALL}));
    let r = run(&mut s, "surface.from_net", json!({"net": net.clone(), "body_name": "Copy"}));
    assert_eq!(r["count"], net["count"], "{r}");
    assert_eq!(r["degree"], net["degree"], "{r}");
    assert_eq!(r["knots"], net["knots"], "{r}");
    assert_eq!(r["closed"]["u"], json!(true), "{r}");
    let again = run(&mut s, "model.control_net", json!({"body": "Copy", "face": LENS_WALL}));
    assert_eq!(again["control_points"], net["control_points"], "{again}");
}

/// F4: a net whose description disagrees with it, a field no net has, a ragged grid and a net
/// collapsed to a point are each refused with their code, and no feature is made.
#[test]
fn a_net_that_does_not_hold_together_is_refused_with_its_code() {
    let mut s = Session::default();
    let mut counted = square_net();
    counted["count"] = json!({"u": 3, "v": 2});
    assert!(from_net_refused(&mut s, json!({"net": counted})).contains("knots_disagree"));
    let mut both = square_net();
    both["knots"] = json!({"u": [0, 0, 1, 1], "v": [0, 0, 1, 1]});
    both["distinct_knots"] = json!({"u": [{"value": 0, "multiplicity": 2}, {"value": 2, "multiplicity": 2}], "v": [{"value": 0, "multiplicity": 2}, {"value": 1, "multiplicity": 2}]});
    assert!(from_net_refused(&mut s, json!({"net": both})).contains("knots_disagree"));
    let mut weighted = square_net();
    weighted["surface"] = json!("rational_spline");
    assert!(from_net_refused(&mut s, json!({"net": weighted})).contains("knots_disagree"));
    let mut extra = square_net();
    extra["colour"] = json!("red");
    assert!(from_net_refused(&mut s, json!({"net": extra})).contains("colour"));
    let mut typed = square_net();
    typed["trimmed"] = json!("yes");
    assert!(from_net_refused(&mut s, json!({"net": typed})).contains("trimmed"));
    let ragged = json!({"degree": {"u": 1, "v": 1}, "control_points": [[[0, 0, 0], [0, 10, 0]], [[10, 0, 0]]]});
    assert!(from_net_refused(&mut s, json!({"net": ragged})).contains("ragged"));
    let point = json!({"degree": {"u": 1, "v": 1}, "control_points": [[[1, 1, 1], [1, 1, 1]], [[1, 1, 1], [1, 1, 1]]]});
    assert!(from_net_refused(&mut s, json!({"net": point})).contains("degenerate"));
    assert!(s.doc.features.is_empty());
}

/// F5: what the net says of the face it came from is read and left: a trimmed face's net and one
/// that faced the other way each make the sheet with a warning.
#[test]
fn a_trimmed_face_net_makes_its_whole_surface_with_a_warning() {
    let mut s = Session::default();
    let mut net = square_net();
    net["trimmed"] = json!(true);
    net["same_sense"] = json!(false);
    let r = run(&mut s, "surface.from_net", json!({"net": net}));
    let warnings = r["param_warnings"].as_array().unwrap();
    assert!(warnings.iter().any(|w| w.as_str().unwrap().contains("trimmed")), "{r}");
    assert!(warnings.iter().any(|w| w.as_str().unwrap().contains("reverse_normal")), "{r}");
}

/// F6: a net with more points than a client may draw is refused before any is read.
#[test]
fn a_net_past_the_point_limit_is_refused() {
    let mut s = Session::default();
    let row = vec![json!([0, 0, 0]); 300];
    let net = json!({"degree": {"u": 1, "v": 1}, "control_points": vec![Value::Array(row); 300]});
    assert!(from_net_refused(&mut s, json!({"net": net})).contains("too_many_points"));
}

// ---- timeline.redefine -----------------------------------------------------------------------

/// The feature named `name`: its id, and how many features the design has.
fn feature_and_count(s: &Session, name: &str) -> (u64, usize) {
    (s.doc.find_feature(name).unwrap().id, s.doc.features.len())
}

/// R1: an edit of a rebuild (`timeline.redefine`) changes its spans in place: the lens wall's
/// four even spans (7 × 2, T1) become eight (11 × 2: the eight-span knots hold the four-span
/// ones, so the wall is still exact and the solid keeps its 4880 mm³), the feature keeps its id
/// and no feature is added. Undo gives the four spans back.
#[test]
fn a_rebuild_is_redefined_in_place() {
    let mut s = Session::default();
    lens(&mut s);
    let params = |spans: u32| json!({"faces": [LENS_WALL], "degree": {"u": 3, "v": 1}, "spans": {"u": spans, "v": 1}, "tolerance": 1e-6});
    let mut first = params(4);
    first["name"] = json!("Rebuild");
    run(&mut s, "surface.rebuild", first);
    assert_eq!(count(&mut s, "Lens", LENS_WALL), (7, 2));
    let before = feature_and_count(&s, "Rebuild");
    run(&mut s, "timeline.redefine", json!({"feature": "Rebuild", "command": "surface.rebuild", "params": params(8)}));
    assert_eq!(feature_and_count(&s, "Rebuild"), before);
    assert_eq!(count(&mut s, "Lens", LENS_WALL), (11, 2));
    assert!((volume(&s, "Lens") - 4880.0).abs() <= 1e-6, "{}", volume(&s, "Lens"));
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(count(&mut s, "Lens", LENS_WALL), (7, 2));
}

/// R2: an edit of a sheet made from a net gives it the new net, in place, in a component moved
/// 10 along x and turned 30° about z after the sheet was made. A `world` net is where the sheet
/// is shown, for the edit as for a new feature: the 20 × 10 rectangle's sheet spans x 0…20,
/// y 0…10 in z = 0 (200 mm²), not the rectangle turned and moved with the component. The feature
/// keeps its id and its body, and no feature is added. Undo gives the square back where it was
/// shown.
#[test]
fn a_sheet_from_a_net_is_redefined_in_place_where_it_is_shown() {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
    run(&mut s, "surface.from_net", json!({"net": square_net(), "body_name": "Square", "name": "Net"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let turn = json!({"occurrence": "Part:1", "space": "world", "translate": [10, 0, 0], "axis": [0, 0, 1], "angle": "30 deg"});
    run(&mut s, "occurrence.move", turn);
    run(&mut s, "component.activate", json!({"component": "Part"}));
    let shown = |s: &Session| solidcraft_kernel::measure(&s.world_state().unwrap().body("Square").unwrap().body).unwrap().bbox;
    let near = |a: Vec3, b: Vec3| (a.x - b.x).abs() <= 1e-6 && (a.y - b.y).abs() <= 1e-6 && (a.z - b.z).abs() <= 1e-6;
    let moved = shown(&s);
    assert!(!near(moved.min, Vec3::new(0.0, 0.0, 0.0)), "the component is moved: {moved:?}");
    let before = feature_and_count(&s, "Net");
    let rectangle = json!({"degree": {"u": 1, "v": 1}, "control_points": [[[0, 0, 0], [0, 10, 0]], [[20, 0, 0], [20, 10, 0]]]});
    run(&mut s, "timeline.redefine", json!({"feature": "Net", "command": "surface.from_net", "params": {"net": rectangle}}));
    assert_eq!(feature_and_count(&s, "Net"), before);
    let edited = shown(&s);
    assert!(near(edited.min, Vec3::new(0.0, 0.0, 0.0)) && near(edited.max, Vec3::new(20.0, 10.0, 0.0)), "{edited:?}");
    assert!((area(&s, "Square") - 200.0).abs() <= 1e-9, "{}", area(&s, "Square"));
    run(&mut s, "edit.undo", json!({}));
    let back = shown(&s);
    assert!(near(back.min, moved.min) && near(back.max, moved.max), "{back:?} vs {moved:?}");
}

/// #36719: a rebuild leaves its face's u, v, and sense as they were, so a later rebuild puts its
/// spans along the same direction with the earlier one suppressed. The loft between two cubics is
/// 2 (u, across the sections) x 4; "Same net" keeps that, and 6 cubic spans along u give 9 x 4.
#[test]
fn a_rebuild_keeps_the_face_s_directions_so_an_earlier_one_can_be_suppressed() {
    let mut s = Session::default();
    run(&mut s, "construct.plane.offset", json!({"base": "XY", "offset": 30, "name": "Up"}));
    let mut curves = Vec::new();
    for (plane, name, points) in
        [("XY", "S1", json!([[0, 0], [10, 10], [20, -10], [30, 0]])), ("Up", "S2", json!([[0, 5], [10, -3], [20, 7], [30, 0]]))]
    {
        run(&mut s, "sketch.create", json!({"plane": plane, "name": name}));
        let c = run(&mut s, "sketch.spline.control_point", json!({"points": points}))["curves"][0].clone();
        run(&mut s, "sketch.finish", json!({}));
        curves.push(json!({"sketch": name, "curves": [c]}));
    }
    run(&mut s, "surface.loft", json!({"sections": curves, "body_name": "Skin"}));
    let net = |s: &mut Session| {
        let r = run(s, "model.control_net", json!({"body": "Skin", "face": {"index": 0}}));
        (r["count"].clone(), r["same_sense"].clone())
    };
    assert_eq!(net(&mut s), (json!({"u": 2, "v": 4}), json!(false)));
    let same = json!({"faces": [[0, 0, 0]], "degree": {"u": 1, "v": 3}, "spans": {"u": 1, "v": 1}, "tolerance": 0.001, "name": "Same net"});
    run(&mut s, "surface.rebuild", same);
    assert_eq!(net(&mut s), (json!({"u": 2, "v": 4}), json!(false)));
    let finer = json!({"faces": [[0, 0, 0]], "degree": {"u": 3, "v": 3}, "spans": {"u": 6, "v": 1}, "tolerance": 0.001});
    run(&mut s, "surface.rebuild", finer);
    assert_eq!(net(&mut s), (json!({"u": 9, "v": 4}), json!(false)));
    run(&mut s, "timeline.suppress", json!({"feature": "Same net", "suppressed": true}));
    assert_eq!(net(&mut s), (json!({"u": 9, "v": 4}), json!(false)));
}

/// A converted flat face leaves a body the next features take (each volume by hand). 8 mm tall
/// prisms, their top converted, then drilled through (radius 1), joined to a 2 mm square post 2 mm
/// out of the top, and cut 3 mm deep by that square:
/// - a 15 by 10 plate with a round end of radius 5, 150 + 25π/2 mm²: 1514.159 - 8π = 1489.0265 mm³
///   after the hole. Its arc runs on smoothly from its sides, where the net of its edges fails the
///   body check, so the reply says `trimmed: true`;
/// - the slot with a round end on both sides, 150 + 25π mm², the same;
/// - the triangle with two sides of 20 at 60°, 100√3 mm²: on the whole net of its edges
///   (`trimmed: false`).
///
/// The hole goes in with every other face converted as well.
#[test]
fn a_body_with_a_converted_flat_face_takes_the_next_features() {
    use std::f64::consts::PI;
    let line = |points: Value| ("sketch.line", json!({"points": points}));
    let arc = |start: Value, through: Value, end: Value| ("sketch.arc.three_point", json!({"start": start, "end": end, "through": through}));
    let end = arc(json!([15, 0]), json!([20, 5]), json!([15, 10]));
    let round = vec![line(json!([[0, 10], [0, 0], [15, 0]])), end.clone(), line(json!([[15, 10], [0, 10]]))];
    let slot = vec![line(json!([[0, 0], [15, 0]])), end, line(json!([[15, 10], [0, 10]])), arc(json!([0, 10]), json!([-5, 5]), json!([0, 0]))];
    let triangle = vec![("sketch.line", json!({"points": [[0, 0], [20, 0], ["20*cos(60)", "20*sin(60)"]], "closed": true}))];
    let wall = |at: [f64; 3]| json!(at);
    let (half, root) = (25.0 * PI / 2.0, 100.0 * 3.0_f64.sqrt());
    let cases = [
        ("round end", round, 150.0 + half, true, vec![wall([0.0, 5.0, 4.0]), wall([7.0, 0.0, 4.0]), wall([20.0, 5.0, 4.0])]),
        ("slot", slot, 150.0 + 2.0 * half, true, vec![wall([-5.0, 5.0, 4.0]), wall([7.0, 0.0, 4.0]), wall([20.0, 5.0, 4.0])]),
        ("triangle", triangle, root, false, vec![wall([10.0, 0.0, 4.0])]),
    ];
    let hole =
        || ("solid.cylinder", json!({"base": [10, 5, -1], "radius": 1, "height": 20, "axis": [0, 0, 1], "operation": "cut", "targets": ["P"]}));
    let square =
        |z: f64, op: &str| ("solid.box", json!({"corner": [9, 4, z], "length": 2, "width": 2, "height": 3, "operation": op, "targets": ["P"]}));
    for (what, sides, area, trimmed, walls) in cases {
        let top = json!([10, 5, 8]);
        let mut all = vec![top.clone(), json!([10, 5, 0])];
        all.extend(walls);
        for (faces, (command, tool), more) in [
            (vec![top.clone()], hole(), -8.0 * PI),
            (all, hole(), -8.0 * PI),
            (vec![top.clone()], square(7.0, "join"), 8.0),
            (vec![top], square(5.0, "cut"), -12.0),
        ] {
            let mut s = Session::default();
            run(&mut s, "sketch.create", json!({"plane": "XY"}));
            for (draw, params) in &sides {
                run(&mut s, draw, params.clone());
            }
            run(&mut s, "sketch.finish", json!({}));
            run(&mut s, "solid.extrude", json!({"distance": 8, "body_name": "P"}));
            let r = convert(&mut s, json!({"faces": faces, "body": "P"}));
            assert_eq!(r["faces"][0]["trimmed"], json!(trimmed), "{what}: {r}");
            assert!(near(volume(&s, "P"), 8.0 * area), "{what}: {}", volume(&s, "P"));
            run(&mut s, command, tool);
            let want = 8.0 * area + more;
            assert!(near(volume(&s, "P"), want), "{what}, {command}: {}, not {want}", volume(&s, "P"));
        }
    }
}
