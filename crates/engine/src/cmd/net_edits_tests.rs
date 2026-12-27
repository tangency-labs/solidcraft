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

/// The way the body's face nearest `at`, a point within 0.01 mm of it, faces there: its unit
/// normal, on the side the face is turned to.
fn outward(s: &Session, body: &str, at: [f64; 3]) -> [f64; 3] {
    let state = s.world_state().unwrap();
    let query = solidcraft_kernel::query::Query::of(&state.body(body).unwrap().body);
    let (at, accept) = (Vec3::from(at), 0.01);
    let (_, face) = query.faces_at(at, accept)[0];
    let uv = query.face_uv(face, at, accept).unwrap();
    query.face_normal(face, uv).unwrap().into()
}

/// The side of each of the body's faces, in face order: whether it runs along its surface.
fn senses(s: &mut Session, body: &str) -> Vec<bool> {
    (0..face_count(s, body))
        .map(|i| run(s, "model.control_net", json!({"body": body, "face": {"index": i}}))["same_sense"].as_bool().unwrap())
        .collect()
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

/// The most a new dense loft has along it. On the exact union of its sections' knots it would be
/// 352: 199 and 149 inner ones (one at each fit point between the ends) and the cubic's 4. On the
/// knots they need it is 293, built and in a model of the removal, and a few more or less where a
/// knot's error is near the tolerance.
const DENSE_FEWER: u64 = 300;

/// T3: the dense loft (one face the whole way along, its sections on the knots they need within
/// the kernel's approximation tolerance, tangency-labs/solidcraft#34057: fewer than their exact
/// union) rebuilt to 100 cubic spans along (103 control points) and its one ruled span across,
/// within 0.02 mm. The fit runs by the length along the wave, L = 121.25 mm (its area, 2424.918,
/// over its height), so a span is h = 1.21 mm. A cubic spline misses a curve c(s) by about
/// (5/384) h⁴ max|c⁗|; at a crest, where the curvature is κ = a k² (a = 3, k = 2π/19), c⁗ is
/// κ″ − κ³ = −κ (k² (1 + 3 a² k²) + κ²) = 0.177 mm⁻³. That is 5e-3 mm for a smooth wave, and a
/// spline through 151 points has steps in its third derivative that the 100 spans don't share, so
/// the bound may be a few times that: the rebuild is kept with it above 0 and within the tolerance.
/// At 20 spans (h = 6.06 mm, a third of a wave) it cannot follow the wave: the estimate is far
/// past the tolerance, and the rebuild is refused.
#[test]
fn a_dense_loft_rebuilds_lighter_within_its_tolerance_and_is_refused_past_it() {
    let mut s = Session::default();
    dense_loft(&mut s);
    let on = [50.0, 3.0 * cad_geom::det::sin(2.0 * std::f64::consts::PI * 50.0 / 19.0), 0.0];
    let (u, v) = count(&mut s, "Wave", on);
    eprintln!("the new dense loft: {u} x {v} control points in {} faces", face_count(&s, "Wave"));
    assert_eq!(face_count(&s, "Wave"), 1, "one face the whole way along");
    assert!(u == 2 && v > 103 && v <= DENSE_FEWER, "{u} x {v}");
    let r = run(&mut s, "surface.rebuild", json!({"faces": [on], "degree": {"u": 1, "v": 3}, "spans": {"u": 1, "v": 100}, "tolerance": 0.02}));
    assert_eq!(r["faces"][0]["before"]["count"], json!({"u": u, "v": v}), "{r}");
    assert_eq!(r["faces"][0]["after"]["count"], json!({"u": 2, "v": 103}), "{r}");
    let bound = r["faces"][0]["bound_mm"].as_f64().unwrap();
    eprintln!("T3: bound at 100 spans {bound:e} mm in {} ms", r["ms"]);
    assert!(bound > 0.0 && bound <= 0.02, "{r}");
    run(&mut s, "edit.undo", json!({}));
    let why = refused(&mut s, json!({"faces": [on], "degree": {"u": 1, "v": 3}, "spans": {"u": 1, "v": 20}, "tolerance": 0.02}));
    assert!(why.contains("past_tolerance"), "{why}");
}

/// `dense-wave-loft-0.69.0.sc` was saved by SolidCraft 0.69.0 from the commands of `dense_loft`
/// (that release's `solidcraft-cli run --save`, the waves' points computed with `math.sin`):
/// 0.69.0 skinned the sheet on the exact union of its sections' knots, 2 x 129 control points at
/// (50, y, 0), in 8 faces with 25 edges and 18 vertices, 2424.918397 mm2. On open the loft is
/// marked `union_knots` (`format/pending/surface-loft-union-knots.rs`), so it is built on that same
/// union: the window shows it as saved, the rebuild beside it finds nothing that came out
/// differently, and the sheet keeps its 2 x 129 net, its 8 faces and its area (the same skin of
/// the same rows). A new loft of the same sections is skinned on the knots they need, fewer than
/// their union ([`DENSE_FEWER`]), in one face, with the area within 1e-6 of the saved one (each
/// section still on the face within the kernel's approximation tolerance).
///
/// Built here, its faces all face one way (#36364): a sheet faces its first curve's direction
/// crossed with its plane's normal, here +x turned by dy/dx crossed with +z, whose y is always
/// negative. 0.69.0 had turned only the face at the lower curve's middle (x = 50) that way, from
/// x = 24.5 to 61.3, and left its seven neighbours facing the other. A new loft is one face, facing
/// that way too.
#[test]
fn a_dense_loft_saved_by_0_69_0_reopens_on_the_knots_it_needs() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/dense-wave-loft-0.69.0.sc");
    let on = [50.0, 3.0 * cad_geom::det::sin(2.0 * std::f64::consts::PI * 50.0 / 19.0), 0.0];
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path.to_string_lossy()}));
    assert_eq!(count(&mut s, "Wave", on), (2, 129), "shown as saved");
    let saved = area(&s, "Wave");
    assert!((saved - 2424.918397).abs() < 1e-6 * saved, "{saved}");
    let said = s.settle_recheck(true).join(" ");
    assert!(!said.contains("came out differently"), "{said}");
    assert!(s.model.results.iter().all(|r| r.error.is_none() && r.warning.is_none()), "{:?}", s.model.results);
    assert_eq!(count(&mut s, "Wave", on), (2, 129), "built here as 0.69.0 built it");
    assert_eq!(face_count(&s, "Wave"), 8);
    assert!((area(&s, "Wave") - saved).abs() < 1e-9 * saved, "{} vs {saved}", area(&s, "Wave"));
    let saved_sides = senses(&mut s, "Wave");
    assert!(saved_sides.iter().all(|forward| *forward == saved_sides[0]), "every face faces one way: {saved_sides:?}");
    assert!(outward(&s, "Wave", on)[1] < 0.0, "the way 0.69.0 turned the one at x = 50");

    let mut fresh = Session::default();
    dense_loft(&mut fresh);
    let (u, v) = count(&mut fresh, "Wave", on);
    assert!(u == 2 && v <= DENSE_FEWER, "a new loft of the same sections: {u} x {v}");
    assert_eq!(face_count(&fresh, "Wave"), 1);
    assert!((area(&fresh, "Wave") - saved).abs() < 1e-6 * saved, "{} vs {saved}", area(&fresh, "Wave"));
    assert!(outward(&fresh, "Wave", on)[1] < 0.0, "a new loft faces the way the saved one does at x = 50");
    let sides = senses(&mut fresh, "Wave");
    assert!(sides.iter().all(|forward| *forward == sides[0]), "every face of a new loft faces one way: {sides:?}");
}

