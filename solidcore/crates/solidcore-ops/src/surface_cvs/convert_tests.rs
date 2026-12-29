use super::*;
use crate::body::{make_box, make_cone, make_cylinder, make_sphere, make_torus};
use crate::boolean::{boolean, BooleanOp};
use crate::check::CheckLevel;
use crate::surface_cvs::{face_edit_net, face_side, face_surface_net, side_in, FaceNet};
use crate::sweep::{extrude, Curve as Profile, DraftCorner};
use solidcore_record::brep::{Curve, Loop};
use std::f64::consts::PI;

/// The record of `body` and the indices of its faces whose surface is `kind`.
fn faces_of(body: &Body, kind: &str) -> (Brep, Vec<usize>) {
    let (record, _) = body.to_record().unwrap();
    let faces = (0..record.faces.len())
        .filter(|&f| surface_kind(&record.faces[f].surface) == kind)
        .collect();
    (record, faces)
}

/// The largest distance, over nine points of each use of `face`'s edges, between the edge's
/// curve and its pcurve lifted onto `surface` (the face's surface in its (u, v)): how far the
/// edges lie off that surface along their own parameter.
fn edges_off(record: &Brep, face: usize, surface: &Surface) -> f64 {
    let f = &record.faces[face];
    let mut worst = 0.0_f64;
    for l in &f.loops {
        let Loop::Edges { edges } = l else { continue };
        for u in edges {
            let e = &record.edges[u.edge as usize];
            let curve: &Curve = e.nurbs.as_deref().unwrap_or(&e.curve);
            let c =
                solidcore::eval::CurveEval::new(&solidcore_convert::curve(curve).unwrap()).unwrap();
            let [t0, t1] = e.interval;
            let ts: Vec<f64> = (0..9)
                .map(|i| t0 + (t1 - t0) * f64::from(i) / 8.0)
                .collect();
            let uvs: Vec<[f64; 2]> = ts
                .iter()
                .map(|&t| crate::pcurve::eval(&u.pcurve, t).unwrap())
                .collect();
            let lifted = crate::pcurve::surface_points(surface, &uvs).unwrap();
            for (t, q) in ts.iter().zip(lifted) {
                let p = c.point(*t).unwrap();
                let (dx, dy, dz) = (p.x - q[0], p.y - q[1], p.z - q[2]);
                let d = (dx * dx + dy * dy + dz * dz).sqrt();
                worst = worst.max(d);
            }
        }
    }
    worst
}

/// The surface the face's (u, v) are on: its NURBS form when it carries one, else its own.
fn parameterised(f: &Face) -> &Surface {
    f.nurbs.as_deref().unwrap_or(&f.surface)
}

/// Converts every face of `kind` of `body` and checks the result against `area` (each such
/// face's closed-form area): each converted face is on a B-spline surface of its own (no label,
/// its control net reads), its box and pcurves are the ones it had, its edges lie on the new
/// surface exactly as far as they lay on the old one (the same map, to rounding), its area is
/// unchanged, every other face and every edge is unchanged, and the kernel's geometry check
/// finds no more failures than before.
fn converts(body: &Body, kind: &str, now: &str, area: f64) {
    let (before, faces) = faces_of(body, kind);
    assert!(!faces.is_empty(), "no {kind} face");
    let (after, report) = convert_faces(&before, &faces).unwrap();
    assert_eq!(report.len(), faces.len());
    let size = before
        .vertices
        .iter()
        .flat_map(|v| v.point)
        .fold(1.0_f64, |m, c| m.max(c.abs()));
    for r in &report {
        assert_eq!((r.was, r.now), (kind, now), "{r:?}");
        let (b, a) = (&before.faces[r.face], &after.faces[r.face]);
        assert!(a.nurbs.is_none() && surface_kind(&a.surface) == now);
        assert_eq!(
            (&a.domain, &a.loops),
            (&b.domain, &b.loops),
            "box and trims kept"
        );
        face_surface_net(&after, r.face, 1 << 16).unwrap();
        let (was_off, now_off) = (
            edges_off(&before, r.face, parameterised(b)),
            edges_off(&after, r.face, &a.surface),
        );
        assert!(
            (now_off - was_off).abs() <= 1e-12 * size,
            "{kind}: edges {was_off} off before, {now_off} after"
        );
        assert!(now_off <= after.tolerance, "{kind}: edges {now_off} off");
    }
    for f in 0..before.faces.len() {
        if !faces.contains(&f) {
            assert_eq!(before.faces[f], after.faces[f], "face {f} untouched");
        }
    }
    assert_eq!(before.edges, after.edges);
    assert_eq!(before.vertices, after.vertices);
    let (converted, order) = Body::from_record(&after, true).unwrap();
    for &f in &faces {
        let a = converted.face_area(&order, f, 1e-9).unwrap();
        assert!(
            (a - area).abs() <= 1e-6 * area,
            "{kind} face {f}: area {a}, not {area}"
        );
    }
    let (was, _) = Body::from_record(&before, true).unwrap();
    let (fail_before, fail_after) = (
        was.check(CheckLevel::Geometry).unwrap().failures,
        converted.check(CheckLevel::Geometry).unwrap().failures,
    );
    assert!(
        fail_after <= fail_before,
        "{fail_before} failures before, {fail_after} after"
    );
}

/// The issue's cylinder (R 10, 20 tall): its side is the rational quadratic circle times a line,
/// of area 2π·10·20 = 1256.637 mm²; its caps are planes of π·10² = 314.159 mm² each, which become
/// bilinear (polynomial) splines on their own boxes.
#[test]
fn a_cylinder_s_side_and_caps_convert_to_their_exact_nurbs() {
    let body = make_cylinder([0.0; 3], 10.0, 20.0).unwrap();
    converts(&body, "cylinder", "rational_spline", 2.0 * PI * 10.0 * 20.0);
    converts(&body, "plane", "spline", PI * 100.0);
    // the side's net: degree 2 round the axis, rational
    let (record, faces) = faces_of(&body, "cylinder");
    let (after, _) = convert_faces(&record, &faces).unwrap();
    let net = face_surface_net(&after, faces[0], 1 << 16).unwrap();
    assert!(net.rational);
    assert!(net.net.degree.contains(&2), "{:?}", net.net.degree);
}

/// A sphere (R 5): its poles and seam are its form's own, area 4π·5² = 314.159 mm².
#[test]
fn a_sphere_converts_with_its_poles_and_seam() {
    converts(
        &make_sphere([1.0, 2.0, 3.0], 5.0).unwrap(),
        "sphere",
        "rational_spline",
        4.0 * PI * 25.0,
    );
}

/// A torus (R 10, r 2): area 4π²·10·2 = 789.568 mm².
#[test]
fn a_torus_converts() {
    converts(
        &make_torus([0.0; 3], 10.0, 2.0).unwrap(),
        "torus",
        "rational_spline",
        4.0 * PI * PI * 20.0,
    );
}

/// A cone frustum (r 10 to 5, 10 tall): slant √(5² + 10²), lateral area π(10 + 5)√125 =
/// 526.844 mm²; a cone to its apex (r 10, 10 tall): π·10·√200 = 444.288 mm², its apex a row of
/// one point.
#[test]
fn a_cone_converts_with_and_without_its_apex() {
    converts(
        &make_cone([0.0; 3], 10.0, 5.0, 10.0).unwrap(),
        "cone",
        "rational_spline",
        PI * 15.0 * 125.0_f64.sqrt(),
    );
    converts(
        &make_cone([0.0; 3], 10.0, 0.0, 10.0).unwrap(),
        "cone",
        "rational_spline",
        PI * 10.0 * 200.0_f64.sqrt(),
    );
}

