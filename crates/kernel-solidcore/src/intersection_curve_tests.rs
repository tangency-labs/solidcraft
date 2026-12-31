//! A face whose edge is an intersection curve that does not evaluate (#1252): meshing it neither
//! panics nor gives non-finite points.

use solidcore_record::brep::{self as b, Curve, Curve2, Surface};
use solidcraft_geom::Vec3Geom;

/// A plane at height `z` with its parameters along x and y.
fn plane(z: f64) -> Surface {
    Surface::Plane { origin: [0.0, 0.0, z], u_axis: [1.0, 0.0, 0.0], v_axis: [0.0, 1.0, 0.0] }
}

/// A triangular sheet at z = 0.5 whose first edge is the intersection of two planes: the parallel
/// planes `z = 0` and `z = 1` when `support_gap` is `1.0` (the projection onto both never
/// converges), the same plane twice when it is `0.0` (the leader lies on both and always
/// evaluates).
fn triangle_with_intersection_edge(support_gap: f64) -> b::Brep {
    triangle_with_first_edge(Curve::SurfaceIntersection {
        surfaces: [Box::new(plane(0.5 - support_gap / 2.0)), Box::new(plane(0.5 + support_gap / 2.0))],
        leader: Box::new(Curve::Polyline { points: vec![CORNERS[0], CORNERS[1]] }),
        tolerance: 0.01,
    })
}

/// The corners of [`triangle_with_first_edge`]'s sheet.
const CORNERS: [[f64; 3]; 3] = [[0.0, 0.0, 0.5], [1.0, 0.0, 0.5], [0.5, 1.0, 0.5]];

/// A triangular sheet at z = 0.5 on [`CORNERS`] whose first edge, from the first corner to the
/// second, is `traced`, the others straight.
fn triangle_with_first_edge(traced: Curve) -> b::Brep {
    let corners = CORNERS;
    let uv = [[0.0, 0.0], [1.0, 0.0], [0.5, 1.0]];
    let curve = |k: usize| if k == 0 { traced.clone() } else { Curve::Line { start: corners[k], end: corners[(k + 1) % 3] } };
    let edges = (0..3)
        .map(|k| b::Edge {
            nurbs: None,
            curve: curve(k),
            interval: [0.0, 1.0],
            vertices: [k as u32, ((k + 1) % 3) as u32],
            tolerance: 1e-6,
            uses: Vec::new(),
        })
        .collect();
    let uses = (0..3)
        .map(|k| b::OrientedEdge {
            edge: k as u32,
            forward: true,
            pcurve: (Curve2::Spline { knots: vec![0.0, 0.0, 1.0, 1.0], points: vec![uv[k], uv[(k + 1) % 3]] }).into(),
        })
        .collect();
    let face = b::Face { nurbs: None, surface: plane(0.5), domain: [[0.0, 1.0], [0.0, 1.0]], loops: vec![b::Loop::Edges { edges: uses }] };
    let loose = b::Brep {
        version: b::VERSION,
        tolerance: 1e-6,
        regions: vec![b::Region { shells: vec![0], void: false }],
        shells: vec![b::Shell::Faces { faces: vec![b::OrientedFace { face: 0, forward: true }], wires: Vec::new() }],
        faces: vec![face],
        edges,
        vertices: corners.iter().map(|p| b::Vertex { point: *p, tolerance: 1e-6 }).collect(),
    };
    loose.canonical().unwrap().brep
}

/// Meshing an edge whose intersection curve does not evaluate (#1252): the two supports here are
/// parallel planes, so the projection never converges. Nothing may panic (wasm aborts on one, and
/// the native guard prints the message first), and a mesh that comes back is finite.
#[test]
fn meshing_an_edge_that_does_not_evaluate_neither_panics_nor_goes_non_finite() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    for gap in [1.0, 0.0] {
        let me = std::thread::current().id();
        let count = Arc::new(AtomicUsize::new(0));
        let c2 = count.clone();
        let prev = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |_| {
            if std::thread::current().id() == me {
                c2.fetch_add(1, Ordering::SeqCst);
            }
        }));
        let meshed = std::panic::catch_unwind(|| {
            crate::Body::from_record(triangle_with_intersection_edge(gap)).and_then(|body| body.mesh(&crate::MeshTolerance::chord(0.01)))
        });
        std::panic::set_hook(prev);
        assert_eq!(count.load(Ordering::SeqCst), 0, "gap {gap}: panics while meshing");
        if let Ok(Ok(mesh)) = meshed {
            assert!(mesh.positions.iter().all(|p| p.is_finite()), "gap {gap}");
        }
    }
}

