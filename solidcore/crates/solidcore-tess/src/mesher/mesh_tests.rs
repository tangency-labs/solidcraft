//! The mesh path ([`crate::mesh()`]): every face by constrained Delaunay with lattice seeds and
//! shaping by its triangles in 3D, closed, sized by the spec and the caller's size function, the
//! same plan for any number of threads.

use std::collections::BTreeMap;

use solidcore::eval::plan::{EvalCurve, EvalSurface};
use solidcore_ops::boolean::boolean;
use solidcore_ops::{BooleanOp, make_box, make_cylinder, make_sphere, make_torus};
use solidcore_record::Vec3 as P;
use solidcore_record::brep;

use crate::{CurvedFaces, FaceModes, Mesh, MeshSpec, PlanStats, PlanarFaces, TessError, TessPlan, WeldedMesh};

use solidcore::Vec3;

use crate::vec::VecExt as _;

use super::{Lenient, Line, Planar, Planned, PoleCap, Purpose, Shape, Sides, SplitSide, cap_fan, cap_ring, edges, on_edges, plan_face, poles, ring_off_boundary, seam, size, uv};
use solidcore::math::det;

fn record(body: &solidcore_ops::Body) -> brep::Brep {
    body.to_record().expect("the body's record").0
}

/// tangency-labs/solidcraft#14915: a plate 60 x 60 x 10 with a ball of radius 20 sunk 0.1 mm into
/// its top (centre at z = 19.9), joined: the two meet at under 6 degrees round a circle of radius
/// 1.9975 on the plate's top face. Its box diagonal: 98.44.
fn sunk_ball() -> (brep::Brep, f64) {
    let plate = make_box([-30.0, -30.0, -10.0], [60.0, 60.0, 10.0]).expect("plate");
    let ball = make_sphere([0.0, 0.0, 19.9], 20.0).expect("ball");
    let joined = boolean(plate, ball, BooleanOp::Union).expect("join").expect("a body");
    (record(&joined), (2.0 * det::powi(60f64, 2) + det::powi(49.9f64, 2)).sqrt())
}

fn sub(a: P, b: P) -> [f64; 3] {
    [a.x - b.x, a.y - b.y, a.z - b.z]
}
fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}
fn length(a: [f64; 3]) -> f64 {
    dot(a, a).sqrt()
}

/// The smallest of a triangle's three angles in 3D (degrees).
fn smallest_angle([a, b, c]: [P; 3]) -> f64 {
    let at = |o: P, x: P, y: P| {
        let (u, v) = (sub(x, o), sub(y, o));
        det::atan2(length(cross(u, v)), dot(u, v)).to_degrees()
    };
    at(a, b, c).min(at(b, c, a)).min(at(c, a, b))
}

/// Triangle `t`'s corners.
fn corners(m: &Mesh, t: &[u32; 3]) -> [P; 3] {
    t.map(|i| m.positions[i as usize])
}

/// The smallest angle of face `face`'s triangles (degrees), and how many it has.
fn worst_of(m: &Mesh, face: u32) -> (f64, usize) {
    let tris: Vec<&[u32; 3]> = m.triangles.iter().zip(&m.tri_face).filter(|(_, f)| **f == face).map(|(t, _)| t).collect();
    (tris.iter().map(|t| smallest_angle(corners(m, t))).fold(180.0, f64::min), tris.len())
}

/// The smallest angle of any triangle (degrees), its face and its corners.
fn worst_anywhere(m: &Mesh) -> (f64, u32, [P; 3]) {
    m.triangles
        .iter()
        .zip(&m.tri_face)
        .map(|(t, f)| (smallest_angle(corners(m, t)), *f, corners(m, t)))
        .fold((180.0, u32::MAX, [P::ZERO; 3]), |w, x| if x.0 < w.0 { x } else { w })
}

/// A body on the mesh path at a side of 2 mm and a chord of 0.01 mm: every triangle keeps 20
/// degrees in 3D, nothing folds and it is closed.
fn shaped_in_3d(b: &brep::Brep, size: f64, what: &str) -> PlanStats {
    let spec = MeshSpec { chord: 0.01, size: Some(2.0), min_angle: 25.0 };
    let (plan, stats) = meshed(b, &spec, size, None);
    let (m, refused) = plan.evaluate();
    assert!(refused.is_empty(), "{what}: {refused:?}");
    let (worst, face, at) = worst_anywhere(&m);
    eprintln!("{what} on the mesh path: smallest angle {worst} degrees (face {face}, corners {at:?}) over {} triangles", m.triangles.len());
    assert!(worst >= 20.0, "{what}: smallest angle {worst} degrees, on face {face}, corners {at:?}; unshaped: {:?}", stats.unshaped);
    assert_nothing_folds(&m, what);
    let (w, refused) = plan.welded().unwrap();
    assert!(refused.is_empty(), "{what}: {refused:?}");
    assert_closed(&w, what);
    stats
}

/// A sphere of radius 10, its poles included: 20 degrees in 3D (FieldCraft's trial at
/// e728f90e: 1.10 degrees at the pole, shaped in (u, v) scaled by the mean speeds; the display
/// 4.94).
#[test]
fn a_sphere_on_the_mesh_path_keeps_its_angle_at_its_poles() {
    let b = record(&make_sphere([0.0; 3], 10.0).expect("sphere"));
    let stats = shaped_in_3d(&b, 20.0 * 3f64.sqrt(), "sphere");
    // Each pole is its cap's fan: nothing left short there.
    assert!(stats.unshaped.is_empty(), "{:?}", stats.unshaped);
}

/// The mesh of a body whose curved faces are parts of balls round `centre`, at chord `tol`: how
/// many triangles. Closed, nothing folded, every curved face's facets at 25 degrees or more in 3D
/// and nowhere farther off their ball than the chord: the farthest point of a flat facet inside a ball is the one nearest
/// the centre, measured in closed form.
fn balls_within_their_chord(b: &brep::Brep, centre: [f64; 3], size: f64, tol: f64, what: &str) -> usize {
    let (plan, stats) = meshed(b, &MeshSpec::chord(tol), size, None);
    assert!(stats.unmeshed.is_empty(), "{what}: {:?}", stats.unmeshed);
    let (m, refused) = plan.evaluate();
    assert!(refused.is_empty(), "{what}: {refused:?}");
    assert_nothing_folds(&m, what);
    let (w, refused) = plan.welded().unwrap();
    assert!(refused.is_empty(), "{what}: {refused:?}");
    assert_closed(&w, what);
    let (mut count, mut under, mut deepest) = (0, 0, 0.0f64);
    for (t, f) in m.triangles.iter().zip(&m.tri_face) {
        if matches!(plan.surfaces[*f as usize], EvalSurface::Plane { .. }) {
            continue;
        }
        count += 1;
        let ps = corners(&m, t);
        under += usize::from(smallest_angle(ps) < 25.0 - 1e-6);
        let [a, b, c] = ps.map(|p| [p.x - centre[0], p.y - centre[1], p.z - centre[2]]);
        let radius = length(a);
        // The facet's point nearest the centre: the foot of the perpendicular where that is inside
        // the facet, else on one of its sides.
        let n = cross([b[0] - a[0], b[1] - a[1], b[2] - a[2]], [c[0] - a[0], c[1] - a[1], c[2] - a[2]]);
        let foot = n.map(|x| x * dot(n, a) / dot(n, n));
        let inside = [(a, b), (b, c), (c, a)].iter().all(|(p, q)| {
            dot(cross([q[0] - p[0], q[1] - p[1], q[2] - p[2]], [foot[0] - p[0], foot[1] - p[1], foot[2] - p[2]]), n) >= 0.0
        });
        let nearest = if inside {
            length(foot)
        } else {
            [(a, b), (b, c), (c, a)]
                .iter()
                .map(|(p, q)| {
                    let d = [q[0] - p[0], q[1] - p[1], q[2] - p[2]];
                    let t = (-dot(*p, d) / dot(d, d)).clamp(0.0, 1.0);
                    length([p[0] + d[0] * t, p[1] + d[1] * t, p[2] + d[2] * t])
                })
                .fold(f64::INFINITY, f64::min)
        };
        deepest = deepest.max(radius - nearest);
    }
    eprintln!("{what}: {count} curved triangles, {under} under 25 degrees, {} of the chord deep, unshaped {:?}", deepest / tol, stats.unshaped);
    assert!(under == 0, "{what}: {under} of {count} facets under 25 degrees; unshaped {:?}", stats.unshaped);
    assert!(deepest <= tol * (1.0 + 1e-6), "{what}: a facet {deepest} off a chord of {tol}");
    count
}

/// A whole ball takes about as many triangles as its chord needs (it took four times as many, and
/// its face was planned a dozen times over): equilateral ones whose middles sag the chord are
/// `sqrt(6 r tol)` a side, 4 pi r² / (sqrt(3) / 4 · 6 r tol) of them.
#[test]
fn a_ball_takes_the_triangles_its_chord_needs() {
    for (r, at) in [(12.5, [0.0; 3]), (0.4, [3.0, -2.0, 7.0]), (900.0, [-5e3, 20.0, 1e3])] {
        let b = record(&make_sphere(at, r).expect("sphere"));
        let size = 2.0 * r * 3f64.sqrt();
        for q in [1e-3, 2e-4, 5e-5] {
            let tol = size * q;
            let count = balls_within_their_chord(&b, at, size, tol, &format!("a ball of {r} at {q:e}"));
            let least = 16.0 * std::f64::consts::PI * r / (6.0 * 3f64.sqrt() * tol);
            assert!((count as f64) < 1.7 * least, "{count} triangles where {least} would do");
        }
    }
}

/// A ball inside a ball, balls cut by planes (through the poles, across them, clear of them, a
/// corner of one) and a plate with a ball's dimple: the faces' boundaries are not all seams.
#[test]
fn parts_of_a_ball_keep_their_chord_and_angle() {
    let ball = |r: f64| make_sphere([0.0; 3], r).expect("ball");
    let cut = |r: f64, from: [f64; 3], by: [f64; 3], op: BooleanOp| {
        record(&boolean(ball(r), make_box(from, by).expect("box"), op).expect("cut").expect("a body"))
    };
    let hollow = record(&boolean(ball(12.5), ball(10.0), BooleanOp::Subtract).expect("cut").expect("a body"));
    let parts = [
        ("a hollow ball", hollow),
        ("half a ball through its poles", cut(12.5, [0.0, -20.0, -20.0], [20.0, 40.0, 40.0], BooleanOp::Intersect)),
        ("half a ball across its poles", cut(12.5, [-20.0, -20.0, 0.0], [40.0, 40.0, 20.0], BooleanOp::Intersect)),
        ("an eighth of a ball", cut(12.5, [0.0; 3], [20.0; 3], BooleanOp::Intersect)),
        ("a ball less a corner", cut(12.5, [1.0, 2.0, 3.0], [20.0; 3], BooleanOp::Subtract)),
        ("a slice of a ball", cut(12.5, [-20.0, -20.0, 3.0], [40.0, 40.0, 2.0], BooleanOp::Intersect)),
        ("a thin slice of a ball", cut(12.5, [-20.0, 4.0, -20.0], [40.0, 0.05, 40.0], BooleanOp::Intersect)),
        ("a dimple", {
            let plate = make_box([-20.0, -20.0, 11.0], [40.0, 40.0, 5.0]).expect("plate");
            record(&boolean(plate, ball(12.5), BooleanOp::Subtract).expect("cut").expect("a body"))
        }),
    ];
    for (what, b) in &parts {
        for q in [2e-4, 5e-5] {
            let _ = balls_within_their_chord(b, [0.0; 3], 43.3, 43.3 * q, &format!("{what} at {q:e}"));
        }
    }
}

/// A quarter by a quarter turn of a ball of 12.5 as a rational spline of degree 2 by 2, cut into
/// `n` by `n` pieces that change nothing, with control point `at` then moved `bump` away from the
/// centre: a ball but for three by three of its pieces.
fn bumped_ball(n: u32, at: usize, bump: f64) -> EvalSurface {
    let q = std::f64::consts::FRAC_1_SQRT_2;
    // The arc from -45 to 45 degrees: homogeneous (cos, sin, weight).
    let arc = [[q, -q, 1.0], [1.0, 0.0, q], [q, q, 1.0]];
    let cut = |k: u32| f64::from(k) / f64::from(n);
    // The control points of the arc on the knots 0 0 0 1/n .. 1 1 1, by its blossom.
    let fine: Vec<[f64; 3]> = (0..n + 2)
        .map(|i| {
            let (s, t) = (cut(i.saturating_sub(1)), cut(i.min(n)));
            std::array::from_fn(|c| (1.0 - s) * (1.0 - t) * arc[0][c] + ((1.0 - s) * t + s * (1.0 - t)) * arc[1][c] + s * t * arc[2][c])
        })
        .collect();
    let mut ctrl = Vec::new();
    for (j, [cj, sj, wj]) in fine.iter().enumerate() {
        for (i, [ci, si, wi]) in fine.iter().enumerate() {
            let w = wi * wj;
            let p = [ci * cj / w, si * cj / w, sj * wi / w].map(|x| 12.5 * x);
            let out = if (i, j) == (at, at) { 1.0 + bump / length(p) } else { 1.0 };
            ctrl.push([p[0] * out * w, p[1] * out * w, p[2] * out * w, w]);
        }
    }
    let mut knots = vec![0.0; 2];
    knots.extend((0..=n).map(cut));
    knots.extend([1.0; 2]);
    let count = fine.len();
    EvalSurface::nurbs([2, 2], [knots.clone(), knots], [count, count], ctrl)
}

/// The triangles of the part of `s` in the box `from` to `to` of its parameters, at chord `tol`: how
/// many, each one's middle within the chord of the surface by `off`: how far a point lies off it, given
/// the surface's own point at the middle of the triangle's parameters.
fn patch_within_its_chord(s: &EvalSurface, from: [f64; 2], to: [f64; 2], tol: f64, off: impl Fn(Vec3, Vec3) -> f64, what: &str) -> usize {
    let point = |q: [f64; 2]| s.derivs(q[0], q[1]).map(crate::vec::k3).expect("evaluates").0;
    let corner = [from, [to[0], from[1]], to, [from[0], to[1]]];
    let nodes: Vec<[f64; 2]> = (0..4)
        .flat_map(|k| {
            let (a, b) = (corner[k], corner[(k + 1) % 4]);
            (0..60).map(|i| f64::from(i) / 60.0).map(move |t| [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t])
        })
        .collect();
    let border = seam::Loop { pts: nodes.iter().map(|q| point(*q)).collect(), uv: nodes };
    let face = poles::Face::new(s.clone(), 0.0);
    let rules = size::Rules::new(tol, 25.0, None);
    let (h, speed) = size::face_size(s, &uv::domain(s), &rules);
    let shape = Shape { min_angle: 25.0, side: None, size_at: None, sides: Sides::Kept, planar: Planar::Shaped, curved: CurvedFaces::Shaped, inside: &[] };
    let mut stats = PlanStats::default();
    let plan = plan_face(0, "spline", &face, std::slice::from_ref(&border), &[], &rules, (h, speed), 1e-6, &mut stats, Lenient::No, Purpose::Mesh(shape));
    let Ok(Planned::Face(fp)) = plan else { panic!("{what}: no face") };
    let mut worst = 0.0f64;
    for t in &fp.triangles {
        let q = t.map(|i| fp.uv[i as usize]);
        let middle = [(q[0][0] + q[1][0] + q[2][0]) / 3.0, (q[0][1] + q[1][1] + q[2][1]) / 3.0];
        worst = worst.max(off((point(q[0]) + point(q[1]) + point(q[2])) * (1.0 / 3.0), point(middle)));
    }
    assert!(worst <= tol * (1.0 + 1e-6), "{what}: a triangle's middle {worst} off the surface");
    fp.triangles.len()
}

/// A ball but for a small bump is no ball, wherever the bump is: its triangles are measured from
/// the surface itself, bump and all. (Told by 25 samples of the whole face, a bump between them was
/// missed and its triangles, never near the ball, were split to the bound of points: 390,000.)
#[test]
fn a_ball_with_a_bump_between_the_samples_is_no_ball() {
    let (whole, tol) = ([(0.0, 1.0); 2], 0.005);
    let clean = bumped_ball(40, 0, 0.0);
    let p = clean.derivs(0.31, 0.77).map(crate::vec::k3).expect("evaluates").0;
    assert!((p.len() - 12.5).abs() < 1e-12, "the pieces change nothing: {}", p.len());
    assert!(super::ball_seeds::ball(&clean, whole, tol).is_some(), "a ball in pieces is a ball");
    for at in 0..42 {
        for bump in [1.0, -1.0, 1e-3] {
            assert!(super::ball_seeds::ball(&bumped_ball(40, at, bump), whole, tol).is_none(), "a bump of {bump} at point {at}");
        }
    }
    let bumped = bumped_ball(40, 17, 1.0);
    // Clear of the bump, a trimmed part of the same surface is a ball still.
    assert!(super::ball_seeds::ball(&bumped, [(0.6, 0.9), (0.55, 0.95)], tol).is_some());
    let count = patch_within_its_chord(&bumped, [0.0; 2], [1.0; 2], tol, |p, at| p.dist(at), "a bump");
    assert!(count < 20_000, "{count} triangles");
}

/// Half a ball of 12.5 that runs into a straight wall as one turned surface is no ball, however
/// low the wall and wherever its knots put it. (A wall of 1 mm lay past the last of 25 samples: 526,156
/// triangles, where the surface needs 21,400.)
#[test]
fn a_dome_that_runs_into_a_wall_is_no_ball() {
    let q = std::f64::consts::FRAC_1_SQRT_2;
    let tol = 0.005;
    // The profile in the xz plane: a quarter arc from the pole, then the wall down.
    let dome = |wall: f64, last: f64, swap: bool| {
        let ctrl = vec![
            [0.0, 0.0, 12.5, 1.0],
            [12.5 * q, 0.0, 12.5 * q, q],
            [12.5, 0.0, 0.0, 1.0],
            [12.5, 0.0, -0.5 * wall, 1.0],
            [12.5, 0.0, -wall, 1.0],
        ];
        EvalSurface::Revolved {
            profile: EvalCurve { degree: 2, knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0 + last, 1.0 + last, 1.0 + last], ctrl },
            origin: Vec3::ZERO.into(),
            axis: Vec3::Z.into(),
            transform: [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]],
            swap,
        }
    };
    let turn = (0.0, std::f64::consts::TAU);
    for swap in [false, true] {
        let over = |to: f64| if swap { [turn, (0.0, to)] } else { [(0.0, to), turn] };
        for (wall, last) in [(1.0, 0.08), (1.0, 1e-3), (0.01, 1e-4), (30.0, 1e-6)] {
            let s = dome(wall, last, swap);
            assert!(super::ball_seeds::ball(&s, over(1.0 + last), tol).is_none(), "a wall of {wall} over {last}");
            assert!(super::ball_seeds::ball(&s, over(1.0), tol).is_some(), "the dome above it is a ball");
        }
    }
    // The exact distance: from the ball above the wall's top, from the cylinder below it. (Where the profile's
    // speed jumps, at the wall's top, the middle of the parameters is not the nearest point.)
    let off = |p: Vec3, _: Vec3| (if p.z >= 0.0 { p.len() } else { (p.x * p.x + p.y * p.y).sqrt() } - 12.5).abs();
    let count = patch_within_its_chord(&dome(1.0, 0.08, false), [0.2, 0.0], [1.08, 2.0], tol, off, "a dome and its wall");
    assert!(count < 20_000, "{count} triangles");
}

/// A torus 20 / 5: its speed round the tube varies by 3 / 5 to 5 / 3 of the mean between its
/// inside and outside (FieldCraft's trial at e728f90e: a bent tube at 0.06 degrees; the display
/// 9.54).
#[test]
fn a_torus_on_the_mesh_path_keeps_its_angle() {
    let b = record(&make_torus([0.0; 3], 20.0, 5.0).expect("torus"));
    let _ = shaped_in_3d(&b, (det::powi(50f64, 2) * 2.0 + det::powi(10f64, 2)).sqrt(), "torus");
}

/// A box with its top edges rounded: the fillets are strips a few sides wide, curved across
/// (FieldCraft's trial at e728f90e: 0.08 degrees on a blend).
#[test]
fn rounded_edges_on_the_mesh_path_keep_their_angle() {
    let name = "box_with_filleted_top";
    let _ = shaped_in_3d(&crate::fixtures::fixture(name), crate::fixtures::size_of(name), name);
}

/// Shaping at the edge budget can keep a complete mesh with poor angles.
/// Required trim crossings must still be resolved. Either refusal keeps both
/// incident faces on the same unchanged boundary.
#[test]
fn an_edge_at_the_node_budget_keeps_its_existing_boundary() {
    let b = record(&make_box([0.0; 3], [10.0; 3]).expect("box"));
    let edge = b.edges.iter().position(|e| matches!(e.curve, brep::Curve::Line { .. })).unwrap();
    let mut nodes = edges::sample_edge(&b, edge, &size::Rules::new(0.01, 20.0, None), 100.0).unwrap();
    let [lo, hi] = b.edges[edge].interval;
    let ts: Vec<_> = (1..edges::MAX_EDGE_NODES).map(|i| lo + (hi - lo) * i as f64 / edges::MAX_EDGE_NODES as f64).collect();
    let (last, fill) = ts.split_last().unwrap();
    assert!(edges::insert_at(&b, edge, &mut nodes, fill).unwrap());
    let before = nodes.params.clone();
    assert_eq!(before.len(), edges::MAX_EDGE_NODES);
    assert!(edges::insert_at(&b, edge, &mut nodes, fill).unwrap(), "existing parameters cost no nodes");
    assert!(!edges::insert_at(&b, edge, &mut nodes, &[*last]).unwrap());
    assert_eq!(nodes.params, before);
    assert!(edges::insert_crossings(&b, edge, &mut nodes, &[*last]).is_err());
    assert_eq!(nodes.params, before);
}

/// Two faces of one edge split the same side in a round: each gives its fraction in its own
/// metric, apart by their rounding, and the edge takes one node, not two a rounding apart (the
/// plate's top face had a triangle of 1.3e-13 degrees at 5c1a53ef7c).
#[test]
fn two_faces_splitting_one_side_put_one_node_on_its_edge() {
    let b = record(&make_box([0.0; 3], [20.0, 10.0, 5.0]).expect("box"));
    let rules = size::Rules::new(0.01, 22.9, None);
    let mut nodes: Vec<edges::Nodes> = (0..b.edges.len()).map(|e| edges::sample_edge(&b, e, &rules, 100.0).expect("nodes")).collect();
    let ei = (0..b.edges.len()).find(|&e| matches!(b.edges[e].curve, brep::Curve::Line { .. })).expect("a line");
    assert_eq!(nodes[ei].points.len(), 2, "one segment");
    let (p0, p1) = (nodes[ei].points[0], nodes[ei].points[1]);
    let faces: Vec<usize> = b.edges[ei].uses.iter().map(|u| u.face as usize).collect();
    let [f, g] = faces.as_slice() else { panic!("two faces: {faces:?}") };
    let mut ts = on_edges(&b.faces[*f], &nodes, &[SplitSide { from: p0, to: p1, at: vec![0.5] }]);
    ts.extend(on_edges(&b.faces[*g], &nodes, &[SplitSide { from: p1, to: p0, at: vec![0.5 + 1e-13] }]));
    assert!(ts.len() == 2 && ts.iter().all(|(e, _)| *e == ei), "{ts:?}");
    let params: Vec<f64> = ts.iter().map(|(_, t)| *t).collect();
    assert!(params[0] != params[1], "apart by rounding: {params:?}");
    edges::insert_at(&b, ei, &mut nodes[ei], &params).expect("inserted");
    assert_eq!(nodes[ei].points.len(), 3, "one node: {:?}", nodes[ei].params);
}

