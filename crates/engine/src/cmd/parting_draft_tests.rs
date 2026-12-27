//! `solid.parting_draft`: one feature that drafts every wall away from a parting plane. Every
//! expected volume is integrated by hand from the cross-sections the method gives: at a height
//! `h` from the parting plane a wall is `g − h·tan(angle)` out from where it was, `g` 0 for shrink
//! and the taller side's height × tan(angle) for enlarge.
use cad_geom::det::DetMath;
use serde_json::{Value, json};

use crate::Session;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    match s.execute(id, &p) {
        Ok(v) => v,
        Err(e) => panic!("{id} {p}: {e}"),
    }
}

/// The total volume, the first body's bounding box, and the number of bodies.
fn measure(s: &mut Session) -> (f64, Vec<f64>, Vec<f64>, usize) {
    let m = run(s, "inspect.measure", json!({"summary": true}));
    let bodies = m["bodies"].as_array().expect("bodies");
    let b = &bodies[0];
    let v = |k: &str| b["bbox"][k].as_array().unwrap().iter().map(|x| x.as_f64().unwrap()).collect::<Vec<_>>();
    (m["total"]["volume_mm3"].as_f64().expect("volume"), v("min"), v("max"), bodies.len())
}

/// Each face of `body`: (name, plane normal z if planar, a point's z, area).
fn faces(s: &mut Session, body: &str) -> Vec<(String, Option<f64>, f64, f64)> {
    let r = run(s, "model.faces", json!({"body": body}));
    r["faces"]
        .as_array()
        .expect("faces")
        .iter()
        .map(|f| {
            let z = f["point"].as_array().or(f["centroid"].as_array()).and_then(|p| p.get(2)).and_then(Value::as_f64).unwrap_or(f64::NAN);
            (
                f["name"].as_str().unwrap_or("").to_string(),
                f["plane_normal"].as_array().and_then(|n| n.get(2)).and_then(Value::as_f64),
                z,
                f["area"].as_f64().unwrap_or(0.0),
            )
        })
        .collect()
}

/// Simpson's rule on [a, b]: exact for the cubics below, close for the pad's arcs.
fn integrate(f: impl Fn(f64) -> f64, a: f64, b: f64) -> f64 {
    let n = 2000;
    let h = (b - a) / n as f64;
    let mut sum = f(a) + f(b);
    for i in 1..n {
        sum += f(a + i as f64 * h) * if i % 2 == 1 { 4.0 } else { 2.0 };
    }
    sum * h / 3.0
}

fn t(deg: f64) -> f64 {
    deg.to_radians().det_tan()
}

/// A 40 × 30 box from z = `z0` to `z1`.
fn block(z0: f64, z1: f64) -> Session {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": z1 - z0, "corner": [-20, -15, z0], "body_name": "Part"}));
    s
}

/// The area of the box's section `d` out from its sides.
fn section(d: f64) -> f64 {
    (40.0 + 2.0 * d) * (30.0 + 2.0 * d)
}

fn last_feature(s: &Session) -> u64 {
    s.doc.features.last().map(|f| f.id).expect("a feature")
}

fn plane_at(z: f64) -> Value {
    json!({"origin": [0, 0, z], "normal": [0, 0, 1]})
}

/// Equal halves, both methods: shrink keeps the parting line's outline; enlarge grows it by
/// 15·tan, so the ends keep theirs.
#[test]
fn a_box_with_equal_halves_tapers_away_from_the_parting_plane() {
    let k = t(3.0);
    for (method, g) in [("shrink", 0.0), ("enlarge", 15.0 * k)] {
        let mut s = block(-15.0, 15.0);
        let before = s.doc.features.len();
        run(&mut s, "solid.parting_draft", json!({"plane": "XY", "angle": "3 deg", "method": method}));
        assert_eq!(s.doc.features.len(), before + 1, "{method}: one feature in the timeline");
        let (v, min, max, n) = measure(&mut s);
        assert_eq!(n, 1, "{method}: the sides are joined");
        let want = 2.0 * integrate(|h| section(g - h * k), 0.0, 15.0);
        assert!((v - want).abs() < 1e-3, "{method}: {v} against {want}");
        assert!((max[0] - (20.0 + g)).abs() < 1e-6 && (min[0] + 20.0 + g).abs() < 1e-6, "{method}: widest at the parting line: {min:?} {max:?}");
    }
}

/// Unequal halves (20 above the plane at z = 10, 10 below): enlarge grows both to the taller
/// side's outline, 20·tan out, so the top keeps its size, the bottom ends 10·tan oversize, and no
/// face is left in the parting plane (no step).
#[test]
fn unequal_halves_meet_on_one_outline_with_no_step() {
    let k = t(5.0);
    let mut s = block(0.0, 30.0);
    run(&mut s, "solid.parting_draft", json!({"plane": plane_at(10.0), "angle": "5 deg"}));
    let (v, _, max, n) = measure(&mut s);
    assert_eq!(n, 1);
    let g = 20.0 * k;
    let want = integrate(|h| section(g - h * k), 0.0, 20.0) + integrate(|h| section(g - h * k), 0.0, 10.0);
    assert!((v - want).abs() < 1e-3, "{v} against {want}");
    assert!((max[0] - (20.0 + g)).abs() < 1e-6, "the parting line's outline: {max:?}");
    let fs = faces(&mut s, "Part");
    assert!(!fs.iter().any(|(_, nz, z, _)| nz.is_some_and(|n| n.abs() > 0.999) && (z - 10.0).abs() < 1e-6), "no ledge: {fs:?}");
    let top = fs.iter().find(|(_, nz, z, _)| nz.is_some_and(|n| n > 0.999) && (z - 30.0).abs() < 1e-6).expect("the top");
    assert!((top.3 - 1200.0).abs() < 1e-6, "the top keeps its size: {top:?}");
}

/// The shorter side needs more growth. Both halves must still meet at one outline.
#[test]
fn each_side_tapers_at_its_own_angle_without_a_step() {
    let (a, b) = (t(3.0), t(12.0));
    for (method, g) in [("shrink", 0.0), ("enlarge", 10.0 * b)] {
        let mut s = block(-10.0, 20.0);
        run(&mut s, "solid.parting_draft", json!({"plane": "XY", "angle": 3, "angle2": "12 deg", "method": method}));
        let (v, _, max, n) = measure(&mut s);
        let want = integrate(|h| section(g - h * a), 0.0, 20.0) + integrate(|h| section(g - h * b), 0.0, 10.0);
        assert_eq!(n, 1);
        assert!((v - want).abs() < 1e-3, "{method}: {v} against {want}");
        assert!((max[0] - (20.0 + g)).abs() < 1e-6, "{method}: {max:?}");
        let fs = faces(&mut s, "Part");
        assert_eq!(fs.len(), 10, "eight walls and two ends, no ledge: {fs:?}");
        for (z, area) in [(20.0, section(g - 20.0 * a)), (-10.0, section(g - 10.0 * b))] {
            assert!(fs.iter().any(|(_, _, at, size)| (at - z).abs() < 1e-6 && (size - area).abs() < 1e-6), "{z}: {fs:?}");
        }
    }
}

#[test]
fn the_opposite_angle_tracks_its_parameter_and_the_saved_plane_normal() {
    let mut s = block(-10.0, 20.0);
    run(&mut s, "parameters.add", json!({"name": "back", "expression": "7 deg"}));
    let plane = json!({"origin": [0, 0, 0], "normal": [0, 0, -1]});
    run(&mut s, "solid.parting_draft", json!({"plane": plane, "angle": 3, "angle2": "back", "method": "shrink", "split": true}));
    let saved = serde_json::to_value(&s.doc.features.last().unwrap().kind).unwrap();
    assert_eq!(saved["angle2"], "back");
    let back: solidcraft_doc::FeatureKind = serde_json::from_value(saved.clone()).unwrap();
    assert_eq!(serde_json::to_value(back).unwrap(), saved);
    run(&mut s, "parameters.rename", json!({"name": "back", "new_name": "tilt"}));
    run(&mut s, "parameters.change", json!({"name": "tilt", "expression": "12 deg"}));
    assert_eq!(measure(&mut s).3, 2);
    for (body, h, angle) in [("Part (pos)", -10.0_f64, 3.0), ("Part (neg)", 20.0, 12.0)] {
        let fs = faces(&mut s, body);
        let area = section(-h.abs() * t(angle));
        assert!(fs.iter().any(|(_, _, z, a)| (z - h).abs() < 1e-6 && (a - area).abs() < 1e-6), "{body}: {fs:?}");
    }
}

#[test]
fn a_flat_back_on_the_negative_side_uses_the_second_angle() {
    let mut s = block(-10.0, 0.0);
    for angle in [json!(0), json!(45), json!("5 mm"), json!(true)] {
        let p = json!({"plane": "XY", "angle": 3, "angle2": angle});
        let e = s.execute("solid.parting_draft", &p).expect_err("refused").to_string();
        assert!(e.contains("angle2"), "{p}: {e}");
    }
    run(&mut s, "solid.parting_draft", json!({"plane": "XY", "angle": 3, "angle2": 12}));
    let (v, ..) = measure(&mut s);
    let want = integrate(|h| section(h * t(12.0)), 0.0, 10.0);
    assert!((v - want).abs() < 1e-3, "{v} against {want}");
}

/// Enlarge with a lower wall kept, under an upper side narrower than the lower in X (as wide in
/// Y): the lower top shows as two strips in the parting plane, both looking up. The upper walls
/// grow out past the kept wall, so on that side the upper would overhang it, a ledge looking down
/// over the gap in place of the strip: as many faces in the plane as before, but one looking a
/// way none did. Refused, and nothing changes.
#[test]
fn a_kept_wall_the_other_side_grows_past_is_refused_as_a_step() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [0, 0, 0], "body_name": "Part"}));
    run(&mut s, "solid.box", json!({"length": 8, "width": 10, "height": 10, "corner": [1, 0, 10], "operation": "join", "targets": ["Part"]}));
    let (before, ..) = measure(&mut s);
    let features = s.doc.features.len();
    let p = json!({"plane": plane_at(10.0), "angle": 10, "method": "enlarge", "exclude": [[0, 5, 5]]});
    match s.execute("solid.parting_draft", &p) {
        Err(e) => {
            let e = e.to_string();
            // The 12-22 wording review (#32671) reworded this; it read "the two sides don't meet on the same outline at the parting line: …"
            assert!(e.contains("Enlarge leaves a step at the parting line. Try Shrink."), "{e}");
            assert_eq!(s.doc.features.len(), features, "nothing was added");
            assert_eq!(measure(&mut s).0, before);
        }
        // built only with no face in the plane looking down
        Ok(_) => {
            let fs = faces(&mut s, "Part");
            assert!(!fs.iter().any(|(_, nz, z, _)| nz.is_some_and(|n| n < -0.999) && (z - 10.0).abs() < 1e-6), "a ledge looking down: {fs:?}");
        }
    }
}

/// A flat-back pattern: the plane lies on the bottom face; everything is drafted up from it, with
/// no split, and the walls keep their names.
#[test]
fn a_plane_on_a_face_drafts_the_whole_body_away_from_it() {
    let k = t(3.0);
    let mut s = block(0.0, 20.0);
    let names: Vec<String> = faces(&mut s, "Part").into_iter().map(|f| f.0).collect();
    run(&mut s, "solid.parting_draft", json!({"plane": "XY", "angle": 3, "method": "shrink"}));
    let (v, _, _, n) = measure(&mut s);
    assert_eq!(n, 1);
    let want = integrate(|h| section(-h * k), 0.0, 20.0);
    assert!((v - want).abs() < 1e-3, "{v} against {want}");
    let after: Vec<String> = faces(&mut s, "Part").into_iter().map(|f| f.0).collect();
    assert_eq!(after.len(), names.len(), "nothing is cut: {after:?}");
    for name in &names {
        assert!(after.contains(name), "`{name}` keeps its name: {after:?}");
    }
}

#[test]
fn a_plane_that_misses_the_body_is_refused() {
    let mut s = block(0.0, 20.0);
    let features = s.doc.features.len();
    let e = s.execute("solid.parting_draft", &json!({"plane": plane_at(-5.0), "angle": 3})).expect_err("refused").to_string();
    assert!(e.contains("doesn't reach the body"), "{e}");
    assert_eq!(s.doc.features.len(), features, "nothing was added");
}

/// Shrink at a steep angle on a tall, narrow box: the 30 mm walls would narrow by
/// 100 × tan(44°) ≈ 97 mm per side, past each other, so the kernel refuses. The refusal says what
/// to change, not the kernel's internal checks, and nothing changes.
#[test]
fn a_shrink_angle_too_steep_for_the_body_says_what_to_change() {
    let mut s = block(-100.0, 100.0);
    let (before, ..) = measure(&mut s);
    let features = s.doc.features.len();
    let e = s.execute("solid.parting_draft", &json!({"plane": "XY", "angle": 44, "method": "shrink"})).expect_err("refused").to_string();
    assert!(e.contains("with Shrink") && e.contains("narrows to nothing") && e.contains("smaller angle") && !e.contains("local operation"), "{e}");
    assert_eq!(s.doc.features.len(), features, "nothing was added");
    assert_eq!(measure(&mut s).0, before);
}

/// An obround pad across the plane, its round ends' axes in it: the ends have natural draft and
/// are left alone; the flat sides (y = ±4) are drafted. A section `z` from the plane is the
/// obround's width there, 18 + 2√(36 − z²), times the sides' distance apart.
#[test]
fn a_round_whose_axis_lies_in_the_parting_plane_is_left_alone() {
    let k = t(3.0);
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 18, "width": 8, "height": 12, "center": [0, 0, 0], "body_name": "Part"}));
    for x in [9, -9] {
        run(&mut s, "solid.cylinder", json!({"radius": 6, "height": 8, "base": [x, -4, 0], "axis": "Y", "operation": "join", "targets": ["Part"]}));
    }
    run(&mut s, "solid.parting_draft", json!({"plane": "XY", "angle": 3, "method": "shrink"}));
    let (v, min, max, _) = measure(&mut s);
    let want = 2.0 * integrate(|z| (18.0 + 2.0 * (36.0 - z * z).max(0.0).sqrt()) * (8.0 - 2.0 * z * k), 0.0, 6.0);
    assert!((v - want).abs() < 1e-2, "{v} against {want}");
    assert!((max[0] - 15.0).abs() < 1e-6 && (min[0] + 15.0).abs() < 1e-6, "the round ends are where they were");
}

/// Rounds on the vertical edges run along the pull: they are walls, and become cones. A section
/// is the rounded rectangle offset by d, its corners' radius 5 + d.
#[test]
fn rounds_along_the_pull_are_drafted_with_the_walls() {
    let k = t(3.0);
    let mut s = block(-15.0, 15.0);
    run(&mut s, "solid.fillet", json!({"edges": [[20, 15, 0], [-20, 15, 0], [20, -15, 0], [-20, -15, 0]], "radius": 5}));
    run(&mut s, "solid.parting_draft", json!({"plane": "XY", "angle": 3}));
    let (v, ..) = measure(&mut s);
    let a = |d: f64| section(d) - (4.0 - std::f64::consts::PI) * (5.0 + d).det_powi(2);
    let want = 2.0 * integrate(|h| a((15.0 - h) * k), 0.0, 15.0);
    assert!((v - want).abs() < 1e-3, "{v} against {want}");
}

/// The cut a round of radius `r` makes in a convex edge between a flat face at height `top` and a
/// wall below it leaning in by `theta` toward that face (the corner's inside angle π/2 + θ), in
/// the section square to the edge (`u` out from the wall, `z` up): its area, its first moment
/// about z = 0, and its width out from the wall at height `z` (0 outside it).
///
/// From the corner C = (0, top), the flat face runs along (−1, 0) and the wall down along
/// (sin θ, −cos θ); the round touches each at r·cot(α/2) from C, its center on the bisector at
/// r / sin(α/2). The cut is the kite C, T1, O, T2 less the circle's sector between T1 and T2,
/// of half-angle β = (π − α)/2, whose centroid lies 2r·sin β / 3β from O toward C.
fn edge_round_cut(r: f64, theta: f64, top: f64) -> (f64, f64, impl Fn(f64) -> f64) {
    use std::f64::consts::PI;
    let alpha = PI / 2.0 + theta;
    let half = alpha / 2.0;
    let tangent = r * half.det_cos() / half.det_sin();
    let (sin, cos) = (theta.det_sin(), theta.det_cos());
    let (t1, t2) = ((-tangent, top), (sin * tangent, top - cos * tangent));
    let (bx, bz) = (sin - 1.0, -cos);
    let n = (bx * bx + bz * bz).sqrt();
    let (bx, bz) = (bx / n, bz / n);
    let o = (bx * r / half.det_sin(), top + bz * r / half.det_sin());
    let beta = (PI - alpha) / 2.0;
    let area = r * tangent - r * r * beta;
    let sector_z = o.1 - bz * 2.0 * r * beta.det_sin() / (3.0 * beta);
    let moment = 0.5 * r * tangent * (top + t1.1 + o.1) / 3.0 + 0.5 * r * tangent * (top + o.1 + t2.1) / 3.0 - r * r * beta * sector_z;
    let width = move |z: f64| {
        if z < t2.1 || z > top {
            return 0.0;
        }
        let wall = (top - z) * sin / cos;
        let arc = o.0 + (r * r - (z - o.1).det_powi(2)).max(0.0).sqrt();
        (wall - arc).max(0.0)
    };
    (area, moment, width)
}

/// A round along a top edge runs across the pull, between a drafted wall and the top: the
/// kernel's draft takes it off, drafts the wall and puts it back at its radius against it, and
/// the reply lists it as followed. Each side is the box's sections less, on the top, the round's
/// cut ([`edge_round_cut`], in the section square to the edge at x = 20) along the edge's length
/// at each height, 2·(15 + g − z·tan) between the drafted ends.
///
/// Test change (C52): this test was `a_round_across_the_pull_is_refused_by_name_and_nothing_changes`;
/// that round was refused before the kernel's draft could follow it, and now it builds.
#[test]
fn a_round_across_the_pull_follows_its_drafted_wall_at_its_radius() {
    let k = t(3.0);
    for (method, g) in [("shrink", 0.0), ("enlarge", 15.0 * k)] {
        let mut s = block(-15.0, 15.0);
        run(&mut s, "solid.fillet", json!({"edges": [[20, 0, 15]], "radius": 3}));
        let r = run(&mut s, "solid.parting_draft", json!({"plane": "XY", "angle": 3, "method": method}));
        let followed = r["faces"]["followed"].as_array().map(Vec::len);
        assert_eq!(followed, Some(1), "{method}: {r}");
        let (v, ..) = measure(&mut s);
        let (area, moment, _) = edge_round_cut(3.0, 3f64.to_radians(), 15.0);
        let want = 2.0 * integrate(|h| section(g - h * k), 0.0, 15.0) - (2.0 * (15.0 + g) * area - 2.0 * k * moment);
        assert!((v - want).abs() < 1e-3, "{method}: {v} against {want}");
        assert!(cylinder_radii(&mut s, "Part").iter().any(|r| (r - 3.0).abs() < 1e-9), "{method}: the round keeps its radius");
    }
}

/// Rounds on the box's vertical edges, parted on YZ, run across the pull: each between a drafted
/// side (y = ±15) and an end (x = ±20) the draft leaves as it is. They follow the sides at their
/// radius: each side is the sections (30 + 2d)(20 + 2d) along x, less the four rounds' cuts
/// along their length, 2·(10 + g − x·tan) between the drafted top and bottom.
#[test]
fn rounds_on_vertical_edges_across_the_pull_follow_the_drafted_sides() {
    let k = t(3.0);
    for (method, g) in [("shrink", 0.0), ("enlarge", 20.0 * k)] {
        let mut s = block(-10.0, 10.0);
        run(&mut s, "solid.fillet", json!({"edges": [[20, 15, 0], [-20, 15, 0], [20, -15, 0], [-20, -15, 0]], "radius": 5}));
        let r = run(&mut s, "solid.parting_draft", json!({"plane": "YZ", "angle": "3 deg", "method": method}));
        assert_eq!(r["faces"]["followed"].as_array().map(Vec::len), Some(4), "{method}: {r}");
        let (v, ..) = measure(&mut s);
        let d = |h: f64| g - h * k;
        let (area, moment, _) = edge_round_cut(5.0, 3f64.to_radians(), 20.0);
        let want = 2.0 * integrate(|h| (30.0 + 2.0 * d(h)) * (20.0 + 2.0 * d(h)), 0.0, 20.0) - 4.0 * (2.0 * (10.0 + g) * area - 2.0 * k * moment);
        assert!((v - want).abs() < 1e-3, "{method}: {v} against {want}");
        assert_eq!(cylinder_radii(&mut s, "Part").iter().filter(|r| (*r - 5.0).abs() < 1e-9).count(), 4, "{method}: the rounds keep their radius");
    }
}

/// A loop of rounds round the top with sharp vertical corners (mitred where they meet): each
/// follows its drafted wall at its radius. The top side loses each round's cut along its edge
/// (2·(20 + g − z·tan) and 2·(15 + g − z·tan) between the drafted ends), and two neighbours' cuts
/// overlap at each corner in a square as wide as either cut at that height ([`edge_round_cut`]'s
/// width), counted once.
#[test]
fn a_top_loop_of_rounds_with_sharp_corners_follows_the_drafted_walls() {
    let k = t(3.0);
    for (method, g) in [("shrink", 0.0), ("enlarge", 10.0 * k)] {
        let mut s = block(-10.0, 10.0);
        run(&mut s, "solid.fillet", json!({"edges": [[0, 15, 10], [0, -15, 10], [20, 0, 10], [-20, 0, 10]], "radius": 3}));
        let r = run(&mut s, "solid.parting_draft", json!({"plane": "XY", "angle": "3 deg", "method": method}));
        assert_eq!(r["faces"]["followed"].as_array().map(Vec::len), Some(4), "{method}: {r}");
        let (v, ..) = measure(&mut s);
        let (area, moment, width) = edge_round_cut(3.0, 3f64.to_radians(), 10.0);
        let along = |half: f64| 2.0 * (2.0 * (half + g) * area - 2.0 * k * moment);
        // ∫ width² dz over the round's height, with z = 10 − u² (smooth where the arc meets the top)
        let corners = 4.0 * integrate(|u| 2.0 * u * width(10.0 - u * u).det_powi(2), 0.0, 3f64.sqrt());
        let want = 2.0 * integrate(|h| section(g - h * k), 0.0, 10.0) - along(20.0) - along(15.0) + corners;
        assert!((v - want).abs() < 1e-3, "{method}: {v} against {want}");
        assert_eq!(cylinder_radii(&mut s, "Part").iter().filter(|r| (*r - 3.0).abs() < 1e-9).count(), 4, "{method}: the rounds keep their radius");
    }
}

