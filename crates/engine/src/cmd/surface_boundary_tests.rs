//! `surface.boundary` through loops of three or four sketch curves and through curve networks
//! (#763): analytic areas and shapes, G1 and G2 measured across the edge a surface shares with a
//! body (`inspect.continuity`), and refusals of hostile networks that never panic.

use cad_geom::det::DetMath;
use cad_values::Vec3;
use serde_json::Value;
use solidcraft_derive::json;

use crate::Session;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    match s.execute(id, &p) {
        Ok(v) => v,
        Err(e) => panic!("{id} {p}: {e}"),
    }
}

fn first(v: &Value) -> String {
    v.as_array().and_then(|a| a.first()).and_then(Value::as_str).map(str::to_string).unwrap_or_default()
}

/// A sketch line's id.
fn line(s: &mut Session, a: [f64; 2], b: [f64; 2]) -> String {
    first(&run(s, "sketch.line", json!({"points": [a, b]}))["created"]["curves"])
}

/// A 3D sketch line's id (the active sketch must have 3D Sketch on).
fn line3d(s: &mut Session, a: [f64; 3], b: [f64; 3]) -> String {
    first(&run(s, "sketch.line3d", json!({"points": [a, b]}))["curves"])
}

/// The area of the one face of `body`, and the area `inspect.measure` gives for the whole model.
fn areas(s: &mut Session, body: &str) -> (f64, f64) {
    let f = run(s, "model.faces", json!({"body": body}));
    let faces = f["faces"].as_array().cloned().unwrap_or_default();
    assert_eq!(faces.len(), 1, "one face: {f}");
    let face = faces[0]["area"].as_f64().unwrap_or(f64::NAN);
    let m = run(s, "inspect.measure", json!({}));
    (face, m["total"]["area_mm2"].as_f64().unwrap_or(f64::NAN))
}

/// Three and four sketch curves in loop order: the flat patch of the loop. A triangle and a square
/// of lines, and a square whose top is a half circle bulging out, each measure their own area.
#[test]
fn three_and_four_curve_loops_are_flat_patches() {
    use std::f64::consts::PI;
    let cases: Vec<(Vec<[[f64; 2]; 2]>, f64, f64)> = vec![
        (vec![[[0.0, 0.0], [20.0, 0.0]], [[20.0, 0.0], [10.0, 15.0]], [[10.0, 15.0], [0.0, 0.0]]], 150.0, 1e-6),
        // Issue #20380: loop order holds when curves are drawn or mirrored in reverse
        (vec![[[0.0, 0.0], [20.0, 0.0]], [[20.0, 0.0], [10.0, 15.0]], [[0.0, 0.0], [10.0, 15.0]]], 150.0, 1e-6),
        (vec![[[20.0, 0.0], [0.0, 0.0]], [[20.0, 0.0], [10.0, 15.0]], [[10.0, 15.0], [0.0, 0.0]]], 150.0, 1e-6),
        (vec![[[0.0, 0.0], [20.0, 0.0]], [[10.0, 15.0], [20.0, 0.0]], [[10.0, 15.0], [0.0, 0.0]]], 150.0, 1e-6),
        (vec![[[0.0, 0.0], [10.0, 0.0]], [[10.0, 0.0], [10.0, 10.0]], [[10.0, 10.0], [0.0, 10.0]], [[0.0, 10.0], [0.0, 0.0]]], 100.0, 1e-6),
        (vec![[[0.0, 0.0], [10.0, 0.0]], [[10.0, 10.0], [10.0, 0.0]], [[10.0, 10.0], [0.0, 10.0]], [[0.0, 0.0], [0.0, 10.0]]], 100.0, 1e-6),
    ];
    for (lines, want, tol) in cases {
        for continuity in [json!("g0"), json!("g1"), json!("g3")] {
            let mut s = Session::default();
            run(&mut s, "sketch.create", json!({"plane": "XY"}));
            let curves: Vec<String> = lines.iter().map(|[a, b]| line(&mut s, *a, *b)).collect();
            let r = run(&mut s, "surface.boundary", json!({"curves": curves, "continuity": continuity}));
            let body = first(&r["created_bodies"]);
            let (face, total) = areas(&mut s, &body);
            assert!(
                (face - want).abs() < tol * want && (total - want).abs() < tol * want,
                "{} sides, {continuity}: {face} / {total} vs {want}",
                lines.len()
            );
        }
    }
    // A square with a half circle for its top, bulging out: 100 + 12.5π.
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    let bottom = line(&mut s, [0.0, 0.0], [10.0, 0.0]);
    let right = line(&mut s, [10.0, 0.0], [10.0, 10.0]);
    let arc = first(&run(&mut s, "sketch.arc.three_point", json!({"start": [10, 10], "end": [0, 10], "through": [5, 15]}))["created"]["curves"]);
    let left = line(&mut s, [0.0, 10.0], [0.0, 0.0]);
    let r = run(&mut s, "surface.boundary", json!({"curves": [bottom, right, arc, left]}));
    let (face, total) = areas(&mut s, &first(&r["created_bodies"]));
    let want = 100.0 + 12.5 * PI;
    assert!((face - want).abs() < 2e-3 * want && (total - want).abs() < 2e-3 * want, "{face} / {total} vs {want}");
}

/// Simpson's rule over [0, a] × [0, a] with n (even) intervals each way.
fn simpson2(f: impl Fn(f64, f64) -> f64, a: f64, n: usize) -> f64 {
    let h = a / n as f64;
    let w = |k: usize| {
        if k == 0 || k == n {
            1.0
        } else if k % 2 == 1 {
            4.0
        } else {
            2.0
        }
    };
    let mut sum = 0.0;
    for i in 0..=n {
        for j in 0..=n {
            sum += w(i) * w(j) * f(i as f64 * h, j as f64 * h);
        }
    }
    sum * h * h / 9.0
}

/// Four straight 3D sketch lines bounding the hyperbolic paraboloid z = x·y/10 over the 10 × 10
/// square: the network's Coons patch is that surface (every vertex of its mesh on it), and its
/// area is the paraboloid's, ∫∫ √(1 + (x/10)² + (y/10)²).
#[test]
fn a_network_of_3d_lines_is_a_hyperbolic_paraboloid() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.options", json!({"sketch_3d": true}));
    let a = line3d(&mut s, [0.0, 0.0, 0.0], [10.0, 0.0, 0.0]);
    let c = line3d(&mut s, [0.0, 10.0, 0.0], [10.0, 10.0, 10.0]);
    let d = line3d(&mut s, [0.0, 0.0, 0.0], [0.0, 10.0, 0.0]);
    let b = line3d(&mut s, [10.0, 0.0, 0.0], [10.0, 10.0, 10.0]);
    let r = run(&mut s, "surface.boundary", json!({"u": [a, c], "v": [d, b]}));
    let body = first(&r["created_bodies"]);
    let want = simpson2(|x, y| (1.0 + (x / 10.0).det_powi(2) + (y / 10.0).det_powi(2)).sqrt(), 10.0, 200);
    let (face, total) = areas(&mut s, &body);
    // The face's own area comes from the coarse reference mesh (a chord of a fiftieth of a per
    // cent of the body); the measuring mesh is refined onto the surface.
    assert!((face - want).abs() < 1e-2 * want && (total - want).abs() < 1e-3 * want, "{face} / {total} vs {want}");
    let st = s.world_state().unwrap();
    let mesh = st.body(&body).map(|b| b.body.mesh(&solidcraft_kernel::MeshTolerance::chord(0.01))).and_then(Result::ok).unwrap_or_default();
    assert!(!mesh.positions.is_empty());
    for p in &mesh.positions {
        assert!((p.z - p.x * p.y / 10.0).abs() < 1e-6, "{p:?} is off the paraboloid");
    }
}

/// Curves of two planar sketches, one picked by a bare id in the sketch being edited: the loft
/// between a line on the ground and one 10 mm across and 5 mm up is the flat strip between them.
#[test]
fn a_network_takes_curves_from_several_sketches() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Low"}));
    let low = line(&mut s, [0.0, 0.0], [10.0, 0.0]);
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 5, "name": "High"}));
    let high = line(&mut s, [0.0, 10.0], [10.0, 10.0]);
    let r = run(&mut s, "surface.boundary", json!({"u": [{"sketch": "Low", "curves": [low]}, high]}));
    let (face, _) = areas(&mut s, &first(&r["created_bodies"]));
    let want = 10.0 * 125f64.sqrt();
    assert!((face - want).abs() < 1e-6 * want, "{face} vs {want}");
}

/// A wall extruded up from a line along x to a parameter's height, and a boundary surface from
/// its top edge to a line at (y, z) = (3, 12) (#33103). The surface kept only the point picked on
/// the edge, so a wall of another height left it on no edge ("no edge at [5, 0, 5]"). It keeps the
/// edge's name now: the surface is the flat strip from the edge where it is, 10 x √(9 + (12 − H)²).
#[test]
fn a_boundary_through_a_picked_edge_follows_it_through_a_parameter_change() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "H", "expression": "5 mm"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Foot"}));
    let foot = line(&mut s, [0.0, 0.0], [10.0, 0.0]);
    run(&mut s, "sketch.finish", json!({}));
    let wall = first(&run(&mut s, "surface.extrude", json!({"sketch": "Foot", "curves": [foot], "distance": "H"}))["created_bodies"]);
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Top"}));
    run(&mut s, "sketch.options", json!({"sketch_3d": true}));
    let top = line3d(&mut s, [0.0, 3.0, 12.0], [10.0, 3.0, 12.0]);
    run(&mut s, "sketch.finish", json!({}));
    let r = run(&mut s, "surface.boundary", json!({"u": [{"body": wall, "edges": [[5.0, 0.0, 5.0]]}, {"sketch": "Top", "curves": [top]}]}));
    let strip = first(&r["created_bodies"]);
    let want = |h: f64| 10.0 * (9.0 + (12.0 - h) * (12.0 - h)).sqrt();
    let (face, _) = areas(&mut s, &strip);
    assert!((face - want(5.0)).abs() < 1e-6 * want(5.0), "{face} vs {}", want(5.0));
    for h in [8.0, 2.0, 5.0] {
        let r = run(&mut s, "parameters.change", json!({"name": "H", "expression": format!("{h} mm")}));
        assert_eq!(r["errors"], json!([]), "H = {h}: {r}");
        let (face, _) = areas(&mut s, &strip);
        assert!((face - want(h)).abs() < 1e-6 * want(h), "H = {h}: {face} vs {}", want(h));
    }
}

/// A quarter cylinder sheet (R = 10, axis along x, its straight top edge at y = 10, z = 0 open)
/// and a line 3D-sketched above it; returns the sheet's name and the line's id.
fn cylinder_and_line(s: &mut Session) -> (String, String) {
    run(s, "sketch.create", json!({"plane": "YZ", "name": "Arc"}));
    let h = 10.0 * std::f64::consts::FRAC_1_SQRT_2;
    let arc = first(&run(s, "sketch.arc.three_point", json!({"start": [0, -10], "end": [10, 0], "through": [h, -h]}))["created"]["curves"]);
    run(s, "sketch.finish", json!({}));
    let sheet = first(&run(s, "surface.extrude", json!({"sketch": "Arc", "curves": [arc], "distance": 10}))["created_bodies"]);
    run(s, "sketch.create", json!({"plane": "XY", "name": "Top"}));
    run(s, "sketch.options", json!({"sketch_3d": true}));
    let top = line3d(s, [0.0, 3.0, 12.0], [10.0, 3.0, 12.0]);
    run(s, "sketch.finish", json!({}));
    (sheet, top)
}

/// The edge a surface built from the cylinder's top edge shares with it, measured with
/// `inspect.continuity`: (normal angle in degrees, curvature jump per mm).
fn seam(s: &mut Session, body: &str) -> (f64, f64) {
    let v = run(s, "inspect.continuity", json!({"body": body, "edges": [[5.0, 10.0, 0.0]]}));
    let e = v["bodies"][0]["edges"].as_array().and_then(|a| a.first()).cloned().unwrap_or_default();
    (e["normal_angle_deg"]["value"].as_f64().unwrap_or(f64::NAN), e["curvature_jump_per_mm"]["value"].as_f64().unwrap_or(f64::NAN))
}

/// G1 and G2 against a body: a network from the cylinder's open top edge to a line above, joined
/// into the cylinder. Across the shared edge the normals agree within 0.1° for G1 and G2; the
/// curvature jumps by much of the cylinder's 1/R with G1 and by under 1% of it with G2.
#[test]
fn g1_and_g2_networks_meet_a_body_across_its_edge() {
    let mut jumps = Vec::new();
    for g in ["g1", "g2"] {
        let mut s = Session::default();
        let (sheet, top) = cylinder_and_line(&mut s);
        let r = run(
            &mut s,
            "surface.boundary",
            json!({"u": [{"body": sheet, "edges": [[5.0, 10.0, 0.0]], "continuity": g}, {"sketch": "Top", "curves": [top]}], "operation": "join"}),
        );
        assert!(r["created_bodies"].as_array().is_none_or(Vec::is_empty), "a join makes no new body: {r}");
        let f = run(&mut s, "model.faces", json!({"body": sheet}));
        assert_eq!(f["faces"].as_array().map(Vec::len), Some(2), "the surface is sewn into the sheet: {f}");
        let (angle, jump) = seam(&mut s, &sheet);
        assert!(angle < 0.1, "{g}: normals {angle}° apart across the edge");
        jumps.push(jump);
    }
    let r = 10.0;
    assert!(jumps[0] > 0.2 / r, "G1 leaves the curvature behind: jump {}", jumps[0]);
    assert!(jumps[1] < 0.01 / r, "G2 carries the cylinder's curvature across: jump {}", jumps[1]);
}

/// A tangent strength per curve (#24168), on the loft from the cylinder's open top edge (G1:
/// the surface leaves it straight up, +z) to the line at (y, z) = (3, 12). Both are straight and
/// the step between them, `D = (0, −7, 12)` with `|D| = a = √193`, is the same all along, so the
/// section is the quadratic with tangent `σ a` up: `z(v) = σ a v + (12 − σ a) v²`. Its top is
/// the line's height 12 until `σ a > 24`, where `z` turns inside the section, at
/// `(σ a)² / (4 (σ a − 12))`: 12.227 mm at σ = 2. The body's box takes its extent from its
/// measure, within 0.01 mm. The strength saves as given (a number or an expression that follows
/// a parameter), a strength of 1 and none save nothing, and a design read back builds the same
/// and follows the parameter.
///
/// Along the step the section's slope is `a (α + 2 (1 − α) v)` with `α = 12 σ / a` (the tangent's
/// part along the step, in steps), 0 at the line when `σ = a / 6 = 2.315`. Past it the section
/// rises above the line and comes back down to it, an overhang (#24168 review): its derivative
/// `σ a ẑ (1 − 2v) + 2 D v` has the y part `−14 v`, 0 only at the edge, where its z part is
/// `σ a`, so it never vanishes and the surface does not fold. 3 builds, its top at 14.63 mm, and
/// so does the parameter set to 3. A line straight above the edge, at (y, z) = (10, 12), puts the
/// step along the tangent: the section `z = 12 (σ v + (1 − σ) v²)` stops at the line at strength
/// 2 and turns back over itself past it. There 3 is refused naming the curve and about 1.9, and
/// the strength `k − 0.5` leaves its feature with that error when `k` is set to 3.
#[test]
fn a_tangent_strength_is_built_saved_and_reloaded() {
    let a = 193.0_f64.sqrt();
    let want = |sigma: f64| {
        let t = sigma * a;
        if t > 24.0 { t * t / (4.0 * (t - 12.0)) } else { 12.0 }
    };
    let mut s = Session::default();
    let (sheet, top) = cylinder_and_line(&mut s);
    run(&mut s, "parameters.add", json!({"name": "k", "expression": "2", "unit": ""}));
    let height = |s: &mut Session, name: &str| {
        run(s, "inspect.measure", json!({"bodies": [name]}))["bodies"][0]["bbox"]["max"][2].as_f64().unwrap_or(f64::NAN)
    };
    let cases: Vec<(&str, Option<Value>, f64, Option<&str>)> = vec![
        ("Plain", None, 1.0, None),
        ("One", Some(json!(1)), 1.0, None),
        ("Half", Some(json!(0.5)), 0.5, Some("0.5")),
        ("Follows", Some(json!("k")), 2.0, Some("k")),
    ];
    for (name, strength, sigma, saved) in &cases {
        let mut edge = json!({"body": sheet, "edges": [[5.0, 10.0, 0.0]], "continuity": "g1"});
        if let Some(v) = strength {
            edge["strength"] = v.clone();
        }
        run(&mut s, "surface.boundary", json!({"u": [edge, {"sketch": "Top", "curves": [top]}], "name": name, "body_name": name}));
        let z = height(&mut s, name);
        eprintln!("{name}: strength {sigma}, top {z} mm (want {})", want(*sigma));
        assert!((z - want(*sigma)).abs() < 0.01, "{name}: top {z}, want {}", want(*sigma));
        let feature = s.doc.find_feature(name).map(|f| f.kind.clone());
        let Some(solidcraft_doc::FeatureKind::SurfaceNetwork { u, .. }) = feature else { panic!("{name}: {feature:?}") };
        assert_eq!(u[0].strength.as_ref().map(|e| e.as_str()), *saved, "{name}");
        let json = serde_json::to_string(&u[0]).unwrap_or_default();
        assert_eq!(json.contains("\"strength\""), saved.is_some(), "{name}: {json}");
    }
    let full = json!({"body": sheet, "edges": [[5.0, 10.0, 0.0]], "continuity": "g1", "strength": 3});
    run(&mut s, "surface.boundary", json!({"u": [full.clone(), {"sketch": "Top", "curves": [top]}], "name": "Full", "body_name": "Full"}));
    let z = height(&mut s, "Full");
    assert!((z - want(3.0)).abs() < 0.01, "Full: top {z}, want {}", want(3.0));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Wall"}));
    run(&mut s, "sketch.options", json!({"sketch_3d": true}));
    let wall = line3d(&mut s, [0.0, 10.0, 12.0], [10.0, 10.0, 12.0]);
    run(&mut s, "sketch.finish", json!({}));
    let folds = "U1: a tangent strength of 3 would fold the surface; try a lower strength, about 1.9";
    let e = s.execute("surface.boundary", &json!({"u": [full, {"sketch": "Wall", "curves": [wall]}], "name": "Over"}));
    assert!(e.as_ref().is_err_and(|e| e.to_string().contains(folds)), "{e:?}");
    let steep = json!({"body": sheet, "edges": [[5.0, 10.0, 0.0]], "continuity": "g1", "strength": "k - 0.5"});
    run(&mut s, "surface.boundary", json!({"u": [steep, {"sketch": "Wall", "curves": [wall]}], "name": "Steep", "body_name": "Steep"}));
    let mut loaded = Session { doc: solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap().into(), ..Default::default() };
    loaded.refresh();
    assert!(loaded.model.results.iter().all(|f| f.error.is_none()), "{:?}", loaded.model.results);
    for (name, _, sigma, _) in &cases {
        assert_eq!(loaded.doc.find_feature(name).map(|f| &f.kind), s.doc.find_feature(name).map(|f| &f.kind), "{name}");
        let z = height(&mut loaded, name);
        assert!((z - want(*sigma)).abs() < 0.01, "{name} read back: top {z}, want {}", want(*sigma));
    }
    run(&mut loaded, "parameters.change", json!({"name": "k", "expression": "2.2"}));
    let z = height(&mut loaded, "Follows");
    assert!((z - want(2.2)).abs() < 0.01, "k = 2.2: top {z}, want {}", want(2.2));
    let _ = loaded.execute("parameters.change", &json!({"name": "k", "expression": "3"}));
    let z = height(&mut loaded, "Follows");
    assert!((z - want(3.0)).abs() < 0.01, "k = 3: top {z}, want {}", want(3.0));
    let id = loaded.doc.find_feature("Steep").map(|f| f.id);
    let error = loaded.model.results.iter().find(|r| Some(r.id) == id).and_then(|r| r.error.clone()).unwrap_or_default();
    let steep_folds = "U1: a tangent strength of 2.5 would fold the surface; try a lower strength, about 1.9";
    assert!(error.contains(steep_folds), "k = 3: {error}");
}

