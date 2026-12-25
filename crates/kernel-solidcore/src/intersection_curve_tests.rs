//! A face whose edge is an intersection curve that does not evaluate (#1252): meshing it neither
//! panics nor gives non-finite points.

use solidcore_record::brep::{self as b, Curve, Curve2, Surface};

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
            pcurve: Curve2::Spline { knots: vec![0.0, 0.0, 1.0, 1.0], points: vec![uv[k], uv[(k + 1) % 3]] },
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