/// A new dense loft thickens: its one column is one face (a thicken
/// refuses a sheet whose faces face different ways, as 0.69.0's own loft of these sections has
/// them). By 1 mm to one side, every plane section of the wave wall gains
/// length · 1 ± θ/2 · 1², θ the angle its tangent turns between its ends: within atan(6π/19) to
/// either side, so |θ| ≤ 2 · 0.782 = 1.564 and the volume is the area · 1 mm within
/// 20 · 1.564 / 2 = 15.7 mm³. The wave's least radius, 1 / (3 (2π/19)²) = 3.05 mm, clears the
/// 1 mm.
#[test]
fn a_new_dense_loft_faces_one_way_and_thickens() {
    let mut s = Session::default();
    dense_loft(&mut s);
    let sheet = area(&s, "Wave");
    run(&mut s, "surface.thicken", json!({"bodies": ["Wave"], "thickness": 1}));
    let state = s.world_state().unwrap();
    let solid = solidcraft_kernel::measure(&state.bodies.last().unwrap().body).unwrap().volume;
    assert!((solid - sheet).abs() <= 15.7, "{solid} vs {sheet}");
}

/// A loft 0.69.0 makes as one face stays one face, facing as it did, and thickens. The sections
/// are y = 5 sin(2πx/60) over x = 0…100 through 61 and 41 fit points, 20 apart: the 0.69.0
/// release CLI gives one face. Their splines come as Bezier pieces; with a knot left full where a
/// point beside it moved, the sheet was cut at x = 95 into two faces, of which only the one at
/// the lower curve's middle was turned to the section's side (+x crossed with +z: −y).
#[test]
fn a_loft_of_one_face_is_not_cut_where_its_net_gets_lighter() {
    let mut s = Session::default();
    let points = |n: usize| -> Value {
        (0..=n)
            .map(|i| {
                let x = 100.0 * i as f64 / n as f64;
                json!([x, 5.0 * cad_geom::det::sin(2.0 * std::f64::consts::PI * x / 60.0)])
            })
            .collect()
    };
    run(&mut s, "construct.plane.offset", json!({"base": "XY", "offset": 20, "name": "Upper"}));
    let a = spline(&mut s, json!("XY"), "Low", points(60), false);
    let b = spline(&mut s, json!("Upper"), "High", points(40), false);
    run(&mut s, "surface.loft", json!({"sections": [{"sketch": "Low", "curves": [a]}, {"sketch": "High", "curves": [b]}], "body_name": "Wave"}));
    assert_eq!(face_count(&s, "Wave"), 1);
    assert!(outward(&s, "Wave", [15.0, 5.0, 0.0])[1] < 0.0);
    run(&mut s, "surface.thicken", json!({"bodies": ["Wave"], "thickness": 0.2}));
}