/// The range of a tangent strength the command's parameter documentation states is the
/// kernel's (#24168 review): the documentation is a static text, so this keeps it in step.
#[test]
fn the_documented_strength_range_is_the_kernels() {
    use solidcraft_kernel::{MAX_TANGENT_STRENGTH, MIN_TANGENT_STRENGTH};
    let range = format!("strength?: expr {MIN_TANGENT_STRENGTH}…{MAX_TANGENT_STRENGTH} ");
    assert!(crate::cmd::surface_boundary::COMMANDS[0].params.contains(&range), "the docs do not state {range}");
}

/// Networks that cannot be built are refused with a reason — by the command's own checks or by the
/// kernel — and leave nothing behind; none of them panics.
#[test]
fn hostile_networks_are_refused() {
    let mut s = Session::default();
    let (sheet, top) = cylinder_and_line(&mut s);
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [40, 40, 0]}));
    let boxed = s.world_state().unwrap().bodies.last().map(|b| b.name.clone()).unwrap_or_default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Flat"}));
    let a = line(&mut s, [0.0, 0.0], [10.0, 0.0]);
    let b = line(&mut s, [0.0, 5.0], [10.0, 5.0]);
    let far = line(&mut s, [0.0, 20.0], [10.0, 20.0]);
    let ring = first(&run(&mut s, "sketch.circle.center", json!({"center": [50, 50], "radius": 3}))["created"]["curves"]);
    let bodies = s.world_state().unwrap().bodies.len();
    let edge = |g: &str| json!({"body": sheet, "edges": [[5.0, 10.0, 0.0]], "continuity": g});
    let strong = |strength: Value| json!({"body": sheet, "edges": [[5.0, 10.0, 0.0]], "continuity": "g1", "strength": strength});
    let many: Vec<Value> = (0..=crate::schema::surface_boundary::MAX_NETWORK_CURVES).map(|_| json!(a)).collect();
    let cases: Vec<(Value, &str)> = vec![
        (json!({"u": "l1"}), "list"),
        (json!({"u": [42, a]}), "curve id"),
        (json!({"u": [{}, a]}), "one of"),
        (json!({"u": [{"curves": [], "sketch": "Flat"}, a]}), "sketch curves"),
        (json!({"u": [{"curves": ["nope"]}, a]}), "no sketch curve"),
        (json!({"u": [{"curves": [a], "sketch": "Nope"}, b]}), "no sketch"),
        (json!({"u": [{"body": "Nope", "edges": [[0, 0, 0]]}, a]}), "no body"),
        (json!({"u": [{"body": sheet, "edges": []}, a]}), "edges"),
        (json!({"u": [{"body": sheet, "edges": [["x", 0, 0]]}, a]}), "[x, y, z]"),
        (json!({"u": [{"body": sheet, "edges": [[1e300, 0, 0]]}, a]}), "[x, y, z]"),
        (json!({"u": [{"point": [0, 0]}, a]}), "point"),
        (json!({"u": [{"curves": [a], "body": sheet, "edges": [[5, 10, 0]]}, b]}), "one of"),
        (json!({"u": [{"curves": [a], "continuity": "g1"}, b]}), "body's edges"),
        (json!({"u": [edge("g3"), {"sketch": "Top", "curves": [top]}]}), "not supported yet"),
        (json!({"u": [edge("g9"), {"sketch": "Top", "curves": [top]}]}), "continuity"),
        // A tangent strength only on a body's edges with g1 or g2, from 0.1 to 3, unit-less.
        (json!({"u": [{"curves": [a], "strength": 0.5}, b]}), "u[0]: `strength` applies to a curve on a body's edges with g1 or g2"),
        (json!({"u": [{"body": sheet, "edges": [[5.0, 10.0, 0.0]], "strength": 0.5}, {"sketch": "Top", "curves": [top]}]}), "`strength` applies"),
        (
            json!({"u": [{"body": sheet, "edges": [[5.0, 10.0, 0.0]], "continuity": "g0", "strength": 2}, {"sketch": "Top", "curves": [top]}]}),
            "`strength` applies",
        ),
        (json!({"u": [strong(5.0.into()), {"sketch": "Top", "curves": [top]}]}), "u[0].strength must be from 0.1 to 3, not 5"),
        (json!({"u": [strong(0.into()), {"sketch": "Top", "curves": [top]}]}), "u[0].strength must be from 0.1 to 3, not 0"),
        (json!({"u": [strong("10 / 2".into()), {"sketch": "Top", "curves": [top]}]}), "u[0].strength must be from 0.1 to 3, not 5"),
        (json!({"u": [strong("nope".into()), {"sketch": "Top", "curves": [top]}]}), "u[0].strength: "),
        (json!({"u": [strong("2 mm".into()), {"sketch": "Top", "curves": [top]}]}), "u[0].strength: "),
        (json!({"u": [strong(true.into()), {"sketch": "Top", "curves": [top]}]}), "u[0].strength must be a number or an expression"),
        (json!({"u": many}), "at most"),
        (json!({"u": [a, b], "curves": [a, b]}), "loop"),
        (json!({"u": [a, b], "crown": 1}), "loop"),
        (json!({"u": [a, b], "operation": "cut"}), "operation"),
        (json!({"u": [a, b], "operation": "join"}), "join"),
        (json!({"u": [a]}), "two curves"),
        (json!({"u": [], "v": [a, b]}), "`u`"),
        // The kernel's refusals: curves that miss, a closed curve, G1 on an edge between two faces.
        (json!({"u": [a, b], "v": [{"curves": [far]}, {"curves": [a]}]}), "don't meet"),
        (json!({"u": [{"curves": [ring]}, b]}), "closed"),
        (json!({"u": [{"body": boxed, "edges": [[45, 40, 0]], "continuity": "g1"}, b]}), "open edge"),
        (json!({"u": [a, {"point": [5, 2, 0]}, b]}), "point"),
    ];
    for (params, want) in cases {
        let e = match s.execute("surface.boundary", &params) {
            Ok(v) => panic!("{params} was built: {v}"),
            Err(e) => e,
        };
        assert!(!matches!(e, crate::EngineError::Internal(..)), "{params}: {e}");
        assert!(e.to_string().contains(want), "{params}: {e}");
    }
    assert_eq!(s.world_state().unwrap().bodies.len(), bodies, "a refused network left a body behind");
}

/// Three curves that do not connect end to end are refused naming the gap.
#[test]
fn loops_that_do_not_connect_are_refused() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    let a = line(&mut s, [0.0, 0.0], [10.0, 0.0]);
    let b = line(&mut s, [20.0, 0.0], [30.0, 0.0]);
    let c = line(&mut s, [30.0, 0.0], [0.0, 0.0]);
    let err = s.execute("surface.boundary", &json!({"curves": [a, b, c]})).unwrap_err();
    assert!(err.to_string().contains("list the curves in loop order"), "{err}");
}

/// An edit (`timeline.redefine`) may turn a loop of sketch curves into the network of the same
/// curves and back: the feature keeps its place and its name, and the surface its area.
#[test]
fn an_edit_turns_a_loop_into_a_network_and_back() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Square"}));
    let sides: Vec<String> = [[[0.0, 0.0], [10.0, 0.0]], [[10.0, 0.0], [10.0, 10.0]], [[10.0, 10.0], [0.0, 10.0]], [[0.0, 10.0], [0.0, 0.0]]]
        .iter()
        .map(|[a, b]| line(&mut s, *a, *b))
        .collect();
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.boundary", json!({"sketch": "Square", "curves": sides, "name": "Patch"}));
    let network = json!({"sketch": "Square", "u": [sides[0], sides[2]], "v": [sides[1], sides[3]]});
    run(&mut s, "timeline.redefine", json!({"feature": "Patch", "command": "surface.boundary", "params": network}));
    let kind = |s: &Session| s.doc.find_feature("Patch").map(|f| f.kind.clone());
    assert!(matches!(kind(&s), Some(solidcraft_doc::FeatureKind::SurfaceNetwork { .. })), "{:?}", kind(&s));
    let body = s.world_state().unwrap().bodies.first().map(|b| b.name.clone()).unwrap_or_default();
    assert!((areas(&mut s, &body).0 - 100.0).abs() < 1e-6);
    run(&mut s, "timeline.redefine", json!({"feature": "Patch", "command": "surface.boundary", "params": {"sketch": "Square", "curves": sides}}));
    assert!(matches!(kind(&s), Some(solidcraft_doc::FeatureKind::SurfaceBoundary { .. })), "{:?}", kind(&s));
    assert!((areas(&mut s, &body).0 - 100.0).abs() < 1e-6);
}

/// #16508: a boundary surface and a loft built on one arc stitch into one sheet. The case is the
/// issue's: a half circle (R 13.8 about z = 5.5) on the plane x = 6 is lofted to the same half
/// circle on x = 60, and is also one of the four sides of a boundary network whose other sides
/// are an arc on x = -9 and two lines in the XZ plane. The two surfaces are fitted to the arc each
/// on its own, and their edges along it end up about 7e-5 apart, so before the fix the stitch was
/// refused ("Bad Gap ... offset=6.81e-05") at any stitch tolerance.
///
/// Edge count: each surface is one four-sided face, 4 + 4 = 8 edges, and the stitch makes the
/// arc they share one edge, so the sheet has 8 - 1 = 7 edges on 2 faces.
#[test]
fn a_boundary_surface_and_a_loft_surface_on_one_curve_stitch() {
    let mut s = Session::default();
    let mut arc = |name: &str, offset: f64, start: [f64; 2], end: [f64; 2], through: [f64; 2]| {
        run(&mut s, "sketch.create", json!({"plane": "YZ", "offset": offset, "name": name}));
        run(&mut s, "sketch.arc.three_point", json!({"start": start, "end": end, "through": through}));
        run(&mut s, "sketch.finish", json!({}));
    };
    let half = ([0.0, -8.3], [0.0, 19.3], [-13.8, 5.5]);
    arc("Shared", 6.0, half.0, half.1, half.2);
    arc("Far", 60.0, half.0, half.1, half.2);
    // The issue's back arc: centre (1.5255, 0.9839), through both ends and its point farthest out.
    let (centre, start, end): ([f64; 2], [f64; 2], [f64; 2]) =
        ([1.5254923566139873, 0.9839315653407356], [0.0, -8.888970788629825], [0.0, 10.856833919298804]);
    let r = (centre[0] - start[0]).det_hypot(centre[1] - start[1]);
    arc("Back", -9.0, start, end, [centre[0] - r, centre[1]]);
    // The two rails in the XZ plane (a sketch point (u, v) is the model point (u, 0, -v)).
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Rails"}));
    let low = line(&mut s, [6.0, 8.3], [-9.0, -start[1]]);
    let high = line(&mut s, [-9.0, -end[1]], [6.0, -19.3]);
    run(&mut s, "sketch.finish", json!({}));
    let curve = |sketch: &str, id: &str| json!({"sketch": sketch, "curves": [id]});
    let loft = run(&mut s, "surface.loft", json!({"sections": [curve("Shared", "a1"), curve("Far", "a1")]}));
    let boundary = run(
        &mut s,
        "surface.boundary",
        json!({"u": [curve("Rails", &low), curve("Rails", &high)], "v": [curve("Shared", "a1"), curve("Back", "a1")]}),
    );
    let (a, b) = (first(&boundary["created_bodies"]), first(&loft["created_bodies"]));
    assert!(!a.is_empty() && !b.is_empty() && a != b, "{boundary} / {loft}");
    for body in [&a, &b] {
        let edges = run(&mut s, "model.edges", json!({"body": body}));
        assert_eq!(edges["edges"].as_array().map(Vec::len), Some(4), "each surface is four-sided: {edges}");
    }
    let stitched = run(&mut s, "surface.stitch", json!({"bodies": [a, b]}));
    let bodies: Vec<&Value> = ["created_bodies", "changed_bodies"].iter().filter_map(|k| stitched[*k].as_array()).flatten().collect();
    assert_eq!(bodies.len(), 1, "one sheet: {stitched}");
    let body = bodies[0].as_str().unwrap_or_default();
    let faces = run(&mut s, "model.faces", json!({"body": body}));
    assert_eq!(faces["faces"].as_array().map(Vec::len), Some(2), "{faces}");
    let edges = run(&mut s, "model.edges", json!({"body": body}));
    assert_eq!(edges["edges"].as_array().map(Vec::len), Some(7), "{edges}");
}

/// A long, tilted pair of curved sheets: the leave direction at the first corner crosses both
/// parameter boundaries. Reading its shape must not shrink a finite-difference step and carry
/// its round-off error into every station of the requested G3 blend.
#[test]
fn a_g3_blend_at_a_curved_sheet_corner_keeps_both_seams() {
    let mut s = Session::default();
    for (name, x, start, end, through) in [
        ("H0", 0, [0, 0], [150, 15], [75, 12]),
        ("H1", 600, [0, 5], [150, 20], [75, 17]),
        ("F0", 0, [180, 18], [320, -10], [250, 16]),
        ("F1", 600, [180, 23], [320, -5], [250, 21]),
    ] {
        run(&mut s, "sketch.create", json!({"plane": {"origin": [x, 0, 0], "x_dir": [0, 1, 0], "y_dir": [0, 0, 1]}, "name": name}));
        run(&mut s, "sketch.arc.three_point", json!({"start": start, "end": end, "through": through}));
        run(&mut s, "sketch.finish", json!({}));
    }
    for (name, a, b) in [("Hood", "H0", "H1"), ("Fender", "F0", "F1")] {
        run(&mut s, "surface.loft", json!({"sections": [{"sketch": a, "curves": ["a1"]}, {"sketch": b, "curves": ["a1"]}], "body_name": name}));
    }
    run(
        &mut s,
        "surface.blend",
        json!({"from": {"body": "Hood", "edges": [[300, 150, 17.5]]}, "to": {"body": "Fender", "edges": [[300, 180, 20.5]]}, "continuity": ["g3", "g3"], "stitch": true, "body_name": "Transition"}),
    );
    let result = run(&mut s, "inspect.continuity", json!({"body": "Transition", "edges": [[300, 150, 17.5], [300, 180, 20.5]], "samples": 257}));
    let edges = result["bodies"][0]["edges"].as_array().unwrap();
    assert_eq!(edges.len(), 2);
    for edge in edges {
        assert!(matches!(edge["order"].as_str(), Some("g3" | "g4")), "{}", edge["curvature_change_jump_per_mm2"]);
    }
}

/// A blend between two flat sheets leaves each square to its edge, so a sheet's side edge and the
/// blend's end edge run on as one smooth curve, and a boundary surface along them builds. The
/// upper sheet stands 2.4 higher and 0.25 along x: a blend leaving along the chord between the
/// edges' middles turned its ends 4.2° off the sides, and the boundary was refused ("U1 (off by
/// 4.89e-4 at the best fit) can't be fitted closely enough").
#[test]
fn a_boundary_runs_along_a_sheets_side_and_on_along_a_blends_end() {
    let mut s = Session::default();
    for (name, z, p0, p1) in [("Low", 0.0, [0.0, 0.0], [37.0, 17.0]), ("High", 2.4, [-0.25, 20.43], [36.75, 37.43])] {
        run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, z], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": name}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": p0, "p1": p1}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "surface.patch", json!({"sketch": name, "body_name": name}));
    }
    run(
        &mut s,
        "surface.blend",
        json!({"from": {"body": "High", "edges": [[18.25, 20.43, 2.4]]}, "to": {"body": "Low", "edges": [[18.5, 17, 0]]}, "continuity": ["g1", "g1"], "bulge": [1.5, 3], "stitch": true, "body_name": "Strip"}),
    );
    let side = |x: f64, end: f64| json!({"body": "Strip", "edges": [[x, 8.5, 0], [end, 18.7, 1.2]]});
    let made = run(&mut s, "surface.boundary", json!({"u": [side(37.0, 36.875), side(0.0, -0.125)]}));
    let faces = run(&mut s, "model.faces", json!({"body": first(&made["created_bodies"])}));
    assert_eq!(faces["faces"].as_array().map(Vec::len), Some(1), "{faces}");
}

/// #17197: a boundary curve made of two sketch lines that meet at a sharp corner can't be fitted
/// smoothly, so the surface is refused, and the refusal names the corner and how sharply the
/// curve turns there. The V runs from (0, 0) to (10, 0) and then back up to (4, 6): it turns by
/// 135° at (10, 0, 0).
#[test]
fn a_curve_with_a_corner_is_refused_naming_the_corner() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Vee"}));
    let out = line(&mut s, [0.0, 0.0], [10.0, 0.0]);
    let back = line(&mut s, [10.0, 0.0], [4.0, 6.0]);
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 10, "name": "High"}));
    let high = line(&mut s, [0.0, 0.0], [10.0, 6.0]);
    run(&mut s, "sketch.finish", json!({}));
    let params = json!({"u": [{"sketch": "Vee", "curves": [out, back]}, {"sketch": "High", "curves": [high]}]});
    let e = match s.execute("surface.boundary", &params) {
        Ok(v) => panic!("a curve with a corner was built: {v}"),
        Err(e) => e.to_string(),
    };
    assert!(e.contains("can't be fitted closely enough; its curves meet at (10, 0, 0) turning by 135.0°"), "{e}");
    assert!(e.contains("give the curves on either side of it as separate curves"), "{e}");
}

/// #17053: a boundary surface through two curves that meet at one end (a quarter arc on the
/// ground and a straight side rising from one of its ends) is a loft whose side between them
/// collapses to that point. Each side's distance from the surface is proved; a side starting at
/// the collapsed corner was refused ("gap is not enclosed") when its first nearest point fell
/// elsewhere along the collapsed side, which rounding decided: before the fix 7 of these 32
/// cases were refused. Every placement and direction builds the one face.
#[test]
fn two_curves_meeting_at_a_corner_bound_their_distance_from_the_surface() {
    let q = std::f64::consts::FRAC_PI_2;
    for r in [15.0, 7.3] {
        for t0 in [0.1f64, 0.37, 1.0, 5.5] {
            let at = |t: f64| [r * t.det_cos(), r * t.det_sin()];
            let corner = [r * t0.det_cos(), r * t0.det_sin(), 0.0];
            let far = [2.0 * r * (t0 - 0.4).det_cos(), 2.0 * r * (t0 - 0.4).det_sin(), 3.3 * r];
            for (start, end) in [(at(t0), at(t0 + q)), (at(t0 + q), at(t0))] {
                for (a, b) in [(corner, far), (far, corner)] {
                    let mut s = Session::default();
                    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Ground"}));
                    let arc = run(&mut s, "sketch.arc.three_point", json!({"start": start, "end": end, "through": at(t0 + 0.5 * q)}));
                    let arc = first(&arc["created"]["curves"]);
                    run(&mut s, "sketch.finish", json!({}));
                    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Side"}));
                    run(&mut s, "sketch.options", json!({"sketch_3d": true}));
                    let side = line3d(&mut s, a, b);
                    run(&mut s, "sketch.finish", json!({}));
                    let made =
                        s.execute("surface.boundary", &json!({"u": [{"sketch": "Ground", "curves": [arc]}, {"sketch": "Side", "curves": [side]}]}));
                    let made = match made {
                        Ok(v) => v,
                        Err(e) => panic!("r {r}, arc from {start:?}, side from {a:?}: {e}"),
                    };
                    let faces = run(&mut s, "model.faces", json!({"body": first(&made["created_bodies"])}));
                    assert_eq!(faces["faces"].as_array().map(Vec::len), Some(1), "r {r}, arc from {start:?}, side from {a:?}: {faces}");
                }
            }
        }
    }
}