/// The cubic Bézier pieces of the C1 spline through `fit` (each point's tangent half the chord of
/// its neighbours), as a sketch's fit spline gives them.
fn c1_pieces(fit: &[[f64; 2]]) -> Vec<solidcore_record::Seg2> {
    use solidcore_record::{Seg2, Vec2};
    let p: Vec<Vec2> = fit.iter().map(|q| Vec2::new(q[0], q[1])).collect();
    let n = p.len();
    let t: Vec<Vec2> = (0..n).map(|i| (p[(i + 1).min(n - 1)] - p[i.saturating_sub(1)]) * 0.5).collect();
    (0..n - 1).map(|i| Seg2::Cubic { p0: p[i], p1: p[i] + t[i] / 3.0, p2: p[i + 1] - t[i + 1] / 3.0, p3: p[i + 1] }).collect()
}

/// A solid extruded from a profile whose top is a spline (one wall over its three spans, as
/// Extrude makes it, #11687) meets a wall swept up from another spline crossing it: the spline
/// wall's face, given first, yields where they meet. The crossing wall stops inside that face, so
/// its imprint places the curve without cutting the face, which counts (0.57.0 refused the
/// intersection curve here, "projects to nothing", as the imprint cut no face: solidcore#3563).
#[test]
fn a_spline_wall_of_several_spans_meets_a_crossing_wall() {
    use solidcore_record::{Loop2, Plane, Region2, Seg2, Vec2, Vec3};
    let mut outer = c1_pieces(&[[-2.0, 15.0], [15.0, 3.0], [35.0, 17.0], [55.0, 5.0]]);
    outer.extend([
        Seg2::Line { a: Vec2::new(55.0, 5.0), b: Vec2::new(55.0, -10.0) },
        Seg2::Line { a: Vec2::new(55.0, -10.0), b: Vec2::new(-2.0, -10.0) },
        Seg2::Line { a: Vec2::new(-2.0, -10.0), b: Vec2::new(-2.0, 15.0) },
    ]);
    let xz = Plane { origin: Vec3::ZERO, x: Vec3::new(1.0, 0.0, 0.0), y: Vec3::new(0.0, 0.0, 1.0) };
    let region = Region2 { outer: Loop2 { segs: outer }, holes: Vec::new() };
    let solid = crate::extrude_whole_sides(&xz, &[region], -30.0, 30.0, &|_, _| true).unwrap().remove(0);
    let spline_face = solid.record().faces.iter().position(|f| matches!(f.surface, solidcore_record::brep::Surface::Spline { .. })).unwrap();
    let spline_faces = solid.record().faces.iter().filter(|f| matches!(f.surface, solidcore_record::brep::Surface::Spline { .. })).count();
    assert_eq!(spline_faces, 1, "one wall over the spline");
    let top = c1_pieces(&[[0.0, 0.0], [9.5, 12.0], [30.5, 7.0], [52.0, 15.0]]);
    let wall = crate::extrude_sheet(&Plane::XY, std::slice::from_ref(&top), -1.0, 20.0).unwrap();
    let edges = crate::intersection::meeting_edges(&solid, Some(&[spline_face]), &wall, None, 1e-2).unwrap();
    assert!(!edges.is_empty(), "the spline wall meets the crossing wall");
    // The curve runs the whole way across, from where the top spline starts to where it ends.
    let xs: Vec<f64> = edges.iter().flat_map(|e| e.points.iter().map(|p| p.x)).collect();
    let (lo, hi) = xs.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(l, h), x| (l.min(*x), h.max(*x)));
    assert!(lo < 0.5 && hi > 51.5, "x {lo}..{hi}");
}