/// Two concave root rounds where a full-length rib meets its plate, parted through the plate:
/// read as inside rounds across the pull, they follow the rib's drafted walls at their radius.
/// The plate's sides (60 × 40) and the rib's (10 × 40, its ends flush with the plate's) are
/// drafted from z = −5; each round adds the cut of a round between the plate's top and a wall
/// leaning in going up, the convex cut mirrored about z = 0, along 2·(20 + g − (z + 5)·tan).
#[test]
fn root_rounds_on_a_rib_follow_its_drafted_walls() {
    let k = t(3.0);
    for (method, g) in [("shrink", 0.0), ("enlarge", 15.0 * k)] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 60, "width": 40, "height": 10, "center": [0, 0, -5], "body_name": "Part"}));
        run(&mut s, "solid.box", json!({"length": 10, "width": 40, "height": 10, "center": [0, 0, 5], "operation": "join", "targets": ["Part"]}));
        run(&mut s, "solid.fillet", json!({"edges": [[5, 0, 0], [-5, 0, 0]], "radius": 2}));
        let r = run(&mut s, "solid.parting_draft", json!({"plane": plane_at(-5.0), "angle": "3 deg", "method": method}));
        assert_eq!(r["faces"]["followed"].as_array().map(Vec::len), Some(2), "{method}: {r}");
        let (v, ..) = measure(&mut s);
        let d = |h: f64| g - h * k;
        let plate = |h: f64| (60.0 + 2.0 * d(h)) * (40.0 + 2.0 * d(h));
        let rib = |h: f64| (10.0 + 2.0 * d(h)) * (40.0 + 2.0 * d(h));
        let (area, moment, _) = edge_round_cut(2.0, 3f64.to_radians(), 0.0);
        // mirrored about z = 0: the same area, its moment negated
        let added = 2.0 * (2.0 * (20.0 + g - 5.0 * k) * area + 2.0 * k * moment);
        let want = 2.0 * integrate(plate, 0.0, 5.0) + integrate(rib, 5.0, 15.0) + added;
        assert!((v - want).abs() < 1e-3, "{method}: {v} against {want}");
        assert_eq!(cylinder_radii(&mut s, "Part").iter().filter(|r| (*r - 2.0).abs() < 1e-9).count(), 2, "{method}: the rounds keep their radius");
    }
}

/// The torus radii of `body`'s faces: (major, minor).
fn torus_radii(s: &mut Session, body: &str) -> Vec<(f64, f64)> {
    let r = run(s, "model.faces", json!({"body": body}));
    r["faces"].as_array().expect("faces").iter().filter_map(|f| Some((f["torus"]["major"].as_f64()?, f["torus"]["minor"].as_f64()?))).collect()
}

/// Rounds that are tori follow too: a boss's top round on a plate parted through the plate, and
/// the root rounds either side of a flange on a pipe parted through the flange (the pull along
/// the pipe). Each is listed as followed and comes back as a torus of its own minor radius.
#[test]
fn torus_rounds_follow_their_drafted_walls() {
    for method in ["shrink", "enlarge"] {
        let mut boss = Session::default();
        run(&mut boss, "solid.box", json!({"length": 60, "width": 60, "height": 10, "center": [0, 0, -5], "body_name": "Part"}));
        run(
            &mut boss,
            "solid.cylinder",
            json!({"radius": 15, "height": 10, "base": [0, 0, 0], "axis": "Z", "operation": "join", "targets": ["Part"]}),
        );
        run(&mut boss, "solid.fillet", json!({"edges": [[15, 0, 10]], "radius": 2}));
        let mut flange = Session::default();
        run(&mut flange, "solid.cylinder", json!({"radius": 10, "height": 40, "base": [-20, 0, 0], "axis": "X", "body_name": "Part"}));
        run(
            &mut flange,
            "solid.cylinder",
            json!({"radius": 15, "height": 4, "base": [-2, 0, 0], "axis": "X", "operation": "join", "targets": ["Part"]}),
        );
        run(&mut flange, "solid.fillet", json!({"edges": [[2, 0, 10], [-2, 0, 10]], "radius": 2}));
        for (what, mut s, plane, rounds) in [("boss", boss, plane_at(-5.0), 1), ("flange", flange, json!("YZ"), 2)] {
            let r = run(&mut s, "solid.parting_draft", json!({"plane": plane, "angle": "3 deg", "method": method}));
            assert_eq!(r["faces"]["followed"].as_array().map(Vec::len), Some(rounds), "{what}, {method}: {r}");
            let tori = torus_radii(&mut s, "Part");
            assert!(tori.len() >= rounds && tori.iter().all(|(_, minor)| (minor - 2.0).abs() < 1e-9), "{what}, {method}: {tori:?}");
        }
    }
}

/// A top round run round corners rounded first meets them only tangentially (a chain through
/// tori), so it's left to the kernel's draft. On this kernel the draft can't put the chain back
/// (the rounds' follow takes off one round at a time), so the chain is listed after it as rounds
/// that can't follow, with the Fillet to move the draft before, and nothing changes.
///
/// Test change (meeting rounds read by tangency): this test was
/// `rounds_that_meet_other_rounds_are_still_refused`, where the chain was refused before the
/// draft for meeting other rounds. It's now sent to the kernel's draft and listed after its
/// refusal. Its old assertions, kept below, still hold after the kernel's refusal:
/// `assert_eq!(group.move_before, vec!["TopRound".to_string()], ...)`, nothing added, and the
/// volume unchanged.
#[test]
fn a_tangent_chain_of_rounds_goes_to_the_kernel_s_draft() {
    let mut s = block(-10.0, 10.0);
    run(&mut s, "solid.fillet", json!({"edges": [[20, 15, 0], [-20, 15, 0], [20, -15, 0], [-20, -15, 0]], "radius": 5, "name": "Corners"}));
    run(&mut s, "solid.fillet", json!({"edges": [[0, 15, 10]], "radius": 2, "name": "TopRound"}));
    let (before, ..) = measure(&mut s);
    let features = s.doc.features.len();
    let e = s.execute("solid.parting_draft", &json!({"plane": "XY", "angle": "3 deg"})).expect_err("refused after the draft");
    let group = group_of(&e, solidcraft_doc::RefusedWhy::TooLittle);
    assert_eq!(group.move_before, vec!["TopRound".to_string()], "{group:?}");
    assert_eq!(s.doc.features.len(), features, "nothing was added");
    assert_eq!(measure(&mut s).0, before);
}

/// The same tangent chain and, on the same side, a post with a top round of its own: both go to
/// the kernel's draft, so after its refusal every round sent on the side is listed, the post's
/// round too.
///
/// Test change (meeting rounds read by tangency): this test was
/// `only_the_rounds_that_meet_other_rounds_are_listed`, which asserted the chain was refused
/// before the draft, so only TopRound was listed:
/// `assert!(!group.faces.is_empty() && group.faces.iter().all(|f| f.feature.as_deref() == Some("TopRound")), ...)`.
/// The chain now meets its rounds only tangentially and goes to the kernel's draft. A round
/// refused before the draft for meeting a freeform corner patch is listed alone as before; that
/// is tested on the facts in solidcraft-doc (`a_round_beside_a_corner_patch_is_refused_as_before_and_twins_sort_alike`).
#[test]
fn a_tangent_chain_is_listed_after_the_kernel_s_draft_with_the_side_s_other_rounds() {
    let mut s = block(-10.0, 10.0);
    // the post first, so no feature that shapes the body comes after the Fillets
    run(
        &mut s,
        "solid.cylinder",
        json!({"radius": 4, "height": 5, "base": [-8, 0, 10], "axis": "Z", "operation": "join", "targets": ["Part"], "name": "Post"}),
    );
    run(&mut s, "solid.fillet", json!({"edges": [[20, 15, 0], [20, -15, 0]], "radius": 5, "name": "Corners"}));
    run(&mut s, "solid.fillet", json!({"edges": [[0, 15, 10]], "radius": 2, "name": "TopRound"}));
    run(&mut s, "solid.fillet", json!({"edges": [[-4, 0, 15]], "radius": 1, "name": "PostRound"}));
    let e = s.execute("solid.parting_draft", &json!({"plane": "XY", "angle": "3 deg"})).expect_err("refused after the draft");
    let group = group_of(&e, solidcraft_doc::RefusedWhy::TooLittle);
    let from = |name: &str| group.faces.iter().any(|f| f.feature.as_deref() == Some(name));
    assert!(from("TopRound") && from("PostRound"), "{group:?}");
    assert!(group.move_before.contains(&"TopRound".to_string()), "{group:?}");
}

/// A box's top edges and vertical corners rounded in one Fillet (R2) meet in ball corners
/// (spheres): the rounds meet each other and the corners only tangentially, so the corners go
/// to the kernel's draft with their rounds instead of being refused before it as faces whose
/// draft can't be checked. Where the draft builds, the corners and top rounds are listed as
/// followed; where it can't put them back, they're listed after it as rounds that can't follow,
/// the corners among them, and nothing changes.
#[test]
fn ball_corners_go_to_the_kernel_s_draft_with_their_rounds() {
    use solidcraft_doc::{RefusedKind, RefusedWhy};
    for method in ["enlarge", "shrink"] {
        let mut s = block(-10.0, 10.0);
        run(
            &mut s,
            "solid.fillet",
            json!({"edges": [[0, 15, 10], [0, -15, 10], [20, 0, 10], [-20, 0, 10], [20, 15, 0], [-20, 15, 0], [20, -15, 0], [-20, -15, 0]], "radius": 2, "name": "All"}),
        );
        let (before, ..) = measure(&mut s);
        match s.execute("solid.parting_draft", &json!({"plane": "XY", "angle": "3 deg", "method": method})) {
            Ok(r) => {
                assert_eq!(r["faces"]["followed"].as_array().map(Vec::len), Some(8), "{method}: {r}");
                // one closed body, grown by Enlarge (its walls lean out from the plane) and
                // shrunk by Shrink
                let m = run(&mut s, "inspect.measure", json!({"summary": true}));
                assert_eq!(m["bodies"][0]["closed"].as_bool(), Some(true), "{method}: {m}");
                let (after, .., bodies) = measure(&mut s);
                assert_eq!(bodies, 1, "{method}");
                assert!(if method == "enlarge" { after > before } else { after < before }, "{method}: {after} against {before}");
            }
            Err(e) => {
                let refused = e.refused_faces().unwrap_or_else(|| panic!("{method}: no faces listed: {e}"));
                assert!(refused.groups.iter().all(|g| g.why != RefusedWhy::Unproved), "{method}: {refused:?}");
                let rounds = group_of(&e, RefusedWhy::TooLittle);
                assert_eq!(rounds.faces.iter().filter(|f| f.kind == RefusedKind::CornerRound).count(), 4, "{method}: {rounds:?}");
                assert_eq!(rounds.move_before, vec!["All".to_string()], "{method}: {rounds:?}");
                assert_eq!(measure(&mut s).0, before, "{method}");
            }
        }
    }
}

/// A block with a shallow spherical dish in its top (R10, 2 deep), parted on its bottom face,
/// builds as before: the dish already has the draft and keeps its shape, and the sides are
/// drafted, so the volume is the drafted block's less the dish's cap.
#[test]
fn a_spherical_dish_that_has_the_draft_keeps_its_shape() {
    let k = t(3.0);
    let mut s = block(0.0, 20.0);
    run(&mut s, "solid.sphere", json!({"radius": 10, "center": [0, 0, 28], "operation": "cut", "targets": ["Part"]}));
    let r = run(&mut s, "solid.parting_draft", json!({"plane": "XY", "angle": 3, "method": "shrink"}));
    let (v, _, _, n) = measure(&mut s);
    assert_eq!(n, 1, "{r}");
    let cap = std::f64::consts::PI * 2.0 * 2.0 * (3.0 * 10.0 - 2.0) / 3.0;
    let want = integrate(|h| section(-h * k), 0.0, 20.0) - cap;
    assert!((v - want).abs() < 1e-3, "{v} against {want}: {r}");
}

/// The Ell plate of the hole-group test with its wall left to the draft: the inside round drawn
/// as an arc in the profile goes to the kernel's draft now, so the hole group lists only the
/// hole drawn as a whole circle. Without that hole, the draft runs and puts the drawn arc back
/// against the drafted wall: the arc is listed as followed.
#[test]
fn a_profile_arc_beside_a_drafted_wall_goes_to_the_kernel_s_draft() {
    use solidcraft_doc::{RefusedKind, RefusedWhy};
    for hole in [true, false] {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Ell"}));
        run(&mut s, "sketch.line", json!({"points": [[-5, 5], [20, 5], [20, 0], [-20, 0], [-20, 20], [-10, 20], [-10, 10]]}));
        run(&mut s, "sketch.arc.center_point", json!({"center": [-5, 10], "start": [-10, 10], "end": [-5, 5]}));
        if hole {
            run(&mut s, "sketch.circle.center", json!({"center": [-15, 14], "radius": 2}));
        }
        run(&mut s, "sketch.finish", json!({}));
        run(
            &mut s,
            "solid.extrude",
            json!({"profiles": [{"point": [10, 2]}], "distance": 30, "direction": "symmetric", "name": "Plate", "operation": "new"}),
        );
        let r = s.execute("solid.parting_draft", &json!({"plane": "XY", "angle": 1}));
        if hole {
            let e = r.expect_err("refused");
            let group = group_of(&e, RefusedWhy::HoleAcross);
            assert!(!group.faces.is_empty() && group.faces.iter().all(|f| f.kind == RefusedKind::HoleWall), "{group:?}");
        } else {
            let r = r.unwrap_or_else(|e| panic!("refused: {e}"));
            assert_eq!(r["faces"]["followed"].as_array().map(Vec::len), Some(1), "{r}");
        }
    }
}

/// Rounds let through to the kernel's draft that it can't put back (a top loop with two rounds
/// along the pull and two across it, parted on YZ): listed after the draft as rounds that can't
/// follow, with the Fillet to move the draft before, not as a cause of the walls' own (no "Try
/// Shrink"), and nothing changes.
#[test]
fn rounds_the_kernel_s_draft_can_t_put_back_are_listed_after_it() {
    for method in ["shrink", "enlarge"] {
        let mut s = block(-10.0, 10.0);
        run(&mut s, "solid.fillet", json!({"edges": [[0, 15, 10], [0, -15, 10], [20, 0, 10], [-20, 0, 10]], "radius": 3, "name": "Round"}));
        let (before, ..) = measure(&mut s);
        let features = s.doc.features.len();
        let e = s.execute("solid.parting_draft", &json!({"plane": "YZ", "angle": "3 deg", "method": method})).expect_err("refused");
        let group = group_of(&e, solidcraft_doc::RefusedWhy::TooLittle);
        assert!(!group.faces.is_empty() && group.faces.iter().all(|f| f.feature.as_deref() == Some("Round")), "{method}: {group:?}");
        assert_eq!(group.move_before, vec!["Round".to_string()], "{method}: {group:?}");
        assert!(!e.to_string().contains("Try Shrink"), "{method}: {e}");
        assert_eq!(s.doc.features.len(), features, "{method}: nothing was added");
        assert_eq!(measure(&mut s).0, before, "{method}");
    }
}

/// Pieces of walls the plane cuts are tagged by side; with Split, each side is a body of its own,
/// named as asked, its parting face `F<n>:parting`, and its walls tagged as when joined.
#[test]
fn split_keeps_the_sides_as_named_bodies_with_the_same_face_names() {
    let mut joined = block(-15.0, 15.0);
    run(&mut joined, "solid.parting_draft", json!({"plane": "XY", "angle": 3}));
    let id = last_feature(&joined);
    let joined_names: Vec<String> = faces(&mut joined, "Part").into_iter().map(|f| f.0).collect();
    let (pos, neg) = (format!("#[F{id}:split:pos]"), format!("#[F{id}:split:neg]"));
    assert_eq!(joined_names.iter().filter(|n| n.contains(&pos)).count(), 4, "each wall's upper piece: {joined_names:?}");
    assert_eq!(joined_names.iter().filter(|n| n.contains(&neg)).count(), 4, "each wall's lower piece: {joined_names:?}");
    let (joined_volume, ..) = measure(&mut joined);

    for names in [json!(null), json!(["Cope", "Drag"])] {
        let mut s = block(-15.0, 15.0);
        let mut p = json!({"plane": "XY", "angle": 3, "split": true});
        if !names.is_null() {
            p["body_names"] = names.clone();
        }
        run(&mut s, "solid.parting_draft", p);
        let (up, down) = if names.is_null() { ("Part (pos)", "Part (neg)") } else { ("Cope", "Drag") };
        let (v, _, _, n) = measure(&mut s);
        assert_eq!(n, 2, "{names}: two bodies");
        assert!((v - joined_volume).abs() < 1e-3, "{names}: the sides add up to the joined part: {v} against {joined_volume}");
        let split_id = last_feature(&s);
        for (body, tag) in [(up, "pos"), (down, "neg")] {
            let fs: Vec<String> = faces(&mut s, body).into_iter().map(|f| f.0).collect();
            assert!(fs.contains(&format!("F{split_id}:parting")), "{body}: its parting face: {fs:?}");
            let tagged: Vec<&String> = fs.iter().filter(|n| n.contains(&format!("#[F{split_id}:split:{tag}]"))).collect();
            assert_eq!(tagged.len(), 4, "{body}: its walls tagged {tag}: {fs:?}");
            for name in tagged {
                let joined_form = name.replace(&format!("F{split_id}:"), &format!("F{id}:"));
                assert!(joined_names.contains(&joined_form), "{body}: `{name}` is named as when joined: {joined_names:?}");
            }
        }
    }
}

/// With Split, the sides keep their names through a rebuild: each build leaves the names of the
/// bodies it made on the feature, side by side, and the next one reads them back in that order.
#[test]
fn split_bodies_keep_their_names_after_an_upstream_edit() {
    for (names, up, down) in [(json!(null), "Part (pos)", "Part (neg)"), (json!(["Cope", "Drag"]), "Cope", "Drag")] {
        let mut s = Session::default();
        run(&mut s, "parameters.add", json!({"name": "H", "expression": "30 mm"}));
        run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": "H", "corner": [-20, -15, -10], "body_name": "Part"}));
        let mut p = json!({"plane": "XY", "angle": 3, "split": true});
        if !names.is_null() {
            p["body_names"] = names.clone();
        }
        run(&mut s, "solid.parting_draft", p);
        for height in ["50 mm", "40 mm"] {
            run(&mut s, "parameters.change", json!({"name": "H", "expression": height}));
            let st = s.model.state();
            let mut bodies: Vec<&str> = st.bodies.iter().map(|b| b.name.as_str()).collect();
            bodies.sort_unstable();
            let mut want = vec![up, down];
            want.sort_unstable();
            assert_eq!(bodies, want, "{names} at H = {height}");
        }
    }
}

/// The faces are sorted and named again on every rebuild: after the box gets taller, the same
/// names come back.
#[test]
fn face_names_come_back_after_an_upstream_edit() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "H", "expression": "30 mm"}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": "H", "corner": [-20, -15, -10], "body_name": "Part"}));
    run(&mut s, "solid.parting_draft", json!({"plane": "XY", "angle": 3}));
    let mut before: Vec<String> = faces(&mut s, "Part").into_iter().map(|f| f.0).collect();
    run(&mut s, "parameters.change", json!({"name": "H", "expression": "50 mm"}));
    let (_, _, max, _) = measure(&mut s);
    assert!((max[2] - 40.0).abs() < 1e-6, "the box is taller: {max:?}");
    let mut after: Vec<String> = faces(&mut s, "Part").into_iter().map(|f| f.0).collect();
    before.sort();
    after.sort();
    assert_eq!(after, before);
}

/// Editing the feature after it is made: a new angle rebuilds it in place.
#[test]
fn editing_the_angle_rebuilds_the_feature_in_place() {
    let k = t(5.0);
    let mut s = block(-15.0, 15.0);
    run(&mut s, "solid.parting_draft", json!({"plane": "XY", "angle": 3, "method": "shrink"}));
    let id = last_feature(&s);
    run(
        &mut s,
        "timeline.redefine",
        json!({"feature": id, "command": "solid.parting_draft", "params": {"plane": "XY", "angle": 5, "method": "shrink"}}),
    );
    let (v, ..) = measure(&mut s);
    let want = 2.0 * integrate(|h| section(-h * k), 0.0, 15.0);
    assert!((v - want).abs() < 1e-3, "{v} against {want}");
}

#[test]
fn one_undo_takes_the_parting_draft_back() {
    let mut s = block(-15.0, 15.0);
    let features = s.doc.features.len();
    let (before, ..) = measure(&mut s);
    run(&mut s, "solid.parting_draft", json!({"plane": "XY", "angle": 3}));
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.features.len(), features);
    assert_eq!(measure(&mut s).0, before);
}

/// The saved form reads back as the same feature, with its defaults left out.
#[test]
fn the_feature_saves_and_reads_back() {
    let mut s = block(-15.0, 15.0);
    run(&mut s, "solid.parting_draft", json!({"plane": "XY", "angle": 3, "split": true}));
    let kind = &s.doc.features.last().expect("the feature").kind;
    let saved = serde_json::to_value(kind).expect("saved");
    assert_eq!(saved["type"], json!("parting_draft"), "{saved}");
    assert!(saved.get("method").is_none(), "enlarge, the default, is left out: {saved}");
    assert_eq!(saved["split"], json!(true), "{saved}");
    let back: solidcraft_doc::FeatureKind = serde_json::from_value(saved.clone()).expect("read back");
    assert_eq!(serde_json::to_value(&back).expect("saved again"), saved);
}

#[test]
fn bad_parameters_are_refused() {
    for (p, want) in [
        (json!({"plane": "XY", "angle": 0}), "more than 0 deg"),
        (json!({"plane": "XY", "angle": 50}), "less than 45 deg"),
        (json!({"plane": "XY", "angle": 3, "method": "middle"}), "unknown method"),
        (json!({"plane": "XY", "angle": 3, "body": "Nope"}), "no body"),
    ] {
        let mut s = block(-15.0, 15.0);
        let e = s.execute("solid.parting_draft", &p).expect_err("refused").to_string();
        assert!(e.contains(want), "{p}: {e}");
    }
}

/// A side already tapered 5° (by Draft), on a flat-back block parted on its bottom: it leans
/// away from the parting plane by more than 1° everywhere, so Parting Draft leaves it as it is
/// and drafts the other three sides.
#[test]
fn a_face_that_already_has_the_draft_is_left_alone() {
    let mut s = block(0.0, 20.0);
    run(&mut s, "solid.draft", json!({"faces": [[20, 0, 10]], "angle": 5, "neutral": "XY"}));
    let tapered =
        |s: &mut Session| faces(s, "Part").into_iter().filter(|f| f.1.is_some_and(|z| (z - t(5.0).det_atan().det_sin()).abs() < 1e-6)).count();
    assert_eq!(tapered(&mut s), 1, "one side leans 5°");
    run(&mut s, "solid.parting_draft", json!({"plane": "XY", "angle": 1}));
    assert_eq!(tapered(&mut s), 1, "it keeps its 5°");
    let leaning_1 = faces(&mut s, "Part").into_iter().filter(|f| f.1.is_some_and(|z| (z - t(1.0).det_atan().det_sin()).abs() < 1e-6)).count();
    assert_eq!(leaning_1, 3, "the other three sides are drafted 1°");
}

/// The same tapered side across the parting plane: below the plane it leans back toward it,
/// an undercut, refused with what to do; nothing changes.
#[test]
fn a_face_leaning_back_toward_the_parting_plane_is_refused_as_an_undercut() {
    let mut s = block(-15.0, 15.0);
    run(&mut s, "solid.draft", json!({"faces": [[20, 0, 10]], "angle": 5, "neutral": "XY"}));
    let features = s.doc.features.len();
    let e = s.execute("solid.parting_draft", &json!({"plane": "XY", "angle": 1})).expect_err("refused").to_string();
    // C55 (#35612) reworded this advice; it read "keep them undrafted, or check the parting plane"
    // The 12-22 wording review (#32671) reworded this; it read "keep them undrafted if the mold won't lock the pattern, or check the parting plane"
    assert!(
        e.contains("undercut") && e.contains("keep undrafted if cored, or if the mold won't lock the pattern; otherwise check the parting plane"),
        "{e}"
    );
    assert_eq!(s.doc.features.len(), features, "nothing was added");
}

