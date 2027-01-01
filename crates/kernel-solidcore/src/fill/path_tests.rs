//! Tests for the patch on a closed loop of 3D sketch curves (#34059): the issue's saddle and
//! five-curve loop, drawn splines and an arc kept exact as the face's edges, and the refusals.

use cad_geom::det::DetMath;
use solidcore_ops::eval_curve::ExactCurve;
use solidcore_ops::eval_surface::ExactSurface;
use solidcore_record::Vec3;
use solidcore_record::brep as b;
use solidcraft_geom::prelude::*;

use super::patch_path;
use crate::body::Body;
use crate::point_path::{PointPath, PointPiece};
use crate::{PathSeg, measure};

fn v(x: f64, y: f64, z: f64) -> Vec3 {
    Vec3::new(x, y, z)
}

/// A path of 3D lines (two-point curves) round `corners`.
fn lines(corners: &[Vec3]) -> PointPath {
    let pieces = corners.iter().zip(corners.iter().cycle().skip(1)).map(|(a, b)| PointPiece::Polyline(vec![*a, *b])).collect();
    PointPath { pieces }
}

/// The issue's saddle: a 20 mm square whose corners rise and fall 4 mm in turn.
fn saddle() -> Vec<Vec3> {
    vec![v(0.0, 0.0, 0.0), v(20.0, 0.0, 4.0), v(20.0, 20.0, 0.0), v(0.0, 20.0, 4.0)]
}

fn record(body: &Body) -> b::Brep {
    crate::native::brep_record(body).unwrap()
}

/// The fill's face tolerance for a loop with these corners: 10⁻⁶ of the diameter of the
/// smallest ball holding them, at least 10⁻⁵ mm (`fill::face_tolerance`).
fn tolerance(corners: &[Vec3]) -> f64 {
    let ball = solidcraft_geom::Ball::enclosing(corners).unwrap();
    (ball.diameter() * 1e-6).max(1e-5)
}

/// The farthest point along the body's edges from the nearest of its faces' surfaces.
fn edges_off_surfaces(body: &Body) -> f64 {
    let r = record(body);
    let surfaces: Vec<ExactSurface> = r.faces.iter().map(|f| ExactSurface::new(f.parameters()).unwrap()).collect();
    let mut worst = 0.0f64;
    for e in &r.edges {
        let c = ExactCurve::read(e.parameters()).unwrap();
        let [t0, t1] = e.interval;
        for k in 0..=24 {
            let p = c.point(t0 + (t1 - t0) * k as f64 / 24.0).unwrap();
            let near = surfaces
                .iter()
                .filter_map(|s| s.project(p, None, f64::INFINITY).and_then(|uv| s.point(uv)).map(|q| q.dist(p)))
                .fold(f64::INFINITY, f64::min);
            worst = worst.max(near);
        }
    }
    worst
}

/// The height of the one face over `(x, y)`: Newton on the face's surface for the point whose
/// x and y are these.
fn height_over(body: &Body, x: f64, y: f64) -> f64 {
    let r = record(body);
    let face = &r.faces[0];
    let s = ExactSurface::new(face.parameters()).unwrap();
    let [[u0, u1], [v0, v1]] = face.domain;
    let (mut u, mut w) = ((u0 + u1) / 2.0, (v0 + v1) / 2.0);
    for _ in 0..40 {
        let (q, a, c) = s.derivs(u, w).unwrap();
        let (rx, ry) = (q.x - x, q.y - y);
        let det = a.x * c.y - a.y * c.x;
        u = (u - (c.y * rx - c.x * ry) / det).clamp(u0, u1);
        w = (w - (a.x * ry - a.y * rx) / det).clamp(v0, v1);
    }
    let q = s.point([u, w]).unwrap();
    assert!((q.x - x).abs() < 1e-9 && (q.y - y).abs() < 1e-9, "no point of the face over ({x}, {y})");
    q.z
}

/// Each edge's ends, as points.
fn edge_ends(body: &Body) -> Vec<[Vec3; 2]> {
    let r = record(body);
    r.edges
        .iter()
        .map(|e| {
            e.vertices.map(|i| {
                let p = r.vertices[i as usize].point;
                v(p[0], p[1], p[2])
            })
        })
        .collect()
}