/// A cylindrical sheet cut by a radial plane gives one straight line bounded by the shorter
/// sheet. The curved faces' display facets subdivide the line, but the line itself needs only its
/// ends at either chord tolerance and orientation.
#[test]
fn crossing_sheets_give_the_trimmed_line_at_its_two_ends() {
    use solidcore_record::{Plane, Seg2, Vec2, Vec3};
    use solidcraft_geom::prelude::*;
    use std::f64::consts::{FRAC_PI_2, FRAC_PI_4};

    let mut point_counts = Vec::new();
    for x in [Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.6, 0.0, 0.8)] {
        let frame = Plane { origin: Vec3::new(4.0, 6.0, 8.0), x, y: Vec3::new(0.0, 1.0, 0.0) };
        let arc = Seg2::Arc { center: Vec2::new(0.0, 0.0), radius: 10.0, start: -FRAC_PI_4, sweep: FRAC_PI_2 };
        let line = Seg2::Line { a: Vec2::new(0.0, 0.0), b: Vec2::new(20.0, 0.0) };
        let a = crate::extrude_sheet(&frame, &[vec![arc]], -10.0, 10.0).unwrap();
        let b = crate::extrude_sheet(&frame, &[vec![line]], -25.0, 25.0).unwrap();
        let axis = frame.normal();
        let middle = frame.origin + x * 10.0;
        let low = middle - axis * 10.0;
        let high = middle + axis * 10.0;
        for chord in [0.01, 0.0001] {
            let edges = crate::intersection::meeting_edges(&a, Some(&[0]), &b, None, chord).unwrap();
            assert_eq!(edges.len(), 1, "{x:?}, chord {chord}");
            let edge = &edges[0];
            assert!(matches!(edge.curve, Curve::Line { .. }), "{:?}", edge.curve);
            let [p, q] = [*edge.points.first().unwrap(), *edge.points.last().unwrap()];
            let curve = solidcore_ops::eval_curve::ExactCurve::read(&edge.curve).unwrap();
            for (t, point) in edge.interval.into_iter().zip([p, q]) {
                assert!(curve.point(t).unwrap().dist(point) < 1e-10, "{t}: {point:?}");
            }
            assert!(p.dist(low).max(q.dist(high)).min(p.dist(high).max(q.dist(low))) < 1e-8, "{p:?} to {q:?}");
            point_counts.push(edge.points.len());
        }
    }
    assert_eq!(point_counts, [2, 2, 2, 2], "only curve ends, for each chord and orientation");
}

/// The sheet over the straight line from `a` to `b` in `plane`, from `start` to `end` along its
/// normal.
fn flat_sheet(plane: &solidcore_record::Plane, a: [f64; 2], b: [f64; 2], start: f64, end: f64) -> crate::Body {
    use solidcore_record::{Seg2, Vec2};
    let line = Seg2::Line { a: Vec2::new(a[0], a[1]), b: Vec2::new(b[0], b[1]) };
    crate::extrude_sheet(plane, &[vec![line]], start, end).unwrap()
}

/// #37151: a web standing on a base sheet meets it in one line whichever is given first. The base
/// is z = 0 over x and y from -50 to 50, the web y = 0 over x from -40 to 40, so they share the
/// points (x, 0, 0) with x from -40 to 40. Where the web ends on the base (z from 0) that line is
/// the web's own edge; where it crosses the base (z from -30) it is an edge of neither.
#[test]
fn a_sheet_that_ends_on_another_meets_it_in_either_order() {
    use solidcore_record::{Plane, Vec3};
    let base = flat_sheet(&Plane::XZ, [-50.0, 0.0], [50.0, 0.0], -50.0, 50.0);
    let ends = [Vec3::new(-40.0, 0.0, 0.0), Vec3::new(40.0, 0.0, 0.0)];
    for foot in [0.0, -30.0] {
        let web = flat_sheet(&Plane::XY, [-40.0, 0.0], [40.0, 0.0], foot, 30.0);
        for (order, a, b) in [("web first", &web, &base), ("base first", &base, &web)] {
            for face in [None, Some(&[0][..])] {
                let edges = crate::intersection::meeting_edges(a, face, b, face, 1e-2).unwrap();
                assert_eq!(edges.len(), 1, "foot {foot}, {order}, face {face:?}");
                let (p, q) = (*edges[0].points.first().unwrap(), *edges[0].points.last().unwrap());
                let off = p.dist(ends[0]).max(q.dist(ends[1])).min(p.dist(ends[1]).max(q.dist(ends[0])));
                assert!(off < 1e-8, "foot {foot}, {order}, face {face:?}: {p:?} to {q:?}");
            }
        }
    }
}