/// A box's faces are planes, each a bilinear spline, whole, after: 10 × 20, 10 × 30 and
/// 20 × 30 mm. Converted again, nothing changes: every face is reported as already a spline.
#[test]
fn a_box_s_planes_convert_once_and_then_are_already_splines() {
    let body = make_box([1.0, -2.0, 3.0], [10.0, 20.0, 30.0]).unwrap();
    let (record, faces) = faces_of(&body, "plane");
    assert_eq!(faces.len(), 6);
    let (once, _) = convert_faces(&record, &faces).unwrap();
    let (converted, order) = Body::from_record(&once, true).unwrap();
    let mut areas: Vec<f64> = faces
        .iter()
        .map(|&f| converted.face_area(&order, f, 1e-9).unwrap())
        .collect();
    areas.sort_by(f64::total_cmp);
    for (a, want) in areas.iter().zip([200.0, 200.0, 300.0, 300.0, 600.0, 600.0]) {
        assert!((a - want).abs() <= 1e-6 * want, "{areas:?}");
    }
    let (twice, report) = convert_faces(&once, &faces).unwrap();
    assert_eq!(twice, once);
    assert!(
        report.iter().all(|r| r.already() && r.was == "spline"),
        "{report:?}"
    );
}

/// A plane face on its own box (a cylinder's cap: one edge, so no net Edit Face takes) whose
/// pcurves run a hair past that box (shrunk by 1e-7 on every side, as a face whose edges'
/// tolerance carries them past it): its form's net spans the box its pcurves reach (the box before
/// shrinking), so their ends are on the plane, and its edges lie on the new surface as on the old
/// (to rounding, 1e-12 of the body's size, 20), not 1e-7 off as on a net clamped to the box. The
/// face's own box is kept.
#[test]
fn a_plane_whose_pcurves_run_past_its_box_keeps_its_edges() {
    let body = make_cylinder([1.0, -2.0, 3.0], 10.0, 20.0).unwrap();
    let (mut record, faces) = faces_of(&body, "plane");
    let f = faces[0];
    let d = &mut record.faces[f].domain;
    *d = [
        [d[0][0] + 1e-7, d[0][1] - 1e-7],
        [d[1][0] + 1e-7, d[1][1] - 1e-7],
    ];
    let was_off = edges_off(&record, f, parameterised(&record.faces[f]));
    let (after, _) = convert_faces(&record, &[f]).unwrap();
    assert_eq!(after.faces[f].domain, record.faces[f].domain);
    let now_off = edges_off(&after, f, &after.faces[f].surface);
    assert!(
        (now_off - was_off).abs() <= 1e-12 * 20.0,
        "edges {was_off} off before, {now_off} after"
    );
}

/// Whether two nets are one net: the same shape, rationality and ties, and every knot, point and
/// weight within 1e-12 of the larger of 1 and the net's size (the form is written and read once
/// more on the way through a sheet).
fn one_net(a: &FaceNet, b: &FaceNet) -> bool {
    let size = a
        .net
        .points
        .iter()
        .flatten()
        .fold(1.0_f64, |m, c| m.max(c.abs()));
    let near = |x: &[f64], y: &[f64]| {
        x.len() == y.len() && x.iter().zip(y).all(|(p, q)| (p - q).abs() <= 1e-12 * size)
    };
    let (m, n) = (&a.net, &b.net);
    a.rational == b.rational
        && a.trimmed == b.trimmed
        && (m.rows, m.cols, m.degree, &m.ties) == (n.rows, n.cols, n.degree, &n.ties)
        && near(m.points.as_flattened(), n.points.as_flattened())
        && near(&m.weights, &n.weights)
        && near(&m.knots[0], &n.knots[0])
        && near(&m.knots[1], &n.knots[1])
}

/// Converts `faces` of `record` at once. Each face Edit Face reads a net of (`face_edit_net`) has
/// that net after, at the same indices and untrimmed; each other face, a plane, reads as trimmed
/// on its box. Returns how many of each, and the converted record.
fn keeps_the_edit_nets(record: &Brep, faces: &[usize], what: &str) -> ([usize; 2], Brep) {
    let (after, _) = convert_faces(record, faces).unwrap();
    let mut counts = [0, 0];
    for &f in faces {
        let now = face_surface_net(&after, f, 1 << 16).unwrap();
        if let Ok(before) = face_edit_net(record, f, 1 << 16) {
            assert!(
                one_net(&before, &now) && !now.trimmed,
                "{what} face {f}: {before:?} became {now:?}"
            );
            counts[0] += 1;
        } else {
            assert_eq!(surface_kind(&record.faces[f].surface), "plane", "{what}");
            assert!(now.trimmed, "{what} face {f}: {now:?}");
            counts[1] += 1;
        }
        let off = edges_off(&after, f, &after.faces[f].surface);
        assert!(off <= after.tolerance, "{what} face {f}: edges {off} off");
    }
    // each face faces the way it did: its uses in the shells are the ones it had
    assert_eq!(after.shells, record.shells, "{what}");
    assert_eq!(after.edges, record.edges, "{what}");
    (counts, after)
}

/// A converted face has the net Edit Face moved on it before (points, weights, knots, direction),
/// so an edit saved on that net stays on it: a box's six faces, and a cylinder's, a frustum's, a
/// cone's, a sphere's and a torus's round face. The round bodies' caps are circles, which have no
/// such net: two on the cylinder and the frustum, one on the cone.
#[test]
fn a_converted_face_has_the_net_edit_face_moves() {
    for (what, body, want) in [
        (
            "box",
            make_box([1.0, -2.0, 3.0], [10.0, 20.0, 30.0]),
            [6, 0],
        ),
        ("cylinder", make_cylinder([0.0; 3], 10.0, 20.0), [1, 2]),
        ("frustum", make_cone([0.0; 3], 10.0, 5.0, 10.0), [1, 2]),
        ("cone", make_cone([0.0; 3], 10.0, 0.0, 10.0), [1, 1]),
        ("sphere", make_sphere([1.0, 2.0, 3.0], 5.0), [1, 0]),
        ("torus", make_torus([0.0; 3], 10.0, 2.0), [1, 0]),
    ] {
        let (record, _) = body.unwrap().to_record().unwrap();
        let all: Vec<usize> = (0..record.faces.len()).collect();
        assert_eq!(keeps_the_edit_nets(&record, &all, what).0, want, "{what}");
    }
}

/// The closed outline `corners` (in the XY plane, counter-clockwise) 10 mm up.
fn prism(corners: &[[f64; 2]]) -> Body {
    let at = |i: usize| {
        let [x, y] = corners[i % corners.len()];
        [x, y, 0.0]
    };
    let outline: Vec<Profile> = (0..corners.len())
        .map(|i| Profile::Line {
            start: at(i),
            end: at(i + 1),
        })
        .collect();
    let up = [0.0, 0.0, 1.0];
    extrude(&outline, up, 10.0, 0.0, DraftCorner::Curvature, true).unwrap()
}

/// The two ends of a prism (its faces square to z), by record index.
fn ends(record: &Brep) -> Vec<usize> {
    let level = |f: &Face| {
        let mut z = Vec::new();
        for l in &f.loops {
            let Loop::Edges { edges } = l else { continue };
            for u in edges {
                for v in record.edges[u.edge as usize].vertices {
                    z.push(record.vertices[v as usize].point[2]);
                }
            }
        }
        z.windows(2).all(|w| (w[0] - w[1]).abs() < 1e-9)
    };
    (0..record.faces.len())
        .filter(|&f| level(&record.faces[f]))
        .collect()
}