#[test]
fn the_issue_saddle_fills_with_one_face_on_its_four_lines() {
    let corners = saddle();
    let made = patch_path(&lines(&corners), 0.0).unwrap();
    assert_eq!(made.face_count(), 1);
    let r = record(&made);
    assert_eq!(r.edges.len(), 4, "one edge per line");
    // Each edge is its line, exactly: a line record between two of the corners.
    for e in &r.edges {
        let b::Curve::Line { start, end } = e.curve else { panic!("a line side became {:?}", e.curve) };
        let (s, z) = (v(start[0], start[1], start[2]), v(end[0], end[1], end[2]));
        let k = corners.iter().position(|c| *c == s).expect("starts at a corner");
        assert_eq!(corners[(k + 1) % 4], z, "runs to the next corner");
    }
    let tol = tolerance(&corners);
    assert!(edges_off_surfaces(&made) <= tol, "the surface holds its edges to {tol}");
    // The loop goes to itself under a quarter turn about the square's centre with z → 4 − z
    // (corner heights 0, 4, 0, 4 turn into 4, 0, 4, 0), and so does its fill: over the centre
    // the face is at height 2.
    let centre = height_over(&made, 10.0, 10.0);
    assert!((centre - 2.0).abs() <= tol, "centre at {centre}");
    // The fill keeps between the lowest and highest corners, as the issue asks (z 0 to 4).
    let bbox = measure(&made).unwrap().bbox;
    assert!(bbox.min.z >= -tol && bbox.max.z <= 4.0 + tol, "z {}..{}", bbox.min.z, bbox.max.z);
}

#[test]
fn the_issue_five_curve_loop_with_a_side_of_two_curves_fills() {
    let corners = [v(0.0, 0.0, 0.0), v(20.0, 0.0, 4.0), v(25.0, 12.0, 0.0), v(10.0, 22.0, 4.0), v(-4.0, 12.0, 0.0)];
    let made = patch_path(&lines(&corners), 0.0).unwrap();
    assert_eq!(made.face_count(), 1);
    assert_eq!(record(&made).edges.len(), 5);
    let ends = edge_ends(&made);
    for c in &corners {
        assert_eq!(ends.iter().filter(|[a, z]| a == c || z == c).count(), 2, "{c:?} joins two edges");
    }
    let tol = tolerance(&corners);
    assert!(edges_off_surfaces(&made) <= tol);
    let bbox = measure(&made).unwrap().bbox;
    assert!(bbox.min.z >= -tol && bbox.max.z <= 4.0 + tol, "z {}..{}", bbox.min.z, bbox.max.z);
}

#[test]
fn drawn_splines_are_the_faces_edges_exactly() {
    // A ring of radius 10 whose height is 2·cos 2θ (a potato chip), drawn as two 3D splines
    // through seven points each, one half of the ring each.
    let at = |t: f64| v(10.0 * t.det_cos(), 10.0 * t.det_sin(), 2.0 * (2.0 * t).det_cos());
    let half = |from: f64| (0..7).map(|k| at(from + std::f64::consts::PI * k as f64 / 6.0)).collect::<Vec<_>>();
    let (mut a, mut c) = (half(0.0), half(std::f64::consts::PI));
    // The halves share their ends exactly, as a sketch's merged ends do.
    (a[0], c[0]) = (at(0.0), at(std::f64::consts::PI));
    (a[6], c[6]) = (c[0], a[0]);
    let path =
        PointPath { pieces: vec![PointPiece::Spline { fit: a.clone(), reversed: false }, PointPiece::Spline { fit: c.clone(), reversed: false }] };
    // Each drawn spline is one exact edge: a cubic B-spline (its Catmull-Rom spans joined)
    // through every point it was drawn through.
    let segs = crate::point_path::path_segs_by_piece(&path).unwrap();
    for (k, fit) in [&a, &c].into_iter().enumerate() {
        let run: Vec<PathSeg> = segs.iter().filter(|(_, p)| *p == k).map(|(s, _)| *s).collect();
        let (curve, interval) = super::piece_edge(&run).unwrap().record().unwrap();
        assert!(matches!(curve, b::Curve::Spline { .. }), "a drawn spline became {curve:?}");
        let exact = ExactCurve::read(&curve).unwrap();
        for p in fit.iter() {
            let off = off_curve(&exact, interval, *p);
            assert!(off < 1e-9, "{p:?} is {off} off its edge");
        }
    }
    // The fill (one face, or the general fill's patches where the height field refuses the rim,
    // as it does on this one) keeps to its edges.
    let made = patch_path(&path, 0.0).unwrap();
    assert!(made.face_count() >= 1);
    let corners: Vec<Vec3> = a.iter().chain(&c).copied().collect();
    assert!(edges_off_surfaces(&made) <= tolerance(&corners));
}