/// #37151: a web that meets a tube on both sides, on one of them with its own side edge. The tube
/// is of radius 10 about z, z from -5 to 25, one face whose seam is at x = 0; the web is y = 0, x from
/// -30 to 10, z from 0 to 20. The plane y = 0 cuts the tube in the lines x = -10 and x = 10, and the
/// web holds both over z from 0 to 20, the second as its side. With the web first the line it always
/// gave (x = -10) stays the first.
#[test]
fn a_web_that_crosses_a_tube_and_ends_on_it_meets_it_twice_in_either_order() {
    use solidcore_record::{Plane, Seg2, Vec2, Vec3};
    use std::f64::consts::{FRAC_PI_2, TAU};
    let round = Seg2::Arc { center: Vec2::new(0.0, 0.0), radius: 10.0, start: FRAC_PI_2, sweep: TAU };
    let tube = crate::extrude_sheet(&Plane::XY, &[vec![round]], -5.0, 25.0).unwrap();
    let web = flat_sheet(&Plane::XY, [-30.0, 0.0], [10.0, 0.0], 0.0, 20.0);
    for (order, a, b) in [("web first", &web, &tube), ("tube first", &tube, &web)] {
        let edges = crate::intersection::meeting_edges(a, None, b, None, 1e-2).unwrap();
        assert_eq!(edges.len(), 2, "{order}: {edges:?}");
        let mut at = Vec::new();
        for e in &edges {
            let (p, q) = (*e.points.first().unwrap(), *e.points.last().unwrap());
            let x = 10.0 * p.x.signum();
            let ends = [Vec3::new(x, 0.0, 0.0), Vec3::new(x, 0.0, 20.0)];
            let off = p.dist(ends[0]).max(q.dist(ends[1])).min(p.dist(ends[1]).max(q.dist(ends[0])));
            // The kernel's working tolerance: where it places a crossing.
            assert!(off < 1e-5, "{order}: {p:?} to {q:?}");
            at.push((x, e.on_own_edge));
        }
        if order == "web first" {
            assert_eq!(at, [(-10.0, false), (10.0, true)]);
        } else {
            at.sort_by(|l, r| l.0.total_cmp(&r.0));
            assert_eq!(at, [(-10.0, false), (10.0, false)]);
        }
    }
}

/// #41870: the tube fits between the four sides. Each horizontal face therefore meets it
/// in a full circle about z. A rim at one end comes after the crossing in tube-first order.
#[test]
fn a_tube_ending_on_a_box_keeps_its_rim_beside_the_crossing() {
    use solidcore_record::{Plane, Seg2, Vec2, Vec3};
    use std::f64::consts::TAU;

    let block = crate::box_solid(Vec3::new(-30.0, -30.0, 0.0), Vec3::new(60.0, 60.0, 10.0)).unwrap();
    for (radius, from, to) in [(9.5, 0.0, 20.0), (9.6, 0.0, 20.0), (10.0, 0.0, 20.0), (10.0, -5.0, 10.0), (10.0, -5.0, 15.0)] {
        let round = Seg2::Arc { center: Vec2::new(0.0, 0.0), radius, start: 0.0, sweep: TAU };
        let tube = crate::extrude_sheet(&Plane::XY, &[vec![round]], from, to).unwrap();
        for (tube_first, a, b) in [(true, &tube, &block), (false, &block, &tube)] {
            let edges = crate::intersection::meeting_edges(a, None, b, None, 1e-2).unwrap();
            let case = format!("radius {radius}, z {from}..{to}, tube first {tube_first}");
            assert_eq!(edges.len(), 2, "{case}");
            assert!(!edges[0].on_own_edge, "{case}");
            for z in [0.0, 10.0] {
                let edge = edges.iter().find(|e| (e.points[0].z - z).abs() < 1e-8).unwrap_or_else(|| panic!("{case}: missing z = {z}"));
                assert_eq!(edge.on_own_edge, tube_first && (z == from || z == to), "{case}");
                let length = solidcore_ops::curve::arc_length(&edge.curve, Some(edge.interval)).unwrap();
                assert!((length - TAU * radius).abs() < 1e-7, "{case}: {length}");
                assert!(edge.points[0].dist(*edge.points.last().unwrap()) < 1e-8, "{case}");
                let centre = Vec3::new(0.0, 0.0, z);
                assert!(edge.points.iter().all(|p| (p.z - z).abs() < 1e-8 && (p.dist(centre) - radius).abs() < 1e-8), "{case}");
            }
        }
    }
}