/// A cone cut through its axis by the parting plane has natural draft, like a cylinder: a
/// tapered tube lying along X, parted on XY, keeps its cone and drafts the end faces.
#[test]
fn a_cone_cut_through_its_axis_is_left_alone() {
    let mut s = Session::default();
    run(&mut s, "solid.cone", json!({"radius": 10, "top_radius": 6, "height": 40, "axis": "X", "base": [-20, 0, 0], "body_name": "Tube"}));
    run(&mut s, "solid.parting_draft", json!({"plane": "XY", "angle": 1}));
    let (_, _, _, bodies) = measure(&mut s);
    assert_eq!(bodies, 1);
}

/// Model A's Boss alone: its sketch's arc ends sit about 1e-11 off
/// their circles (the solver's last bits), so the drafted arc's cone matches its form to well
/// within the tolerance but not to rounding, which the strict check refused. Parted through
/// its middle on YZ, it drafts.
#[test]
fn a_boss_whose_sketch_arcs_carry_solver_noise_drafts() {
    let mut s = Session::default();
    let sketch: Value = serde_json::from_str(r#"{"feature": {"id": 10, "least_face_piece_order": true, "name": "BossSketch", "plane": {"name": "YZ", "type": "origin"}, "sketch": {"constraints": [{"a": 0, "b": 1, "id": "k1", "type": "tangent"}, {"a": 2, "b": 1, "id": "k2", "type": "tangent"}, {"a": 0, "b": 3, "id": "k3", "type": "tangent"}, {"a": 2, "b": 3, "id": "k4", "type": "tangent"}, {"a": 3, "b": 1, "id": "k5", "type": "equal"}, {"id": "k6", "l": 4, "p": 7, "type": "midpoint"}, {"id": "k7", "l": 0, "param": "d7", "type": "length", "value": 15.875}, {"c": 1, "id": "k8", "param": "d8", "type": "diameter", "value": 12.7}, {"id": "k9", "p": 0, "param": "d10", "q": 5, "type": "distance_x", "value": 12.7}, {"id": "k10", "p": 0, "param": "d11", "q": 5, "type": "distance_y", "value": 138.11249999999998}, {"id": "k11", "l": 4, "type": "vertical"}], "counters": {"a": 2, "k": 11, "l": 3, "p": 5}, "curves": [{"a": 1, "b": 2, "construction": false, "id": "l1", "type": "line"}, {"a": 2, "b": 3, "c": 5, "construction": false, "id": "a1", "type": "arc"}, {"a": 3, "b": 4, "construction": false, "id": "l2", "type": "line"}, {"a": 4, "b": 1, "c": 6, "construction": false, "id": "a2", "type": "arc"}, {"a": 6, "b": 5, "construction": true, "id": "l3", "type": "line"}], "points": [{"fixed": true, "id": "origin", "pos": [0.0, 0.0]}, {"fixed": false, "id": "p1", "pos": [19.049999999999997, 122.23749999999998]}, {"fixed": false, "id": "p2", "pos": [19.049999999999997, 138.11249999999998]}, {"fixed": false, "id": "p3", "pos": [6.349999999993383, 138.11249999998583]}, {"fixed": false, "id": "p4", "pos": [6.350000000011292, 122.23749999997997]}, {"fixed": false, "id": "a1.center", "pos": [12.7, 138.11249999999998]}, {"fixed": false, "id": "a2.center", "pos": [12.7, 122.23749999999998]}, {"fixed": false, "id": "p5", "pos": [12.7, 130.17499999999998]}]}, "suppressed": false, "type": "sketch"}, "params": [{"expression": "0.625 in", "name": "d7", "unit": "in"}, {"expression": "0.5 in", "name": "d8", "unit": "in"}, {"expression": "0.5 in", "name": "d10", "unit": "in"}, {"expression": "5.4375 in", "name": "d11", "unit": "in"}]}"#).expect("sketch");
    let boss: Value = serde_json::from_str(r#"{"feature": {"extent": {"convention": "total_distance", "direction": "symmetric", "distance": "0.3125 in"}, "id": 11, "least_face_piece_order": true, "name": "Boss", "operation": "new_body", "param_names": ["d12"], "profiles": {"type": "all"}, "sketch": 10, "suppressed": false, "type": "extrude", "body_names": ["Boss"]}}"#).expect("boss");
    run(&mut s, "timeline.add", sketch);
    run(&mut s, "timeline.add", boss);
    run(&mut s, "solid.parting_draft", json!({"plane": "YZ", "angle": "1 deg"}));
    let (_, _, _, bodies) = measure(&mut s);
    assert_eq!(bodies, 1);
}

/// The radii of `body`'s cylindrical faces and how many cone faces it has.
fn rounds(s: &mut Session, body: &str) -> (Vec<f64>, usize) {
    let r = run(s, "model.faces", json!({"body": body}));
    let fs = r["faces"].as_array().expect("faces");
    let radii = fs.iter().filter_map(|f| f["cylinder"]["radius"].as_f64()).collect();
    let cones = fs.iter().filter(|f| f["surface_type"] == "cone").count();
    (radii, cones)
}

/// A round added after a draft, between a drafted side and the top, meets both at no less
/// than the angle: a Parting Draft on the drafted block leaves it alone (and the drafted
/// sides), drafting only the hole drilled through it.
#[test]
fn a_round_added_after_a_draft_is_left_alone() {
    let mut s = block(0.0, 20.0);
    run(&mut s, "solid.draft", json!({"faces": [[20, 0, 10], [-20, 0, 10], [0, 15, 10], [0, -15, 10]], "angle": 2, "neutral": "XY"}));
    run(&mut s, "solid.fillet", json!({"edges": [[20.0 - 20.0 * t(2.0), 0, 20]], "radius": 3}));
    run(&mut s, "solid.cylinder", json!({"radius": 2, "height": 30, "base": [0, 0, -5], "operation": "cut", "targets": ["Part"]}));
    run(&mut s, "solid.parting_draft", json!({"plane": "XY", "angle": 1}));
    let (radii, cones) = rounds(&mut s, "Part");
    assert_eq!(cones, 1, "the hole is drafted into a cone");
    assert!(radii.len() == 1 && (radii[0] - 3.0).abs() < 1e-9, "the round is kept: {radii:?}");
}

/// A body drafted all round has no walls left: the refusal says it is drafted already.
#[test]
fn a_body_drafted_already_says_so() {
    let mut s = block(0.0, 20.0);
    run(&mut s, "solid.draft", json!({"faces": [[20, 0, 10], [-20, 0, 10], [0, 15, 10], [0, -15, 10]], "angle": 2, "neutral": "XY"}));
    let e = s.execute("solid.parting_draft", &json!({"plane": "XY", "angle": 1})).expect_err("refused").to_string();
    assert!(e.contains("already lean away"), "{e}");
}

/// The half-angles (degrees) of `body`'s cone faces.
fn cone_angles(s: &mut Session, body: &str) -> Vec<f64> {
    let r = run(s, "model.faces", json!({"body": body}));
    r["faces"].as_array().expect("faces").iter().filter_map(|f| f["cone"]["half_angle_deg"].as_f64()).collect()
}

/// The 40 × 30 × 20 block across XY with a Ø8 hole along the pull, parted 1° on XY (the hole's
/// two halves become 1° cones), then a Ø6 hole drilled beside it.
fn drafted_block_with_a_new_hole() -> Session {
    let mut s = block(-10.0, 10.0);
    run(&mut s, "solid.cylinder", json!({"radius": 4, "height": 30, "base": [-8, 0, -15], "operation": "cut", "targets": ["Part"]}));
    run(&mut s, "solid.parting_draft", json!({"plane": "XY", "angle": 1}));
    run(&mut s, "solid.cylinder", json!({"radius": 3, "height": 30, "base": [8, 0, -15], "operation": "cut", "targets": ["Part"]}));
    s
}

#[test]
fn a_refusal_names_the_angle_on_the_side_that_needs_more_draft() {
    let mut s = drafted_block_with_a_new_hole();
    use solidcraft_doc::{RefusedHead, RefusedWhy};
    let e = s.execute("solid.parting_draft", &json!({"plane": "XY", "angle": 1, "angle2": 2})).expect_err("refused");
    let message = e.to_string();
    assert!(message.contains("neg") && message.contains("give them at least 2°"), "{message}");
    let listed = e.refused_faces().expect("opposite side listed");
    assert!(matches!(listed.head, RefusedHead::Draft { degrees } if (degrees - 2.0).abs() < 1e-9));
    assert!(listed.groups.iter().any(|g| g.why == RefusedWhy::DraftedLess && !g.faces.is_empty()));

    let e = s.execute("solid.parting_draft", &json!({"plane": "XY", "angle": 2, "angle2": 3})).expect_err("both sides refused");
    let listed = e.refused_faces().expect("both sides listed");
    let RefusedHead::Parting { positive_groups, positive, negative } = listed.head else { panic!("{listed:?}") };
    assert!((positive - 2.0).abs() < 1e-9 && (negative - 3.0).abs() < 1e-9);
    let (pos, neg) = listed.groups.split_at(positive_groups);
    for side in [pos, neg] {
        assert!(side.iter().any(|g| g.why == RefusedWhy::DraftedLess && !g.faces.is_empty()), "{listed:?}");
    }
}

/// A second Parting Draft at the same angle leaves the cones the first one made at their 1°
/// (read from the cone, not the kernel's wider range of its normals), and drafts the new hole
/// to 1°: four cones, all 1°, none 2°.
#[test]
fn cones_from_an_earlier_draft_keep_their_taper() {
    let mut s = drafted_block_with_a_new_hole();
    run(&mut s, "solid.parting_draft", json!({"plane": "XY", "angle": 1}));
    let angles = cone_angles(&mut s, "Part");
    assert!(angles.len() == 4 && angles.iter().all(|a| (a - 1.0).abs() < 1e-9), "{angles:?}");
}

/// At a larger angle the faces the first draft tilted (sides and cones) lean away by less than
/// it: refused as already tilted, not as rounds.
#[test]
fn faces_drafted_at_a_smaller_angle_are_refused_as_already_tilted() {
    let mut s = drafted_block_with_a_new_hole();
    let e = s.execute("solid.parting_draft", &json!({"plane": "XY", "angle": 2})).expect_err("refused").to_string();
    assert!(
        e.contains("already lean away, but by less than the angle")
            && e.contains("give them at least 2° where they're made")
            && !e.contains("rounds come after"),
        "{e}"
    );
}

/// A hole drilled across the pull, off the parting plane, is refused as a hole, with the advice
/// to keep it undrafted.
#[test]
fn a_hole_across_the_pull_is_refused_as_a_hole() {
    let mut s = block(-10.0, 10.0);
    run(&mut s, "solid.cylinder", json!({"radius": 3, "height": 50, "base": [-25, 0, 5], "axis": "X", "operation": "cut", "targets": ["Part"]}));
    let e = s.execute("solid.parting_draft", &json!({"plane": "XY", "angle": 1})).expect_err("refused").to_string();
    // The 12-22 wording review (#32671) reworded this; it read "is a hole or inside round not square to the parting plane (…): keep them undrafted"
    assert!(
        e.contains("is a hole or inside round that may need a core (") && e.contains("): keep undrafted") && !e.contains("rounds come after"),
        "{e}"
    );
}

/// The same hole's refusal carries its faces for the dialog's list, with its words unchanged: one
/// group, holes and inside rounds not square to the parting plane, each face a hole wall from the
/// cut that made it, and no feature named to move before (a hole is kept undrafted: Parting Draft
/// moved before it would tilt a hole placed on a drafted wall). The face indices are the body's own.
#[test]
fn a_hole_across_the_pull_is_listed_as_hole_walls_to_keep_undrafted() {
    use solidcraft_doc::{RefusedHead, RefusedKind, RefusedWhy};
    let mut s = block(-10.0, 10.0);
    run(&mut s, "solid.cylinder", json!({"radius": 3, "height": 50, "base": [-25, 0, 5], "axis": "X", "operation": "cut", "targets": ["Part"]}));
    let cut = s.doc.features.last().map(|f| f.name.clone()).expect("the cut");
    let features = s.doc.features.len();
    let e = s.execute("solid.parting_draft", &json!({"plane": "XY", "angle": 1})).expect_err("refused");
    // The 12-22 wording review (#32671) reworded this; it read "is a hole or inside round not square to the parting plane (…): keep them undrafted"
    assert!(e.to_string().contains("is a hole or inside round that may need a core (") && e.to_string().contains("): keep undrafted"), "{e}");
    let refused = e.refused_faces().unwrap_or_else(|| panic!("no faces listed: {e}"));
    assert_eq!(refused.body, "Part");
    let RefusedHead::Draft { degrees } = refused.head else { panic!("{:?}", refused.head) };
    assert!((degrees - 1.0).abs() < 1e-9, "{degrees}");
    let [group] = refused.groups.as_slice() else { panic!("{refused:?}") };
    assert_eq!(group.why, RefusedWhy::HoleAcross);
    assert!(group.move_before.is_empty(), "{:?}", group.move_before);
    assert!(!group.faces.is_empty(), "{refused:?}");
    let state = s.model.state();
    let names = solidcraft_doc::naming::face_names(state.body("Part").expect("the block"));
    for f in &group.faces {
        assert_eq!((f.feature.as_deref(), f.kind), (Some(cut.as_str()), RefusedKind::HoleWall), "{f:?}");
        assert_eq!(names.get(f.face), Some(&f.name), "the face index is the body's");
    }
    assert_eq!(s.doc.features.len(), features, "nothing is added");
}

/// A hole the body's own feature made (a block and a bore along X extruded from one YZ sketch)
/// can't be drafted around by moving Parting Draft before it in the History, so its group names
/// no feature to move before, and its faces are listed as that feature's hole walls.
#[test]
fn a_hole_made_with_the_body_names_no_feature_to_move_before() {
    use solidcraft_doc::{RefusedKind, RefusedWhy};
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "YZ"}));
    run(&mut s, "sketch.rectangle.center", json!({"center": [0, 0], "corner": [15, 10]}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 5], "radius": 2}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"profiles": [{"point": [10, -5]}], "distance": 40, "operation": "new_body", "body_name": "Part"}));
    let made = s.doc.features.last().map(|f| f.name.clone()).expect("the extrude");
    let features = s.doc.features.len();
    let e = s.execute("solid.parting_draft", &json!({"plane": "XY", "angle": 1})).expect_err("refused");
    let refused = e.refused_faces().unwrap_or_else(|| panic!("no faces listed: {e}"));
    let [group] = refused.groups.as_slice() else { panic!("{refused:?}") };
    assert_eq!(group.why, RefusedWhy::HoleAcross);
    assert!(group.move_before.is_empty(), "{:?}", group.move_before);
    assert!(!group.faces.is_empty(), "{refused:?}");
    for f in &group.faces {
        assert_eq!((f.feature.as_deref(), f.kind), (Some(made.as_str()), RefusedKind::HoleWall), "{f:?}");
    }
    assert_eq!(s.doc.features.len(), features, "nothing is added");
}

/// A group that holds a hole the body's own feature made and one a later cut made names no feature
/// to move before: moving Parting Draft before the cut would still leave the first hole refused.
#[test]
fn a_group_mixing_the_body_s_own_hole_and_a_later_one_names_no_feature_to_move_before() {
    use solidcraft_doc::RefusedWhy;
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "YZ"}));
    run(&mut s, "sketch.rectangle.center", json!({"center": [0, 0], "corner": [15, 10]}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 5], "radius": 2}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"profiles": [{"point": [10, -5]}], "distance": 40, "operation": "new_body", "body_name": "Part"}));
    run(&mut s, "solid.cylinder", json!({"radius": 2, "height": 50, "base": [20, -25, -5], "axis": "Y", "operation": "cut", "targets": ["Part"]}));
    let e = s.execute("solid.parting_draft", &json!({"plane": "XY", "angle": 1})).expect_err("refused");
    let refused = e.refused_faces().unwrap_or_else(|| panic!("no faces listed: {e}"));
    let [group] = refused.groups.as_slice() else { panic!("{refused:?}") };
    assert_eq!(group.why, RefusedWhy::HoleAcross);
    let makers: std::collections::BTreeSet<_> = group.faces.iter().filter_map(|f| f.feature.clone()).collect();
    assert_eq!(makers.len(), 2, "both holes are listed: {refused:?}");
    assert!(group.move_before.is_empty(), "{:?}", group.move_before);
    // the error's words give the list's advice: keep them undrafted, no feature to move before
    let words = e.to_string();
    // The 12-22 wording review (#32671) reworded this; it read "…): keep them undrafted"
    assert!(!words.contains("before") && words.contains("): keep undrafted"), "{words}");
}

/// A boss standing on a plate away from the parting plane, its axis across the pull: the half of
/// its side facing the parting plane has sand between it and the plane, an undercut, not a round
/// that can't follow (pillow-block test, PB-2).
#[test]
fn a_boss_off_the_parting_plane_is_refused_as_an_undercut() {
    let mut s = block(0.0, 6.0);
    run(&mut s, "solid.cylinder", json!({"radius": 4, "height": 4, "base": [12, 0, 6], "axis": "Z", "operation": "join", "targets": ["Part"]}));
    let e = s.execute("solid.parting_draft", &json!({"plane": "YZ", "angle": 1})).expect_err("refused").to_string();
    assert!(e.contains("undercut") && !e.contains("can't follow"), "{e}");
}

/// The names in list `key` of a Parting Draft reply's `faces`.
fn listed(reply: &Value, key: &str) -> Vec<String> {
    reply["faces"][key].as_array().unwrap_or_else(|| panic!("faces.{key} in {reply}")).iter().map(|v| v.as_str().unwrap().to_string()).collect()
}

/// The reply lists what was done with each face of the body before it: a block parted through
/// its middle has its four sides drafted (each named once, though the plane cut it in two) and
/// its top and bottom left alone.
#[test]
fn the_reply_lists_each_face_by_what_was_done_with_it() {
    let mut s = block(-15.0, 15.0);
    let before: Vec<String> = faces(&mut s, "Part").into_iter().map(|f| f.0).collect();
    let r = run(&mut s, "solid.parting_draft", json!({"plane": "XY", "angle": 1}));
    let (drafted, alone) = (listed(&r, "drafted"), listed(&r, "left_alone"));
    assert_eq!(drafted.len(), 4, "{r}");
    assert_eq!(alone.len(), 2, "{r}");
    assert!(listed(&r, "kept_taper").is_empty() && listed(&r, "natural_draft").is_empty(), "{r}");
    let mut all: Vec<String> = drafted.into_iter().chain(alone).collect();
    all.sort();
    let mut before = before;
    before.sort();
    assert_eq!(all, before, "every face of the body before, once");
}

/// Rounds cut through their axis by the parting plane are listed as natural draft, and a wall
/// cone that already has the angle as keeping its taper.
#[test]
fn the_reply_lists_natural_draft_and_kept_tapers() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 18, "width": 8, "height": 12, "center": [0, 0, 0], "body_name": "Part"}));
    for x in [9, -9] {
        run(&mut s, "solid.cylinder", json!({"radius": 6, "height": 8, "base": [x, -4, 0], "axis": "Y", "operation": "join", "targets": ["Part"]}));
    }
    let r = run(&mut s, "solid.parting_draft", json!({"plane": "XY", "angle": 3, "method": "shrink"}));
    assert_eq!(listed(&r, "drafted").len(), 2, "the two long sides: {r}");
    assert!(!listed(&r, "natural_draft").is_empty() && listed(&r, "natural_draft").iter().all(|n| n.starts_with("F2") || n.starts_with("F3")), "{r}");
    let mut s = drafted_block_with_a_new_hole();
    let total = faces(&mut s, "Part").len();
    let r = run(&mut s, "solid.parting_draft", json!({"plane": "XY", "angle": 1}));
    // the sides and cones drafted before keep their taper, the new hole is drafted, the top and
    // bottom are left alone
    let (kept, drafted, alone) = (listed(&r, "kept_taper").len(), listed(&r, "drafted").len(), listed(&r, "left_alone").len());
    assert!(drafted == 1 && alone == 2 && kept == total - 3, "{total} faces: {r}");
}

/// A hole across the pull drawn in the sketch that made the body can't be drafted "before" that
/// feature: the advice is the hole group's, to keep it undrafted.
#[test]
fn a_hole_from_the_feature_that_made_the_body_gets_advice_it_can_follow() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Outline"}));
    run(&mut s, "sketch.rectangle.center", json!({"center": [0, 0], "corner": [20, 10]}));
    // off the parting plane (an axis in it would have natural draft)
    run(&mut s, "sketch.circle.center", json!({"center": [0, 5], "radius": 3}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 30, "direction": "symmetric", "name": "Plate", "operation": "new"}));
    let e = s.execute("solid.parting_draft", &json!({"plane": "XY", "angle": 1})).expect_err("refused").to_string();
    // The 12-22 wording review (#32671) reworded this; it read "…): keep them undrafted"
    assert!(e.contains("(1 from Plate: ") && e.contains("): keep undrafted") && !e.contains("before Plate"), "{e}");
}

/// Full-round ends drawn in the sketch that made the body, one wall kept undrafted: a full round
/// follows only walls drafted on both sides of it, so these can't follow, and no feature is
/// named to draft before. (Before full rounds could follow, the same slot was refused with no
/// wall kept.)
#[test]
fn round_ends_from_the_feature_that_made_the_body_get_advice_it_can_follow() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "PadSketch"}));
    run(
        &mut s,
        "sketch.draw.dimensioned",
        json!({"command": "sketch.slot.overall", "params": {"p0": [-15, 0], "p1": [15, 0], "width": 12}, "dimensions": {"length": "30 mm", "width": "12 mm"}}),
    );
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": "8 mm", "name": "Pad", "operation": "new"}));
    let e = s.execute("solid.parting_draft", &json!({"plane": "YZ", "angle": "1 deg", "exclude": [[5, 6, 4]]})).expect_err("refused").to_string();
    assert!(
        e.contains("from Pad") && e.contains("): these can't follow the drafted walls yet") && !e.contains("square") && !e.contains("before Pad"),
        "{e}"
    );
}

/// A 30 × 12 slot 8 thick drawn as one sketch (ends r 6 about x = ±9), extruded as "Pad".
fn slot_pad() -> Session {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "PadSketch"}));
    run(
        &mut s,
        "sketch.draw.dimensioned",
        json!({"command": "sketch.slot.overall", "params": {"p0": [-15, 0], "p1": [15, 0], "width": 12}, "dimensions": {"length": "30 mm", "width": "12 mm"}}),
    );
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": "8 mm", "name": "Pad", "operation": "new", "body_name": "Pad"}));
    s
}