/// #23407: a circle of radius 50 drawn as four quarter arcs, given as a network (`a1`, `a3` one
/// way, `a2`, `a4` the other) or as a loop. Each arc runs on into the next tangent to it, so a
/// four-sided patch has parallel directions at its corners, which Stitch's check refused (`Bad
/// Surf FlatCorner`). The surface is the disc in the sketch's plane: one face of area 2500π, and a
/// ruled strip 20 mm up from its rim stitches to it (one body, two faces).
#[test]
fn a_circle_of_four_arcs_is_a_flat_disc_that_stitches() {
    use std::f64::consts::PI;
    for params in
        [json!({"sketch": "Sketch1", "u": ["a1", "a3"], "v": ["a2", "a4"]}), json!({"sketch": "Sketch1", "curves": ["a1", "a2", "a3", "a4"]})]
    {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY"}));
        for (start, end) in [([50, 0], [0, 50]), ([0, 50], [-50, 0]), ([-50, 0], [0, -50]), ([0, -50], [50, 0])] {
            run(&mut s, "sketch.arc.center_point", json!({"center": [0, 0], "start": start, "end": end}));
        }
        run(&mut s, "sketch.finish", json!({}));
        let disc = first(&run(&mut s, "surface.boundary", params.clone())["created_bodies"]);
        let (face, _) = areas(&mut s, &disc);
        let want = 2500.0 * PI;
        assert!((face - want).abs() < 1e-6 * want, "{params}: {face} vs {want}");
        let strip = first(
            &run(
                &mut s,
                "surface.ruled",
                json!({"body": disc, "edges": [[35.355339, 35.355339, 0]], "distance": 20, "mode": "direction", "direction": [0, 0, 1]}),
            )["created_bodies"],
        );
        run(&mut s, "surface.stitch", json!({"bodies": [disc, strip]}));
        let faces = run(&mut s, "model.faces", json!({"body": disc}));
        assert_eq!(faces["faces"].as_array().map(Vec::len), Some(2), "{params}: {faces}");
    }
}

/// #24604: the bow profile of a 10 m hull, a control point spline nearly straight for 1260 mm
/// that turns 90° into the keel within its last 100 mm, lofted to a fit point spline 5 m aft.
/// The fit of equal spans, doubled to 288 and refused past 512, left the bow 1.71e-4 mm off the
/// 1e-4 mm fit tolerance ("a curve that turns very sharply can't be part of a boundary
/// surface"). Spans refined where the fit misses build it: one face.
#[test]
fn a_bow_that_turns_tightly_into_the_keel_lofts() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "YZ", "name": "Bow"}));
    let bow = run(&mut s, "sketch.spline.control_point_5", json!({"points": [[73.47, 1200], [55.96, -59.92], [49.44, -160], [0, -160]]}));
    let bow = first(&bow["curves"]);
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.create", json!({"plane": {"origin": [5000, 0, 0], "x_dir": [0, 1, 0], "y_dir": [0, 0, 1]}, "name": "Aft"}));
    let aft = run(&mut s, "sketch.spline.fit_point", json!({"points": [[0, -598.27], [677.78, -566.21], [1217.13, -396.47], [1650, 1200]]}));
    let aft = first(&aft["curves"]);
    run(&mut s, "sketch.finish", json!({}));
    let made = run(&mut s, "surface.boundary", json!({"u": [{"sketch": "Bow", "curves": [bow]}, {"sketch": "Aft", "curves": [aft]}]}));
    let faces = run(&mut s, "model.faces", json!({"body": first(&made["created_bodies"])}));
    assert_eq!(faces["faces"].as_array().map(Vec::len), Some(1), "{faces}");
}

/// #37172: two sheets lofted through five fit point splines, each cut by a slanted plane, and
/// Boundary Surface with G2 across the gap between the cut edges. The sheets are splines, so the
/// face's second derivatives have a kink where a cut edge crosses one of their knot lines, and
/// the cross-boundary tangent's fit was refused there ("a curve that turns very sharply") with
/// both edges nearly straight. It builds: one face.
#[test]
fn g2_between_cut_edges_that_cross_knot_lines_builds() {
    let mut s = Session::default();
    let sections = [
        [-60.033418, -33.048077, -25.4, -27.276923, -28.866582],
        [-72.733418, -48.923077, -44.45, -49.501923, -54.266582],
        [-72.733418, -52.098077, -50.8, -59.026923, -66.966582],
        [-60.033418, -42.573077, -44.45, -55.851923, -66.966582],
        [-34.633418, -20.348077, -25.4, -39.976923, -54.266582],
    ];
    for side in ["Left", "Right"] {
        let mut drawn = Vec::new();
        for (k, (offset, ys)) in [-127.0, -63.5, 0.0, 63.5, 127.0].into_iter().zip(sections).enumerate() {
            let name = format!("{side} {k}");
            run(&mut s, "sketch.create", json!({"plane": "XZ", "offset": offset, "name": name}));
            let points: Vec<[f64; 2]> = [-127.0, -63.5, 0.0, 63.5, 127.0].into_iter().zip(ys).map(|(x, y)| [x, y]).collect();
            let curve = first(&run(&mut s, "sketch.spline.fit_point", json!({"points": points}))["curves"]);
            run(&mut s, "sketch.finish", json!({}));
            drawn.push(json!({"sketch": name, "curves": [curve]}));
        }
        run(&mut s, "surface.loft", json!({"sections": drawn, "body_name": side}));
    }
    run(&mut s, "surface.trim", json!({"body": "Left", "plane": {"origin": [-25.4, 0, 50.8], "normal": [1, 0.4, 0]}, "keep": [-88.9, 0, 58.858195]}));
    run(&mut s, "surface.trim", json!({"body": "Right", "plane": {"origin": [25.4, 0, 50.8], "normal": [1, 0.4, 0]}, "keep": [88.9, 0, 61.410805]}));
    let made = run(
        &mut s,
        "surface.boundary",
        json!({"u": [
            {"body": "Left", "edges": [[-25.4, 0, 48.828873]], "continuity": "g2"},
            {"body": "Right", "edges": [[25.4, 0, 54.295127]], "continuity": "g2"},
        ], "body_name": "Mid"}),
    );
    let faces = run(&mut s, "model.faces", json!({"body": first(&made["created_bodies"])}));
    assert_eq!(faces["faces"].as_array().map(Vec::len), Some(1), "{faces}");
    let (face, total) = areas(&mut s, &first(&made["created_bodies"]));
    assert!(face > 0.0 && total > face, "the surface can be measured: {face} of {total}");
}

/// Two flat spline sheets, `Left` at z = 0 and `Right` at z = 300, lofted between fit point
/// splines and cut along one bent curve: the cubic with control points (0, -80), (80, -1), (80, 1),
/// (0, 80), `Left` kept on the side of smaller x and `Right` on the other. With `t` from the
/// curve's middle, `x = 240 (1/4 - t²)` and `y = 154 t³ + 121.5 t`: it passes (60, 0) with
/// `y' = 121.5` and `x'' = -480`, so with radius `121.5² / 480 = 30.8`, bent towards -x.
fn sheets_cut_along_a_bend(s: &mut Session) {
    for (side, z) in [("Left", 0.0), ("Right", 300.0)] {
        let mut drawn = Vec::new();
        for (k, offset) in [-60.0, 60.0].into_iter().enumerate() {
            let name = format!("{side} {k}");
            run(s, "sketch.create", json!({"plane": "XZ", "offset": offset, "name": name}));
            // a sketch point (u, v) of an XZ sketch is the model's (u, offset, -v)
            let points = [[-200.0, -z], [-50.0, -z], [80.0, -z], [200.0, -z]];
            let curve = first(&run(s, "sketch.spline.fit_point", json!({"points": points}))["curves"]);
            run(s, "sketch.finish", json!({}));
            drawn.push(json!({"sketch": name, "curves": [curve]}));
        }
        run(s, "surface.loft", json!({"sections": drawn, "body_name": side}));
    }
    run(s, "sketch.create", json!({"plane": "XY", "name": "Cut"}));
    let cut = first(&run(s, "sketch.spline.control_point", json!({"points": [[0, -80], [80, -1], [80, 1], [0, 80]]}))["curves"]);
    run(s, "sketch.finish", json!({}));
    for (side, keep) in [("Left", [-100, 0, 0]), ("Right", [150, 0, 300])] {
        run(s, "surface.trim", json!({"body": side, "curves": {"sketch": "Cut", "curves": [cut]}, "keep": keep}));
    }
}

/// #37172: Boundary Surface between the two sheets of [`sheets_cut_along_a_bend`]. The step from
/// one edge to the other is 300 mm, square to both sheets, so the tangent across each edge was
/// 300 mm long. With G1 the surface is one cubic across, and the row of its net beside `Right` was
/// the edge moved by 300 / 3 = 100 mm towards the centre of its bend, 30.8 mm away: there it ran
/// backwards, at 1 - 100 / 30.8 = -2.3 of the edge's speed, and forwards again at the ends. With
/// G2 (three spans) the second row was moved by 300 (1/3 + 2/3) / 3 = 100 mm too. Stitch refused
/// both ("Control Net doubles back on itself"). The tangent there is shorter now, the result says
/// so, and the three sheets stitch into one. `Left`'s rows move away from the centre: its
/// tangent stays.
///
/// A strength the user gave is kept, however near 1: that surface still turns back, the result
/// says so, and Stitch refuses it.
#[cfg(feature = "solidcore")]
#[test]
fn a_boundary_surface_beside_a_tight_bend_stitches_to_both_sheets() {
    for continuity in ["g1", "g2"] {
        let boundary = |strength: Value| {
            json!({"u": [
                {"body": "Left", "edges": [[60, 0, 0]], "continuity": continuity},
                {"body": "Right", "edges": [[60, 0, 300]], "continuity": continuity, "strength": strength},
            ], "body_name": "Mid"})
        };
        let mut s = Session::default();
        sheets_cut_along_a_bend(&mut s);
        let made = run(&mut s, "surface.boundary", boundary(Value::Null));
        let warning = made["warning"].as_str().unwrap_or_default();
        assert!(warning.contains("the tangent across U2 is shortened to strength 0."), "{continuity}: {made}");
        assert!(!warning.contains("U1"), "{continuity}: {made}");
        let mid = first(&made["created_bodies"]);
        let stitched = run(&mut s, "surface.stitch", json!({"bodies": ["Left", "Right", mid]}));
        let bodies: Vec<&Value> = ["created_bodies", "changed_bodies"].iter().filter_map(|k| stitched[*k].as_array()).flatten().collect();
        assert_eq!(bodies.len(), 1, "{continuity}: one sheet: {stitched}");
        let faces = run(&mut s, "model.faces", json!({"body": bodies[0]}));
        assert_eq!(faces["faces"].as_array().map(Vec::len), Some(3), "{continuity}: {faces}");

        let mut s = Session::default();
        sheets_cut_along_a_bend(&mut s);
        let made = run(&mut s, "surface.boundary", boundary(json!(0.999999)));
        let warning = made["warning"].as_str().unwrap_or_default();
        assert!(warning.contains("turns back over itself near U2"), "{continuity}: {made}");
        let mid = first(&made["created_bodies"]);
        let refused = s.execute("surface.stitch", &json!({"bodies": ["Left", "Right", mid]}));
        assert!(refused.is_err(), "{continuity}: {refused:?}");
    }
}

/// `boundary-beside-a-bend-0.71.0.sc`: the two sheets of [`sheets_cut_along_a_bend`] and the G1
/// surface `Mid` between them, saved by SolidCraft 0.71.0, whose surface turns back over itself
/// beside `Right`. The design opens as saved, the note says Mid came out differently, and Undo
/// shows the new surface, which Stitch takes.
#[cfg(feature = "solidcore")]
#[test]
fn a_folded_boundary_surface_saved_by_0_71_0_opens_as_saved_and_rebuilds_without_the_fold() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/boundary-beside-a-bend-0.71.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let area = |s: &mut Session| run(s, "model.faces", json!({"body": "Mid"}))["faces"][0]["area"].as_f64().unwrap_or(f64::NAN);
    let saved = 50_408.133_949_979_21;
    let shown = area(&mut s);
    assert!((shown - saved).abs() < 1e-6 * saved, "shown as saved: {shown}");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("Mid came out differently"), "{said}");
    let kept = area(&mut s);
    assert!((kept - saved).abs() < 1e-6 * saved, "kept as saved: {kept}");
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    run(&mut s, "surface.stitch", json!({"bodies": ["Left", "Right", "Mid"]}));
}

/// #37172: two lofted sheets through the same splines, each cut by its own slanted plane, joined
/// with G1 on both cut edges. A surface here either measures, or is refused because an edge
/// would need a tolerance past the kernel's limit; it is never made and then unusable.
#[test]
fn g1_between_cut_edges_is_measurable_or_refused() {
    let mut s = Session::default();
    let sections = [
        (-127.0, [-18.8827, 18.8005, -6.9145, -11.5583, -0.0486]),
        (0.0, [1.96, 9.1164, 4.1378, 1.7108, 9.7574]),
        (127.0, [-9.0935, -1.2428, 14.8972, 8.5962, 3.9259]),
    ];
    for side in ["L", "R"] {
        let mut drawn = Vec::new();
        for (k, (offset, ys)) in sections.into_iter().enumerate() {
            let name = format!("{side}{k}");
            run(&mut s, "sketch.create", json!({"plane": "XZ", "offset": offset, "name": name}));
            let points: Vec<[f64; 2]> = [-127.0, -63.5, 0.0, 63.5, 127.0].into_iter().zip(ys).map(|(x, y)| [x, y]).collect();
            let curve = first(&run(&mut s, "sketch.spline.fit_point", json!({"points": points}))["curves"]);
            run(&mut s, "sketch.finish", json!({}));
            drawn.push(json!({"sketch": name, "curves": [curve]}));
        }
        run(&mut s, "surface.loft", json!({"sections": drawn, "body_name": side}));
    }
    run(
        &mut s,
        "surface.trim",
        json!({"body": "L", "plane": {"origin": [-36.540199086251555, 0, 0], "normal": [1, -0.547, -0.21]}, "keep": [-127, 0.0, 1.96]}),
    );
    run(
        &mut s,
        "surface.trim",
        json!({"body": "R", "plane": {"origin": [36.540199086251555, 0, 0], "normal": [1, 0.373, -0.0]}, "keep": [127, 0.0, 9.7574]}),
    );
    let made = s.execute(
        "surface.boundary",
        &json!({"u": [
            {"body": "L", "edges": [[-38.61656582525309, -0.669949830467886, -8.142400865407737]], "continuity": "g1"},
            {"body": "R", "edges": [[36.509017233227745, 0.083597461189855, -1.5401041048422823]], "continuity": "g1"},
        ], "body_name": "Mid"}),
    );
    match made {
        Ok(made) => {
            let (face, total) = areas(&mut s, &first(&made["created_bodies"]));
            assert!(face > 0.0 && total > face, "the surface can be measured: {face} of {total}");
        }
        Err(e) => {
            let e = e.to_string();
            assert!(e.contains("past the kernel's limit of 0.5 mm") && e.contains("Try another continuity"), "{e}");
        }
    }
}

/// The curve `name`: a 3D sketch of one curve, drawn by `command` through `points`.
fn drawn3d(s: &mut Session, name: &str, command: &str, points: &[[f64; 3]]) {
    run(s, "sketch.create3d", json!({"name": name}));
    run(s, command, json!({"points": points}));
    run(s, "sketch.finish", json!({}));
}

/// The network U1, U2 across V1, V2, each a 3D sketch whose curves are the given ones.
fn network(curves: [&[&str]; 4]) -> Value {
    let [u1, u2, v1, v2] = curves;
    json!({
        "u": [{"sketch": "U1", "curves": u1}, {"sketch": "U2", "curves": u2}],
        "v": [{"sketch": "V1", "curves": v1}, {"sketch": "V2", "curves": v2}],
        "body_name": "Net",
    })
}

/// #39729: curves that run past the ones they cross. The four lines of the hyperbolic paraboloid
/// z = x·y/10 over the 10 × 10 square, each drawn on past the last crossing at one end or both:
/// the surface is the one between the crossings, of the paraboloid's area over the square,
/// ∫∫ √(1 + (x/10)² + (y/10)²). Each was refused from 0.5 mm on, as needing an edge tolerance of
/// twice the length it runs past.
#[test]
fn curves_that_run_past_the_crossings_bound_the_surface_between_them() {
    let want = simpson2(|x, y| (1.0 + (x / 10.0).det_powi(2) + (y / 10.0).det_powi(2)).sqrt(), 10.0, 200);
    for (before, after) in [(0.0, 0.0), (0.0, 0.6), (0.6, 0.6), (2.0, 0.0), (6.0, 6.0), (18.0, 3.0)] {
        let mut s = Session::default();
        let p = |x: f64, y: f64| [x, y, x * y / 10.0];
        let (from, to) = (-before, 10.0 + after);
        drawn3d(&mut s, "U1", "sketch.line3d", &[p(from, 0.0), p(to, 0.0)]);
        drawn3d(&mut s, "U2", "sketch.line3d", &[p(from, 10.0), p(to, 10.0)]);
        drawn3d(&mut s, "V1", "sketch.line3d", &[p(0.0, from), p(0.0, to)]);
        drawn3d(&mut s, "V2", "sketch.line3d", &[p(10.0, from), p(10.0, to)]);
        let made = run(&mut s, "surface.boundary", network([&["w1"]; 4]));
        let (face, total) = areas(&mut s, &first(&made["created_bodies"]));
        assert!((face - want).abs() < 1e-2 * want && (total - want).abs() < 1e-3 * want, "past by {before} and {after}: {face} / {total} vs {want}");
    }
}