/// #43348: a tube of radius 28 centred at (10, 0) on a 60 x 60 x 10 box reaches past
/// the box's side at x = 30. Both pick orders give the same arcs at z = 0 and z = 10,
/// and the two upright lines at x = 30.
#[test]
fn a_tube_reaching_past_a_box_side_keeps_its_rim_in_either_order() {
    use cad_geom::det::DetMath;
    use solidcore_record::{Plane, Seg2, Vec2, Vec3};
    use std::f64::consts::TAU;

    let block = crate::box_solid(Vec3::new(-30.0, -30.0, 0.0), Vec3::new(30.0, 30.0, 10.0)).unwrap();
    let round = Seg2::Arc { center: Vec2::new(10.0, 0.0), radius: 28.0, start: 0.0, sweep: TAU };
    let tube = crate::extrude_sheet(&Plane::XY, &[vec![round]], 0.0, 20.0).unwrap();
    let arc = 28.0 * (TAU - 2.0 * (20.0_f64 / 28.0).det_acos());
    let mut expected = vec![10.0, 10.0, arc, arc];
    expected.sort_by(f64::total_cmp);
    for (tube_first, a, b) in [(true, &tube, &block), (false, &block, &tube)] {
        let case = if tube_first { "tube first" } else { "box first" };
        let edges = crate::intersection::meeting_edges(a, None, b, None, 1e-2).unwrap();
        assert_eq!(edges.len(), 4, "{case}: {edges:?}");
        let mut lengths: Vec<f64> = edges.iter().map(|e| solidcore_ops::curve::arc_length(&e.curve, Some(e.interval)).unwrap()).collect();
        lengths.sort_by(f64::total_cmp);
        for (got, want) in lengths.iter().zip(&expected) {
            assert!((got - want).abs() < 1e-7, "{case}: {lengths:?} against {expected:?}");
        }
        for z in [0.0, 10.0] {
            let edge =
                edges.iter().find(|e| e.points.iter().all(|p| (p.z - z).abs() < 1e-8)).unwrap_or_else(|| panic!("{case}: missing arc at z = {z}"));
            assert_eq!(edge.on_own_edge, tube_first && z == 0.0, "{case}, z = {z}");
        }
        let lines: Vec<_> = edges.iter().filter(|e| (e.points[0].z).abs() < 1e-8 && (e.points.last().unwrap().z - 10.0).abs() < 1e-8).collect();
        assert_eq!(lines.len(), 2, "{case}: {edges:?}");
        assert!(lines.iter().all(|e| (e.points[0].x - 30.0).abs() < 1e-8 && (e.points.last().unwrap().x - 30.0).abs() < 1e-8), "{case}");
    }
}