/// Planar ends of three and four sides that aren't rectangles take the net Edit Face moves, whole:
/// a trapezoid of 20 and 10 by 10 (150 mm²) and a right triangle of 20 by 10 (100 mm², its fourth
/// side collapsed to a corner). An end Edit Face has no net of keeps its own box and is trimmed on
/// it: a pentagon ((0, 0), (10, 0), (12, 6), (5, 10), (-2, 6): half of 60 + 90 + 50 = 100 mm²) and
/// a dart whose Coons patch folds at its reflex corner ((0, 0), (4, 0), (1, 1), (0, 4): half of
/// 4 + 4 = 4 mm²). Their walls are rectangles. The areas stay, and each body stays a solid.
#[test]
fn a_planar_outline_of_three_or_four_sides_is_its_whole_net() {
    for (what, corners, own, area) in [
        (
            "trapezoid",
            &[[0.0, 0.0], [20.0, 0.0], [15.0, 10.0], [5.0, 10.0]][..],
            true,
            150.0,
        ),
        (
            "triangle",
            &[[0.0, 0.0], [20.0, 0.0], [0.0, 10.0]][..],
            true,
            100.0,
        ),
        (
            "pentagon",
            &[
                [0.0, 0.0],
                [10.0, 0.0],
                [12.0, 6.0],
                [5.0, 10.0],
                [-2.0, 6.0],
            ][..],
            false,
            100.0,
        ),
        (
            "dart",
            &[[0.0, 0.0], [4.0, 0.0], [1.0, 1.0], [0.0, 4.0]][..],
            false,
            4.0,
        ),
    ] {
        let (record, _) = prism(corners).to_record().unwrap();
        let all: Vec<usize> = (0..record.faces.len()).collect();
        let (counts, after) = keeps_the_edit_nets(&record, &all, what);
        let walls = corners.len();
        let want = if own { [walls + 2, 0] } else { [walls, 2] };
        assert_eq!(counts, want, "{what}");
        let (converted, order) = Body::from_record(&after, true).unwrap();
        for f in ends(&after) {
            let a = converted.face_area(&order, f, 1e-9).unwrap();
            assert!((a - area).abs() <= 1e-6 * area, "{what} face {f}: area {a}");
        }
        assert!(converted.is_manifold_solid().unwrap(), "{what}");
    }
}

/// A quarter disc's ends (r 10, two radii and an arc: π·10²/4 = 78.540 mm²) have three edges, one
/// an arc: each takes the rational net Edit Face reads, whole, its arc a side at the arc's own
/// pace.
#[test]
fn a_planar_face_with_an_arc_is_its_whole_rational_net() {
    let line = |start: [f64; 3], end: [f64; 3]| Profile::Line { start, end };
    let outline = [
        line([0.0; 3], [10.0, 0.0, 0.0]),
        Profile::Arc {
            center: [0.0; 3],
            axis: [0.0, 0.0, 1.0],
            reference: [1.0, 0.0, 0.0],
            radius: 10.0,
            start: 0.0,
            end: PI / 2.0,
        },
        line([0.0, 10.0, 0.0], [0.0; 3]),
    ];
    let up = [0.0, 0.0, 1.0];
    let body = extrude(&outline, up, 10.0, 0.0, DraftCorner::Curvature, true).unwrap();
    let (record, _) = body.to_record().unwrap();
    let flat = ends(&record);
    let (counts, after) = keeps_the_edit_nets(&record, &flat, "quarter disc");
    assert_eq!(counts, [2, 0]);
    let (converted, order) = Body::from_record(&after, true).unwrap();
    for f in flat {
        let net = face_surface_net(&after, f, 1 << 16).unwrap();
        assert!(net.rational && !net.trimmed, "{net:?}");
        let a = converted.face_area(&order, f, 1e-9).unwrap();
        assert!((a - 25.0 * PI).abs() <= 1e-6 * 25.0 * PI, "area {a}");
    }
}

/// The straight outline sides between `corners`, in order and closed, each ending `gap` past the
/// corner the next starts at (along x): a sketch's lines meet at a corner only within its tolerance.
fn outline(corners: &[[f64; 2]], gap: f64) -> Vec<Profile> {
    let at = |i: usize| corners[i % corners.len()];
    (0..corners.len())
        .map(|i| {
            let ([x0, y0], [x1, y1]) = (at(i), at(i + 1));
            Profile::Line {
                start: [x0, y0, 0.0],
                end: [x1 + gap, y1, 0.0],
            }
        })
        .collect()
}

/// The half circle of radius 5 round (`x`, 5) from the angle `from`, counter-clockwise.
fn half_circle(x: f64, from: f64) -> Profile {
    Profile::Arc {
        center: [x, 5.0, 0.0],
        axis: [0.0, 0.0, 1.0],
        reference: [1.0, 0.0, 0.0],
        radius: 5.0,
        start: from,
        end: from + PI,
    }
}

/// The triangle with two sides of 20 from the origin, `tip` degrees between them.
fn thin(tip: f64) -> [[f64; 2]; 3] {
    let (y, x) = (tip * PI / 180.0).sin_cos();
    [[0.0, 0.0], [20.0, 0.0], [20.0 * x, 20.0 * y]]
}