/// #39729, the network of the issue: two short splines, and two that run on about 6 mm past them,
/// one at one end and one at both. The four crossings are nearly in one plane, the quadrilateral
/// (0.153, −0.103), (12.094, −0.099), (11.847, 10.052), (0.125, 9.817) seen from above, of
/// 118.75 mm² by the shoelace formula. The two short splines are straight; the other two bend
/// between the crossings by a few tenths of a millimetre at most, over 10 mm each, and the slope
/// is under 0.05: the surface is within 3% of that.
#[test]
fn splines_that_run_past_the_crossings_bound_the_surface_between_them() {
    let [a, b] = [[0.1528400410880697, -0.10316192063854107, -0.08310864440277195], [12.094399214713238, -0.098582975095957, -0.020996223403309422]];
    let [c, d] = [[0.12498225988363526, 9.81689803490291, 0.22640624925582964], [11.847101679199273, 10.05174920597008, 0.1675165863288556]];
    let mut s = Session::default();
    drawn3d(&mut s, "U1", "sketch.spline3d", &[a, b]);
    drawn3d(&mut s, "U2", "sketch.spline3d", &[c, d]);
    let low = [[0.12099233428325232, -6.1031619206385415, -0.12552222611195352], [0.13099369845805056, -3.103161920638541, -0.04520395583922134]];
    drawn3d(&mut s, "V1", "sketch.spline3d", &[low[0], low[1], a, c]);
    let low = [[12.042329249112466, -6.098582975095957, 0.0502497663780839], [12.053689310812846, -3.098582975095957, 0.028699372953726293]];
    let high = [[11.917084896081944, 13.05174920597008, 0.18862350695618457], [11.767948296425173, 16.05174920597008, 0.1724442592133451]];
    drawn3d(&mut s, "V2", "sketch.spline3d", &[low[0], low[1], b, d, high[0], high[1]]);
    let made = run(&mut s, "surface.boundary", network([&["w1"]; 4]));
    let (face, total) = areas(&mut s, &first(&made["created_bodies"]));
    let corners = [a, b, d, c];
    let want = 0.5 * corners.iter().zip(corners.iter().cycle().skip(1)).map(|(p, q)| p[0] * q[1] - q[0] * p[1]).sum::<f64>();
    assert!((face - want).abs() < 0.03 * want && (total - want).abs() < 0.03 * want, "{face} / {total} vs {want}");
}

/// #39729: a side the surface really is too far from is refused still, whether or not its curve
/// runs past the crossing. Each u-curve is a line 100 mm long and a spline that runs on from it
/// along an arc of radius 60; a drawn path is read as the smooth curve through its points, and
/// the line has only its two ends, so the surface bows millimetres off it (0.71.0 made that
/// surface, reaching y = −13.7 where the curves have y ≥ 0). The curves run about 9 mm past V2 in
/// the second case, or end on it. Both are refused, naming U1 and what helps, and it does help: with
/// the line drawn as a spline with a point in the middle, the surface is the strip along the curves,
/// 30 mm wide and 100 + 60 · 0.9 mm long.
#[test]
fn a_side_too_far_from_the_surface_is_refused_past_a_crossing_too() {
    for (spans, redrawn) in [(6, false), (7, false), (6, true), (7, true)] {
        let mut s = Session::default();
        let arc = |k: i32, z: f64| {
            let turn = 0.15 * f64::from(k);
            [100.0 + 60.0 * turn.det_sin(), 60.0 * (1.0 - turn.det_cos()), z]
        };
        for (name, z) in [("U1", 0.0), ("U2", 30.0)] {
            run(&mut s, "sketch.create3d", json!({"name": name}));
            if redrawn {
                run(&mut s, "sketch.spline3d", json!({"points": [[0.0, 0.0, z], [50.0, 0.0, z], [100.0, 0.0, z]]}));
            } else {
                run(&mut s, "sketch.line3d", json!({"points": [[0.0, 0.0, z], [100.0, 0.0, z]]}));
            }
            run(&mut s, "sketch.spline3d", json!({"points": (0..=spans).map(|k| arc(k, z)).collect::<Vec<_>>()}));
            run(&mut s, "sketch.finish", json!({}));
        }
        drawn3d(&mut s, "V1", "sketch.line3d", &[[0.0, 0.0, 0.0], [0.0, 0.0, 30.0]]);
        drawn3d(&mut s, "V2", "sketch.line3d", &[arc(6, 0.0), arc(6, 30.0)]);
        let refused = s.execute("surface.boundary", &network([&["w1", "w2"], &["w1", "w2"], &["w1"], &["w1"]]));
        if redrawn {
            let made = refused.unwrap_or_else(|e| panic!("{spans} spans, redrawn: {e}"));
            let (face, total) = areas(&mut s, &first(&made["created_bodies"]));
            let want = 30.0 * (100.0 + 60.0 * 0.9);
            assert!((face - want).abs() < 1e-2 * want && (total - want).abs() < 1e-3 * want, "{face} / {total} vs {want}");
            continue;
        }
        let e = refused.map_or_else(|e| e.to_string(), |made| panic!("{spans} spans: made {made}"));
        assert!(e.contains("U1: the surface can't be built closely enough along it") && e.contains("past the kernel's limit of 0.5 mm"), "{e}");
        assert!(e.contains("draw the line as a spline with a point between its ends") && !e.contains("continuity"), "{e}");
    }
}

/// #39729: SolidCraft 0.71.0 saved `boundary-curves-run-past-0.71.0.sc`, the network of
/// [`curves_that_run_past_the_crossings_bound_the_surface_between_them`] with its lines run 2 to
/// 6 mm past the crossings and the height z = x·y/100 · `rise`, `rise` = 10 mm. 0.72.0 could not
/// make the surface, so it kept the saved one, which followed no edit. It opens as that design
/// again: the same features, none failed, Net there once with the paraboloid's area, and Net
/// follows `rise`. So does `boundary-curves-run-past-saved-by-0.72.0.sc`, the same design opened
/// and saved in 0.72.0, which holds that kept copy: it is left out as part of the open, so Undo
/// takes the change of `rise` back and then has nothing left to take back (#40040).
#[test]
fn a_network_of_curves_that_run_past_saved_by_0_71_0_opens_live() {
    let area = |rise: f64| simpson2(|x, y| (1.0 + (rise / 100.0).det_powi(2) * (x * x + y * y)).sqrt(), 10.0, 200);
    let holds = |s: &mut Session, rise: f64| {
        let names: Vec<&str> = s.doc.features.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, ["U1", "U2", "V1", "V2", "Boundary1"], "no saved model is kept beside the features");
        assert!(s.doc.features.iter().all(|f| s.model.result(f.id).is_some_and(|r| r.error.is_none())), "no feature fails");
        let m = run(s, "inspect.measure", json!({}));
        assert_eq!(m["body_count"], json!(1), "{m}");
        let (got, want) = (m["total"]["area_mm2"].as_f64().unwrap_or(f64::NAN), area(rise));
        assert!((got - want).abs() < 1e-3 * want, "rise {rise}: {got} vs {want}");
    };
    for file in ["boundary-curves-run-past-0.71.0.sc", "boundary-curves-run-past-saved-by-0.72.0.sc"] {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures").join(file);
        let mut s = Session::default();
        run(&mut s, "doc.open", json!({"path": path}));
        holds(&mut s, 10.0);
        run(&mut s, "parameters.change", json!({"name": "rise", "expression": "20 mm"}));
        holds(&mut s, 20.0);
        run(&mut s, "edit.undo", json!({}));
        holds(&mut s, 10.0);
        assert!(s.undo.is_empty(), "{file}: opening it leaves nothing to undo");
    }
}

#[cfg(feature = "solidcore")]
/// #26358: a network through drawn 3D splines states how far its sides are from the splines. Each
/// side was proved against the straight lines between the spline's display points (24 a span,
/// one kernel proof each, which made the command take tens of seconds), so its edges carried
/// the sag of those lines instead.
///
/// Three splines of six fit points across an arch (`z = 12 sin(πx/100)` at y = 0, 20 and 40)
/// and six along it through the same points (straight, the arch does not change with y): one
/// face with four edges, of the arch's length times 40, `40 ∫ √(1 + (12π/100)² cos²(πx/100)) dx`
/// (the splines follow the arch to a fraction of a millimetre, the area to under half a per
/// cent). A line between two display points sags from the arch by up to `c²κ/8` = 1.0e-3 mm
/// (`c` ≥ 20/24 mm, `κ = 12 (π/100)²`), and an edge's tolerance is twice the distance proved,
/// so the arches' edges carried about two sags. The spline is not a sag away from the surface:
/// every edge's tolerance is under one.
#[test]
fn a_network_of_drawn_3d_splines_states_its_distance_from_the_splines() {
    use std::f64::consts::PI;
    let mut s = Session::default();
    run(&mut s, "sketch.create3d", json!({"name": "Net"}));
    let (xs, ys) = ([0.0, 20.0, 40.0, 60.0, 80.0, 100.0], [0.0, 20.0, 40.0]);
    let at = |x: f64, y: f64| [x, y, 12.0 * (PI * x / 100.0).det_sin()];
    let mut spline = |points: Vec<[f64; 3]>| first(&run(&mut s, "sketch.spline3d", json!({"points": points}))["curves"]);
    let across: Vec<String> = ys.iter().map(|&y| spline(xs.iter().map(|&x| at(x, y)).collect())).collect();
    let along: Vec<String> = xs.iter().map(|&x| spline(ys.iter().map(|&y| at(x, y)).collect())).collect();
    run(&mut s, "sketch.finish", json!({}));
    let curves = |ids: &[String]| ids.iter().map(|id| json!({"sketch": "Net", "curves": [id]})).collect::<Vec<_>>();
    let made = run(&mut s, "surface.boundary", json!({"u": curves(&across), "v": curves(&along)}));
    let body = first(&made["created_bodies"]);
    let (face, total) = areas(&mut s, &body);
    let n = 2000;
    let arch: f64 =
        (0..n).map(|k| (1.0 + (0.12 * PI * (PI * (f64::from(k) + 0.5) / f64::from(n)).det_cos()).det_powi(2)).sqrt() * 100.0 / f64::from(n)).sum();
    let want = 40.0 * arch;
    assert!((face - want).abs() < 1e-2 * want && (total - want).abs() < 5e-3 * want, "{face} / {total} vs {want}");
    let st = s.world_state().unwrap();
    let tolerances: Vec<f64> = st.body(&body).map(|b| b.body.record().edges.iter().map(|e| e.tolerance).collect()).unwrap_or_default();
    assert_eq!(tolerances.len(), 4, "four sides: {tolerances:?}");
    let sag = (20.0_f64 / 24.0).det_powi(2) * 12.0 * (PI / 100.0).det_powi(2) / 8.0;
    assert!(tolerances.iter().all(|t| *t < sag), "a side's tolerance is under one sag ({sag}): {tolerances:?}");
}

/// #34253 (#32443): two sections crossed by a short S-shaped guide spline whose fit points at
/// the crossings are linked to the sections. The fit of the network's spline space fails inside
/// the kernel, and that failure was reported only as "solidcore failed (status 1001)": no curve,
/// no cause. The refusal keeps what failed and why.
#[test]
fn a_failed_spline_fit_keeps_its_cause() {
    let script: Value = serde_json::from_str(include_str!("../../../../tests/fixtures/boundary-s-guide/script.json")).unwrap();
    let mut s = Session::default();
    s.run_script(&script).unwrap();
    let errors: Vec<String> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
    assert!(!errors.is_empty(), "the fixture is refused");
    assert!(errors.iter().all(|e| e.starts_with("boundary surface: the fit of") && !e.contains("status")), "{errors:?}");
}

/// tangency-labs/solidcraft#36482: the issue's triangle (0,0), (20,0), (10,15) crowned by 0.3
/// is a height over its flat plane, so Thicken must not refuse it as folding.
///
/// The offset's other checks are not decided by hand: the control points are 0.57 mm apart and
/// up to about 7 mm high, so a second difference over the spacing squared can reach 41 /mm
/// along one direction (50 /mm would fold a 0.02 mm wall). When the wall builds, its volume is
/// held to thickness × area. The area is at least the triangle's 150 mm², and at most
/// 150 + the integrals of |h_u| and |h_v|: the loop's size is 25.8 mm (the diagonal of its box,
/// 1.02 × 8√5 each way), the height rises and falls at most once along a line, by at most
/// 8 mm, over lines spread across 18 mm, so 2 × 2 × 8 × 18 = 576 more. The wall's volume
/// differs from t × area by t²/2 times the integral of the two curvatures at most; each line
/// turns by at most 2π, about 230 rad·mm in all, 0.05 mm³: under 2% of the 3 mm³ or more.
#[test]
fn a_steeply_crowned_triangle_is_not_refused_as_folding() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    let corners = [[0.0, 0.0], [20.0, 0.0], [10.0, 15.0], [0.0, 0.0]];
    let curves: Vec<String> = corners.windows(2).map(|w| line(&mut s, w[0], w[1])).collect();
    let r = run(&mut s, "surface.boundary", json!({"curves": curves, "crown": 0.3}));
    let sheet = first(&r["created_bodies"]);
    let (area, _) = areas(&mut s, &sheet);
    assert!(area > 150.0 && area < 726.0, "the crowned triangle: {area}");
    let thickness = 0.02;
    match s.execute("surface.thicken", &json!({"bodies": [sheet], "thickness": "0.02", "body_name": "T"})) {
        Ok(_) => {
            let m = run(&mut s, "inspect.measure", json!({"bodies": ["T"]}));
            let volume = m["bodies"][0]["volume_mm3"].as_f64().unwrap_or(f64::NAN);
            let want = thickness * area;
            assert!((volume - want).abs() < 0.1 * want, "{volume} vs {want}");
        }
        Err(e) => assert!(!e.to_string().contains("doubles back"), "{e}"),
    }
}

/// The design of `boundary-surface-out-of-order-0.69.0.sc`: half circles of radius 10, each from
/// (10, 0) to (−10, 0) through (0, 10), sketched on XY at z = 0, 20 and 10 (Z0, Z20, Z10), and two
/// 3D sketch lines across, (±10, 0, 0) to (±10, 0, 20) (Across). Boundary is the open Boundary
/// Surface with its u-curves given in `order`, the lines across.
fn half_rings(s: &mut Session, order: [u32; 3]) {
    for z in [0, 20, 10] {
        run(s, "sketch.create", json!({"plane": "XY", "offset": z, "name": format!("Z{z}")}));
        run(s, "sketch.arc.three_point", json!({"start": [10, 0], "end": [-10, 0], "through": [0, 10]}));
        run(s, "sketch.finish", json!({}));
    }
    run(s, "sketch.create", json!({"plane": "XY", "name": "Across"}));
    run(s, "sketch.options", json!({"sketch_3d": true}));
    run(s, "sketch.line3d", json!({"points": [[10, 0, 0], [10, 0, 20]]}));
    run(s, "sketch.line3d", json!({"points": [[-10, 0, 0], [-10, 0, 20]]}));
    run(s, "sketch.finish", json!({}));
    let u: Vec<Value> = order.iter().map(|z| json!({"sketch": format!("Z{z}"), "curves": ["a1"]})).collect();
    let v = [json!({"sketch": "Across", "curves": ["w1"]}), json!({"sketch": "Across", "curves": ["w2"]})];
    run(s, "surface.boundary", json!({"u": u, "v": v, "name": "Boundary", "body_name": "Boundary"}));
}

/// The tolerances of Boundary's edges on its z = 20 end: the edges whose points at a quarter, half
/// and three quarters of the way along lie at z = 20.
fn far_end_tolerances(s: &Session) -> Vec<f64> {
    let st = s.world_state().unwrap();
    let body = &st.body("Boundary").unwrap().body;
    let on_far_end = |e: usize| {
        body.edge_curve(e).is_some_and(|c| {
            let [t0, t1] = c.interval();
            [0.25, 0.5, 0.75].iter().all(|f| c.point(t0 + f * (t1 - t0)).is_some_and(|p| (p.z - 20.0).abs() < 1e-3))
        })
    };
    let ends: Vec<f64> = (0..body.edge_count()).filter(|e| on_far_end(*e)).map(|e| body.edge_tolerance(e).unwrap()).collect();
    assert!(!ends.is_empty(), "Boundary has an edge on its z = 20 end");
    ends
}

/// #35147: SolidCraft 0.69.0 saved `boundary-surface-out-of-order-0.69.0.sc` from
/// [`half_rings`] with its u-curves given out of order, z = 0, 20, 10. The kernel orders them
/// along the lines across, so the face runs from z = 0 to z = 20 either way. 0.69.0 proved the
/// first and last curves given as the face's sides, z = 0 and z = 10: the z = 10 curve lies
/// inside the face and its ends meet no two corners, so its gap reached no edge, and the z = 20
/// end, never proved, kept the base tolerance of `face_of`, `max(size · 1e-6, 1e-5)` with
/// `size` the farthest corner from the first, (10, 0, 0) to (−10, 0, 20): 20√2 · 1e-6 =
/// 2.8284271247461902e-5 mm. This build proves the curves the kernel placed at the ends
/// (`NetworkSides`; the make family's pending result version,
/// `make-boundary-surface-closed-rings.txt`), so the z = 20 end carries twice its curve's proved
/// gap, as the same curves given in order make it (0.69.0 too: 9.912005746340318e-5 there, the
/// half circle's distance from the fitted surface).
///
/// Opened, the design is shown as 0.69.0 saved it, its z = 20 end at the base tolerance. Its
/// saved Boundary is tagged with 0.69.0's make number, 139, which this build's is not, so it is
/// made again. The rebuild is the same shape within the bodies' tolerances (only an edge's
/// tolerance changed), so the open says nothing, leaves nothing unsaved and shows the rebuild:
/// its z = 20 end now carries at least the in-order gap, which is above the base, so the change
/// is seen in the result. No feature fails: the z = 20 end's gap is enclosed here as it is for
/// the curves given in order.
#[test]
fn an_out_of_order_boundary_surface_saved_by_0_69_0_proves_its_far_end_when_rebuilt() {
    let base = 800f64.sqrt() * 1e-6;
    let mut in_order = Session::default();
    half_rings(&mut in_order, [0, 10, 20]);
    let proved = far_end_tolerances(&in_order).into_iter().fold(0.0, f64::max);
    assert!(proved > base, "the z = 20 curve's proved gap is above the base, so its rebuild is seen: {proved} vs {base}");

    assert_ne!(
        solidcraft_kernel::result_versions::version(solidcraft_kernel::result_versions::Family::Make),
        139,
        "0.69.0's make number: its saved Boundary is made again"
    );
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/boundary-surface-out-of-order-0.69.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    for t in far_end_tolerances(&opened) {
        assert!((t - base).abs() < 1e-12, "shown as 0.69.0 saved it at first, the z = 20 end unproved: {t} vs {base}");
    }
    let said = opened.settle_recheck(true);
    assert!(said.is_empty() && !opened.is_dirty(), "the same shape within tolerance: {said:?}");
    let failed: Vec<&str> =
        opened.doc.features.iter().filter(|f| opened.model.result(f.id).is_none_or(|r| r.error.is_some())).map(|f| f.name.as_str()).collect();
    assert!(failed.is_empty(), "it opens with no failed feature: {failed:?}");
    for t in far_end_tolerances(&opened) {
        assert!(t >= proved, "rebuilt, the z = 20 end carries its curve's proved gap: {t} vs {proved} in order");
    }
}

/// A tapered Surface Loft of two edges a side that meet at a corner, thickened (#38581): from
/// (0,0)-(40,0)-(40,30) at z = 0 to (0,0)-(56,0)-(56,42) at z = 20, the walls y = 0 and
/// x = 40 + 0.8 z, their corner leaning 16 in 20. A wall of 0.6 holds 0.6 times the two walls'
/// areas half way through it: 960 and 36 L, L = sqrt(16² + 20²) = sqrt(656), each longer by 0.3 L
/// half way out from the corner and shorter by it half way in. A negative thickness grows out.
#[test]
fn a_tapered_lofts_corner_thickens_into_a_closed_wall() {
    let l = cad_geom::det::sqrt(656.0);
    for (thickness, symmetric, volume) in
        [(-0.6, false, 0.6 * (960.0 + 36.6 * l)), (0.6, false, 0.6 * (960.0 + 35.4 * l)), (0.6, true, 0.6 * (960.0 + 36.0 * l))]
    {
        let mut s = Session::default();
        let mut sections = Vec::new();
        for (name, x, y, z) in [("A", 40.0, 30.0, 0.0), ("B", 56.0, 42.0, 20.0)] {
            run(&mut s, "sketch.create3d", json!({"name": name}));
            let along = line3d(&mut s, [0.0, 0.0, z], [x, 0.0, z]);
            let up = line3d(&mut s, [x, 0.0, z], [x, y, z]);
            run(&mut s, "sketch.finish", json!({}));
            sections.push(json!({"sketch": name, "curves": [along, up]}));
        }
        let skin = first(&run(&mut s, "surface.loft", json!({"sections": sections}))["created_bodies"]);
        run(&mut s, "surface.thicken", json!({"bodies": [skin], "thickness": thickness, "symmetric": symmetric, "body_name": "Wall"}));
        let m = run(&mut s, "inspect.measure", json!({"bodies": ["Wall"]}));
        let got = m["total"]["volume_mm3"].as_f64().unwrap_or(f64::NAN);
        assert!((got - volume).abs() < 1e-6 * volume, "{thickness} {symmetric}: {got} vs {volume}");
        assert_eq!(m["bodies"][0]["closed"].as_bool(), Some(true), "{m}");
    }
}