/// The wall lies inside all four sides, so its foot and its crossing each run
/// along the whole spline, from (-18, 2) to (18, -2) in the xy plane.
#[test]
fn a_wavy_wall_keeps_both_its_foot_and_its_crossing() {
    use solidcore_record::{Plane, Vec3};
    let fit: Vec<_> = (0..10).map(|i| [4.0 * f64::from(i) - 18.0, if i % 2 == 0 { 2.0 } else { -2.0 }]).collect();
    let wall = crate::extrude_sheet_whole_curves(&Plane::XY, &[c1_pieces(&fit)], 0.0, 20.0, &|_, _| true).unwrap();
    let block = crate::box_solid(Vec3::new(-30.0, -30.0, 0.0), Vec3::new(60.0, 60.0, 10.0)).unwrap();
    let edges = crate::intersection::meeting_edges(&wall, None, &block, None, 1e-2).unwrap();
    assert_eq!(edges.len(), 2);
    for (e, z) in edges.iter().zip([10.0, 0.0]) {
        assert_eq!(e.on_own_edge, z == 0.0);
        let a = Vec3::new(-18.0, 2.0, z);
        let b = Vec3::new(18.0, -2.0, z);
        let (p, q) = (e.points[0], *e.points.last().unwrap());
        assert!(p.dist(a).max(q.dist(b)).min(p.dist(b).max(q.dist(a))) < 1e-5);
    }
}

/// #37151: a web whose foot steps down through the base. The base is z = 0 over x and y from -50 to
/// 50; the web is y = 0, x from -40 to 40, up to z = 30, its foot at z = 0 where x < 0 and at z = -30
/// where x > 0. They share (x, 0, 0) for x from -40 to 40: the web's own edge up to x = 0, then a
/// line across it. The edges cover that once, without a gap or a doubled part.
#[test]
fn a_web_with_a_stepped_foot_meets_the_base_along_its_whole_length_in_either_order() {
    use solidcore_record::{Loop2, Plane, Region2, Seg2, Vec2, Vec3};
    let base = flat_sheet(&Plane::XZ, [-50.0, 0.0], [50.0, 0.0], -50.0, 50.0);
    let upright = Plane { origin: Vec3::ZERO, x: Vec3::new(1.0, 0.0, 0.0), y: Vec3::new(0.0, 0.0, 1.0) };
    let corners = [[-40.0, 0.0], [0.0, 0.0], [0.0, -30.0], [40.0, -30.0], [40.0, 30.0], [-40.0, 30.0]].map(|c| Vec2::new(c[0], c[1]));
    let segs = (0..6).map(|i| Seg2::Line { a: corners[i], b: corners[(i + 1) % 6] }).collect();
    let web = crate::patch_region(&upright, &Region2 { outer: Loop2 { segs }, holes: Vec::new() }).unwrap();
    for (order, a, b) in [("web first", &web, &base), ("base first", &base, &web)] {
        for face in [None, Some(&[0][..])] {
            let edges = crate::intersection::meeting_edges(a, face, b, face, 1e-2).unwrap();
            let mut spans: Vec<[f64; 2]> = Vec::new();
            for e in &edges {
                assert!(e.points.iter().all(|p| p.y.abs().max(p.z.abs()) < 1e-5), "{order}, face {face:?}: {:?}", e.points);
                let (p, q) = (e.points.first().unwrap().x, e.points.last().unwrap().x);
                spans.push([p.min(q), p.max(q)]);
            }
            spans.sort_by(|l, r| l[0].total_cmp(&r[0]));
            let mut end = -40.0;
            for [from, to] in &spans {
                assert!((from - end).abs() < 1e-5, "{order}, face {face:?}: {spans:?}");
                end = *to;
            }
            assert!((end - 40.0).abs() < 1e-5, "{order}, face {face:?}: {spans:?}");
        }
    }
}