/// A body with a converted flat face takes the next operation: a prism 8 mm tall is drilled through
/// (a hole of radius r), joined to a post (2r square, 2 mm out of its top) and cut by a pocket (2r
/// square, 3 mm into its top), once with its top converted and once with every face, and each volume
/// is the outline's area times 8, less π r² 8, plus 8 r², less 12 r².
///
/// On the net of its edges the first outlines' top has a corner whose two sides run on smoothly, or
/// 0.1° or 0.45° off it, where the kernel's check refuses the surface (within 0.5°): they are trimmed
/// instead, and at 0.55° the net stays. The
/// outlines: 15 by 10 with a half circle of radius 5 on the right (with r = 1, 1489.0265 mm³ after
/// the hole), the slot with one on both ends, and the triangle (0, 0), (20, 0), (10, 15) with a fourth
/// corner a degrees off straight in its base (d = 10 tan(a / 2) below its middle, half the angle on
/// either side: 10 d more area). The triangles, tips of 1° to 60° between two sides of 20 (200 sin tip mm²),
/// have ends of their sides 8e-10 mm apart at the corners, as a sketch leaves them: their net's
/// collapsed side is one point all the same, and it is the face's whole net.
#[test]
fn a_body_with_a_converted_flat_face_takes_the_next_operation() {
    let line = |start: [f64; 2], end: [f64; 2]| Profile::Line {
        start: [start[0], start[1], 0.0],
        end: [end[0], end[1], 0.0],
    };
    let (left, right) = ([[0.0, 10.0], [0.0, 0.0]], [[15.0, 0.0], [15.0, 10.0]]);
    let round = vec![
        line(left[0], left[1]),
        line(left[1], right[0]),
        half_circle(15.0, -PI / 2.0),
        line(right[1], left[0]),
    ];
    let slot = vec![
        line(left[1], right[0]),
        half_circle(15.0, -PI / 2.0),
        line(right[1], left[0]),
        half_circle(0.0, PI / 2.0),
    ];
    let half = PI * 25.0 / 2.0;
    let mut cases = vec![
        (
            "round end".to_owned(),
            round,
            150.0 + half,
            [10.0, 5.0],
            1.0,
            true,
        ),
        (
            "slot".to_owned(),
            slot,
            150.0 + 2.0 * half,
            [7.0, 5.0],
            1.0,
            true,
        ),
    ];
    for (off, trimmed) in [(0.1, true), (0.45, true), (0.55, false)] {
        let d = 10.0 * (off / 2.0 * PI / 180.0).tan();
        let corners = [[0.0, 0.0], [10.0, -d], [20.0, 0.0], [10.0, 15.0]];
        let sides = outline(&corners, 0.0);
        let name = format!("{off} degrees off straight");
        cases.push((name, sides, 150.0 + 10.0 * d, [10.0, 5.0], 1.0, trimmed));
    }
    for tip in [1.0, 5.0, 10.0, 30.0, 45.0, 60.0] {
        let corners = thin(tip);
        let middle = [0, 1].map(|c| corners.iter().map(|p| p[c]).sum::<f64>() / 3.0);
        let area = 200.0 * (tip * PI / 180.0).sin();
        // a third of the centroid's height over the base
        let r = 20.0 * (tip * PI / 180.0).sin() / 9.0;
        let name = format!("tip of {tip} degrees");
        cases.push((name, outline(&corners, 8e-10), area, middle, r, false));
    }
    for (what, sides, area, [x, y], r, trimmed) in cases {
        let up = [0.0, 0.0, 1.0];
        let body = extrude(&sides, up, 8.0, 0.0, DraftCorner::Curvature, true).unwrap();
        let (record, _) = body.to_record().unwrap();
        let top = *ends(&record)
            .iter()
            .find(|&&f| top_of(&record, f) > 4.0)
            .unwrap();
        let all: Vec<usize> = (0..record.faces.len()).collect();
        for faces in [&[top][..], &all[..]] {
            let what = format!("{what}, {} converted", faces.len());
            let (after, _) = convert_faces(&record, faces).unwrap();
            let net = face_surface_net(&after, top, 1 << 16).unwrap();
            assert_eq!(net.trimmed, trimmed, "{what}: {net:?}");
            let converted = || Body::from_record(&after, true).unwrap().0;
            let found = converted().check(CheckLevel::All).unwrap();
            assert!(found.is_valid(), "{what}: {found}");
            let square = |low: f64, high: f64| {
                make_box([x - r, y - r, low], [2.0 * r, 2.0 * r, high - low]).unwrap()
            };
            let drill = make_cylinder([x, y, -1.0], r, 10.0).unwrap();
            for (tool, op, more) in [
                (drill, BooleanOp::Subtract, -PI * r * r * 8.0),
                (square(7.0, 10.0), BooleanOp::Union, 8.0 * r * r),
                (square(5.0, 9.0), BooleanOp::Subtract, -12.0 * r * r),
            ] {
                let made = boolean(converted(), tool, op)
                    .unwrap_or_else(|e| panic!("{what}, {op:?}: {e}"))
                    .unwrap();
                let found = made.check(CheckLevel::All).unwrap();
                assert!(found.is_valid(), "{what}, {op:?}: {found}");
                let (v, want) = (made.volume(1e-9).unwrap(), area * 8.0 + more);
                assert!(
                    (v - want).abs() <= 1e-6 * want,
                    "{what}, {op:?}: {v}, not {want}"
                );
            }
        }
    }
}

/// The height of a face square to z: that of its first vertex.
fn top_of(record: &Brep, f: usize) -> f64 {
    let Loop::Edges { edges } = &record.faces[f].loops[0] else {
        panic!("a prism's end has edges")
    };
    let v = record.edges[edges[0].edge as usize].vertices[0];
    record.vertices[v as usize].point[2]
}

/// The net of a triangle's three edges has its collapsed side in one point bit for bit, though the
/// edges' ends lie 8e-10 mm apart there: the first point of the side's row, at the index it had. The
/// other two points are the triangle's other corners, within that gap. A net Edit Face reads and a
/// converted face's are the same one.
#[test]
fn a_triangle_s_collapsed_side_is_one_point() {
    let corners = thin(60.0);
    let up = [0.0, 0.0, 1.0];
    let sides = outline(&corners, 8e-10);
    let body = extrude(&sides, up, 8.0, 0.0, DraftCorner::Curvature, true).unwrap();
    let (record, _) = body.to_record().unwrap();
    let flat = ends(&record);
    assert_eq!(flat.len(), 2);
    let (counts, after) = keeps_the_edit_nets(&record, &flat, "triangle");
    assert_eq!(counts, [2, 0]);
    for f in flat {
        for net in [
            face_edit_net(&record, f, 1 << 16).unwrap().net,
            face_surface_net(&after, f, 1 << 16).unwrap().net,
        ] {
            assert_eq!((net.rows, net.cols), (2, 2));
            let [a, b, c, d] = net.points[..] else {
                panic!("four points: {net:?}")
            };
            assert_eq!(a, b, "the collapsed side: {net:?}");
            assert_eq!(net.ties, vec![vec![(0, 0), (0, 1)]]);
            for [x, y] in corners {
                let near = |p: &[f64; 3]| (p[0] - x).abs() < 2e-9 && (p[1] - y).abs() < 2e-9;
                assert_eq!([a, c, d].iter().filter(|p| near(p)).count(), 1, "{net:?}");
            }
        }
    }
}

/// A conversion that made a body fail a test it passed is refused, naming the test; one of a body
/// that fails the same tests as it comes is not. A 10 mm cube, and that cube with a corner moved
/// 0.5 mm off its three edges.
#[test]
fn a_result_that_fails_more_of_the_check_is_refused() {
    let (cube, _) = faces_of(&make_box([0.0; 3], [10.0; 3]).unwrap(), "plane");
    let mut moved = cube.clone();
    moved.vertices[0].point[2] += 0.5;
    let after = Body::from_record(&moved, true).unwrap().0;
    let Err(ConvertRefusal::Check { tests }) = stays_valid(&cube, &after, &[]) else {
        panic!("a corner off its edges passed")
    };
    // the edges no longer end where their curves do; the pointer check finds that and stops there
    assert_eq!(tests, ["SmBrep::Test #61 Valid", "AssertValid skipped"]);
    assert_eq!(stays_valid(&moved, &after, &[]), Ok(()));
    // converted as it came, the cube with the loose corner fails no more than it did
    let far = (0..moved.faces.len())
        .find(|&f| {
            let Loop::Edges { edges } = &moved.faces[f].loops[0] else {
                return false;
            };
            let ends = |u: &OrientedEdge| moved.edges[u.edge as usize].vertices;
            edges.iter().all(|u| !ends(u).contains(&0))
        })
        .unwrap();
    let (converted, report) = convert_faces(&moved, &[far]).unwrap();
    assert!(!report[0].already());
    let converted = Body::from_record(&converted, true).unwrap().0;
    assert!(!converted.check(CheckLevel::All).unwrap().is_valid());
    let whole = Body::from_record(&cube, true).unwrap().0;
    assert_eq!(stays_valid(&cube, &whole, &[]), Ok(()));
}

/// A cylinder label written without its NURBS form (as another producer may: its pcurves in the
/// cylinder's own angles) is refused, not re-parameterised: `NoForm`, naming the face and kind.
#[test]
fn a_label_without_its_form_is_refused() {
    let (mut record, faces) = faces_of(&make_cylinder([0.0; 3], 1.0, 2.0).unwrap(), "cylinder");
    record.faces[faces[0]].nurbs = None;
    assert_eq!(
        convert_faces(&record, &faces),
        Err(ConvertRefusal::NoForm {
            face: faces[0],
            kind: "cylinder"
        })
    );
}