#[test]
fn an_arc_side_is_kept_as_its_exact_arc() {
    // A half circle of radius 10 on z = 0 from (0, 0, 0) to (20, 0, 0) through (10, −10, 0), then
    // lines up to (20, 20, 4), across to (0, 20, 4) and back: the lines lie in z = y/5, which
    // the arc (z = 0 at y < 0) leaves, so the loop lies in no plane.
    let arc = PathSeg::Arc { a: v(0.0, 0.0, 0.0), center: v(10.0, 0.0, 0.0), axis: v(0.0, 0.0, 1.0), angle: std::f64::consts::PI };
    let corners = [v(20.0, 0.0, 0.0), v(20.0, 20.0, 4.0), v(0.0, 20.0, 4.0), v(0.0, 0.0, 0.0)];
    let mut pieces = vec![PointPiece::Spans(vec![arc])];
    pieces.extend(corners.windows(2).map(|w| PointPiece::Polyline(w.to_vec())));
    let made = patch_path(&PointPath { pieces }, 0.0).unwrap();
    assert_eq!(made.face_count(), 1);
    let r = record(&made);
    let arcs: Vec<&b::Edge> = r.edges.iter().filter(|e| matches!(e.curve, b::Curve::RationalSpline { .. })).collect();
    assert_eq!(arcs.len(), 1, "the arc is one rational edge");
    // Every point of it is 10 from the centre, on z = 0.
    let c = ExactCurve::read(arcs[0].parameters()).unwrap();
    let [t0, t1] = arcs[0].interval;
    for k in 0..=16 {
        let p = c.point(t0 + (t1 - t0) * k as f64 / 16.0).unwrap();
        assert!((p.dist(v(10.0, 0.0, 0.0)) - 10.0).abs() < 1e-9 && p.z.abs() < 1e-12, "{p:?}");
    }
    let mut all = corners.to_vec();
    all.push(v(10.0, -10.0, 0.0));
    assert!(edges_off_surfaces(&made) <= tolerance(&all));
}

#[test]
fn curves_that_do_not_meet_or_no_curves_are_refused() {
    // The last line stops 0.001 mm short of the first corner: more than the 2.9·10⁻⁵ mm the fill
    // holds this loop to.
    let mut path = lines(&saddle());
    if let Some(PointPiece::Polyline(pts)) = path.pieces.last_mut() {
        pts[1] = v(0.0, 0.001, 0.0);
    }
    let e = patch_path(&path, 0.0).unwrap_err().to_string();
    assert!(e.contains("do not meet end to end"), "{e}");
    // So does a line that starts 0.001 mm away from where the one before it ends (the segments
    // would start it where that one ends).
    let mut path = lines(&saddle());
    if let Some(PointPiece::Polyline(pts)) = path.pieces.get_mut(2) {
        pts[0] = v(20.0, 20.0, 0.001);
    }
    let e = patch_path(&path, 0.0).unwrap_err().to_string();
    assert!(e.contains("do not meet end to end"), "{e}");
    // Ends 2·10⁻⁵ mm apart, as two ends the sketch merges into one corner can be: within twice
    // the 2.9·10⁻⁵ mm tolerance, so they meet at their middle.
    let mut path = lines(&saddle());
    if let Some(PointPiece::Polyline(pts)) = path.pieces.last_mut() {
        pts[1] = v(0.0, 2e-5, 0.0);
    }
    assert_eq!(patch_path(&path, 0.0).unwrap().face_count(), 1);
    assert!(patch_path(&PointPath { pieces: Vec::new() }, 0.0).is_err());
}