/// #37151: two boxes that touch over part of a face each. The upper is [0, 10]² by z from 0 to 10,
/// the lower [5, 15]² by z from -10 to 0, so they touch over the square [5, 10]² at z = 0. Its sides
/// x = 5 and y = 5 are the lower box's edges and x = 10 and y = 10 the upper one's, each 5 long. The
/// sides on the second box's edges are new to the first and come first, then those on its own.
#[test]
fn boxes_that_touch_over_part_of_a_face_meet_along_all_four_sides_in_either_order() {
    use solidcore_record::Vec3;
    let upper = crate::box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0)).unwrap();
    let lower = crate::box_solid(Vec3::new(5.0, 5.0, -10.0), Vec3::new(15.0, 15.0, 0.0)).unwrap();
    // For each order, the coordinate its own two sides lie at, and the other box's.
    for (order, a, b, own, other) in [("upper first", &upper, &lower, 10.0, 5.0), ("lower first", &lower, &upper, 5.0, 10.0)] {
        let edges = crate::intersection::meeting_edges(a, None, b, None, 1e-2).unwrap();
        let flags: Vec<bool> = edges.iter().map(|e| e.on_own_edge).collect();
        assert_eq!(flags, [false, false, true, true], "{order}: {edges:?}");
        let ends_at = |e: &crate::intersection::MeetingEdge, s: Vec3, t: Vec3| {
            let (p, q) = (*e.points.first().unwrap(), *e.points.last().unwrap());
            p.dist(s).max(q.dist(t)).min(p.dist(t).max(q.dist(s))) < 1e-5
        };
        for (pair, c) in [(&edges[..2], other), (&edges[2..], own)] {
            let sides = [[Vec3::new(c, 5.0, 0.0), Vec3::new(c, 10.0, 0.0)], [Vec3::new(5.0, c, 0.0), Vec3::new(10.0, c, 0.0)]];
            for [s, t] in sides {
                assert_eq!(pair.iter().filter(|e| ends_at(e, s, t)).count(), 1, "{order}, {s:?} to {t:?}: {edges:?}");
            }
        }
    }
}

/// Imprinting each by the other (#37151) finds no curve where there is none: a web 1 mm above the
/// base, and a web whose foot is the base's own side (that base runs over y from 0 to 50, both
/// over x from -40 to 40), an edge of each, so a new edge of neither.
#[test]
fn sheets_apart_or_touching_edge_to_edge_have_no_meeting_curve() {
    use solidcore_record::Plane;
    let whole = flat_sheet(&Plane::XZ, [-50.0, 0.0], [50.0, 0.0], -50.0, 50.0);
    let half = flat_sheet(&Plane::XZ, [-40.0, 0.0], [40.0, 0.0], 0.0, 50.0);
    for (what, base, foot) in [("apart", &whole, 1.0), ("edge to edge", &half, 0.0)] {
        let web = flat_sheet(&Plane::XY, [-40.0, 0.0], [40.0, 0.0], foot, 30.0);
        for (order, a, b) in [("web first", &web, base), ("base first", base, &web)] {
            let edges = crate::intersection::meeting_edges(a, None, b, None, 1e-2).unwrap();
            assert!(edges.is_empty(), "{what}, {order}: {edges:?}");
        }
    }
}

/// #29324: an edge solved off a sparse leader can bow far out of the leader's box. A plane
/// z = 0.5 cut by a cylinder about (0.5, 0.25) of radius sqrt(0.3125) through the first two
/// corners, its leader the straight line between them: the edge sags to y = 0.25 - sqrt(0.3125)
/// (about -0.309) at x = 0.5, outside the outline box (y from 0) by more than the pick reach.
/// A pick there finds that edge, and the box test keeps the body.
#[test]
fn a_pick_on_an_edge_bowed_off_its_sparse_leader_is_kept() {
    let radius = 0.3125_f64.sqrt();
    let cylinder = Surface::Cylinder { frame: b::Frame { origin: [0.5, 0.25, 0.0], x_axis: [1.0, 0.0, 0.0], y_axis: [0.0, 1.0, 0.0] }, radius };
    let body = crate::Body::from_record(triangle_with_first_edge(Curve::SurfaceIntersection {
        surfaces: [Box::new(plane(0.5)), Box::new(cylinder)],
        leader: Box::new(Curve::Polyline { points: vec![CORNERS[0], CORNERS[1]] }),
        tolerance: 1e-6,
    }))
    .unwrap();
    let size = body.size();
    let (tol, reach) = ((size * 1e-3).max(1e-3), size * 0.05 + 1e-3);
    let sag = solidcore_record::Vec3::new(0.5, 0.25 - radius, 0.5);
    let outline = body.outline_bounds();
    assert!(!outline.inflated(reach + outline.diagonal() * 0.05).contains(sag), "{outline:?}: the pick must lie outside");
    let (_, d) = body.nearest_edge(sag, tol).unwrap().unwrap();
    assert!(d <= reach, "{d}");
    assert!(body.edges_may_reach(sag, reach));
}