/// The same loft from two flat sketches, as most are drawn: its sheet faces out of the corner,
/// where the one through 3D sketches faces in, so here a positive thickness grows out. The volumes
/// one way are those of the test above, the signs changed over.
#[test]
fn a_tapered_loft_of_flat_sketches_thickens_into_a_closed_wall() {
    let l = cad_geom::det::sqrt(656.0);
    for (thickness, volume) in [(0.6, 0.6 * (960.0 + 36.6 * l)), (-0.6, 0.6 * (960.0 + 35.4 * l))] {
        let mut s = Session::default();
        let mut sections = Vec::new();
        for (name, x, y, z) in [("A", 40.0, 30.0, 0.0), ("B", 56.0, 42.0, 20.0)] {
            run(&mut s, "sketch.create", json!({"plane": "XY", "offset": z, "name": name}));
            let along = line(&mut s, [0.0, 0.0], [x, 0.0]);
            let up = line(&mut s, [x, 0.0], [x, y]);
            run(&mut s, "sketch.finish", json!({}));
            sections.push(json!({"sketch": name, "curves": [along, up]}));
        }
        let skin = first(&run(&mut s, "surface.loft", json!({"sections": sections}))["created_bodies"]);
        run(&mut s, "surface.thicken", json!({"bodies": [skin], "thickness": thickness, "body_name": "Wall"}));
        let m = run(&mut s, "inspect.measure", json!({"bodies": ["Wall"]}));
        let got = m["total"]["volume_mm3"].as_f64().unwrap_or(f64::NAN);
        assert!((got - volume).abs() < 1e-6 * volume, "{thickness}: {got} vs {volume}");
        assert_eq!(m["bodies"][0]["closed"].as_bool(), Some(true), "{m}");
    }
}

/// A tapered Surface Loft with an outside and an inside corner, thickened half each way (#38581):
/// from (0,0)-(40,0)-(40,30)-(70,30) at z = 0 to (0,0)-(48,0)-(48,30)-(70,30) at z = 20.
///
/// Its walls are y = 0 (20 high, 40 long at the foot and 48 at the top: 880), x = 40 + 0.4 z
/// (30 long, L = sqrt(8² + 20²) = sqrt(464) up its slope: 30 L) and y = 30 (30 long at the foot,
/// 22 at the top: 520). Both corners are square and their creases are L long, so at an offset o
/// each crease moves by o along both walls that meet there: 2 o L more at the outside corner, 2 o L
/// less at the inside one. The area is 1400 + 30 L at every offset, and the volume the thickness
/// times that: 1227.7319 at 0.6 and 6138.6593 at 3. The triangles that close the creases' ends lie
/// in the planes the walls are mitred in, so they hold nothing.
#[test]
fn a_tapered_loft_with_an_outside_and_an_inside_corner_thickens_half_each_way() {
    let area = 1400.0 + 30.0 * cad_geom::det::sqrt(464.0);
    for thickness in [0.02, 0.6, 3.0] {
        let mut s = Session::default();
        let mut sections = Vec::new();
        for (name, x, z) in [("A", 40.0, 0.0), ("B", 48.0, 20.0)] {
            run(&mut s, "sketch.create", json!({"plane": "XY", "offset": z, "name": name}));
            let corners = [[0.0, 0.0], [x, 0.0], [x, 30.0], [70.0, 30.0]];
            let curves: Vec<_> = corners.windows(2).map(|w| line(&mut s, w[0], w[1])).collect();
            run(&mut s, "sketch.finish", json!({}));
            sections.push(json!({"sketch": name, "curves": curves}));
        }
        let skin = first(&run(&mut s, "surface.loft", json!({"sections": sections}))["created_bodies"]);
        run(&mut s, "surface.thicken", json!({"bodies": [skin], "thickness": thickness, "symmetric": true, "body_name": "Wall"}));
        let m = run(&mut s, "inspect.measure", json!({"bodies": ["Wall"]}));
        let got = m["total"]["volume_mm3"].as_f64().unwrap_or(f64::NAN);
        let volume = thickness * area;
        assert!((got - volume).abs() < 1e-6 * volume, "{thickness}: {got} vs {volume}");
        assert_eq!(m["bodies"][0]["closed"].as_bool(), Some(true), "{m}");
    }
}

/// Edit Feature gives the picks of a boundary surface or a surface loft where a moved or turned
/// part shows them, as the new feature took them (#40102). The edit took them for points of the
/// part: it was refused, or the surface went to another edge without an error.
#[test]
fn edits_in_a_moved_part_read_the_picks_where_they_are_shown() {
    type Place = fn([f64; 3]) -> [f64; 3];
    let places: [(Value, Place); 3] = [
        (json!({"translate": [100, 0, 0], "space": "world"}), |[x, y, z]| [x + 100.0, y, z]),
        // The part's front goes to where its back was: a pick on either is on an edge both ways.
        (json!({"translate": [0, 30, 0], "space": "world"}), |[x, y, z]| [x, y + 30.0, z]),
        (json!({"matrix": [[0, -1, 0, 10], [1, 0, 0, 20], [0, 0, 1, 3]]}), |[x, y, z]| [10.0 - y, x + 20.0, z + 3.0]),
    ];
    let edge = |p: [f64; 3]| json!({"body": "Block", "edges": [p]});
    let front = [[20.0, 0.0, 20.0], [20.0, 0.0, 0.0]];
    let back = [[20.0, 30.0, 20.0], [20.0, 30.0, 0.0]];
    let sides = |at: Place, picks: [[f64; 3]; 2]| picks.map(|p| edge(at(p)));
    for (place, at) in places {
        let point = json!({"point": at([20.0, -10.0, 0.0])});
        // The command, its picks, and others to edit it to.
        let cases = [
            ("surface.boundary", json!({"u": sides(at, front)}), json!({"u": sides(at, back)})),
            ("surface.loft", json!({"sections": sides(at, front)}), json!({"sections": sides(at, back)})),
            ("surface.boundary", json!({"u": [edge(at(front[0])), point]}), json!({"u": [edge(at(back[0])), point]})),
        ];
        for (command, picks, others) in cases {
            let mut s = Session::default();
            run(&mut s, "component.create", json!({"name": "Part", "activate": true, "grounded": false}));
            run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20, "body_name": "Block"}));
            let mut moved = place.clone();
            moved["occurrence"] = json!("Part:1");
            run(&mut s, "occurrence.move", moved);
            run(&mut s, "component.activate", json!({"component": "Part"}));
            let named = |params: &Value, name: &str| {
                let mut params = params.clone();
                params["name"] = json!(name);
                params["body_name"] = json!(name);
                params
            };
            // The saved picks to a millionth (a turned part leaves float dust) and the face shown.
            let saved = |s: &mut Session, name: &str| {
                let kind = &s.doc.features.iter().find(|f| f.name == name).unwrap().kind;
                let picks: Vec<[f64; 3]> = match kind {
                    solidcraft_doc::FeatureKind::SurfaceNetwork { u, .. } => {
                        u.iter().flat_map(|c| c.edges.iter().chain(&c.point)).map(|p| [p.0.x, p.0.y, p.0.z]).collect()
                    }
                    solidcraft_doc::FeatureKind::SurfaceLoft { sections, .. } => {
                        sections.iter().flat_map(|c| &c.edges).map(|p| [p.0.x, p.0.y, p.0.z]).collect()
                    }
                    other => panic!("{other:?}"),
                };
                let face = run(s, "model.faces", json!({"body": name}))["faces"][0].clone();
                let centre: Vec<f64> = face["centroid"].as_array().unwrap().iter().filter_map(Value::as_f64).collect();
                let near = |x: f64| (x * 1e6).round() as i64;
                (picks.concat().into_iter().map(near).collect::<Vec<_>>(), centre.into_iter().map(near).collect::<Vec<_>>())
            };
            run(&mut s, command, named(&picks, "Sheet"));
            let made = saved(&mut s, "Sheet");
            let edit = |s: &mut Session, params: &Value| {
                run(s, "timeline.redefine", json!({"feature": "Sheet", "command": command, "params": params}));
            };
            edit(&mut s, &picks);
            assert_eq!(saved(&mut s, "Sheet"), made, "{command} {place}: an edit with the same picks");
            // Other picks take the surface where a new one on them is.
            run(&mut s, command, named(&others, "New"));
            let new = saved(&mut s, "New");
            assert_ne!(new, made);
            edit(&mut s, &others);
            assert_eq!(saved(&mut s, "Sheet"), new, "{command} {place}: an edit to other picks");
        }
    }
}

/// #41717: a loft held past G0 on an edge chain that several faces bound. A wall 20 high stands on
/// a line of 30, a quarter circle of radius 10 tangent to it and a line of 30. A second section lies
/// 30 below it, the same chain moved out by 5. The loft is one strip for each face, tangent to it
/// across the edge they share, and stitches to the wall: 6 faces, each of 4 edges, 2 seams in the
/// wall, 2 in the loft and 3 between them leave 24 - 7 = 17 edges. With the section straight below
/// the wall the loft carries on in the wall's own planes and cylinder: 30 x (60 + 5 pi) mm², as
/// the loft follows the lower arc itself (#41939).
#[test]
fn a_loft_leaves_an_edge_chain_over_several_faces_smoothly() {
    let out = std::f64::consts::FRAC_1_SQRT_2 * 10.0;
    let mut picks = vec![[-5.0, 0.0, 0.0], [10.0 + out, 10.0 - out, 0.0], [20.0, 25.0, 0.0]];
    let chain = |s: &mut Session, name: &str, z: f64, d: f64| {
        run(s, "sketch.create", json!({"plane": {"origin": [0, 0, z], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": name}));
        run(s, "sketch.line", json!({"points": [[-20.0, -d], [10.0, -d]]}));
        run(s, "sketch.arc.center_point", json!({"center": [10, 10], "start": [10.0, -d], "end": [20.0 + d, 10.0]}));
        run(s, "sketch.line", json!({"points": [[20.0 + d, 10.0], [20.0 + d, 40.0]]}));
        run(s, "sketch.finish", json!({}));
    };
    for (g, d) in [("g1", 0.0), ("g1", 5.0), ("g2", 0.0)] {
        // The chain is one whichever end it is picked from.
        picks.reverse();
        let mut s = Session::default();
        chain(&mut s, "Top", 0.0, 0.0);
        run(&mut s, "surface.extrude", json!({"sketch": "Top", "curves": ["l1", "a1", "l2"], "distance": 20, "body_name": "Wall"}));
        chain(&mut s, "Bottom", -30.0, d);
        let wall = json!({"body": "Wall", "edges": picks.clone()});
        let bottom = json!({"sketch": "Bottom", "curves": ["l1", "a1", "l2"]});
        run(&mut s, "surface.loft", json!({"sections": [wall, bottom], "continuity": [g, "g0"], "body_name": "Loft"}));
        let faces = run(&mut s, "model.faces", json!({"body": "Loft"}));
        let faces = faces["faces"].as_array().cloned().unwrap_or_default();
        assert_eq!(faces.len(), 3, "{g} {d}: one strip for each face: {faces:?}");
        if d == 0.0 {
            let area: f64 = faces.iter().filter_map(|f| f["area"].as_f64()).sum();
            let want = 30.0 * (60.0 + 5.0 * std::f64::consts::PI);
            assert!((area - want).abs() < 1e-3, "{g}: {area}, not {want}");
        }
        run(&mut s, "surface.stitch", json!({"bodies": ["Wall", "Loft"], "allow_open": true}));
        let sewn = run(&mut s, "inspect.measure", json!({}));
        assert_eq!(sewn["body_count"], 1, "{sewn}");
        let kernel = &sewn["bodies"][0]["kernel"];
        assert_eq!((&kernel["faces"], &kernel["edges"]), (&json!(6), &json!(17)), "{g} {d}: {sewn}");
        let seams = run(&mut s, "inspect.continuity", json!({"body": "Wall", "edges": picks.clone()}));
        let seams = seams["bodies"][0]["edges"].as_array().cloned().unwrap_or_default();
        assert_eq!(seams.len(), 3, "{seams:?}");
        for e in &seams {
            let angle = e["normal_angle_deg"]["value"].as_f64().unwrap_or(f64::NAN);
            assert!(angle < 0.1, "{g} {d}: normals {angle}° apart across the wall's edge: {e}");
        }
    }
}

/// #41939: a loft held past G0 on the lower edge of a quarter cylinder, to the same arc 40 below,
/// is the next piece of that cylinder: R pi/2 x 40 mm². Neither where along the edge it was picked
/// nor the arc being drawn in a 3D sketch changes that.
#[test]
fn a_loft_straight_on_below_a_round_wall_is_its_cylinder_wherever_it_is_picked() {
    for (r, g, picked, space) in
        [(40.0, "g1", 45.0, false), (40.0, "g1", 5.0, false), (40.0, "g2", 70.0, false), (10.0, "g1", 20.0, false), (40.0, "g1", 45.0, true)]
    {
        let at = |degrees: f64| {
            let (sin, cos) = f64::to_radians(degrees).det_sin_cos();
            [r * cos, r * sin]
        };
        let ([mx, my], [px, py]) = (at(45.0), at(picked));
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Top"}));
        run(&mut s, "sketch.arc.center_point", json!({"center": [0, 0], "start": [r, 0.0], "end": [0.0, r]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "surface.extrude", json!({"sketch": "Top", "curves": ["a1"], "distance": 40, "body_name": "Wall"}));
        let curve = if space {
            run(&mut s, "sketch.create3d", json!({"name": "Below"}));
            let arc = json!({"start": [r, 0.0, -40.0], "through": [mx, my, -40.0], "end": [0.0, r, -40.0]});
            first(&run(&mut s, "sketch.arc3d", arc)["curves"])
        } else {
            run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, -40], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "Below"}));
            run(&mut s, "sketch.arc.center_point", json!({"center": [0, 0], "start": [r, 0.0], "end": [0.0, r]}));
            "a1".to_string()
        };
        run(&mut s, "sketch.finish", json!({}));
        let sections = json!([{"body": "Wall", "edges": [[px, py, 0.0]]}, {"sketch": "Below", "curves": [curve]}]);
        run(&mut s, "surface.loft", json!({"sections": sections, "continuity": [g, "g0"], "body_name": "Loft"}));
        let faces = run(&mut s, "model.faces", json!({"body": "Loft"}));
        let area: f64 = faces["faces"].as_array().into_iter().flatten().filter_map(|f| f["area"].as_f64()).sum();
        let want = r * std::f64::consts::FRAC_PI_2 * 40.0;
        assert!((area - want).abs() < 1e-3, "R{r} {g} picked at {picked}, 3D sketch {space}: {area}, not {want}");
    }
}

/// #41939: a shallow loft held at G1 below a quarter cylinder of radius 12, to an arc of radius 15.6
/// only 0.6 lower. The middle of a quarter arc's length lies 0.9 of its radius out, so the way between
/// the two sections goes 3.24 out and 0.6 down: only 0.18 of it runs along the wall. That is enough to
/// leave it smoothly: the seam's normals agree along the whole edge.
#[test]
fn a_shallow_loft_to_a_wider_arc_leaves_the_wall_smoothly() {
    let mut s = Session::default();
    for (name, z, r) in [("Top", 0.0, 12.0), ("Below", -0.6, 15.6)] {
        run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, z], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": name}));
        run(&mut s, "sketch.arc.center_point", json!({"center": [0, 0], "start": [r, 0.0], "end": [0.0, r]}));
        run(&mut s, "sketch.finish", json!({}));
    }
    run(&mut s, "surface.extrude", json!({"sketch": "Top", "curves": ["a1"], "distance": 20, "body_name": "Wall"}));
    let middle = 12.0 * std::f64::consts::FRAC_1_SQRT_2;
    let sections = json!([{"body": "Wall", "edges": [[middle, middle, 0.0]]}, {"sketch": "Below", "curves": ["a1"]}]);
    run(&mut s, "surface.loft", json!({"sections": sections, "continuity": ["g1", "g0"], "body_name": "Loft"}));
    run(&mut s, "surface.stitch", json!({"bodies": ["Wall", "Loft"], "allow_open": true}));
    let seams = run(&mut s, "inspect.continuity", json!({"edges": [[middle, middle, 0.0]], "angle_tolerance_deg": 0.01}));
    let edges = seams["bodies"][0]["edges"].as_array().unwrap();
    assert_eq!(edges.len(), 1, "{seams}");
    assert!(edges[0]["normal_angle_deg"]["value"].as_f64().unwrap() < 0.01, "{seams}");
}

/// #41939: a loft held past G0 below a quarter cylinder of radius 20, to an arc of radius 40 only 1.0
/// lower: 18.0 out and 1.0 down, so 0.055 of the way between the two runs along the wall. Turned into
/// the wall beside its middle that way points back at the middle from both sides, and so wide a loft
/// would run over itself there. It is refused with what to change, and 10 lower it builds.
#[test]
fn a_shallow_loft_that_would_fold_at_its_middle_is_refused() {
    for g in ["g1", "g2"] {
        for (below, builds) in [(1.0, false), (10.0, true)] {
            let mut s = Session::default();
            for (name, z, r) in [("Top", 0.0, 20.0), ("Below", -below, 40.0)] {
                run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, z], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": name}));
                run(&mut s, "sketch.arc.center_point", json!({"center": [0, 0], "start": [r, 0.0], "end": [0.0, r]}));
                run(&mut s, "sketch.finish", json!({}));
            }
            run(&mut s, "surface.extrude", json!({"sketch": "Top", "curves": ["a1"], "distance": 20, "body_name": "Wall"}));
            let middle = 20.0 * std::f64::consts::FRAC_1_SQRT_2;
            let sections = json!([{"body": "Wall", "edges": [[middle, middle, 0.0]]}, {"sketch": "Below", "curves": ["a1"]}]);
            match s.execute("surface.loft", &json!({"sections": sections, "continuity": [g, "g0"], "body_name": "Loft"})) {
                Ok(_) => assert!(builds, "{g}, {below} lower"),
                Err(e) => assert!(!builds && e.to_string().contains("set that end to G0, or move the next section"), "{g}, {below} lower: {e}"),
            }
        }
    }
}