/// The kernel rig's `surfaces/cov-ruled-cylinder-rim-tangent-to-the-top-is-a-flat-ring`, its
/// body `Brim` as SolidCraft exports it (frozen in `tests/data`): one plane face in z = 10, the
/// annulus of radii 10 and 15 round (0, 0, 10), bounded by one loop that runs round the inner
/// circle, out along a line to the outer one, round it and back along the line (a slit). The
/// loop passes the inner circle's vertex twice; the triangulation has one node there, the
/// loop's first, while the shaping kept the boundary's sides by their places in the loop, so it
/// did not keep the slit's side at that vertex and flipped it away: "triangulation does not
/// follow the boundary". Meshed at SolidCraft's export spec (a chord of 1/5000 of the size, the
/// vertices' box diagonal and its edges' quarter points, as SolidCraft's `Body::size`): nothing
/// folds, no triangle side has more than two, every side of the slit has two (one either side)
/// and they add up to its length, every side with one lies on one of the two circles, and the
/// triangles' area is exactly what the boundary's polygons bound (the annulus less the segments
/// the outer circle's chords cut off, plus those the inner circle's chords cut off the hole), to
/// rounding: nothing is missing, nothing overlaps.
#[test]
fn a_ring_bounded_by_a_slit_loop_follows_its_boundary_on_the_mesh_path() {
    let b = crate::fixtures::fixture("rig_ruled_cylinder_rim_flat_ring");
    // SolidCraft's size of the body (`Body::size`): the box diagonal of its vertices and of each
    // edge's points at a quarter, a half and three quarters of its interval.
    let (mut lo, mut hi) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
    let mut add = |p: [f64; 3]| {
        for k in 0..3 {
            lo[k] = lo[k].min(p[k]);
            hi[k] = hi[k].max(p[k]);
        }
    };
    for v in &b.vertices {
        add(v.point);
    }
    for e in &b.edges {
        let curve = solidcore_convert::curve(e.parameters()).expect("the edge's curve");
        let c = solidcore::eval::CurveEval::new(&curve).expect("evaluates");
        let [t0, t1] = e.interval;
        for i in 1..4 {
            let p = c.point(t0 + (t1 - t0) * f64::from(i) / 4.0).expect("on the curve");
            add([p.x, p.y, p.z]);
        }
    }
    let size = length(sub(P::new(hi[0], hi[1], hi[2]), P::new(lo[0], lo[1], lo[2])));
    let chord = crate::MeshTolerance::export_of(size).chord;
    let (plan, _) = meshed(&b, &MeshSpec::chord(chord), size, None);
    let (m, refused) = plan.evaluate();
    assert!(refused.is_empty(), "{refused:?}");
    assert_nothing_folds(&m, "flat ring");
    let centre = P::new(0.0, 0.0, 10.0);
    let mut sides: BTreeMap<(u32, u32), u32> = BTreeMap::new();
    let mut area = 0.0;
    for t in &m.triangles {
        let [a, b, c] = corners(&m, t);
        area += 0.5 * length(cross(sub(b, a), sub(c, a)));
        for k in 0..3 {
            let (i, j) = (t[k], t[(k + 1) % 3]);
            *sides.entry((i.min(j), i.max(j))).or_default() += 1;
        }
    }
    let radius = |i: u32| length(sub(m.positions[i as usize], centre));
    let circle = |i: u32| [10.0, 15.0].into_iter().find(|r| (radius(i) - r).abs() <= 1e-9 * 15.0);
    // The slit: the line from the inner circle's vertex out to the outer one's.
    let point = |v: usize| P::new(b.vertices[v].point[0], b.vertices[v].point[1], b.vertices[v].point[2]);
    let (s0, s1) = (point(0), point(1));
    let along = sub(s1, s0);
    let on_slit = |i: u32| {
        let d = sub(m.positions[i as usize], s0);
        let f = dot(d, along) / dot(along, along);
        (-1e-12..=1.0 + 1e-12).contains(&f) && length(cross(d, along)) / length(along) <= 1e-9 * 15.0
    };
    // The area the boundary's polygons bound, exactly: the annulus, less the segment each chord of
    // the outer circle cuts off it, plus the segment each chord of the inner circle cuts off the
    // hole (r² (θ − sin θ) / 2 for a chord c of a circle of radius r, θ = 2 asin(c / 2r)).
    let segment = |r: f64, c: f64| {
        let theta = 2.0 * det::asin((c / (2.0 * r)).min(1.0));
        0.5 * r * r * (theta - det::sin(theta))
    };
    let annulus = std::f64::consts::PI * (det::powi(15.0f64, 2) - det::powi(10.0f64, 2));
    let (mut bounded, mut slit) = (annulus, 0.0);
    for (&(i, j), &uses) in &sides {
        let c = length(sub(m.positions[i as usize], m.positions[j as usize]));
        assert!(uses <= 2, "side {i}-{j} has {uses} triangles");
        if on_slit(i) && on_slit(j) {
            // The slit is kept: each of its sides has a triangle either side.
            assert_eq!(uses, 2, "the slit's side {i}-{j} has {uses} triangles");
            slit += c;
        }
        if uses == 1 {
            match (circle(i), circle(j)) {
                (Some(r), Some(q)) if r == q && r > 12.5 => bounded -= segment(r, c),
                (Some(r), Some(q)) if r == q => bounded += segment(r, c),
                _ => panic!("side {i}-{j} is open off the circles: radii {} and {}", radius(i), radius(j)),
            }
        }
    }
    assert!((slit - along.iter().map(|x| x * x).sum::<f64>().sqrt()).abs() <= 1e-9 * 15.0, "the slit's sides add up to {slit}");
    assert!((area - bounded).abs() <= 1e-9 * annulus, "area {area}, the boundary's polygons bound {bounded}");
}

/// Every triangle's facet normal on the side of its corners' surface normals (nothing folded
/// over or reversed).
fn assert_nothing_folds(m: &Mesh, what: &str) {
    for (t, f) in m.triangles.iter().zip(&m.tri_face) {
        let [a, b, c] = corners(m, t);
        let facet = cross(sub(b, a), sub(c, a));
        let n = t.iter().map(|&i| m.normals[i as usize]).fold([0.0; 3], |s, n| [s[0] + n.x, s[1] + n.y, s[2] + n.z]);
        assert!(dot(facet, n) > 0.0, "{what}: triangle {t:?} of face {f} folds over: facet {facet:?}, surface {n:?}");
    }
}

/// Closed: every side of every triangle is a side of exactly one other, run the other way, and
/// no triangle has two corners on one vertex.
fn assert_closed(w: &WeldedMesh, what: &str) {
    // Per side (its vertices in order): its uses, and the uses one way less the other.
    let mut sides: BTreeMap<(u32, u32), (u32, i32)> = BTreeMap::new();
    for t in &w.triangles {
        assert!(t[0] != t[1] && t[1] != t[2] && t[2] != t[0], "{what}: triangle {t:?} has two corners on one vertex");
        for k in 0..3 {
            let (a, b) = (t[k], t[(k + 1) % 3]);
            let s = sides.entry((a.min(b), a.max(b))).or_default();
            s.0 += 1;
            s.1 += if a < b { 1 } else { -1 };
        }
    }
    let open: Vec<_> = sides.iter().filter(|(_, (uses, net))| *uses != 2 || *net != 0).collect();
    assert!(open.is_empty(), "{what}: {} of {} sides are not shared by two triangles run opposite ways: {:?}", open.len(), sides.len(), &open[..open.len().min(8)]);
}

fn meshed(b: &brep::Brep, spec: &MeshSpec, size: f64, size_at: Option<&(dyn Fn(P) -> f64 + Sync)>) -> (TessPlan, PlanStats) {
    match crate::mesh(b, spec, size, size_at) {
        Ok(done) => done,
        Err(e) => panic!("{e}"),
    }
}

/// The plate a ball is sunk into (#14915) on the mesh path: no needle on the plate's top face,
/// nothing folded anywhere, and closed. The display path on this body (`plan` at
/// `MeshTolerance::display_of(98.44)`, a chord of 0.098 mm) leaves needles on the top face round
/// the contact circle, the smallest 0.853 degrees, and facets folded over at that chord
/// (#14915): its flat face has no size, its boundary nodes alone and a Ruppert pass with as many
/// points as it has nodes. On the mesh path the top face has the spec's side, lattice seeds of
/// it, and shaping to 25 degrees, which grades from the circle's chords out to the side.
#[test]
fn a_plate_a_ball_sinks_into_has_no_needles_on_the_mesh_path() {
    let (b, size) = sunk_ball();
    let spec = MeshSpec::chord(crate::MeshTolerance::export_of(size).chord);
    let (plan, stats) = meshed(&b, &spec, size, None);
    let (m, refused) = plan.evaluate();
    assert!(refused.is_empty(), "{refused:?}");
    // The plate's top face: the one whose triangles lie in z = 0 out to the plate's corners.
    let mut top: Vec<u32> = m
        .triangles
        .iter()
        .zip(&m.tri_face)
        .filter(|(t, _)| corners(&m, t).iter().all(|p| p.z.abs() < 1e-9) && corners(&m, t).iter().any(|p| p.x.abs() > 29.9))
        .map(|(_, f)| *f)
        .collect();
    top.sort_unstable();
    top.dedup();
    let [top] = top.as_slice() else { panic!("one top face: {top:?}") };
    let (worst, count) = worst_of(&m, *top);
    assert!(worst >= 20.0, "the top face's smallest angle is {worst} degrees over {count} triangles; unshaped: {:?}", stats.unshaped);
    // The ball's face too, its pole included (FieldCraft's trial at e728f90e: 1.95 degrees at
    // the pole, shaped in (u, v) scaled by the mean speeds).
    let (worst, face, at) = worst_anywhere(&m);
    assert!(worst >= 20.0, "smallest angle {worst} degrees, on face {face}, corners {at:?}; unshaped: {:?}", stats.unshaped);
    // The ball's pole is its cap's fan: the ball's face is not left short.
    let ball: Vec<usize> = (0..plan.surfaces.len()).filter(|&f| !matches!(plan.surfaces[f], EvalSurface::Plane { .. })).collect();
    assert!(stats.unshaped.iter().all(|u| !ball.contains(&u.face)), "the ball's faces {ball:?}; unshaped: {:?}", stats.unshaped);
    assert_nothing_folds(&m, "sunk ball");
    let (w, refused) = plan.welded().unwrap();
    assert!(refused.is_empty(), "{refused:?}");
    assert_closed(&w, "sunk ball");
}

/// The kernel rig's `booleans/1984-rivet-with-flush-heads-a-hair-off-its-hole`, its body `Sheet`
/// as SolidCraft exports it (frozen in `tests/data`): two cylinders a hair apart and two planes.
/// On the plane face 5 two arcs leave a vertex tangentially. Their sampled chords cross nowhere
/// when the body is prepared, but the nodes the shaping's rounds put on the edges move chords,
/// and a new chord of one arc crossed a chord of the other: the face was refused ("boundary
/// crosses itself"). Meshed at SolidCraft's export spec (a chord of 1/5000 of its size), the
/// faces of the edges that took nodes are untangled again, and it meshes: nothing refused,
/// nothing folds, and the body's mesh is closed.
#[test]
fn chords_moved_by_the_shaping_rounds_are_untangled_on_the_mesh_path() {
    let b = crate::fixtures::fixture("rig_rivet_flush_heads_sheet");
    // SolidCraft's size of the body (`Body::size`): the box diagonal of its vertices and of each
    // edge's points at a quarter, a half and three quarters of its interval. It only picks the
    // spec SolidCraft exports at (and the size the mesher is given), so the face is meshed as
    // SolidCraft meshes it.
    let (mut lo, mut hi) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
    let mut add = |p: [f64; 3]| {
        for k in 0..3 {
            lo[k] = lo[k].min(p[k]);
            hi[k] = hi[k].max(p[k]);
        }
    };
    for v in &b.vertices {
        add(v.point);
    }
    for e in &b.edges {
        let curve = solidcore_convert::curve(e.parameters()).expect("the edge's curve");
        let c = solidcore::eval::CurveEval::new(&curve).expect("evaluates");
        let [t0, t1] = e.interval;
        for i in 1..4 {
            let p = c.point(t0 + (t1 - t0) * f64::from(i) / 4.0).expect("on the curve");
            add([p.x, p.y, p.z]);
        }
    }
    let size = length(sub(P::new(hi[0], hi[1], hi[2]), P::new(lo[0], lo[1], lo[2])));
    let spec = MeshSpec::chord(crate::MeshTolerance::export_of(size).chord);
    let (plan, _) = meshed(&b, &spec, size, None);
    let (m, refused) = plan.evaluate();
    assert!(refused.is_empty(), "{refused:?}");
    assert_nothing_folds(&m, "rivet sheet");
    let (w, refused) = plan.welded().unwrap();
    assert!(refused.is_empty(), "{refused:?}");
    assert_closed(&w, "rivet sheet");
}

/// A 20 x 10 x 5 box at a side of 2 mm: every triangle keeps 25 degrees (the faces' corners
/// are right angles, so Ruppert shaping reaches its angle everywhere), no side is longer than
/// 1.5 times the side asked (the refinement's own limit), and it is closed. The display path
/// meshes each of these faces as two triangles of its corners.
#[test]
fn a_box_on_the_mesh_path_keeps_its_angle_and_its_side() {
    let b = record(&make_box([0.0; 3], [20.0, 10.0, 5.0]).expect("box"));
    let size = (det::powi(20f64, 2) + det::powi(10f64, 2) + det::powi(5f64, 2)).sqrt();
    let spec = MeshSpec { chord: 0.01, size: Some(2.0), min_angle: 25.0 };
    let (plan, stats) = meshed(&b, &spec, size, None);
    assert!(stats.over_tolerance.is_empty(), "{:?}", stats.over_tolerance);
    assert_eq!((stats.planar, stats.structured, stats.delaunay), (6, 0, 0));
    let (m, refused) = plan.evaluate();
    assert!(refused.is_empty(), "{refused:?}");
    for t in &m.triangles {
        let c = corners(&m, t);
        let worst = smallest_angle(c);
        assert!(worst >= 25.0 - 1e-9, "triangle {c:?}: smallest angle {worst}");
        for k in 0..3 {
            let side = length(sub(c[k], c[(k + 1) % 3]));
            assert!(side <= 1.5 * 2.0 + 1e-9, "triangle {c:?}: a side of {side}");
        }
    }
    assert_nothing_folds(&m, "box");
    let (w, _) = plan.welded().unwrap();
    assert_closed(&w, "box");
}

/// The kernel rig's `booleans/4431-tapered-text-cut-over-block-edge`, its body `Body1` as
/// SolidCraft exports it (frozen in `tests/data`). Its face 330 is a spline sliver 1 mm long and
/// 7e-5 mm wide at its base, tapering to a side collapsed to one point (a pole, within its
/// vertices' tolerance of 2e-5 mm). Its top quarter is narrower than that reach, so the node of
/// its loop below the pole, 0.25 mm from it, is a pole too by the kernel's classifier: the pole
/// caps took only the pole's copies as a cap and refused the face ("a pole next to another pole
/// on its loop"). Meshed at SolidCraft's export spec (a chord of 1/5000 of its size), it meshes:
/// the run of pole nodes is one cap, every face has triangles, nothing folds, and the body's
/// mesh is closed.
#[test]
fn a_sliver_narrower_than_its_pole_reach_meshes_on_the_mesh_path() {
    let b = crate::fixtures::fixture("rig_tapered_text_cut_over_block_edge");
    // SolidCraft's size of the body (`Body::size`): the box diagonal of its vertices and of each
    // edge's points at a quarter, a half and three quarters of its interval.
    let (mut lo, mut hi) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
    let mut add = |p: [f64; 3]| {
        for k in 0..3 {
            lo[k] = lo[k].min(p[k]);
            hi[k] = hi[k].max(p[k]);
        }
    };
    for v in &b.vertices {
        add(v.point);
    }
    for e in &b.edges {
        let curve = solidcore_convert::curve(e.parameters()).expect("the edge's curve");
        let c = solidcore::eval::CurveEval::new(&curve).expect("evaluates");
        let [t0, t1] = e.interval;
        for i in 1..4 {
            let p = c.point(t0 + (t1 - t0) * f64::from(i) / 4.0).expect("on the curve");
            add([p.x, p.y, p.z]);
        }
    }
    let size = length(sub(P::new(hi[0], hi[1], hi[2]), P::new(lo[0], lo[1], lo[2])));
    let spec = MeshSpec::chord(crate::MeshTolerance::export_of(size).chord);
    let (plan, _) = meshed(&b, &spec, size, None);
    let (m, refused) = plan.evaluate();
    assert!(refused.is_empty(), "{refused:?}");
    let mut faces: Vec<u32> = m.tri_face.clone();
    faces.sort_unstable();
    faces.dedup();
    assert_eq!(faces.len(), b.faces.len(), "every face has triangles");
    assert_nothing_folds(&m, "sliver body");
    let (w, refused) = plan.welded().unwrap();
    assert!(refused.is_empty(), "{refused:?}");
    assert_closed(&w, "sliver body");
}

/// SolidCraft #258: a coarse mesh of a small cylinder has two copies of its seam in
/// parameter space, but each edge of the welded mesh still has exactly two triangles.
#[test]
fn a_small_cylinder_mesh_stays_closed_at_a_coarse_chord() {
    let body = record(&make_cylinder([0.0; 3], 0.25, 2.0).expect("cylinder"));
    for chord in [0.1, 0.5] {
        let (plan, _) = meshed(&body, &MeshSpec::chord(chord), 4.5f64.sqrt(), None);
        let (mesh, refused) = plan.welded().expect("welded cylinder");
        assert!(refused.is_empty(), "{refused:?}");
        assert!(!mesh.triangles.is_empty());
        assert_closed(&mesh, &format!("0.5 mm cylinder at chord {chord}"));
    }
}

/// A cylinder's wall, shaped by its triangles in 3D, keeps 20 degrees (FieldCraft's trial at
/// e728f90e: 0.08 degrees on a cylinder's side, shaped in (u, v) and then flipped toward the
/// surface's normals as the display is).
#[test]
fn a_cylinder_wall_on_the_mesh_path_is_shaped() {
    let b = record(&make_cylinder([0.0; 3], 10.0, 20.0).expect("cylinder"));
    let size = (det::powi(20f64, 2) * 2.0 + det::powi(20f64, 2)).sqrt();
    let spec = MeshSpec { chord: 0.01, size: Some(2.0), min_angle: 25.0 };
    let (plan, stats) = meshed(&b, &spec, size, None);
    let (m, refused) = plan.evaluate();
    assert!(refused.is_empty(), "{refused:?}");
    let wall: Vec<u32> = (0..b.faces.len() as u32).filter(|&f| !matches!(plan.surfaces[f as usize], EvalSurface::Plane { .. })).collect();
    let [wall] = wall.as_slice() else { panic!("one curved face: {wall:?}") };
    let (worst, count) = worst_of(&m, *wall);
    eprintln!("cylinder wall on the mesh path: smallest angle {worst} degrees over {count} triangles");
    assert!(worst >= 20.0, "the wall's smallest angle is {worst} degrees over {count} triangles; unshaped: {:?}", stats.unshaped);
    assert_nothing_folds(&m, "cylinder");
    let (w, _) = plan.welded().unwrap();
    assert_closed(&w, "cylinder");
}

/// A face keeps the points its shaping added when its boundary takes new nodes and it is meshed
/// again. Started from its lattice each time, it asked for other sides in every round, and its
/// neighbours with it: the 0.02 mm rims of this tube took 85,346 triangles, against 62,734
/// (tangency-labs/solidcraft#4726, a fine thread that was slow to export).
#[test]
fn a_thin_rim_keeps_its_points_from_round_to_round() {
    let (outer, inner) = (make_cylinder([0.0; 3], 10.0, 20.0).expect("outer"), make_cylinder([0.0, 0.0, -1.0], 9.98, 22.0).expect("inner"));
    let tube = record(&boolean(outer, inner, BooleanOp::Subtract).expect("cut").expect("a tube"));
    // The app's standard quality on this body: a chord of 2e-4 of its size.
    let size = (2.0 * det::powi(20f64, 2) + det::powi(20f64, 2)).sqrt();
    let (plan, _) = meshed(&tube, &MeshSpec::chord(2e-4 * size), size, None);
    let (m, refused) = plan.evaluate();
    assert!(refused.is_empty(), "{refused:?}");
    let worst = m.triangles.iter().map(|t| smallest_angle(corners(&m, t))).fold(f64::INFINITY, f64::min);
    assert!(worst >= 24.9, "smallest angle {worst} degrees");
    assert!(m.triangles.len() < 70_000, "{} triangles", m.triangles.len());
    assert_closed(&plan.welded().expect("welded").0, "tube");
}

/// The axial span is shorter than the imported vertex tolerance. Both circular
/// rims are real boundaries and the cylinder has finite volume.
#[test]
fn a_short_cylinder_keeps_both_rims_when_its_vertices_have_a_larger_tolerance() {
    let height = 0.00044;
    let mut body = record(&make_cylinder([0.0; 3], 0.65, height).expect("cylinder"));
    for vertex in &mut body.vertices {
        vertex.tolerance = 0.0018;
    }
    let wall = body.faces.iter().position(|f| matches!(f.surface, brep::Surface::Cylinder { .. })).expect("cylinder wall");
    let middle = body.faces[wall].domain.map(|[lo, hi]| lo.midpoint(hi));
    let prepared = super::prepare(&body, 0.01, None, None, Purpose::Display, &[]).expect("cylinder boundaries");
    // The cylinder's NURBS runs from one rim to the other along v, even within the boundary's pole tolerance.
    assert!(!prepared.evals[wall].pole(middle, 1, prepared.boundaries[wall].reach), "the axial generator has two distinct ends");
    let (plan, _) = meshed(&body, &MeshSpec::chord(0.01), 2.0, None);
    let (mesh, refused) = plan.welded().expect("welded cylinder");
    assert!(refused.is_empty(), "{refused:?}");
    assert!(!mesh.triangles.is_empty(), "a solid cylinder needs triangles");
    let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
    for &i in mesh.triangles.iter().flatten() {
        let z = mesh.positions[i as usize].z;
        lo = lo.min(z);
        hi = hi.max(z);
    }
    assert!(lo.abs() < height * 1e-9 && (hi - height).abs() < height * 1e-9, "triangle heights {lo}..{hi}, expected 0..{height}");
    assert_closed(&mesh, "short cylinder");
}

/// The kernel rig's `booleans/2928-join-cap-touching-lips-with-offset-walls`, its body `Base` as
/// SolidCraft exports it (frozen in `tests/data`): two half-annulus lips joined onto a stadium
/// ring with their cylinder walls 0.0001 mm off the base's, which leaves a crescent of the base's
/// top face 0.0001 mm wide between two arcs. Every triangle of that crescent is a sliver of its
/// boundary nodes, too sharp, and its circumcentre encroaches on the arcs' sides; the shaping
/// halved those sides round after round, and the walls' with them, toward the crescent's width,
/// until edge 20 passed 20000 nodes and its faces were refused. Meshed at SolidCraft's export
/// spec (a chord of 1/5000 of its size), a triangle of boundary nodes narrower than the chord is
/// left as it is: the body meshes, nothing folds, the mesh is closed, every face short of its
/// shape is named for a sharp corner or a few degrees, and no edge is near the node bound.
#[test]
fn a_sliver_narrower_than_the_chord_is_not_split_without_end_on_the_mesh_path() {
    let b = crate::fixtures::fixture("rig_join_cap_touching_lips_base");
    // SolidCraft's size of the body (`Body::size`): the box diagonal of its vertices and of each
    // edge's points at a quarter, a half and three quarters of its interval. It only picks the
    // spec SolidCraft exports at (and the size the mesher is given), so the body is meshed as
    // SolidCraft meshes it.
    let (mut lo, mut hi) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
    let mut add = |p: [f64; 3]| {
        for k in 0..3 {
            lo[k] = lo[k].min(p[k]);
            hi[k] = hi[k].max(p[k]);
        }
    };
    for v in &b.vertices {
        add(v.point);
    }
    for e in &b.edges {
        let curve = solidcore_convert::curve(e.parameters()).expect("the edge's curve");
        let c = solidcore::eval::CurveEval::new(&curve).expect("evaluates");
        let [t0, t1] = e.interval;
        for i in 1..4 {
            let p = c.point(t0 + (t1 - t0) * f64::from(i) / 4.0).expect("on the curve");
            add([p.x, p.y, p.z]);
        }
    }
    let size = length(sub(P::new(hi[0], hi[1], hi[2]), P::new(lo[0], lo[1], lo[2])));
    let spec = MeshSpec::chord(crate::MeshTolerance::export_of(size).chord);
    let (plan, stats) = meshed(&b, &spec, size, None);
    let (m, refused) = plan.evaluate();
    assert!(refused.is_empty(), "{refused:?}");
    assert_nothing_folds(&m, "lips on a base");
    let (w, refused) = plan.welded().unwrap();
    assert!(refused.is_empty(), "{refused:?}");
    assert_closed(&w, "lips on a base");
    // The faces named short of their shape, as measured: the crescent's faces 9, 10 and 16 for
    // corners sharper than the spec, and four faces with one triangle each short of it: 6 and 8
    // (22.48 degrees) for the shaping's rounds, 11 and 17, the lips' end walls (1 x 18 mm, a side
    // 0.0001 mm long at a corner), at 17.05. While every round started from the lattice, faces 5
    // and 7 were named instead (25.05), with 25318 triangles in all and 553 under 24.9 degrees:
    // 24016 and 518 now.
    let named: Vec<usize> = stats.unshaped.iter().map(|u| u.face).collect();
    assert_eq!(named, [6, 8, 9, 10, 11, 16, 17], "{:?}", stats.unshaped);
    for u in &stats.unshaped {
        let corner = u.limits.contains(&crate::ShapeLimit::Corner);
        assert_eq!(corner, [9, 10, 16].contains(&u.face), "{u:?}");
        assert!(corner || u.smallest_angle > 17.05, "{u:?}");
    }
    let most = plan.edges.iter().map(Vec::len).max().unwrap_or(0);
    assert!(most < edges::MAX_EDGE_NODES / 10, "an edge has {most} nodes");
}