/// The dense loft as SolidCraft 0.69.0 saved it, with an Edit Face that drags its lower edge
/// (`dense-wave-loft-edit-face-0.69.0.sc`: that release's `solidcraft-cli run --save` of
/// [`dense_loft`]'s commands, the waves' points computed with `math.sin`, then `surface.edit_face`
/// moving net point [0, 60] by (0, 0, -2)). 0.69.0 skinned the sections on the exact union of
/// their knots, 2 × 129 control points, and the Edit Face's field is on that net. Opened here the
/// loft is marked `union_knots` (`format/pending/surface-loft-union-knots.rs`): it is built on
/// the same union, so the window shows the design as saved, the rebuild beside it finds nothing
/// different, and every feature builds. Without the mark the loft is skinned on the knots its
/// sections need, in one face instead of 8, and the Edit Face, made on the fourth of them
/// (`F4:face:3`), has lost its face, which is why saved lofts keep the union. A new loft gets the
/// lighter net.
#[test]
fn a_dense_loft_with_an_edit_face_saved_by_0_69_0_opens_as_saved_and_a_new_loft_is_lighter() {
    fn loft(f: &&mut Value) -> bool {
        f["type"] == json!("surface_loft")
    }
    // The face's net as [across, along]: the edited face may number its directions either way.
    let net = |s: &mut Session, at: [f64; 3]| {
        let (u, v) = count(s, "Wave", at);
        [u.min(v), u.max(v)]
    };
    let y = 3.0 * cad_geom::det::sin(2.0 * std::f64::consts::PI * 50.0 / 19.0);
    let mid = [50.0, y, 10.0];
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/dense-wave-loft-edit-face-0.69.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    assert_eq!(net(&mut opened, mid), [2, 129], "shown as 0.69.0 saved it");
    let said = opened.settle_recheck(true).join(" ");
    assert!(!said.contains("came out differently"), "{said}");
    assert_eq!(net(&mut opened, mid), [2, 129], "built here as 0.69.0 built it");
    assert!(opened.model.results.iter().all(|r| r.error.is_none()), "every feature builds, the Edit Face included");
    let mut saved: Value = serde_json::from_str(&opened.doc.to_json()).unwrap();
    let features = saved["features"].as_array_mut().unwrap();
    assert!(features.iter_mut().filter(loft).all(|f| f["union_knots"] == json!(true)), "the mark is saved");
    for f in features.iter_mut().filter(loft) {
        f.as_object_mut().unwrap().remove("union_knots");
    }
    let unmarked = Session::new(solidcraft_doc::Document::from_json(&saved.to_string()).unwrap());
    let failed: Vec<String> = unmarked.model.results.iter().filter_map(|r| r.error.clone()).collect();
    assert!(failed.len() == 1 && failed[0].contains("`F4:face:3` no longer exists"), "{failed:?}");
    assert_eq!(face_count(&unmarked, "Wave"), 1, "without the mark: one face, not 8");

    let mut fresh = Session::default();
    dense_loft(&mut fresh);
    assert_eq!(face_count(&fresh, "Wave"), 1, "a new loft");
    let [across, along] = net(&mut fresh, mid);
    assert!(across == 2 && along <= DENSE_FEWER, "a new loft: {across} x {along}");
    assert!(!fresh.doc.to_json().contains("union_knots"), "a new loft saves no mark");
}

/// A 60° arc of radius 36 about the origin on XY (`Low`, from (36, 0)) and, 20 above it, the cubic
/// (36 − 18 t³, 36 t) as a control-point spline (`High`) on the inner knots 1/4, 1/2 and 3/4: point
/// i is the cubic's blossom at knots i + 1, i + 2, i + 3, x = 36 − 18 abc and y = 12 (a + b + c),
/// the middle one moved 1e-8 mm in x. Lofted into `Strip` by the feature `Loft`, one ruled face.
fn arc_and_cubic(s: &mut Session) {
    run(s, "construct.plane.offset", json!({"base": "XY", "offset": 20, "name": "Upper"}));
    let end = [18.0, 36.0 * cad_geom::det::sin(std::f64::consts::FRAC_PI_3)];
    run(s, "sketch.create", json!({"plane": "XY", "name": "Low"}));
    run(s, "sketch.arc.center_point", json!({"center": [0, 0], "start": [36, 0], "end": end}));
    run(s, "sketch.finish", json!({}));
    run(s, "sketch.create", json!({"plane": "Upper", "name": "High"}));
    let points = json!([[36, 0], [36, 3], [36, 9], [34.312_500_01, 18], [29.25, 27], [22.5, 33], [18, 36]]);
    run(s, "sketch.spline.control_point", json!({"points": points}));
    run(s, "sketch.finish", json!({}));
    run(s, "surface.loft", arc_loft(json!({"name": "Loft"})));
}