#[test]
fn a_crown_fills_the_middle_of_the_fitted_face_and_keeps_its_edges() {
    let corners = saddle();
    let plain = patch_path(&lines(&corners), 0.0).unwrap();
    let full = patch_path(&lines(&corners), 0.25).unwrap();
    assert_eq!(full.face_count(), 1);
    let tol = tolerance(&corners);
    assert!(edges_off_surfaces(&full) <= tol);
    // The crown adds the dome over the loop's outline, whose top is crown × the diagonal of the
    // plain fill's box (`dome_on_fill`). The outline is a square, a quarter turn of which (and a
    // reflection in its plane) maps the loop onto itself, so the dome's top is over its centre: the
    // middle of either surface's domain, whose parameters are coordinates in the loop's plane.
    let middle = |body: &Body| {
        let r = record(body);
        let of = r.faces[0].parameters();
        let (b::Surface::Spline { u_knots, v_knots, .. } | b::Surface::RationalSpline { u_knots, v_knots, .. }) = of else {
            panic!("a height field is a spline")
        };
        let ends = |k: &[f64]| [k[0], k[k.len() - 1]];
        let ([u0, u1], [v0, v1]) = (ends(u_knots), ends(v_knots));
        let at = ExactSurface::new(of).unwrap().point([(u0 + u1) / 2.0, (v0 + v1) / 2.0]).unwrap();
        (at, (u1 - u0).det_hypot(v1 - v0))
    };
    let ((flat, size), (top, _)) = (middle(&plain), middle(&full));
    let bump = flat.dist(top);
    assert!((bump - 0.25 * size).abs() < 1e-6 * size, "the middle moved {bump}, wanted {}", 0.25 * size);
    for crown in [f64::NAN, 3.01, -0.91] {
        assert!(patch_path(&lines(&corners), crown).is_err());
    }
}

#[test]
fn a_ring_of_one_closed_curve_fills() {
    // One closed 3D polyline over the saddle's corners: one edge, closed at its one vertex.
    let corners = saddle();
    let mut ring = corners.clone();
    ring.push(corners[0]);
    let made = patch_path(&PointPath { pieces: vec![PointPiece::Polyline(ring)] }, 0.0).unwrap();
    let r = record(&made);
    assert!(made.face_count() >= 1);
    // Its edges lie on the ring's four lines: each point of them is on one of the lines.
    let on_a_line = |p: Vec3| {
        corners.iter().zip(corners.iter().cycle().skip(1)).any(|(a, b)| {
            let d = *b - *a;
            let t = ((p - *a).dot(d) / d.dot(d)).clamp(0.0, 1.0);
            (*a + d * t).dist(p) < 1e-9
        })
    };
    for e in r.edges.iter().filter(|e| e.uses.len() == 1) {
        let c = ExactCurve::read(e.parameters()).unwrap();
        let [t0, t1] = e.interval;
        for k in 0..=8 {
            assert!(on_a_line(c.point(t0 + (t1 - t0) * k as f64 / 8.0).unwrap()));
        }
    }
}

#[test]
fn a_curve_of_a_line_and_an_arc_is_one_edge() {
    // One linked curve of two spans: a line from (0, 0, 0) to (10, 0, 0) and on it a quarter
    // circle of radius 10 about (10, 10, 0) to (20, 10, 0); then lines up to (20, 30, 6), across
    // to (0, 30, 6) and back. Four curves, four edges.
    let first = vec![
        PathSeg::Line { a: v(0.0, 0.0, 0.0), b: v(10.0, 0.0, 0.0) },
        PathSeg::Arc { a: v(10.0, 0.0, 0.0), center: v(10.0, 10.0, 0.0), axis: v(0.0, 0.0, 1.0), angle: std::f64::consts::FRAC_PI_2 },
    ];
    let rest = [v(20.0, 10.0, 0.0), v(20.0, 30.0, 6.0), v(0.0, 30.0, 6.0), v(0.0, 0.0, 0.0)];
    let mut pieces = vec![PointPiece::Spans(first)];
    pieces.extend(rest.windows(2).map(|w| PointPiece::Polyline(w.to_vec())));
    let made = patch_path(&PointPath { pieces }, 0.0).unwrap();
    assert_eq!(made.face_count(), 1);
    assert_eq!(record(&made).edges.len(), 4, "the line and the arc are one edge");
}

/// How far `p` is from the curve on `interval`: Newton from the nearest of 400 samples.
fn off_curve(c: &ExactCurve, [t0, t1]: [f64; 2], p: Vec3) -> f64 {
    let at = |k: usize| t0 + (t1 - t0) * k as f64 / 400.0;
    let mut t = (0..=400).map(at).min_by(|x, y| c.point(*x).unwrap().dist(p).total_cmp(&c.point(*y).unwrap().dist(p))).unwrap();
    for _ in 0..30 {
        let (q, d) = c.derivs(t).unwrap();
        let dd = d.dot(d);
        if dd == 0.0 {
            break;
        }
        t = (t - (q - p).dot(d) / dd).clamp(t0, t1);
    }
    c.point(t).unwrap().dist(p)
}