/// The slot parted on YZ at 1°. Each end is a full round between two walls
/// drafted on its side, so it follows them: a new cylinder tangent to both drafted walls
/// y = ±(g + 6 − |x| tan 1°) with its tip x = ±15 kept, radius (g + 6 − 15 tan 1°) / (sec 1° −
/// tan 1°): g 0 for Shrink, and 15 tan 1° for Enlarge (the walls keep their size at the tips).
#[test]
fn full_round_ends_follow_their_drafted_walls() {
    let (k, sec) = (t(1.0), 1.0 / 1f64.to_radians().det_cos());
    for (method, g) in [("shrink", 0.0), ("enlarge", 15.0 * k)] {
        let mut s = slot_pad();
        run(&mut s, "solid.parting_draft", json!({"plane": "YZ", "angle": "1 deg", "method": method}));
        let want = (g + 6.0 - 15.0 * k) / (sec - k);
        let radii = cylinder_radii(&mut s, "Pad");
        assert!(radii.len() == 2 && radii.iter().all(|r| (r - want).abs() < 1e-9 * want), "{method}: {radii:?} against {want}");
    }
}

/// A pillow block: a 100 × 40 base 12 high, a 44 wide pedestal on it up to z = 40, and a housing
/// cylinder r 22 along Y about z = 40 joined on top, with a bore r 12.5 through it when `bore`.
/// The housing's top half is a full round between the pedestal's walls x = ±22, kept as two
/// faces split at its seam, each tangent to one wall.
fn pillow_block(bore: bool) -> Session {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 100, "width": 40, "height": 12, "corner": [-50, -20, 0], "body_name": "Block"}));
    run(&mut s, "solid.box", json!({"length": 44, "width": 40, "height": 28, "corner": [-22, -20, 12], "operation": "join", "targets": ["Block"]}));
    run(&mut s, "solid.cylinder", json!({"radius": 22, "height": 40, "base": [0, -20, 40], "axis": "Y", "operation": "join", "targets": ["Block"]}));
    if bore {
        run(
            &mut s,
            "solid.cylinder",
            json!({"radius": 12.5, "height": 50, "base": [0, -25, 40], "axis": "Y", "operation": "cut", "targets": ["Block"]}),
        );
    }
    s
}

/// The pillow block parted on its bottom face (flat back) at 3°, its bore kept
/// undrafted. The housing round's two pieces are one full round between the pedestal's walls,
/// drafted to x = ±(g + 22 − z tan 3°), so both follow them: one new cylinder tangent to both,
/// its tip z = 62 kept, radius (g + 22 − 62 tan 3°) / (sec 3° − tan 3°), g 0 for Shrink and
/// 62 tan 3° for Enlarge (the walls keep their size at the tip's height).
#[test]
fn a_full_round_split_at_its_seam_follows_its_drafted_walls() {
    let (k, sec) = (t(3.0), 1.0 / 3f64.to_radians().det_cos());
    for bore in [false, true] {
        for (method, g) in [("shrink", 0.0), ("enlarge", 62.0 * k)] {
            let mut s = pillow_block(bore);
            let mut p = json!({"plane": "XY", "body": "Block", "angle": "3 deg", "method": method});
            if bore {
                p["exclude"] = json!([[0, 0, 27.5]]);
            }
            run(&mut s, "solid.parting_draft", p);
            let want = (g + 22.0 - 62.0 * k) / (sec - k);
            let radii = cylinder_radii(&mut s, "Block");
            let housing: Vec<f64> = radii.iter().copied().filter(|r| *r > 13.0).collect();
            assert!(housing.len() == 2 && housing.iter().all(|r| (r - want).abs() < 1e-9 * want), "bore {bore}, {method}: {radii:?} against {want}");
            if bore {
                assert!(radii.iter().any(|r| (r - 12.5).abs() < 1e-9), "the kept bore: {radii:?}");
            }
        }
    }
    // one pedestal wall kept undrafted: the piece beside it has a wall that isn't drafted, so the
    // round can't follow
    let mut s = pillow_block(false);
    let e = s
        .execute("solid.parting_draft", &json!({"plane": "XY", "body": "Block", "angle": "3 deg", "exclude": [[22, 0, 30]]}))
        .expect_err("refused")
        .to_string();
    assert!(e.contains("can't follow the drafted walls yet"), "{e}");
}

/// A mailbox: a 40 × 60 box 30 high (x ±20, y ±30) and a cylinder r 20 along Y about z = 30
/// joined on top, "Cylinder1". Its top half is a full round between the box's sides x = ±20, kept
/// as two faces split at its seam, as a cylinder joined on is.
fn mailbox() -> Session {
    mailbox_at([0.0, 0.0, 0.0])
}

/// [`mailbox`] moved by `at`.
fn mailbox_at(at: [f64; 3]) -> Session {
    let [x, y, z] = at;
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 60, "height": 30, "corner": [x - 20.0, y - 30.0, z], "body_name": "Mailbox"}));
    run(
        &mut s,
        "solid.cylinder",
        json!({"radius": 20, "height": 60, "base": [x, y - 30.0, z + 30.0], "axis": "Y", "operation": "join", "targets": ["Mailbox"], "name": "Cylinder1"}),
    );
    s
}

/// The mailbox parted on XY (its bottom, flat back) at 3°, which v0.68.0 refuses as rounds that
/// can't follow the drafted walls. Both pieces of the round follow the sides, drafted to
/// x = ±(g + 20 − z tan 3°): one new cylinder tangent to both, its tip z = 50 kept, radius
/// R = (g + 20 − 50 tan 3°) / (sec 3° − tan 3°), g 0 for Shrink and 50 tan 3° for Enlarge, and
/// the reply lists them as followed. With its ends kept undrafted the Shrink result is a prism
/// 60 long: its section is the walls' trapezoid up to the round's tangent lines, at
/// z_t = 50 − R + R sin 3° (half-width R cos 3° there), and above it the round's segment,
/// R² (π/2 − 3° − sin 3° cos 3°).
#[test]
fn a_cylinder_joined_on_a_box_follows_the_drafted_sides() {
    let th = 3f64.to_radians();
    let (k, sec, sin, cos) = (t(3.0), 1.0 / th.det_cos(), th.det_sin(), th.det_cos());
    for (method, g) in [("shrink", 0.0), ("enlarge", 50.0 * k)] {
        let mut s = mailbox();
        let r = run(&mut s, "solid.parting_draft", json!({"plane": "XY", "angle": "3 deg", "method": method}));
        let want = (g + 20.0 - 50.0 * k) / (sec - k);
        let radii = cylinder_radii(&mut s, "Mailbox");
        assert!(radii.len() == 2 && radii.iter().all(|r| (r - want).abs() < 1e-9 * want), "{method}: {radii:?} against {want}");
        let followed = listed(&r, "followed");
        assert!(followed.len() == 2 && listed(&r, "kept_taper").is_empty(), "{method}: {r}");
    }
    let mut s = mailbox();
    let ends = json!([[0, 30, 15], [0, 30, 40], [0, -30, 15], [0, -30, 40]]);
    run(&mut s, "solid.parting_draft", json!({"plane": "XY", "angle": "3 deg", "method": "shrink", "exclude": ends}));
    let r = (20.0 - 50.0 * k) / (sec - k);
    let zt = 50.0 - r + r * sin;
    let section = 2.0 * (20.0 * zt - 0.5 * k * zt * zt) + r * r * (std::f64::consts::FRAC_PI_2 - th - sin * cos);
    let (volume, ..) = measure(&mut s);
    assert!((volume - 60.0 * section).abs() < 1e-6 * volume, "{volume} against {}", 60.0 * section);
}

/// The mailbox far from the origin (moved by (100, −50, 25)), parted on its bottom at 3° with
/// Shrink: its round follows to the same closed-form radius as at the origin.
#[test]
fn a_cylinder_joined_on_a_box_far_from_the_origin_follows_the_same() {
    let th = 3f64.to_radians();
    let (k, sec) = (t(3.0), 1.0 / th.det_cos());
    let mut s = mailbox_at([100.0, -50.0, 25.0]);
    let r = run(&mut s, "solid.parting_draft", json!({"plane": plane_at(25.0), "angle": "3 deg", "method": "shrink"}));
    let want = (20.0 - 50.0 * k) / (sec - k);
    let radii = cylinder_radii(&mut s, "Mailbox");
    assert!(radii.len() == 2 && radii.iter().all(|r| (r - want).abs() < 1e-9 * want), "{radii:?} against {want}");
    assert_eq!(listed(&r, "followed").len(), 2, "{r}");
}

/// A parting plane through the mailbox's round, between its tangent lines (z = 30) and its top
/// (z = 50): the round's pieces below the plane meet both drafted walls, but the kernel's draft
/// would keep the round's top, which is above the plane, so the two sides would no longer meet.
/// The round doesn't follow: it's refused by name, and nothing changes.
#[test]
fn a_full_round_the_parting_plane_cuts_doesn_t_follow() {
    let mut s = mailbox();
    let before = measure(&mut s).0;
    let e = s.execute("solid.parting_draft", &json!({"plane": plane_at(40.0), "angle": "3 deg"})).expect_err("refused").to_string();
    assert!(e.contains("from Cylinder1"), "{e}");
    assert!((measure(&mut s).0 - before).abs() < 1e-9 * before);
    let e = s.execute("solid.parting_draft", &json!({"plane": plane_at(40.0), "angle": "3 deg"})).expect_err("refused");
    let group = group_of(&e, solidcraft_doc::RefusedWhy::Undercut);
    assert!(group.faces.iter().any(|f| f.feature.as_deref() == Some("Cylinder1")), "{group:?}");
}

/// A rib on a plate with a hole down through its round top: the plate 60 × 40 × 10 (z −10 to
/// 0), the rib 10 thick and 40 long, its walls y = ±5 up to z = 25 and its round top r 5 about
/// the x axis at z = 25 (tip z = 30), and a hole r 2 along z through both.
fn rib_with_a_tip_hole() -> Session {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 60, "width": 40, "height": 10, "center": [0, 0, -5], "body_name": "Rib"}));
    run(&mut s, "sketch.create", json!({"plane": "YZ", "offset": -20, "name": "RibSketch"}));
    run(&mut s, "sketch.slot.overall", json!({"p0": [0, -5], "p1": [0, 30], "width": 10}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "RibSketch", "distance": 40, "operation": "join", "targets": ["Rib"], "name": "RibTop"}));
    run(&mut s, "solid.cylinder", json!({"radius": 2, "height": 60, "base": [0, 0, -20], "axis": "Z", "operation": "cut", "targets": ["Rib"]}));
    s
}

/// The tip-hole rib parted on its bottom face (flat back), Shrink.
/// The walls are drafted to y = ±(5 − (z + 10) tan θ), so the round's new radius is
/// (5 − 40 tan θ) / (sec θ − tan θ), and its half-width at its tangent lines is that times
/// cos θ; the hole, drafted too, is a cone widening up from r 2 at z = −10. At 1° the round
/// (r 4.377541, half-width 4.376874) holds the hole (r 2.698 at the tip) and follows; at 3°
/// (r 3.059850, half-width 3.055656, the hole r 4.096 at the tip) the hole is wider than the
/// drafted round, so the round can't follow: it's listed with that reason, and nothing changes.
#[test]
fn a_round_whose_tip_hole_is_wider_than_the_drafted_round_is_listed_with_that_reason() {
    use solidcraft_doc::RefusedWhy;
    let sec = |deg: f64| 1.0 / deg.to_radians().det_cos();
    let plane = json!({"origin": [0, 0, -10], "normal": [0, 0, 1]});
    let mut s = rib_with_a_tip_hole();
    run(&mut s, "solid.parting_draft", json!({"plane": plane, "angle": "1 deg", "method": "shrink"}));
    let want = (5.0 - 40.0 * t(1.0)) / (sec(1.0) - t(1.0));
    let radii = cylinder_radii(&mut s, "Rib");
    assert!(radii.iter().any(|r| (r - want).abs() < 1e-9 * want), "{radii:?} against {want}");

    let mut s = rib_with_a_tip_hole();
    let before = measure(&mut s).0;
    let e = s.execute("solid.parting_draft", &json!({"plane": plane, "angle": "3 deg", "method": "shrink"})).expect_err("refused");
    let group = group_of(&e, RefusedWhy::TipHole);
    assert!(group.faces.len() == 1 && group.faces.iter().all(|f| f.name.contains(":side:a")), "{group:?}");
    let words = e.to_string();
    assert!(words.contains("the hole through its top is wider than the drafted round"), "{words}");
    assert!((measure(&mut s).0 - before).abs() < 1e-9 * before);
}

/// A rib 8 thick, 44 long and 30 high with a full round r 4 across its top (about the y axis
/// at z = 30), and a hole r 2.81 along x through the walls and the round below its tip
/// (tangency-labs/solidcraft#34515's review), parted on its bottom face at 5° with the hole kept
/// as drawn: the round is let through to follow the drafted walls, and the kernel's draft with
/// it fails, with either method. It's listed as a round that can't follow
/// the drafted walls yet, as before full rounds followed, not in the kernel's own words, and
/// nothing changes.
#[test]
fn a_full_round_the_draft_can_t_carry_is_listed_as_one_that_can_t_follow() {
    use solidcraft_doc::RefusedWhy;
    for method in ["shrink", "enlarge"] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"corner": [-4, 0, 0], "length": 8, "width": 44, "height": 30, "operation": "new", "body_name": "Rib"}));
        run(
            &mut s,
            "solid.cylinder",
            json!({"base": [0, 0, 30], "radius": 4, "height": 44, "axis": [0, 1, 0], "operation": "join", "name": "Round"}),
        );
        run(
            &mut s,
            "solid.cylinder",
            json!({"base": [-9, 22, 28.838_700_477_890_015], "radius": 2.81, "height": 18, "axis": [1, 0, 0], "operation": "cut"}),
        );
        let before = measure(&mut s).0;
        let e = s
            .execute("solid.parting_draft", &json!({"plane": "XY", "angle": "5 deg", "method": method, "exclude": [[0, 22, 31.648_700_477_890_014]]}))
            .expect_err("refused");
        let group = group_of(&e, RefusedWhy::TooLittle);
        assert!(!group.faces.is_empty() && group.faces.iter().all(|f| f.feature.as_deref() == Some("Round")), "{method}: {group:?}");
        let words = e.to_string();
        assert!(words.contains("can't follow the drafted walls yet") && !words.contains("SMLib"), "{method}: {words}");
        assert!((measure(&mut s).0 - before).abs() < 1e-9 * before, "{method}");
    }
}

/// Two crossing ribs, each 8 thick, 44 long and 30 high with a full round r 4 across its top,
/// crossing at the middle, parted on their bottom face, Shrink, at 1°. Each round is let through
/// to follow the drafted walls; the kernel's draft with them fails, and its draft with them kept
/// built the body, which Parting Draft listed with all 8 round faces as followed: 19,709.256 mm³,
/// the rounds still r 4, their edges with the walls sharp (12-25). Now the kernel says no round
/// followed, and they are listed as rounds that can't follow the drafted walls yet, nothing
/// changed. A draft that does carry them (C34's build: 19,628.759, every round–wall edge
/// tangent) is let through.
#[test]
fn a_full_round_the_kernel_kept_is_never_listed_as_followed() {
    use solidcraft_doc::RefusedWhy;
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [-4, 0, 0], "length": 8, "width": 44, "height": 30, "operation": "new", "body_name": "Ribs"}));
    run(&mut s, "solid.cylinder", json!({"base": [0, 0, 30], "radius": 4, "height": 44, "axis": [0, 1, 0], "operation": "join", "name": "Along"}));
    run(&mut s, "solid.box", json!({"corner": [-22, 18, 0], "length": 44, "width": 8, "height": 30, "operation": "join"}));
    run(
        &mut s,
        "solid.cylinder",
        json!({"base": [-22, 22, 30], "radius": 4, "height": 44, "axis": [1, 0, 0], "operation": "join", "name": "Across"}),
    );
    let before = measure(&mut s).0;
    match s.execute("solid.parting_draft", &json!({"plane": "XY", "angle": "1 deg", "method": "shrink"})) {
        Ok(_) => {
            let got = measure(&mut s).0;
            assert!((got - 19_628.759).abs() < 1e-2, "built, so the rounds followed: {got} (19,709.256 has them kept)");
        }
        Err(e) => {
            let group = group_of(&e, RefusedWhy::TooLittle);
            let rounds = |f: &str| group.faces.iter().any(|g| g.feature.as_deref() == Some(f));
            assert!(rounds("Along") && rounds("Across"), "{group:?}");
            assert!(e.to_string().contains("can't follow the drafted walls yet"), "{e}");
            assert!((measure(&mut s).0 - before).abs() < 1e-9 * before);
        }
    }
}

/// The rib of [`a_full_round_the_draft_can_t_carry_is_listed_as_one_that_can_t_follow`], parted
/// halfway up (z = 15), Shrink, 5° above and 3° below (#36394's two angles): the round on the
/// upper side can't be carried, and it's listed as a round that can't follow at that side's 5°,
/// the words naming the side as the sides' own refusals do where the angles differ.
#[test]
fn a_full_round_one_side_can_t_carry_is_listed_at_that_side_s_angle() {
    use solidcraft_doc::RefusedWhy;
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [-4, 0, 0], "length": 8, "width": 44, "height": 30, "operation": "new", "body_name": "Rib"}));
    run(&mut s, "solid.cylinder", json!({"base": [0, 0, 30], "radius": 4, "height": 44, "axis": [0, 1, 0], "operation": "join", "name": "Round"}));
    run(
        &mut s,
        "solid.cylinder",
        json!({"base": [-9, 22, 28.838_700_477_890_015], "radius": 2.81, "height": 18, "axis": [1, 0, 0], "operation": "cut"}),
    );
    let before = measure(&mut s).0;
    let e = s
        .execute(
            "solid.parting_draft",
            &json!({"plane": {"origin": [0, 0, 15], "normal": [0, 0, 1]}, "angle": "5 deg", "angle2": "3 deg", "method": "shrink", "exclude": [[0, 22, 31.648_700_477_890_014]]}),
        )
        .expect_err("refused");
    let group = group_of(&e, RefusedWhy::TooLittle);
    assert!(!group.faces.is_empty() && group.faces.iter().all(|f| f.feature.as_deref() == Some("Round")), "{group:?}");
    let words = e.to_string();
    assert!(words.contains("pos side: ") && words.contains(" at 5°") && words.contains("can't follow the drafted walls yet"), "{words}");
    assert!((measure(&mut s).0 - before).abs() < 1e-9 * before);
}

/// QA's slot pad with a column on it (s04 "mini_tan", Bill's Q2 of 12-26): a slot 44.45 long
/// and 12.7 wide along X, 9.525 high, and a column R6.35 on its top at the origin, 20 high, its
/// side tangent to the pad's flats (y = ±6.35) at x 0.
fn pad_with_a_flush_column() -> Session {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S1"}));
    run(&mut s, "sketch.slot.overall", json!({"p0": [-22.225, 0], "p1": [22.225, 0], "width": 12.7}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "S1", "distance": 9.525, "operation": "new", "body_name": "Casting"}));
    run(
        &mut s,
        "solid.cylinder",
        json!({"radius": 6.35, "height": 20, "base": [0, 0, 9.525], "axis": "Z", "operation": "join", "targets": ["Casting"]}),
    );
    s
}

/// Bill's Q2 (12-26), for now: a column left as drawn, or kept undrafted, whose side is flush with
/// a wall the draft tilts builds, and its warning says so. Parting Draft YZ with Shrink tilts the
/// pad's flats about x 0, while the column across the pull stays, so just off x 0 it stands out
/// past the drafted flat by up to r tan² / 2: a ledge under it, a face of the pad's top that now
/// faces down. The volume is the draft with that ledge left (QA's closed form, oracle-1226
/// `mini_tan_pd`, as built unfilled: 7,269.411448 at 1°, 6,674.497490 at 3°); filling it is the
/// P2 work Bill asked for. The same pad without the column builds with no warning.
#[test]
fn a_column_flush_with_a_drafted_flat_builds_and_warns_of_the_ledge_it_leaves() {
    for (angle, want) in [("1 deg", 7_269.411_448), ("3 deg", 6_674.497_490)] {
        let mut s = pad_with_a_flush_column();
        let r = run(&mut s, "solid.parting_draft", json!({"body": "Casting", "plane": "YZ", "angle": angle, "method": "shrink"}));
        let got = measure(&mut s).0;
        assert!((got - want).abs() < 1e-5, "{angle}: {got} against {want}");
        let warning = r["warning"].as_str().unwrap_or_default();
        assert!(
            warning.contains("Cylinder1 is left as drawn and flush with") && warning.contains("which are drafted") && warning.contains("ledge"),
            "{angle}: {r}"
        );
    }
    // the column's side picked in Keep undrafted: said as kept undrafted
    let mut s = pad_with_a_flush_column();
    let r = run(
        &mut s,
        "solid.parting_draft",
        json!({"body": "Casting", "plane": "YZ", "angle": "1 deg", "method": "shrink", "exclude": [[0, 6.35, 19.525], [0, -6.35, 19.525]]}),
    );
    let warning = r["warning"].as_str().unwrap_or_default();
    assert!(warning.contains("Cylinder1 is kept undrafted and flush with") && warning.contains("ledge"), "{r}");
    // no column: nothing flush, no warning
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S1"}));
    run(&mut s, "sketch.slot.overall", json!({"p0": [-22.225, 0], "p1": [22.225, 0], "width": 12.7}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "S1", "distance": 9.525, "operation": "new", "body_name": "Casting"}));
    let r = run(&mut s, "solid.parting_draft", json!({"body": "Casting", "plane": "YZ", "angle": "1 deg", "method": "shrink"}));
    assert!(r["warning"].is_null(), "{r}");
}

/// A plate drawn as one sketch, `outline` (closed line points, with an arc from `arc[0]` to
/// `arc[1]` about `arc[2]` counter-clockwise after the first lines), extruded 10 from XY.
fn plate_with_arc(lines_before: Value, arc: [[f64; 2]; 3], lines_after: Value) -> Session {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Outline"}));
    run(&mut s, "sketch.line", json!({"points": lines_before}));
    run(&mut s, "sketch.arc.center_point", json!({"center": arc[2], "start": arc[0], "end": arc[1]}));
    run(&mut s, "sketch.line", json!({"points": lines_after}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 10, "name": "Plate", "operation": "new"}));
    s
}

/// An arc tangent to one side that meets the top at an angle, parted on XZ below it: none of
/// its normals faces back at the plane (they run from square to the pull to 78.5° from it), so
/// it isn't an undercut. It has no follow rule yet, so it's refused as a round that can't follow
/// (the kernel's whole-circle bound had it as an undercut).
#[test]
fn an_arc_tangent_to_one_wall_is_not_an_undercut() {
    let top = 24.494_897_427_831_78; // √(25² − 5²)
    let mut s =
        plate_with_arc(json!([[-20, top], [-20, -20], [20, -20], [20, 0]]), [[20.0, 0.0], [0.0, top], [-5.0, 0.0]], json!([[0, top], [-20, top]]));
    let e = s
        .execute("solid.parting_draft", &json!({"plane": {"origin": [0, -5, 0], "normal": [0, 1, 0]}, "angle": 1.5}))
        .expect_err("refused")
        .to_string();
    assert!(!e.contains("undercut") && e.contains("can't follow"), "{e}");
}

/// A quarter round whose axis lies in the parting plane is left alone, so with Enlarge the wall
/// it meets on the other side grows away from it and leaves a step: the refusal names the round
/// and suggests Shrink.
#[test]
fn a_step_at_the_parting_line_names_the_round_and_suggests_shrink() {
    let mut s =
        plate_with_arc(json!([[-20, 20], [-20, -20], [20, -20], [20, 0]]), [[20.0, 0.0], [0.0, 20.0], [0.0, 0.0]], json!([[0, 20], [-20, 20]]));
    let e = s.execute("solid.parting_draft", &json!({"plane": "XZ", "angle": 1.5})).expect_err("refused").to_string();
    // The 12-22 wording review (#32671) reworded this; it read "… would leave a step, where F2:side:a1 (left alone: axis in the parting plane) meets a wall
    // drafted on the other side. Try Shrink, which keeps the walls' size at the parting line, or check the parting plane"
    assert!(e.contains("Enlarge leaves a step at the parting line beside ") && e.contains(". Try Shrink.") && !e.contains("left alone"), "{e}");
}