/// The two imprints made beside each other are the ones made alone: the same bodies with the same
/// new edges, the first operand's first.
#[test]
fn imprints_beside_each_other_are_the_ones_made_alone() {
    use solidcore_record::{Plane, Seg2, Vec2, Vec3};
    let upright = Plane { origin: Vec3::ZERO, x: Vec3::new(1.0, 0.0, 0.0), y: Vec3::new(0.0, 0.0, 1.0) };
    let line = Seg2::Line { a: Vec2::new(-20.0, 0.0), b: Vec2::new(20.0, 0.0) };
    let wall = crate::extrude_sheet(&Plane::XY, &[c1_pieces(&[[-15.0, -4.0], [-5.0, 6.0], [5.0, -6.0], [15.0, 4.0]])], -10.0, 10.0).unwrap();
    let flat = crate::extrude_sheet(&upright, &[vec![line]], -12.0, 12.0).unwrap();
    let alone = [
        crate::intersection::imprinted_edges(&wall, None, &flat, Some(&[0])).unwrap().unwrap(),
        crate::intersection::imprinted_edges(&flat, Some(&[0]), &wall, None).unwrap().unwrap(),
    ];
    let beside = crate::intersection::imprinted_both_ways(&wall, &flat, 0);
    for (alone, beside) in alone.into_iter().zip(beside) {
        let beside = beside.unwrap().unwrap();
        assert!(!alone.1.is_empty());
        assert_eq!(alone.1, beside.1);
        assert_eq!(format!("{:?}", alone.0.record()), format!("{:?}", beside.0.record()));
    }
}

/// A refusal of work made beside other work keeps its code on the caller's thread, as if made
/// there; where both refuse, the first's.
#[test]
fn a_refusal_beside_other_work_keeps_its_code() {
    // A 2 mm thick wall whose top edges are rounded past 1 mm: the two rounds overlap.
    let refused = |radius: f64| -> crate::Result<()> {
        let wall = solidcraft_smlib::Brep::make_box([0.0; 3], [30.0, 2.0, 10.0]).unwrap();
        let round = wall.fillet(&[[15.0, 0.0, 10.0], [15.0, 2.0, 10.0]], 1e-3, radius);
        round.map(|_| ()).map_err(|e| crate::smlib_error(format!("round {radius}"), e))
    };
    let expected = refused(1.5).unwrap_err();
    let code = crate::failure::code_for(&expected);
    assert!(code.is_some());
    // Another refusal after it takes its place as the thread's last one: its code is lost.
    let other = || refused(40.0);
    assert_ne!(other().unwrap_err(), expected);
    assert_eq!(crate::failure::code_for(&expected), None);
    let beside = |second_refuses: bool| {
        crate::intersection::beside(|first| match (first, second_refuses) {
            (true, _) => refused(1.5),
            (false, true) => other(),
            (false, false) => Ok(()),
        })
    };
    // Beside each other, and in turn as where the kernel counts its work.
    for (second_refuses, counted) in [(false, false), (true, false), (false, true), (true, true)] {
        crate::failure::clear();
        let [first, second] =
            if counted { solidcraft_smlib::stop::within_polls(u64::MAX, || beside(second_refuses)).0 } else { beside(second_refuses) };
        assert_eq!(second.is_err(), second_refuses);
        let first = first.unwrap_err();
        assert_eq!(first, expected);
        assert_eq!(crate::failure::code_for(&first), code);
    }
    crate::failure::clear();
    let [first, second] = crate::intersection::beside(|first| if first { Ok(()) } else { refused(1.5) });
    first.unwrap();
    assert_eq!(crate::failure::code_for(&second.unwrap_err()), code);
}