/// The parameters of the loft of [`arc_and_cubic`], with `more`.
fn arc_loft(more: Value) -> Value {
    let mut p = json!({"sections": [{"sketch": "Low", "curves": ["a1"]}, {"sketch": "High", "curves": ["s1"]}], "body_name": "Strip"});
    p.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
    p
}

/// The point of the strip of [`arc_and_cubic`] halfway along and halfway up: (36 cos 30°, 18) below
/// and (36 − 18/8, 18) above, by the symmetry of the arc about its middle, and x the mean of both.
/// The 1e-8 mm move is far within a pick's reach.
fn middle_of_the_strip() -> [f64; 3] {
    [f64::midpoint(36.0 * cad_geom::det::cos(std::f64::consts::FRAC_PI_6), 33.75), 18.0, 10.0]
}

/// tangency-labs/solidcraft#35142: a loft between an arc and a spline takes the knots its sections
/// need, and one saved before keeps the union its Edit Face was made on.
///
/// The arc has no inner knot and the cubic three, so their union is 2 × 7 points, rational. The
/// cubic is off a single one by about 1e-8 mm, so the middle knot can go within the kernel's
/// approximation tolerance (5e-6 mm) and the first and the last are kept: a new loft has 2 × 6.
///
/// `arc-loft-edit-face-0.72.0.sc` was saved by SolidCraft 0.72.0 (its `solidcraft-cli run --save`) from the
/// commands of [`arc_and_cubic`] and a `surface.edit_face` at the strip's middle that moves net point
/// [0, 3] by (0, 0, -2). 0.72.0 gives the loft 2 × 7 points. Opened here the loft is marked
/// (`format/pending/surface-loft-union-rational-knots.rs`, or `surface-loft-union-knots.rs` before
/// it), so the design is as it was saved and everything builds. Without a mark the loft has its 2 × 6
/// points, and the Edit Face is refused: a rational surface takes an edit only on the net it was
/// made on. With the new mark alone the union is back, and the edit with it.
#[test]
fn a_loft_through_an_arc_saved_by_0_72_0_keeps_its_net_and_a_new_one_is_lighter() {
    let at = middle_of_the_strip();
    let net = |s: &mut Session| {
        let (u, v) = count(s, "Strip", at);
        [u.min(v), u.max(v)]
    };
    let errors = |s: &Session| s.model.results.iter().filter_map(|r| r.error.clone()).collect::<Vec<String>>();
    let mut fresh = Session::default();
    arc_and_cubic(&mut fresh);
    assert_eq!(face_count(&fresh, "Strip"), 1);
    assert_eq!(net(&mut fresh), [2, 6], "a new loft");
    let new = fresh.doc.to_json();
    assert!(!new.contains("union_knots") && !new.contains("union_rational_knots"), "a new loft saves no mark");

    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/arc-loft-edit-face-0.72.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    let said = opened.settle_recheck(true).join(" ");
    assert!(!said.contains("came out differently"), "{said}");
    assert_eq!(errors(&opened), Vec::<String>::new(), "every feature builds, the Edit Face included");
    let dented = area(&opened, "Strip");

    let marked = |every: bool, rational: bool| {
        let mut design: Value = serde_json::from_str(&opened.doc.to_json()).unwrap();
        for f in design["features"].as_array_mut().unwrap().iter_mut().filter(|f| f["type"] == json!("surface_loft")) {
            f["union_knots"] = json!(every);
            f["union_rational_knots"] = json!(rational);
        }
        Session::new(solidcraft_doc::Document::from_json(&design.to_string()).unwrap())
    };
    for (every, rational) in [(true, false), (false, true)] {
        let s = marked(every, rational);
        assert_eq!(errors(&s), Vec::<String>::new(), "{every} {rational}");
        assert!((area(&s, "Strip") - dented).abs() <= 1e-9 * dented, "{} vs {dented}", area(&s, "Strip"));
    }
    let failed = errors(&marked(false, false));
    assert!(failed.len() == 1 && failed[0].contains("net it was made on"), "{failed:?}");
}