/// A short boss on a flange 0.66 mm from a taller housing, flat back: Enlarge grows both by the
/// housing's height × tan(angle) and they meet. The refusal says so and suggests Shrink, which
/// builds (a gearbox cover).
#[test]
fn enlarge_walls_that_grow_into_each_other_are_refused_with_what_to_do() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 120, "width": 80, "height": 6, "corner": [-60, -40, 0], "body_name": "Cover", "name": "Flange"}));
    run(
        &mut s,
        "solid.box",
        json!({"length": 100, "width": 60, "height": 30, "corner": [-50, -30, 6], "operation": "join", "targets": ["Cover"], "name": "Housing"}),
    );
    run(
        &mut s,
        "solid.cylinder",
        json!({"radius": 5, "height": 5, "base": [54, 34, 6], "axis": "Z", "operation": "join", "targets": ["Cover"], "name": "BoltBoss"}),
    );
    let e = s.execute("solid.parting_draft", &json!({"plane": "XY", "angle": 1.5})).expect_err("refused").to_string();
    assert!(e.contains("with Enlarge") && e.contains("run into each other") && e.contains("Shrink") && !e.contains("resolve_crossing_loops"), "{e}");
    run(&mut s, "solid.parting_draft", json!({"plane": "XY", "angle": 1.5, "method": "shrink"}));
}

/// The same cover's refusal lists the one face the kernel names, the face whose grown outline
/// crossed, under walls that would run into each other, with its words unchanged: the kernel
/// doesn't say which feature grows into which, so the face is one involved, as the body has it.
#[test]
fn enlarge_walls_that_grow_into_each_other_list_the_face_the_kernel_names() {
    use solidcraft_doc::{RefusedHead, RefusedWhy};
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 120, "width": 80, "height": 6, "corner": [-60, -40, 0], "body_name": "Cover", "name": "Flange"}));
    run(
        &mut s,
        "solid.box",
        json!({"length": 100, "width": 60, "height": 30, "corner": [-50, -30, 6], "operation": "join", "targets": ["Cover"], "name": "Housing"}),
    );
    run(
        &mut s,
        "solid.cylinder",
        json!({"radius": 5, "height": 5, "base": [54, 34, 6], "axis": "Z", "operation": "join", "targets": ["Cover"], "name": "BoltBoss"}),
    );
    let e = s.execute("solid.parting_draft", &json!({"plane": "XY", "angle": 1.5})).expect_err("refused");
    assert!(e.to_string().contains("at 1.5° with Enlarge: enlarged walls would run into each other"), "{e}");
    let refused = e.refused_faces().unwrap_or_else(|| panic!("no face listed: {e}"));
    assert_eq!(refused.body, "Cover");
    let RefusedHead::Enlarge { degrees } = refused.head else { panic!("{:?}", refused.head) };
    assert!((degrees - 1.5).abs() < 1e-9, "{degrees}");
    let [group] = refused.groups.as_slice() else { panic!("{refused:?}") };
    // the kernel names the flange's top, the floor the boss and the housing stand on
    assert_eq!(group.why, RefusedWhy::GrowsIntoOnFloor);
    let [face] = group.faces.as_slice() else { panic!("{refused:?}") };
    let state = s.model.state();
    let names = solidcraft_doc::naming::face_names(state.body("Cover").expect("the cover"));
    // found on its own, so the index isn't the one the name was read from
    let flange_top = names.iter().position(|n| n == "F1:+z");
    assert_eq!(Some(face.face), flange_top, "the face index is the body's: {face:?}");
    assert_eq!((face.name.as_str(), face.feature.as_deref()), ("F1:+z", Some("Flange")), "{face:?}");
}

/// The same cover parted through its flange: the face the kernel names is a face of the cut
/// half, traced back to the body's own face, and listed as the body has it.
#[test]
fn enlarge_walls_parted_through_the_flange_list_the_body_s_face() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 120, "width": 80, "height": 6, "corner": [-60, -40, -3], "body_name": "Cover", "name": "Flange"}));
    run(
        &mut s,
        "solid.box",
        json!({"length": 100, "width": 60, "height": 30, "corner": [-50, -30, 3], "operation": "join", "targets": ["Cover"], "name": "Housing"}),
    );
    run(
        &mut s,
        "solid.cylinder",
        json!({"radius": 5, "height": 5, "base": [54, 34, 3], "axis": "Z", "operation": "join", "targets": ["Cover"], "name": "BoltBoss"}),
    );
    let e = s.execute("solid.parting_draft", &json!({"plane": "XY", "angle": 1.5})).expect_err("refused");
    assert!(e.to_string().contains("with Enlarge: enlarged walls would run into each other"), "{e}");
    let refused = e.refused_faces().unwrap_or_else(|| panic!("no list: {e}"));
    let [group] = refused.groups.as_slice() else { panic!("{refused:?}") };
    let [face] = group.faces.as_slice() else { panic!("{refused:?}") };
    let state = s.model.state();
    let names = solidcraft_doc::naming::face_names(state.body("Cover").expect("the cover"));
    assert_eq!(Some(face.face), names.iter().position(|n| *n == face.name), "the face index is the body's: {face:?}");
    assert_eq!(face.feature.as_deref(), Some("Flange"), "{face:?}");
}

/// Split on a plane that only touches the body makes one body, and the reply says why.
#[test]
fn split_on_a_flat_back_plane_says_it_made_one_body() {
    let mut s = block(0.0, 10.0);
    let r = run(&mut s, "solid.parting_draft", json!({"plane": "XY", "angle": 1, "split": true}));
    assert!(r["warning"].as_str().is_some_and(|w| w.contains("one body")), "{r}");
}

/// A round added by Fillet along a top edge is refused: the advice is to draft before the
/// fillet, with no full-round tip, since it isn't one.
#[test]
fn a_top_edge_round_gets_no_full_round_tip() {
    let mut s = block(0.0, 10.0);
    run(&mut s, "solid.fillet", json!({"edges": [[20, 0, 10]], "radius": 2, "name": "TopRound"}));
    // C52: the round would follow its drafted wall now; that wall kept undrafted keeps it refused
    let e = s.execute("solid.parting_draft", &json!({"plane": "XY", "angle": 1, "exclude": [[20, 0, 5]]})).expect_err("refused").to_string();
    assert!(e.contains("move Parting Draft before TopRound in the History") && !e.contains("full-round"), "{e}");
}

/// A side tapered in its sketch, less than the angle, in a design with no earlier draft: the
/// advice doesn't offer to suppress a draft that isn't there.
#[test]
fn a_sketch_taper_gets_no_suppress_a_draft_advice() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Trapezoid"}));
    // sides lean in 0.5° going up (x shrinks 10·tan 0.5° over the 10 mm height; the sketch's
    // second axis is −Z)
    let w = 20.0 - 10.0 * 0.5_f64.to_radians().det_tan();
    run(&mut s, "sketch.line", json!({"points": [[-20, 0], [20, 0], [w, -10], [-w, -10], [-20, 0]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 30, "direction": "symmetric", "name": "Wedge", "operation": "new"}));
    let e = s.execute("solid.parting_draft", &json!({"plane": "XY", "angle": 1})).expect_err("refused").to_string();
    assert!(e.contains("already lean") && !e.contains("suppress that draft"), "{e}");
}

/// How many times the session's model has built a feature (a certified run after a fast one
/// counts again).
fn builds(s: &Session) -> usize {
    s.model.cache.lock().map(|c| c.built).unwrap_or(0)
}

/// C30, with "Certify geometry" off: a refusal of sides within 0.01° of square to the pull is
/// decided from the planes' exact normals, so it isn't run again certified (one build fewer than
/// a refused round, whose proved normals a certified run reads again), and it lists the sides.
#[test]
fn a_nearly_square_refusal_is_not_run_again_certified() {
    use solidcraft_doc::RefusedWhy;
    solidcraft_kernel::rigor::following_designs(|| {
        let mut s = Session::default();
        assert!(!s.doc.certify_geometry);
        run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Trapezoid"}));
        // sides lean in 0.005° going up (the sketch's second axis is −Z)
        let w = 20.0 - 10.0 * 0.005_f64.to_radians().det_tan();
        run(&mut s, "sketch.line", json!({"points": [[-20, 0], [20, 0], [w, -10], [-w, -10], [-20, 0]]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"distance": 30, "direction": "symmetric", "name": "Block", "operation": "new"}));
        let before = builds(&s);
        let e = s.execute("solid.parting_draft", &json!({"plane": "XY", "angle": 1})).expect_err("refused");
        let square = builds(&s) - before;
        let refused = e.refused_faces().unwrap_or_else(|| panic!("no faces listed: {e}"));
        let [group] = refused.groups.as_slice() else { panic!("{refused:?}") };
        assert_eq!((group.why, group.faces.len()), (RefusedWhy::NearlySquare, 2), "{refused:?}");

        let mut s = block(0.0, 10.0);
        run(&mut s, "solid.fillet", json!({"edges": [[20, 0, 10]], "radius": 2, "name": "TopRound"}));
        let before = builds(&s);
        // C52: the round would follow its drafted wall now; that wall kept undrafted keeps it refused
        let e = s.execute("solid.parting_draft", &json!({"plane": "XY", "angle": 1, "exclude": [[20, 0, 5]]})).expect_err("refused");
        let round = builds(&s) - before;
        assert!(e.refused_faces().is_some_and(|r| r.groups.iter().all(|g| g.why == RefusedWhy::TooLittle)), "{e}");
        assert_eq!(square + 1, round, "the round's refusal is run again certified, the square sides' isn't");
    });
}

/// C30, with "Certify geometry" off: a variable round's fast refusal lists it as a face that
/// can't be checked; the certified run, whose facts query fails on it ("status 1001"), doesn't
/// replace that list with its raw error.
#[test]
fn a_variable_round_keeps_its_refusal_list_when_the_certified_run_fails() {
    use solidcraft_doc::RefusedWhy;
    solidcraft_kernel::rigor::following_designs(|| {
        let mut s = Session::default();
        assert!(!s.doc.certify_geometry);
        run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20, "center": [0, 0, 0], "body_name": "B"}));
        run(
            &mut s,
            "solid.fillet",
            json!({"edges": [[0, 15, 10]], "radius": "2 mm", "type": "variable", "radius2": "5 mm", "start": [-20, 15, 10], "name": "Round"}),
        );
        let e = s.execute("solid.parting_draft", &json!({"plane": "XY", "angle": "1.5 deg", "method": "shrink", "body": "B"})).expect_err("refused");
        assert!(!e.to_string().contains("status 1001"), "{e}");
        let refused = e.refused_faces().unwrap_or_else(|| panic!("no faces listed: {e}"));
        assert!(
            refused.groups.iter().any(|g| g.why == RefusedWhy::Unproved && g.faces.iter().any(|f| f.feature.as_deref() == Some("Round"))),
            "{refused:?}"
        );
    });
}

/// Split names that clash with a body already there are changed to stay unique, and the reply
/// says so; a third name is refused; names without split are noted.
#[test]
fn split_names_that_cannot_be_used_are_reported() {
    let mut s = block(-5.0, 5.0);
    run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [100, 0, 0], "body_name": "Q"}));
    let r = run(&mut s, "solid.parting_draft", json!({"plane": "XY", "angle": 1, "split": true, "body": "Part", "body_names": ["Q", "R"]}));
    assert!(r["warning"].as_str().is_some_and(|w| w.contains("already named `Q`")), "{r}");
    let mut s = block(-5.0, 5.0);
    let e = s
        .execute("solid.parting_draft", &json!({"plane": "XY", "angle": 1, "split": true, "body_names": ["A", "B", "C"]}))
        .expect_err("refused")
        .to_string();
    assert!(e.contains("at most two names"), "{e}");
    let r = run(&mut s, "solid.parting_draft", json!({"plane": "XY", "angle": 1, "body_names": ["A", "B"]}));
    assert!(r["warning"].as_str().is_some_and(|w| w.contains("is for split")), "{r}");
}

/// An arc drawn through a rounded point (24.495 for √600) meets its wall 0.0028° off tangent, so
/// at the joint it leans back toward the parting plane by that much. Under the 0.01° undercut
/// threshold that's a drawing artefact: it's judged as an arc tangent to the wall (refused as a
/// round that can't follow), not as an undercut.
#[test]
fn a_lean_back_under_a_hundredth_of_a_degree_is_not_an_undercut() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "A"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 24.495], [-20, 24.495], [-20, -20], [20, -20], [20, 0]]}));
    run(&mut s, "sketch.arc.three_point", json!({"start": [20, 0], "through": [12.678, 17.678], "end": [0, 24.495]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 10, "operation": "new", "name": "Plate"}));
    let e = s
        .execute("solid.parting_draft", &json!({"plane": {"origin": [0, -5, 0], "normal": [0, 1, 0]}, "angle": 1.5}))
        .expect_err("refused")
        .to_string();
    assert!(!e.contains("undercut") && e.contains("can't follow"), "{e}");
}

/// A puck Ø30 × 20 with a 2 mm round on its top edge.
fn puck_with_a_top_round() -> Session {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 15, "height": 20, "base": [0, 0, 0], "axis": "Z", "body_name": "Puck"}));
    run(&mut s, "solid.fillet", json!({"edges": [[15, 0, 20]], "radius": 2, "name": "TopRound"}));
    s
}

/// Parted through its axis (XZ), the puck's side has natural draft and stays, its top tilts, so
/// the round between them can't stay and can't follow: refused by name, not with the kernel's
/// "wall is too thick".
#[test]
fn a_bosss_top_round_parted_through_its_axis_is_refused_by_name() {
    let mut s = puck_with_a_top_round();
    let e = s.execute("solid.parting_draft", &json!({"plane": "XZ", "angle": 1.5})).expect_err("refused").to_string();
    assert!(e.contains("can't follow") && e.contains("TopRound") && !e.contains("too thick"), "{e}");
}

/// A side leaning back 0.005°, within the undercut threshold: not an undercut, and not "already
/// leans away"; the kernel's draft takes only exact walls, so it's refused with what to do
///.
#[test]
fn a_side_within_the_threshold_of_square_is_refused_with_what_to_do() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Section"}));
    // sides widen 10·tan 0.005° over the 10 mm height (the sketch's second axis is −Z)
    let w = 20.0 + 10.0 * 0.005_f64.to_radians().det_tan();
    run(&mut s, "sketch.line", json!({"points": [[-20, 0], [20, 0], [w, -10], [-w, -10], [-20, 0]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 30, "direction": "symmetric", "name": "Block", "operation": "new"}));
    let e = s.execute("solid.parting_draft", &json!({"plane": "XY", "angle": 1.5})).expect_err("refused").to_string();
    // #31696 reworded this refusal; it read "is within 0.01° of square to the pull, but not exactly"
    assert!(
        e.contains("almost, but not exactly, along the pull (within 0.01°)")
            && e.contains("make them exactly along the pull where they're made")
            && !e.contains("undercut"),
        "{e}"
    );
}

/// A square window through a wall across the pull is closed inside one side: its top faces back
/// at the parting plane over the window's floor, an undercut needing a core, like a round hole
/// there. A pocket cut from the parting face stays open to it and drafts.
#[test]
fn a_window_through_a_wall_is_an_undercut_but_a_pocket_from_the_parting_face_is_not() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 60, "width": 10, "height": 50, "center": [0, 0, 25], "body_name": "Wall"}));
    run(
        &mut s,
        "solid.box",
        json!({"length": 20, "width": 10, "height": 20, "center": [0, 0, 25], "operation": "cut", "targets": ["Wall"], "name": "Window"}),
    );
    let e = s.execute("solid.parting_draft", &json!({"plane": "XY", "angle": 1.5})).expect_err("refused").to_string();
    assert!(e.contains("undercut") && e.contains("Window"), "{e}");
    let mut s = block(0.0, 20.0);
    run(
        &mut s,
        "solid.box",
        json!({"length": 20, "width": 10, "height": 5, "corner": [-10, -5, 0], "operation": "cut", "targets": ["Part"], "name": "Pocket"}),
    );
    let r = run(&mut s, "solid.parting_draft", json!({"plane": "XY", "angle": 1.5}));
    assert!(listed(&r, "left_alone").iter().any(|n| n.starts_with("F2")), "the pocket's ceiling is left alone: {r}");
}

/// A wall tapered 3° in its sketch, flush with a plate's edge: Enlarge grows the plate's side out
/// past the tapered face, which stays, and the kernel won't make the ledge. The refusal says to
/// try Shrink, which builds.
#[test]
fn enlarge_past_a_flush_tapered_wall_suggests_shrink() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 60, "width": 40, "height": 4, "center": [0, 0, 2], "body_name": "Plate"}));
    run(&mut s, "sketch.create", json!({"plane": "YZ", "name": "WallSk"}));
    let top = 20.0 - 25.0 * 3.0_f64.to_radians().det_tan();
    run(&mut s, "sketch.line", json!({"points": [[17, 4], [20, 4], [top, 29], [17, 29], [17, 4]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 60, "direction": "symmetric", "operation": "join", "targets": ["Plate"], "name": "Wall"}));
    if let Err(e) = s.execute("solid.parting_draft", &json!({"plane": "XY", "angle": 1.5})) {
        let e = e.to_string();
        assert!(e.contains("Try Shrink") && e.contains("from Wall") && !e.contains("offset_executive"), "{e}");
    }
    run(&mut s, "solid.parting_draft", json!({"plane": "XY", "angle": 1.5, "method": "shrink"}));
}

/// The same wall, held to its outcome: Enlarge is refused, never built, and the refusal names
/// Shrink and the tapered wall; Shrink builds.
#[test]
fn enlarge_past_a_flush_tapered_wall_is_refused_and_shrink_builds() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 60, "width": 40, "height": 4, "center": [0, 0, 2], "body_name": "Plate"}));
    run(&mut s, "sketch.create", json!({"plane": "YZ", "name": "WallSk"}));
    let top = 20.0 - 25.0 * 3.0_f64.to_radians().det_tan();
    run(&mut s, "sketch.line", json!({"points": [[17, 4], [20, 4], [top, 29], [17, 29], [17, 4]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 60, "direction": "symmetric", "operation": "join", "targets": ["Plate"], "name": "Wall"}));
    let features = s.doc.features.len();
    let e = s.execute("solid.parting_draft", &json!({"plane": "XY", "angle": 1.5})).expect_err("Enlarge is refused").to_string();
    assert!(e.contains("Try Shrink") && e.contains("from Wall") && !e.contains("offset_executive"), "{e}");
    assert_eq!(s.doc.features.len(), features, "nothing is added");
    run(&mut s, "solid.parting_draft", json!({"plane": "XY", "angle": 1.5, "method": "shrink"}));
}

/// The radii of `body`'s cylinders, from the faces list.
fn cylinder_radii(s: &mut Session, body: &str) -> Vec<f64> {
    let r = run(s, "model.faces", json!({"body": body}));
    r["faces"].as_array().expect("faces").iter().filter_map(|f| f["cylinder"]["radius"].as_f64()).collect()
}

/// Keep undrafted: a cored bore along the pull is left exactly as drawn (a cylinder of its own
/// radius) while the walls round it are drafted, parted on its face (flat back) and through its
/// middle, and the reply lists it as kept.
#[test]
fn a_kept_bore_stays_as_drawn() {
    for (z0, z1) in [(0.0, 20.0), (-10.0, 10.0)] {
        let mut s = block(z0, z1);
        run(
            &mut s,
            "solid.cylinder",
            json!({"radius": 5, "height": 60, "base": [0, 0, -30], "axis": "Z", "operation": "cut", "targets": ["Part"], "name": "Bore"}),
        );
        let r = run(&mut s, "solid.parting_draft", json!({"plane": "XY", "angle": 1.5, "exclude": [[5, 0, (z0 + z1) / 2.0 + 1.0]]}));
        assert!(listed(&r, "kept").iter().any(|n| n.starts_with("F2")), "{r}");
        assert_eq!(listed(&r, "drafted").len(), 4, "the four sides: {r}");
        let radii = cylinder_radii(&mut s, "Part");
        assert!(!radii.is_empty() && radii.iter().all(|r| (r - 5.0).abs() < 1e-9), "the bore is still R5: {radii:?}");
    }
}

/// Keep undrafted on a hole drilled across the pull, the refusal's first advice: the walls it
/// runs through are drafted round it, and the hole stays exactly as drawn (a later cut or a core
/// makes it).
#[test]
fn a_kept_hole_across_the_pull_lets_the_walls_round_it_draft() {
    let mut s = block(-10.0, 10.0);
    let hole = json!({"radius": 3, "height": 50, "base": [-25, 0, 5], "axis": "X", "operation": "cut", "targets": ["Part"], "name": "Cross"});
    run(&mut s, "solid.cylinder", hole);
    let r = run(&mut s, "solid.parting_draft", json!({"plane": "XY", "angle": 1, "exclude": [[0, 3, 5]]}));
    assert!(listed(&r, "kept").iter().any(|n| n.starts_with("F2")), "{r}");
    assert_eq!(listed(&r, "drafted").len(), 4, "the four sides: {r}");
    let radii = cylinder_radii(&mut s, "Part");
    assert!(!radii.is_empty() && radii.iter().all(|r| (r - 3.0).abs() < 1e-9), "the hole is still R3: {radii:?}");
}

/// A kept round tangent to a drafted side can't stay as drawn: refused by name, with what to do.
#[test]
fn a_kept_round_tangent_to_a_drafted_wall_is_refused() {
    let mut s = block(0.0, 20.0);
    run(&mut s, "solid.fillet", json!({"edges": [[20, 15, 10]], "radius": 5, "name": "Corner"}));
    let at = [20.0 - 5.0 + 5.0 * std::f64::consts::FRAC_1_SQRT_2, 15.0 - 5.0 + 5.0 * std::f64::consts::FRAC_1_SQRT_2, 10.0];
    let e = s.execute("solid.parting_draft", &json!({"plane": "XY", "angle": 1.5, "exclude": [at]})).expect_err("refused").to_string();
    // #31696 reworded this refusal; it read "is kept undrafted but is tangent to a drafted wall, so it can't stay as drawn",
    // with the advice "take them out of Keep undrafted, or keep the walls they touch too"
    assert!(
        // and the 12-22 wording review (#32671) "cannot" to "can't"
        e.contains("is tangent to a drafted wall and can't be kept undrafted")
            && e.contains("remove the listed face from Keep undrafted, or add the walls next to the listed face to Keep undrafted"),
        "{e}"
    );
}