/// A face its edges stand off by more than the chord but within their tolerance, as a STEP
/// import's often do (a thread's flank 0.012 mm off its helix, the edge's tolerance 0.034): a box
/// 20 x 10 x 5 whose top face's plane is lifted 0.02 mm off its four edges, their tolerance 0.04.
/// Each boundary node keeps its edge's point, so every triangle along the edge stood off the
/// plane by about two thirds of the gap however small it got, more than the chord of 0.0015, and
/// the shaping halved its sides round after round until its edges neared the node bound. Sag is
/// measured from the corners' points on the surface, which a gap no split narrows leaves out: the
/// lifted top is a plane like the flat one, so its edges get exactly the flat box's nodes.
#[test]
fn edges_off_their_face_within_tolerance_are_not_split_without_end_on_the_mesh_path() {
    let gap = 0.02;
    let flat = record(&make_box([0.0; 3], [20.0, 10.0, 5.0]).expect("box"));
    let mut lifted = flat.clone();
    for e in &mut lifted.edges {
        e.tolerance = e.tolerance.max(2.0 * gap);
    }
    for v in &mut lifted.vertices {
        v.tolerance = v.tolerance.max(2.0 * gap);
    }
    let top = lifted
        .faces
        .iter()
        .position(|f| match f.surface {
            brep::Surface::Plane { origin, u_axis, v_axis } => (origin[2] - 5.0).abs() < 1e-9 && u_axis[2] == 0.0 && v_axis[2] == 0.0,
            brep::Surface::PlaneThrough { origin, u_point, v_point } => [origin, u_point, v_point].iter().all(|p| (p[2] - 5.0).abs() < 1e-9),
            _ => false,
        })
        .expect("the top face");
    match &mut lifted.faces[top].surface {
        brep::Surface::Plane { origin, .. } => origin[2] += gap,
        brep::Surface::PlaneThrough { origin, u_point, v_point } => {
            for p in [origin, u_point, v_point] {
                p[2] += gap;
            }
        }
        _ => unreachable!("the top face is a plane"),
    }
    let size = (det::powi(20f64, 2) + det::powi(10f64, 2) + det::powi(5f64, 2)).sqrt();
    // Under a tenth of the gap, so the edges' tolerance is what lets them stand off the face
    // (the boundary takes ten chords on top of it).
    let spec = MeshSpec { chord: 0.0015, size: Some(2.0), min_angle: 25.0 };
    let (flat_plan, _) = meshed(&flat, &spec, size, None);
    let (plan, stats) = meshed(&lifted, &spec, size, None);
    assert!(stats.edges_capped.is_empty(), "{:?}", stats.edges_capped);
    let nodes = |p: &TessPlan| p.edges.iter().map(Vec::len).collect::<Vec<_>>();
    assert_eq!(nodes(&plan), nodes(&flat_plan), "nodes per edge, lifted top vs flat");
    let (w, refused) = plan.welded().unwrap();
    assert!(refused.is_empty(), "{refused:?}");
    assert_closed(&w, "box with a lifted top");
}

/// A size function that asks for half the side inside a ball on the box's top face: the sides
/// there are shorter (none longer than 1.5 times the local side, its edge segments no longer
/// than it) and the face has more triangles there than without it; it stays closed.
#[test]
fn a_size_function_gives_shorter_sides_where_it_asks() {
    let b = record(&make_box([0.0; 3], [20.0, 10.0, 5.0]).expect("box"));
    let size = (det::powi(20f64, 2) + det::powi(10f64, 2) + det::powi(5f64, 2)).sqrt();
    let spec = MeshSpec { chord: 0.01, size: Some(2.0), min_angle: 25.0 };
    let centre = P::new(10.0, 5.0, 5.0);
    let near = |p: P, r: f64| length(sub(p, centre)) < r;
    let half = move |p: P| if near(p, 3.0) { 1.0 } else { f64::INFINITY };
    let (plain, _) = meshed(&b, &spec, size, None);
    let (sized_plan, stats) = meshed(&b, &spec, size, Some(&half));
    assert!(stats.over_tolerance.is_empty(), "{:?}", stats.over_tolerance);
    let (plain, sized) = (plain.evaluate().0, sized_plan.evaluate().0);
    let inside = |m: &Mesh| {
        m.triangles
            .iter()
            .filter(|t| {
                let [a, b, c] = corners(m, t);
                near((a + b + c) * (1.0 / 3.0), 2.5)
            })
            .count()
    };
    let (before, after) = (inside(&plain), inside(&sized));
    assert!(after > before, "triangles inside the ball: {after} with the function, {before} without");
    for t in &sized.triangles {
        let c = corners(&sized, t);
        for k in 0..3 {
            let (a, d) = (c[k], c[(k + 1) % 3]);
            let side = length(sub(a, d));
            if near((a + d) * 0.5, 2.5) {
                assert!(side <= 1.5 * 1.0 + 1e-9, "a side of {side} at {:?}, inside the ball", (a + d) * 0.5);
            }
        }
    }
    let (w, _) = sized_plan.welded().unwrap();
    assert_closed(&w, "box with a size function");
}

/// Faces are planned on as many threads as there are: one thread and eight give the same plan
/// bit for bit (a plate with four holes, enough curved faces for the pool).
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn the_mesh_path_gives_one_plan_on_any_number_of_threads() {
    let mut plate = make_box([0.0; 3], [40.0, 40.0, 10.0]).expect("plate");
    for (x, y) in [(10.0, 10.0), (30.0, 10.0), (10.0, 30.0), (30.0, 30.0)] {
        let hole = make_cylinder([x, y, -1.0], 3.0, 12.0).expect("hole");
        plate = boolean(plate, hole, BooleanOp::Subtract).expect("cut").expect("a body");
    }
    let b = record(&plate);
    let size = (2.0 * det::powi(40f64, 2) + det::powi(10f64, 2)).sqrt();
    let spec = MeshSpec { chord: 0.02, size: Some(3.0), min_angle: 25.0 };
    let on = |threads: usize| {
        let pool = rayon::ThreadPoolBuilder::new().num_threads(threads).stack_size(8 << 20).build().expect("a pool");
        pool.install(|| meshed(&b, &spec, size, None))
    };
    let (one, eight) = (on(1), on(8));
    assert!(one.0 == eight.0, "the plans differ");
    assert_eq!(one.1, eight.1);
}

/// A spec out of range is refused, naming what.
#[test]
fn a_spec_out_of_range_is_refused() {
    let b = record(&make_box([0.0; 3], [2.0, 2.0, 2.0]).expect("box"));
    for (spec, what) in [
        (MeshSpec { chord: 0.0, size: None, min_angle: 25.0 }, "chord"),
        (MeshSpec { chord: f64::NAN, size: None, min_angle: 25.0 }, "chord"),
        (MeshSpec { chord: 0.01, size: Some(-1.0), min_angle: 25.0 }, "size"),
        (MeshSpec { chord: 0.01, size: Some(f64::INFINITY), min_angle: 25.0 }, "size"),
        (MeshSpec { chord: 0.01, size: None, min_angle: 0.0 }, "angle"),
        (MeshSpec { chord: 0.01, size: None, min_angle: 31.0 }, "angle"),
    ] {
        match crate::mesh(&b, &spec, 3.5, None) {
            Err(TessError::Invalid(m)) => assert!(m.contains(what), "{spec:?}: {m}"),
            other => panic!("{spec:?}: {:?}", other.map(|(_, s)| s)),
        }
    }
}

/// tangency-labs/solidcraft#31117: a ball of radius 2.5 cut from a box 52.5 x 55 x 32.5 where
/// it touches the box's +X face at one point, as SolidCraft's kernel builds it. The ball's face
/// is the whole sphere bounded by its seam, which points along +X: the touch splits the seam in
/// two, and the face's loop starts at the pole. A pole carries the parameter of the edge that
/// leaves it, so the jump across the seam was on the closing step, which the winding test takes
/// to the nearest copy: the face was taken to wind round the sphere and left out of the plan.
/// Every face is planned, at the coarse chord the body's validity is checked at (a hundredth
/// of its size) and at display tolerance.
#[test]
fn a_ball_cut_where_its_seam_touches_a_face_is_planned_whole() {
    let name = "box_with_sphere_void_on_its_seam";
    let b = crate::fixtures::fixture(name);
    let size = crate::fixtures::size_of(name);
    assert_eq!(b.faces.len(), 7);
    for t in [crate::MeshTolerance::chord(size * 0.01), crate::MeshTolerance::display_of(size)] {
        let (plan, stats) = crate::plan(&b, &t, size).expect("a plan");
        assert!(stats.unmeshed.is_empty(), "{t:?}: {:?}", stats.unmeshed);
        let meshed: std::collections::BTreeSet<u32> = plan.faces.iter().filter(|f| !f.triangles.is_empty()).map(|f| f.face).collect();
        assert_eq!(meshed.len(), 7, "{t:?}: the faces with triangles {meshed:?}");
    }
}

/// tangency-labs/solidcraft#43471: a ball of radius 7.78 joined to a cylinder of radius 13.7
/// along X, 3 long, as SolidCraft's kernel builds them: 6 faces, all of which mesh at the
/// Normal, Fine and Ultra display qualities, and one of which got no triangles at the Coarse
/// display quality (a chord of 3/1000 of its size, facets turning up to 30 degrees) and at the
/// coarse chord the body's validity is checked at (a hundredth of its size): the body was
/// called unsound, "1 face(s) don't mesh". Every face is planned at those tolerances.
#[test]
fn a_ball_joined_to_a_short_cylinder_is_planned_whole_when_coarse() {
    let name = "issue_43471_ball_on_cylinder_x";
    let b = crate::fixtures::fixture(name);
    let size = crate::fixtures::size_of(name);
    assert_eq!(b.faces.len(), 6);
    let coarse_display = crate::MeshTolerance { chord: size * 3e-3, angle: Some(30f64.to_radians()) };
    for t in [crate::MeshTolerance::chord(size * 0.01), coarse_display, crate::MeshTolerance::display_of(size)] {
        let (plan, stats) = crate::plan(&b, &t, size).expect("a plan");
        assert!(stats.unmeshed.is_empty(), "{t:?}: {:?}", stats.unmeshed);
        let meshed: std::collections::BTreeSet<u32> = plan.faces.iter().filter(|f| !f.triangles.is_empty()).map(|f| f.face).collect();
        assert_eq!(meshed.len(), 6, "{t:?}: the faces with triangles {meshed:?}");
    }
}

/// tangency-labs/solidcraft#43471: a ball of radius 7 joined to a cylinder of radius 43.5 and
/// height 44.5 about Z, the ball's centre 6.4 off the axis and 5.8 under the top, as
/// SolidCraft's kernel builds them. Its STL export at the chords 0.5, 1 and 2 mm was refused,
/// "face 3 (rational spline): triangulation does not follow the boundary"; at 0.2 mm it
/// exported. It meshes closed at all four.
#[test]
fn a_ball_joined_into_a_cylinders_top_meshes_at_coarse_chords() {
    let name = "issue_43471_ball_on_cylinder_z";
    let b = crate::fixtures::fixture(name);
    let size = crate::fixtures::size_of(name);
    for chord in [0.2, 0.5, 1.0, 2.0] {
        let what = format!("chord {chord}");
        let (plan, stats) = match crate::mesh(&b, &MeshSpec::chord(chord), size, None) {
            Ok(done) => done,
            Err(e) => panic!("{what}: {e}"),
        };
        assert!(stats.unmeshed.is_empty(), "{what}: {:?}", stats.unmeshed);
        let (w, refused) = plan.welded().expect("welded");
        assert!(refused.is_empty(), "{what}: {refused:?}");
        assert_closed(&w, &what);
    }
}

/// A rational spline sphere of radius 10, as a kernel writes one: u round the axis in four
/// quarter arcs, v from the south pole to the north in two, each arc's middle weight 1/2^(1/2).
/// Its parameters run unevenly round each arc.
fn spline_sphere() -> EvalSurface {
    let w = std::f64::consts::FRAC_1_SQRT_2;
    let round: [([f64; 2], f64); 9] =
        [([1.0, 0.0], 1.0), ([1.0, 1.0], w), ([0.0, 1.0], 1.0), ([-1.0, 1.0], w), ([-1.0, 0.0], 1.0), ([-1.0, -1.0], w), ([0.0, -1.0], 1.0), ([1.0, -1.0], w), ([1.0, 0.0], 1.0)];
    let meridian: [([f64; 2], f64); 5] = [([0.0, -1.0], 1.0), ([1.0, -1.0], w), ([1.0, 0.0], 1.0), ([1.0, 1.0], w), ([0.0, 1.0], 1.0)];
    let mut ctrl = Vec::new();
    for ([r, z], wv) in meridian {
        for ([x, y], wu) in round {
            let wt = wu * wv;
            ctrl.push([10.0 * x * r * wt, 10.0 * y * r * wt, 10.0 * z * wt, wt]);
        }
    }
    let knots_u = vec![0.0, 0.0, 0.0, 0.25, 0.25, 0.5, 0.5, 0.75, 0.75, 1.0, 1.0, 1.0];
    let knots_v = vec![0.0, 0.0, 0.0, 0.5, 0.5, 1.0, 1.0, 1.0];
    EvalSurface::nurbs([2, 2], [knots_u, knots_v], [9, 5], ctrl)
}

/// A pole's ring on a rational spline sphere, a full turn round its north pole from the seam
/// back to it, at 25 degrees: 14 segments, and every neighbour pair, the pair across the seam
/// included, seen from the pole at 25 degrees or more in 3D. (At 83e819468f the ring was even in
/// its parameter, and one pair turned 19.7 degrees.)
#[test]
fn a_pole_ring_is_even_round_the_pole_in_3d() {
    let s = spline_sphere();
    let v = 0.985;
    let point = |q: [f64; 2]| s.derivs(q[0], q[1]).map(crate::vec::k3).expect("evaluates").0;
    // The seam's node at the ring, from both sides, and the pole.
    let (before, after, pole) = ([1.0, v], [0.0, v], [0.0, 1.0]);
    let uvs = vec![before, after, pole];
    let fixed = vec![point(before), point(after), point(pole)];
    assert!(fixed[0].dist(fixed[1]) < 1e-9, "the seam's two copies are one point");
    let cap = PoleCap { lp: 0, copies: vec![2], before: 0, after: 1 };
    let min_angle = 25f64.to_radians();
    let Ok(inner) = cap_ring(&s, &cap, &uvs, &fixed, 1.0, min_angle) else { panic!("a ring") };
    assert_eq!(inner.len() + 1, 14, "segments");
    let ring: Vec<Vec3> = std::iter::once(fixed[0]).chain(inner.iter().map(|(_, p)| *p)).chain(std::iter::once(fixed[1])).collect();
    for (k, w) in ring.windows(2).enumerate() {
        let turn = edges::turn(w[0] - fixed[2], w[1] - fixed[2]).to_degrees();
        assert!(turn >= 25.0, "pair {k} turns {turn} degrees at the pole");
    }
}


/// A face of a spline sphere whose only loop is 45 nodes all at its north pole (a manufacturer
/// IGES fitting's face, #19469) has no area: the mesh path leaves the collapsed loop out and
/// gives the face no triangles, where it refused the body with "a loop of 45 nodes all at one
/// pole". The same face with a real loop beside it keeps meshing that loop.
#[test]
fn a_loop_collapsed_at_a_pole_bounds_no_area_on_the_mesh_path() {
    let s = spline_sphere();
    let face = poles::Face::new(s.clone(), 0.0);
    let nodes: Vec<[f64; 2]> = (0..45).map(|k| [f64::from(k) / 45.0, 1.0]).collect();
    let pts: Vec<Vec3> = nodes.iter().map(|q| s.derivs(q[0], q[1]).map(crate::vec::k3).expect("evaluates").0).collect();
    let collapsed = seam::Loop { uv: nodes, pts };
    let rules = size::Rules::new(0.05, 22.9, None);
    let (h, speed) = size::face_size(&s, &uv::domain(&s), &rules);
    let shape = Shape { min_angle: 20.0, side: None, size_at: None, sides: Sides::Split, planar: Planar::Shaped, curved: CurvedFaces::Shaped, inside: &[] };
    let mut stats = PlanStats::default();
    let plan = plan_face(3, "rational spline", &face, std::slice::from_ref(&collapsed), &[], &rules, (h, speed), 1e-6, &mut stats, Lenient::No, Purpose::Mesh(shape));
    let Ok(Planned::Face(fp)) = plan else { panic!("the collapsed loop is left out") };
    assert_eq!(fp.face, 3);
    assert!(fp.triangles.is_empty() && fp.uv.is_empty());
}

/// The same collapsed loop run the other way round the pole has the surface's whole patch on its
/// left: the face has area, but its boundary is one point, so the mesh path refuses it with "a
/// loop of 45 nodes all at one pole" rather than leave a silent hole of zero-area triangles.
#[test]
fn a_loop_collapsed_at_a_pole_with_the_patch_on_its_left_is_refused() {
    let s = spline_sphere();
    let face = poles::Face::new(s.clone(), 0.0);
    let nodes: Vec<[f64; 2]> = (0..45).map(|k| [1.0 - f64::from(k) / 45.0, 1.0]).collect();
    let pts: Vec<Vec3> = nodes.iter().map(|q| s.derivs(q[0], q[1]).map(crate::vec::k3).expect("evaluates").0).collect();
    let collapsed = seam::Loop { uv: nodes, pts };
    let rules = size::Rules::new(0.05, 22.9, None);
    let (h, speed) = size::face_size(&s, &uv::domain(&s), &rules);
    let shape = Shape { min_angle: 20.0, side: None, size_at: None, sides: Sides::Split, planar: Planar::Shaped, curved: CurvedFaces::Shaped, inside: &[] };
    let mut stats = PlanStats::default();
    let plan = plan_face(3, "rational spline", &face, std::slice::from_ref(&collapsed), &[], &rules, (h, speed), 1e-6, &mut stats, Lenient::No, Purpose::Mesh(shape));
    match plan {
        Err(why) => {
            let why = format!("{why:?}");
            assert!(why.contains("all at one pole") || why.contains("boundary winds around the surface"), "refused for another reason: {why}");
        }
        Ok(_) => panic!("a face whose boundary is one point was planned"),
    }
}

/// A loop with every node at a pole is refused ("a loop of N nodes all at one pole") when its
/// nodes are one point in 3D, and is no cap to fan (a sliver, meshed by its boundary nodes) when
/// they are spread along the collapsed line: the cap planner tells the two apart by the 3D points.
#[test]
fn an_all_pole_loop_is_refused_when_one_point_and_left_to_its_nodes_when_spread() {
    let s = spline_sphere();
    let face = poles::Face::new(s.clone(), 0.0);
    let uvs: Vec<[f64; 2]> = (0..45).map(|k| [f64::from(k) / 45.0, 1.0]).collect();
    let whole = 0..uvs.len();
    let ranges = std::slice::from_ref(&whole);
    let one_point: Vec<Vec3> = uvs.iter().map(|_| Vec3::new(0.0, 0.0, 1.0)).collect();
    let why = super::pole_caps(&face, &uvs, &one_point, ranges, 1e-3).err();
    assert_eq!(why.as_deref(), Some("a loop of 45 nodes all at one pole"));
    let spread: Vec<Vec3> = (0..45).map(|k| Vec3::new(f64::from(k), 0.0, 1.0)).collect();
    let caps = super::pole_caps(&face, &uvs, &spread, ranges, 1e-3).expect("a sliver is not refused");
    assert!(caps.is_empty());
}

/// tangency-labs/solidcraft#19628: a three-sided corner patch as another CAD system writes one, a
/// rational degree 2 x 2 spline, u from 0 to pi/2 and v from 0 to 100 degrees, whose side u = 0
/// is the one point (5, 0, 0): a pole, collapsed along v. Its sides v = 0 and v = `CUSP_V` are
/// circles of radius 5 that touch at the pole, so the face is a cusp there: at u = 0.0245,
/// 0.11 mm from the pole, it is 0.0012 mm wide.
fn cusp_patch() -> EvalSurface {
    let (w, c) = (std::f64::consts::FRAC_1_SQRT_2, 0.906307787036650);
    let rows: [([[f64; 3]; 5], f64); 3] = [
        ([[5.0, 0.0, 0.0]; 5], 1.0),
        ([[0.0; 3]; 5], w),
        ([[0.0, -5.0, 0.0], [0.0, -5.0, 2.331538290775], [0.0, -3.213938048433, 3.830222215595], [0.0, -1.427876096865, 5.328906140415], [0.0, 0.868240888335, 4.924038765061]], 1.0),
    ];
    let along: [f64; 5] = [1.0, c, 1.0, c, 1.0];
    let mut ctrl = Vec::new();
    for (j, wv) in along.iter().enumerate() {
        for (points, wu) in &rows {
            let (p, wt) = (points[j], wu * wv);
            ctrl.push([p[0] * wt, p[1] * wt, p[2] * wt, wt]);
        }
    }
    let half = std::f64::consts::FRAC_PI_2;
    let knots_u = vec![0.0, 0.0, 0.0, half, half, half];
    let knots_v = vec![0.0, 0.0, 0.0, 0.5 * CUSP_V, 0.5 * CUSP_V, CUSP_V, CUSP_V, CUSP_V];
    EvalSurface::nurbs([2, 2], [knots_u, knots_v], [3, 5], ctrl)
}

/// Where [`cusp_patch`]'s v ends: 100 degrees.
const CUSP_V: f64 = 1.74532925199433;

/// The boundary of [`cusp_patch`], the face on its left: along v = 0 away from the pole, up
/// u = pi/2, back along v = `CUSP_V`, then the pole with the free parameter `pole_v`. Beside the
/// pole it has a node at u = 0.049 on each side, and one more at u = 0.0245 on the side v =
/// `CUSP_V` (`before`: the neighbour face put a node there) and on the side v = 0 (`after`).
/// Each of those two is nearer than 0.0036 mm to the collapsed side. The other nodes are 128 to
/// a side, so the sides' chords keep that tolerance.
fn cusp_loop(s: &EvalSurface, pole_v: f64, before: bool, after: bool) -> seam::Loop {
    let half = std::f64::consts::FRAC_PI_2;
    let mut uv: Vec<[f64; 2]> = Vec::new();
    if after {
        uv.push([0.0245, 0.0]);
    }
    let share = |k: u32| f64::from(k) / 128.0;
    uv.extend((0..128).map(|k| [0.049 + (half - 0.049) * share(k), 0.0]));
    uv.extend((0..128).map(|k| [half, CUSP_V * share(k)]));
    uv.extend((0..=128).map(|k| [half - (half - 0.049) * share(k), CUSP_V]));
    if before {
        uv.push([0.0245, CUSP_V]);
    }
    uv.push([0.0, pole_v]);
    let pts = uv.iter().map(|q| s.derivs(q[0], q[1]).map(crate::vec::k3).expect("evaluates").0).collect();
    seam::Loop { uv, pts }
}

/// Twice the area of the polygon `uv`, and whether it is not simple: two of its sides that share
/// no end cross, or a node lies inside a side it is no end of.
fn area_and_crossing(uv: &[[f64; 2]]) -> (f64, bool) {
    let n = uv.len();
    let turn = |a: [f64; 2], b: [f64; 2], c: [f64; 2]| (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]);
    let area = (0..n).map(|k| uv[k][0] * uv[(k + 1) % n][1] - uv[(k + 1) % n][0] * uv[k][1]).sum();
    let mut crossing = false;
    for i in 0..n {
        for j in i + 2..n {
            if i == 0 && j == n - 1 {
                continue;
            }
            let (a, b, c, d) = (uv[i], uv[(i + 1) % n], uv[j], uv[(j + 1) % n]);
            crossing |= turn(a, b, c) * turn(a, b, d) < 0.0 && turn(c, d, a) * turn(c, d, b) < 0.0;
            let inside = |p: [f64; 2], x: [f64; 2], y: [f64; 2]| {
                turn(x, y, p).abs() < 1e-12 && (p[0] - x[0]) * (p[0] - y[0]) + (p[1] - x[1]) * (p[1] - y[1]) < -1e-12
            };
            crossing |= inside(c, a, b) || inside(d, a, b) || inside(a, c, d) || inside(b, c, d);
        }
    }
    (area, crossing)
}