/// #41939: lofts from the middle of the lower edge of a round wall of radius 20 to a wider arc a
/// little lower. Straight on they would fold or crease beside the edge, or bend too tightly there to
/// be thickened by 0.05 both ways. They leave the edge more steeply and say so.
#[test]
fn a_shallow_loft_that_would_fold_straight_on_leaves_more_steeply() {
    for (degrees, below, g, r) in [(170.0_f64, 0.8, "g2", 36.0), (190.0, 0.4, "g1", 36.0), (175.0, 0.6, "g2", 34.0), (150.0, 2.4, "g1", 34.0)] {
        let mut s = Session::default();
        for (name, z, r) in [("Top", 0.0, 20.0), ("Below", -below, r)] {
            run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, z], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": name}));
            run(&mut s, "sketch.arc.center_point", json!({"center": [0, 0], "start": [r, 0.0], "sweep": degrees}));
            run(&mut s, "sketch.finish", json!({}));
        }
        run(&mut s, "surface.extrude", json!({"sketch": "Top", "curves": ["a1"], "distance": 20, "body_name": "Wall"}));
        let (sin, cos) = (degrees / 2.0).to_radians().det_sin_cos();
        let sections = json!([{"body": "Wall", "edges": [[20.0 * cos, 20.0 * sin, 0.0]]}, {"sketch": "Below", "curves": ["a1"]}]);
        run(&mut s, "surface.loft", json!({"sections": sections, "continuity": [g, "g0"], "body_name": "Loft", "name": "Loft"}));
        let loft = s.doc.find_feature("Loft").unwrap().id;
        let says = s.model.result(loft).and_then(|r| r.warning.clone()).unwrap_or_default();
        assert!(says.contains("leaves its edge more steeply"), "{degrees}: {says}");
        if degrees == 150.0 {
            for thickness in [0.05, -0.05] {
                run(&mut s, "surface.thicken", json!({"bodies": ["Loft"], "thickness": thickness, "operation": "new_body"}));
            }
        }
    }
}

/// #41717: a wall of two flat faces that meet at a right angle, and the same chain 30 below it. The
/// loft goes on in both planes and has the wall's corner: 2 faces of 30 x 30, which stitch to the
/// wall as 4 faces of 4 edges with 4 seams, 12 edges. Moved out by 5 the two faces would leave the
/// corner in different directions, so that loft is refused.
#[test]
fn a_loft_goes_on_below_the_corner_of_a_wall_only_straight_on() {
    let mut s = Session::default();
    let chain = |s: &mut Session, name: &str, z: f64, d: f64| {
        run(s, "sketch.create", json!({"plane": {"origin": [0, 0, z], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": name}));
        run(s, "sketch.line", json!({"points": [[-d, -d], [30.0 + d, -d], [30.0 + d, 30.0 + d]]}));
        run(s, "sketch.finish", json!({}));
    };
    chain(&mut s, "Top", 0.0, 0.0);
    run(&mut s, "surface.extrude", json!({"sketch": "Top", "curves": ["l1", "l2"], "distance": 20, "body_name": "Wall"}));
    chain(&mut s, "Below", -30.0, 0.0);
    chain(&mut s, "Wider", -30.0, 5.0);
    let to = |sketch: &str| {
        let wall = json!({"body": "Wall", "edges": [[15, 0, 0], [30, 15, 0]]});
        json!({"sections": [wall, {"sketch": sketch, "curves": ["l1", "l2"]}], "continuity": ["g1", "g0"], "body_name": "Loft"})
    };
    let e = s.execute("surface.loft", &to("Wider")).unwrap_err().to_string();
    assert!(e.contains("do not run smoothly into one another"), "{e}");
    run(&mut s, "surface.loft", to("Below"));
    let faces = run(&mut s, "model.faces", json!({"body": "Loft"}));
    let areas: Vec<f64> = faces["faces"].as_array().into_iter().flatten().filter_map(|f| f["area"].as_f64()).collect();
    assert!(areas.len() == 2 && areas.iter().all(|a| (a - 900.0).abs() < 1e-3), "{areas:?}");
    run(&mut s, "surface.stitch", json!({"bodies": ["Wall", "Loft"], "allow_open": true}));
    let sewn = run(&mut s, "inspect.measure", json!({}));
    let kernel = &sewn["bodies"][0]["kernel"];
    assert_eq!((&kernel["faces"], &kernel["edges"]), (&json!(4), &json!(12)), "{sewn}");
}

/// The cylinder of the mirror-plane checks (#40202): the sheet `Side`, radius 20 about the y axis,
/// 30 long, from x = 20 up to 45° (x = z = 10√2), its upper edge open.
fn side_of_a_mirrored_cap(s: &mut Session) {
    let at = |deg: f64| [20.0 * deg.to_radians().det_sin(), 20.0 * deg.to_radians().det_cos()];
    // sketch x is z, sketch y is x, so the sketch's normal is +y
    let plane = json!({"origin": [0, 0, 0], "x_dir": [0, 0, 1], "y_dir": [1, 0, 0]});
    run(s, "sketch.create", json!({"plane": plane, "name": "Arc"}));
    let arc = first(&run(s, "sketch.arc.three_point", json!({"start": at(0.0), "end": at(45.0), "through": at(22.5)}))["created"]["curves"]);
    run(s, "sketch.finish", json!({}));
    run(s, "surface.extrude", json!({"sketch": "Arc", "curves": [arc], "distance": 30, "body_name": "Side"}));
}

/// A sketch `Middle` on the plane x = `x`, its sketch x along y and its sketch y along z.
fn middle_sketch(s: &mut Session, x: f64) {
    let plane = json!({"origin": [x, 0, 0], "x_dir": [0, 1, 0], "y_dir": [0, 0, 1]});
    run(s, "sketch.create", json!({"plane": plane, "name": "Middle"}));
}

/// The upper edge of `Side`, with a continuity.
fn side_edge(g: &str) -> Value {
    let d = 10.0 * 2.0f64.sqrt();
    json!({"body": "Side", "edges": [[d, 15.0, d]], "continuity": g})
}

/// `body` and its mirror image in the plane x = 0 stitched into one body, and
/// `inspect.continuity` of the seam at `at`: (normal angle in degrees, curvature jump per mm).
fn mirrored_seam(s: &mut Session, body: &str, at: [f64; 3]) -> (f64, f64) {
    let image = first(&run(s, "solid.mirror", json!({"bodies": [body], "plane": "YZ"}))["created_bodies"]);
    run(s, "surface.stitch", json!({"bodies": [body, image], "allow_open": true}));
    seam_at(s, body, at)
}

/// `inspect.continuity` of the one edge of `body` at `at`.
fn seam_at(s: &mut Session, body: &str, at: [f64; 3]) -> (f64, f64) {
    let v = run(s, "inspect.continuity", json!({"body": body, "edges": [at], "samples": 65}));
    let edges = v["bodies"][0]["edges"].as_array().cloned().unwrap_or_default();
    assert_eq!(edges.len(), 1, "one shared edge at {at:?}: {v}");
    let of = |k: &str| edges[0][k]["value"].as_f64().unwrap_or(f64::NAN);
    (of("normal_angle_deg"), of("curvature_jump_per_mm"))
}

/// The farthest a vertex of `body`'s mesh is from the cap's section, swept along y. A loft of two
/// straight G1 edges is the cubic with their tangents, each as long as the step between them
/// (`a_tangent_strength_is_built_saved_and_reloaded`, strength 1): from (x, z) = (10√2, 10√2) along the cylinder's tangent
/// (−1, 1)/√2 to (0, 20) along (−1, 0), square to the mirror plane.
fn off_the_cap(s: &Session, body: &str) -> f64 {
    let d = 10.0 * 2.0f64.sqrt();
    let (p, q) = ([d, d], [0.0, 20.0]);
    let a = (d * d + (20.0 - d) * (20.0 - d)).sqrt();
    let h = std::f64::consts::FRAC_1_SQRT_2;
    let (t0, t1) = ([-a * h, a * h], [-a, 0.0]);
    let at = |v: f64| -> [f64; 2] {
        let (w, v2, v3) = (1.0 - v, v * v, v * v * v);
        std::array::from_fn(|i| p[i] * (1.0 + 2.0 * v) * w * w + t0[i] * v * w * w + q[i] * (3.0 * v2 - 2.0 * v3) + t1[i] * (v3 - v2))
    };
    let section: Vec<[f64; 2]> = (0..=20_000).map(|i| at(f64::from(i) / 20_000.0)).collect();
    let st = s.world_state().unwrap();
    let mesh = st.body(body).map(|b| b.body.mesh(&solidcraft_kernel::MeshTolerance::chord(0.01))).and_then(Result::ok).unwrap_or_default();
    assert!(mesh.positions.len() > 8, "{body} has a mesh");
    let off = |x: f64, z: f64| section.iter().map(|[a, b]| (a - x) * (a - x) + (b - z) * (b - z)).fold(f64::INFINITY, f64::min).sqrt();
    mesh.positions.iter().map(|p| off(p.x, p.z)).fold(0.0, f64::max)
}

/// The table of #40202: the cap from the cylinder's edge at 45° to the straight line at x = 0,
/// z = 20, mirrored in x = 0 and stitched. A flat cap rises 20 − 10√2 over 10√2, atan(√2 − 1) =
/// 22.5°, so the two halves meet at 45°. With Tangent at the side and the mirror plane in the middle
/// they meet at 0°, with the same curvature, and the cap is the one a flat helper strip square to
/// the plane gives.
#[test]
fn a_cap_leaves_its_mirror_plane_square_and_meets_its_image_smoothly() {
    let mut s = Session::default();
    side_of_a_mirrored_cap(&mut s);
    middle_sketch(&mut s, 0.0);
    let middle = line(&mut s, [0.0, 20.0], [30.0, 20.0]);
    run(&mut s, "sketch.finish", json!({}));
    let curve = |continuity: Value| {
        let mut c = json!({"sketch": "Middle", "curves": [middle]});
        for (k, v) in continuity.as_object().unwrap() {
            c[k] = v.clone();
        }
        c
    };
    run(&mut s, "surface.boundary", json!({"u": [side_edge("g0"), curve(json!({}))], "body_name": "Flat"}));
    let (angle, _) = mirrored_seam(&mut s, "Flat", [0.0, 15.0, 20.0]);
    assert!((angle - 45.0).abs() < 0.01, "flat halves: {angle}");
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "edit.undo", json!({}));

    // The helper strip in place of the plane, and the plane given each way a plane can be.
    run(&mut s, "surface.extrude", json!({"sketch": "Middle", "curves": [middle], "distance": -5, "body_name": "Strip"}));
    let strip = json!({"body": "Strip", "edges": [[0, 15, 20]], "continuity": "g1"});
    run(&mut s, "surface.boundary", json!({"u": [side_edge("g1"), strip], "body_name": "ByStrip"}));
    let off = off_the_cap(&s, "ByStrip");
    assert!(off < 5e-4, "the helper strip's cap is {off} mm off");
    let planes = [json!("YZ"), json!({"origin": [0, 0, 0], "normal": [1, 0, 0]}), json!({"origin": [0, 7, 1], "normal": [-3, 0, 0]})];
    for plane in planes {
        run(&mut s, "surface.boundary", json!({"u": [side_edge("g1"), curve(json!({"continuity": "mirror", "plane": plane}))], "body_name": "Cap"}));
        let off = off_the_cap(&s, "Cap");
        assert!(off < 5e-4, "{plane}: the cap is {off} mm off");
        run(&mut s, "edit.undo", json!({}));
    }
    run(&mut s, "surface.boundary", json!({"u": [side_edge("g1"), curve(json!({"continuity": "mirror", "plane": "YZ"}))], "body_name": "Cap"}));
    let (angle, jump) = mirrored_seam(&mut s, "Cap", [0.0, 15.0, 20.0]);
    assert!(angle < 0.01 && jump < 0.01, "the halves meet at {angle}°, their curvature {jump} /mm apart");

    // The edge moves in its sketch: the cap follows and still leaves the plane square.
    run(&mut s, "sketch.edit", json!({"sketch": "Middle"}));
    run(&mut s, "sketch.move", json!({"entities": [middle], "translate": [0, 3]}));
    run(&mut s, "sketch.finish", json!({}));
    let (angle, jump) = seam_at(&mut s, "Cap", [0.0, 15.0, 23.0]);
    assert!(angle < 0.01 && jump < 0.01, "moved: the halves meet at {angle}°, their curvature {jump} /mm apart");

    // Saved and opened again it is the same design.
    let mut reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    let again = seam_at(&mut reopened, "Cap", [0.0, 15.0, 23.0]);
    assert_eq!(again, (angle, jump), "reopened");
}

/// A curved middle fixes its own plane, so it needs none picked; with crossing curves (arcs that
/// meet the plane at a right angle) at its ends too. The halves meet smoothly either way.
#[test]
fn a_curved_edge_finds_its_own_mirror_plane() {
    let mut s = Session::default();
    side_of_a_mirrored_cap(&mut s);
    middle_sketch(&mut s, 0.0);
    let points = json!([[0, 20], [10, 23], [20, 18], [30, 20]]);
    let middle = first(&run(&mut s, "sketch.spline.fit_point", json!({"points": points}))["curves"]);
    run(&mut s, "sketch.finish", json!({}));
    let mirrored = json!({"sketch": "Middle", "curves": [middle], "continuity": "mirror"});
    run(&mut s, "surface.boundary", json!({"u": [side_edge("g1"), mirrored], "body_name": "Cap"}));
    let (angle, jump) = mirrored_seam(&mut s, "Cap", [0.0, 10.0, 23.0]);
    assert!(angle < 0.01 && jump < 0.01, "the halves meet at {angle}°, their curvature {jump} /mm apart");
    // the cylinder's own arc across at each end
    let mut s = Session::default();
    side_of_a_mirrored_cap(&mut s);
    middle_sketch(&mut s, 0.0);
    let points = json!([[0, 20], [15, 22], [30, 20]]);
    let middle = first(&run(&mut s, "sketch.spline.fit_point", json!({"points": points}))["curves"]);
    run(&mut s, "sketch.finish", json!({}));
    let at = |deg: f64| [20.0 * deg.to_radians().det_sin(), 20.0 * deg.to_radians().det_cos()];
    let mut ends = Vec::new();
    for (name, y) in [("Near", 0), ("Far", 30)] {
        run(&mut s, "sketch.create", json!({"plane": {"origin": [0, y, 0], "x_dir": [0, 0, 1], "y_dir": [1, 0, 0]}, "name": name}));
        let arc = json!({"start": at(45.0), "end": at(90.0), "through": at(67.5)});
        let arc = first(&run(&mut s, "sketch.arc.three_point", arc)["created"]["curves"]);
        run(&mut s, "sketch.finish", json!({}));
        ends.push(json!({"sketch": name, "curves": [arc]}));
    }
    let mirrored = json!({"sketch": "Middle", "curves": [middle], "continuity": "mirror"});
    run(&mut s, "surface.boundary", json!({"u": [side_edge("g1"), mirrored], "v": ends, "body_name": "Cap"}));
    let (angle, jump) = mirrored_seam(&mut s, "Cap", [0.0, 15.0, 22.0]);
    assert!(angle < 0.01 && jump < 0.01, "crossed: the halves meet at {angle}°, their curvature {jump} /mm apart");
}

/// What a mirror plane cannot be: each refusal names the curve and what is wrong, and builds
/// nothing. The curve 0.25 mm beside the plane is 0.250 mm off it.
#[test]
fn a_curve_off_its_mirror_plane_is_refused_with_the_distance() {
    let mut s = Session::default();
    side_of_a_mirrored_cap(&mut s);
    middle_sketch(&mut s, 0.25);
    let middle = line(&mut s, [0.0, 20.0], [30.0, 20.0]);
    run(&mut s, "sketch.finish", json!({}));
    // straight across from the cylinder's corner, so 22.5° off a right angle at the plane x = 0.25
    let d = 10.0 * 2.0f64.sqrt();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Ends"}));
    run(&mut s, "sketch.options", json!({"sketch_3d": true}));
    let near = line3d(&mut s, [d, 0.0, d], [0.25, 0.0, 20.0]);
    let far = line3d(&mut s, [d, 30.0, d], [0.25, 30.0, 20.0]);
    run(&mut s, "sketch.finish", json!({}));
    let bodies = s.world_state().unwrap().bodies.len();
    let side = side_edge("g0");
    let on = |extra: Value| {
        let mut c = json!({"sketch": "Middle", "curves": [middle], "continuity": "mirror"});
        for (k, v) in extra.as_object().unwrap() {
            c[k] = v.clone();
        }
        c
    };
    let own = json!({"origin": [0.25, 0, 0], "normal": [1, 0, 0]});
    let ends = json!([{"sketch": "Ends", "curves": [near]}, {"sketch": "Ends", "curves": [far]}]);
    let cases: Vec<(Value, &str)> = vec![
        (json!({"u": [side, on(json!({"plane": "YZ"}))]}), "U2 does not lie in its mirror plane: it is up to 0.250 mm off it"),
        (json!({"u": [side, on(json!({}))]}), "U2 is straight, so it lies in many planes: pick the mirror plane"),
        (json!({"u": [side, on(json!({"plane": "Nowhere"}))]}), "u[1].plane"),
        (json!({"u": [side, on(json!({"plane": 1.5}))]}), "u[1].plane"),
        (json!({"u": [side, on(json!({"continuity": "g0", "plane": "YZ"}))]}), "u[1]: `plane` goes with `continuity` mirror"),
        (json!({"u": [side, {"point": [0, 15, 20], "continuity": "mirror", "plane": "YZ"}]}), "u[1] is a point"),
        (json!({"u": [side, on(json!({"plane": own, "strength": 5}))]}), "u[1].strength must be from 0.1 to 3, not 5"),
        (json!({"u": [side, on(json!({"plane": own}))], "v": ends}), "the curve must meet the plane at a right angle"),
    ];
    for (params, want) in cases {
        let e = match s.execute("surface.boundary", &params) {
            Ok(v) => panic!("{params} was built: {v}"),
            Err(e) => e,
        };
        assert!(!matches!(e, crate::EngineError::Internal(..)), "{params}: {e}");
        assert!(e.to_string().contains(want), "{params}: {e}");
    }
    assert_eq!(s.world_state().unwrap().bodies.len(), bodies, "a refused boundary surface left a body behind");
}

/// The patch's loop of #40202 as the edges of four sheets: `Side`'s upper edge, a curve from each
/// of its ends to the mirror plane x = 0 (`near` at y = 0, `far` at y = 30, each through the point
/// (x, z) given, an arc, or straight with none) and `middle` in the plane from one to the other
/// (through (y, z) = (15, `rise`)). `Middle` stands in the plane, below its curve, so the face
/// beside that edge runs square to what the patch is asked. The picks, `Middle`'s last: the region
/// has a spline as an edge on each side of the fit point in its middle, so each of those is picked.
fn mirrored_patch_loop(s: &mut Session, [near, far]: [Option<[f64; 2]>; 2], rise: f64) -> Vec<[f64; 3]> {
    side_of_a_mirrored_cap(s);
    let d = 10.0 * 2.0f64.sqrt();
    let mut picks = vec![[d, 15.0, d]];
    for (name, y, through, out) in [("Near", 0.0, near, -5), ("Far", 30.0, far, 5)] {
        // sketch x is z, sketch y is x, so the sketch's normal is +y
        run(s, "sketch.create", json!({"plane": {"origin": [0, y, 0], "x_dir": [0, 0, 1], "y_dir": [1, 0, 0]}, "name": name}));
        let curve = match through {
            Some([x, z]) => {
                first(&run(s, "sketch.arc.three_point", json!({"start": [d, d], "end": [20, 0], "through": [z, x]}))["created"]["curves"])
            }
            None => line(s, [d, d], [20.0, 0.0]),
        };
        run(s, "sketch.finish", json!({}));
        run(s, "surface.extrude", json!({"sketch": name, "curves": [curve], "distance": out, "body_name": name}));
        let [x, z] = through.unwrap_or([0.5 * d, 0.5 * (d + 20.0)]);
        picks.push([x, y, z]);
    }
    middle_sketch(s, 0.0);
    let points = json!([[0, 20], [15, rise], [30, 20]]);
    let top = if rise == 20.0 {
        line(s, [0.0, 20.0], [30.0, 20.0])
    } else {
        first(&run(s, "sketch.spline.fit_point", json!({"points": points}))["curves"])
    };
    let sides = [line(s, [0.0, 20.0], [0.0, 10.0]), line(s, [0.0, 10.0], [30.0, 10.0]), line(s, [30.0, 10.0], [30.0, 20.0])];
    run(s, "sketch.finish", json!({}));
    assert!(sides.iter().all(|c| *c != top), "four curves");
    run(s, "surface.patch", json!({"sketch": "Middle", "body_name": "Middle"}));
    if rise == 20.0 {
        picks.push([0.0, 15.0, rise]);
    } else {
        picks.extend([7.5, 22.5].map(|y| [0.0, y, 20.0 + 0.75 * (rise - 20.0)]));
    }
    picks
}

/// The patch of #40202: a loop whose other edges reach the mirror plane x = 0 at a right angle,
/// arcs of the cylinder itself. The patch and its mirror image meet at 0° with one curvature,
/// with a straight middle in a picked plane and with a curved one that finds its own; saved and
/// opened again it is the same.
#[test]
fn a_patch_leaves_its_mirror_plane_square_and_meets_its_image_smoothly() {
    let arc = Some([20.0 * 22.5f64.to_radians().det_sin(), 20.0 * 22.5f64.to_radians().det_cos()]);
    for (rise, plane) in [(20.0, Some("YZ")), (22.0, None)] {
        let mut s = Session::default();
        let picks = mirrored_patch_loop(&mut s, [arc, arc], rise);
        let mut continuity = vec![json!({"edge": picks[0], "g": "g1"})];
        for pick in &picks[3..] {
            let mut mirror = json!({"edge": pick, "g": "mirror"});
            if let Some(plane) = plane {
                mirror["plane"] = json!(plane);
            }
            continuity.push(mirror);
        }
        let reply = run(&mut s, "surface.patch", json!({"edges": picks, "body": "Side", "continuity": continuity, "body_name": "Cap"}));
        assert!(reply["continuity"]["edges"][1]["mirror"].is_object(), "{reply}");
        let (angle, jump) = mirrored_seam(&mut s, "Cap", picks[3]);
        assert!(angle < 0.01 && jump < 0.01, "rise {rise}: the halves meet at {angle}°, their curvature {jump} /mm apart");
        let mut reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
        assert_eq!(seam_at(&mut reopened, "Cap", picks[3]), (angle, jump), "rise {rise}: reopened");
        for pick in &picks[4..] {
            let (angle, jump) = seam_at(&mut s, "Cap", *pick);
            assert!(angle < 0.01 && jump < 0.01, "rise {rise}: the halves meet at {angle}°, their curvature {jump} /mm apart");
        }
    }
}

/// A chord from the cylinder's corner to the plane falls 20 − 10√2 over 10√2, so it meets the
/// plane atan(√2 − 1) = 22.5° off a right angle: the refusal names that corner, whichever end it is
/// at. So are an edge off the plane (with the distance), a straight one with no plane, and a plane
/// with another continuity; nothing is built.
#[test]
fn a_patch_that_cannot_leave_its_mirror_plane_square_names_the_corner() {
    let arc = Some([20.0 * 22.5f64.to_radians().det_sin(), 20.0 * 22.5f64.to_radians().det_cos()]);
    let refused = |s: &mut Session, params: Value, want: &[&str]| {
        let e = match s.execute("surface.patch", &params) {
            Ok(v) => panic!("{params} was built: {v}"),
            Err(e) => e.to_string(),
        };
        assert!(want.iter().all(|w| e.contains(w)), "{params}: {e}");
    };
    for (ends, corner) in [([None, arc], "(0.000, 0.000, 20.000)"), ([arc, None], "(0.000, 30.000, 20.000)")] {
        let mut s = Session::default();
        let picks = mirrored_patch_loop(&mut s, ends, 20.0);
        let continuity = json!([{"edge": picks[3], "g": "mirror", "plane": "YZ"}]);
        refused(&mut s, json!({"edges": picks, "body": "Side", "continuity": continuity}), &[corner, "an edge", "22.500°"]);
    }
    // The faces beside the arcs are cylinders about y, and a spline through (0, 20), (15, 22),
    // (30, 20) with free ends starts at the slope 3·2/(2·15) = 0.2: atan 0.2 = 11.310° out of them.
    let mut s = Session::default();
    let picks = mirrored_patch_loop(&mut s, [arc, arc], 22.0);
    let mirrored: Vec<Value> = picks[3..].iter().map(|p| json!({"edge": p, "g": "mirror"})).collect();
    let continuity = json!({"all": "g1", "edges": mirrored});
    refused(&mut s, json!({"edges": picks, "body": "Side", "continuity": continuity}), &["the face beside", "11.310°"]);
    let mut s = Session::default();
    let picks = mirrored_patch_loop(&mut s, [arc, arc], 20.0);
    let bodies = s.world_state().unwrap().bodies.len();
    let cases = [
        (json!([{"edge": picks[3], "g": "mirror", "plane": {"origin": [0.25, 0, 0], "normal": [1, 0, 0]}}]), "it is up to 0.250 mm off it"),
        (json!([{"edge": picks[3], "g": "mirror"}]), "is straight, so it lies in many planes"),
        (json!([{"edge": picks[3], "g": "g1", "plane": "YZ"}]), "`plane` goes with `g` mirror"),
        (json!("mirror"), "continuity"),
        (json!({"all": "mirror"}), "continuity"),
    ];
    for (continuity, want) in cases {
        refused(&mut s, json!({"edges": picks, "body": "Side", "continuity": continuity}), &[want]);
    }
    assert_eq!(s.world_state().unwrap().bodies.len(), bodies, "a refused patch left a body behind");
}

/// A planar face is a patch's mirror plane as a plane is, and the patch follows it (#40202): on the
/// box's face at x = 0 the halves meet smoothly, and with that face at x = 0.25 the edge is said to
/// lie off it, whether the box grew or the component it is in was moved.
#[test]
fn a_patch_takes_a_face_as_its_mirror_plane_and_follows_it() {
    let arc = Some([20.0 * 22.5f64.to_radians().det_sin(), 20.0 * 22.5f64.to_radians().det_cos()]);
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "reach", "expression": "5 mm"}));
    run(&mut s, "component.create", json!({"name": "Rig", "activate": true, "grounded": false}));
    run(&mut s, "solid.box", json!({"corner": [-5, 0, -30], "length": "reach", "width": 30, "height": 10, "body_name": "Stop"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    let picks = mirrored_patch_loop(&mut s, [arc, arc], 20.0);
    let continuity = json!([{"edge": picks[0], "g": "g1"}, {"edge": picks[3], "g": "mirror", "plane": {"face": [0, 15, -25]}}]);
    run(&mut s, "surface.patch", json!({"edges": picks, "body": "Side", "continuity": continuity, "body_name": "Cap", "name": "Cap"}));
    let saved = s.doc.to_json();
    let (angle, jump) = mirrored_seam(&mut s, "Cap", picks[3]);
    assert!(angle < 0.01 && jump < 0.01, "{angle}°, {jump} /mm");
    for (cmd, change) in [
        ("parameters.change", json!({"name": "reach", "expression": "5.25 mm"})),
        ("occurrence.move", json!({"occurrence": "Rig:1", "translate": [0.25, 0, 0], "space": "world"})),
    ] {
        let mut s = Session::new(solidcraft_doc::Document::from_json(&saved).unwrap());
        assert!(s.world_state().unwrap().body("Cap").is_some(), "reopened");
        run(&mut s, cmd, change);
        let id = s.doc.find_feature("Cap").unwrap().id;
        let error = s.model.results.iter().find(|r| r.id == id).and_then(|r| r.error.clone()).unwrap_or_default();
        assert!(error.contains("0.250 mm off it"), "{cmd}: {error}");
    }
}

/// In a component moved by (50, 0, 7) a plane given by coordinates is where the design shows it,
/// x = 50, as the picks are, and so is a planar face picked for it; the plane's name is the
/// component's own.
#[test]
fn a_mirror_plane_is_picked_where_a_moved_component_is_shown() {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Part", "activate": true, "grounded": false}));
    run(&mut s, "solid.box", json!({"corner": [-5, 0, -30], "length": 5, "width": 30, "height": 10, "body_name": "Stop"}));
    side_of_a_mirrored_cap(&mut s);
    middle_sketch(&mut s, 0.0);
    let middle = line(&mut s, [0.0, 20.0], [30.0, 20.0]);
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "translate": [50, 0, 7], "space": "world"}));
    run(&mut s, "component.activate", json!({"component": "Part"}));
    let d = 10.0 * 2.0f64.sqrt();
    let side = json!({"body": "Side", "edges": [[50.0 + d, 15.0, 7.0 + d]], "continuity": "g1"});
    let mut made = Vec::new();
    for (name, plane) in
        [("Shown", json!({"origin": [50, 0, 0], "normal": [1, 0, 0]})), ("Named", json!("YZ")), ("Picked", json!({"face": [50, 15, -18]}))]
    {
        let mirrored = json!({"sketch": "Middle", "curves": [middle], "continuity": "mirror", "plane": plane});
        run(&mut s, "surface.boundary", json!({"u": [side, mirrored], "body_name": name}));
        made.push(run(&mut s, "model.faces", json!({"body": name}))["faces"][0]["area"].as_f64().unwrap());
    }
    assert!(made[0] > 0.0 && made.iter().all(|a| (a - made[0]).abs() < 1e-9 * made[0]), "one cap whichever way: {made:?}");
    let mirrored = json!({"sketch": "Middle", "curves": [middle], "continuity": "mirror", "plane": {"origin": [0, 0, 0], "normal": [1, 0, 0]}});
    let e = s.execute("surface.boundary", &json!({"u": [side, mirrored]})).unwrap_err().to_string();
    assert!(e.contains("up to 50.000 mm off it"), "{e}");
}