/// The same design as a build wrote it that had the polynomial half of this change alone (#34057)
/// and lofted it anew: `format_pending` names `surface-loft-union-knots` and not
/// `surface-loft-union-rational-knots`, and the loft has neither mark. That build skinned a column
/// with an arc on the union, so the loft is marked `union_rational_knots` on open, the other step
/// is not run again, and the Edit Face finds its net.
#[test]
fn a_loft_through_an_arc_saved_between_the_two_changes_keeps_its_net() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/arc-loft-edit-face-0.72.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    let mut design: Value = serde_json::from_str(&opened.doc.to_json()).unwrap();
    let pending = design["format_pending"].as_array_mut().unwrap();
    let before = pending.len();
    pending.retain(|name| name != "surface-loft-union-rational-knots");
    assert_eq!(pending.len() + 1, before, "written by this build with both changes");
    assert!(pending.iter().any(|name| name == "surface-loft-union-knots"), "{pending:?}");
    for f in design["features"].as_array_mut().unwrap().iter_mut().filter(|f| f["type"] == json!("surface_loft")) {
        let loft = f.as_object_mut().unwrap();
        loft.remove("union_knots");
        loft.remove("union_rational_knots");
    }
    let s = Session::new(solidcraft_doc::Document::from_json(&design.to_string()).unwrap());
    match &s.doc.find_feature("Loft").unwrap().kind {
        FeatureKind::SurfaceLoft { union_knots, union_rational_knots, .. } => assert_eq!([*union_knots, *union_rational_knots], [false, true]),
        _ => panic!("a surface loft"),
    }
    let errors: Vec<String> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
    assert_eq!(errors, Vec::<String>::new(), "every feature builds, the Edit Face included");
}

/// The mark of a loft through an arc goes with its sections, as the other one does: kept by an OK
/// in the loft's dialog and by an edit of something else, dropped by a new section, and left as an
/// edit sets it. The kept net is the union, 2 × 7; the needed one 2 × 6 ([`arc_and_cubic`]). The new
/// sections are the same two the other way round.
#[test]
fn a_loft_through_an_arc_keeps_its_mark_until_its_sections_change() {
    let mark = |s: &Session| match &s.doc.find_feature("Loft").unwrap().kind {
        FeatureKind::SurfaceLoft { union_knots, union_rational_knots, .. } => [*union_knots, *union_rational_knots],
        _ => panic!("a surface loft"),
    };
    let along = |s: &mut Session| {
        let (u, v) = count(s, "Strip", middle_of_the_strip());
        u.max(v)
    };
    let mut s = Session::default();
    arc_and_cubic(&mut s);
    assert_eq!(mark(&s), [false; 2]);
    run(&mut s, "timeline.edit", json!({"feature": "Loft", "set": {"union_rational_knots": true}}));
    assert_eq!((mark(&s), along(&mut s)), ([false, true], 7));
    run(&mut s, "timeline.redefine", json!({"feature": "Loft", "command": "surface.loft", "params": arc_loft(json!({}))}));
    assert_eq!((mark(&s), along(&mut s)), ([false, true], 7), "the same sections");
    run(&mut s, "timeline.edit", json!({"feature": "Loft", "set": {"stays_surface": true}}));
    assert_eq!((mark(&s), along(&mut s)), ([false, true], 7), "an edit of something else");
    let saved = s.doc.to_json();

    run(&mut s, "timeline.edit", json!({"feature": "Loft", "set": {"union_rational_knots": false}}));
    assert_eq!((mark(&s), along(&mut s)), ([false; 2], 6), "as the edit says");

    let mut s = Session::new(solidcraft_doc::Document::from_json(&saved).unwrap());
    assert_eq!(mark(&s), [false, true], "saved with its mark");
    let mut other = arc_loft(json!({}));
    other["sections"] = json!([{"sketch": "High", "curves": ["s1"]}, {"sketch": "Low", "curves": ["a1"]}]);
    run(&mut s, "timeline.redefine", json!({"feature": "Loft", "command": "surface.loft", "params": other}));
    assert_eq!((mark(&s), along(&mut s)), ([false; 2], 6), "other sections");
}

/// What comes after a loft through an arc still builds on the lighter net: thickened by 1 mm, its
/// volume is its area times 1 mm but for the bend. A wall of area A thickened by t to one side has
/// A t ± t²/2 ∫ |κ₁ + κ₂| dA; the strip is 20 high and turns by 60° below and atan(54/36) = 56.3°
/// above, so the bend adds about 20 · 1.05 / 2 = 10.5 mm³ to some 780: within 3 %.
#[test]
fn a_new_loft_through_an_arc_thickens() {
    let mut s = Session::default();
    arc_and_cubic(&mut s);
    let sheet = area(&s, "Strip");
    run(&mut s, "surface.thicken", json!({"bodies": ["Strip"], "thickness": 1}));
    let state = s.world_state().unwrap();
    let solid = solidcraft_kernel::measure(&state.bodies.last().unwrap().body).unwrap().volume;
    assert!((solid - sheet).abs() <= 0.03 * sheet, "{solid} vs {sheet}");
}