/// A round is a blend by its definition: its net is that definition's certified stand-in, not its
/// exact surface, so converting it is refused (`Definition`, naming the face and `blend`), and the
/// planes asked for with it are not converted either. The rim round of the shell test's cylinder
/// (r 20, z -20..20, bottom rim r 10.3, as `offset::tests`), which the record keeps as a blend.
#[test]
fn a_blend_face_is_refused_by_its_definition() {
    use crate::blend::{blend, Blend, Corners};
    use solidcore::geom::vector3d::Point3;
    use solidcore::kernel::Kernel;
    use solidcore::query::api_queries::edge_closest_point;
    crate::session::set_thread_fixes(solidcore::kernel::UpstreamFixes::NAMES.iter().copied())
        .unwrap();
    let body = make_cylinder([0.0, 0.0, -20.0], 20.0, 40.0).unwrap();
    // the bottom rim, away from the cylinder's seam at x = 20, y = 0
    let rim = {
        let k = Kernel::default();
        let b = body.lock();
        let p = Point3::new(0.0, 20.0, -20.0);
        b.edge_list()
            .iter()
            .position(|&e| {
                edge_closest_point(&k, &b, e, p).is_ok_and(|c| c.closest.distance < 1e-9)
            })
            .unwrap()
    };
    blend(&body, Blend::Round, &[rim], &[10.3], &[], Corners::Filled).unwrap();
    let (record, blends) = faces_of(&body, "blend");
    assert!(!blends.is_empty(), "the round is a blend in the record");
    let (_, planes) = faces_of(&body, "plane");
    assert_eq!(
        convert_faces(&record, &[planes[0], blends[0]]),
        Err(ConvertRefusal::Definition {
            face: blends[0],
            kind: "blend"
        })
    );
}

/// No faces, a face past the list, and a face asked for twice (converted once).
#[test]
fn convert_refuses_no_faces_and_a_face_past_the_list() {
    let (record, faces) = faces_of(&make_cylinder([0.0; 3], 1.0, 2.0).unwrap(), "cylinder");
    assert_eq!(convert_faces(&record, &[]), Err(ConvertRefusal::NoFaces));
    let n = record.faces.len();
    assert_eq!(
        convert_faces(&record, &[n]),
        Err(ConvertRefusal::NoFace { face: n, faces: n })
    );
    let (_, report) = convert_faces(&record, &[faces[0], faces[0]]).unwrap();
    assert_eq!(report.len(), 1);
}

/// Moves the plane of face `f` of `record` by `off` along the coordinate `axis`, its edges left where
/// they are.
fn move_plane(record: &mut Brep, f: usize, axis: usize, off: f64) {
    match &mut record.faces[f].surface {
        Surface::Plane { origin, .. } => origin[axis] += off,
        Surface::PlaneThrough {
            origin,
            u_point,
            v_point,
        } => {
            for p in [origin, u_point, v_point] {
                p[axis] += off;
            }
        }
        s => panic!("a plane, not {}", surface_kind(s)),
    }
}

/// The normal of planar face `f` of the axis-parallel box `record`: the one coordinate the corners
/// of its net share.
fn box_face_axis(record: &Brep, f: usize) -> usize {
    let points = face_edit_net(record, f, 1 << 16).unwrap().net.points;
    (0..3)
        .find(|&c| points.iter().all(|p| (p[c] - points[0][c]).abs() < 1e-9))
        .unwrap()
}

/// A plane whose edges lie off it converts to that plane, not to the net of its edges, and still on
/// the net Edit Face moves: each face of a 10 mm cube with its plane moved along its normal by a
/// quarter of the tolerance, and by 0.6 of it (past the half the kernel holds a trim to), its edges
/// left where they are, as an importer may write it. The net Edit Face reads is the edges' own, its
/// four points at the cube's corners; the converted face has the same points at the same indices,
/// each moved by just that much along the normal, and is all of its net.
#[test]
fn a_plane_whose_edges_lie_off_it_stays_where_it_was() {
    let body = make_box([0.0; 3], [10.0; 3]).unwrap();
    let (exact, faces) = faces_of(&body, "plane");
    assert_eq!(faces.len(), 6);
    for part in [0.25, 0.6] {
        for &f in &faces {
            let off = part * exact.tolerance;
            let before = face_edit_net(&exact, f, 1 << 16).unwrap().net.points;
            let axis = box_face_axis(&exact, f);
            let mut record = exact.clone();
            move_plane(&mut record, f, axis, off);
            let (after, _) = convert_faces(&record, &[f]).unwrap();
            let now = face_surface_net(&after, f, 1 << 16).unwrap();
            assert!(!now.trimmed, "face {f}, {part}: {now:?}");
            assert_eq!(now.net.points.len(), 4);
            for (p, mut want) in now.net.points.iter().zip(before) {
                want[axis] += off;
                for c in 0..3 {
                    assert!(
                        (p[c] - want[c]).abs() <= 1e-12,
                        "face {f}, {part}: {p:?}, not {want:?}"
                    );
                }
            }
        }
    }
}

/// Edge `edge` of `record`, a straight one, written as the rational line between its ends with weights
/// 1 and 1 + `d`, and its pcurves with it: the same points at an uneven pace. At the fraction s of
/// its interval it is L s(1 - s)d / (1 + s d) ahead of the even pace, L its length: L d / 4 at the
/// middle, to first order in d.
fn uneven(record: &mut Brep, edge: usize, d: f64) {
    let w = 1.0 + d;
    let e = &mut record.edges[edge];
    let c = {
        let curve = e.nurbs.as_deref().unwrap_or(&e.curve);
        solidcore::eval::CurveEval::new(&solidcore_convert::curve(curve).unwrap()).unwrap()
    };
    let [t0, t1] = e.interval;
    let (p, q) = (c.point(t0).unwrap(), c.point(t1).unwrap());
    e.nurbs = None;
    e.curve = Curve::RationalSpline {
        knots: vec![t0, t0, t1, t1],
        homogeneous: vec![[p.x, p.y, p.z, 1.0], [q.x * w, q.y * w, q.z * w, w]],
    };
    for l in record.faces.iter_mut().flat_map(|f| &mut f.loops) {
        let Loop::Edges { edges } = l else { continue };
        for u in edges.iter_mut().filter(|u| u.edge as usize == edge) {
            let [a, b] = pcurve_ends(&u.pcurve).unwrap();
            u.pcurve = Curve2::RationalSpline {
                knots: vec![t0, t0, t1, t1],
                homogeneous: vec![[a[0], a[1], 1.0], [b[0] * w, b[1] * w, w]],
            }
            .into();
        }
    }
}