/// The same kept round's refusal lists it for the dialog under a head that says it can't be kept
/// undrafted, not that faces can't be drafted at the angle: one group, the round from "Corner".
#[test]
fn a_kept_round_tangent_to_a_drafted_wall_is_listed_as_a_face_that_cannot_be_kept() {
    use solidcraft_doc::{RefusedHead, RefusedWhy};
    let mut s = block(0.0, 20.0);
    run(&mut s, "solid.fillet", json!({"edges": [[20, 15, 10]], "radius": 5, "name": "Corner"}));
    let at = [20.0 - 5.0 + 5.0 * std::f64::consts::FRAC_1_SQRT_2, 15.0 - 5.0 + 5.0 * std::f64::consts::FRAC_1_SQRT_2, 10.0];
    let e = s.execute("solid.parting_draft", &json!({"plane": "XY", "angle": 1.5, "exclude": [at]})).expect_err("refused");
    let refused = e.refused_faces().unwrap_or_else(|| panic!("no faces listed: {e}"));
    assert_eq!(refused.head, RefusedHead::Keep);
    let [group] = refused.groups.as_slice() else { panic!("{refused:?}") };
    assert_eq!(group.why, RefusedWhy::KeptTangent);
    let [face] = group.faces.as_slice() else { panic!("{refused:?}") };
    assert_eq!(face.feature.as_deref(), Some("Corner"), "{refused:?}");
}

/// The plane cuts one kept corner into two halves. It is still one selectable face, even
/// when the two sides ask for different angles and a separate bore also needs advice.
#[test]
fn a_kept_corner_across_the_plane_is_listed_once_with_two_angles() {
    use solidcraft_doc::{RefusedHead, RefusedWhy};
    let mut s = block(-10.0, 10.0);
    run(&mut s, "solid.fillet", json!({"edges": [[20, 15, 0]], "radius": 5, "name": "Corner"}));
    let diagonal = 5.0 * std::f64::consts::FRAC_1_SQRT_2;
    let params = json!({"plane": "XY", "angle": 1, "angle2": 2, "exclude": [[15.0 + diagonal, 10.0 + diagonal, 5.0]]});
    let e = s.execute("solid.parting_draft", &params).expect_err("kept tangent round");
    let listed = e.refused_faces().expect("listed");
    assert_eq!(listed.head, RefusedHead::Keep);
    assert_eq!(listed.groups.iter().map(|g| g.faces.len()).sum::<usize>(), 1);

    run(&mut s, "solid.cylinder", json!({"radius": 3, "height": 50, "base": [-25, 0, 5], "axis": "X", "operation": "cut", "targets": ["Part"]}));
    let e = s.execute("solid.parting_draft", &params).expect_err("kept round and cross bore");
    let listed = e.refused_faces().expect("listed");
    assert!(listed.groups.iter().any(|g| g.why == RefusedWhy::HoleAcross));
    let kept = listed.groups.iter().filter(|g| g.why == RefusedWhy::KeptTangent).flat_map(|g| &g.faces).collect::<Vec<_>>();
    assert_eq!(kept.len(), 1, "{listed:?}");
    assert_eq!(kept[0].feature.as_deref(), Some("Corner"));
}

/// A Keep undrafted pick on no face of the body is refused.
#[test]
fn a_keep_undrafted_pick_off_the_body_is_refused() {
    let mut s = block(0.0, 20.0);
    let e = s.execute("solid.parting_draft", &json!({"plane": "XY", "angle": 1.5, "exclude": [[100, 100, 100]]})).expect_err("refused").to_string();
    assert!(e.contains("no face") || e.contains("Keep undrafted") || e.contains("exclude"), "{e}");
}

/// The height that Enlarge grows the parting line by is the body's own reach along the parting
/// normal, not its box's: the same block drafted on a plane square to the axes, and turned 30°
/// about X with its parting plane turned with it, gives the same volume. Read from the box, the
/// turned block's height came out larger and Enlarge oversized it.
#[test]
fn a_tilted_parting_plane_measures_the_body_along_its_normal() {
    let volume = |s: &mut Session| measure(s).0;
    let mut square = block(-10.0, 10.0);
    run(&mut square, "solid.parting_draft", json!({"plane": "XY", "angle": 3}));
    let mut turned = block(-10.0, 10.0);
    run(&mut turned, "solid.move", json!({"bodies": ["Part"], "axis": [1, 0, 0], "angle": "30 deg"}));
    let (sin, cos) = (30.0_f64.to_radians().det_sin(), 30.0_f64.to_radians().det_cos());
    run(&mut turned, "solid.parting_draft", json!({"plane": {"origin": [0, 0, 0], "normal": [0, -sin, cos]}, "angle": 3}));
    let (a, b) = (volume(&mut square), volume(&mut turned));
    assert!((a - b).abs() < 1e-6 * a, "{a} vs {b}");
}

/// `exclude: []` is the same as no Keep undrafted at all, also under strict parameter checking.
#[test]
fn an_empty_keep_undrafted_list_is_accepted() {
    for check in [crate::schema::ParamCheck::Off, crate::schema::ParamCheck::Strict] {
        let mut s = block(-10.0, 10.0);
        s.param_check = check;
        let r = run(&mut s, "solid.parting_draft", json!({"plane": "XY", "angle": 3, "exclude": []}));
        assert_eq!(listed(&r, "drafted").len(), 4, "{check:?}: {r}");
    }
}

/// An edit that keeps the parting plane keeps the normal the feature was made with, so the
/// sides keep their names when only the angle changes, even after the plane was reversed
/// upstream.
#[test]
fn an_angle_edit_keeps_the_recorded_normal() {
    let mut s = block(-10.0, 10.0);
    run(&mut s, "solid.parting_draft", json!({"plane": "XY", "angle": 3, "split": true}));
    let id = last_feature(&s);
    let normal = |s: &Session| match s.doc.feature(id).map(|f| f.kind.clone()) {
        Some(solidcraft_doc::FeatureKind::PartingDraft { normal, .. }) => normal,
        other => panic!("{other:?}"),
    };
    // As if the feature had been made while the plane pointed the other way (reversed upstream
    // since): the recorded normal is the opposite of the plane's normal now.
    if let Some(solidcraft_doc::FeatureKind::PartingDraft { normal, .. }) = s.doc_mut().feature_mut(id).map(|f| &mut f.kind) {
        *normal = solidcraft_doc::Dir(normal.0 * -1.0);
    }
    let recorded = normal(&s);
    run(&mut s, "timeline.redefine", json!({"feature": id, "command": "solid.parting_draft", "params": {"plane": "XY", "angle": 5, "split": true}}));
    assert_eq!(normal(&s), recorded, "an angle edit keeps the recorded normal");
}

/// A body moved into its component the older way is shown through an offset saved under its
/// name. Split body's two sides don't have that offset, so they take it into their geometry, as
/// Split Body's pieces do: with the block shown 7 mm along y, both sides sit where it was shown.
#[test]
fn split_sides_keep_a_saved_body_offset() {
    let mut s = block(-10.0, 10.0);
    let mut offset = solidcraft_doc::IDENTITY;
    offset[3][1] = 7.0;
    std::sync::Arc::make_mut(&mut s.doc).body_offsets.insert("Part".into(), offset);
    s.model.evaluate(&s.doc);
    run(&mut s, "solid.parting_draft", json!({"plane": "XY", "angle": 3, "split": true}));
    let state = s.model.state();
    for name in ["Part (pos)", "Part (neg)"] {
        let b = state.body(name).unwrap_or_else(|| panic!("{name}")).body.exact_bounds().unwrap();
        let middle = 0.5 * (b.min.y + b.max.y);
        assert!((middle - 7.0).abs() < 1e-6, "{name}: {b:?}");
    }
}

/// A construction plane in another, moved component parts where that component shows it: a
/// plane 1 above XY in a component moved 4 up parts the root block at 5, as the plane at 5 given
/// by its numbers does.
#[test]
fn a_construction_plane_of_a_moved_component_parts_where_it_is_shown() {
    let mut by_numbers = block(0.0, 10.0);
    run(&mut by_numbers, "solid.parting_draft", json!({"plane": {"origin": [0, 0, 5], "normal": [0, 0, 1]}, "angle": 3}));
    let mut s = block(0.0, 10.0);
    let planes = run(&mut s, "component.create", json!({"name": "Planes", "grounded": false}));
    run(&mut s, "construct.plane.offset", json!({"base": "XY", "offset": 1, "name": "Mid"}));
    run(&mut s, "occurrence.move", json!({"occurrence": planes["occurrence"], "translate": [0, 0, 4]}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "solid.parting_draft", json!({"plane": "Mid", "angle": 3, "body": "Part"}));
    let (a, b) = (measure(&mut by_numbers).0, measure(&mut s).0);
    assert!((a - b).abs() < 1e-6 * a, "{a} vs {b}");
}

/// However small the angle asked, upright walls are walls to draft, never faces that already
/// have it.
#[test]
fn a_tiny_angle_never_reads_upright_walls_as_already_drafted() {
    let mut s = block(0.0, 10.0);
    if let Ok(r) = s.execute("solid.parting_draft", &json!({"plane": "XY", "angle": "0.00000001 deg"})) {
        assert!(r["faces"]["kept_taper"].as_array().is_none_or(Vec::is_empty), "{r}");
    }
}

/// The same tiny angle, held to its outcome: the draft builds, and the block's four upright
/// sides are listed as drafted, none as already having the draft.
#[test]
fn a_tiny_angle_drafts_upright_walls() {
    let mut s = block(0.0, 10.0);
    let r = run(&mut s, "solid.parting_draft", json!({"plane": "XY", "angle": "0.00000001 deg"}));
    assert!(r["faces"]["kept_taper"].as_array().is_some_and(Vec::is_empty), "{r}");
    assert_eq!(listed(&r, "drafted").len(), 4, "{r}");
}

/// Split body's two sides are pieces of the body: they take its material, as Split Body's do.
#[test]
fn split_sides_take_the_body_s_material() {
    let mut s = block(-10.0, 10.0);
    run(&mut s, "material.assign", json!({"bodies": ["Part"], "material": "Steel"}));
    let want = s.doc.materials.get("Part").cloned();
    assert!(want.is_some());
    run(&mut s, "solid.parting_draft", json!({"plane": "XY", "angle": 3, "split": true}));
    for side in ["Part (pos)", "Part (neg)"] {
        assert_eq!(s.doc.materials.get(side), want.as_ref(), "{side}");
    }
}

/// A placed Parting Draft with no body named, split into two: redefining it with a new angle
/// finds the body it drafted (the one before it), not the two it made.
#[test]
fn redefining_a_placed_split_without_a_body_finds_the_body_before_it() {
    let mut s = Session::default();
    let part = run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 10, "corner": [0, 0, 0], "body_name": "Block"}));
    run(&mut s, "occurrence.move", json!({"occurrence": part["occurrence"], "translate": [0, 0, 100]}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let plane = json!({"origin": [10, 10, 105], "normal": [0, 0, 1]});
    run(&mut s, "solid.parting_draft", json!({"plane": plane, "angle": 3, "split": true}));
    let id = last_feature(&s);
    run(&mut s, "timeline.redefine", json!({"feature": id, "command": "solid.parting_draft", "params": {"plane": plane, "angle": 5, "split": true}}));
    let state = s.model.state();
    assert!(
        state.body("Block (pos)").is_some() && state.body("Block (neg)").is_some(),
        "{:?}",
        state.bodies.iter().map(|b| &b.name).collect::<Vec<_>>()
    );
}

/// Split's availability for a plane picked where the view shows it: a block 30 high in a
/// component moved 10 down crosses the design's XY plane (at its own z = 10), so there is
/// something to split; a plane at its bottom, 10 below XY, only touches it.
#[test]
fn a_shown_plane_through_a_moved_component_s_block_has_two_sides() {
    let mut s = Session::default();
    let part = run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 30, "corner": [0, 0, 0], "body_name": "Block"}));
    run(&mut s, "occurrence.move", json!({"occurrence": part["occurrence"], "translate": [0, 0, -10]}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let xy = json!({"origin": [0, 0, 0], "normal": [0, 0, 1]});
    assert!(!s.parting_draft_flat_back_shown(&xy, Some("Block"), None));
    let bottom = json!({"origin": [0, 0, -10], "normal": [0, 0, 1]});
    assert!(s.parting_draft_flat_back_shown(&bottom, Some("Block"), None));
    // editing a split of it, after which only its sides are in the model: read as it was before
    run(&mut s, "solid.parting_draft", json!({"body": "Block", "plane": xy, "angle": 3, "split": true}));
    let id = last_feature(&s);
    assert!(!s.parting_draft_flat_back_shown(&xy, Some("Block"), Some(id)));
    assert!(s.parting_draft_flat_back_shown(&bottom, Some("Block"), Some(id)));
}

/// The same with the body named: after the split only its sides are in the model, so the named
/// body and its frame come from the state before the feature too, and a plane whose origin lies
/// off the block (in the air beside it) still parts it at its middle.
#[test]
fn redefining_a_placed_split_of_a_named_body_finds_the_body_before_it() {
    let mut s = Session::default();
    let part = run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 10, "corner": [0, 0, 0], "body_name": "Block"}));
    run(&mut s, "occurrence.move", json!({"occurrence": part["occurrence"], "translate": [0, 0, 100]}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let plane = json!({"origin": [1000, 1000, 105], "normal": [0, 0, 1]});
    run(&mut s, "solid.parting_draft", json!({"body": "Block", "plane": plane, "angle": 3, "split": true}));
    let id = last_feature(&s);
    run(
        &mut s,
        "timeline.redefine",
        json!({"feature": id, "command": "solid.parting_draft", "params": {"body": "Block", "plane": plane, "angle": 5, "split": true}}),
    );
    let state = s.model.state();
    let names: Vec<&String> = state.bodies.iter().map(|b| &b.name).collect();
    assert!(state.body("Block (pos)").is_some() && state.body("Block (neg)").is_some(), "{names:?}");
    // the two sides are the whole block, drafted at 5 degrees
    let (volume, _, _, count) = measure(&mut s);
    assert!(count == 2 && (volume - 4000.0).abs() < 400.0, "{count} bodies, {volume} mm³");
}

/// Each listed face of `e`'s refusal of `body` is the face of that index in the body before the
/// feature, by name: the list's face numbers are the body's own.
fn listed_faces_are_the_body_s(s: &Session, e: &crate::EngineError, body: &str) {
    let refused = e.refused_faces().unwrap_or_else(|| panic!("no faces listed: {e}"));
    assert_eq!(refused.body, body);
    let state = s.model.state();
    let names = solidcraft_doc::naming::face_names(state.body(body).expect("the body"));
    for f in refused.groups.iter().flat_map(|g| &g.faces) {
        assert_eq!(names.get(f.face), Some(&f.name), "the face index is the body's: {f:?}");
    }
}

/// A hole cut before Split Body, then Parting Draft on the piece the split made: the cut comes
/// before the feature that made the piece, so Parting Draft can't move before it. Neither the
/// list nor the error's words name it to draft before; both say to keep the hole undrafted.
#[test]
fn a_hole_cut_before_a_split_is_never_named_to_draft_before() {
    use solidcraft_doc::RefusedWhy;
    let mut s = block(-10.0, 10.0);
    run(
        &mut s,
        "solid.cylinder",
        json!({"radius": 3, "height": 50, "base": [-25, 0, 5], "axis": "X", "operation": "cut", "targets": ["Part"], "name": "CrossHole"}),
    );
    run(&mut s, "solid.split_body", json!({"body": "Part", "plane": {"origin": [0, 0, 0], "normal": [1, 0, 0]}}));
    // the split's new piece (the first keeps the body's name and its feature)
    let piece = s.model.state().bodies.iter().map(|b| b.name.clone()).find(|n| n != "Part").expect("the split's piece");
    let e = s.execute("solid.parting_draft", &json!({"plane": "XY", "angle": 1, "body": piece})).expect_err("refused");
    listed_faces_are_the_body_s(&s, &e, &piece);
    let refused = e.refused_faces().expect("listed");
    let [group] = refused.groups.as_slice() else { panic!("{refused:?}") };
    assert_eq!(group.why, RefusedWhy::HoleAcross);
    assert!(group.move_before.is_empty(), "{:?}", group.move_before);
    let words = e.to_string();
    // The 12-22 wording review (#32671) reworded this; it read "…): keep them undrafted"
    assert!(words.contains("): keep undrafted") && !words.contains("before"), "{words}");
}

/// A flat back (the plane on the block's bottom) refuses a hole across the pull through its own
/// path: the list names the hole's walls by the body's face numbers, as hole walls of the cut,
/// with no feature to move before.
#[test]
fn a_flat_back_refusal_lists_the_body_s_own_faces() {
    use solidcraft_doc::{RefusedKind, RefusedWhy};
    let mut s = block(0.0, 10.0);
    run(
        &mut s,
        "solid.cylinder",
        json!({"radius": 3, "height": 50, "base": [-25, 0, 5], "axis": "X", "operation": "cut", "targets": ["Part"], "name": "CrossHole"}),
    );
    assert!(s.parting_draft_flat_back(&json!("XY"), Some("Part"), None), "the plane lies on the bottom face");
    let e = s.execute("solid.parting_draft", &json!({"plane": "XY", "angle": 1})).expect_err("refused");
    listed_faces_are_the_body_s(&s, &e, "Part");
    let refused = e.refused_faces().expect("listed");
    let [group] = refused.groups.as_slice() else { panic!("{refused:?}") };
    assert_eq!((group.why, group.move_before.clone()), (RefusedWhy::HoleAcross, Vec::<String>::new()));
    assert!(
        !group.faces.is_empty() && group.faces.iter().all(|f| f.feature.as_deref() == Some("CrossHole") && f.kind == RefusedKind::HoleWall),
        "{group:?}"
    );
}

/// A round added by Fillet along a top edge, through the list: rounds that can't follow, each
/// a round made by the fillet, with the fillet to move before, as the words say.
#[test]
fn a_later_fillet_is_listed_as_rounds_to_move_the_draft_before() {
    use solidcraft_doc::{RefusedKind, RefusedWhy};
    let mut s = block(0.0, 10.0);
    run(&mut s, "solid.fillet", json!({"edges": [[20, 0, 10]], "radius": 2, "name": "TopRound"}));
    // C52: the round would follow its drafted wall now; that wall kept undrafted keeps it refused
    let e = s.execute("solid.parting_draft", &json!({"plane": "XY", "angle": 1, "exclude": [[20, 0, 5]]})).expect_err("refused");
    listed_faces_are_the_body_s(&s, &e, "Part");
    let refused = e.refused_faces().expect("listed");
    let [group] = refused.groups.as_slice() else { panic!("{refused:?}") };
    assert_eq!((group.why, group.move_before.clone()), (RefusedWhy::TooLittle, vec!["TopRound".to_string()]));
    assert!(
        !group.faces.is_empty() && group.faces.iter().all(|f| f.feature.as_deref() == Some("TopRound") && f.kind == RefusedKind::Round),
        "{group:?}"
    );
    assert!(e.to_string().contains("move Parting Draft before TopRound in the History"), "{e}");
}

/// The boss off the parting plane, through the list: undercuts, with no feature to move before
/// (moving the draft doesn't free an undercut), its faces the body's own.
#[test]
fn a_boss_off_the_parting_plane_is_listed_as_undercuts() {
    use solidcraft_doc::RefusedWhy;
    let mut s = block(0.0, 6.0);
    run(&mut s, "solid.cylinder", json!({"radius": 4, "height": 4, "base": [12, 0, 6], "axis": "Z", "operation": "join", "targets": ["Part"]}));
    let e = s.execute("solid.parting_draft", &json!({"plane": "YZ", "angle": 1})).expect_err("refused");
    listed_faces_are_the_body_s(&s, &e, "Part");
    let refused = e.refused_faces().expect("listed");
    let undercuts = refused.groups.iter().find(|g| g.why == RefusedWhy::Undercut).unwrap_or_else(|| panic!("{refused:?}"));
    assert!(!undercuts.faces.is_empty() && undercuts.move_before.is_empty(), "{undercuts:?}");
}

/// A full round of the body's main shape, made by a join (a barrel between a block's sides, like
/// a pillow block's housing), one side kept undrafted: it can't follow the drafted walls, and no
/// feature is named to move before (F2). (Before full rounds could follow, the barrel was
/// refused with no side kept; it follows two drafted sides now.) A later Fillet's round in the same group is
/// still told to come after the draft, and the barrel's faces apart from it.
#[test]
fn a_joined_round_gets_no_advice_to_move_before_it() {
    let mut s = block(0.0, 10.0);
    run(
        &mut s,
        "solid.cylinder",
        json!({"radius": 20, "height": 30, "base": [0, -15, 10], "axis": "Y", "operation": "join", "targets": ["Part"], "name": "Barrel"}),
    );
    let e = s.execute("solid.parting_draft", &json!({"plane": plane_at(5.0), "angle": 1, "exclude": [[20, 0, 8]]})).expect_err("refused").to_string();
    assert!(e.contains("from Barrel") && e.contains("): these can't follow the drafted walls yet"), "{e}");
    assert!(!e.contains("before Barrel") && !e.contains("square") && !e.contains("undrafted"), "{e}");
    run(&mut s, "solid.fillet", json!({"edges": [[20, 0, 0]], "radius": 2, "name": "BottomRound"}));
    let e = s.execute("solid.parting_draft", &json!({"plane": plane_at(5.0), "angle": 1, "exclude": [[20, 0, 8]]})).expect_err("refused").to_string();
    assert!(
        e.contains(
            "move Parting Draft before BottomRound in the History, so the rounds come after it; those from Barrel can't follow the drafted walls yet"
        ) && !e.contains("before Barrel"),
        "{e}"
    );
}

/// A hole drilled at a slant to the pull is a hole not square to the parting plane, with the
/// hole group's advice, not an undercut (F13).
#[test]
fn an_angled_hole_is_refused_as_a_hole() {
    let mut s = block(-10.0, 10.0);
    run(
        &mut s,
        "solid.cylinder",
        json!({"radius": 2, "height": 45, "base": [-20, 0, -15], "axis": [1, 0, 1], "operation": "cut", "targets": ["Part"], "name": "AngledHole"}),
    );
    let e = s.execute("solid.parting_draft", &json!({"plane": "XY", "angle": 1})).expect_err("refused").to_string();
    // The 12-22 wording review (#32671) reworded this; it read "… not square to the parting plane (…): keep them undrafted"
    assert!(e.contains("that may need a core") && e.contains("from AngledHole") && e.contains("keep undrafted"), "{e}");
    assert!(!e.contains("undercut"), "{e}");
}

/// Faces of a later Fillet's round that can't be checked for draft (a variable round) get the
/// advice its other faces would, to move Parting Draft before the Fillet, not "by hand" (F5).
#[test]
fn a_fillet_s_faces_that_can_t_be_checked_get_the_fillet_s_advice() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20, "center": [0, 0, 0], "body_name": "B"}));
    run(
        &mut s,
        "solid.fillet",
        json!({"edges": [[0, 15, 10]], "radius": 2, "type": "variable", "radius2": 5, "start": [-20, 15, 10], "name": "Round"}),
    );
    let e = s.execute("solid.parting_draft", &json!({"plane": "XY", "angle": 1.5, "body": "B"})).expect_err("refused").to_string();
    assert!(e.contains("can't be checked for draft") && e.contains("move Parting Draft before Round in the History"), "{e}");
    assert!(!e.contains("by hand"), "{e}");
}