/// tangency-labs/solidcraft#19628: a node of [`cusp_loop`] next to the pole and within the reach
/// of it keeps its own v. It took the pole's free v instead, whatever that was (0 in the
/// report), as its second copy, across the face: with the pole's two copies the polygon ran
/// (0.0245, V), (0.0245, 0), (0, V), (0, 0) and crossed itself. Whatever the pole's free v, and
/// with such a node before the pole, after it or both: each has one copy, on its own side, the
/// pole has its two, and the polygon is the simple one, of the box's area. With no such node,
/// and with a reach too small to make one a pole, the polygon is as it was.
#[test]
fn a_node_within_reach_beside_a_pole_keeps_its_own_parameter() {
    let s = cusp_patch();
    let face = poles::Face::new(s.clone(), 0.0);
    let rules = size::Rules::new(3.6e-3, 18.0, None);
    let (h, _) = size::face_size(&s, &uv::domain(&s), &rules);
    let box_area = 2.0 * std::f64::consts::FRAC_PI_2 * CUSP_V;
    for (before, after) in [(true, false), (false, true), (true, true), (false, false)] {
        for pole_v in [0.0, 0.8, CUSP_V] {
            for reach in [3.6e-3, 1e-7] {
                let what = format!("before {before}, after {after}, the pole's v {pole_v}, reach {reach}");
                let l = cusp_loop(&s, pole_v, before, after);
                let Ok(p) = super::polygons(&face, std::slice::from_ref(&l), &rules, h, reach) else { panic!("{what}: polygons") };
                let near: Vec<[f64; 2]> = p.uvs.iter().copied().filter(|q| q[0] == 0.0245).collect();
                let mut expected = Vec::new();
                if after {
                    expected.push([0.0245, 0.0]);
                }
                if before {
                    expected.push([0.0245, CUSP_V]);
                }
                assert_eq!(near, expected, "{what}: the nodes beside the pole");
                let pole: Vec<[f64; 2]> = p.uvs.iter().copied().filter(|q| q[0] == 0.0).collect();
                assert_eq!(pole, [[0.0, CUSP_V], [0.0, 0.0]], "{what}: the pole's copies");
                assert_eq!(p.uvs.len(), l.uv.len() + 1, "{what}: one node more than the loop, the pole's second copy");
                let (area, crossing) = area_and_crossing(&p.uvs);
                assert!(!crossing, "{what}: the polygon crosses itself: {:?}", p.uvs);
                assert!((area - box_area).abs() < 1e-9, "{what}: twice the polygon's area {area}, the box's {box_area}");
            }
        }
    }
}

#[test]
fn consecutive_nodes_on_the_same_pole_line_do_not_cross() {
    let s = cusp_patch();
    let face = poles::Face::new(s.clone(), 0.0);
    let rules = size::Rules::new(3.6e-3, 18.0, None);
    let (h, _) = size::face_size(&s, &uv::domain(&s), &rules);
    let half = std::f64::consts::FRAC_PI_2;
    let reach = 3.6e-3;
    for (u0, u1) in [(0.0, 0.0), (0.01, 0.01 + 2.0 * f64::EPSILON), (0.01, 0.02)] {
        let uv = vec![
            [u0, 0.0],
            [half, 0.0],
            [half, CUSP_V],
            [u1, CUSP_V],
        ];
        let pts = uv
            .iter()
            .map(|q| s.derivs(q[0], q[1]).map(crate::vec::k3).expect("evaluates").0)
            .collect();
        let l = seam::Loop { uv, pts };
        let Ok(p) = super::polygons(&face, std::slice::from_ref(&l), &rules, h, reach) else {
            panic!("({u0:e}, {u1:e}): polygons failed");
        };
        let (area, crossing) = area_and_crossing(&p.uvs);
        let want_area = (half - u0 + half - u1) * CUSP_V;
        assert!(!crossing, "({u0:e}, {u1:e}): polygon crosses itself: {:?}", p.uvs);
        assert!(
            (area - want_area).abs() < 1e-9,
            "({u0:e}, {u1:e}): twice area {area}, expected {want_area}"
        );
        assert_eq!(p.uvs.len(), 4, "({u0:e}, {u1:e}): unexpected split: {:?}", p.uvs);
    }
}

/// tangency-labs/solidcraft#19628: the face of [`cusp_loop`] is planned on the mesh path, the
/// run of the node beside the pole and the pole's copies fanned as one cap. It was refused
/// with "a pole's cap cannot be fanned in (u, v)". Its triangles all turn one way in (u, v) and
/// cover the polygon once, but for the fan's one triangle with the pole's two copies as corners,
/// which is one side in 3D and is left out of the plan: its third corner is on the ring, the
/// line u = 0.049, so twice its area is 0.049 `CUSP_V`, and the triangles' areas sum to the
/// box's less that.
#[test]
fn a_cusp_at_a_pole_is_fanned_on_the_mesh_path() {
    let s = cusp_patch();
    let face = poles::Face::new(s.clone(), 0.0);
    let rules = size::Rules::new(3.6e-3, 18.0, None);
    let (h, speed) = size::face_size(&s, &uv::domain(&s), &rules);
    let shape = Shape { min_angle: 20.0, side: None, size_at: None, sides: Sides::Kept, planar: Planar::Shaped, curved: CurvedFaces::Shaped, inside: &[] };
    for (before, after) in [(true, false), (false, true), (true, true)] {
        let l = cusp_loop(&s, 0.0, before, after);
        let mut stats = PlanStats::default();
        let plan = plan_face(0, "rational spline", &face, std::slice::from_ref(&l), &[], &rules, (h, speed), 3.6e-3, &mut stats, Lenient::No, Purpose::Mesh(shape));
        let fp = match plan {
            Ok(Planned::Face(fp)) => fp,
            Ok(Planned::Split(..)) => panic!("before {before}, after {after}: sides split though they are kept"),
            Err(why) => panic!("before {before}, after {after}: {why:?}"),
        };
        assert!(!fp.triangles.is_empty());
        let mut sum = 0.0;
        for t in &fp.triangles {
            let [a, b, c] = t.map(|i| fp.uv[i as usize]);
            let area = (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]);
            assert!(area > 0.0, "before {before}, after {after}: triangle {t:?} has the area {area} in (u, v)");
            sum += area;
        }
        let covered = 2.0 * std::f64::consts::FRAC_PI_2 * CUSP_V - 0.049 * CUSP_V;
        assert!((sum - covered).abs() < 1e-9, "before {before}, after {after}: twice the triangles' area {sum}, the polygon's less the pole's triangle {covered}");
    }
}

/// A sliver face narrower than the reach all along (a degree 1 patch 5.6 mm long and 0.0002 mm
/// wide, cut along its diagonal: a triangle, #20167) has every boundary node at a collapsed
/// line, though its loop is no point. The mesh path (with its sides kept whole, as the planner
/// plans a face whose shaping would split sides on no edge) triangulates it by its boundary nodes
/// instead of refusing it with "a loop of nodes all at one pole".
#[test]
fn a_sliver_narrower_than_the_reach_is_meshed_by_its_boundary_nodes() {
    let ctrl = vec![[0.0, 0.0, 0.0, 1.0], [5.6, 0.0, 0.0, 1.0], [0.0, 0.0, 2e-4, 1.0], [5.6, 0.0, 2e-4, 1.0]];
    let s = EvalSurface::nurbs([1, 1], [vec![0.0, 0.0, 1.0, 1.0], vec![0.0, 0.0, 1.0, 1.0]], [2, 2], ctrl);
    let face = poles::Face::new(s.clone(), 0.0);
    let mut nodes: Vec<[f64; 2]> = Vec::new();
    for k in 0..4 {
        let t = f64::from(k) / 4.0;
        nodes.push([t, 0.0]);
    }
    for k in 0..4 {
        let t = f64::from(k) / 4.0;
        nodes.push([1.0, t]);
    }
    for k in 0..4 {
        let t = f64::from(k) / 4.0;
        nodes.push([1.0 - t, 1.0 - t]);
    }
    let pts: Vec<Vec3> = nodes.iter().map(|q| s.derivs(q[0], q[1]).map(crate::vec::k3).expect("evaluates").0).collect();
    let sliver = seam::Loop { uv: nodes, pts };
    let rules = size::Rules::new(0.001, 22.9, None);
    let (h, speed) = size::face_size(&s, &uv::domain(&s), &rules);
    let shape = Shape { min_angle: 20.0, side: None, size_at: None, sides: Sides::Kept, planar: Planar::Shaped, curved: CurvedFaces::Shaped, inside: &[] };
    let mut stats = PlanStats::default();
    let plan = plan_face(7, "spline", &face, std::slice::from_ref(&sliver), &[], &rules, (h, speed), 1e-3, &mut stats, Lenient::No, Purpose::Mesh(shape));
    let fp = match plan {
        Ok(Planned::Face(fp)) => fp,
        Ok(Planned::Split(sides, _)) => panic!("the sliver asked for {} sides split", sides.len()),
        Err(why) => panic!("the sliver is meshed, not refused: {why:?}"),
    };
    assert_eq!(fp.face, 7);
    assert!(!fp.triangles.is_empty());
    let n = u32::try_from(fp.uv.len()).expect("a count");
    assert!(fp.triangles.iter().all(|t| t.iter().all(|&i| i < n)));
}

/// A flat open patch 0.0005 mm by 0.0002 mm, every boundary node within the reach (0.001 mm) of a
/// collapsed line and of one point, has an area of 1e-7 mm2 though its surface has no period to
/// run round: the mesh path never gives it an empty plan (it meshes it or refuses it).
#[test]
fn a_tiny_open_patch_within_the_reach_is_never_given_an_empty_plan() {
    let ctrl = vec![[0.0, 0.0, 0.0, 1.0], [5e-4, 0.0, 0.0, 1.0], [0.0, 2e-4, 0.0, 1.0], [5e-4, 2e-4, 0.0, 1.0]];
    let s = EvalSurface::nurbs([1, 1], [vec![0.0, 0.0, 1.0, 1.0], vec![0.0, 0.0, 1.0, 1.0]], [2, 2], ctrl);
    let face = poles::Face::new(s.clone(), 0.0);
    let nodes: Vec<[f64; 2]> = vec![[0.0, 0.0], [0.5, 0.0], [1.0, 0.0], [1.0, 0.5], [1.0, 1.0], [0.5, 1.0], [0.0, 1.0], [0.0, 0.5]];
    let pts: Vec<Vec3> = nodes.iter().map(|q| s.derivs(q[0], q[1]).map(crate::vec::k3).expect("evaluates").0).collect();
    let tiny = seam::Loop { uv: nodes, pts };
    let rules = size::Rules::new(0.001, 22.9, None);
    let (h, speed) = size::face_size(&s, &uv::domain(&s), &rules);
    let shape = Shape { min_angle: 20.0, side: None, size_at: None, sides: Sides::Kept, planar: Planar::Shaped, curved: CurvedFaces::Shaped, inside: &[] };
    let mut stats = PlanStats::default();
    let plan = plan_face(9, "spline", &face, std::slice::from_ref(&tiny), &[], &rules, (h, speed), 1e-3, &mut stats, Lenient::No, Purpose::Mesh(shape));
    if let Ok(Planned::Face(fp)) = plan {
        assert!(!fp.triangles.is_empty(), "a face with area was given an empty plan");
    }
}

/// A flat open patch whose v span is 1e-10 of its domain (0.0005 mm by 2e-14 mm) has area: its
/// nodes are within the reach of one point, but the span is no rounding of a pole line, so the
/// mesh path never gives it an empty plan.
#[test]
fn an_open_patch_with_a_span_under_a_billionth_of_its_domain_is_never_given_an_empty_plan() {
    let ctrl = vec![[0.0, 0.0, 0.0, 1.0], [5e-4, 0.0, 0.0, 1.0], [0.0, 2e-4, 0.0, 1.0], [5e-4, 2e-4, 0.0, 1.0]];
    let s = EvalSurface::nurbs([1, 1], [vec![0.0, 0.0, 1.0, 1.0], vec![0.0, 0.0, 1.0, 1.0]], [2, 2], ctrl);
    let face = poles::Face::new(s.clone(), 0.0);
    let top = 1e-10;
    let nodes: Vec<[f64; 2]> = vec![[0.0, 0.0], [0.5, 0.0], [1.0, 0.0], [1.0, top], [0.5, top], [0.0, top]];
    let pts: Vec<Vec3> = nodes.iter().map(|q| s.derivs(q[0], q[1]).map(crate::vec::k3).expect("evaluates").0).collect();
    let thin = seam::Loop { uv: nodes, pts };
    let rules = size::Rules::new(0.001, 22.9, None);
    let (h, speed) = size::face_size(&s, &uv::domain(&s), &rules);
    let shape = Shape { min_angle: 20.0, side: None, size_at: None, sides: Sides::Kept, planar: Planar::Shaped, curved: CurvedFaces::Shaped, inside: &[] };
    let mut stats = PlanStats::default();
    let plan = plan_face(9, "spline", &face, std::slice::from_ref(&thin), &[], &rules, (h, speed), 1e-3, &mut stats, Lenient::No, Purpose::Mesh(shape));
    if let Ok(Planned::Face(fp)) = plan {
        assert!(!fp.triangles.is_empty(), "a face with area was given an empty plan");
    }
}

/// The (u, v) points and 3D points of a cap test: ring nodes 0..=5 along v = 0 from (0, 0) to
/// (1, 0), and the run's nodes from 10 on, at the given (u, v) (their 3D points: the same, at
/// z = 0).
fn cap_case(run: &[[f64; 2]]) -> (Vec<[f64; 2]>, Vec<Vec3>) {
    let mut uv = vec![[f64::NAN; 2]; 10 + run.len()];
    for (k, q) in uv.iter_mut().enumerate().take(6) {
        *q = [k as f64 / 5.0, 0.0];
    }
    for (k, q) in run.iter().enumerate() {
        uv[10 + k] = *q;
    }
    let pos = uv.iter().map(|q| Vec3::new(q[0], q[1], 0.0)).collect();
    (uv, pos)
}

/// Every ring segment of `ring` is in exactly one triangle of `tris`, every triangle is
/// counter-clockwise in (u, v), and the triangles cover the polygon of the ring and the run.
fn assert_fan_covers(tris: &[[u32; 3]], ring: &[usize], run: &[usize], uv: &[[f64; 2]]) {
    let area = |[a, b, c]: [usize; 3]| {
        let (qa, qb, qc) = (uv[a], uv[b], uv[c]);
        0.5 * ((qb[0] - qa[0]) * (qc[1] - qa[1]) - (qb[1] - qa[1]) * (qc[0] - qa[0]))
    };
    for w in ring.windows(2) {
        let uses = tris.iter().filter(|t| t.contains(&(w[0] as u32)) && t.contains(&(w[1] as u32))).count();
        assert_eq!(uses, 1, "ring segment {w:?} in {uses} triangles: {tris:?}");
    }
    let mut sum = 0.0;
    for t in tris {
        let a = area(t.map(|i| i as usize));
        assert!(a > 0.0, "triangle {t:?} is not counter-clockwise: {a}");
        sum += a;
    }
    // The polygon: the ring from its start to its end, then the run back.
    let poly: Vec<usize> = ring.iter().copied().chain(run.iter().rev().copied()).collect();
    let whole: f64 = (0..poly.len()).map(|k| {
        let (p, q) = (uv[poly[k]], uv[poly[(k + 1) % poly.len()]]);
        0.5 * (p[0] * q[1] - q[0] * p[1])
    }).sum();
    assert!((sum - whole).abs() <= 1e-12, "the fan covers {sum}, the cap {whole}");
}

/// A run of poles at two points is fanned from each to an even share of the ring's inner nodes,
/// with one triangle where they meet; the fan covers the cap once.
#[test]
fn a_pole_run_at_two_points_is_fanned_evenly() {
    let run = [[0.4, 1.0], [0.6, 1.0]];
    let (uv, pos) = cap_case(&run);
    let ring = [0, 1, 2, 3, 4, 5];
    let tris = cap_fan(&[10, 11], &ring, &uv, &pos).expect("fanned");
    assert_fan_covers(&tris, &ring, &[10, 11], &uv);
    // Four inner segments, two each, then the ring's last segment from the last point.
    let from = |c: u32| tris.iter().filter(|t| t.contains(&c) && !t.contains(&(if c == 10 { 11 } else { 10 }))).count();
    assert_eq!((from(10), from(11)), (2, 3), "{tris:?}");
}

/// A run at more points than the ring has inner nodes still covers the cap once.
#[test]
fn a_pole_run_at_more_points_than_inner_nodes_is_fanned() {
    let run = [[0.3, 1.0], [0.5, 1.0], [0.7, 1.0]];
    let (uv, pos) = cap_case(&run);
    let ring = [0, 2, 4, 5];
    let tris = cap_fan(&[10, 11, 12], &ring, &uv, &pos).expect("fanned");
    assert_fan_covers(&tris, &ring, &[10, 11, 12], &uv);
}

/// A run that bends toward the ring past what its share of the ring can see would fan into
/// overlapping triangles: it is not fanned.
#[test]
fn a_pole_run_bending_toward_its_ring_is_not_fanned_over_itself() {
    let run = [[0.3, 1.0], [0.5, 0.1], [0.7, 1.0]];
    let (uv, pos) = cap_case(&run);
    assert!(cap_fan(&[10, 11, 12], &[0, 2, 4, 5], &uv, &pos).is_none());
}

/// A run at two points needs an inner node on its ring; copies of one point do not.
#[test]
fn a_pole_run_at_two_points_needs_an_inner_ring_node() {
    let (uv, pos) = cap_case(&[[0.4, 1.0], [0.6, 1.0]]);
    assert!(cap_fan(&[10, 11], &[0, 5], &uv, &pos).is_none());
    let (uv, mut pos) = cap_case(&[[0.4, 1.0], [0.6, 1.0]]);
    pos[11] = pos[10];
    let tris = cap_fan(&[10, 11], &[0, 5], &uv, &pos).expect("one point");
    assert_fan_covers(&tris, &[0, 5], &[10, 11], &uv);
}

/// The ring line from (0, 0) to (1, 0) with the pole above it at (0.5, 1): the loop's other
/// nodes, and the sides it asks to split.
fn ring_hits(rest: &[[f64; 2]], hole: &[[f64; 2]], pole: [f64; 2]) -> Vec<SplitSide> {
    // Loop: before (0), pole (1), after (2), then the rest; the hole is a loop of its own.
    let mut uvs = vec![[0.0, 0.0], pole, [1.0, 0.0]];
    uvs.extend_from_slice(rest);
    let outer = 0..uvs.len();
    uvs.extend_from_slice(hole);
    let ranges = [outer.clone(), outer.end..uvs.len()];
    let fixed: Vec<Vec3> = uvs.iter().map(|q| Vec3::new(q[0], q[1], 0.0)).collect();
    let cap = PoleCap { lp: 0, copies: vec![1], before: 0, after: 2 };
    ring_off_boundary(&cap, &uvs, &fixed, &ranges)
}

/// The ring is moved only where a node of a loop lies on it or on the pole's side of it within
/// its span: not for nodes beyond its ends or across it, nor where the pole's side is unknown.
#[test]
fn a_pole_ring_is_moved_only_off_a_boundary_it_meets() {
    let below = [[0.5, -1.0]];
    assert!(ring_hits(&below, &[], [0.5, 1.0]).is_empty(), "the rest of the loop lies across the ring");
    assert_eq!(ring_hits(&[[1.5, 0.0], [0.5, -1.0], [-0.5, 0.0]], &[], [0.5, 1.0]).len(), 0, "nodes beyond its ends");
    assert_eq!(ring_hits(&[[0.0, -1.0], [0.0, 0.0]], &[], [0.5, 1.0]).len(), 0, "a node at its start (t = 0)");
    let on = ring_hits(&[[0.5, 0.0], [0.5, -1.0]], &[], [0.5, 1.0]);
    assert_eq!(on.len(), 2, "a node on the ring");
    assert!(on.iter().all(|s| s.at == [0.5]));
    assert_eq!(ring_hits(&below, &[[0.5, 0.3], [0.6, 0.4], [0.4, 0.4]], [0.5, 1.0]).len(), 2, "a hole on the pole's side");
    // A hole penetrating 99% of the way toward the pole jumps halfway into the remaining 1% gap
    // in one split instead of halving repeatedly.
    let deep = ring_hits(&below, &[[0.5, 0.99], [0.6, 0.99], [0.55, 0.95]], [0.5, 1.0]);
    assert_eq!(deep.len(), 2, "a deep hole on the pole's side");
    assert!((deep[0].at[0] - 0.995).abs() < 1e-12 && (deep[1].at[0] - 0.005).abs() < 1e-12, "deep split: {:?}", deep.iter().map(|s| &s.at).collect::<Vec<_>>());
    // Its upper nodes past the ring's ends, its lower one across it: only its sides cross.
    assert_eq!(ring_hits(&below, &[[-0.1, 0.2], [1.1, 0.2], [0.5, -0.1]], [0.5, 1.0]).len(), 2, "a hole reaching over the ring");
    assert!(ring_hits(&[[0.5, 0.0]], &[], [0.5, f64::NAN]).is_empty(), "no pole side: no split");
    assert!(ring_hits(&[[0.5, 0.0]], &[], [0.5, 0.0]).is_empty(), "the pole on the ring line: no split");
}

/// SolidCraft #26953: a rod Ø16 × 3000 meshed at a chord of its diameter or more. Its wall's
/// strip in (u, v) is 50 mm wide, under the side asked (150 mm), so it takes no seeds, and its
/// triangles joined the seam's two copies, one point in 3D, with the far side of the rod under
/// them, 16 mm off: from a chord of 16 on, no sag split them and the wall was refused ("does
/// not follow the boundary"), so the export left the rod out. A chord of 15 built, its sag
/// splitting most of them, but left a triangle folded over. At every chord from 15 to the largest taken (1000 mm), the mesh is closed, every
/// face drawn, nothing folded, and no larger than the rod.
#[test]
fn a_thin_rod_meshes_closed_at_a_chord_of_its_diameter_or_more() {
    let (r, len) = (8.0, 3000.0);
    let body = record(&make_cylinder([0.0; 3], r, len).expect("rod"));
    let size = (4.0 * r * r * 2.0 + len * len).sqrt();
    for chord in [15.0, 16.0, 50.0, 100.0, 1000.0] {
        let (plan, _) = meshed(&body, &MeshSpec::chord(chord), size, None);
        let (m, refused) = plan.evaluate();
        assert!(refused.is_empty(), "chord {chord}: {refused:?}");
        assert_nothing_folds(&m, &format!("rod at chord {chord}"));
        let (w, refused) = plan.welded().expect("welded rod");
        assert!(refused.is_empty(), "chord {chord}: {refused:?}");
        assert_closed(&w, &format!("rod at chord {chord}"));
        for f in 0..body.faces.len() as u32 {
            assert!(w.tri_face.contains(&f), "chord {chord}: face {f} has no triangles");
        }
        let volume: f64 = w
            .triangles
            .iter()
            .map(|t| {
                let [a, b, c] = t.map(|i| w.positions[i as usize]);
                a.dot(b.cross(c)) / 6.0
            })
            .sum();
        let rod = std::f64::consts::PI * r * r * len;
        assert!(volume > 0.0 && volume <= rod * (1.0 + 1e-9), "chord {chord}: volume {volume}, the rod's {rod}");
    }
}