/// An edge is held to the surface its converted face gets, not only to the net the edges make: each
/// face of a 10 mm cube read at a tolerance of `body` nm, its edges and vertices at `edges` nm, its
/// plane moved `e` nm off its edges and one of them `t` nm uneven in pace ([`uneven`]). The
/// net runs every side at an even pace and is put on the plane, so on it that edge is
/// sqrt(e² + t²) from its pcurve: held to `edges`, and the pace alone to half of it. A face not on
/// that net keeps its plane's own form, on which the edge is the `e` off it was, trimmed (its
/// pcurve there is rational, at the edge's pace).
///
/// At 1000 throughout, 450 uneven is taken, and 950 off, and 600 off with 450 uneven (750); 950 off
/// with 450 uneven is 1051 and is not. The edge's own tolerance decides, not the body's: with the
/// edges at 3000 and the body at 1000, 2900 off is taken, and 1900 off with 900 uneven (2102), but
/// not 2900 with 900 (3036); with the edges at 1000 and the body at 3000, 600 uneven is past 500.
#[test]
fn an_edge_off_its_plane_and_uneven_is_held_to_the_face_it_gets() {
    let (exact, faces) = faces_of(&make_box([0.0; 3], [10.0; 3]).unwrap(), "plane");
    // a nanometre, in mm
    let nm = 1e-6;
    for (body, edges, e, t, on_net) in [
        (1000.0, 1000.0, 0.0, 450.0, true),
        (1000.0, 1000.0, 950.0, 0.0, true),
        (1000.0, 1000.0, 600.0, 450.0, true),
        (1000.0, 1000.0, 950.0, 450.0, false),
        (1000.0, 3000.0, 2900.0, 0.0, true),
        (1000.0, 3000.0, 1900.0, 900.0, true),
        (1000.0, 3000.0, 2900.0, 900.0, false),
        (3000.0, 1000.0, 0.0, 600.0, false),
    ] {
        for &f in &faces {
            let what = format!("face {f}, {body} {edges} {e} {t}");
            let mut record = exact.clone();
            record.tolerance = body * nm;
            for x in &mut record.edges {
                x.tolerance = edges * nm;
            }
            for v in &mut record.vertices {
                v.tolerance = edges * nm;
            }
            move_plane(&mut record, f, box_face_axis(&exact, f), e * nm);
            let Loop::Edges { edges: uses } = &record.faces[f].loops[0] else {
                panic!("a cube's face has edges")
            };
            let edge = uses[0].edge as usize;
            uneven(&mut record, edge, 4.0 * t * nm / 10.0);
            let was = edges_off(&record, f, &record.faces[f].surface);
            assert!((was - e * nm).abs() <= 1e-9, "{what}: {was} before");
            let (after, _) = convert_faces(&record, &[f]).unwrap();
            let now = face_surface_net(&after, f, 1 << 16).unwrap();
            let off = edges_off(&after, f, &after.faces[f].surface);
            let want = if on_net { (e * e + t * t).sqrt() } else { e };
            // (the pace is t to first order: 3e-4 of it less at the most)
            assert!(
                (off - want * nm).abs() <= 1e-3 * t * nm + 1e-9,
                "{what}: {off}"
            );
            assert_eq!(!now.trimmed, on_net, "{what}: {now:?}");
            assert!(off <= edges * nm, "{what}: {off}, past the tolerance");
        }
    }
}

/// The bilinear patch with these corners over [0, 1]²: u from the first pair to the second, v along
/// each pair.
fn patch(points: [[[f64; 3]; 2]; 2]) -> GapFace {
    let surface = Surface::Spline {
        u_knots: vec![0.0, 0.0, 1.0, 1.0],
        v_knots: vec![0.0, 0.0, 1.0, 1.0],
        points: points.iter().map(|row| row.to_vec()).collect(),
    };
    GapFace::new(&surface, [[0.0, 1.0]; 2]).unwrap().unwrap()
}

/// An edge that runs along a side of a patch takes the line between the side's corners, bit for
/// bit, whichever way it runs: on the trapezoid (0, 0), (20, 0), (15, 10), (5, 10) over [0, 1]²
/// (u along the 20 side), the side v = 1 is the edge from (5, 10) to (15, 10). `None` where the
/// line is not the edge: the side v = 0's corners (its ends 11.18 mm from the edge's), the side's
/// own turned over, and an edge on the side at another pace (a quadratic whose middle control
/// point is 2 mm off the middle, so 1 mm off the line at half way: 2·½·½·2). A malformed ask is an
/// error.
#[test]
fn a_corner_line_is_taken_only_for_the_side_at_its_own_pace() {
    let on = patch([
        [[0.0, 0.0, 0.0], [5.0, 10.0, 0.0]],
        [[20.0, 0.0, 0.0], [15.0, 10.0, 0.0]],
    ]);
    let top = Curve::Line {
        start: [5.0, 10.0, 0.0],
        end: [15.0, 10.0, 0.0],
    };
    let back = Curve::Line {
        start: [15.0, 10.0, 0.0],
        end: [5.0, 10.0, 0.0],
    };
    let uneven = Curve::Spline {
        knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        points: vec![[5.0, 10.0, 0.0], [12.0, 10.0, 0.0], [15.0, 10.0, 0.0]],
    };
    let (a, b) = ([0.0, 1.0], [1.0, 1.0]);
    let ask = |c: &Curve, ends: [[f64; 2]; 2]| on.corner_line(c, [0.0, 1.0], ends, 1e-6);
    let line = |from, to| Curve2::Spline {
        knots: vec![0.0, 0.0, 1.0, 1.0],
        points: vec![from, to],
    };
    assert_eq!(ask(&top, [a, b]).unwrap(), Some(line(a, b)));
    assert_eq!(ask(&back, [b, a]).unwrap(), Some(line(b, a)));
    assert_eq!(ask(&top, [b, a]).unwrap(), None);
    assert_eq!(ask(&top, [[0.0, 0.0], [1.0, 0.0]]).unwrap(), None);
    assert_eq!(ask(&uneven, [a, b]).unwrap(), None);
    assert!(on.corner_line(&top, [1.0, 0.0], [a, b], 1e-6).is_err());
    let lost = [a, [f64::NAN, 1.0]];
    assert!(on.corner_line(&top, [0.0, 1.0], lost, 1e-6).is_err());
    assert!(on.corner_line(&top, [0.0, 1.0], [a, b], 0.0).is_err());
}