/// Two sections that are each almost one cubic, lofted into `Wall` by the feature `Loft`. `Low`
/// (z = 0) is (36 t, 32 t³) as a control-point spline of seven points, whose inner knots are the
/// quarters: point i is the cubic's blossom at knots i + 1, i + 2, i + 3, x = 12 (a + b + c) and
/// y = 32 abc. `High` (z = 20) is (36 t, 27 t³) on six points, inner knots 1/3 and 2/3. The
/// middle point of each is moved 1e-8 mm up in y, so neither knot vector can be left exactly.
/// `Other` (z = 20) is (36 t, 54 t³) on `High`'s knots, moved alike.
fn two_near_cubics(s: &mut Session) {
    run(s, "construct.plane.offset", json!({"base": "XY", "offset": 20, "name": "Upper"}));
    for (name, plane, points) in [
        ("Low", "XY", json!([[0, 0], [3, 0], [9, 0], [18, 3.000_000_01], [27, 12], [33, 24], [36, 32]])),
        ("High", "Upper", json!([[0, 0], [4, 0], [12, 0], [24, 6.000_000_01], [32, 18], [36, 27]])),
        ("Other", "Upper", json!([[0, 0], [4, 0], [12, 0], [24, 12.000_000_01], [32, 36], [36, 54]])),
    ] {
        run(s, "sketch.create", json!({"plane": plane, "name": name}));
        let curve = run(s, "sketch.spline.control_point", json!({"points": points}))["curves"][0].clone();
        assert_eq!(curve, json!("s1"), "{name}");
        run(s, "sketch.finish", json!({}));
    }
    run(s, "surface.loft", near_cubic_loft("High", json!({"name": "Loft"})));
}

/// The parameters of the loft of `two_near_cubics` from `Low` to the sketch `top`, with `more`.
fn near_cubic_loft(top: &str, more: Value) -> Value {
    let mut p = json!({"sections": [{"sketch": "Low", "curves": ["s1"]}, {"sketch": top, "curves": ["s1"]}], "body_name": "Wall"});
    p.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
    p
}

/// The sections of the surface loft `Loft`, as saved, and whether it is on the exact union of
/// their knots.
fn sections_and_union(s: &Session) -> (Value, bool) {
    match &s.doc.find_feature("Loft").unwrap().kind {
        FeatureKind::SurfaceLoft { sections, union_knots, .. } => (json!(sections), *union_knots),
        _ => panic!("a surface loft"),
    }
}

/// A loft saved on the exact union of its sections' knots keeps it while its sections stay, so an
/// Edit Face that moves its lower side still finds the net it was made on; changing a section puts
/// the loft on the knots its sections need.
///
/// The union of the quarters and the thirds is five inner knots, 2 x 9 points. Moving one point by
/// 1e-8 mm moves the curve by less, so every inner knot can go within the kernel's approximation
/// tolerance (5e-6 mm) but the first and last, which are always kept: a loft on the knots it needs
/// has 1/4 and 3/4 only, 2 x 6 points, whichever top section it takes.
#[test]
fn a_saved_loft_keeps_its_net_until_its_sections_change() {
    let at = json!({"index": 0});
    // The loft at t = 1/2, halfway up: (18, 4) below and (18, 3.375) above.
    let middle = json!([18, 3.6875, 10]);
    let along = |s: &mut Session| {
        let net = run(s, "model.control_net", json!({"body": "Wall", "face": at}));
        let (u, v) = (net["count"]["u"].as_u64().unwrap(), net["count"]["v"].as_u64().unwrap());
        [u.min(v), u.max(v)]
    };
    let errors = |s: &Session| s.model.results.iter().filter_map(|r| r.error.clone()).collect::<Vec<String>>();
    let on_union = |s: &Session| sections_and_union(s).1;
    let redefine = |s: &mut Session, params: Value| {
        run(s, "timeline.redefine", json!({"feature": "Loft", "command": "surface.loft", "params": params}));
    };
    let mut s = Session::default();
    two_near_cubics(&mut s);
    assert!(!on_union(&s));
    assert_eq!(along(&mut s), [2, 6], "a new loft");
    // As a design saved before is marked on open.
    run(&mut s, "timeline.edit", json!({"feature": "Loft", "set": {"union_knots": true}}));
    assert_eq!(along(&mut s), [2, 9], "the exact union");
    let net = run(&mut s, "model.control_net", json!({"body": "Wall", "face": at}));
    let (rows, z) = (net["count"]["u"].as_u64().unwrap(), net["control_points"][0][0][2].as_f64().unwrap());
    assert!(rows == 2 && z.abs() < 1e-9, "the first row is Low's: {net}");
    run(&mut s, "surface.edit_face", json!({"face": middle, "body": "Wall", "moves": [{"at": [0, 4], "by": [0, 0, -2]}], "name": "Dent"}));
    assert_eq!(errors(&s), Vec::<String>::new());
    let dented = area(&s, "Wall");

    // OK in the loft's dialog, with nothing changed and with something else than its sections:
    // the same net, and the same edit on it.
    for more in [json!({}), json!({"stays_surface": false})] {
        redefine(&mut s, near_cubic_loft("High", more));
        assert!(on_union(&s), "the same sections");
        assert_eq!(errors(&s), Vec::<String>::new());
        assert_eq!(along(&mut s), [2, 9]);
        assert!((area(&s, "Wall") - dented).abs() <= 1e-9 * dented, "{} vs {dented}", area(&s, "Wall"));
    }
    run(&mut s, "timeline.edit", json!({"feature": "Loft", "set": {"stays_surface": true}}));
    assert!(on_union(&s), "an edit of something else keeps it too");

    // Another top section, by a redefine or by an edit: the knots it needs.
    run(&mut s, "timeline.delete", json!({"features": ["Dent"]}));
    let saved = s.doc.to_json();
    redefine(&mut s, near_cubic_loft("Other", json!({})));
    let (sections, on_union_still) = sections_and_union(&s);
    assert!(!on_union_still, "a new section");
    assert_eq!(along(&mut s), [2, 6]);
    let mut edited = Session::new(solidcraft_doc::Document::from_json(&saved).unwrap());
    assert!(on_union(&edited), "saved with its mark");
    run(&mut edited, "timeline.edit", json!({"feature": "Loft", "set": {"sections": sections}}));
    assert!(!on_union(&edited));
    assert_eq!(along(&mut edited), [2, 6]);
}