/// A later feature aimed at a body whose name Split body changed is refused and told the
/// bodies to pick, both ways (F3): turned on, the body split into its sides; turned off, the
/// sides joined into the body again. It never guesses.
#[test]
fn a_feature_aimed_at_a_body_split_renamed_names_the_choices() {
    let failing = |r: &Value| {
        r["failing"].as_array().map(|f| f.iter().map(|x| x["error"].as_str().unwrap_or("").to_string()).collect::<Vec<_>>()).unwrap_or_default()
    };
    let mut s = block(-10.0, 10.0);
    run(&mut s, "solid.parting_draft", json!({"plane": "XY", "angle": 1, "name": "PD"}));
    run(&mut s, "solid.cylinder", json!({"radius": 3, "height": 30, "base": [0, 0, -15], "operation": "cut", "targets": ["Part"], "name": "Bore"}));
    let r = run(&mut s, "timeline.edit", json!({"feature": "PD", "set": {"split": true}}));
    assert!(failing(&r).iter().any(|e| e.contains("unknown body `Part`") && e.contains("pick Part (pos) or Part (neg)")), "{r}");

    let mut s = block(-10.0, 10.0);
    run(&mut s, "solid.parting_draft", json!({"plane": "XY", "angle": 1, "split": true, "name": "PD"}));
    run(
        &mut s,
        "solid.cylinder",
        json!({"radius": 3, "height": 30, "base": [0, 0, -15], "operation": "cut", "targets": ["Part (pos)"], "name": "Bore"}),
    );
    let r = run(&mut s, "timeline.edit", json!({"feature": "PD", "set": {"split": false}}));
    assert!(failing(&r).iter().any(|e| e.contains("unknown body `Part (pos)`") && e.contains("pick Part")), "{r}");
}

/// A corner round drawn in the sketch that made the body, between two walls at a right angle (not
/// a full round), is told to be drawn square there and rounded after the draft (F2).
#[test]
fn a_sketch_corner_round_is_told_to_be_drawn_square() {
    let mut s =
        plate_with_arc(json!([[-20, 15], [-20, -15], [20, -15], [20, 13]]), [[20.0, 13.0], [18.0, 15.0], [18.0, 13.0]], json!([[18, 15], [-20, 15]]));
    // the arc would follow its drafted wall now (the kernel's draft rebuilds it); that wall kept
    // undrafted keeps it refused
    let e = s.execute("solid.parting_draft", &json!({"plane": "XZ", "angle": 1, "exclude": [[20, 0, 5]]})).expect_err("refused").to_string();
    assert!(e.contains("from Plate") && e.contains("draw these corners square in Plate, then round them after the draft"), "{e}");
    assert!(!e.contains("before Plate") && !e.contains("can't follow the drafted walls yet;"), "{e}");
}

/// A Fillet followed by a join on the same body: moving Parting Draft before the Fillet would
/// bring the join after the draft too, undrafted, so the Fillet's rounds aren't told to (review
/// of F2).
#[test]
fn a_fillet_before_a_join_is_not_named_to_move_before() {
    let mut s = block(0.0, 10.0);
    run(&mut s, "solid.fillet", json!({"edges": [[20, 0, 0]], "radius": 2, "name": "BottomRound"}));
    run(&mut s, "solid.cylinder", json!({"radius": 4, "height": 10, "base": [0, 0, 10], "operation": "join", "targets": ["Part"], "name": "Post"}));
    // C52: the round would follow its drafted wall now; that wall kept undrafted keeps it refused
    let e = s.execute("solid.parting_draft", &json!({"plane": plane_at(5.0), "angle": 1, "exclude": [[20, 0, 4]]})).expect_err("refused").to_string();
    assert!(e.contains("from BottomRound") && !e.contains("before BottomRound"), "{e}");
}

/// An unknown body that no Parting Draft split or joined keeps its plain error, with no bodies
/// offered, even after a Parting Draft (review of F3).
#[test]
fn an_unknown_body_split_never_named_keeps_its_plain_error() {
    let mut s = block(-10.0, 10.0);
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [40, 0, 0], "body_name": "Other", "name": "OtherBox"}));
    run(&mut s, "solid.parting_draft", json!({"plane": "XY", "angle": 1, "body": "Part", "name": "PD"}));
    run(&mut s, "solid.cylinder", json!({"radius": 2, "height": 30, "base": [45, 5, -10], "operation": "cut", "targets": ["Other"], "name": "Bore"}));
    let r = s.execute("timeline.suppress", &json!({"feature": "OtherBox"}));
    let said = match r {
        Ok(v) => v.to_string(),
        Err(e) => e.to_string(),
    };
    let error = s.model.result(last_feature(&s)).and_then(|r| r.error.clone()).unwrap_or_default();
    assert!(error.contains("unknown body `Other`") && !error.contains("pick"), "{error} / {said}");
}

/// The list of `e`'s refusal for reason `why`.
fn group_of(e: &crate::EngineError, why: solidcraft_doc::RefusedWhy) -> solidcraft_doc::RefusedGroup {
    let refused = e.refused_faces().unwrap_or_else(|| panic!("no faces listed: {e}"));
    refused.groups.iter().find(|g| g.why == why).cloned().unwrap_or_else(|| panic!("no {why:?} group: {refused:?}"))
}

/// An inside round drawn as an arc in the profile that made the body is listed as a round, a hole
/// drawn there as a whole circle as a hole wall; both in the group of holes and inside rounds not
/// square to the parting plane (12-15 review, the hole group's kind words).
#[test]
fn a_profile_arc_is_listed_as_a_round_and_a_drawn_circle_as_a_hole_wall() {
    use solidcraft_doc::{RefusedKind, RefusedWhy};
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Ell"}));
    run(&mut s, "sketch.line", json!({"points": [[-5, 5], [20, 5], [20, 0], [-20, 0], [-20, 20], [-10, 20], [-10, 10]]}));
    run(&mut s, "sketch.arc.center_point", json!({"center": [-5, 10], "start": [-10, 10], "end": [-5, 5]}));
    run(&mut s, "sketch.circle.center", json!({"center": [-15, 14], "radius": 2}));
    run(&mut s, "sketch.finish", json!({}));
    run(
        &mut s,
        "solid.extrude",
        json!({"profiles": [{"point": [10, 2]}], "distance": 30, "direction": "symmetric", "name": "Plate", "operation": "new"}),
    );
    // C52: the inside round would go to the kernel's draft beside its drafted wall (x = −10) now;
    // that wall kept undrafted keeps it in the hole group
    let e = s.execute("solid.parting_draft", &json!({"plane": "XY", "angle": 1, "exclude": [[-10, 0, -15]]})).expect_err("refused");
    let group = group_of(&e, RefusedWhy::HoleAcross);
    let kinds: Vec<RefusedKind> = group.faces.iter().filter(|f| f.feature.as_deref() == Some("Plate")).map(|f| f.kind).collect();
    assert!(kinds.contains(&RefusedKind::Round) && kinds.contains(&RefusedKind::HoleWall), "{group:?}");
    assert!(group.move_before.is_empty(), "{group:?}");
}

/// An angled hole is listed as hole walls in the hole group, not as rounds among the undercuts
/// (F13).
#[test]
fn an_angled_hole_is_listed_as_hole_walls() {
    use solidcraft_doc::{RefusedKind, RefusedWhy};
    let mut s = block(-10.0, 10.0);
    run(
        &mut s,
        "solid.cylinder",
        json!({"radius": 2, "height": 45, "base": [-20, 0, -15], "axis": [1, 0, 1], "operation": "cut", "targets": ["Part"], "name": "AngledHole"}),
    );
    let e = s.execute("solid.parting_draft", &json!({"plane": "XY", "angle": 1})).expect_err("refused");
    let group = group_of(&e, RefusedWhy::HoleAcross);
    assert!(group.faces.iter().all(|f| f.feature.as_deref() == Some("AngledHole") && f.kind == RefusedKind::HoleWall), "{group:?}");
    let refused = e.refused_faces().expect("listed");
    assert!(refused.groups.iter().all(|g| g.why != RefusedWhy::Undercut), "{refused:?}");
}

/// Rows in a group follow the History: a hole cut first is listed before one cut after it,
/// whatever the body's face order (F11).
#[test]
fn rows_in_a_group_follow_the_history() {
    use solidcraft_doc::RefusedWhy;
    let mut s = block(-10.0, 10.0);
    run(
        &mut s,
        "solid.cylinder",
        json!({"radius": 2, "height": 50, "base": [-25, 5, 5], "axis": "X", "operation": "cut", "targets": ["Part"], "name": "HoleA"}),
    );
    run(
        &mut s,
        "solid.cylinder",
        json!({"radius": 2, "height": 50, "base": [-25, -5, 5], "axis": "X", "operation": "cut", "targets": ["Part"], "name": "HoleB"}),
    );
    run(
        &mut s,
        "solid.cylinder",
        json!({"radius": 2, "height": 40, "base": [0, -20, -5], "axis": "Y", "operation": "cut", "targets": ["Part"], "name": "Cross"}),
    );
    let e = s.execute("solid.parting_draft", &json!({"plane": "XY", "angle": 1})).expect_err("refused");
    let group = group_of(&e, RefusedWhy::HoleAcross);
    let order: Vec<&str> = group.faces.iter().filter_map(|f| f.feature.as_deref()).collect();
    let at = |n: &str| ["HoleA", "HoleB", "Cross"].iter().position(|x| *x == n).unwrap_or(usize::MAX);
    assert!(order.len() >= 3 && order.windows(2).all(|w| at(w[0]) <= at(w[1])), "{order:?}");
}

/// A Fillet's faces that can't be checked name the Fillet to move before in the list too (F5).
#[test]
fn a_fillet_s_unchecked_faces_are_listed_with_the_fillet_to_move_before() {
    use solidcraft_doc::RefusedWhy;
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20, "center": [0, 0, 0], "body_name": "B"}));
    run(
        &mut s,
        "solid.fillet",
        json!({"edges": [[0, 15, 10]], "radius": 2, "type": "variable", "radius2": 5, "start": [-20, 15, 10], "name": "Round"}),
    );
    let e = s.execute("solid.parting_draft", &json!({"plane": "XY", "angle": 1.5, "body": "B"})).expect_err("refused");
    assert_eq!(group_of(&e, RefusedWhy::Unproved).move_before, vec!["Round".to_string()]);
}

/// Rounds that can't follow carry each part of their advice for the list: a later Fillet to move
/// before, a joined full round that can't follow yet (one block side kept undrafted, as
/// above), and a corner round of the body's sketch to draw square there (F2).
#[test]
fn rounds_that_can_t_follow_are_listed_with_each_part_of_their_advice() {
    use solidcraft_doc::RefusedWhy;
    let mut s = block(0.0, 10.0);
    run(
        &mut s,
        "solid.cylinder",
        json!({"radius": 20, "height": 30, "base": [0, -15, 10], "axis": "Y", "operation": "join", "targets": ["Part"], "name": "Barrel"}),
    );
    run(&mut s, "solid.fillet", json!({"edges": [[20, 0, 0]], "radius": 2, "name": "BottomRound"}));
    let e = s.execute("solid.parting_draft", &json!({"plane": plane_at(5.0), "angle": 1, "exclude": [[20, 0, 8]]})).expect_err("refused");
    let group = group_of(&e, RefusedWhy::TooLittle);
    assert_eq!(
        (group.move_before.clone(), group.draw_square.clone(), group.cannot_follow.clone()),
        (vec!["BottomRound".to_string()], Vec::new(), Some(vec!["Barrel".to_string()]))
    );

    let mut s =
        plate_with_arc(json!([[-20, 15], [-20, -15], [20, -15], [20, 13]]), [[20.0, 13.0], [18.0, 15.0], [18.0, 13.0]], json!([[18, 15], [-20, 15]]));
    // the arc would follow its drafted wall now; that wall kept undrafted keeps it refused
    let e = s.execute("solid.parting_draft", &json!({"plane": "XZ", "angle": 1, "exclude": [[20, 0, 5]]})).expect_err("refused");
    let group = group_of(&e, RefusedWhy::TooLittle);
    assert_eq!((group.move_before.clone(), group.draw_square.clone(), group.cannot_follow.clone()), (Vec::new(), vec!["Plate".to_string()], None));
}

/// An 80 × 60 × 10 block under the plane z = 0 and a loft on it up to z = 40, between ellipses
/// 30 × 20 and (30 + `w`) × (20 + `w`) (#35612): the loft's side, one freeform face, widens
/// away from the plane for `w` > 0 (leaning back toward it, by atan(w / 40) at the ends of the
/// ellipses' axes and at least 0.98 of that between them) and narrows for `w` < 0. The block's
/// sides are walls along the pull, so the body isn't one with nothing to draft.
fn block_and_loft(w: f64) -> Session {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 80, "width": 60, "height": 10, "center": [0, 0, -5], "body_name": "Part"}));
    for (name, z, a, b) in [("Low", 0.0, 30.0, 20.0), ("High", 40.0, 30.0 + w, 20.0 + w)] {
        run(&mut s, "sketch.create", json!({"name": name, "plane": {"origin": [0, 0, z], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}}));
        run(&mut s, "sketch.ellipse", json!({"center": [0, 0], "major": [a, 0], "minor_radius": b}));
        run(&mut s, "sketch.finish", json!({}));
    }
    run(&mut s, "solid.loft", json!({"sections": [{"sketch": "Low"}, {"sketch": "High"}], "operation": "join", "name": "Loft1"}));
    s
}

/// The loft's side widening by `lean` degrees ([`block_and_loft`]).
fn block_and_loft_leaning_back(lean: f64) -> Session {
    block_and_loft(40.0 * t(lean))
}

/// What a freeform face with less than the angle is refused with: its own reason, never an
/// undercut, and the advice for it, listed under its own heading.
fn assert_refused_as_freeform(s: &mut Session, params: Value, feature: &str) {
    use solidcraft_doc::RefusedWhy;
    let e = s.execute("solid.parting_draft", &params).expect_err("refused");
    let words = e.to_string();
    // The 12-22 wording review (#32671) reworded this; it read "Parting Draft can't tilt freeform faces: shape them with draft in their own
    // feature, or keep them undrafted"
    let advice = format!("Parting Draft can't tilt freeform faces: keep undrafted if they draw from the mold, otherwise build draft into {feature}");
    assert!(words.contains("freeform face") && words.contains(feature) && words.contains(&advice) && !words.contains("undercut"), "{words}");
    let refused = e.refused_faces().expect("listed");
    assert!(refused.groups.iter().any(|g| g.why == RefusedWhy::FreeformLess && !g.faces.is_empty()), "{refused:?}");
    assert!(refused.groups.iter().all(|g| g.why != RefusedWhy::Undercut), "{refused:?}");
}

/// #35612: the issue's loft between ellipses 30 × 20 at x = 0 and 20 × 12 at x = 100, parted on
/// XZ. Its side is square to the pull only on the parting line and leans away everywhere else,
/// but the range the kernel proves for a freeform face's normals reached past a quarter turn
/// by about a degree there, so it was refused as an undercut. A point of it has less than the
/// angle (the parting line, 0°), so it's refused as a freeform face with too little draft.
#[test]
fn a_loft_square_to_the_pull_only_at_the_parting_line_is_not_an_undercut() {
    let mut s = Session::default();
    for (name, x, a, b) in [("S0", 0.0, 30.0, 20.0), ("S1", 100.0, 20.0, 12.0)] {
        run(&mut s, "sketch.create", json!({"name": name, "plane": {"origin": [x, 0, 0], "x_dir": [0, 1, 0], "y_dir": [0, 0, 1]}}));
        run(&mut s, "sketch.ellipse", json!({"center": [0, 0], "major": [a, 0], "minor_radius": b}));
        run(&mut s, "sketch.finish", json!({}));
    }
    run(&mut s, "solid.loft", json!({"sections": [{"sketch": "S0"}, {"sketch": "S1"}], "name": "Loft1"}));
    assert_refused_as_freeform(&mut s, json!({"plane": "XZ", "angle": "2 deg"}), "Loft1");
}

/// A freeform wall along the pull everywhere (a loft between equal ellipses) and a sweep's walls
/// (a 12 × 4 profile swept along a curve in the YZ plane, its sides from lines along x: every
/// normal square to x, as in Model C's column): 0° walls, refused as freeform faces with too
/// little draft, not as undercuts.
#[test]
fn freeform_walls_along_the_pull_are_refused_as_too_little_draft_not_undercuts() {
    let mut s = block_and_loft(0.0);
    assert_refused_as_freeform(&mut s, json!({"plane": "XY", "angle": 2}), "Loft1");
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"name": "Prof", "plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}}));
    run(&mut s, "sketch.line", json!({"points": [[-6, -2], [6, -2], [6, 2], [-6, 2], [-6, -2]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.create", json!({"name": "Path", "plane": {"origin": [0, 0, 0], "x_dir": [0, 1, 0], "y_dir": [0, 0, 1]}}));
    let wire = run(&mut s, "sketch.spline.control_point", json!({"points": [[0, 0], [0, 20], [10, 35], [10, 60]]}))["curves"][0]
        .as_str()
        .expect("the path")
        .to_string();
    run(&mut s, "sketch.finish", json!({}));
    run(
        &mut s,
        "solid.sweep",
        json!({"sketch": "Prof", "path_sketch": "Path", "path": [wire], "operation": "new", "body_name": "Col", "name": "Sweep1"}),
    );
    assert_refused_as_freeform(&mut s, json!({"plane": "YZ", "angle": 1}), "Sweep1");
}

/// A freeform face that truly leans back toward the parting plane by more than 0.01° (by
/// 0.0196° to 0.02°, and by 0.0108° to 0.011°) is an undercut: a point of it is proved to.
#[test]
fn a_freeform_face_leaning_back_past_a_hundredth_of_a_degree_is_an_undercut() {
    for lean in [0.02, 0.011] {
        let mut s = block_and_loft_leaning_back(lean);
        let e = s.execute("solid.parting_draft", &json!({"plane": "XY", "angle": 2})).expect_err("refused").to_string();
        assert!(
            e.contains("undercut")
                && e.contains("Loft1")
                && e.contains("negative draft")
                // the 12-22 wording review (#32671) reworded this advice; it read "keep them undrafted if the
                // mold won't lock the pattern, or check the parting plane"
                && e.contains("keep undrafted if cored, or if the mold won't lock the pattern; otherwise check the parting plane"),
            "{lean}°: {e}"
        );
    }
}

/// A freeform face leaning back by at most exactly 0.01° (0.0098° to 0.01°) is on the undercut
/// threshold, not past it: refused as a freeform face with too little draft.
#[test]
fn a_freeform_face_leaning_back_a_hundredth_of_a_degree_is_not_an_undercut() {
    let mut s = block_and_loft_leaning_back(0.01);
    assert_refused_as_freeform(&mut s, json!({"plane": "XY", "angle": 2}), "Loft1");
}

/// A freeform face that already has the angle everywhere (the loft narrowing 2.94° to 3°, drafted
/// at 2°) is kept as it is, listed as keeping its taper, and the block's sides are drafted
/// (Shrink: at h below the plane each side is h · tan 2° in). It was refused before (#35612:
/// the bound on its normals reached about a degree past them). The volume is the drafted block's
/// and the loft's, π a b integrated over its height, a and b falling linearly.
#[test]
fn a_freeform_face_that_has_the_angle_is_kept_as_it_is() {
    let w = -40.0 * t(3.0);
    let mut s = block_and_loft(w);
    let (before, ..) = measure(&mut s);
    let r = run(&mut s, "solid.parting_draft", json!({"plane": "XY", "angle": 2, "method": "shrink"}));
    assert!(listed(&r, "kept_taper").iter().any(|n| n.starts_with("F4:side")), "{r}");
    assert_eq!(listed(&r, "drafted").len(), 4, "{r}");
    let g = t(2.0);
    let block = integrate(|h| (80.0 - 2.0 * h * g) * (60.0 - 2.0 * h * g), 0.0, 10.0);
    let loft = integrate(|z| std::f64::consts::PI * (30.0 + w * z / 40.0) * (20.0 + w * z / 40.0), 0.0, 40.0);
    let (after, ..) = measure(&mut s);
    assert!((after - (block + loft)).abs() < 1e-3 * after, "{after} against {}, {before} before", block + loft);
}

/// A loft alone, between ellipses 30 × 20 at z = 0 and (30 + `w`) × (20 + `w`) at z = 40: a body
/// whose only side is one freeform face, with two flat ends ([`block_and_loft`] without the
/// block). Parted on XY it stands on the plane (a flat back).
fn loft_alone(w: f64) -> Session {
    let mut s = Session::default();
    for (name, z, a, b) in [("Low", 0.0, 30.0, 20.0), ("High", 40.0, 30.0 + w, 20.0 + w)] {
        run(&mut s, "sketch.create", json!({"name": name, "plane": {"origin": [0, 0, z], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}}));
        run(&mut s, "sketch.ellipse", json!({"center": [0, 0], "major": [a, 0], "minor_radius": b}));
        run(&mut s, "sketch.finish", json!({}));
    }
    run(&mut s, "solid.loft", json!({"sections": [{"sketch": "Low"}, {"sketch": "High"}], "name": "Loft1", "body_name": "Part"}));
    s
}

/// #35612 (QA, 12-21): a body whose only side is freeform has no wall to draft, but its face is
/// judged as on a body with walls, not refused up front as one "drafted before": narrowing 3° at
/// 2° it's kept as it is (nothing to draft, the body unchanged); as a 0° wall it's a freeform face
/// with too little draft; leaning back 0.02° it's an undercut.
#[test]
fn a_body_whose_only_side_is_freeform_is_judged_not_refused_up_front() {
    let mut s = loft_alone(-40.0 * t(3.0));
    let (before, ..) = measure(&mut s);
    let r = run(&mut s, "solid.parting_draft", json!({"plane": "XY", "angle": 2}));
    assert!(listed(&r, "kept_taper").iter().any(|n| n.starts_with("F3:side")), "{r}");
    assert!(listed(&r, "drafted").is_empty(), "{r}");
    let (after, ..) = measure(&mut s);
    assert!((after - before).abs() < 1e-6 * before, "{after} against {before}");
    let mut s = loft_alone(0.0);
    let e = s.execute("solid.parting_draft", &json!({"plane": "XY", "angle": 2})).expect_err("refused").to_string();
    assert!(e.contains("freeform face") && !e.contains("drafted before"), "{e}");
    let mut s = loft_alone(40.0 * t(0.02));
    let e = s.execute("solid.parting_draft", &json!({"plane": "XY", "angle": 2})).expect_err("refused").to_string();
    assert!(e.contains("undercut") && !e.contains("drafted before"), "{e}");
}

/// #35612 (QA, 12-21): a tube (r 5) swept along a gentle S in the XY plane, parted through its
/// centre plane. Its side is one long swept net, past the work bound of the kernel's range of its
/// normals, so it had no range and was refused as one that "can't be checked". The kernel's
/// answer about its normals has its own bound and proves it: nowhere leaning back, and 0° on the
/// parting line, so it is a freeform face with less than the draft angle, as a loft cut through
/// its middle is (natural draft isn't recognised on freeform faces yet).
#[test]
fn a_swept_tube_parted_through_its_middle_is_judged_not_unchecked() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Path"}));
    let path = run(&mut s, "sketch.spline.fit_point", json!({"points": [[0, 0], [10, 0], [40, 6], [70, -6], [100, 0], [110, 0]]}))["curves"][0]
        .as_str()
        .expect("the path")
        .to_string();
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.create", json!({"plane": "YZ", "name": "Profile"}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 5}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.sweep", json!({"sketch": "Profile", "path_sketch": "Path", "path": [path], "body_name": "B", "name": "Sweep"}));
    let e = s.execute("solid.parting_draft", &json!({"plane": "XY", "angle": "3 deg"})).expect_err("refused").to_string();
    assert!(e.contains("freeform face") && e.contains("Sweep") && !e.contains("can't be checked") && !e.contains("undercut"), "{e}");
}

/// #35612: only a freeform face the draft would judge stops the "drafted before" refusal. A block
/// drafted 2° all round with a loft on its top narrowing 3° (between ellipses 15 × 10 and
/// (15 − w) × (10 − w)), parted 1° on its base: with the loft's side kept undrafted, nothing is
/// left to draft, as on a block alone ("already lean away"); with it judged, it has the angle
/// and is kept as it is, as are the drafted walls.
#[test]
fn a_kept_freeform_face_leaves_a_drafted_body_refused_as_drafted_before() {
    let build = || {
        let mut s = block(0.0, 20.0);
        run(&mut s, "solid.draft", json!({"faces": [[20, 0, 10], [-20, 0, 10], [0, 15, 10], [0, -15, 10]], "angle": 2, "neutral": "XY"}));
        let w = 20.0 * t(3.0);
        for (name, z, a, b) in [("Low", 20.0, 15.0, 10.0), ("High", 40.0, 15.0 - w, 10.0 - w)] {
            run(&mut s, "sketch.create", json!({"name": name, "plane": {"origin": [0, 0, z], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}}));
            run(&mut s, "sketch.ellipse", json!({"center": [0, 0], "major": [a, 0], "minor_radius": b}));
            run(&mut s, "sketch.finish", json!({}));
        }
        run(&mut s, "solid.loft", json!({"sections": [{"sketch": "Low"}, {"sketch": "High"}], "operation": "join", "name": "Loft1"}));
        (s, 15.0 - w / 2.0)
    };
    let (mut s, x) = build();
    let e = s.execute("solid.parting_draft", &json!({"plane": "XY", "angle": 1, "exclude": [[x, 0, 30]]})).expect_err("refused").to_string();
    assert!(e.contains("already lean away"), "{e}");
    let (mut s, _) = build();
    let r = run(&mut s, "solid.parting_draft", json!({"plane": "XY", "angle": 1}));
    assert!(listed(&r, "kept_taper").iter().any(|n| n.contains(":side")), "{r}");
    assert!(listed(&r, "drafted").is_empty(), "{r}");
}

/// #35612 (QA, 12-21): a 40 × 30 × 10 box whose bottom lies 0.01 µm below the parting plane (XY),
/// or 0.01 µm above it, stands on it, as one lying exactly on it does: below, the cut would leave
/// nothing on the lower side (a sliver under the kernel's tolerance), and was refused as "left
/// nothing on one side"; above, the plane was said not to reach the body. All three build, to
/// the same volume. 0.01 mm below, a side of its own, it is cut in two and builds too.
#[test]
fn a_box_a_sliver_below_the_parting_plane_stands_on_it() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10, "corner": [0, 0, -0.01], "body_name": "B"}));
    let r = run(&mut s, "solid.parting_draft", json!({"plane": "XY", "angle": 1}));
    assert_eq!(listed(&r, "drafted").len(), 4, "0.01 mm below: {r}");
    let mut volumes = Vec::new();
    for z in [0.0, -1e-5, 1e-5] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10, "corner": [0, 0, z], "body_name": "B"}));
        let r = run(&mut s, "solid.parting_draft", json!({"plane": "XY", "angle": 1}));
        assert_eq!(listed(&r, "drafted").len(), 4, "{z}: {r}");
        volumes.push(measure(&mut s).0);
    }
    // (the sliver itself is 0.012 mm³ of about 12,100)
    assert!((volumes[0] - volumes[1]).abs() < 1e-5 * volumes[0], "{volumes:?}");
}