/// A display plan sent through its plain data ([`TessPlan::to_data`], the form an application
/// holds) and back is the same plan, and evaluates to the same mesh bit for bit: plane, sphere,
/// cylinder and torus faces (plane, NURBS and revolved surfaces).
#[test]
fn a_plan_through_its_plain_data_is_the_same_plan() {
    let (ball, size) = sunk_ball();
    let drilled = boolean(
        make_box([0.0; 3], [40.0, 30.0, 20.0]).expect("box"),
        make_cylinder([20.0, 15.0, -1.0], 6.0, 22.0).expect("cylinder"),
        BooleanOp::Subtract,
    )
    .expect("drill")
    .expect("a body");
    let bodies = [
        (ball, size),
        (record(&drilled), 54.0),
        (record(&make_torus([0.0; 3], 20.0, 5.0).expect("torus")), 51.0),
    ];
    let mut kinds = [0usize; 3];
    for (b, size) in &bodies {
        let (plan, _) = crate::plan(b, &crate::MeshTolerance::display_of(*size), *size).expect("plan");
        for s in &plan.surfaces {
            kinds[match s {
                EvalSurface::Plane { .. } => 0,
                EvalSurface::Nurbs { .. } => 1,
                EvalSurface::Revolved { .. } => 2,
            }] += 1;
        }
        let data = plan.to_data();
        assert_eq!(cad_mesh::DisplayPlan::vertex_count(&data), cad_mesh::DisplayPlan::vertex_count(&plan));
        let back = TessPlan::from_data(&data);
        assert_eq!(back, plan);
        let (a, b) = (plan.evaluate().0, back.evaluate().0);
        let bits = |m: &Mesh| m.positions.iter().chain(&m.normals).flat_map(|v| [v.x.to_bits(), v.y.to_bits(), v.z.to_bits()]).collect::<Vec<_>>();
        assert_eq!(bits(&a), bits(&b));
        assert_eq!(a.triangles, b.triangles);
        // The data evaluated and moved where it is gives what the plan does, bit for bit.
        let c = TessPlan::evaluate_data(&data).0;
        assert_eq!((bits(&a), &a.triangles, &a.tri_face, &a.edges, &a.edge_faces), (bits(&c), &c.triangles, &c.tri_face, &c.edges, &c.edge_faces));
        let m = [[0.0, 1.0, 0.0, 0.0], [-1.0, 0.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [3.0, -2.0, 7.5, 1.0]];
        assert_eq!(TessPlan::transformed_data(&data, &m), plan.transformed(&m).to_data());
        assert_eq!(plan.clone().into_data(), data);
    }
    assert!(kinds[0] > 0 && kinds[1] + kinds[2] > 0, "surface kinds covered: {kinds:?}");
}

/// The volume a closed welded mesh encloses (the divergence theorem over its triangles).
fn enclosed_volume(w: &WeldedMesh) -> f64 {
    w.triangles
        .iter()
        .map(|t| {
            let [a, b, c] = t.map(|i| w.positions[i as usize]);
            dot([a.x, a.y, a.z], cross([b.x, b.y, b.z], [c.x, c.y, c.z])) / 6.0
        })
        .sum()
}

/// #24520: a box on the mesh path with its planar faces compact is the 12 triangles of its six
/// rectangles (each face two triangles on its four corners, no interior point, no node past an
/// edge's ends), closed and of its exact volume. The default path keeps its shaped faces: more
/// triangles, the same volume.
#[test]
fn a_box_with_compact_planar_faces_is_twelve_triangles() {
    let b = record(&make_box([0.0; 3], [20.0, 10.0, 5.0]).expect("box"));
    let size = (det::powi(20f64, 2) + det::powi(10f64, 2) + det::powi(5f64, 2)).sqrt();
    let spec = MeshSpec::chord(size * 2e-4);
    let (plan, stats) = crate::mesh_with_planar(&b, &spec, PlanarFaces::Compact, size, None).expect("compact");
    // each face is counted once, by the fill that meshed it (#29115 review: it was counted twice)
    assert_eq!((stats.planar, stats.structured, stats.delaunay), (6, 0, 0));
    let (w, refused) = plan.welded().expect("welded");
    assert!(refused.is_empty(), "{refused:?}");
    assert_eq!((w.triangles.len(), w.positions.len()), (12, 8));
    assert_closed(&w, "compact box");
    assert!((enclosed_volume(&w) - 1000.0).abs() < 1e-9, "{}", enclosed_volume(&w));
    let (shaped, _) = meshed(&b, &spec, size, None);
    let (w, _) = shaped.welded().expect("welded");
    assert!(w.triangles.len() > 12, "the default path shapes the faces: {}", w.triangles.len());
    assert!((enclosed_volume(&w) - 1000.0).abs() < 1e-9);
}

/// #24520: a compact cap is its boundary's nodes alone. A cylinder's two discs, their rims
/// sampled finely, are fanned without one interior point (the flat fill's refinement towards 15
/// degrees would add some to such slivers): every node of a disc lies on its rim, and each disc
/// has two triangles fewer than its rim has nodes.
#[test]
fn a_compact_disc_is_its_rims_nodes_alone() {
    let b = record(&make_cylinder([0.0; 3], 10.0, 5.0).expect("cylinder"));
    let size = (det::powi(20f64, 2) + det::powi(20f64, 2) + det::powi(5f64, 2)).sqrt();
    let spec = MeshSpec::chord(size * 1e-5);
    let (plan, _) = crate::mesh_with_planar(&b, &spec, PlanarFaces::Compact, size, None).expect("compact");
    let (w, refused) = plan.welded().expect("welded");
    assert!(refused.is_empty(), "{refused:?}");
    assert_closed(&w, "compact cylinder");
    let discs: Vec<u32> = (0..b.faces.len() as u32).filter(|&f| matches!(b.faces[f as usize].surface, brep::Surface::Plane { .. })).collect();
    assert_eq!(discs.len(), 2);
    for f in discs {
        let mut nodes = std::collections::BTreeSet::new();
        let mut triangles = 0;
        for (t, face) in w.triangles.iter().zip(&w.tri_face) {
            if *face != f {
                continue;
            }
            triangles += 1;
            for &i in t {
                let p = w.positions[i as usize];
                let r = (p.x * p.x + p.y * p.y).sqrt();
                assert!((r - 10.0).abs() < 1e-6, "disc {f}: a node at radius {r}");
                nodes.insert(i);
            }
        }
        assert!(nodes.len() > 16, "disc {f}: {} rim nodes", nodes.len());
        assert_eq!(triangles + 2, nodes.len(), "disc {f}");
    }
}

/// #24520: a flat face that is a spline, not a plane, is shaped in compact mode as every curved
/// face is, at the side every such face takes: the box with its top face a bilinear spline on the
/// same plane meshes closed, of its exact volume, and no face is reported short of its shape for
/// lack of seeds (an infinite side gave the shaped fill no lattice, and the face was named
/// stopped at `ShapeLimit::Seeds`).
#[test]
fn a_flat_spline_face_is_shaped_in_compact_mode_as_a_curved_face() {
    let mut b = record(&make_box([0.0; 3], [20.0, 10.0, 5.0]).expect("box"));
    let top = b
        .faces
        .iter()
        .position(|f| matches!(f.surface, brep::Surface::Plane { origin, .. } if origin[2] == 5.0))
        .expect("the top face");
    let brep::Surface::Plane { origin, u_axis, v_axis } = b.faces[top].surface.clone() else { unreachable!() };
    // linear in each parameter over [-100, 100]: the plane's own (u, v), so the trims still fit
    let at = |u: f64, v: f64| [0, 1, 2].map(|i| origin[i] + u * u_axis[i] + v * v_axis[i]);
    b.faces[top].surface = brep::Surface::Spline {
        u_knots: vec![-100.0, -100.0, 100.0, 100.0],
        v_knots: vec![-100.0, -100.0, 100.0, 100.0],
        points: vec![vec![at(-100.0, -100.0), at(-100.0, 100.0)], vec![at(100.0, -100.0), at(100.0, 100.0)]],
    };
    let size = (det::powi(20f64, 2) + det::powi(10f64, 2) + det::powi(5f64, 2)).sqrt();
    let spec = MeshSpec::chord(size * 2e-4);
    let (plan, stats) = crate::mesh_with_planar(&b, &spec, PlanarFaces::Compact, size, None).expect("compact");
    assert!(!stats.unshaped.iter().any(|u| u.limits.contains(&crate::ShapeLimit::Seeds)), "{:?}", stats.unshaped);
    let (w, refused) = plan.welded().expect("welded");
    assert!(refused.is_empty(), "{refused:?}");
    assert_closed(&w, "box with a spline top");
    assert!((enclosed_volume(&w) - 1000.0).abs() < 1e-6, "{}", enclosed_volume(&w));
}

/// #24520: compact planar faces beside curved ones: the plate with a ball sunk into it. The
/// curved faces are meshed as on the default path (the same triangles, face by face), the plate's
/// faces take fewer, and the mesh is closed: the edges the ball shares with the plate keep the
/// ball's nodes.
#[test]
fn compact_planar_faces_beside_a_curved_one_keep_the_mesh_closed() {
    let (b, size) = sunk_ball();
    let spec = MeshSpec::chord(size * 2e-4);
    let (compact, _) = crate::mesh_with_planar(&b, &spec, PlanarFaces::Compact, size, None).expect("compact");
    let (shaped, _) = meshed(&b, &spec, size, None);
    let (wc, refused) = compact.welded().expect("welded");
    assert!(refused.is_empty(), "{refused:?}");
    assert_closed(&wc, "compact sunk ball");
    let (ws, _) = shaped.welded().expect("welded");
    let per_face = |w: &WeldedMesh| {
        let mut n: BTreeMap<u32, usize> = BTreeMap::new();
        for f in &w.tri_face {
            *n.entry(*f).or_default() += 1;
        }
        n
    };
    let (nc, ns) = (per_face(&wc), per_face(&ws));
    let curved: Vec<u32> = (0..b.faces.len() as u32).filter(|&f| !matches!(b.faces[f as usize].surface, brep::Surface::Plane { .. })).collect();
    assert!(!curved.is_empty());
    for f in &curved {
        assert_eq!(nc.get(f), ns.get(f), "curved face {f}");
    }
    assert!(wc.triangles.len() < ws.triangles.len(), "{} against {}", wc.triangles.len(), ws.triangles.len());
    let (vc, vs) = (enclosed_volume(&wc), enclosed_volume(&ws));
    assert!((vc - vs).abs() < 1e-6 * vs, "{vc} against {vs}");
}

/// Face `face` on the bilinear patch of its plane over `domain`, a rational spline with the
/// plane's own (u, v), so its pcurves stay as they are.
fn on_a_patch(face: &mut brep::Face, domain: [[f64; 2]; 2]) {
    let (plane, _) = super::surface::eval_surface(&face.surface, domain).expect("a plane");
    let corner = |u: f64, v: f64| {
        let p = plane.derivs(u, v).map(crate::vec::k3).expect("evaluates").0;
        [p.x, p.y, p.z, 1.0]
    };
    let [[u0, u1], [v0, v1]] = domain;
    face.domain = domain;
    face.surface = brep::Surface::RationalSpline {
        u_knots: vec![u0, u0, u1, u1],
        v_knots: vec![v0, v0, v1, v1],
        homogeneous: vec![vec![corner(u0, v0), corner(u0, v1)], vec![corner(u1, v0), corner(u1, v1)]],
    };
}

fn straight([t0, t1]: [f64; 2], from: [f64; 2], to: [f64; 2]) -> brep::Curve2 {
    brep::Curve2::Spline { knots: vec![t0, t0, t1, t1], points: vec![from, to] }
}

/// The mesh of `b`, a box of 10 x 20 x 30 with something of no volume added: closed, and the
/// box's volume.
fn meshes_as_the_box(b: &brep::Brep, what: &str) -> WeldedMesh {
    let (plan, _) = meshed(b, &MeshSpec::chord(0.01), 1400f64.sqrt(), None);
    let (w, refused) = plan.welded().unwrap();
    assert!(refused.is_empty(), "{what}: {refused:?}");
    assert_closed(&w, what);
    let volume = enclosed_volume(&w);
    assert!((volume - 6000.0).abs() < 1e-6, "{what}: volume {volume}");
    w
}

/// A box whose edge is two straight edges between the same two vertices with a sliver face
/// between them, 0.02 mm wide at one end, where that vertex's tolerance takes in its short side
/// (a STEP file's sliver faces, imported). A straight edge's nodes lie evenly between its
/// vertices, so both edges have the same ones and every triangle of the sliver has two corners
/// on one point: the body was refused ("triangulation does not follow the boundary"). The
/// sliver has no triangles, and the faces either side of it meet along the edges' nodes.
#[test]
fn a_sliver_between_two_lines_on_the_same_vertices_meshes_closed() {
    const GAP: f64 = 0.02;
    for patch in [false, true] {
        let what = if patch { "a rational spline sliver" } else { "a plane sliver" };
        let mut b = record(&make_box([0.0; 3], [10.0, 20.0, 30.0]).expect("box"));
        let sliver = b.faces.len() as u32;
        let twin = b.edges.len() as u32;
        let first = b.edges[0].clone();
        let [p, q] = first.vertices.map(|v| b.vertices[v as usize].point).map(|[x, y, z]| P::new(x, y, z));
        let length = length(sub(q, p));
        let along = (q - p) * (1.0 / length);
        let across = if along.x.abs() < 0.5 { P::new(1.0, 0.0, 0.0) } else { P::new(0.0, 1.0, 0.0) };
        let xyz = |p: P| [p.x, p.y, p.z];
        b.vertices[first.vertices[1] as usize].tolerance = GAP;
        // The second edge, in the place of the first on the second of its faces.
        let moved = first.uses[1];
        let used = |face: u32, position: u32, upper: bool| brep::EdgeUseRef { face, r#loop: 0, position, upper };
        let brep::Loop::Edges { edges } = &mut b.faces[moved.face as usize].loops[moved.r#loop as usize] else { panic!("edges") };
        edges[moved.position as usize].edge = twin;
        b.edges[0].uses[1] = used(sliver, 0, false);
        b.edges.push(brep::Edge {
            curve: brep::Curve::Line { start: xyz(p), end: xyz(q + across * GAP) },
            nurbs: None,
            interval: [0.0, 1.0],
            uses: vec![moved, used(sliver, 1, true)],
            ..first.clone()
        });
        let brep::Loop::Edges { edges } = &mut b.faces[moved.face as usize].loops[moved.r#loop as usize] else { panic!("edges") };
        // That face's pcurve of it, on the second edge's interval.
        let brep::Curve2::Spline { knots, points } = &*edges[moved.position as usize].pcurve else { panic!("a line's pcurve") };
        assert_eq!((knots.len(), points.len()), (4, 2));
        edges[moved.position as usize].pcurve = straight([0.0, 1.0], points[0], points[1]).into();
        let mut face = brep::Face {
            surface: brep::Surface::Plane { origin: xyz(p), u_axis: xyz(along), v_axis: xyz(across) },
            nurbs: None,
            domain: [[0.0, length], [0.0, GAP]],
            loops: vec![brep::Loop::Edges {
                edges: vec![
                    brep::OrientedEdge { edge: 0, forward: true, pcurve: straight(first.interval, [0.0, 0.0], [length, 0.0]).into() },
                    brep::OrientedEdge { edge: twin, forward: false, pcurve: straight([0.0, 1.0], [0.0, 0.0], [length, GAP]).into() },
                ],
            }],
        };
        if patch {
            on_a_patch(&mut face, [[0.0, length], [0.0, GAP]]);
        }
        b.faces.push(face);
        let Some(brep::Shell::Faces { faces, .. }) = b.shells.first_mut() else { panic!("a shell of faces") };
        faces.push(brep::OrientedFace { face: sliver, forward: true });
        let w = meshes_as_the_box(&b, what);
        assert!(!w.tri_face.contains(&sliver), "{what}: no area in space");
    }
}

/// A box with a face whose loop runs out from a corner, away from the face, and straight back (a
/// seam line a STEP file keeps past the face's trim): the line has the face on neither side, so
/// no triangle, and the body was refused ("triangulation does not follow the boundary").
#[test]
fn a_line_run_out_of_a_face_and_back_bounds_nothing() {
    for patch in [false, true] {
        let what = if patch {
            "a rational spline face"
        } else {
            "a plane face"
        };
        let (b, _, _) = box_with_retraced_line([0.1; 2], patch);
        let _ = meshes_as_the_box(&b, what);
    }
}

fn box_with_retraced_line(fraction: [f64; 2], patch: bool) -> (brep::Brep, [f64; 3], [f64; 3]) {
    let mut b = record(&make_box([0.0; 3], [10.0, 20.0, 30.0]).expect("box"));
    let (spur, tip) = (b.edges.len() as u32, b.vertices.len() as u32);
    let face = &mut b.faces[0];
    let (plane, _) = super::surface::eval_surface(&face.surface, face.domain).expect("a plane");
    let [[u0, u1], [v0, v1]] = face.domain;
    let brep::Loop::Edges { edges } = &mut face.loops[0] else {
        panic!("edges")
    };
    let (next, last) = (&edges[0], edges.last().expect("four edges"));
    // Each use's ends in (u, v), in the loop's order.
    let ends = |oe: &brep::OrientedEdge| {
        let brep::Curve2::Spline { points, .. } = &*oe.pcurve else {
            panic!("a line's pcurve")
        };
        let (a, b) = (points[0], *points.last().expect("points"));
        if oe.forward { (a, b) } else { (b, a) }
    };
    let ((corner, after), (before, _)) = (ends(next), ends(last));
    let corner_vertex = b.edges[next.edge as usize].vertices[usize::from(!next.forward)];
    let out = [0, 1].map(|d| corner[d] + fraction[d] * (2.0 * corner[d] - before[d] - after[d]));
    let at = |q: [f64; 2]| {
        let p = plane.derivs(q[0], q[1]).map(crate::vec::k3).expect("evaluates").0;
        [p.x, p.y, p.z]
    };
    let run = |forward| brep::OrientedEdge {
        edge: spur,
        forward,
        pcurve: straight([0.0, 1.0], corner, out).into(),
    };
    edges.splice(0..0, [run(true), run(false)]);
    let used = |position, upper| brep::EdgeUseRef {
        face: 0,
        r#loop: 0,
        position,
        upper,
    };
    b.edges.push(brep::Edge {
        curve: brep::Curve::Line {
            start: at(corner),
            end: at(out),
        },
        nurbs: None,
        interval: [0.0, 1.0],
        vertices: [corner_vertex, tip],
        uses: vec![used(0, false), used(1, true)],
        ..b.edges[0].clone()
    });
    b.vertices.push(brep::Vertex {
        point: at(out),
        ..b.vertices[0].clone()
    });
    let start = at(corner);
    let tip = at(out);
    let (du, dv) = (u1 - u0, v1 - v0);
    let wide = [[u0 - du, u1 + du], [v0 - dv, v1 + dv]];
    b.faces[0].domain = wide;
    if patch {
        on_a_patch(&mut b.faces[0], wide);
    }
    (b, start, tip)
}

/// A slit inside the face that no triangle follows is missing, not outside it.
#[test]
fn a_slit_inside_a_face_needs_its_triangles() {
    let fixed = |uvs: &[[f64; 2]]| {
        uvs.iter()
            .map(|q| Vec3::new(q[0], q[1], 0.0))
            .collect::<Vec<_>>()
    };
    let square = [[0.0, 0.0], [4.0, 0.0], [4.0, 4.0], [0.0, 4.0]];
    for (tip, follows) in [([1.0, 1.5], false), ([-1.0, -1.5], true)] {
        // The square's loop from its corner, run out to `tip` and back first.
        let uvs: Vec<[f64; 2]> = [square[0], tip].into_iter().chain(square).collect();
        let ranges = [std::ops::Range {
            start: 0,
            end: uvs.len(),
        }];
        assert_eq!(
            super::closed_boundary(&ranges, &fixed(&uvs), &uvs, &[[0, 3, 4], [0, 4, 5]]),
            follows,
            "a slit to {tip:?}"
        );
    }
}

/// The straight generators add no sag. Each pair of matching rim segments bounds
/// one quadrilateral, hence two wall triangles regardless of the pin's length.
#[test]
fn chord_only_cylinder_joins_matching_rims_without_axial_rows() {
    let faces = FaceModes { planar: PlanarFaces::Compact, curved: CurvedFaces::Chord };
    let spec = MeshSpec::chord(0.01);
    let radius = 2.2;
    for height in [5.0_f64, 20.0, 50.0, 100.0] {
        let b = record(&make_cylinder([0.0; 3], radius, height).expect("pin"));
        let size = (height * height + 8.0 * radius * radius).sqrt();
        let (plan, _) = crate::mesh_with_planar(&b, &spec, faces, size, None).expect("chord");
        let (w, refused) = plan.welded().expect("welded");
        assert!(refused.is_empty(), "{refused:?}");
        assert_closed(&w, "pin");
        let rim = w.positions.iter().filter(|p| p.z == 0.0).count();
        let mut walls = 0;
        for (t, &f) in w.triangles.iter().zip(&w.tri_face) {
            if !matches!(b.faces[f as usize].surface, brep::Surface::Cylinder { .. }) {
                continue;
            }
            walls += 1;
            let [a, b, c] = t.map(|i| {
                let p = w.positions[i as usize];
                [p.x, p.y, 0.0]
            });
            // A strip projects onto its rim chord. Its nearest point to the axis
            // sets the largest inward deviation, and its farthest is a corner.
            let nearest = segment_distance(a, b).min(segment_distance(b, c)).min(segment_distance(c, a));
            assert!(radius - nearest <= spec.chord);
            assert!(norm(a).max(norm(b)).max(norm(c)) - radius <= spec.chord);
        }
        assert_eq!(walls, 2 * rim, "pin height {height}");
    }
}

#[test]
fn chord_only_cylinder_respects_requested_side_lengths() {
    let b = record(&make_cylinder([0.0; 3], 2.2, 5.0).expect("pin"));
    let faces = FaceModes { planar: PlanarFaces::Compact, curved: CurvedFaces::Chord };
    let size = (5.0_f64 * 5.0 + 2.0 * 4.4 * 4.4).sqrt();
    let limit = 0.5;
    let field = |_: P| limit;
    let spec = MeshSpec::chord(0.01);
    for (spec, local) in [(MeshSpec { size: Some(limit), ..spec }, false), (spec, true)] {
        let (plan, _) = crate::mesh_with_planar(&b, &spec, faces, size, if local { Some(&field) } else { None }).expect("sized");
        let (w, refused) = plan.welded().expect("welded");
        assert!(refused.is_empty());
        assert_closed(&w, "sized pin");
        for (t, &f) in w.triangles.iter().zip(&w.tri_face) {
            if matches!(b.faces[f as usize].surface, brep::Surface::Cylinder { .. }) {
                let [a, b, c] = t.map(|i| w.positions[i as usize]);
                for (p, q) in [(a, b), (b, c), (c, a)] {
                    assert!(length(sub(p, q)) <= 1.5 * limit);
                }
            }
        }
    }
}

/// #25950: `CurvedFaces::Chord` meshes a curved face to the chord alone. A sheet 0.75 mm thick
/// bent about 10 degrees at radius 600, 90 long (the reporter's roof sheet, smaller): its long
/// planar sides are strips 0.75 wide, sharp triangles on boundary nodes alone, which make the
/// shaping split the sides they share with the walls round after round, and the walls take every
/// node. To the chord alone the walls take under half those triangles, each facet within the
/// chord asked of its cylinder (measured at its deepest point: 0.0260 against the chord 0.0274;
/// the shaped mesh's facets reach 0.0254, so the chord mesh is not held to those), the planar
/// faces the same count as shaped, the mesh closed and of the same volume within the chord's band.
#[test]
fn curved_faces_to_the_chord_alone_take_far_fewer_triangles_within_the_chord() {
    let outer = make_cylinder([0.0; 3], 600.75, 90.0).expect("outer");
    let inner = make_cylinder([0.0, 0.0, -1.0], 600.0, 92.0).expect("inner");
    let tube = boolean(outer, inner, BooleanOp::Subtract).expect("cut").expect("a tube");
    let wedge = make_box([0.0, 0.0, 0.0], [601.0, 104.0, 90.0]).expect("wedge");
    let sheet = boolean(tube, wedge, BooleanOp::Intersect).expect("cut").expect("a sheet");
    let b = record(&sheet);
    let size = (det::powi(10.0f64, 2) + det::powi(104.0f64, 2) + det::powi(90.0f64, 2)).sqrt();
    let spec = MeshSpec::chord(size * 2e-4);
    let (shaped, _) = meshed(&b, &spec, size, None);
    let faces = FaceModes { planar: PlanarFaces::Shaped, curved: CurvedFaces::Chord };
    let (chord, _) = crate::mesh_with_planar(&b, &spec, faces, size, None).expect("chord");
    let (wc, refused) = chord.welded().expect("welded");
    assert!(refused.is_empty(), "{refused:?}");
    assert_closed(&wc, "chord-only sheet");
    let (ws, _) = shaped.welded().expect("welded");
    let walls: Vec<u32> = (0..b.faces.len() as u32).filter(|&f| !matches!(b.faces[f as usize].surface, brep::Surface::Plane { .. })).collect();
    assert_eq!(walls.len(), 2, "the tube's two walls");
    let count = |w: &WeldedMesh, curved: bool| w.tri_face.iter().filter(|f| walls.contains(f) == curved).count();
    // the farthest any point of a wall facet stands off its own cylinder (#30363 review: the
    // centroid does not bound it). The radius from the axis is convex over the facet, so its
    // largest is at a corner. Its least is at the projected facet's point nearest the axis,
    // which lies on one of its three projected sides, since the axis is outside the facet's
    // projection: so the sides are measured, which also holds where the projection is a
    // segment (two corners one above the other, as on a wall's vertical side), where a
    // triangle's closest point would divide by zero. The facet's cylinder is the one its
    // corners lie on.
    let off = |w: &WeldedMesh| {
        w.triangles
            .iter()
            .zip(&w.tri_face)
            .filter(|(_, f)| walls.contains(f))
            .map(|(t, _)| {
                let [a, b, c] = t.map(|i| {
                    let v = w.positions[i as usize];
                    [v.x, v.y, 0.0]
                });
                let radius = if (norm(a) - 600.0).abs() < (norm(a) - 600.75).abs() { 600.0 } else { 600.75 };
                let nearest = segment_distance(a, b).min(segment_distance(b, c)).min(segment_distance(c, a));
                assert!(nearest.is_finite(), "facet {a:?} {b:?} {c:?}");
                let farthest = norm(a).max(norm(b)).max(norm(c));
                (radius - nearest).max(farthest - radius)
            })
            .fold(0.0_f64, f64::max)
    };
    let (walls_chord, walls_shaped) = (count(&wc, true), count(&ws, true));
    // measured: 1410 to the chord against 2232 shaped (3878 while a face shaped again and again
    // started from its lattice each round and split its sides at other places)
    assert!(3 * walls_chord <= 2 * walls_shaped, "walls: {walls_chord} to the chord against {walls_shaped} shaped");
    assert_eq!(count(&wc, false), count(&ws, false), "the planar faces are meshed as shaped");
    // within the chord asked, as the shaped mesh is
    assert!(off(&wc) <= spec.chord * 1.0001, "{} past the chord {}", off(&wc), spec.chord);
    assert!(off(&ws) <= spec.chord * 1.0001, "shaped {} past the chord {}", off(&ws), spec.chord);
    let (vc, vs) = (enclosed_volume(&wc), enclosed_volume(&ws));
    // each wall's facets stand within the chord of it: the volumes differ by less than that band
    assert!((vc - vs).abs() < spec.chord * 2.0 * 105.0 * 90.0, "{vc} against {vs}");
}

/// #30363 review: a sphere's pole rings to the chord alone. Shaped, each pole's ring takes its
/// segments from the 25 degree angle; to the chord alone it asks for no angle, so it starts at a
/// quarter turn a segment and is divided only where a chord sags past the tolerance: fewer
/// triangles meet each pole, every facet still within the chord of the sphere, the mesh closed.
#[test]
fn a_sphere_s_pole_rings_to_the_chord_alone_take_fewer_segments() {
    let b = record(&make_sphere([0.0; 3], 10.0).expect("sphere"));
    let spec = MeshSpec::chord(0.05);
    let size = 20.0 * 3f64.sqrt();
    let (shaped, _) = meshed(&b, &spec, size, None);
    let faces = FaceModes { planar: PlanarFaces::Shaped, curved: CurvedFaces::Chord };
    let (chord, _) = crate::mesh_with_planar(&b, &spec, faces, size, None).expect("chord");
    let (wc, refused) = chord.welded().expect("welded");
    assert!(refused.is_empty(), "{refused:?}");
    assert_closed(&wc, "chord-only sphere");
    let (ws, _) = shaped.welded().expect("welded");
    // the triangles with a corner at a pole (z = +-10)
    let at_poles = |w: &WeldedMesh| {
        w.triangles.iter().filter(|t| t.iter().any(|&i| (w.positions[i as usize].z.abs() - 10.0).abs() < 1e-9)).count()
    };
    let (pc, ps) = (at_poles(&wc), at_poles(&ws));
    assert!(pc > 0 && pc < ps, "{pc} triangles at the poles to the chord against {ps} shaped");
    // Each facet's deepest point inside the sphere is its point nearest the centre (the centroid
    // need not be): within the chord of the sphere.
    for t in &wc.triangles {
        let [a, b, c] = t.map(|i| {
            let q = wc.positions[i as usize];
            [q.x, q.y, q.z]
        });
        let r = norm(closest_on_triangle([0.0; 3], a, b, c));
        assert!(10.0 - r <= spec.chord * 1.0001, "a facet {} off the sphere", 10.0 - r);
    }
}

fn sub3([px, py, pz]: [f64; 3], [qx, qy, qz]: [f64; 3]) -> [f64; 3] {
    [px - qx, py - qy, pz - qz]
}

fn dot3([px, py, pz]: [f64; 3], [qx, qy, qz]: [f64; 3]) -> f64 {
    px * qx + py * qy + pz * qz
}

fn norm(p: [f64; 3]) -> f64 {
    dot3(p, p).sqrt()
}

/// How far the origin is from the segment `p`..`q` (a point where they coincide).
fn segment_distance(p: [f64; 3], q: [f64; 3]) -> f64 {
    let d = sub3(q, p);
    let len2 = dot3(d, d);
    // the foot's place along the side, kept on it (written out: solidcore keeps off `clamp`,
    // which panics on a NaN bound)
    let t = if len2 > 0.0 { -dot3(p, d) / len2 } else { 0.0 };
    #[allow(clippy::manual_clamp)]
    let along = if t <= 0.0 {
        0.0
    } else if t >= 1.0 {
        1.0
    } else {
        t
    };
    let [px, py, pz] = p;
    let [dx, dy, dz] = d;
    norm([px + along * dx, py + along * dy, pz + along * dz])
}

/// The point of triangle `abc` nearest `p`, by the Voronoi regions of its corners, edges and
/// face (Ericson, Real-Time Collision Detection, 2005, section 5.1.5).
fn closest_on_triangle(p: [f64; 3], a: [f64; 3], b: [f64; 3], c: [f64; 3]) -> [f64; 3] {
    let at = |[ux, uy, uz]: [f64; 3], s: f64, [wx, wy, wz]: [f64; 3]| [ux + s * wx, uy + s * wy, uz + s * wz];
    let (ab, ac, ap) = (sub3(b, a), sub3(c, a), sub3(p, a));
    let (d1, d2) = (dot3(ab, ap), dot3(ac, ap));
    if d1 <= 0.0 && d2 <= 0.0 {
        return a;
    }
    let bp = sub3(p, b);
    let (d3, d4) = (dot3(ab, bp), dot3(ac, bp));
    if d3 >= 0.0 && d4 <= d3 {
        return b;
    }
    let vc = d1 * d4 - d3 * d2;
    if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 {
        return at(a, d1 / (d1 - d3), ab);
    }
    let cp = sub3(p, c);
    let (d5, d6) = (dot3(ab, cp), dot3(ac, cp));
    if d6 >= 0.0 && d5 <= d6 {
        return c;
    }
    let vb = d5 * d2 - d1 * d6;
    if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
        return at(a, d2 / (d2 - d6), ac);
    }
    let va = d3 * d6 - d5 * d4;
    if va <= 0.0 && d4 - d3 >= 0.0 && d5 - d6 >= 0.0 {
        return at(b, (d4 - d3) / ((d4 - d3) + (d5 - d6)), sub3(c, b));
    }
    let denom = 1.0 / (va + vb + vc);
    at(at(a, vb * denom, ab), vc * denom, ac)
}

/// The same run into the face is a slit, so the mesh keeps two triangles along its tip.
#[test]
fn an_interior_retraced_line_has_two_sides() {
    for patch in [false, true] {
        let what = if patch {
            "a rational spline face"
        } else {
            "a plane face"
        };
        let (b, corner, tip) = box_with_retraced_line([-0.1, -0.17], patch);
        let w = meshes_as_the_box(&b, what);
        let [x, y, z] = corner;
        let corner = P::new(x, y, z);
        let [x, y, z] = tip;
        let tip = P::new(x, y, z);
        let backwards = sub(corner, tip);
        let mut uses = 0;
        for (tri, face) in w.triangles.iter().zip(&w.tri_face) {
            if *face != 0 {
                continue;
            }
            for at in 0..3 {
                let a = w.positions[tri[at] as usize];
                let b = w.positions[tri[(at + 1) % 3] as usize];
                let other = if length(sub(a, tip)) < 1e-9 {
                    b
                } else if length(sub(b, tip)) < 1e-9 {
                    a
                } else {
                    continue;
                };
                let direction = sub(other, tip);
                if length(cross(direction, backwards)) < 1e-9 && dot(direction, backwards) > 0.0 {
                    uses += 1;
                }
            }
        }
        assert_eq!(
            uses, 2,
            "{what}: both sides of the interior edge end at its tip"
        );
    }
}

/// #20804: shared builder for the 15-face thin planar crescent solid used across crescent
/// tessellation regression tests.
fn thin_planar_crescent_brep() -> (brep::Brep, f64) {
    use solidcore_ops::make_cone;
    use solidcore_ops::prism::extrude_planar_regions;
    use solidcore_record::{Loop2, Plane, Region2, Seg2, Vec2};

    let (a, through, c) = (Vec2::new(30.0, 15.0), Vec2::new(28.5355551, 18.5355551), Vec2::new(25.0, 20.0));
    let denom = 2.0 * (a.x * (through.y - c.y) + through.x * (c.y - a.y) + c.x * (a.y - through.y));
    let (a2, t2, c2) = (a.x * a.x + a.y * a.y, through.x * through.x + through.y * through.y, c.x * c.x + c.y * c.y);
    let ux = (a2 * (through.y - c.y) + t2 * (c.y - a.y) + c2 * (a.y - through.y)) / denom;
    let uy = (a2 * (c.x - through.x) + t2 * (a.x - c.x) + c2 * (through.x - a.x)) / denom;
    let center = Vec2::new(ux, uy);
    let radius = ((a.x - ux) * (a.x - ux) + (a.y - uy) * (a.y - uy)).sqrt();
    let ang = |q: Vec2| det::atan2(q.y - center.y, q.x - center.x);
    let ccw_span = |from: f64, to: f64| (to - from).rem_euclid(std::f64::consts::TAU);
    let start = ang(a);
    let ccw = ccw_span(start, ang(through)) < ccw_span(start, ang(c));
    let sweep = if ccw { ccw_span(start, ang(c)) } else { -ccw_span(ang(c), start) };

    let profile = Region2 {
        outer: Loop2 {
            segs: vec![
                Seg2::Line { a: Vec2::new(0.0, 0.0), b: Vec2::new(30.0, 0.0) },
                Seg2::Line { a: Vec2::new(30.0, 0.0), b: a },
                Seg2::Arc { center, radius, start, sweep },
                Seg2::Line { a: c, b: Vec2::new(0.0, 20.0) },
                Seg2::Line { a: Vec2::new(0.0, 20.0), b: Vec2::new(0.0, 0.0) },
            ],
        },
        holes: Vec::new(),
    };
    let block = extrude_planar_regions(&Plane::YZ, &[profile], 0.0, 91.0).expect("extrude block");
    let cutter = make_box([15.0, 22.0, 17.0], [10.0, 13.0, 8.0]).expect("cutter box");
    let cone1 = make_cone([0.0, 0.0, 0.0], 5.0, 0.0, 3.0).expect("cone 1");
    cone1.transform(&[[0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [1.0, 0.0, 0.0, 0.0], [15.0, 25.0, 15.0, 1.0]]).expect("move cone 1");
    let cutter = boolean(cutter, cone1, BooleanOp::Subtract).expect("cut cone 1").expect("cutter after cone 1");
    let cone2 = make_cone([0.0, 0.0, 0.0], 5.0, 0.0, 3.0).expect("cone 2");
    cone2.transform(&[[0.0, -1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [-1.0, 0.0, 0.0, 0.0], [25.0, 25.0, 15.0, 1.0]]).expect("move cone 2");
    let cutter = boolean(cutter, cone2, BooleanOp::Subtract).expect("cut cone 2").expect("cutter after cone 2");
    let solid = boolean(block, cutter, BooleanOp::Subtract).expect("cut block").expect("solid");

    let brep = record(&solid);
    assert_eq!(brep.faces.len(), 15, "expected thin crescent cut geometry with 15 faces");
    let (mut min, mut max) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
    for v in &brep.vertices {
        for k in 0..3 {
            min[k] = min[k].min(v.point[k]);
            max[k] = max[k].max(v.point[k]);
        }
    }
    let size = ((max[0] - min[0]) * (max[0] - min[0]) + (max[1] - min[1]) * (max[1] - min[1]) + (max[2] - min[2]) * (max[2] - min[2])).sqrt();
    (brep, size)
}

/// Check consistent outward winding: positive signed enclosed volume and no triangle facing
/// opposite its surface normals (allowing floating-point roundoff around zero for constant-axis
/// boundary chord triangles orthogonal to an extruded cylinder's normal).
fn assert_outward_normals(mesh: &Mesh, welded: &WeldedMesh, what: &str) {
    let vol = enclosed_volume(welded);
    assert!(vol > 0.0, "{what}: expected positive outward volume, got {vol}");
    for (t, f) in mesh.triangles.iter().zip(&mesh.tri_face) {
        let [a, b, c] = corners(mesh, t);
        let facet = cross(sub(b, a), sub(c, a));
        let n = t
            .iter()
            .map(|&i| mesh.normals[i as usize])
            .fold([0.0; 3], |s, n| [s[0] + n.x, s[1] + n.y, s[2] + n.z]);
        let scale = (dot(facet, facet) * dot(n, n)).sqrt();
        assert!(
            dot(facet, n) >= -1e-6 * scale,
            "{what}: triangle {t:?} of face {f} faces opposite its surface normal: facet {facet:?}, surface {n:?}"
        );
    }
}

/// #20804: a solid whose boolean cut leaves a thin planar crescent (where opposite boundary sides
/// snap onto an exterior slit across a narrow band of chords) must mesh closed without boundary
/// refusals across the affected chords (`0.0044`, `0.0051`, `0.0061`).
#[test]
fn thin_planar_crescent_meshes_without_boundary_refusal() {
    let (brep, size) = thin_planar_crescent_brep();
    let chord = 0.0061;
    let (plan, stats) = meshed(&brep, &MeshSpec::chord(chord), size, None);
    assert!(stats.unmeshed.is_empty(), "chord {chord}: {:?}", stats.unmeshed);
    let (mesh, refused) = plan.evaluate();
    assert!(refused.is_empty(), "chord {chord}: {refused:?}");
    let (welded, refused) = plan.welded().expect("welded");
    assert!(refused.is_empty(), "chord {chord} welded: {refused:?}");
    assert_closed(&welded, &format!("thin planar crescent at chord {chord}"));
    assert_outward_normals(&mesh, &welded, &format!("thin planar crescent at chord {chord}"));
}

/// #20804: the same thin planar crescent solid on `PlanarFaces::Shaped` at chord `0.012` must
/// resolve inside-out pinched tip lobes in `untangle` so every triangle has consistent outward
/// winding with zero inverted edges.
#[test]
fn thin_planar_crescent_shaped_chord_0012_has_consistent_winding() {
    let (brep, size) = thin_planar_crescent_brep();
    let chord = 0.012;
    let (plan, stats) = meshed(&brep, &MeshSpec::chord(chord), size, None);
    assert!(stats.unmeshed.is_empty(), "chord {chord}: {:?}", stats.unmeshed);
    let (mesh, refused) = plan.evaluate();
    assert!(refused.is_empty(), "chord {chord}: {refused:?}");
    let (welded, refused) = plan.welded().expect("welded");
    assert!(refused.is_empty(), "chord {chord} welded: {refused:?}");
    assert_closed(&welded, &format!("thin planar crescent at chord {chord}"));
    assert_outward_normals(&mesh, &welded, &format!("thin planar crescent at chord {chord}"));

    // Check exact bit-equality edge winding across the entire evaluated mesh too.
    let mut bit_map: BTreeMap<[u64; 3], u32> = BTreeMap::new();
    let mut bit_sides: BTreeMap<(u32, u32), (u32, u32)> = BTreeMap::new();
    let mut vertex_id = |p: P| -> u32 {
        let key = [(p.x + 0.0).to_bits(), (p.y + 0.0).to_bits(), (p.z + 0.0).to_bits()];
        let next = bit_map.len() as u32;
        *bit_map.entry(key).or_insert(next)
    };
    for t in &mesh.triangles {
        let vs = t.map(|i| vertex_id(mesh.positions[i as usize]));
        for k in 0..3 {
            let (a, b) = (vs[k], vs[(k + 1) % 3]);
            let entry = bit_sides.entry((a.min(b), a.max(b))).or_default();
            if a < b {
                entry.0 += 1;
            } else {
                entry.1 += 1;
            }
        }
    }
    let bad = bit_sides.values().filter(|&&(fwd, bwd)| fwd != 1 || bwd != 1).count();
    assert_eq!(bad, 0, "chord {chord}: {bad} bit-welded edges lack balanced (1, 1) winding");
}

/// A thin three-sided corner patch with a pole, as an importer writes one: a rational spline of
/// degree 2 by 3, u across and v along, its side v = 1 one point, 1.18 mm from the base side v = 0
/// that is 0.11 mm wide, so at 0.1 mm from the pole the face is 0.01 mm wide. The sides u = 0 and
/// the base are straight; the side u = 1 is the iso-line only at its ends. A fitted trim does not
/// follow the iso-line where the face is narrower than the fit: its curve in (u, v) bends away to
/// u = 0.7 over the last tenth of the side and returns to u = 1 at the pole, as a pcurve fitted
/// to a curve nearer the pole than the surface's own parametrisation tells apart. `bump` lifts the
/// middle of the net out of the plane (0: the patch is flat). The side u = 1 is a polyline of 120
/// segments on the surface, so its curve and the face's boundary agree. One face, an open shell.
fn bent_pole_patch(bump: f64, bend: f64, skew: f64) -> brep::Brep {
    const SEGMENTS: usize = 120;
    let kv = [0.0, 0.0, 0.0, 0.0, 0.1, 0.1, 0.9, 0.9, 1.0, 1.0, 1.0, 1.0];
    // The net's columns at the knots' averages, so the sides u = 0 and u = 1 are straight and
    // run evenly along v.
    let g: Vec<f64> = (0..8).map(|j| (kv[j + 1] + kv[j + 2] + kv[j + 3]) / 3.0).collect();
    let (base0, base1, pole) = ([0.0, 0.0, 0.0], [0.0, 0.077, 0.083], [1.18, 0.058, 0.0]);
    let lerp = |p: [f64; 3], q: [f64; 3], t: f64| [p[0] + (q[0] - p[0]) * t, p[1] + (q[1] - p[1]) * t, p[2] + (q[2] - p[2]) * t];
    let mut hom = vec![vec![[0.0; 4]; 8]; 3];
    for j in 0..8 {
        let (p0, p2) = (lerp(base0, pole, g[j]), lerp(base1, pole, g[j]));
        let mut p1 = lerp(p0, p2, 0.5 + if j > 0 && j < 7 { skew } else { 0.0 });
        let inner = j > 0 && j < 7;
        if inner {
            p1[2] += bump * 4.0 * g[j] * (1.0 - g[j]);
        }
        let w = if inner { 0.85 } else { 1.0 };
        hom[0][j] = [p0[0], p0[1], p0[2], 1.0];
        hom[1][j] = [p1[0] * w, p1[1] * w, p1[2] * w, w];
        hom[2][j] = [p2[0], p2[1], p2[2], 1.0];
    }
    let ctrl: Vec<[f64; 4]> = (0..8).flat_map(|j| (0..3).map(move |i| (i, j))).map(|(i, j)| hom[i][j]).collect();
    let ku = vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
    let s = EvalSurface::nurbs([2, 3], [ku.clone(), kv.to_vec()], [3, 8], ctrl);
    let at = |u: f64, v: f64| {
        let p = s.derivs(u, v).map(crate::vec::k3).expect("evaluates").0;
        [p.x, p.y, p.z]
    };
    let dip = |v: f64| {
        let x = 1.0 - v;
        bend * if x < 0.11 { det::sin(std::f64::consts::FRAC_PI_2 * x / 0.11) } else { det::powi(1.0 - (x - 0.11) / 0.89, 2) }
    };
    let (corner0, corner1, tip) = (at(0.0, 0.0), at(1.0, 0.0), at(1.0, 1.0));
    let right: Vec<([f64; 2], [f64; 3])> = (0..=SEGMENTS)
        .map(|k| {
            let v = k as f64 / SEGMENTS as f64;
            let q = [1.0 - dip(v), v];
            (q, if k == 0 { corner1 } else if k == SEGMENTS { tip } else { at(q[0], q[1]) })
        })
        .collect();
    let mut right_knots = vec![0.0, 0.0];
    right_knots.extend((1..SEGMENTS).map(|k| k as f64));
    right_knots.extend([SEGMENTS as f64, SEGMENTS as f64]);
    let tol = 0.05;
    let edge = |curve: brep::Curve, interval: [f64; 2], vertices: [u32; 2], position: u32, forward: bool| brep::Edge {
        curve,
        nurbs: None,
        interval,
        vertices,
        tolerance: tol,
        uses: vec![brep::EdgeUseRef { face: 0, r#loop: 0, position, upper: !forward }],
    };
    let edges = vec![
        edge(brep::Curve::Line { start: corner0, end: corner1 }, [0.0, 1.0], [0, 1], 0, true),
        edge(brep::Curve::Polyline { points: right.iter().map(|r| r.1).collect() }, [0.0, SEGMENTS as f64], [1, 2], 1, true),
        edge(brep::Curve::Line { start: corner0, end: tip }, [0.0, 1.0], [0, 2], 2, false),
    ];
    let uses = vec![
        brep::OrientedEdge { edge: 0, forward: true, pcurve: straight([0.0, 1.0], [0.0, 0.0], [1.0, 0.0]).into() },
        brep::OrientedEdge { edge: 1, forward: true, pcurve: brep::Curve2::Spline { knots: right_knots, points: right.iter().map(|r| r.0).collect() }.into() },
        brep::OrientedEdge { edge: 2, forward: false, pcurve: straight([0.0, 1.0], [0.0, 0.0], [0.0, 1.0]).into() },
    ];
    brep::Brep {
        version: brep::VERSION,
        tolerance: tol,
        regions: vec![brep::Region { shells: vec![0], void: false }],
        shells: vec![brep::Shell::Faces { faces: vec![brep::OrientedFace { face: 0, forward: true }], wires: Vec::new() }],
        faces: vec![brep::Face {
            surface: brep::Surface::RationalSpline { u_knots: ku, v_knots: kv.to_vec(), homogeneous: hom },
            nurbs: None,
            domain: [[0.0, 1.0], [0.0, 1.0]],
            loops: vec![brep::Loop::Edges { edges: uses }],
        }],
        edges,
        vertices: vec![corner0, corner1, tip].into_iter().map(|point| brep::Vertex { point, tolerance: tol }).collect(),
    }
}

/// How far `p` is from `s` (mm): the nearest point of the patch found from the parameters `q` by
/// Gauss-Newton steps, kept on the domain.
fn distance_to_patch(s: &EvalSurface, p: [f64; 3], mut q: [f64; 2]) -> f64 {
    let at = |q: [f64; 2]| s.derivs(q[0], q[1]).map(crate::vec::k3).expect("evaluates");
    for _ in 0..60 {
        let (x, su, sv) = at(q);
        let r = Vec3::new(p[0] - x.x, p[1] - x.y, p[2] - x.z);
        let (a, b, c) = (su.dot(su), su.dot(sv), sv.dot(sv));
        let det = a * c - b * b;
        if !(det.abs() > 1e-30) {
            break;
        }
        let (ru, rv) = (su.dot(r), sv.dot(r));
        q = [(q[0] + (c * ru - b * rv) / det).clamp(0.0, 1.0), (q[1] + (a * rv - b * ru) / det).clamp(0.0, 1.0)];
    }
    let x = at(q).0;
    length([p[0] - x.x, p[1] - x.y, p[2] - x.z])
}

/// The patch of [`bent_pole_patch`] meshed to `chord` as the mesh path does, and what its mesh
/// must be whatever the chord: every triangle has three distinct corners and an area, none is
/// folded against its surface's normals, the sides used once are exactly the sides between the
/// nodes of its three edges (what a neighbour across them is meshed to, so it is closed against
/// it), and a flat triangle's points stand off the patch by no more than the chord. Returns the
/// mesh's area and the area its boundary polygon encloses (the patch's own, as the edges' nodes
/// bound it).
fn assert_bent_pole_patch_meshes(bump: f64, bend: f64, skew: f64, chord: f64, what: &str) -> (f64, f64) {
    let b = bent_pole_patch(bump, bend, skew);
    let (plan, _) = meshed(&b, &MeshSpec::chord(chord), 1.3, None);
    let (m, refused) = plan.evaluate();
    assert!(refused.is_empty(), "{what}: {refused:?}");
    assert_nothing_folds(&m, what);
    let (w, refused) = plan.welded().expect("welded");
    assert!(refused.is_empty(), "{what}: {refused:?}");
    let xyz = |i: u32| {
        let p = w.positions[i as usize];
        [p.x, p.y, p.z]
    };
    let mut area = 0.0;
    let mut sides: BTreeMap<(u32, u32), u32> = BTreeMap::new();
    let mut directed: BTreeMap<(u32, u32), u32> = BTreeMap::new();
    for t in &w.triangles {
        assert!(t[0] != t[1] && t[1] != t[2] && t[2] != t[0], "{what}: triangle {t:?} has two corners on one vertex");
        let (a, b, c) = (w.positions[t[0] as usize], w.positions[t[1] as usize], w.positions[t[2] as usize]);
        let twice = length(cross(sub(b, a), sub(c, a)));
        assert!(twice > 0.0, "{what}: triangle {t:?} has no area");
        area += 0.5 * twice;
        for k in 0..3 {
            let (p, q) = (t[k], t[(k + 1) % 3]);
            *sides.entry((p.min(q), p.max(q))).or_default() += 1;
            *directed.entry((p, q)).or_default() += 1;
        }
    }
    // The boundary the neighbours share: the nodes of the three edges, in the order of the loop.
    let mut loop_nodes: Vec<u32> = Vec::new();
    let mut edge_sides: BTreeMap<(u32, u32), u32> = BTreeMap::new();
    for (e, forward) in [(0, true), (1, true), (2, false)] {
        let mut nodes = w.edges[e].clone();
        if !forward {
            nodes.reverse();
        }
        for p in nodes.windows(2) {
            *edge_sides.entry((p[0].min(p[1]), p[0].max(p[1]))).or_default() += 1;
        }
        loop_nodes.extend(&nodes[..nodes.len() - 1]);
    }
    let once: BTreeMap<(u32, u32), u32> = sides.iter().filter(|(_, n)| **n == 1).map(|(s, n)| (*s, *n)).collect();
    assert!(sides.values().all(|n| *n <= 2), "{what}: a side in more than two triangles");
    assert!(directed.values().all(|n| *n == 1), "{what}: a side run the same way by two triangles");
    assert_eq!(once, edge_sides, "{what}: the sides used once are not the sides of its edges' nodes");
    let mut sum = [0.0; 3];
    for k in 0..loop_nodes.len() {
        let c = cross(xyz(loop_nodes[k]), xyz(loop_nodes[(k + 1) % loop_nodes.len()]));
        sum = [sum[0] + c[0], sum[1] + c[1], sum[2] + c[2]];
    }
    let enclosed = 0.5 * length(sum);
    // Where a flat triangle stands off the patch: the middle of each of its sides and its centre.
    let [face] = plan.faces.as_slice() else { panic!("{what}: one face") };
    let s = &plan.surfaces[0];
    let pos = |i: u32| -> [f64; 3] {
        match face.fixed.get(i as usize) {
            Some(p) => [p.x, p.y, p.z],
            None => {
                let q = face.uv[i as usize];
                let p = s.derivs(q[0], q[1]).map(crate::vec::k3).expect("evaluates").0;
                [p.x, p.y, p.z]
            }
        }
    };
    let mut worst = 0.0_f64;
    for t in &face.triangles {
        let (uv, p) = (t.map(|i| face.uv[i as usize]), t.map(pos));
        for weights in [[0.5, 0.5, 0.0], [0.0, 0.5, 0.5], [0.5, 0.0, 0.5], [1.0 / 3.0; 3]] {
            let mix = |x: [[f64; 3]; 3]| [0, 1, 2].map(|d| (0..3).map(|k| weights[k] * x[k][d]).sum::<f64>());
            let q = [0, 1].map(|d| (0..3).map(|k| weights[k] * uv[k][d]).sum::<f64>());
            worst = worst.max(distance_to_patch(s, mix(p), q));
        }
    }
    assert!(worst <= chord, "{what}: a triangle stands {worst} mm off the patch, past the chord {chord}");
    (area, enclosed)
}

/// tangency-labs/solidcraft#33765: a thin three-sided patch with a pole ([`bent_pole_patch`]),
/// bent out of its plane, is refused at the chords 0.1 to 0.012 mm, "a pole's cap cannot be fanned
/// in (u, v)", and meshes at a chord of 0.2 and of 0.01 and finer (down to the 0.003 tried): the
/// refusal is of the reach of the pole against the width of the face, not of a fine chord alone.
/// At such a chord the first node of the bent side that lies within the reach of the pole has two
/// copies in (u, v) a step apart along v = const (its own u and the one of the node before it),
/// which are one point in 3D. The fan's triangle on that step has no area in 3D (the planner
/// leaves it out) but turned against the cap's polygon in (u, v), so the cap was refused though
/// every triangle of the fan that has an area covers it once. Flat, the mesh's area is what its
/// boundary polygon encloses; bent, every point of its triangles stands within the chord of the
/// patch; either way every triangle has an area and is not folded, and the mesh is closed
/// against the neighbours across its three edges.
#[test]
fn a_thin_patch_with_a_pole_and_a_bent_trim_meshes_at_a_fine_chord() {
    for chord in [0.2, 0.06, 0.02, 0.012, 0.005] {
        let what = format!("flat, chord {chord}");
        let (area, enclosed) = assert_bent_pole_patch_meshes(0.0, 0.3, 0.0, chord, &what);
        assert!((area - enclosed).abs() <= 1e-9 * enclosed, "{what}: the mesh's area {area}, its boundary polygon's {enclosed}");
        assert_bent_pole_patch_meshes(0.03, 0.3, 0.0, chord, &format!("bent, chord {chord}"));
    }
}

/// A face with a pole at one corner (tangency-labs/solidcraft#35859) meshed alone to `chord`, a
/// side of `side` asked of it (the part it came from asks for sides longer than the face, so its
/// sides into the pole take no node): every side of its edges' nodes is in exactly as many
/// triangles as the face uses the edge (one; a seam, used twice, two), every other side in two,
/// no side run the same way by two triangles, nothing folded. Its triangles' corners.
fn pole_corner_face_meshes(b: &brep::Brep, chord: f64, side: f64, what: &str) -> Vec<[P; 3]> {
    let spec = MeshSpec { chord, size: Some(side), min_angle: crate::MESH_MIN_ANGLE };
    let (plan, _) = meshed(b, &spec, side, None);
    let (m, refused) = plan.evaluate();
    assert!(refused.is_empty(), "{what}: {refused:?}");
    assert_nothing_folds(&m, what);
    let (w, refused) = plan.welded().expect("welded");
    assert!(refused.is_empty(), "{what}: {refused:?}");
    let mut sides: BTreeMap<(u32, u32), u32> = BTreeMap::new();
    let mut directed: BTreeMap<(u32, u32), u32> = BTreeMap::new();
    for t in &w.triangles {
        assert!(t[0] != t[1] && t[1] != t[2] && t[2] != t[0], "{what}: triangle {t:?} has two corners on one vertex");
        for k in 0..3 {
            let (p, q) = (t[k], t[(k + 1) % 3]);
            *sides.entry((p.min(q), p.max(q))).or_default() += 1;
            *directed.entry((p, q)).or_default() += 1;
        }
    }
    let mut uses: BTreeMap<usize, u32> = BTreeMap::new();
    for l in &b.faces[0].loops {
        if let brep::Loop::Edges { edges } = l {
            for oe in edges {
                *uses.entry(oe.edge as usize).or_default() += 1;
            }
        }
    }
    let mut boundary: BTreeMap<(u32, u32), u32> = BTreeMap::new();
    for (&e, &n) in &uses {
        for p in w.edges[e].windows(2) {
            *boundary.entry((p[0].min(p[1]), p[0].max(p[1]))).or_default() += n;
        }
    }
    for (s, n) in &boundary {
        assert_eq!(sides.get(s).copied().unwrap_or(0), *n, "{what}: the side {s:?} of its edges' nodes is not in {n} triangle(s)");
    }
    assert!(sides.iter().all(|(s, n)| boundary.contains_key(s) || *n == 2), "{what}: a side inside the face not in two triangles");
    assert!(directed.values().all(|n| *n == 1), "{what}: a side run the same way by two triangles");
    w.triangles.iter().map(|t| t.map(|i| w.positions[i as usize])).collect()
}

/// The area of the triangles `tris`, and the largest angle any of their corners makes, seen from
/// `o` (or, with an `axis`, from the line through `o` along it, in the plane across it), with the
/// mean direction of its triangle's corners (a corner on `o` or the line has no direction and is
/// left out).
fn area_and_spread(tris: &[[P; 3]], o: [f64; 3], axis: Option<[f64; 3]>) -> (f64, f64) {
    let (mut area, mut spread) = (0.0, 0.0_f64);
    for &[a, b, c] in tris {
        area += 0.5 * length(cross(sub(b, a), sub(c, a)));
        let dirs: Vec<[f64; 3]> = [a, b, c]
            .iter()
            .map(|p| {
                let full = [p.x - o[0], p.y - o[1], p.z - o[2]];
                let d = match axis {
                    Some(z) => {
                        let h = dot(full, z);
                        [full[0] - h * z[0], full[1] - h * z[1], full[2] - h * z[2]]
                    }
                    None => full,
                };
                let l = length(d);
                // On `o` or the axis to its coordinates' rounding: no direction.
                if l <= 1e-9 * (1.0 + length(full) + length([o[0], o[1], o[2]])) {
                    return [f64::NAN; 3];
                }
                [d[0] / l, d[1] / l, d[2] / l]
            })
            .filter(|d| d.iter().all(|x| x.is_finite()))
            .collect();
        let sum = dirs.iter().fold([0.0; 3], |s, d| [s[0] + d[0], s[1] + d[1], s[2] + d[2]]);
        for d in &dirs {
            spread = spread.max(det::atan2(length(cross(*d, sum)), dot(*d, sum)));
        }
    }
    (area, spread)
}

/// The octant of the sphere of radius `r` about the origin with x, y, z ≥ 0 as one face, an open
/// shell: the rational biquadratic patch of two quarter circles (weights 1, √2/2, 1), u round the
/// z axis from x to y, v from the equator up to the pole (0, 0, r), where the row v = 1 is one point.
/// Its three edges are quarter circles on the patch's own parameter, each pcurve a straight line:
/// the equator v = 0, the meridian u = 1 up to the pole, and the meridian u = 0 down from it.
fn sphere_octant(r: f64) -> brep::Brep {
    let s = std::f64::consts::FRAC_1_SQRT_2;
    let w = [1.0, s, 1.0];
    let round = [[1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];
    let homogeneous: Vec<Vec<[f64; 4]>> = (0..3)
        .map(|i| {
            (0..3)
                .map(|j| {
                    let wt = w[i] * w[j];
                    let p = [round[i][0] * round[j][0] * r, round[i][1] * round[j][0] * r, round[j][1] * r];
                    [p[0] * wt, p[1] * wt, p[2] * wt, wt]
                })
                .collect()
        })
        .collect();
    let knots = vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
    let arc = |a: [f64; 3], m: [f64; 3], b: [f64; 3]| brep::Curve::RationalSpline {
        knots: knots.clone(),
        homogeneous: vec![[a[0], a[1], a[2], 1.0], [m[0] * s, m[1] * s, m[2] * s, s], [b[0], b[1], b[2], 1.0]],
    };
    let (x, y, z) = ([r, 0.0, 0.0], [0.0, r, 0.0], [0.0, 0.0, r]);
    let tol = 1e-7;
    let edge = |curve: brep::Curve, vertices: [u32; 2], position: u32, forward: bool| brep::Edge {
        curve,
        nurbs: None,
        interval: [0.0, 1.0],
        vertices,
        tolerance: tol,
        uses: vec![brep::EdgeUseRef { face: 0, r#loop: 0, position, upper: !forward }],
    };
    let edges = vec![
        edge(arc(x, [r, r, 0.0], y), [0, 1], 0, true),
        edge(arc(y, [0.0, r, r], z), [1, 2], 1, true),
        edge(arc(x, [r, 0.0, r], z), [0, 2], 2, false),
    ];
    let uses = vec![
        brep::OrientedEdge { edge: 0, forward: true, pcurve: straight([0.0, 1.0], [0.0, 0.0], [1.0, 0.0]).into() },
        brep::OrientedEdge { edge: 1, forward: true, pcurve: straight([0.0, 1.0], [1.0, 0.0], [1.0, 1.0]).into() },
        brep::OrientedEdge { edge: 2, forward: false, pcurve: straight([0.0, 1.0], [0.0, 0.0], [0.0, 1.0]).into() },
    ];
    brep::Brep {
        version: brep::VERSION,
        tolerance: tol,
        regions: vec![brep::Region { shells: vec![0], void: false }],
        shells: vec![brep::Shell::Faces { faces: vec![brep::OrientedFace { face: 0, forward: true }], wires: Vec::new() }],
        faces: vec![brep::Face {
            surface: brep::Surface::RationalSpline { u_knots: knots.clone(), v_knots: knots.clone(), homogeneous },
            nurbs: None,
            domain: [[0.0, 1.0], [0.0, 1.0]],
            loops: vec![brep::Loop::Edges { edges: uses }],
        }],
        edges,
        vertices: [x, y, z].into_iter().map(|point| brep::Vertex { point, tolerance: tol }).collect(),
    }
}

/// tangency-labs/solidcraft#35859: a sphere octant of radius 1 as one face (as STEP files write
/// one, `nist_stc_10_asme1_ap242-e2.stp` face 150), its pole at a corner, failed to mesh at the
/// chords 0.5 and 2 mm, "triangulation does not follow the boundary": the pole was fanned from a
/// ring on the straight (u, v) line between the boundary nodes beside it, which is its third side
/// (the equator, its 90 degree arc sagging 0.29 mm, with no node between its ends), so the rest of
/// the face had no area and the equator's side no triangle. It meshes, every side of its edges in
/// one triangle. Its area against the octant's, π r² / 2: no more (every corner is on the sphere,
/// so every triangle lies inside it: a convex surface over its inscribed polyhedral surface), and
/// no less than cos² β of it, β the largest angle a corner makes from its triangle's mean direction
/// seen from the centre: a point of the triangle is then at least r cos β from the centre, so the
/// projection from the centre onto the sphere grows no area more than 1 / cos² β, and it takes the
/// mesh onto the face (its boundary chords lie in the planes of the face's great circles).
#[test]
fn a_sphere_octant_with_its_pole_at_a_corner_meshes() {
    let r = 1.0;
    let b = sphere_octant(r);
    let exact = std::f64::consts::PI * r * r / 2.0;
    for chord in [0.5, 2.0] {
        let what = format!("sphere octant, chord {chord}");
        let tris = pole_corner_face_meshes(&b, chord, 20.0, &what);
        let (area, spread) = area_and_spread(&tris, [0.0; 3], None);
        assert!(area <= exact * (1.0 + 1e-9), "{what}: area {area}, the octant's {exact}");
        let least = exact * det::powi(det::cos(spread), 2);
        assert!(area >= least, "{what}: area {area}, under {least} (the octant's {exact}, spread {spread} rad)");
    }
}

/// The area a cone's mesh may take, from the cone of apex `apex`, unit `axis` and a rim of radius
/// `r` at slant length `l`, `share` of the whole round: at most the exact area, share · π r l (an
/// inscribed polyhedral surface of a convex one), and at least (2 − 1 / cos β) of it less the rim's
/// sliver, β the largest angle of [`area_and_spread`] round the axis. A point of a triangle with
/// its corners on the cone lies at a radius of at least ρ cos β, ρ the cone's at its height (the
/// cone's radius is linear in the height, the corners' directions within β of their mean): at most
/// ρ (1 − cos β) inside, and its nearest point on the cone, at a radius of at least ρ cos β, has
/// the curvature cos α / ρ round the axis (α the half angle), so the map to it grows area by at
/// most 1 / (1 − (1 − cos β) / cos β). That map takes the rim's chords a little inside the rim:
/// the sliver left is under the rim's length times ρ (1 − cos β).
fn cone_area_band(tris: &[[P; 3]], apex: [f64; 3], axis: [f64; 3], r: f64, l: f64, share: f64) -> (f64, f64, f64) {
    let (area, spread) = area_and_spread(tris, apex, Some(axis));
    let exact = share * std::f64::consts::PI * r * l;
    let sliver = share * std::f64::consts::TAU * r * r * (1.0 - det::cos(spread));
    let least = (2.0 - 1.0 / det::cos(spread)) * (exact - sliver);
    (area, exact, least)
}

/// tangency-labs/solidcraft#35859: a whole cone from its apex to a circle of radius 2.75, one
/// face with the seam its importer added (`nist_ftc_10_asme1_rb.stp` face 174, its record frozen
/// alone), failed to mesh in its part at the chords 0.5 and 2 mm, "triangulation does not follow
/// the boundary". Its pole's ring ran on the straight (u, v) line between the seam's two ends at
/// the circle, which is the circle's own pcurve, so the rest of the face had no area: the
/// circle's nodes lay a rounding past that line (the seam's pcurve ends at v =
/// 0.8261833527807957, the circle's at 0.826183352780796), and the test for a boundary node on the
/// ring read them as outside it. Meshed alone the face does not reach this: the longest side is
/// a share of the body's extent, 1.32 mm for the face alone (38.9 mm in its part), so the seam
/// (3.21 mm) takes nodes and the ring runs inside. Here the planner gets the boundary the part
/// gave it at the chord 0.5 mm, bit for bit (the part's sides up to 9.72 mm leave the seam
/// without a node), and splits the seam's two sides into the pole. With those nodes on it the
/// face is planned, its sides kept: every side of the circle in one triangle, of the seam in two,
/// nothing overlapping round the axis, and its area within [`cone_area_band`].
#[test]
fn a_cones_pole_ring_on_its_circles_pcurve_splits_the_seam() {
    let b = crate::fixtures::fixture("issue_35859_whole_cone");
    let (eval, _) = super::surface::eval_face(&b.faces[0]).expect("the cone evaluates");
    let s = poles::Face::new(eval, 0.01);
    let rules = size::Rules { tol: 0.5, max_len: 38.89360919881287, turn: None, focus: None };
    let size = (9.723402299703217, [2.1574987446005616, 1.941604022608147]);
    let shape = Shape { min_angle: 25.0, side: None, size_at: None, sides: Sides::Split, planar: Planar::Shaped, curved: CurvedFaces::Shaped, inside: &[] };
    let z = -25.00000000000004;
    let (apex, vertex) = (Vec3::new(25.847633295472193, 15.0, z), Vec3::new(27.5, 15.0, -27.75000000000004));
    let (v_rim, v_seam, v_apex) = (0.826183352780796, 0.8261833527807957, -0.8261833533649116);
    // The circle's nodes from u = -0.5 to its vertex at u = -4 (its pcurve run backwards), the
    // apex, and the vertex again at u = 0: as the part gave the planner the loop.
    let (a, c) = (13.055456351736996, 16.944543648263007);
    let rim = [
        Vec3::new(27.5, a, -26.944543648263046),
        Vec3::new(27.5, 12.25, z),
        Vec3::new(27.5, a, -23.055456351737035),
        Vec3::new(27.5, 15.0, -22.25000000000004),
        Vec3::new(27.5, c, -23.055456351737035),
        Vec3::new(27.5, 17.75, z),
        Vec3::new(27.5, c, -26.94454364826305),
    ];
    let mut uv: Vec<[f64; 2]> = (1..=7).map(|k| [-0.5 * f64::from(k), v_rim]).collect();
    uv.extend([[-4.0, v_seam], [0.0, v_apex], [0.0, v_rim]]);
    let mut pts = rim.to_vec();
    pts.extend([vertex, apex, vertex]);
    let circle: Vec<Vec3> = std::iter::once(vertex).chain(rim).chain(std::iter::once(vertex)).collect();
    let lines: Vec<Line> = [circle.clone(), vec![vertex, apex], vec![apex, vertex]].into_iter().map(Line::new).collect();
    let plan = |uv: Vec<[f64; 2]>, pts: Vec<Vec3>, lines: &[Line]| {
        let mut stats = PlanStats::default();
        let l = seam::Loop { uv, pts };
        plan_face(174, "rational spline", &s, std::slice::from_ref(&l), lines, &rules, size, 0.01, &mut stats, Lenient::No, Purpose::Mesh(shape))
    };
    let sides = match plan(uv.clone(), pts.clone(), &lines) {
        Ok(Planned::Split(sides, _)) => sides,
        Ok(Planned::Face(_)) => panic!("planned with the ring on the circle"),
        Err(why) => panic!("{why:?}"),
    };
    let ends: Vec<(Vec3, Vec3, Vec<f64>)> = sides.iter().map(|sd| (sd.from, sd.to, sd.at.clone())).collect();
    assert_eq!(ends, vec![(vertex, apex, vec![0.5]), (apex, vertex, vec![0.5])], "the seam's two sides split into the pole");
    // The seam's middle on both its sides (the patch is linear in v along it), as the part puts
    // it on the seam edge, and the face planned again, its sides kept whole (the part's later
    // rounds split the circle's sides for shaping, which is not this case).
    let mid = Vec3::new(0.5 * (vertex.x + apex.x), 15.0, 0.5 * (vertex.z + apex.z));
    let v_mid = 0.5 * (v_seam + v_apex);
    uv.splice(8..8, [[-4.0, v_mid]]);
    uv.splice(10..10, [[0.0, v_mid]]);
    pts.splice(8..8, [mid]);
    pts.splice(10..10, [mid]);
    let lines: Vec<Line> = [circle, vec![vertex, mid, apex], vec![apex, mid, vertex]].into_iter().map(Line::new).collect();
    let kept = Shape { sides: Sides::Kept, ..shape };
    let mut stats = PlanStats::default();
    let l = seam::Loop { uv, pts };
    let fp = match plan_face(174, "rational spline", &s, std::slice::from_ref(&l), &lines, &rules, size, 0.01, &mut stats, Lenient::No, Purpose::Mesh(kept)) {
        Ok(Planned::Face(fp)) => fp,
        Ok(Planned::Split(sides, _)) => panic!("{} sides split again", sides.len()),
        Err(why) => panic!("{why:?}"),
    };
    // Corners welded by their points: the polygon's nodes are the plan's first, in loop order.
    let at = |i: u32| -> P {
        let i = i as usize;
        match fp.fixed.get(i) {
            Some(p) => P::new(p.x, p.y, p.z),
            None => {
                let q = fp.uv[i];
                let p = s.derivs(q[0], q[1]).expect("evaluates").0;
                P::new(p.x, p.y, p.z)
            }
        }
    };
    let key = |i: u32| {
        let p = at(i);
        [p.x, p.y, p.z].map(f64::to_bits)
    };
    let side = |p: u32, q: u32| {
        let (a, b) = (key(p), key(q));
        if a < b { (a, b) } else { (b, a) }
    };
    let n = u32::try_from(fp.fixed.len()).expect("few nodes");
    let mut boundary: BTreeMap<_, u32> = BTreeMap::new();
    for k in 0..n {
        let (p, q) = (k, (k + 1) % n);
        if key(p) != key(q) {
            *boundary.entry(side(p, q)).or_default() += 1;
        }
    }
    assert_eq!(boundary.values().filter(|c| **c == 2).count(), 2, "the seam's two halves, each run both ways");
    let mut used: BTreeMap<_, u32> = BTreeMap::new();
    let axis = [1.0, 0.0, 0.0];
    // Seen along the axis the cone is one sheet over its circle's disc: every triangle turns
    // the same way round it but the fan's one on the pole's two copies, which is no triangle in 3D.
    let mut turn = 0.0_f64;
    for t in &fp.triangles {
        let [p, q, r] = t.map(at);
        if key(t[0]) == key(t[1]) || key(t[1]) == key(t[2]) || key(t[2]) == key(t[0]) {
            continue;
        }
        let across = dot(cross(sub(q, p), sub(r, p)), axis);
        if turn == 0.0 {
            turn = across.signum();
        }
        assert!(across * turn > 0.0, "triangle {t:?} turns {across} round the axis, the first {turn}");
        for k in 0..3 {
            let (a, b) = (t[k], t[(k + 1) % 3]);
            if key(a) != key(b) {
                *used.entry(side(a, b)).or_default() += 1;
            }
        }
    }
    for (sd, count) in &boundary {
        assert_eq!(used.get(sd).copied().unwrap_or(0), *count, "a boundary side in {:?} triangle(s), not {count}", used.get(sd));
    }
    assert!(used.iter().all(|(sd, c)| boundary.contains_key(sd) || *c == 2), "a side inside the face not in two triangles");
    let tris: Vec<[P; 3]> = fp.triangles.iter().map(|t| t.map(at)).collect();
    let (r, h) = (2.75, 27.5 - apex.x);
    let l: f64 = (h * h + r * r).sqrt();
    let (area, exact, least) = cone_area_band(&tris, [apex.x, apex.y, apex.z], axis, r, l, 1.0);
    assert!(area <= exact * (1.0 + 1e-9) && area >= least, "area {area}, the cone's {exact}, at least {least}");
}

/// A cone clipped by a square must stay inside the four planes, even where an
/// almost straight cut crosses a large angle in the cone's parameter space.
#[test]
fn shallow_cone_stays_inside_its_side_planes() {
    let cone = solidcore_ops::make_cone([0.; 3], 22., 37., 1.5).expect("cone");
    let block = make_box([-28., -28., -1.], [56., 56., 4.]).expect("block");
    let body = record(&boolean(cone, block, BooleanOp::Intersect).expect("clip").expect("solid"));
    for chord in [0.4, 0.08, 0.02] {
        let tol = crate::MeshTolerance { chord, angle: Some(crate::DISPLAY_ANGLE) };
        let (plan, _) = crate::plan(&body, &tol, 80.).expect("display plan");
        let (mesh, missing) = plan.welded().expect("welded mesh");
        assert!(missing.is_empty() && !mesh.triangles.is_empty());
        assert_closed(&mesh, "clipped cone");
        let extent = mesh.positions.iter().map(|p| p.x.abs().max(p.y.abs())).fold(0., f64::max);
        assert!((extent - 28.).abs() < 0.01, "chord {chord}: extent {extent}");
    }
}

/// The height of a bump of raised control points at `x` from the raised one, over its own height:
/// the cubic basis function on even knots `step` apart (2/3 at its middle, none past two steps).
fn bump_at(x: f64, step: f64) -> f64 {
    let s = (x / step).abs();
    if s < 1.0 {
        2.0 / 3.0 - s * s + 0.5 * s * s * s
    } else {
        det::powi((2.0 - s).max(0.0), 3) / 6.0
    }
}

/// #36852: a side 8 long and 10 high, extruded from a cubic spline on 201 control points in line but
/// for a few raised ones, its rails following the spline. Its facets follow each bump all the way up,
/// not only at the rails: a triangle side across a bump 0.16 wide has its middle beside it, on the
/// flat, so the middle alone never tells. (An 8 x 4 x 10 export was 0.04 high half way up where the
/// bump is 0.2.)
#[test]
fn a_narrow_bump_in_an_extruded_spline_side_is_as_high_all_the_way_up() {
    let step = 8.0 / 198.0;
    let tol = 0.0027;
    for (raised, curved) in [(&[(90, 0.3)][..], CurvedFaces::Chord), (&[(90, 0.3), (40, 0.3), (150, -0.3)], CurvedFaces::Shaped)] {
        let mut knots = vec![0.0; 3];
        knots.extend((0..=198).map(|i| step * f64::from(i)));
        knots.extend([8.0; 3]);
        // Each control point at the mean of its three knots, so x is the spline's parameter.
        let row = |z: f64| {
            (0..201).zip(knots.windows(3).skip(1)).map(move |(i, k)| {
                let y = raised.iter().find(|(at, _)| *at == i).map_or(0.0, |(_, h)| *h);
                [(k[0] + k[1] + k[2]) / 3.0, y, z, 1.0]
            })
        };
        let ctrl: Vec<[f64; 4]> = row(0.0).chain(row(10.0)).collect();
        let middle = |at: i32| step * f64::from(at - 1);
        let height = |x: f64| raised.iter().map(|(at, h)| h * bump_at(x - middle(*at), step)).sum::<f64>();
        let s = EvalSurface::nurbs([3, 1], [knots.clone(), vec![0.0, 0.0, 10.0, 10.0]], [201, 2], ctrl);
        // The rails' nodes: eight to a knot span on the bumps, few on the flat.
        let mut along: Vec<f64> = (0..20).map(|i| 0.4 * f64::from(i)).collect();
        along.retain(|x| raised.iter().all(|(at, _)| (x - middle(*at)).abs() > 3.0 * step));
        along.extend(raised.iter().flat_map(|(at, _)| (-16..=16).map(move |j| middle(*at) + step * f64::from(j) / 8.0)));
        along.sort_by(f64::total_cmp);
        let back = along.iter().rev().map(|x| [*x, 10.0]).filter(|q| q[0] > 0.0);
        let up = (0..20).map(|i| [8.0, 0.5 * f64::from(i)]);
        let down = (0..20).map(|i| [0.0, 10.0 - 0.5 * f64::from(i)]);
        let uv: Vec<[f64; 2]> = along.iter().map(|x| [*x, 0.0]).chain(up).chain([[8.0, 10.0]]).chain(back).chain(down).collect();
        let point = |q: [f64; 2]| s.derivs(q[0], q[1]).map(crate::vec::k3).expect("evaluates").0;
        let border = seam::Loop { pts: uv.iter().map(|q| point(*q)).collect(), uv };
        let what = format!("{raised:?}, {curved:?}");
        let face = poles::Face::new(s.clone(), 0.0);
        let rules = size::Rules::new(tol, 13.4, None);
        let size = size::face_size(&s, &uv::domain(&s), &rules);
        let shape = Shape { min_angle: 25.0, side: None, size_at: None, sides: Sides::Kept, planar: Planar::Shaped, curved, inside: &[] };
        let mut stats = PlanStats::default();
        let plan = plan_face(0, "spline", &face, std::slice::from_ref(&border), &[], &rules, size, 1e-6, &mut stats, Lenient::No, Purpose::Mesh(shape));
        let Ok(Planned::Face(fp)) = plan else { panic!("{what}: no face") };
        // A facet cut at one x is farthest off the side where it meets one of its own sides, so
        // those are followed. How far a point is, square to the spline: the least distance to it.
        let mut worst = (0.0f64, Vec3::ZERO);
        for t in &fp.triangles {
            let c = t.map(|i| point(fp.uv[i as usize]));
            for (p, q) in [(c[0], c[1]), (c[1], c[2]), (c[2], c[0])] {
                let cuts = ((q.x - p.x).abs() / 0.005).ceil().max(1.0) as u32;
                for at in (0..=cuts).map(|i| p + (q - p) * (f64::from(i) / f64::from(cuts))) {
                    if (at.y - height(at.x)).abs() <= worst.0.max(tol) {
                        continue;
                    }
                    let near = (-200..=200)
                        .map(|j| at.x + f64::from(j) * 0.001)
                        .map(|x| det::hypot(x - at.x, height(x) - at.y))
                        .fold(f64::INFINITY, f64::min);
                    if near > worst.0 {
                        worst = (near, at);
                    }
                }
            }
        }
// A tenth over the chord: the farthest point may lie between the places looked at.
        assert!(worst.0 <= 1.1 * tol, "{what}: {} off the side at {:?}", worst.0, worst.1);
    }
}

/// A bar 400 x 20 x 10 with five holes of 8 mm through it, at x = 40, 120, 200, 280 and
/// 360.
fn long_bar() -> brep::Brep {
    let mut bar = make_box([0.0, -10.0, -10.0], [400.0, 20.0, 10.0]).expect("bar");
    for x in [40.0, 120.0, 200.0, 280.0, 360.0] {
        let hole = make_cylinder([x, 0.0, -11.0], 4.0, 12.0).expect("hole");
        bar = boolean(bar, hole, BooleanOp::Subtract).expect("cut").expect("a body");
    }
    record(&bar)
}

/// How many points of `m` lie on the circle of radius `r` about (x, y) at height `z`, each once.
fn round_points(m: &Mesh, [x, y, z]: [f64; 3], r: f64) -> usize {
    let on = |p: &P| (p.z - z).abs() < 1e-9 && (det::hypot(p.x - x, p.y - y) - r).abs() < 1e-9;
    let points: std::collections::BTreeSet<[u64; 2]> = m.positions.iter().filter(|p| on(p)).map(|p| [p.x.to_bits(), p.y.to_bits()]).collect();
    points.len()
}

/// The sides of `m`'s triangles that no other triangle has the other way round, its corners told
/// apart to a nanometre.
fn open_sides(m: &Mesh) -> usize {
    let mut sides: BTreeMap<([i64; 3], [i64; 3]), i32> = BTreeMap::new();
    for t in &m.triangles {
        let c = corners(m, t).map(|p| [p.x, p.y, p.z].map(|x| (x * 1e6).round() as i64));
        for (a, b) in [(c[0], c[1]), (c[1], c[2]), (c[2], c[0])] {
            *sides.entry((a.min(b), a.max(b))).or_default() += if a < b { 1 } else { -1 };
        }
    }
    sides.values().filter(|n| **n != 0).count()
}

/// How far inside a round face a point lies.
type Depth = fn([f64; 3]) -> f64;

/// The mesh of a plan that has every face.
fn whole_mesh(planned: crate::Result<(TessPlan, PlanStats)>) -> Mesh {
    let (plan, stats) = planned.expect("a plan");
    assert!(stats.unmeshed.is_empty() && stats.lenient.is_empty(), "{:?} {:?}", stats.unmeshed, stats.lenient);
    let (m, refused) = plan.evaluate();
    assert!(refused.is_empty(), "{refused:?}");
    m
}

/// #7961: a plan finer in a box is one closed mesh that keeps the finer chord for all that reaches
/// into the box, and the coarse one away from it. On a long bar with holes, the box round the middle
/// hole gives that hole the segments the whole finer plan does, and every other one those of the
/// coarse plan. On a long rod and a ring the box cuts through the round faces themselves: no facet in
/// it is past the finer chord and none anywhere past the coarse one. The ring's half away from the
/// box keeps the coarse plan's facets, and the ring has a fraction of the whole finer plan's.
#[test]
fn a_plan_finer_in_a_box_is_closed_and_coarse_outside_it() {
    let angle = |k: f64| Some(std::f64::consts::PI / k);
    let (t, finer) = (crate::MeshTolerance { chord: 0.4, angle: angle(9.0) }, crate::MeshTolerance { chord: 0.01, angle: angle(36.0) });
    let within = |lo: [f64; 3], hi: [f64; 3]| cad_geom::Aabb3 { min: P::new(lo[0], lo[1], lo[2]), max: P::new(hi[0], hi[1], hi[2]) };

    let bar = long_bar();
    let near = whole_mesh(crate::plan_finer_in(&bar, &t, 400.0, &finer, &within([190.0, -10.0, -10.0], [210.0, 10.0, 0.0])));
    let (coarse, fine) = (whole_mesh(crate::plan(&bar, &t, 400.0)), whole_mesh(crate::plan(&bar, &finer, 400.0)));
    assert_eq!(open_sides(&near), 0, "the bar");
    for z in [-10.0, 0.0] {
        let count = |m: &Mesh, x: f64| round_points(m, [x, 0.0, z], 4.0);
        assert!(count(&fine, 200.0) > count(&coarse, 200.0) && count(&coarse, 200.0) >= 4, "{} {}", count(&fine, 200.0), count(&coarse, 200.0));
        assert_eq!(count(&near, 200.0), count(&fine, 200.0), "the hole in the box, at z = {z}");
        for x in [40.0, 120.0, 280.0, 360.0] {
            assert_eq!(count(&near, x), count(&coarse, x), "the hole at x = {x}, z = {z}");
        }
    }

    let rod = record(&make_cylinder([0.0, 0.0, 0.0], 10.0, 400.0).expect("rod"));
    let ring = record(&make_torus([0.0, 0.0, 0.0], 60.0, 10.0).expect("ring"));
    let rod_off = |c: [f64; 3]| 10.0 - det::hypot(c[0], c[1]);
    let ring_off = |c: [f64; 3]| 10.0 - det::hypot(det::hypot(c[0], c[1]) - 60.0, c[2]);
    // The ring's box holds a length of its tube, whole, a quarter turn from the seam round the tube.
    let cases: [(&str, &brep::Brep, cad_geom::Aabb3, Depth); 2] =
        [("rod", &rod, within([-11.0, -11.0, 183.0], [11.0, 11.0, 217.0]), rod_off), ("ring", &ring, within([-15.0, 45.0, -11.0], [15.0, 75.0, 11.0]), ring_off)];
    for (what, b, box_, off) in cases {
        let near = whole_mesh(crate::plan_finer_in(b, &t, 400.0, &finer, &box_));
        assert_eq!(open_sides(&near), 0, "{what}");
        let mut inside = 0;
        for tri in &near.triangles {
            let c = corners(&near, tri);
            // The rod's two flat ends.
            if what == "rod" && (c.iter().all(|p| p.z.abs() < 1e-9) || c.iter().all(|p| (p.z - 400.0).abs() < 1e-9)) {
                continue;
            }
            let mean = |f: fn(&P) -> f64| c.iter().map(f).sum::<f64>() / 3.0;
            let m = [mean(|p| p.x), mean(|p| p.y), mean(|p| p.z)];
            // (on the ring's inner half a facet lies outside the tube)
            let d = off(m).abs();
            assert!(d <= 0.4 * 1.001, "{what}: {d} at {m:?}");
            let (lo, hi) = (box_.min, box_.max);
            if (lo.x..=hi.x).contains(&m[0]) && (lo.y..=hi.y).contains(&m[1]) && (lo.z..=hi.z).contains(&m[2]) {
                inside += 1;
                assert!(d <= 0.01 * 1.001, "{what}: {d} in the box, at {m:?}");
            }
        }
        assert!(inside > 0, "{what}: no facet in the box");
        if what == "ring" {
            let (coarse, fine) = (whole_mesh(crate::plan(b, &t, 400.0)), whole_mesh(crate::plan(b, &finer, 400.0)));
            let away = |m: &Mesh| m.triangles.iter().filter(|t| corners(m, t).iter().all(|p| p.y < 0.0)).count();
            assert!(away(&near) < 2 * away(&coarse), "{} facets away from the box against {}", away(&near), away(&coarse));
            assert!(near.triangles.len() * 2 < fine.triangles.len(), "{} facets against {}", near.triangles.len(), fine.triangles.len());
        }
    }
}

/// #7961: the finer facet angle holds in a box so short that no line across the face is put in for
/// it. The coarse facets of these rods turn 11 and 14 degrees and sag less than the finer chord, so
/// only the angle tells them from the 5 degree ones asked for in the box; the triangles are divided
/// there and the rest of the rod keeps its long ones.
#[test]
fn a_short_box_holds_the_finer_facet_angle() {
    for (r, parts) in [(1.0, 16.0), (0.5, 13.0)] {
        let angle = |k: f64| Some(std::f64::consts::PI / k);
        let (t, finer) = (crate::MeshTolerance { chord: 0.01, angle: angle(parts) }, crate::MeshTolerance { chord: 0.01, angle: angle(36.0) });
        let rod = record(&make_cylinder([0.0, 0.0, 0.0], r, 100.0).expect("rod"));
        let box_ = cad_geom::Aabb3 { min: P::new(-2.0, -2.0, 49.0), max: P::new(2.0, 2.0, 51.0) };
        let near = whole_mesh(crate::plan_finer_in(&rod, &t, 100.0, &finer, &box_));
        assert_eq!(open_sides(&near), 0, "r = {r}");
        // The most a triangle's corners lie apart round the axis, in the box and away from it.
        let (mut inside, mut away) = (0.0f64, 0.0f64);
        for tri in &near.triangles {
            let c = corners(&near, tri);
            let (lo, hi) = c.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), p| (lo.min(p.z), hi.max(p.z)));
            if hi - lo < 1e-9 {
                continue;
            }
            let turn = (0..3).map(|k| {
                let (a, b) = (c[k], c[(k + 1) % 3]);
                det::atan2(a.x * b.y - a.y * b.x, a.x * b.x + a.y * b.y).abs()
            });
            let most = turn.fold(0.0, f64::max);
            if lo <= 51.0 && hi >= 49.0 {
                inside = inside.max(most);
            } else {
                away = away.max(most);
            }
        }
        let degrees = |x: f64| x.to_degrees();
        assert!(inside > 0.0 && inside <= (std::f64::consts::PI / 36.0) * (1.0 + 1e-9), "r = {r}: {} degrees in the box", degrees(inside));
        assert!(away > 1.5 * std::f64::consts::PI / 36.0, "r = {r}: {} degrees away from it", degrees(away));
        let fine = whole_mesh(crate::plan(&rod, &finer, 100.0));
        assert!(near.triangles.len() < 4 * fine.triangles.len(), "r = {r}: {} facets against {}", near.triangles.len(), fine.triangles.len());
    }
}

/// With the same tolerance in the box as outside it, the plan is the one made without a box, to the
/// bit: reading the rules by place changes nothing of its own. On a bar with holes, a ring, a ball
/// sunk into a plate, and a coil whose flanks are narrow bands.
#[test]
fn a_box_with_the_same_tolerance_changes_nothing() {
    let (ball, ball_size) = sunk_ball();
    let ring = record(&make_torus([0.0, 0.0, 0.0], 60.0, 10.0).expect("ring"));
    let coil = "smlib_coil_lower_half";
    for (what, b, size) in [("bar", long_bar(), 400.0), ("ring", ring, 150.0), ("ball", ball, ball_size), ("coil", crate::fixtures::fixture(coil), crate::fixtures::size_of(coil))] {
        let t = crate::MeshTolerance { chord: size * 1e-3, angle: Some(crate::DISPLAY_ANGLE) };
        // A box over one half of the body, and one it stays clear of.
        let all = b.vertices.iter().map(|v| v.point[0]).fold(f64::NEG_INFINITY, f64::max);
        for lo in [all - 0.4 * size, all + size] {
            let box_ = cad_geom::Aabb3 { min: P::new(lo, -1e3, -1e3), max: P::new(lo + 1e3, 1e3, 1e3) };
            let (with, _) = crate::plan_finer_in(&b, &t, size, &t, &box_).expect(what);
            let (without, _) = crate::plan(&b, &t, size).expect(what);
            assert!(with == without, "{what}, the box from x = {lo}");
        }
    }
}

/// A plan finer in a box holds an edge to the finer tolerance where the edge itself runs through the
/// box, also when the chord between its ends passes clear of it. The cubic
/// x = t - 16 t (t - 1/2)(t - 1), y = t / 100 has ends 1 mm apart and is half a millimetre off that
/// chord at its quarter points, which a tolerance of 1 mm outside the box takes as it stands: the
/// edge came out as one chord. The arc of the same ends is the control: far from the box, it keeps
/// the outside tolerance.
#[test]
fn an_edge_that_bows_into_the_box_is_held_to_its_tolerance() {
    let mut b = record(&make_box([0.0; 3], [1.0, 1.0, 1.0]).expect("box"));
    let edge = b.edges.iter().position(|e| matches!(e.curve, brep::Curve::Line { .. })).unwrap();
    // The control points of the cubic: x(t) = -7 t + 24 t^2 - 16 t^3.
    let points = vec![[0.0; 3], [-7.0 / 3.0, 0.01 / 3.0, 0.0], [10.0 / 3.0, 0.02 / 3.0, 0.0], [1.0, 0.01, 0.0]];
    b.edges[edge].curve = brep::Curve::Spline { knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0], points };
    b.edges[edge].interval = [0.0, 1.0];
    let [from, to] = b.edges[edge].vertices.map(|v| v as usize);
    (b.vertices[from].point, b.vertices[to].point) = ([0.0; 3], [1.0, 0.01, 0.0]);
    let sampled = |x: f64| {
        let within = cad_geom::Aabb3 { min: P::new(x - 0.02, -0.02, -0.02), max: P::new(x + 0.02, 0.02, 0.02) };
        let focus = Some(size::Focus { within, tol: 1.0, turn: None });
        let rules = size::Rules { tol: 0.01, max_len: f64::INFINITY, turn: None, focus };
        edges::sample_edge(&b, edge, &rules, f64::INFINITY).unwrap()
    };
    let near = sampled(-0.5);
    assert!(near.points.len() > 8, "{} points", near.points.len());
    let in_box = near.points.iter().filter(|p| (p.x + 0.5).abs() < 0.2).count();
    assert!(in_box > 1, "the bend in the box is followed: {:?}", near.points);
    assert!(sampled(-40.0).points.len() < near.points.len(), "far from the box the outside tolerance holds");
}

/// #33085 on the mesh path: a disc 40 mm across whose rim is cut off 0.02 mm wide and high (a
/// cylinder and a cone frustum joined). A side of the outer circle 11 degrees long has its chord
/// 0.09 mm inside the circle, past the inner circle's nodes, so the facet between them faced into
/// the body: 26 facets of the rim did at a chord of 0.25 mm, and 18 at 0.5 and 1 mm, the largest
/// 1.16 mm² (the ball screw's journal end has the same two, #36459). Those sides are halved until
/// the chord clears the strip: at each chord every facet lies on its surface's side, and the mesh
/// is closed.
#[test]
fn a_rim_thinner_than_its_chords_sag_has_no_facet_turned_over_on_the_mesh_path() {
    let (radius, height, rim) = (20.0, 5.0, 0.02);
    let disc = make_cylinder([0.0; 3], radius, height - rim).expect("disc");
    let cut = solidcore_ops::make_cone([0.0, 0.0, height - rim], radius, radius - rim, rim).expect("rim");
    let b = record(&boolean(disc, cut, BooleanOp::Union).expect("join").expect("a body"));
    let size = (2.0 * det::powi(2.0 * radius, 2) + det::powi(height, 2)).sqrt();
    for chord in [0.25, 0.5, 1.0] {
        let what = format!("thin rim at chord {chord}");
        let (plan, _) = meshed(&b, &MeshSpec::chord(chord), size, None);
        let (m, refused) = plan.evaluate();
        assert!(refused.is_empty(), "{refused:?}");
        assert_nothing_folds(&m, &what);
        let (w, refused) = plan.welded().expect("welded");
        assert!(refused.is_empty(), "{refused:?}");
        assert_closed(&w, &what);
    }
}

/// SolidCraft #41672: a cylinder of radius 10 with a ball of radius 2.5 centred just outside its
/// top rim at 45° (`(7.0711, 7.0711, 0)`, 0.000046 mm outside) leaves the ball's south pole on the
/// face just clear of the cylinder wall. When optional Ruppert shaping splits the wall edge closer
/// to the pole on its last split round, the pole cap must still shrink clear of the boundary rather
/// than colliding with it ("boundary crosses itself").
#[test]
fn a_ball_centred_just_outside_a_cylinder_rim_meshes_closed() {
    use solidcore_ops::sweep::{Curve, DraftCorner, extrude};
    let seam = 0.6131;
    let make_cyl = || {
        let circle = Curve::Arc {
            center: [0.0, 0.0, -10.0],
            axis: [0.0, 0.0, 1.0],
            reference: [1.0, 0.0, 0.0],
            radius: 10.0,
            start: seam,
            end: seam + std::f64::consts::TAU,
        };
        extrude(&[circle], [0.0, 0.0, 1.0], 10.0, 0.0, DraftCorner::default(), true).expect("cyl")
    };
    let check = |label: &str, center: [f64; 3], op: BooleanOp, size: f64, expected_vol: Option<f64>| {
        let ball = make_sphere(center, 2.5).expect("ball");
        let joined = boolean(make_cyl(), ball, op).expect(label).expect("body");
        let b = record(&joined);
        let spec = MeshSpec::chord((size * 2e-4).max(1e-3));
        let (plan, stats) = crate::mesh_with_planar(&b, &spec, FaceModes::default(), size, None).expect(label);
        assert!(stats.unmeshed.is_empty(), "{label}: {:?}", stats.unmeshed);
        let (m, refused) = plan.evaluate();
        assert!(refused.is_empty(), "{label}: {refused:?}");
        assert_nothing_folds(&m, label);
        let (w, refused) = plan.welded().expect("welded");
        assert!(refused.is_empty(), "{label}: {refused:?}");
        assert_closed(&w, label);
        if let Some(want) = expected_vol {
            let vol: f64 = w
                .triangles
                .iter()
                .map(|t| {
                    let [a, b, c] = t.map(|i| w.positions[i as usize]);
                    dot([a.x, a.y, a.z], cross([b.x, b.y, b.z], [c.x, c.y, c.z])) / 6.0
                })
                .sum();
            assert!((vol - want).abs() < 2.0, "{label}: volume {vol} vs expected {want}");
        }
    };
    // Exact #41672 case (size matches SolidCraft's edge-sampled `span_of` diagonal) and nearby
    // rim offsets just outside the cylinder wall.
    check("issue 41672 exact", [7.0711, 7.0711, 0.0], BooleanOp::Union, 27.44017191061942, Some(3191.44848));
    for &(off, label) in &[(1e-5, "10um outside"), (1e-4, "100um outside"), (1e-3, "1mm outside")] {
        let c = (10.0 + off) * std::f64::consts::FRAC_1_SQRT_2;
        check(label, [c, c, 0.0], BooleanOp::Union, 27.44017191061942, None);
    }
    // For a cut, the south pole survives on the pocket face when the ball centre lies just inside
    // the cylinder rim (symmetric to a join centred just outside the rim).
    let inside = (10.0 - 4.6e-5) * std::f64::consts::FRAC_1_SQRT_2;
    check("issue 41672 cut inside rim", [inside, inside, 0.0], BooleanOp::Subtract, 27.44017191061942, None);
}