/// The mark goes by what a section picks, not by how the pick is written. Closed splines given as
/// curve loops are kept as given; the dialog's OK sends the same profile by its index, which is
/// kept by its whole boundary; and a section without profiles is the whole sketch. The loft keeps
/// its mark, and drops it when the index is another profile of the same sketch.
#[test]
fn a_saved_loft_keeps_its_mark_when_a_section_is_only_reworded() {
    let mut s = Session::default();
    run(&mut s, "construct.plane.offset", json!({"base": "XY", "offset": 20, "name": "Upper"}));
    let ring = |x: i32| json!({"points": [[x + 10, 0], [x, 10], [x - 10, 0], [x, -10]], "periodic": true});
    for (name, plane, middles) in [("Low", "XY", vec![0, 40]), ("High", "Upper", vec![0])] {
        run(&mut s, "sketch.create", json!({"plane": plane, "name": name}));
        for x in middles {
            run(&mut s, "sketch.spline.fit_point", ring(x));
        }
        run(&mut s, "sketch.finish", json!({}));
    }
    let loft = |low: Value, high: Value| json!({"sections": [{"sketch": "Low", "profiles": low}, {"sketch": "High", "profiles": high}], "body_name": "Tube"});
    let mut made = loft(json!([["s1"]]), json!([["s1"]]));
    made["name"] = json!("Loft");
    run(&mut s, "surface.loft", made);
    run(&mut s, "timeline.edit", json!({"feature": "Loft", "set": {"union_knots": true}}));
    let (given, marked) = sections_and_union(&s);
    assert!(marked);
    run(&mut s, "timeline.redefine", json!({"feature": "Loft", "command": "surface.loft", "params": loft(json!([0]), json!([0]))}));
    let (reworded, marked) = sections_and_union(&s);
    assert_ne!(given, reworded, "the same profiles, written another way");
    assert!(marked, "the same sections");
    // `High` has one profile: the whole sketch, named by no profiles, is that one, there and back.
    let mut whole = loft(json!([0]), json!([0]));
    whole["sections"][1] = json!({"sketch": "High"});
    for params in [whole, loft(json!([0]), json!([0]))] {
        let (before, _) = sections_and_union(&s);
        run(&mut s, "timeline.redefine", json!({"feature": "Loft", "command": "surface.loft", "params": params}));
        let (after, marked) = sections_and_union(&s);
        assert_ne!(before, after, "the only profile, written another way");
        assert!(marked, "the only profile of its sketch");
    }
    run(&mut s, "timeline.redefine", json!({"feature": "Loft", "command": "surface.loft", "params": loft(json!([1]), json!([0]))}));
    assert!(!sections_and_union(&s).1, "another profile");
}