/// The line is held to its edge at every parameter, the edge's knots included. On the unit square's
/// side y = 0 an edge of degree 1 with knots 1/32 and 1/16 is (t, 0) but at t = 1/32, where it is
/// 1e-3 mm ahead: off the side's line by 1e-3 there and by nothing from 1/16 on, so evaluating at
/// every sixteenth sees no gap. A tolerance of 1e-6 (held within half of it) refuses the line; one
/// of 3e-3 takes it.
#[test]
fn a_corner_line_is_held_to_its_edge_between_samples() {
    let on = patch([
        [[0.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
        [[1.0, 0.0, 0.0], [1.0, 1.0, 0.0]],
    ]);
    let kinked = Curve::Spline {
        knots: vec![0.0, 0.0, 1.0 / 32.0, 1.0 / 16.0, 1.0, 1.0],
        points: [0.0, 1.0 / 32.0 + 1e-3, 1.0 / 16.0, 1.0]
            .map(|x| [x, 0.0, 0.0])
            .to_vec(),
    };
    let side = [[0.0, 0.0], [1.0, 0.0]];
    let ask = |tolerance| {
        on.corner_line(&kinked, [0.0, 1.0], side, tolerance)
            .unwrap()
    };
    assert_eq!(ask(1e-6), None);
    assert!(ask(3e-3).is_some());
}

/// `f` is its surface's whole box: its net reads as untrimmed, and every control point of each of its
/// pcurves is on one side of the box, bit for bit (the net reads so with a pcurve a fit's accuracy off
/// its side as well, [`face_side`]).
fn whole(record: &Brep, f: usize, what: &str) -> FaceNet {
    let read = face_surface_net(record, f, 1 << 16).unwrap();
    let face = &record.faces[f];
    assert!(
        !read.trimmed,
        "{what}: face {f} reads as trimmed: box {:?}, {:?}",
        face.domain, face.loops
    );
    for l in &face.loops {
        let Loop::Edges { edges } = l else { continue };
        for u in edges {
            assert!(
                side_in(face.domain, &u.pcurve).is_some(),
                "{what}: face {f} has a pcurve off its sides: box {:?}, {:?}",
                face.domain,
                u.pcurve
            );
        }
    }
    read
}

/// A solid of volume `want` that passes the kernel's whole check.
fn solid_of(body: &Body, want: f64, what: &str) {
    let found = body.check(CheckLevel::All).unwrap();
    assert!(found.is_valid(), "{what}: {found}");
    let v = body.volume(1e-9).unwrap();
    assert!((v - want).abs() <= 1e-6 * want, "{what}: {v}, not {want}");
}

/// Twice the area an outline runs round, counter-clockwise (the shoelace sum).
fn twice_area(corners: &[[f64; 2]]) -> f64 {
    let next = corners.iter().cycle().skip(1);
    corners
        .iter()
        .zip(next)
        .map(|(a, b)| a[0] * b[1] - a[1] * b[0])
        .sum()
}

/// The outlines the knot edits below take: the box, the trapezoid, a quadrilateral with no side along
/// an axis, the triangle with a corner 0.55° off straight in its base, and triangles of 60°, 30° and 1°
/// between two sides of 20, the ends of their sides 8e-10 mm apart. Each as its corners and that gap.
fn outlines() -> Vec<(&'static str, Vec<[f64; 2]>, f64)> {
    let d = 10.0 * (0.55 / 2.0 * PI / 180.0).tan();
    vec![
        (
            "box",
            vec![[0.0, 0.0], [20.0, 0.0], [20.0, 10.0], [0.0, 10.0]],
            0.0,
        ),
        (
            "trapezoid",
            vec![[0.0, 0.0], [20.0, 0.0], [14.0, 10.0], [0.0, 10.0]],
            0.0,
        ),
        (
            "quadrilateral",
            vec![[3.1, 2.7], [23.3, 4.9], [17.7, 15.1], [5.3, 11.9]],
            0.0,
        ),
        (
            "0.55 degrees off straight",
            vec![[0.0, 0.0], [10.0, -d], [20.0, 0.0], [10.0, 15.0]],
            0.0,
        ),
        ("tip of 60 degrees", thin(60.0).to_vec(), 8e-10),
        ("tip of 30 degrees", thin(30.0).to_vec(), 8e-10),
        ("tip of 1 degree", thin(1.0).to_vec(), 8e-10),
    ]
}

/// A prism 8 mm tall on an outline of [`outlines`], every face converted, with its top and a side.
fn converted_prism(corners: &[[f64; 2]], gap: f64) -> (Brep, usize, usize) {
    let sides = outline(corners, gap);
    let up = [0.0, 0.0, 1.0];
    let body = extrude(&sides, up, 8.0, 0.0, DraftCorner::Curvature, true).unwrap();
    let (record, _) = body.to_record().unwrap();
    let all: Vec<usize> = (0..record.faces.len()).collect();
    let flat = ends(&record);
    let top = *flat.iter().find(|&&f| top_of(&record, f) > 4.0).unwrap();
    let side = *all.iter().find(|f| !flat.contains(f)).unwrap();
    (convert_faces(&record, &all).unwrap().0, top, side)
}

/// Knot edits of converted faces, one after another: after each, every face of the prism is still its
/// surface's whole box (so the next edit takes it, on that face or beside it), the body passes the
/// kernel's whole check and its volume is the outline's area times 8. Both directions, on the top and
/// on a side, then every knot removed (the edges then follow, on the neighbours' surfaces too), and
/// again. An insertion moves no edge, bit for bit; a removal of all that was inserted gives the first
/// net's counts back; a triangle's collapsed side stays one point. Then the body is drilled through (a
/// hole of radius r, a ninth of the outline's height at most) and takes a post and a pocket 2r square:
/// less 8 π r², plus 8 r², less 12 r².
///
/// The pcurve of an edge that did not move was made again by projecting its ends on the new net, which
/// put the quadrilateral's 4e-11 off their sides.
///
/// The triangles keep the knots of their side: an edge that follows a removal takes the direction the
/// sheet gives it, and on those sides that turns it over and lists the record's vertices out of order,
/// which the kernel refuses (#36725, Edit Face's too). The removal there is left out until that is in.
#[test]
fn converted_faces_take_knot_edits_one_after_another() {
    use crate::surface_cvs::{edit_faces_with, Direction, EditLimits, FaceMake, KnotTimes, Make};
    let edit = |record: &Brep, face: usize, make: Make, tolerance: f64, what: &str| {
        let limits = EditLimits {
            tolerance,
            keep: None,
        };
        edit_faces_with(record, &[FaceMake { face, make }], &limits)
            .unwrap_or_else(|e| panic!("{what}: {e:?}"))
            .0
    };
    let mut failed = Vec::new();
    for (name, corners, gap) in outlines() {
        let run = || {
            let area = twice_area(&corners) / 2.0;
            let (mut now, top, side) = converted_prism(&corners, gap);
            let (first, faces) = (now.clone(), now.faces.len());
            let steps = [
                (top, Some((Direction::U, 0.3))),
                (top, Some((Direction::V, 0.3))),
                (side, Some((Direction::V, 0.6))),
                (side, Some((Direction::U, 0.3))),
                (top, Some((Direction::U, 0.6))),
                (top, None),
                (side, Some((Direction::U, 0.7))),
                (side, None),
                (top, Some((Direction::V, 0.7))),
                (top, Some((Direction::U, 0.4))),
            ];
            for (n, (f, step)) in steps.into_iter().enumerate() {
                let what = format!("{name}, step {n}");
                if corners.len() == 3 && f == side && step.is_none() {
                    continue;
                }
                let before = whole(&now, f, &what).net;
                let make = match step {
                    Some((direction, at)) => {
                        let d = usize::from(direction == Direction::V);
                        let (lo, hi) = (before.knots[d][0], *before.knots[d].last().unwrap());
                        Make::InsertKnots(vec![KnotTimes {
                            direction,
                            value: lo + at * (hi - lo),
                            times: 1,
                        }])
                    }
                    None => Make::RemoveKnots(None),
                };
                let tolerance = if step.is_some() { 1e-9 } else { 0.01 };
                let after = edit(&now, f, make, tolerance, &what);
                for g in 0..faces {
                    whole(&after, g, &what);
                }
                let net = whole(&after, f, &what).net;
                if step.is_some() {
                    assert_eq!(after.edges, now.edges, "{what}");
                    assert_eq!(after.vertices, now.vertices, "{what}");
                    assert_eq!(net.rows + net.cols, before.rows + before.cols + 1, "{what}");
                } else {
                    let was = whole(&first, f, &what).net;
                    assert_eq!((net.rows, net.cols), (was.rows, was.cols), "{what}");
                }
                if f == top && corners.len() == 3 {
                    let pole = &net.points[..net.cols];
                    assert!(pole.iter().all(|p| *p == pole[0]), "{what}: {pole:?}");
                }
                let body = Body::from_record(&after, true).unwrap().0;
                solid_of(&body, 8.0 * area, &what);
                now = after;
            }
            let n = f64::from(u32::try_from(corners.len()).unwrap());
            let [x, y] = [0, 1].map(|c| corners.iter().map(|p| p[c]).sum::<f64>() / n);
            let height = corners.iter().map(|p| p[1]).fold(0.0, f64::max);
            let r = (height / 9.0).min(1.0);
            let square = |low: f64, high: f64| {
                make_box([x - r, y - r, low], [2.0 * r, 2.0 * r, high - low]).unwrap()
            };
            let drill = make_cylinder([x, y, -1.0], r, 10.0).unwrap();
            for (tool, op, more) in [
                (drill, BooleanOp::Subtract, -PI * r * r * 8.0),
                (square(7.0, 10.0), BooleanOp::Union, 8.0 * r * r),
                (square(5.0, 9.0), BooleanOp::Subtract, -12.0 * r * r),
            ] {
                let what = format!("{name}, {op:?}");
                let body = Body::from_record(&now, true).unwrap().0;
                let made = boolean(body, tool, op)
                    .unwrap_or_else(|e| panic!("{what}: {e}"))
                    .unwrap();
                solid_of(&made, 8.0 * area + more, &what);
            }
        };
        if std::panic::catch_unwind(std::panic::AssertUnwindSafe(run)).is_err() {
            failed.push(name);
        }
    }
    assert!(failed.is_empty(), "{failed:?}");
}

/// Two converted faces edited together, or one whose points move its neighbours': the edge they share
/// is one face's boundary, along the other's side at the other's own parameters. Both are still their
/// surfaces' whole boxes after, with every face beside them: the top and a side refitted to two spans
/// each way, and a corner of the top pushed 0.01 mm along the top's first edge, which takes the two
/// sides' corners along. The box's and the trapezoid's two faces hold their
/// corners at the same numbers; where there is a rounding between them the refit may be refused
/// (`CornerHeld`). The moved corner leaves the sides ruled, so the section's area grows evenly from the
/// outline's to that of the outline with the corner moved: the volume is 8 times their mean.
#[test]
fn faces_edited_together_stay_their_whole_boxes() {
    use crate::surface_cvs::{
        edit_faces, move_face_cvs, EdgeKind, EditLimits, EditRefusal, FaceRebuild,
    };
    let mut failed = Vec::new();
    for (name, corners, gap) in outlines() {
        let run = || {
            let (record, top, side) = converted_prism(&corners, gap);
            let volume = 4.0 * twice_area(&corners);
            let twice = |face| FaceRebuild {
                face,
                degree: [1, 1],
                spans: [2, 2],
            };
            let limits = EditLimits {
                tolerance: 1e-6,
                keep: None,
            };
            let refitted = edit_faces(&record, &[twice(top), twice(side)], &limits);
            match refitted {
                Ok((after, report)) => {
                    assert!(
                        report.edges.iter().any(|e| e.kind == EdgeKind::Inner),
                        "{name}: {report:?}"
                    );
                    for f in 0..after.faces.len() {
                        whole(&after, f, &format!("{name}, refitted"));
                    }
                    let body = Body::from_record(&after, true).unwrap().0;
                    solid_of(&body, volume, &format!("{name}, refitted"));
                }
                Err(EditRefusal::CornerHeld { .. }) if !matches!(name, "box" | "trapezoid") => {}
                Err(e) => panic!("{name}: {e:?}"),
            }

            // the top's last corner: never the collapsed side's
            let net = whole(&record, top, name).net;
            let (i, j) = (net.rows - 1, net.cols - 1);
            let p = net.points[i * net.cols + j];
            let ([x0, y0], [x1, y1]) = (corners[0], corners[1]);
            let l = (x1 - x0).hypot(y1 - y0);
            let to = [
                p[0] + 0.01 * (x1 - x0) / l,
                p[1] + 0.01 * (y1 - y0) / l,
                p[2],
            ];
            let moved = move_face_cvs(&record, top, &[((i, j), to)])
                .unwrap_or_else(|e| panic!("{name}: {e:?}"));
            for f in 0..moved.faces.len() {
                whole(&moved, f, &format!("{name}, a corner moved"));
            }
            let there = whole(&moved, top, name).net.points[i * net.cols + j];
            assert_eq!(there, to, "{name}");
            let far = |c: &[f64; 2]| (c[0] - p[0]).hypot(c[1] - p[1]);
            let mut upper = corners.clone();
            let corner = upper.iter_mut().find(|c| far(c) < 1e-6).unwrap();
            *corner = [to[0], to[1]];
            let body = Body::from_record(&moved, true).unwrap().0;
            let want = 2.0 * (twice_area(&corners) + twice_area(&upper));
            solid_of(&body, want, &format!("{name}, a corner moved"));
        };
        if std::panic::catch_unwind(std::panic::AssertUnwindSafe(run)).is_err() {
            failed.push(name);
        }
    }
    assert!(failed.is_empty(), "{failed:?}");
}

/// An edge fitted on its own lies a fit's accuracy off its face's side, which is no trim. An edit that
/// does not move it keeps its pcurve as it is, bit for bit: the boundary under it is the same curve on
/// the same parameters, and a line made again along the side would be on it exactly, here 1e-8 of the
/// box off what the edge had. Each edge in turn of a 20 by 10 by 8 box's converted top is put that far
/// inside its side (2e-7 mm at most), and the top takes a middle knot each way, a refit to one bicubic
/// span, its inner point (1, 1) raised 0.1 mm by Edit Face's splice, and a middle knot each way on that.
/// That point's weight over the unit box is (1/4)² (each cubic Bernstein polynomial's integral is 1/4),
/// so the solid gains 0.1 · 200 / 16 = 1.25 mm³.
#[test]
fn a_fitted_edge_on_a_side_that_stays_keeps_its_pcurve() {
    use crate::surface_cvs::{
        edit_faces_with, move_face_cvs, Boundary, Direction, EditLimits, FaceMake, KnotTimes, Make,
    };
    let limits = EditLimits {
        tolerance: 1e-6,
        keep: None,
    };
    let (exact, top, _) = converted_prism(&outlines()[0].1, 0.0);
    for at in 0..4 {
        let mut fitted = exact.clone();
        let f = &mut fitted.faces[top];
        let domain = f.domain;
        let Loop::Edges { edges } = &mut f.loops[0] else {
            panic!("a loop of edges")
        };
        assert_eq!(edges.len(), 4);
        let side = side_in(domain, &edges[at].pcurve).unwrap();
        let (across, by) = match side {
            Boundary::Left => (0, 1e-8),
            Boundary::Right => (0, -1e-8),
            Boundary::Bottom => (1, 1e-8),
            Boundary::Top => (1, -1e-8),
        };
        let Curve2::Spline { points, .. } = &mut *edges[at].pcurve else {
            panic!("a spline pcurve")
        };
        for p in points {
            p[across] += by * (domain[across][1] - domain[across][0]);
        }
        let face = &fitted.faces[top];
        let Loop::Edges { edges } = &face.loops[0] else {
            panic!("a loop of edges")
        };
        assert_eq!(side_in(domain, &edges[at].pcurve), None);
        assert_eq!(face_side(face, &edges[at].pcurve), Some(side));

        let middle = [Direction::U, Direction::V].map(|direction| {
            let [lo, hi] = domain[usize::from(direction == Direction::V)];
            KnotTimes {
                direction,
                value: lo + 0.5 * (hi - lo),
                times: 1,
            }
        });
        let knots = Make::InsertKnots(middle.to_vec());
        let made = |record: &Brep, make: &Make, what: &str| {
            let make = make.clone();
            edit_faces_with(record, &[FaceMake { face: top, make }], &limits)
                .unwrap_or_else(|e| panic!("{side:?}, {what}: {e:?}"))
                .0
        };
        let same = |after: &Brep, volume: f64, what: &str| {
            let what = format!("{side:?}, {what}");
            assert_eq!(after.faces[top].domain, domain, "{what}");
            assert_eq!(after.faces[top].loops, fitted.faces[top].loops, "{what}");
            assert!(
                !face_surface_net(after, top, 1 << 16).unwrap().trimmed,
                "{what}"
            );
            let body = Body::from_record(after, true).unwrap().0;
            solid_of(&body, volume, &what);
        };
        same(&made(&fitted, &knots, "knots"), 1600.0, "knots");
        let one_span = Make::Refit {
            degree: [3, 3],
            spans: [1, 1],
        };
        let cubic = made(&fitted, &one_span, "refit");
        same(&cubic, 1600.0, "refit");
        let net = face_surface_net(&cubic, top, 1 << 16).unwrap().net;
        assert_eq!((net.rows, net.cols), (4, 4));
        let [x, y, z] = net.points[net.cols + 1];
        let raised = move_face_cvs(&cubic, top, &[((1, 1), [x, y, z + 0.1])])
            .unwrap_or_else(|e| panic!("{side:?}: {e:?}"));
        same(&raised, 1601.25, "a point raised");
        let refined = made(&raised, &knots, "knots on the raised net");
        same(&refined, 1601.25, "knots on the raised net");
    }
}