/// A sheet 20 long and 10 tall on the XZ plane, `Body1`, and for a boundary surface over the part of
/// its top edge from `a` to `b` the parameters: level, 8 wide, and joined into the sheet (#44508).
fn on_a_top_edge(s: &mut Session, name: &str, [a, b]: [f64; 2]) -> Value {
    run(s, "sketch.create", json!({"plane": "XY", "name": name}));
    run(s, "sketch.options", json!({"sketch_3d": true}));
    let far = line3d(s, [a, 8.0, 10.0], [b, 8.0, 10.0]);
    let across = [a, b].map(|x| line3d(s, [x, 0.0, 10.0], [x, 8.0, 10.0]));
    run(s, "sketch.finish", json!({}));
    let on = |curve: &String| json!({"sketch": name, "curves": [curve]});
    let top = json!({"body": "Body1", "edges": [[0.5 * (a + b), 0, 10]]});
    json!({"u": [top, on(&far)], "v": [on(&across[0]), on(&across[1])], "operation": "join"})
}

/// The sheet of [`on_a_top_edge`].
fn upright_sheet(s: &mut Session) {
    run(s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
    let base = line(s, [0.0, 0.0], [20.0, 0.0]);
    run(s, "sketch.finish", json!({}));
    let made = run(s, "surface.extrude", json!({"sketch": "Base", "curves": [base], "distance": 10}));
    assert_eq!(first(&made["created_bodies"]), "Body1");
}

/// A joined surface goes into the sheet wherever along the edge it sits (#44508): at either end of
/// it, in its middle, near an end and all along, as a new feature and when a feature is edited to
/// it. At an end it was refused as sharing no edge. The one body has the sheet's 200 mm² and the
/// surface's 8 (b - a), and an edge with both faces beside it, b - a long, square to each other.
#[test]
fn a_joined_surface_may_sit_anywhere_along_a_longer_edge() {
    let places = [[0.0, 10.0], [10.0, 20.0], [5.0, 15.0], [0.5, 10.0], [0.0, 20.0]];
    let joined = |s: &mut Session, [a, b]: [f64; 2], how: &str| {
        let at = format!("{how}, {a} to {b}");
        assert_eq!(s.model.state().bodies.len(), 1, "{at}");
        let faces = run(s, "model.faces", json!({"body": "Body1"}));
        let mut areas: Vec<f64> = faces["faces"].as_array().into_iter().flatten().filter_map(|f| f["area"].as_f64()).collect();
        areas.sort_by(f64::total_cmp);
        let near = |i: usize, want: f64| areas.get(i).is_some_and(|x| (x - want).abs() < 1e-6);
        assert!(areas.len() == 2 && near(0, 8.0 * (b - a)) && near(1, 200.0), "{at}: {areas:?}");
        let seam = run(s, "inspect.continuity", json!({"body": "Body1", "edges": [[0.5 * (a + b), 0, 10]]}))["bodies"][0]["edges"][0].clone();
        let (length, angle) = (seam["length_mm"].as_f64(), seam["normal_angle_deg"]["value"].as_f64());
        assert!(length.is_some_and(|x| (x - (b - a)).abs() < 1e-6) && angle.is_some_and(|x| (x - 90.0).abs() < 1e-6), "{at}: {seam}");
    };
    for place in places {
        let mut s = Session::default();
        upright_sheet(&mut s);
        let p = on_a_top_edge(&mut s, "Lines", place);
        run(&mut s, "surface.boundary", p);
        joined(&mut s, place, "new");
    }
    let mut s = Session::default();
    upright_sheet(&mut s);
    let params: Vec<Value> = places.iter().enumerate().map(|(i, place)| on_a_top_edge(&mut s, &format!("Lines {i}"), *place)).collect();
    // From the place that always worked to each of the others.
    let id = run(&mut s, "surface.boundary", params[2].clone())["feature"].clone();
    for (place, p) in places.into_iter().zip(params) {
        run(&mut s, "timeline.redefine", json!({"feature": id, "command": "surface.boundary", "params": p}));
        joined(&mut s, place, "edited");
    }
}

/// A surface that crosses the sheet's edge without ending on it, or that touches the sheet at one
/// point only, shares no edge with it and is still refused (#44508).
#[test]
fn a_surface_that_shares_no_edge_is_not_joined() {
    let refused = "the surface shares no edge with the body it joins";
    let mut s = Session::default();
    upright_sheet(&mut s);
    // Level, from y = -8 to y = 8 through the sheet's top edge.
    let mut p = on_a_top_edge(&mut s, "Lines", [0.0, 20.0]);
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Wide"}));
    run(&mut s, "sketch.options", json!({"sketch_3d": true}));
    let near = line3d(&mut s, [0.0, -8.0, 10.0], [20.0, -8.0, 10.0]);
    let across = [0.0, 20.0].map(|x| line3d(&mut s, [x, -8.0, 10.0], [x, 8.0, 10.0]));
    run(&mut s, "sketch.finish", json!({}));
    let on = |curve: &String| json!({"sketch": "Wide", "curves": [curve]});
    p["u"].as_array_mut().unwrap().insert(0, on(&near));
    p["v"] = json!([on(&across[0]), on(&across[1])]);
    let e = s.execute("surface.boundary", &p).unwrap_err().to_string();
    assert!(e.contains(refused), "{e}");
    assert_eq!(s.model.state().bodies.len(), 1);

    // Its corner (20, 0, 10) alone on the sheet's own. A curve on the sheet's edge would give the
    // surface a side there, so the two are made apart and joined as the feature joins them.
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Beside"}));
    run(&mut s, "sketch.options", json!({"sketch_3d": true}));
    let sides = [[[20.0, 0.0], [30.0, 0.0]], [[20.0, 8.0], [30.0, 8.0]], [[20.0, 0.0], [20.0, 8.0]], [[30.0, 0.0], [30.0, 8.0]]]
        .map(|[[ax, ay], [bx, by]]| line3d(&mut s, [ax, ay, 10.0], [bx, by, 10.0]));
    run(&mut s, "sketch.finish", json!({}));
    let on = |curve: &String| json!({"sketch": "Beside", "curves": [curve]});
    let made = run(&mut s, "surface.boundary", json!({"u": [on(&sides[0]), on(&sides[1])], "v": [on(&sides[2]), on(&sides[3])]}));
    let state = s.model.state();
    let body = |name: &str| &state.body(name).unwrap().body;
    let e = solidcraft_kernel::boundary_join(body("Body1"), body(&first(&made["created_bodies"]))).err().map(|e| e.to_string()).unwrap_or_default();
    assert!(e.contains(refused), "{e}");
}

/// Fields of the sheet `z = k (x² + y²)` over the square of half-width 30, as STEP: one B-spline
/// surface of degree 2 × 2, cut into a 3 × 3 grid of 20 mm squares, of which `fields` (column and
/// row, 0 to 2) are the faces of one open shell. With `tilt` (degrees) the whole is turned about the
/// line `x = 10, z = 200 k`, through the corners of the middle field's side at x = 10.
#[cfg(feature = "solidcore")]
fn sheet_step(k: f64, fields: &[[usize; 2]], tilt: f64) -> String {
    let mut text = String::new();
    let mut count = 0usize;
    let mut add = |entity: String| {
        count += 1;
        text += &format!("#{count}={entity};\n");
        count
    };
    let (sin, cos) = tilt.to_radians().det_sin_cos();
    let turned = |x: f64, y: f64, z: f64| {
        let (dx, dz) = (x - 10.0, z - 200.0 * k);
        format!("CARTESIAN_POINT('',({:?},{y:?},{:?}))", 10.0 + cos * dx + sin * dz, 200.0 * k - sin * dx + cos * dz)
    };
    let at = [-30.0, -10.0, 10.0, 30.0];
    // Over the square of half-width 30, x² has the control values 900, -900, 900.
    let net: Vec<String> = [(-30.0, 900.0), (0.0, -900.0), (30.0, 900.0)]
        .iter()
        .map(|(x, xx)| {
            let row: Vec<String> =
                [(-30.0, 900.0), (0.0, -900.0), (30.0, 900.0)].iter().map(|(y, yy)| format!("#{}", add(turned(*x, *y, k * (xx + yy))))).collect();
            format!("({})", row.join(","))
        })
        .collect();
    let surface =
        add(format!("B_SPLINE_SURFACE_WITH_KNOTS('',2,2,({}),.UNSPECIFIED.,.F.,.F.,.F.,(3,3),(3,3),(0.,1.),(0.,1.),.UNSPECIFIED.)", net.join(",")));
    let mut vertices = std::collections::BTreeMap::new();
    let mut edges = std::collections::BTreeMap::new();
    let mut faces = Vec::new();
    for &[i, j] in fields {
        let corners = [[i, j], [i + 1, j], [i + 1, j + 1], [i, j + 1], [i, j]];
        let mut uses = Vec::new();
        for w in corners.windows(2) {
            let (from, to) = (w[0].min(w[1]), w[0].max(w[1]));
            for c in [from, to] {
                vertices.entry(c).or_insert_with(|| {
                    let (x, y) = (at[c[0]], at[c[1]]);
                    let p = add(turned(x, y, k * (x * x + y * y)));
                    add(format!("VERTEX_POINT('',#{p})"))
                });
            }
            let edge = *edges.entry((from, to)).or_insert_with(|| {
                // A parabola: over a side from s to t the middle control value of x² is s t.
                let ([x0, y0], [x1, y1]) = ([at[from[0]], at[from[1]]], [at[to[0]], at[to[1]]]);
                let points = [
                    turned(x0, y0, k * (x0 * x0 + y0 * y0)),
                    turned(0.5 * (x0 + x1), 0.5 * (y0 + y1), k * (x0 * x1 + y0 * y1)),
                    turned(x1, y1, k * (x1 * x1 + y1 * y1)),
                ];
                let ids: Vec<String> = points.into_iter().map(|p| format!("#{}", add(p))).collect();
                let curve = add(format!("B_SPLINE_CURVE_WITH_KNOTS('',2,({}),.UNSPECIFIED.,.F.,.F.,(3,3),(0.,1.),.UNSPECIFIED.)", ids.join(",")));
                add(format!("EDGE_CURVE('',#{},#{},#{curve},.T.)", vertices[&from], vertices[&to]))
            });
            let way = if w[0] == from { ".T." } else { ".F." };
            uses.push(format!("#{}", add(format!("ORIENTED_EDGE('',*,*,#{edge},{way})"))));
        }
        let around = add(format!("EDGE_LOOP('',({}))", uses.join(",")));
        let bound = add(format!("FACE_OUTER_BOUND('',#{around},.T.)"));
        faces.push(format!("#{}", add(format!("ADVANCED_FACE('',(#{bound}),#{surface},.T.)"))));
    }
    let shell = add(format!("OPEN_SHELL('',({}))", faces.join(",")));
    let model = add(format!("SHELL_BASED_SURFACE_MODEL('Sheet',(#{shell}))"));
    let mm = add("(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.))".into());
    let radian = add("(NAMED_UNIT(*)PLANE_ANGLE_UNIT()SI_UNIT($,.RADIAN.))".into());
    let steradian = add("(NAMED_UNIT(*)SI_UNIT($,.STERADIAN.)SOLID_ANGLE_UNIT())".into());
    let accuracy = add(format!("UNCERTAINTY_MEASURE_WITH_UNIT(LENGTH_MEASURE(1.E-06),#{mm},'distance_accuracy_value','')"));
    let context = add(format!(
        "(GEOMETRIC_REPRESENTATION_CONTEXT(3)GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT((#{accuracy}))GLOBAL_UNIT_ASSIGNED_CONTEXT((#{mm},#{radian},#{steradian}))REPRESENTATION_CONTEXT('',''))"
    ));
    add(format!("MANIFOLD_SURFACE_SHAPE_REPRESENTATION('',(#{model}),#{context})"));
    format!(
        "ISO-10303-21;\nHEADER;FILE_DESCRIPTION((''),'2;1');FILE_NAME('sheet','',(''),(''),'','','');FILE_SCHEMA(('AUTOMOTIVE_DESIGN'));ENDSEC;\nDATA;\n{text}ENDSEC;\nEND-ISO-10303-21;\n"
    )
}

/// [`sheet_step`] imported: the body's name.
#[cfg(feature = "solidcore")]
fn sheet(s: &mut Session, k: f64, fields: &[[usize; 2]], tilt: f64) -> String {
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let path = std::env::temp_dir().join(format!("solidcraft-boundary-sheet-{}-{n}.step", std::process::id()));
    std::fs::write(&path, sheet_step(k, fields, tilt)).unwrap();
    let made = run(s, "file.insert_step", json!({"path": path.to_string_lossy()}));
    let _ = std::fs::remove_file(&path);
    let name = first(&made["created_bodies"]);
    assert!(s.model.state().body(&name).is_some_and(|b| b.body.is_surface()), "{made}");
    name
}

/// The fields round the middle one, all but those in `without`.
#[cfg(feature = "solidcore")]
fn round_the_middle(without: &[[usize; 2]]) -> Vec<[usize; 2]> {
    (0..9).map(|n| [n % 3, n / 3]).filter(|f| *f != [1, 1] && !without.contains(f)).collect()
}

/// The middle field's four sides as a network on `on`'s edges (the side at x = 10 on `right`'s),
/// each with the continuity `g`.
#[cfg(feature = "solidcore")]
fn four_sides(on: &str, right: &str, z: f64, g: &str) -> Value {
    let side = |body: &str, x: f64, y: f64| json!({"body": body, "edges": [[x, y, z]], "continuity": g});
    json!({"u": [side(on, 0.0, -10.0), side(on, 0.0, 10.0)], "v": [side(on, -10.0, 0.0), side(right, 10.0, 0.0)]})
}

/// The largest value of `metric` in the edge reports `edges`.
#[cfg(feature = "solidcore")]
fn largest(edges: &[Value], metric: &str) -> f64 {
    edges.iter().map(|e| e[metric]["value"].as_f64().unwrap_or(f64::NAN)).fold(0.0, |a, b| if b.is_nan() { b } else { a.max(b) })
}

/// Curvature on all four sides (#40199): the middle field of `z = 0.01 (x² + y²)`, removed and
/// filled again, and that of a level sheet. Every side meets the field beside it with a gap within
/// 0.001 mm, an angle within 0.01° and a curvature difference within 0.0001 per mm (the
/// neighbour bends across the seam by `0.02 / 1.04^1.5 = 0.01886` per mm at its middle), all G2 at
/// `inspect.continuity`'s own tolerances. The reply says so per side, and `inspect.continuity`
/// measures the same of the four seams once the patch is joined into the sheet. Its area is the
/// field's, 405.285 mm² and 400 mm², within 0.1 %.
#[cfg(feature = "solidcore")]
#[test]
fn curvature_on_all_four_sides_fills_a_hole_smoothly() {
    for (k, area) in [(0.01, 405.285), (0.0, 400.0)] {
        let z = 100.0 * k;
        for operation in ["new", "join"] {
            let mut s = Session::default();
            let body = sheet(&mut s, k, &round_the_middle(&[]), 0.0);
            let mut p = four_sides(&body, &body, z, "g2");
            p["operation"] = json!(operation);
            let made = run(&mut s, "surface.boundary", p);
            assert_eq!(made["warning"], Value::Null, "{made}");
            let sides = made["sides"].as_array().cloned().unwrap_or_default();
            let named: Vec<&str> = sides.iter().filter_map(|x| x["curve"].as_str()).collect();
            assert_eq!(named, ["U1", "U2", "V1", "V2"], "{made}");
            let mut reports: Vec<Value> = Vec::new();
            for side in &sides {
                assert_eq!((&side["body"], &side["continuity"]), (&json!(body), &json!("g2")), "{side}");
                assert_eq!((&side["skipped"], &side["unmeasured"]), (&json!(0), &json!(0)), "{side}");
                let edges = side["edges"].as_array().cloned().unwrap_or_default();
                assert_eq!(edges.len(), 1, "{side}");
                reports.extend(edges);
            }
            if operation == "join" {
                let picks = [[0.0, -10.0, z], [0.0, 10.0, z], [-10.0, 0.0, z], [10.0, 0.0, z]];
                let seams = run(&mut s, "inspect.continuity", json!({"body": body, "edges": picks}));
                let seams = seams["bodies"][0]["edges"].as_array().cloned().unwrap_or_default();
                assert_eq!(seams.len(), 4, "{seams:?}");
                assert!(seams.iter().all(|seam| reports.contains(seam)), "{seams:?} against {reports:?}");
            } else {
                let (face, _) = areas(&mut s, &first(&made["created_bodies"]));
                assert!((face - area).abs() < 1e-3 * area, "{face} against {area}");
            }
            for report in &reports {
                assert_eq!(report["verdict"], json!("smooth"), "{k}, {operation}: {report}");
            }
            assert!(largest(&reports, "gap_mm") <= 1e-3, "{k}, {operation}: {reports:?}");
            assert!(largest(&reports, "normal_angle_deg") < 0.01, "{k}, {operation}: {reports:?}");
            assert!(largest(&reports, "curvature_jump_per_mm") < 1e-4, "{k}, {operation}: {reports:?}");
        }
    }
}

/// The four sides with one neighbour turned by 2° about the line through its side's two corners
/// (#40199): no surface is tangent to it and to the next field where they meet, and the patch is
/// refused with the corner, both edges and the angle. The bowl's normal there is
/// `(-0.2, ∓0.2, 1) / √1.08`, whose part square to the axis of the turn (y) is `√(1.04 / 1.08)`, so
/// the normals part by `2 asin(√(1.04 / 1.08) sin 1°) = 1.96°`. The bodies there stay as they are.
#[cfg(feature = "solidcore")]
#[test]
fn a_corner_without_a_common_tangent_plane_is_refused_by_name() {
    let mut s = Session::default();
    let body = sheet(&mut s, 0.01, &round_the_middle(&[[2, 1]]), 0.0);
    let turned = sheet(&mut s, 0.01, &[[2, 1]], 2.0);
    let mut p = four_sides(&body, &turned, 1.0, "g2");
    // the turned side runs through its corners, 1 mm above its middle before the turn
    let (sin, cos) = 2.0_f64.to_radians().det_sin_cos();
    p["v"][1]["edges"] = json!([[10.0 - sin, 0.0, 2.0 - cos]]);
    let before = s.model.state().bodies.len();
    let e = s.execute("surface.boundary", &p).unwrap_err().to_string();
    for part in ["U1", "V2", "1.96°", "(10, -10, 2)"] {
        assert!(e.contains(part), "`{part}` is not in: {e}");
    }
    assert_eq!(s.model.state().bodies.len(), before);
}

/// Curvature on three sides and a mirror plane on the fourth (#40199, #40202), x = 10. Over a level
/// sheet the patch is the level 20 mm square, and its report has the three sides that meet a face.
/// In the bowl `z = 0.01 (x² + y²)` the field at y < -10 has the normal `(-0.2, 0.2, 1) / √1.08` in
/// the corner (10, -10, 2), and a surface square to the plane there `(0, 0.2, 1) / √1.04`: they part
/// by `acos √(1.04 / 1.08) = 11.10°`, so the patch is refused with the corner and both curves.
#[cfg(feature = "solidcore")]
#[test]
fn curvature_both_ways_beside_a_mirror_plane_is_built_or_refused_by_name() {
    let network = |body: &str, z: f64| {
        let mut p = four_sides(body, body, z, "g2");
        p["v"][1]["continuity"] = json!("mirror");
        p["v"][1]["plane"] = json!({"origin": [10, 0, 0], "normal": [1, 0, 0]});
        p
    };
    let mut s = Session::default();
    let level = sheet(&mut s, 0.0, &round_the_middle(&[]), 0.0);
    let made = run(&mut s, "surface.boundary", network(&level, 0.0));
    assert_eq!(made["warning"], Value::Null, "{made}");
    let sides = made["sides"].as_array().cloned().unwrap_or_default();
    let named: Vec<&str> = sides.iter().filter_map(|x| x["curve"].as_str()).collect();
    assert_eq!(named, ["U1", "U2", "V1"], "{made}");
    for side in &sides {
        assert_eq!(side["edges"][0]["verdict"], json!("smooth"), "{side}");
    }
    let (face, _) = areas(&mut s, &first(&made["created_bodies"]));
    assert!((face - 400.0).abs() < 1e-3, "{face}");

    let mut s = Session::default();
    let bowl = sheet(&mut s, 0.01, &round_the_middle(&[]), 0.0);
    let e = s.execute("surface.boundary", &network(&bowl, 1.0)).unwrap_err().to_string();
    for part in ["U1", "V2", "mirror plane", "11.10°", "(10, -10, 2)"] {
        assert!(e.contains(part), "`{part}` is not in: {e}");
    }
}

/// The bowl's hole filled with Curvature on all four sides and one curve through the middle each
/// way (#40199), the bowl's own sections `z = 0.01 x²` and `z = 0.01 y²` as sketch splines (degree
/// 2, control values 1, −1, 1): the patch has both within 0.001 mm and all four sides stay G2.
#[cfg(feature = "solidcore")]
#[test]
fn curvature_on_all_four_sides_keeps_a_curve_through_the_middle_each_way() {
    let mut s = Session::default();
    let body = sheet(&mut s, 0.01, &round_the_middle(&[]), 0.0);
    let mut p = four_sides(&body, &body, 1.0, "g2");
    // the XZ plane's second axis runs down, along -z
    for (plane, key, up) in [("XZ", "u", -1), ("YZ", "v", 1)] {
        run(&mut s, "sketch.create", json!({"plane": plane, "name": format!("Middle {key}")}));
        let made = run(&mut s, "sketch.spline.control_point", json!({"points": [[-10, up], [0, -up], [10, up]]}));
        run(&mut s, "sketch.finish", json!({}));
        let curve = json!({"sketch": format!("Middle {key}"), "curves": [first(&made["created"]["curves"])]});
        p[key].as_array_mut().unwrap().insert(1, curve);
    }
    let made = run(&mut s, "surface.boundary", p);
    let sides = made["sides"].as_array().cloned().unwrap_or_default();
    let named: Vec<&str> = sides.iter().filter_map(|x| x["curve"].as_str()).collect();
    assert_eq!(named, ["U1", "U3", "V1", "V3"], "{made}");
    for side in &sides {
        assert_eq!(side["edges"][0]["verdict"], json!("smooth"), "{side}");
    }
    let name = first(&made["created_bodies"]);
    let points: Vec<Vec3> = (-20..=20)
        .flat_map(|i| {
            let t = 0.5 * f64::from(i);
            [Vec3::new(t, 0.0, 0.01 * t * t), Vec3::new(0.0, t, 0.01 * t * t)]
        })
        .collect();
    let state = s.model.state();
    let off = state.body(&name).unwrap().body.nearest_distances(&points).into_iter().fold(0.0, f64::max);
    assert!(off < 1e-3, "{off} mm off the curves");
}

/// Two flat sheets 30 tall in the XZ plane of the active component, whose open edges stand 10 apart
/// at x = 10 and x = 20, moved by `x` in the world, and the boundary surface tangent to both between
/// lines across at `z`: the reply. The lines are 10 long and the sheets run on past them.
fn between_tall_sheets(s: &mut Session, x: f64, z: [f64; 2], operation: &str) -> Value {
    run(s, "sketch.create", json!({"plane": "XY", "name": "Pair"}));
    let lines = [line(s, [0.0, 0.0], [10.0, 0.0]), line(s, [20.0, 0.0], [30.0, 0.0])];
    run(s, "sketch.finish", json!({}));
    let sheets = lines.map(|l| first(&run(s, "surface.extrude", json!({"sketch": "Pair", "curves": [l], "distance": 30}))["created_bodies"]));
    // The XZ plane's second axis runs down, along -z.
    run(s, "sketch.create", json!({"plane": "XZ", "name": "Across"}));
    let across = z.map(|z| line(s, [10.0, -z], [20.0, -z]));
    run(s, "sketch.finish", json!({}));
    let side = |body: &str, at: f64| json!({"body": body, "edges": [[x + at, 0, 15]], "continuity": "g1"});
    let v: Vec<Value> = across.iter().map(|c| json!({"sketch": "Across", "curves": [c]})).collect();
    run(s, "surface.boundary", json!({"u": [side(&sheets[0], 10.0), side(&sheets[1], 20.0)], "v": v, "operation": operation}))
}

/// Picks on edges 30 long with the surface over 20 of them, or over the 10 from 18 to 28, which are
/// not at the edges' middle (#40199 review): each side is measured along the surface, flat in one
/// plane with both sheets. Past its corners the gap was up to the distance to the nearest.
#[cfg(feature = "solidcore")]
#[test]
fn a_side_longer_than_the_surface_is_measured_between_the_corners() {
    for z in [[4.0, 24.0], [18.0, 28.0]] {
        for operation in ["new", "join"] {
            let made = between_tall_sheets(&mut Session::default(), 0.0, z, operation);
            let sides = made["sides"].as_array().cloned().unwrap_or_default();
            assert_eq!(sides.len(), 2, "{z:?}, {operation}: {made}");
            for side in &sides {
                if operation == "join" && side["curve"] == json!("U2") {
                    // The surface goes into the first sheet only: it has no seam with the second.
                    continue;
                }
                assert_eq!((&side["skipped"], &side["unmeasured"]), (&json!(0), &json!(0)), "{z:?}, {operation}: {side}");
                let edges = side["edges"].as_array().cloned().unwrap_or_default();
                assert_eq!(edges.len(), 1, "{z:?}, {operation}: {side}");
                let length = edges[0]["length_mm"].as_f64().unwrap_or(f64::NAN);
                assert!((length - (z[1] - z[0])).abs() < 1e-6, "{z:?}, {operation}: {length}");
                assert!(largest(&edges, "gap_mm") < 1e-6 && largest(&edges, "normal_angle_deg") < 1e-6, "{z:?}, {operation}: {side}");
            }
        }
    }
}

/// In a component moved 100 mm along x the places in `sides` are in the world, as the picks are and
/// as `inspect.continuity` gives them (#40199 review).
#[cfg(feature = "solidcore")]
#[test]
fn the_sides_places_are_in_the_world_in_a_moved_component() {
    let metrics = ["gap_mm", "normal_angle_deg", "curvature_jump_per_mm", "curvature_change_jump_per_mm2", "curvature_change_rate_jump_per_mm3"];
    let at = |edge: &Value, metric: &str| -> Vec<f64> { edge[metric]["at"].as_array().unwrap().iter().filter_map(Value::as_f64).collect() };
    for operation in ["new", "join"] {
        let mut s = Session::default();
        run(&mut s, "component.create", json!({"name": "Part", "activate": true, "grounded": false}));
        run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "translate": [100, 0, 0], "space": "world"}));
        run(&mut s, "component.activate", json!({"component": "Part"}));
        let made = between_tall_sheets(&mut s, 100.0, [0.0, 30.0], operation);
        let side = made["sides"][0].clone();
        let edge = side["edges"][0].clone();
        for metric in metrics {
            let p = at(&edge, metric);
            assert!((p[0] - 110.0).abs() < 1e-6 && p[1].abs() < 1e-6 && (0.0..=30.0).contains(&p[2]), "{operation}, {metric}: {p:?}");
        }
        if operation == "join" {
            let seams = run(&mut s, "inspect.continuity", json!({"body": side["body"], "edges": [[110, 0, 15]]}));
            let seam = &seams["bodies"][0]["edges"][0];
            assert_eq!(seam["length_mm"], edge["length_mm"]);
            for metric in metrics {
                // Which station has the largest value is a matter of rounding along a flat seam.
                let apart = at(&edge, metric).into_iter().zip(at(seam, metric)).take(2).map(|(a, b)| (a - b).abs()).fold(0.0, f64::max);
                assert!(apart < 1e-9, "{metric}: {edge} against {seam}");
            }
        }
    }
}

/// A joined boundary surface that is suppressed, or past the timeline marker, has no sides: the
/// body it went into is still there, and what lies along its edges is not the surface (#40199 review).
#[cfg(feature = "solidcore")]
#[test]
fn a_boundary_that_is_not_built_has_no_sides() {
    let mut s = Session::default();
    let made = between_tall_sheets(&mut s, 0.0, [0.0, 30.0], "join");
    let id = made["feature"].as_u64().unwrap();
    let sides = |s: &Session| s.model.boundary_sides(&s.doc, id).unwrap().len();
    assert_eq!(sides(&s), 2);
    run(&mut s, "timeline.suppress", json!({"feature": id, "suppressed": true}));
    assert_eq!(sides(&s), 0, "suppressed");
    run(&mut s, "timeline.suppress", json!({"feature": id, "suppressed": false}));
    assert_eq!(sides(&s), 2);
    run(&mut s, "timeline.step_back", json!({}));
    assert_eq!(sides(&s), 0, "rolled back");
}