/// With the timeline rolled back to before the sketches, what a reworded section comes to is read
/// where the loft is made (`CodeRabbit` on #35144: a sketch that isn't built showed no difference,
/// so another selection kept the mark). `Low` has two profiles and `High` one: the whole sketch is
/// another selection of `Low`, and the one profile `High` had. The sections sent as they are, with
/// something else changed, keep the mark.
#[test]
fn a_section_edited_while_rolled_back_is_compared_where_the_loft_is_made() {
    let mut s = Session::default();
    run(&mut s, "construct.plane.offset", json!({"base": "XY", "offset": 20, "name": "Upper"}));
    for (name, plane, middles) in [("Low", "XY", vec![0, 40]), ("High", "Upper", vec![0])] {
        run(&mut s, "sketch.create", json!({"plane": plane, "name": name}));
        for x in middles {
            run(&mut s, "sketch.spline.fit_point", json!({"points": [[x + 10, 0], [x, 10], [x - 10, 0], [x, -10]], "periodic": true}));
        }
        run(&mut s, "sketch.finish", json!({}));
    }
    let sections = json!([{"sketch": "Low", "profiles": [0]}, {"sketch": "High", "profiles": [0]}]);
    run(&mut s, "surface.loft", json!({"sections": sections, "body_name": "Tube", "name": "Loft"}));
    run(&mut s, "timeline.edit", json!({"feature": "Loft", "set": {"union_knots": true}}));
    let (given, _) = sections_and_union(&s);
    let whole = |section: usize| {
        let mut sections = given.clone();
        sections[section]["profiles"] = json!({"type": "all"});
        sections
    };
    run(&mut s, "timeline.roll_to", json!({"position": 1}));
    let sketch = given[0]["sketch"].as_u64().unwrap();
    assert!(s.model.state().sketch(sketch).is_none(), "Low is rolled back");
    let saved = s.doc.to_json();
    for (sections, keeps, what) in
        [(given.clone(), true, "as they are"), (whole(1), true, "the one profile of High"), (whole(0), false, "both profiles of Low")]
    {
        let mut s = Session::new(solidcraft_doc::Document::from_json(&saved).unwrap());
        run(&mut s, "timeline.edit", json!({"feature": "Loft", "set": {"sections": sections, "stays_surface": false}}));
        assert_eq!(sections_and_union(&s), (sections, keeps), "{what}");
        assert_eq!(s.doc.marker, Some(1), "{what}: the marker stays");
    }
}

/// The arrows at the ends of a loft that keeps the exact union are read off the loft as it is
/// built, stored or asked for with the parameters of its redefine; with another section they are
/// a new loft's (`CodeRabbit` on #35144). Halfway along `two_near_cubics` the rows are 20 apart in
/// z and 0.625 in y, so the speed there is 20.0098; on the knots the sections need, the rows are
/// off the given ones by the size of the 1e-8 mm their points were moved, and so is the speed.
#[test]
fn the_handles_of_a_loft_that_keeps_its_union_are_its_own() {
    let mut s = Session::default();
    two_near_cubics(&mut s);
    let ends = |h: solidcraft_doc::LoftHandles| json!(h)["ends"].clone();
    let fresh = ends(s.loft_handles_of("Loft").unwrap());
    run(&mut s, "timeline.edit", json!({"feature": "Loft", "set": {"union_knots": true}}));
    let stored = ends(s.loft_handles_of("Loft").unwrap());
    for ends in [&fresh, &stored] {
        let speed = ends[0]["speed"].as_f64().unwrap();
        assert!((speed - (400.0_f64 + 0.625 * 0.625).sqrt()).abs() < 1e-6, "{speed}");
    }
    assert_ne!(stored, fresh, "the arrows of the union");
    let editing = |top: &str| ends(s.loft_handles_editing(Some("Loft"), "surface.loft", &near_cubic_loft(top, json!({})), None).unwrap());
    assert_eq!(editing("High"), stored, "the same sections");
    let new = ends(s.loft_handles("surface.loft", &near_cubic_loft("Other", json!({}))).unwrap());
    assert_eq!(editing("Other"), new, "a new section");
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

/// T15b: the body a point picks is decided on the exact faces, not the display meshes. A point
/// exactly on the lens's curved wall lies off the wall's display triangles (by `sag`); a copy of
/// the lens moved half that out along the wall's normal has its mesh nearer the point than the
/// lens's own, but its wall does not hold the point. The lens is the one rebuilt.
#[test]
fn a_point_on_a_curved_face_picks_its_body_not_a_nearer_mesh() {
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
        let (sag, _) = solidcraft_doc::appearance::nearest_face(b, on).unwrap();
        (on, [n[0] / len, n[1] / len, n[2] / len], sag)
    };
    assert!(sag > 1e-5, "the point lies off the wall's display triangles: {sag}");
    run(&mut s, "solid.extrude", json!({"sketch": "Lens sketch", "distance": 20, "operation": "new", "body_name": "Shadow"}));
    let shift = sag / 2.0;
    run(&mut s, "solid.move", json!({"bodies": ["Shadow"], "translate": [out[0] * shift, out[1] * shift, out[2] * shift]}));
    {
        let world = s.world_state().unwrap();
        let mesh = |name: &str| solidcraft_doc::appearance::nearest_face(world.body(name).unwrap(), on).unwrap().0;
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