/// #35612 (QA, 12-21): a tube bent a quarter turn (a Ø24 circle revolved 90° about z at 40 mm)
/// parted on XY through its middle is cut along its core circle: natural draft, as a cylinder
/// cut through its axis has. It is left alone and its flat ends drafted, where it was refused as
/// a round that can't follow. A whole ring of it has no wall to draft, and says so, not that it
/// was drafted before.
#[test]
fn a_bent_tube_parted_through_its_middle_has_natural_draft() {
    let ring = |angle: &str| {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Tube"}));
        run(&mut s, "sketch.circle.center", json!({"center": [40, 0], "radius": 12}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.revolve", json!({"sketch": "Tube", "axis": "Z", "angle": angle, "body_name": "B", "name": "Revolve1"}));
        s
    };
    let mut s = ring("90 deg");
    let r = run(&mut s, "solid.parting_draft", json!({"plane": "XY", "angle": 1}));
    assert!(listed(&r, "natural_draft").iter().any(|n| n.starts_with("F2:side")), "{r}");
    assert_eq!(listed(&r, "drafted").len(), 2, "the two flat ends: {r}");
    let mut s = ring("360 deg");
    let e = s.execute("solid.parting_draft", &json!({"plane": "XY", "angle": 1})).expect_err("refused").to_string();
    assert!(e.contains("no walls to draft") && !e.contains("drafted before"), "{e}");
}

/// A hole cut through its axis is left as drawn, as main and the releases build it: a core
/// pulled along its axis frees it, and the reply says it may need one (bherbruck's review of
/// #32671, 12-23). A 60 × 40 × 10 plate with a Ø10 bore through it, parted on XZ through the
/// bore's axis, builds with the bore as natural draft and "Bore may need a core"; parted 2 mm off
/// its axis, it's refused as a hole, with the advice to keep it undrafted.
///
/// Changed by that review (Bill's OK): this test was `a_hole_parted_through_its_axis_is_refused_as_off_it`,
/// and asserted that both planes refuse, with `e.contains("is a hole or inside round") &&
/// e.contains("Bore") && e.contains("keep undrafted")`.
#[test]
fn a_hole_parted_through_its_axis_is_left_as_drawn_and_one_off_it_refused() {
    let plate = || {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 60, "width": 40, "height": 10, "corner": [0, 0, 0], "body_name": "B", "name": "Plate"}));
        let bore = run(
            &mut s,
            "solid.cylinder",
            json!({"radius": 5, "height": 10, "base": [30, 20, 0], "operation": "cut", "targets": ["B"], "name": "Bore"}),
        );
        (s, bore["feature"].as_u64().expect("the bore's feature"))
    };
    let (mut s, bore) = plate();
    let r = run(&mut s, "solid.parting_draft", json!({"plane": {"origin": [0, 20, 0], "normal": [0, 1, 0]}, "angle": 1}));
    assert!(listed(&r, "natural_draft").iter().any(|n| n.starts_with(&format!("F{bore}"))), "the bore is left as drawn: {r}");
    let note = r["note"].as_str().unwrap_or_default();
    assert!(note.starts_with("Bore may need a core:"), "{r}");
    let (mut s, _) = plate();
    let e = s
        .execute("solid.parting_draft", &json!({"plane": {"origin": [0, 22, 0], "normal": [0, 1, 0]}, "angle": 1}))
        .expect_err("refused")
        .to_string();
    assert!(e.contains("is a hole or inside round") && e.contains("Bore") && e.contains("keep undrafted"), "{e}");
}

/// #35612 (QA, 12-21): an inside round cut along its core circle has no natural draft either: a
/// groove (a Ø10 circle at 30 mm revolved about z, cut into a Ø60 cylinder) parted on XY through
/// its middle leans back at the plane on each side, so it's refused, where the same torus outside
/// (a bent tube) is left alone. It's refused as 0.69.0 and 0.70.0 refuse it, word for word: a
/// round that can't follow the drafted walls, with Parting Draft to move before the groove (Bill,
/// 12-23, after bherbruck's review of #32671).
///
/// Changed with that: this test was `a_groove_parted_through_its_middle_is_refused_as_an_inside_round`,
/// and asserted `e.contains("is a hole or inside round") && e.contains("Groove")`.
#[test]
fn a_groove_round_a_post_parted_through_its_middle_is_refused_as_in_the_releases() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 30, "height": 30, "base": [0, 0, -15], "body_name": "B", "name": "Post"}));
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Section"}));
    run(&mut s, "sketch.circle.center", json!({"center": [30, 0], "radius": 5}));
    run(&mut s, "sketch.finish", json!({}));
    run(
        &mut s,
        "solid.revolve",
        json!({"sketch": "Section", "axis": "Z", "angle": "360 deg", "operation": "cut", "targets": ["B"], "name": "Groove"}),
    );
    let e = s.execute("solid.parting_draft", &json!({"plane": "XY", "angle": 1})).expect_err("refused").to_string();
    // 0.69.0 and 0.70.0, on XY at 2° (work/pr4-32671/fixture-1223, 12-23)
    let releases = "1 has less than the draft angle and can't follow the drafted walls yet (1 from Groove: F3:side:c1): \
                    move Parting Draft before Groove in the History, so the rounds come after it";
    assert!(e.contains(releases) && !e.contains("may need a core"), "{e}");
}

/// A review of #32671 (12-22): a groove turned into a shaft, parted through the shaft's axis, is
/// a torus about an axis in the parting plane whose material lies toward that axis: each half
/// of it draws, as the shaft's own side does, so it is left alone as natural draft. Its tube is
/// concave, but that says nothing here: reading it as a hole (as a ring in the plane is read)
/// refused it as one that may need a core.
#[test]
fn a_groove_on_a_shaft_parted_through_its_axis_has_natural_draft() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 10, "height": 60, "base": [-30, 0, 0], "axis": "X", "body_name": "Shaft", "name": "Bar"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Section"}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 10], "radius": 2}));
    run(&mut s, "sketch.finish", json!({}));
    let groove = run(
        &mut s,
        "solid.revolve",
        json!({"sketch": "Section", "axis": "X", "angle": "360 deg", "operation": "cut", "targets": ["Shaft"], "name": "Groove"}),
    );
    let id = groove["feature"].as_u64().expect("the groove's feature");
    let r = run(&mut s, "solid.parting_draft", json!({"plane": "XY", "angle": 1}));
    let natural = listed(&r, "natural_draft");
    assert!(natural.iter().any(|n| n.starts_with(&format!("F{id}"))), "the groove is natural draft: {r}");
}

/// A round on a shaft's end edge, parted through the shaft's axis, is a torus about an axis in
/// the parting plane whose point nearest the axis is its tangent edge with the end, where its
/// normal is square to the axis: read there alone, it is neither a hole nor not one. Read also
/// at its point farthest from the axis, it leans away from it, so it is no hole: it is a round
/// beside the drafted end that can't follow it, as on main.
#[test]
fn a_round_on_a_shaft_s_end_parted_through_its_axis_is_no_hole() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 10, "height": 60, "base": [-30, 0, 0], "axis": "X", "body_name": "Shaft", "name": "Bar"}));
    run(&mut s, "solid.fillet", json!({"edges": [[30, 0, 10]], "radius": 2, "name": "EndRound"}));
    let e = s.execute("solid.parting_draft", &json!({"plane": "XY", "angle": 1})).expect_err("refused").to_string();
    assert!(e.contains("EndRound") && e.contains("can't follow") && !e.contains("may need a core"), "{e}");
}

/// A groove turned inside a bore, parted through the bore's axis: a torus about an axis in the
/// parting plane whose normal at its bottom points toward the axis, so each half of it leans back
/// at the plane, as the bore does: a hole or inside round that may need a core. Both are left as
/// drawn, as main builds them, and the reply names both features (bherbruck's review of #32671,
/// 12-23).
///
/// Changed by that review (Bill's OK): this asserted the draft refused, with
/// `e.contains("that may need a core") && e.contains("Groove") && e.contains("Bore")`.
#[test]
fn a_groove_inside_a_bore_parted_through_its_axis_may_need_a_core() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 60, "width": 40, "height": 40, "center": [0, 0, 0], "body_name": "B"}));
    run(
        &mut s,
        "solid.cylinder",
        json!({"radius": 8, "height": 60, "base": [-30, 0, 0], "axis": "X", "operation": "cut", "targets": ["B"], "name": "Bore"}),
    );
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Section"}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 8], "radius": 2}));
    run(&mut s, "sketch.finish", json!({}));
    run(
        &mut s,
        "solid.revolve",
        json!({"sketch": "Section", "axis": "X", "angle": "360 deg", "operation": "cut", "targets": ["B"], "name": "Groove"}),
    );
    let r = run(&mut s, "solid.parting_draft", json!({"plane": "XY", "angle": 1}));
    let note = r["note"].as_str().unwrap_or_default();
    assert!(note.starts_with("Bore and Groove may need a core:"), "{r}");
}

/// The volume of an `l` × `w` block from −`h` to `h`, with a bore of radius `r` along its length
/// on the parting plane, drafted at `deg` either way (bherbruck's case on #32671, 12-23). At a
/// height z a wall is `g − z·tan` out, `g` = `h·tan` for Enlarge and 0 for Shrink; the bore is
/// left as drawn, so it runs between the drafted ends, `l + 2(g − |z|·tan)` long: the block's
/// section integrated, `2(lwh ± (l + w)·tan·h² + 4/3·tan²·h³)`, less the bore's,
/// `(l + 2g)·πr² − 8/3·tan·r³`.
fn bored_block_volume(l: f64, w: f64, h: f64, r: f64, deg: f64, enlarge: bool) -> f64 {
    let tan = t(deg);
    let sign = if enlarge { 1.0 } else { -1.0 };
    let g = if enlarge { h * tan } else { 0.0 };
    let block = 2.0 * (l * w * h + sign * (l + w) * tan * h.det_powi(2) + 4.0 / 3.0 * tan.det_powi(2) * h.det_powi(3));
    let bore = (l + 2.0 * g) * std::f64::consts::PI * r.det_powi(2) - 8.0 / 3.0 * tan * r.det_powi(3);
    block - bore
}

/// bherbruck's case (review of #32671, 12-23): a 60 × 40 × 30 block with a Ø16 bore along X,
/// parted on XY through the bore's axis at 2°, builds as on main and in 0.69.0, the bore left as
/// drawn: 61,355.7 mm³ with Enlarge, as 0.69.0 builds it, and the closed form with Shrink; with
/// Split, the two sides add up to it. Each says "Bore may need a core".
#[test]
fn a_block_bored_through_on_the_parting_plane_builds_as_on_main() {
    let enlarge = bored_block_volume(60.0, 40.0, 15.0, 8.0, 2.0, true);
    // 0.69.0 builds it at 61,355.735 mm³ (its CLI, 12-23)
    assert!((enlarge - 61_355.735).abs() < 1e-3, "{enlarge}");
    for (method, split, want) in
        [("enlarge", false, enlarge), ("shrink", false, bored_block_volume(60.0, 40.0, 15.0, 8.0, 2.0, false)), ("enlarge", true, enlarge)]
    {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"corner": [-30, -20, -15], "length": 60, "width": 40, "height": 30, "body_name": "Block", "name": "Block"}));
        run(
            &mut s,
            "solid.cylinder",
            json!({"base": [-40, 0, 0], "axis": [1, 0, 0], "radius": 8, "height": 80, "operation": "cut", "targets": ["Block"], "name": "Bore"}),
        );
        let r = run(&mut s, "solid.parting_draft", json!({"plane": "XY", "angle": "2 deg", "method": method, "split": split}));
        // (with Split, after the note naming the two bodies)
        assert!(r["note"].as_str().is_some_and(|n| n.contains("Bore may need a core:")), "{method}, split {split}: {r}");
        let (v, _, _, n) = measure(&mut s);
        assert_eq!(n, if split { 2 } else { 1 }, "{method}, split {split}");
        assert!((v - want).abs() < 1e-6 * want, "{method}, split {split}: {v} against {want}");
    }

    // Shrink leaves the parting outline fixed. Each half contributes half the volume of
    // the symmetric block at its own angle, including the unchanged half of the bore.
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [-30, -20, -15], "length": 60, "width": 40, "height": 30, "body_name": "Block"}));
    run(
        &mut s,
        "solid.cylinder",
        json!({"base": [-40, 0, 0], "axis": "X", "radius": 8, "height": 80, "operation": "cut", "targets": ["Block"], "name": "Bore"}),
    );
    let r = run(&mut s, "solid.parting_draft", json!({"plane": "XY", "angle": 2, "angle2": 3, "method": "shrink"}));
    assert!(r["note"].as_str().is_some_and(|n| n.contains("Bore may need a core:")), "{r}");
    let want = [2.0, 3.0].map(|a| bored_block_volume(60.0, 40.0, 15.0, 8.0, a, false)).iter().sum::<f64>() / 2.0;
    let (v, _, _, n) = measure(&mut s);
    assert_eq!(n, 1);
    assert!((v - want).abs() < 1e-6 * want, "{v} against {want}");
}

/// bherbruck's other cases (review of #32671, 12-23), each on the parting plane through its axis
/// or centre: a blind bore, a conical hole, a half bore in a flat back, a ball-shaped dent in an
/// end wall, and a tube lying in the plane, each in a 60 × 40 × 20 block (the tube Ø20 × 60) on
/// XY at 2°. Each builds here as the 0.69.0 release CLI builds it (12-23, units mm), to the same
/// volume, with Shrink, Enlarge and Split, the hole left as drawn and named as one that may need a
/// core. 0.69.0 refuses the dent with Enlarge ("the kernel can't close the drafted walls around
/// the faces kept beside them. Try Shrink"), and so does this.
#[test]
fn holes_and_sockets_on_the_parting_plane_build_as_in_0_69_0_and_may_need_a_core() {
    let block = |s: &mut Session, z0: f64| {
        run(s, "solid.box", json!({"corner": [-30, -20, z0], "length": 60, "width": 40, "height": 20, "body_name": "B", "name": "Block"}));
    };
    let hole = |s: &mut Session, radius: f64, height: f64| {
        run(
            s,
            "solid.cylinder",
            json!({"base": [-40, 0, 0], "axis": [1, 0, 0], "radius": radius, "height": height, "operation": "cut", "targets": ["B"], "name": "Hole"}),
        );
    };
    // (case, the 0.69.0 volumes with Shrink, Enlarge and Split (Shrink); `None` refused)
    let cases: [(&str, [Option<f64>; 3]); 5] = [
        ("blind bore", [Some(44_948.642_013_684_424), Some(46_345.472_793_354_325), Some(44_948.642_013_684_424)]),
        ("conical hole", [Some(40_401.478_928_045_81), Some(41_714.414_220_322_86), Some(40_401.478_928_045_82)]),
        ("half bore in a flat back", [Some(44_265.802_433_233_25), Some(47_004.610_576_126_6), Some(44_265.802_433_233_25)]),
        ("ball-shaped dent", [Some(46_862.500_258_251_326), None, Some(46_862.500_258_251_32)]),
        ("tube lying in the plane", [Some(11_990.708_101_034_046), Some(12_131.132_847_137_094), Some(11_990.708_101_034_059)]),
    ];
    for (case, volumes) in cases {
        for ((method, split), want) in [("shrink", false), ("enlarge", false), ("shrink", true)].into_iter().zip(volumes) {
            let mut s = Session::default();
            match case {
                "blind bore" => {
                    block(&mut s, -10.0);
                    hole(&mut s, 5.0, 40.0);
                }
                "conical hole" => {
                    block(&mut s, -10.0);
                    run(
                        &mut s,
                        "solid.cone",
                        json!({"base": [-40, 0, 0], "axis": "X", "radius": 8, "top_radius": 4, "height": 80, "operation": "cut", "targets": ["B"], "name": "Hole"}),
                    );
                }
                // the flat back: the block stands on the parting plane
                "half bore in a flat back" => {
                    block(&mut s, 0.0);
                    hole(&mut s, 5.0, 80.0);
                }
                "ball-shaped dent" => {
                    block(&mut s, -10.0);
                    run(&mut s, "solid.sphere", json!({"center": [30, 0, 0], "radius": 6, "operation": "cut", "targets": ["B"], "name": "Hole"}));
                }
                _ => {
                    run(
                        &mut s,
                        "solid.cylinder",
                        json!({"base": [-30, 0, 0], "axis": [1, 0, 0], "radius": 10, "height": 60, "body_name": "B", "name": "Tube"}),
                    );
                    hole(&mut s, 6.0, 80.0);
                }
            }
            let r = s.execute("solid.parting_draft", &json!({"plane": "XY", "angle": "2 deg", "method": method, "split": split}));
            let Some(want) = want else {
                let e = r.expect_err("refused, as 0.69.0 refuses it").to_string();
                assert!(e.contains("can't close the drafted walls") && e.contains("Try Shrink"), "{case}, {method}: {e}");
                continue;
            };
            let r = r.unwrap_or_else(|e| panic!("{case}, {method}, split {split}: {e}"));
            assert!(r["note"].as_str().is_some_and(|n| n.contains("Hole may need a core:")), "{case}, {method}, split {split}: {r}");
            let (v, ..) = measure(&mut s);
            assert!((v - want).abs() < 1e-6 * want, "{case}, {method}, split {split}: {v} against 0.69.0's {want}");
        }
    }
}

/// `parting-draft-bore-through-axis-0.69.0.sc` was saved by the SolidCraft 0.69.0 release CLI:
/// bherbruck's block (review of #32671, 12-23), 60 × 40 × 30 with a Ø16 bore along X, Parting
/// Draft on XY at 2° with Enlarge, the bore cut through its axis left as drawn: 61,355.735 mm³.
/// Opened now, it rebuilds the same, with no feature failing and nothing said to come out
/// differently, and the draft says the bore may need a core.
#[test]
fn a_bore_parted_through_its_axis_saved_by_0_69_0_opens_and_builds_the_same() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/parting-draft-bore-through-axis-0.69.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    let want = bored_block_volume(60.0, 40.0, 15.0, 8.0, 2.0, true);
    let (saved, ..) = measure(&mut opened);
    assert!((saved - want).abs() < 1e-6 * want, "as 0.69.0 saved it: {saved} against {want}");
    let before = opened.model.recomputed;
    let said = opened.settle_recheck(true).join(" ");
    assert!(opened.model.recomputed > before, "the saved design must rebuild");
    assert!(!said.contains("came out differently"), "{said}");
    assert!(opened.model.results.iter().all(|res| res.error.is_none()), "{:?}", opened.model.results.iter().map(|r| &r.error).collect::<Vec<_>>());
    let note = opened.model.results.iter().find_map(solidcraft_doc::FeatureResult::parting_draft_note).unwrap_or_default();
    assert!(note.starts_with("Bore may need a core:"), "{note}");
    let (rebuilt, ..) = measure(&mut opened);
    assert!((rebuilt - want).abs() < 1e-6 * want, "rebuilt: {rebuilt} against {want}");
}

/// #35612 (QA, 12-21): a slot (centres ±10, width 20) extruded 15 mm with a 3° taper, parted on
/// YZ across its length: its round ends are half-cones with the axis across the pull, which
/// never lean back (0° at their tangent edges with the flat walls, more away from them). The
/// cones' bound reached past a quarter turn, so they were refused as undercuts. Now a cone's
/// range is read from the arc of its own normals, as a cylinder's is: they aren't undercuts.
/// (They have less than the angle at the tangent edges, so they are rounds that can't follow
/// the drafted walls yet.)
#[test]
fn a_tapered_slot_s_rounded_ends_are_not_undercuts() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Slot"}));
    run(&mut s, "sketch.slot.center_to_center", json!({"p0": [-10, 0], "p1": [10, 0], "width": 20}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Slot", "distance": 15, "taper": "-3 deg", "body_name": "B", "name": "Drafted"}));
    let e = s.execute("solid.parting_draft", &json!({"plane": "YZ", "angle": 1})).expect_err("refused").to_string();
    assert!(!e.contains("undercut") && e.contains("Drafted"), "{e}");
}
