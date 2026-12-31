//! The attached sheet's promises, checked on the result's faces with the kernel's measures: G2 to a
//! cylinder's rational arc and to a C1 spline with positive weights and no crease at their
//! joints (each face's offset certified, as thickening asks), a chain across a crease whose strips share
//! their column (G1 exact on each side: the planes share the free row's direction), a corner face
//! split at a chain vertex inside it with every two faces meeting along their common side, a
//! compatible corner of two attached sides holding both orders up to and at the corner,
//! and the refusals of a closed chain and of a sheet wrapping a convex corner (naming the
//! corner). On sheets of several charts: a polygon's side across its join, a
//! chain vertex on the join, a compatible corner at a polygon's vertex, and G2 next to a star
//! point, C2 onto its faces. For filled sheets: a ring's closed side round a circle,
//! its wrap pair one curve, and a stop pinning a chain vertex to a join. A side tied to sketch
//! curves at Touch beside a Tangent edge side, and its refusal at Tangent.
//! A pentagon's side to either half of a tube split along its length, at G0, G1 and G2 (the halves
//! mirror in shape, not in parametrisation), and with the next side
//! tied at its corner too, every face the attachment raised thickening (the corner face's degree).
//! Per-edge orders: a side at Touch then Curvature, beside a Tangent side at their corner.

// Test oracles: closed forms and measures of the result, not ops geometry.
#![allow(clippy::disallowed_methods)]

// Every test runs under the app's fix set on its own thread (`test_corpus::rig_fixes`, SolidCraft's
// preset, as the app's kernel runs), but the one that names its own: a test that sets the
// process's fixes cannot change these.

use super::*;
use crate::body::make_box;
use crate::sweep::{extrude, Curve as Profile, DraftCorner};
use solidcore::kernel::Kernel;
use solidcore::math::det;
use solidcore::nurbs::math::gamma;
use solidcore::nurbs::srf_attach::strip::surface_from_nurbs;
use solidcore::offset::construction::sheets::certified_offset;
use solidcore_nurbs::spline::HPoint;
use solidcore_nurbs::tspline::attach::StopPin;
use solidcore_nurbs::tspline::{ChartDef, Join, Segment};
use std::f64::consts::PI;
use std::fmt::Write as _;

/// [`attached_sheet_on`] with every side Spread: a test about something other than the band, which
/// measures the cage's own strips (their rectangles, their columns), pins the cage's reach.
fn spread_on(ts: &TSpline, ties: &[(usize, Tie<'_>)]) -> Result<AttachedSheet> {
    let tied: Vec<(usize, Tied<'_>)> = ties
        .iter()
        .map(|(c, t)| (*c, Tied::Edges(t.clone())))
        .collect();
    attached_sheet_banded(ts, &tied, &[], &[], &vec![Band::Spread; ties.len()])
}

/// [`spread_on`] with every tie a side of chart 0, as [`attached_sheet`].
fn spread(ts: &TSpline, ties: &[Tie<'_>]) -> Result<AttachedSheet> {
    let on: Vec<(usize, Tie<'_>)> = ties.iter().map(|t| (0, t.clone())).collect();
    spread_on(ts, &on)
}

/// The record edge between the vertices at `a` and `b`, and whether it runs from `a` to `b`.
fn edge_between(rec: &Brep, a: [f64; 3], b: [f64; 3]) -> (usize, bool) {
    let near = |p: [f64; 3], q: [f64; 3]| (0..3).all(|k| (p[k] - q[k]).abs() < 1e-9);
    let at = |v: u32| rec.vertices[v as usize].point;
    for (i, e) in rec.edges.iter().enumerate() {
        let [v0, v1] = e.vertices;
        if near(at(v0), a) && near(at(v1), b) {
            return (i, true);
        }
        if near(at(v0), b) && near(at(v1), a) {
            return (i, false);
        }
    }
    panic!("no edge between {a:?} and {b:?}");
}

/// The faces that use edge `e`, each once.
fn faces_of(rec: &Brep, e: usize) -> Vec<usize> {
    let mut out: Vec<usize> = rec.edges[e].uses.iter().map(|u| u.face as usize).collect();
    out.sort_unstable();
    out.dedup();
    out
}

/// The box [0, 10] x [-10, 0] x [-10, 0]: its top face at z = 0, its front face at y = 0.
fn block() -> Brep {
    make_box([0.0, -10.0, -10.0], [10.0, 10.0, 10.0])
        .unwrap()
        .to_record()
        .unwrap()
        .0
}

/// The faces whose rectangle starts at t = 0: the strips and corners along side T0.
fn along_t0(out: &AttachedSheet) -> Vec<&SheetFace> {
    let mut v: Vec<&SheetFace> = out.faces.iter().filter(|f| f.rect[1][0] == 0.0).collect();
    v.sort_by(|a, b| a.rect[0][0].total_cmp(&b.rect[0][0]));
    v
}

/// The half cylinder of radius 10 about z over y >= 0, from z = 0 to 40: its top edge is a
/// rational arc of two pieces on the cylinder's NURBS form.
fn half_cylinder() -> Brep {
    let arc = Profile::Arc {
        center: [0.0; 3],
        axis: [0.0, 0.0, 1.0],
        reference: [1.0, 0.0, 0.0],
        radius: 10.0,
        start: 0.0,
        end: PI,
    };
    let body = extrude(
        &[arc],
        [0.0, 0.0, 1.0],
        40.0,
        0.0,
        DraftCorner::Round,
        false,
    )
    .unwrap();
    body.to_record().unwrap().0
}

/// A wall over the same half circle at z = 45, up to z = 55, its bottom edge a cubic spline
/// of three Bézier pieces of 60 degrees each, joined C1 (interior knots of multiplicity 3).
fn spline_wall() -> Brep {
    let k = 4.0 / 3.0 * det::tan(PI / 12.0) * 10.0;
    let at = |a: f64| {
        let (s, c) = det::sin_cos(a);
        ([10.0 * c, 10.0 * s], [-s, c])
    };
    let mut points = Vec::new();
    for j in 0..3 {
        let (a0, a1) = (PI / 3.0 * f64::from(j), PI / 3.0 * f64::from(j + 1));
        let ([x0, y0], [tx0, ty0]) = at(a0);
        let ([x1, y1], [tx1, ty1]) = at(a1);
        if j == 0 {
            points.push([x0, y0, 45.0, 1.0]);
        }
        points.push([x0 + k * tx0, y0 + k * ty0, 45.0, 1.0]);
        points.push([x1 - k * tx1, y1 - k * ty1, 45.0, 1.0]);
        points.push([x1, y1, 45.0, 1.0]);
    }
    let knots = vec![
        0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 2.0, 2.0, 2.0, 3.0, 3.0, 3.0, 3.0,
    ];
    let profile = Profile::Nurbs {
        degree: 3,
        points,
        knots,
    };
    let body = extrude(
        &[profile],
        [0.0, 0.0, 1.0],
        10.0,
        0.0,
        DraftCorner::Round,
        false,
    )
    .unwrap();
    body.to_record().unwrap().0
}

/// The angle (radians) between two normals: a half turn where they are opposite.
fn normals_apart(l: Vec3, r: Vec3) -> f64 {
    for n in [l, r] {
        let size = n.length();
        assert!(size > 0.0 && size.is_finite(), "no normal: {n:?}");
    }
    det::atan2(l.cross(r).length(), l.dot(r))
}

/// The largest angle (radians) between a face's normals on the two sides of each of its
/// interior knots of full multiplicity, at 5 parameters across each, by the kernel's
/// derivatives.
fn joint_normal_jump(face: &SheetFace) -> f64 {
    let net = surface_from_nurbs(&face.surface).unwrap();
    let normal = |u: f64, v: f64, us: Span, vs: Span| {
        let d = net.derivs(u, v, us, vs, false, 1, 1).unwrap();
        d[1][0].cross(d[0][1])
    };
    let mut worst = 0.0f64;
    for along_u in [true, false] {
        let (knots, p) = if along_u {
            (net.u_knots().to_vec(), net.p())
        } else {
            (net.v_knots().to_vec(), net.q())
        };
        let (lo, hi) = (knots[0], knots[knots.len() - 1]);
        let [o0, o1] = if along_u { face.rect[1] } else { face.rect[0] };
        let mut at = knots.clone();
        at.dedup();
        for x in at.into_iter().filter(|&x| x > lo && x < hi) {
            if knots.iter().filter(|&&k| k == x).count() < p {
                continue;
            }
            for j in 0..=4 {
                let y = o0 + (o1 - o0) * f64::from(j) / 4.0;
                let ys = if y >= o1 { Span::Right } else { Span::Left };
                let (l, r) = if along_u {
                    (normal(x, y, Span::Left, ys), normal(x, y, Span::Right, ys))
                } else {
                    (normal(y, x, ys, Span::Left), normal(y, x, ys, Span::Right))
                };
                worst = worst.max(normals_apart(l, r));
            }
        }
    }
    worst
}

/// The smallest seam angle the kernel's measure can tell from 0 (radians): its `acos` of a dot
/// product of unit normals within `δ = 8u` of 1 reads up to `acos(1 − δ) ≤ √(2δ)(1 + δ)`, about
/// 4.2e-8 (`query::continuity::seam_angle_rounding` at 0, derived there). Normals equal to
/// rounding read anywhere from 0 to this: one ulp under 1 alone reads `2^−26` ≈ 1.49e-8.
fn angle_floor() -> f64 {
    solidcore::query::continuity::seam_angle_rounding(0.0)
}

/// G2 on both sides, to a rational arc of two pieces and to a C1 spline of three, with the
/// cage's free row leaning along the edges: each side holds its order, every weight is
/// positive, the strips have no crease at the edges' joints (the lean is 0 there), and each
/// face's offset is certified, as thickening the sheet asks. Under the app's fixes the arc's wall
/// is a cylinder whose form runs in arc length, so the arc's middle knot reaches the side's
/// middle cage line through an affine map, one ulp off: no two of a face's knots may lie within
/// 1e-12 (`strip`'s Knots that are one), else a span of rounding width breaks the face.
#[test]
fn g2_to_an_arc_and_a_spline_holds_with_no_crease_at_their_joints() {
    crate::test_corpus::rig_fixes();
    let out = g2_to_an_arc_and_a_spline().unwrap();
    for seam in &out.seams {
        assert!(
            seam.exact,
            "{:?}: an iso line of the neighbour's NURBS form",
            seam.side
        );
        assert!(seam.gap < 1e-9, "{:?}: gap {}", seam.side, seam.gap);
        assert!(
            seam.angle <= angle_floor(),
            "{:?}: angle {}",
            seam.side,
            seam.angle
        );
        assert!(
            seam.curvature < 1e-7,
            "{:?}: curvature jump {}",
            seam.side,
            seam.curvature
        );
    }
    let k = Kernel::default();
    for f in &out.faces {
        assert!(
            f.surface.homogeneous().iter().all(|h| h.w > 0.0),
            "a weight that is not positive on the face over {:?}",
            f.rect
        );
        // no span of rounding width: knots that are one in exact arithmetic are one value
        for knots in f.surface.knots() {
            let mut distinct = knots.clone();
            distinct.dedup();
            assert!(
                distinct.windows(2).all(|w| w[1] - w[0] > 1e-12),
                "knots within 1e-12 on the face over {:?}: {distinct:?}",
                f.rect
            );
        }
        let jump = joint_normal_jump(f);
        assert!(
            jump < 1e-6,
            "a crease of {jump} inside the face over {:?}",
            f.rect
        );
        let net = surface_from_nurbs(&f.surface).unwrap();
        certified_offset(&k, &net, 1.0, 1e-4)
            .unwrap_or_else(|e| panic!("the face over {:?} does not offset: {e}", f.rect));
    }
}

/// The sheet of [`g2_to_an_arc_and_a_spline_holds_with_no_crease_at_their_joints`]: a cage on the
/// half cylinder, its middle row turned along the edges, tied at G2 to the cylinder's arc and to
/// the spline wall's edge.
fn g2_to_an_arc_and_a_spline() -> Result<AttachedSheet> {
    let (cyl, wall) = (half_cylinder(), spline_wall());
    let (e0, r0) = edge_between(&cyl, [10.0, 0.0, 40.0], [-10.0, 0.0, 40.0]);
    let (e1, r1) = edge_between(&wall, [10.0, 0.0, 45.0], [-10.0, 0.0, 45.0]);
    // a cage on the cylinder between the edges, its middle row turned along them
    let flat = TSpline::flat_cage([10.0, 5.0], [4, 2], 3).unwrap();
    let points: Vec<solidcore_record::Vec3> = flat
        .points()
        .iter()
        .map(|p| {
            let lean = if p.y == 2.5 { 0.8 } else { 0.0 };
            let (s, c) = det::sin_cos(PI * (p.x + lean) / 10.0);
            solidcore_record::Vec3::new(10.0 * c, 10.0 * s, 40.0 + p.y)
        })
        .collect();
    let cage = TSpline::new(flat.mesh().clone(), flat.degree(), &points, &flat.weights()).unwrap();
    let ties = [
        Tie {
            side: Side::T0,
            order: 2,
            target: &cyl,
            chain: vec![(e0, r0)],
            pins: Vec::new(),
        },
        Tie {
            side: Side::T1,
            order: 2,
            target: &wall,
            chain: vec![(e1, r1)],
            pins: Vec::new(),
        },
    ];
    attached_sheet(&cage, &ties)
}

#[test]
fn a_chain_across_a_crease_shares_its_column_and_holds_g1_on_each_side() {
    crate::test_corpus::rig_fixes();
    // the box's top front edge, then its front right edge down: pinned to the top face and to
    // the right face, two planes at 90 degrees across the vertex at (10, 0, 0)
    let rec = block();
    let (e1, r1) = edge_between(&rec, [0.0, 0.0, 0.0], [10.0, 0.0, 0.0]);
    let (e2, r2) = edge_between(&rec, [10.0, 0.0, 0.0], [10.0, 0.0, -10.0]);
    let (f1, f2) = (faces_of(&rec, e1), faces_of(&rec, e2));
    let top = *f1.iter().find(|f| !f2.contains(f)).unwrap();
    let right = *f2.iter().find(|f| !f1.contains(f)).unwrap();
    let cage = TSpline::flat_cage([20.0, 5.0], [4, 2], 3).unwrap();
    let ties = [Tie {
        side: Side::T0,
        order: 1,
        target: &rec,
        chain: vec![(e1, r1), (e2, r2)],
        pins: vec![(e1, top), (e2, right)],
    }];
    let out = attached_sheet(&cage, &ties).unwrap();
    let seam = &out.seams[0];
    // The two planes meet in the line along -y, and the cage's free row leaves along it: one
    // cross vector at the vertex lies in both tangent planes, so G1 holds exactly on each side up
    // to the vertex (the sheet itself creases there, between its two strip faces) and nothing
    // fades. A vertex whose planes share no leaving direction fades: `targets`' crease test.
    assert!(seam.exact, "G1 on each side up to the vertex, with no fade");
    assert!(
        seam.gap < 1e-9,
        "G0 everywhere, the vertex included: gap {}",
        seam.gap
    );
    assert!(
        seam.angle < 1e-7,
        "G1 along each edge: angle {}",
        seam.angle
    );
    // one strip per edge, sharing their column at the vertex bit for bit
    let strips = along_t0(&out);
    assert_eq!(strips.len(), 2);
    let (a, b) = (&strips[0].surface, &strips[1].surface);
    let ([na, ma], [_, mb]) = (a.count(), b.count());
    assert_eq!(ma, mb);
    for j in 0..ma {
        assert_eq!(
            a.point(na - 1, j),
            b.point(0, j),
            "row {j} of the shared column"
        );
    }
    assert_eq!(out.flips.len(), 2);
    assert!(out.flips.iter().all(|f| f.pinned));
    assert_eq!(out.flips[0].faces[0], top);
    assert_eq!(out.flips[1].faces[0], right);
}

#[test]
fn a_closed_chain_and_a_wrap_round_a_convex_corner_are_refused() {
    crate::test_corpus::rig_fixes();
    let rec = block();
    let cage = TSpline::flat_cage([10.0, 5.0], [4, 2], 3).unwrap();
    let (e1, r1) = edge_between(&rec, [0.0, 0.0, 0.0], [10.0, 0.0, 0.0]);
    // the top face: every vertex of its loop at z = 0
    let top = faces_of(&rec, e1)
        .into_iter()
        .find(|&f| {
            let Loop::Edges { edges } = &rec.faces[f].loops[0] else {
                return false;
            };
            edges.iter().all(|oe| {
                rec.edges[oe.edge as usize]
                    .vertices
                    .iter()
                    .all(|&v| rec.vertices[v as usize].point[2].abs() < 1e-9)
            })
        })
        .unwrap();
    let Loop::Edges { edges } = &rec.faces[top].loops[0] else {
        panic!("the top face's loop is an edge loop");
    };
    let closed: Vec<(usize, bool)> = edges
        .iter()
        .map(|oe| (oe.edge as usize, oe.forward))
        .collect();
    let ties = [Tie {
        side: Side::T0,
        order: 1,
        target: &rec,
        chain: closed,
        pins: Vec::new(),
    }];
    let refused = attached_sheet(&cage, &ties).unwrap_err();
    assert!(
        matches!(refused, Error::Refused { reason, .. } if reason.contains("closed")),
        "a closed chain: {refused:?}"
    );
    // T0 on the top front edge and S0 on the top left edge, both tangent: at their corner the
    // sheet would have to wrap round the box's convex corner
    let (e3, r3) = edge_between(&rec, [0.0, 0.0, 0.0], [0.0, -10.0, 0.0]);
    let tie = |side: Side, chain: Vec<(usize, bool)>| Tie {
        side,
        order: 1,
        target: &rec,
        chain,
        pins: Vec::new(),
    };
    let ties = [tie(Side::T0, vec![(e1, r1)]), tie(Side::S0, vec![(e3, r3)])];
    let refused = attached_sheet(&cage, &ties).unwrap_err();
    assert!(
        matches!(
            refused,
            Error::Refused { reason, .. }
                if reason.contains("wrap") && reason.contains("sides S0 and T0") && reason.contains("Touch (G0)")
        ),
        "a sheet wrapping a convex corner: {refused:?}"
    );
}

/// The largest distance between two faces along every side they share (rectangles of one
/// domain meeting on a line), sampled at 17 parameters of the common part, and how many such
/// sides there are.
fn shared_sides(out: &AttachedSheet) -> (f64, usize) {
    let (mut worst, mut count) = (0.0f64, 0);
    for (i, a) in out.faces.iter().enumerate() {
        for b in out.faces.iter().skip(i + 1) {
            // `k` is the parameter the common side is constant in (0: s, 1: t)
            for k in 0..2 {
                let o = 1 - k;
                let at = if a.rect[k][1] == b.rect[k][0] {
                    a.rect[k][1]
                } else if a.rect[k][0] == b.rect[k][1] {
                    a.rect[k][0]
                } else {
                    continue;
                };
                let (lo, hi) = (
                    a.rect[o][0].max(b.rect[o][0]),
                    a.rect[o][1].min(b.rect[o][1]),
                );
                if hi <= lo {
                    continue;
                }
                count += 1;
                for j in 0..=16 {
                    let x = lo + (hi - lo) * f64::from(j) / 16.0;
                    let (s, t) = if k == 0 { (at, x) } else { (x, at) };
                    let (p, q) = (a.surface.eval(s, t).unwrap(), b.surface.eval(s, t).unwrap());
                    worst = worst.max(Vec3::from(p - q).length());
                }
            }
        }
    }
    (worst, count)
}

/// The face of `rec` whose outer loop's vertices all satisfy `on`.
fn face_where(rec: &Brep, on: impl Fn([f64; 3]) -> bool) -> usize {
    (0..rec.faces.len())
        .find(|&f| {
            let Loop::Edges { edges } = &rec.faces[f].loops[0] else {
                return false;
            };
            edges.iter().all(|oe| {
                rec.edges[oe.edge as usize]
                    .vertices
                    .iter()
                    .all(|&v| on(rec.vertices[v as usize].point))
            })
        })
        .unwrap()
}

/// The box [0, 10] x [-2, 0] x [-10, 0]; side T0 along the top's short left edge and then its
/// front edge, so its vertex at (0, 0, 0) falls at 2/12 of the side, inside the corner face where
/// side S0 (down the back left edge) is attached too. At G0, and at G2/G2 with T0's two edges
/// pinned to the top and the front (an incompatible vertex inside the corner face, which fades)
/// and S0's to the back: the corner face is split at the vertex, every two faces meet along
/// their common side, and the side passes through the vertex (G0 there).
#[test]
fn a_corner_split_at_a_chain_vertex_meets_its_neighbours() {
    crate::test_corpus::rig_fixes();
    let rec = make_box([0.0, -2.0, -10.0], [10.0, 2.0, 10.0])
        .unwrap()
        .to_record()
        .unwrap()
        .0;
    let (e1, r1) = edge_between(&rec, [0.0, -2.0, 0.0], [0.0, 0.0, 0.0]);
    let (e2, r2) = edge_between(&rec, [0.0, 0.0, 0.0], [10.0, 0.0, 0.0]);
    let (e3, r3) = edge_between(&rec, [0.0, -2.0, 0.0], [0.0, -2.0, -10.0]);
    let top = face_where(&rec, |p| p[2] == 0.0);
    let front = face_where(&rec, |p| p[1] == 0.0);
    let back = face_where(&rec, |p| p[1] == -2.0);
    let cage = TSpline::flat_cage([12.0, 5.0], [4, 2], 3).unwrap();
    for order in [0, 2] {
        let pinned = |pins: Vec<(usize, usize)>| if order == 0 { Vec::new() } else { pins };
        let tie = |side: Side, chain: Vec<(usize, bool)>, pins| Tie {
            side,
            order,
            target: &rec,
            chain,
            pins,
        };
        let ties = [
            tie(
                Side::T0,
                vec![(e1, r1), (e2, r2)],
                pinned(vec![(e1, top), (e2, front)]),
            ),
            tie(Side::S0, vec![(e3, r3)], pinned(vec![(e3, back)])),
        ];
        let out = spread(&cage, &ties).unwrap();
        for seam in &out.seams {
            assert!(
                seam.gap < 1e-9,
                "G{order} {:?}: gap {}",
                seam.side,
                seam.gap
            );
            assert!(
                seam.corners.iter().flatten().count() == 1,
                "G{order}: {seam:?}"
            );
        }
        if order == 0 {
            assert!(out.seams.iter().all(|s| s.exact), "G0 is exact");
        } else {
            assert!(!out.seams[0].exact, "G2: T0's vertex fades");
        }
        // the corner face [0, 1] x [0, 1] in two at the vertex: core, two strips, two corner pieces
        let corner: Vec<&SheetFace> = out
            .faces
            .iter()
            .filter(|f| f.rect[0][1] <= 1.0 && f.rect[1] == [0.0, 1.0])
            .collect();
        let rects: Vec<_> = out.faces.iter().map(|f| f.rect).collect();
        assert_eq!(corner.len(), 2, "G{order}: {rects:?}");
        assert_eq!(out.faces.len(), 5);
        // watertight: the two corner pieces, the corner and each strip, each strip and the core
        // (guards the corner block as one sum of both sides' changes on the cage's face: picking
        // coefficients by index after the knot union cracked it from the S0 strip at G2/G2)
        let (gap, sides) = shared_sides(&out);
        assert_eq!(sides, 6);
        assert!(
            gap < 1e-9,
            "G{order}: faces part along a common side by {gap}"
        );
        // the side passes through the chain's vertex at the split
        let first = corner.iter().find(|f| f.rect[0][0] == 0.0).unwrap();
        let p = first.surface.eval(first.rect[0][1], 0.0).unwrap();
        assert!(
            Vec3::from(p).length() < 1e-9,
            "G{order}: the vertex at the split: {p:?}"
        );
    }
}

/// Per-edge orders: the box [0, 10] x [-5, 0] x [-10, 0], side T0 tied
/// to the top's short left edge at Touch and then its front edge at Curvature (pinned to the
/// front), side S0 down the back left edge at Tangent (pinned to the back), so the corner they
/// share is Touch meeting Tangent and T0's order drops from G2 to G0 at (0, 0, 0), a third of the
/// way along it, between two strips. The cage's parameters are knot units: T0 runs over s in
/// [0, 4], so the vertex is at s = 4 · 5/15 = 4/3, past the corner face [0, 1] (S0's first span
/// across), and the ease covers the span that holds it, length 1, to s = 7/3. Every seam holds G0
/// and its corner, and every two faces meet; the two strips at the vertex share their column bit
/// for bit; the front edge's strip holds G2 to the front (its cross derivatives in the plane
/// y = 0) from one cage span past the vertex on.
#[test]
fn a_side_of_touch_then_curvature_eases_at_the_vertex_and_holds_each_order() {
    crate::test_corpus::rig_fixes();
    let rec = make_box([0.0, -5.0, -10.0], [10.0, 5.0, 10.0])
        .unwrap()
        .to_record()
        .unwrap()
        .0;
    let (e1, r1) = edge_between(&rec, [0.0, -5.0, 0.0], [0.0, 0.0, 0.0]);
    let (e2, r2) = edge_between(&rec, [0.0, 0.0, 0.0], [10.0, 0.0, 0.0]);
    let (e3, r3) = edge_between(&rec, [0.0, -5.0, 0.0], [0.0, -5.0, -10.0]);
    let front = face_where(&rec, |p| p[1] == 0.0);
    let back = face_where(&rec, |p| p[1] == -5.0);
    let cage = TSpline::flat_cage([15.0, 5.0], [4, 2], 3).unwrap();
    let ties = [
        (
            0,
            Tied::Edges(Tie {
                side: Side::T0,
                order: 2,
                target: &rec,
                chain: vec![(e1, r1), (e2, r2)],
                pins: vec![(e2, front)],
            }),
        ),
        (
            0,
            Tied::Edges(Tie {
                side: Side::S0,
                order: 1,
                target: &rec,
                chain: vec![(e3, r3)],
                pins: vec![(e3, back)],
            }),
        ),
    ];
    // T0's first edge at Touch, its second at the tie's Curvature
    let orders = [vec![(0, 0)], Vec::new()];
    let out = attached_sheet_banded(&cage, &ties, &[], &orders, &[Band::Spread; 2]).unwrap();
    for seam in &out.seams {
        assert!(seam.gap < 1e-9, "{:?}: gap {}", seam.side, seam.gap);
        assert_eq!(seam.corners.iter().flatten().count(), 1, "{seam:?}");
        assert!(seam.join_mismatch < 1e-9, "{seam:?}");
    }
    let (gap, _) = shared_sides(&out);
    assert!(gap < 1e-9, "faces part along a common side by {gap}");
    // T0's two strips past the corner face, met at the vertex
    let mut strips: Vec<&SheetFace> = out
        .faces
        .iter()
        .filter(|f| f.rect[1][0] == 0.0 && f.rect[0][0] > 0.5)
        .collect();
    strips.sort_by(|a, b| a.rect[0][0].total_cmp(&b.rect[0][0]));
    let rects: Vec<_> = out.faces.iter().map(|f| f.rect).collect();
    assert_eq!(strips.len(), 2, "{rects:?}");
    let (touch, curvature) = (strips[0], strips[1]);
    let v = curvature.rect[0][0];
    assert!((v - 4.0 / 3.0).abs() < 1e-9, "the vertex at {v}");
    let p = curvature.surface.eval(v, 0.0).unwrap();
    assert!(Vec3::from(p).length() < 1e-9, "the vertex: {p:?}");
    let (a, b) = (&touch.surface, &curvature.surface);
    let ([na, ma], [_, mb]) = (a.count(), b.count());
    assert_eq!(ma, mb, "one degree across");
    for j in 0..ma {
        assert_eq!(
            a.point(na - 1, j),
            b.point(0, j),
            "row {j} of the column at the vertex"
        );
    }
    // G2 to the front past the ease (one cage span, 1, from the vertex)
    let net = surface_from_nurbs(b).unwrap();
    let hi = curvature.rect[0][1];
    for s in [2.5, 3.0, 3.5, 4.0] {
        let span = if s >= hi { Span::Right } else { Span::Left };
        let d = net.derivs(s, 0.0, span, Span::Left, false, 0, 2).unwrap();
        assert!(d[0][1].y.abs() < 1e-9, "S_t at {s}: {:?}", d[0][1]);
        assert!(d[0][2].y.abs() < 1e-9, "S_tt at {s}: {:?}", d[0][2]);
    }
}

/// A sheet attached along a line running on smoothly into an arc, its free row at an angle `φ` to
/// the wall beside them, at Tangent and Curvature. At the smooth vertex the sheet leaves with its
/// free row's part square to the edge turned into the wall's plane, so its pull there is that
/// part's length, `|ê × D|` (`ê` the edge's direction, `D` the cage's free row, both read here), at
/// every `φ`: along the wall, steep to it, square to it, and leaning back over it. It was the row's
/// projection, `cos φ` of it: 0.17 of 2 at 85°, and nothing at 90°, where the seam was 90° off.
/// With `D` one row spacing (2) long, less only what the arc's bending draws the row in by (under a
/// tenth here: the row turns by 15/40 rad over three columns), the pull is above 1.8 throughout.
/// Read on the plain sheet. It is the sheet made, but for where the kernel's check refuses it: at Tangent, square
/// to the wall, a side of it leaves a free end along the edge.
#[test]
fn a_steep_sheet_keeps_its_pull_where_a_line_runs_on_into_an_arc() {
    crate::test_corpus::rig_fixes();
    let (len, radius) = (15.0, 40.0);
    let wall = extrude(
        &[
            Profile::Line {
                start: [-len, 0.0, 0.0],
                end: [0.0, 0.0, 0.0],
            },
            Profile::Arc {
                center: [0.0, radius, 0.0],
                axis: [0.0, 0.0, 1.0],
                reference: [0.0, -1.0, 0.0],
                radius,
                start: 0.0,
                end: len / radius,
            },
        ],
        [0.0, 0.0, 1.0],
        10.0,
        0.0,
        DraftCorner::Round,
        false,
    )
    .unwrap();
    let rec = wall.to_record().unwrap().0;
    let (sin, cos) = det::sin_cos(len / radius);
    let vertex = [0.0, 0.0, 10.0];
    let chain = vec![
        edge_between(&rec, [-len, 0.0, 10.0], vertex),
        edge_between(&rec, vertex, [radius * sin, radius * (1.0 - cos), 10.0]),
    ];
    let flat = TSpline::flat_cage([2.0 * len, 6.0], [5, 3], 3).unwrap();
    let low = flat
        .points()
        .iter()
        .fold([f64::INFINITY; 2], |a, p| [a[0].min(p.x), a[1].min(p.y)]);
    for order in [1, 2] {
        for phi in [0.0f64, 45.0, 85.0, 90.0, 95.0] {
            let (rise, off) = (det::cos(phi.to_radians()), det::sin(phi.to_radians()));
            let points: Vec<solidcore_record::Vec3> = flat
                .points()
                .iter()
                .map(|p| {
                    // the frame's columns run one spacing past the chain's ends, on its own lines
                    let (s, t) = (p.x - low[0] - len, p.y - low[1]);
                    let (sa, ca) = det::sin_cos(s.max(0.0) / radius);
                    let at = [s.min(0.0) + radius * sa, radius * (1.0 - ca)];
                    let d = off * t;
                    solidcore_record::Vec3::new(at[0] - sa * d, at[1] + ca * d, 10.0 + rise * t)
                })
                .collect();
            let cage =
                TSpline::new(flat.mesh().clone(), flat.degree(), &points, &flat.weights()).unwrap();
            let tie = Tie {
                side: Side::T0,
                order,
                target: &rec,
                chain: chain.clone(),
                pins: Vec::new(),
            };
            let made = attached_sheet(&cage, std::slice::from_ref(&tie)).unwrap();
            let ties = [(0, Tied::Edges(tie))];
            let out = attached_with(&cage, &ties, &[], &[], &[], Told::Attach, Way::Plain);
            let out = out.unwrap().sheet;
            let valid = |sheet: &AttachedSheet| {
                let rec = crate::tspline_sheet::sheet_record(&sheet.faces, 1e-6).unwrap();
                let body = Body::from_record(&rec, false).unwrap().0;
                body.check(crate::check::CheckLevel::All)
                    .unwrap()
                    .is_valid()
            };
            assert!(valid(&made), "G{order} at {phi}°: the sheet as made");
            assert_eq!(
                valid(&out),
                made.faces == out.faces,
                "G{order} at {phi}°: another sheet than the plain one, and the plain one is sound, or it is not"
            );
            let angle = out.seams[0].angle;
            assert!(
                angle <= angle_floor(),
                "G{order} at {phi}°: the seam is {}° off",
                angle.to_degrees()
            );
            // two edges of one length on a side of 5 spans: the vertex is at 2.5
            let d = Vec3::from(cage.free_direction_on(0, Side::T0, order, 2.5).unwrap());
            let want = Vec3::X.cross(d).length();
            assert!(want > 1.8, "G{order} at {phi}°: a free row of {want}");
            let mut found = 0;
            for f in along_t0(&out) {
                if !(f.rect[0][0]..=f.rect[0][1]).contains(&2.5) {
                    continue;
                }
                let (_, _, across) = f.surface.derivs([2.5, 0.0]).unwrap();
                let pull = Vec3::from(across);
                assert!(
                    (pull - Vec3::Z * want).length() <= 1e-9 * want,
                    "G{order} at {phi}°: the pull is {pull:?}, the free row's part is {want} long"
                );
                found += 1;
            }
            assert!(found > 0, "no strip holds the vertex");
        }
    }
}

/// [`a_steep_sheet_keeps_its_pull_where_a_line_runs_on_into_an_arc`] with rows that lean, as they do
/// where the plain sheet has a fault. The rows lean with `D` beside the free ends, but at the vertex the
/// wall's bend jumps by `1/R`, so there a row `order / 3 · |D|` out may lean by as much of `|D|` as turns it
/// 1e-4 rad out of a tangent plane (`lean`'s limit): `3e-4 R / order` at most.
#[test]
fn a_steep_sheet_whose_rows_lean_keeps_its_pull_where_a_line_runs_on_into_an_arc() {
    crate::test_corpus::rig_fixes();
    let (len, radius) = (15.0, 40.0);
    let wall = extrude(
        &[
            Profile::Line {
                start: [-len, 0.0, 0.0],
                end: [0.0, 0.0, 0.0],
            },
            Profile::Arc {
                center: [0.0, radius, 0.0],
                axis: [0.0, 0.0, 1.0],
                reference: [0.0, -1.0, 0.0],
                radius,
                start: 0.0,
                end: len / radius,
            },
        ],
        [0.0, 0.0, 1.0],
        10.0,
        0.0,
        DraftCorner::Round,
        false,
    )
    .unwrap();
    let rec = wall.to_record().unwrap().0;
    let (sin, cos) = det::sin_cos(len / radius);
    let vertex = [0.0, 0.0, 10.0];
    let chain = vec![
        edge_between(&rec, [-len, 0.0, 10.0], vertex),
        edge_between(&rec, vertex, [radius * sin, radius * (1.0 - cos), 10.0]),
    ];
    let flat = TSpline::flat_cage([2.0 * len, 6.0], [5, 3], 3).unwrap();
    let low = flat
        .points()
        .iter()
        .fold([f64::INFINITY; 2], |a, p| [a[0].min(p.x), a[1].min(p.y)]);
    for order in [1, 2] {
        for phi in [0.0f64, 45.0, 85.0, 90.0, 95.0] {
            let (rise, off) = (det::cos(phi.to_radians()), det::sin(phi.to_radians()));
            let points: Vec<solidcore_record::Vec3> = flat
                .points()
                .iter()
                .map(|p| {
                    // the frame's columns run one spacing past the chain's ends, on its own lines
                    let (s, t) = (p.x - low[0] - len, p.y - low[1]);
                    let (sa, ca) = det::sin_cos(s.max(0.0) / radius);
                    let at = [s.min(0.0) + radius * sa, radius * (1.0 - ca)];
                    let d = off * t;
                    solidcore_record::Vec3::new(at[0] - sa * d, at[1] + ca * d, 10.0 + rise * t)
                })
                .collect();
            let cage =
                TSpline::new(flat.mesh().clone(), flat.degree(), &points, &flat.weights()).unwrap();
            let tie = Tie {
                side: Side::T0,
                order,
                target: &rec,
                chain: chain.clone(),
                pins: Vec::new(),
            };
            let out = leaning_sheet(&cage, &[(0, tie.into())]);
            let angle = out.seams[0].angle;
            assert!(
                angle <= angle_floor(),
                "G{order} at {phi}°: the seam is {}° off",
                angle.to_degrees()
            );
            // the vertex is where the chain's speed is continuous on the side of 5 spans: the line
            // runs at its length over its own parameter, and the arc, a rational quadratic of middle
            // weight `cos(δ/2)` and middle point `r tan(δ/2)` from its start, leaves at `2 r sin(δ/2)`
            let leaves = 2.0 * radius * det::sin(0.5 * len / radius);
            let want = 5.0 * len / (len + leaves);
            let at = along_t0(&out)
                .iter()
                .map(|f| f.rect[0][1])
                .find(|u| (u - want).abs() < 1e-12)
                .unwrap_or_else(|| panic!("G{order} at {phi}°: no strip ends at {want}"));
            let d = Vec3::from(cage.free_direction_on(0, Side::T0, order, at).unwrap());
            let want = Vec3::X.cross(d).length();
            assert!(want > 1.8, "G{order} at {phi}°: a free row of {want}");
            let mut found = 0;
            for f in along_t0(&out) {
                if !(f.rect[0][0]..=f.rect[0][1]).contains(&at) {
                    continue;
                }
                let (_, _, across) = f.surface.derivs([at, 0.0]).unwrap();
                let pull = Vec3::from(across);
                assert!(
                    (pull - Vec3::Z * want).length() <= 3e-4 * radius / order as f64,
                    "G{order} at {phi}°: the pull is {pull:?}, the free row's part is {want} long"
                );
                found += 1;
            }
            assert!(found > 0, "no strip holds the vertex");
        }
    }
}

/// The block `[0, 20] x [0, 20] x [0, 10]` less the quadrant `[10, 20] x [10, 20]`: an L whose
/// notch has a reflex corner at `(10, 10, 10)` on the top.
fn notched() -> Brep {
    let p = |x: f64, y: f64| [x, y, 0.0];
    let corners = [
        p(0.0, 0.0),
        p(20.0, 0.0),
        p(20.0, 10.0),
        p(10.0, 10.0),
        p(10.0, 20.0),
        p(0.0, 20.0),
    ];
    let profile: Vec<Profile> = corners
        .iter()
        .zip(corners.iter().cycle().skip(1))
        .map(|(&start, &end)| Profile::Line { start, end })
        .collect();
    let body = extrude(
        &profile,
        [0.0, 0.0, 1.0],
        10.0,
        0.0,
        DraftCorner::Round,
        true,
    )
    .unwrap();
    body.to_record().unwrap().0
}

/// A flat sheet filling the notch of [`notched`]'s top, T0 on the notch's edge along x and S0 on
/// its edge along y, both continuing the top face: the corner the two sides share is
/// compatible (one plane on both sides), so at G1 and at G2 both seams are exact, every corner
/// face holds both orders to rounding, and each side reports the corner held fully. So with each
/// side spread, both thin (at the least and at the most band) and one of each: the corner's
/// targets are planned on the saved cage, so the corner face is the
/// band's (its far sides at the band's first line, `f / (k + 1)` of the cell, 1 here), no face is
/// thinner than the least band's first span, and the corner holds as without the band. The saved
/// cage keeps no band line and locks a thin side's frame and edge rows only (its first inner row
/// is free at G2, as at G1); the band's inner edge, where the sheet is the flat saved cage's,
/// lies `f` cells of 2.5 mm from the side, and the flat band reports no radius below 10⁶ mm (the
/// faces lie in z = 10 to 10⁻⁹ over spans of 0.25 mm and more, so their second derivatives' normal
/// parts are at most about 10⁻⁸). With no band given, a side is spread at every order.
#[test]
fn a_compatible_corner_holds_both_sides_orders_up_to_and_at_the_corner() {
    crate::test_corpus::rig_fixes();
    let rec = notched();
    let (e1, r1) = edge_between(&rec, [20.0, 10.0, 10.0], [10.0, 10.0, 10.0]);
    let (e2, r2) = edge_between(&rec, [10.0, 10.0, 10.0], [10.0, 20.0, 10.0]);
    let flat = TSpline::flat_cage([10.0, 10.0], [4, 4], 3).unwrap();
    let points: Vec<solidcore_record::Vec3> = flat
        .points()
        .iter()
        .map(|p| solidcore_record::Vec3::new(10.0 + p.x, 10.0 + p.y, 10.0))
        .collect();
    let cage = TSpline::new(flat.mesh().clone(), flat.degree(), &points, &flat.weights()).unwrap();
    let thin = Band::Thin(BAND_MOST);
    let least = Band::Thin(BAND_LEAST);
    for order in [1, 2] {
        let tie = |side: Side, chain: Vec<(usize, bool)>| Tie {
            side,
            order,
            target: &rec,
            chain,
            pins: Vec::new(),
        };
        let ties = [tie(Side::T0, vec![(e1, r1)]), tie(Side::S0, vec![(e2, r2)])];
        let tied: Vec<(usize, Tied<'_>)> =
            ties.iter().map(|t| (0, Tied::Edges(t.clone()))).collect();
        // the saved cage's locks of two spread sides at G1: a thin side's at either order
        let g1_locks = cage.locked(&[(Side::T0, 1), (Side::S0, 1)]);
        for bands in [
            [Band::Spread, Band::Spread],
            [thin, thin],
            [least, least],
            [thin, Band::Spread],
        ] {
            let case = format!("G{order} {bands:?}");
            let out = attached_sheet_banded(&cage, &tied, &[], &[], &bands).unwrap();
            for (seam, band) in out.seams.iter().zip(bands) {
                assert!(seam.exact, "{case} {:?}: {seam:?}", seam.side);
                assert!(seam.gap < 1e-9, "{case} {:?}: gap {}", seam.side, seam.gap);
                assert!(
                    seam.angle <= angle_floor(),
                    "{case} {:?}: angle {}",
                    seam.side,
                    seam.angle
                );
                if order == 2 {
                    assert!(
                        seam.curvature < 1e-9,
                        "{case}: curvature {}",
                        seam.curvature
                    );
                }
                let held = seam.corners.iter().flatten().collect::<Vec<_>>();
                assert_eq!(held.len(), 1, "{case} {:?}: one corner", seam.side);
                assert!(held[0].full(), "{case}: {:?}", held[0]);
                assert_eq!(held[0].at_point, order);
                match (band, &seam.band) {
                    (Band::Thin(f), Some(b)) => {
                        assert_eq!(b.fraction, f);
                        for w in b.width {
                            assert!((w - f * 2.5).abs() < 1e-9, "{case}: width {w}");
                        }
                        assert!(b.radius.is_none_or(|r| r > 1e6), "{case}: {b:?}");
                        assert!(!b.inner.is_empty());
                    }
                    (Band::Spread, None) => {}
                    (_, got) => panic!("{case} {:?}: band {got:?}", seam.side),
                }
            }
            // the corner face: the band's first span across each side
            let first = |band: Band| match band {
                Band::Thin(f) => 0.0 + 1.0 * (f * 1.0 / (order + 1) as f64),
                Band::Spread => 1.0,
            };
            let corner = [[0.0, first(bands[1])], [0.0, first(bands[0])]];
            assert!(
                out.faces.iter().any(|f| f.rect == corner),
                "{case}: no corner face {corner:?}"
            );
            let thinnest = out
                .faces
                .iter()
                .map(|f| (f.rect[0][1] - f.rect[0][0]).min(f.rect[1][1] - f.rect[1][0]))
                .fold(f64::INFINITY, f64::min);
            assert!(
                thinnest >= BAND_LEAST / 3.0,
                "{case}: a face {thinnest} thin"
            );
            assert_eq!(
                out.cage.mesh(),
                cage.mesh(),
                "{case}: the saved cage's lines"
            );
            if bands == [thin, thin] {
                assert_eq!(out.locked, g1_locks, "{case}: the saved cage's locks");
                assert_ne!(out.banded.mesh(), cage.mesh(), "{case}: the band's lines");
            }
            // the sheet stays in the top's plane, the corner face included
            for f in &out.faces {
                let [[s0, s1], [t0, t1]] = f.rect;
                for i in 0..=4 {
                    for j in 0..=4 {
                        let (s, t) = (
                            s0 + (s1 - s0) * f64::from(i) / 4.0,
                            t0 + (t1 - t0) * f64::from(j) / 4.0,
                        );
                        let p = f.surface.eval(s, t).unwrap();
                        assert!((p.z - 10.0).abs() < 1e-9, "{case} at ({s}, {t}): {p:?}");
                    }
                }
            }
            let (gap, _) = shared_sides(&out);
            assert!(gap < 1e-9, "{case}: faces part by {gap}");
        }
        let unasked = attached_sheet(&cage, &ties).unwrap();
        assert!(unasked.seams.iter().all(|s| s.band.is_none()), "G{order}");
        assert_eq!(unasked.cage, spread(&cage, &ties).unwrap().cage, "G{order}");
    }
}

/// A thin band changes no target of the side beside it: the sheet of
/// [`a_compatible_corner_holds_both_sides_orders_up_to_and_at_the_corner`], its rows wavy along T0, with
/// S0 spread and thin. The band's lines meet T0 inside its corner face, and its pull is read at the
/// saved cage's lines alone, so `S_t` along T0 is one, to rounding.
#[test]
fn a_thin_band_leaves_the_pull_of_the_side_beside_it() {
    crate::test_corpus::rig_fixes();
    let rec = notched();
    let (e1, r1) = edge_between(&rec, [20.0, 10.0, 10.0], [10.0, 10.0, 10.0]);
    let (e2, r2) = edge_between(&rec, [10.0, 10.0, 10.0], [10.0, 20.0, 10.0]);
    let flat = TSpline::flat_cage([10.0, 10.0], [4, 4], 3).unwrap();
    let points: Vec<solidcore_record::Vec3> = flat
        .points()
        .iter()
        .map(|p| {
            let wave = 1.0 + 0.4 * det::sin(p.x);
            solidcore_record::Vec3::new(10.0 + p.x, 10.0 + p.y * wave, 10.0)
        })
        .collect();
    let cage = TSpline::new(flat.mesh().clone(), flat.degree(), &points, &flat.weights()).unwrap();
    for order in [1, 2] {
        let tied = [(Side::T0, e1, r1), (Side::S0, e2, r2)].map(|(side, e, runs)| {
            let tie = Tie {
                side,
                order,
                target: &rec,
                chain: vec![(e, runs)],
                pins: Vec::new(),
            };
            (0, Tied::Edges(tie))
        });
        let across = [Band::Spread, Band::Thin(BAND_LEAST)].map(|band| {
            let out = attached_sheet_banded(&cage, &tied, &[], &[], &[Band::Spread, band]).unwrap();
            (0..=40)
                .map(|i| {
                    let s = f64::from(i) / 10.0;
                    let f = along_t0(&out)
                        .into_iter()
                        .find(|f| f.rect[0][0] <= s && s <= f.rect[0][1])
                        .unwrap();
                    Vec3::from(f.surface.derivs([s, 0.0]).unwrap().2)
                })
                .collect::<Vec<_>>()
        });
        for (i, (a, b)) in across[0].iter().zip(&across[1]).enumerate() {
            assert!(
                (*a - *b).length() < 1e-9,
                "G{order}, station {i}: {a:?} beside a spread side, {b:?} beside a thin one"
            );
        }
    }
}

/// The point at the fraction `f` of the length of a chain of traced edges, whose parameters run in
/// arc length.
fn along_traced(rec: &Brep, chain: &[(usize, bool)], f: f64) -> Vec3 {
    let curves: Vec<_> = chain
        .iter()
        .map(|&(e, runs)| (edge_curve(rec, &rec.edges[e]).unwrap().0, runs))
        .collect();
    let length = |c: &NurbsCurve| c.param_bounds().1 - c.param_bounds().0;
    let total: f64 = curves.iter().map(|(c, _)| length(c)).sum();
    let mut left = f.clamp(0.0, 1.0) * total;
    for (i, (c, runs)) in curves.iter().enumerate() {
        if left <= length(c) || i + 1 == curves.len() {
            let (a, b) = c.param_bounds();
            let t = if *runs { a + left } else { b - left }.clamp(a, b);
            let side = if t >= b { Span::Left } else { Span::Right };
            return c.derivs(t, side, 0).unwrap()[0];
        }
        left -= length(c);
    }
    panic!("a chain with no edge");
}

/// A sheet attached to a part eight times as large is the attached sheet eight times as large: along one
/// traced half circle of a [`stadium`] window's rim, its ends free, and along two traced sides of a
/// window with real corners ([`side_window`], its sides nearly straight) that meet at one, at Tangent and Curvature. The sheet
/// runs from the edge towards the window's middle, so its free row leans at its ends, up to 45°.
///
/// The rims are traced to one tolerance `τ`, so the copies' are cut into other pieces. The largest
/// curvatures then differ by no more than the two rims' second derivatives may (their
/// [`rim_bend_error`], derived at `tspline_fill`'s `a_fill_of_a_scaled_part_is_the_scaled_fill`), and
/// a seam's curvature jump at Curvature is within its own rim's.
///
/// The seam holds its angle at its stations, between the rim's joints and beside them. At the real
/// corner the sheet's edge turns as the rim does, and the strips on its two sides share their
/// derivative across, to rounding.
///
/// Read at the chain's vertices alone, its lean at a free end taken to 0 over the curve's first
/// piece, the half circle's sheet of 4 spans at Tangent bent to 0.2 as drawn and to 0.001 in the
/// copy, now to 2.8 in both.
#[test]
fn a_sheet_attached_to_a_scaled_part_is_the_scaled_sheet() {
    use crate::tspline_fill::tests::{rim_bend_error, side_window, stadium, window_in_tube};
    crate::test_corpus::rig_fixes();
    let four = [[-18.0, 40.0], [15.0, 30.0], [19.0, 85.0], [-10.0, 70.0]];
    let sizes = [1.0, 8.0];
    let half_circle = sizes.map(|k| {
        let (sheet, rim) = window_in_tube(&stadium(), 220.0, k);
        let rec = sheet.to_record().unwrap().0;
        let spans =
            |&(e, _): &(usize, bool)| edge_curve(&rec, &rec.edges[e]).unwrap().0.knots().len();
        let arc = *rim.iter().max_by_key(|l| spans(l)).unwrap();
        (k, sheet, vec![arc], Vec3::new(0.0, 25.0, 110.0) * k)
    });
    let corner = sizes.map(|k| {
        let (sheet, rim) = side_window(&four, 0.01, k);
        (k, sheet, rim[1..3].to_vec(), Vec3::new(0.0, 25.0, 57.0) * k)
    });
    for (name, parts) in [("half circle", half_circle), ("real corner", corner)] {
        let errors = parts
            .each_ref()
            .map(|(k, sheet, chain, _)| rim_bend_error(sheet, chain, *k));
        for order in [1, 2] {
            for spans in [4, 9] {
                let case = format!("{name}, G{order}, {spans} spans");
                let made = [0, 1].map(|i| {
                    let (k, sheet, chain, middle) = &parts[i];
                    let rec = sheet.to_record().unwrap().0;
                    let flat = TSpline::flat_cage([1.0, 1.0], [spans, 3], 3).unwrap();
                    let points: Vec<solidcore_record::Vec3> = flat
                        .points()
                        .iter()
                        .map(|p| {
                            let e = along_traced(&rec, chain, p.x);
                            (e + (*middle - e) * (0.6 * p.y)).into()
                        })
                        .collect();
                    let cage =
                        TSpline::new(flat.mesh().clone(), flat.degree(), &points, &flat.weights())
                            .unwrap();
                    let tie = Tie {
                        side: Side::T0,
                        order,
                        target: &rec,
                        chain: chain.clone(),
                        pins: Vec::new(),
                    };
                    let out = attached_sheet(&cage, &[tie]).unwrap();
                    let seam = &out.seams[0];
                    assert!(
                        seam.angle <= solidcore::geom::tol::ANG_TOL_RAD,
                        "{case}, size {k}: {}",
                        seam.angle
                    );
                    let jump = seam.curvature * k;
                    assert!(order == 1 || jump <= errors[i], "{case}, size {k}: {jump}");
                    let mut bend = f64::INFINITY;
                    for f in &out.faces {
                        let net = surface_from_nurbs(&f.surface).unwrap();
                        if let Some(r) = least_radius(&net, f.rect, [65, 33]).unwrap() {
                            bend = bend.min(r / k);
                        }
                    }
                    if chain.len() == 2 {
                        let strips = along_t0(&out);
                        let (turn, apart) = strips
                            .windows(2)
                            .map(|w| edge_turn(w[0], w[1]))
                            .max_by(|a, b| a.0.total_cmp(&b.0))
                            .unwrap();
                        assert!(turn > PI / 4.0, "{case}, size {k}: turns by {turn}");
                        assert!(apart < 1e-12, "{case}, size {k}: {apart} apart");
                    }
                    bend
                });
                let [drawn, large] = made;
                let bends = (1.0 / drawn - 1.0 / large).abs();
                assert!(
                    bends <= errors[0] + errors[1],
                    "{case}: bends to {drawn} as drawn, {large} eight times as large"
                );
            }
        }
    }
}

/// The angle between the edges along T0 of two strips where the first ends and the second starts,
/// and how far their derivatives across part there, of their size.
fn edge_turn(before: &SheetFace, after: &SheetFace) -> (f64, f64) {
    let u = after.rect[0][0];
    let (_, a, p) = before.surface.derivs([u, 0.0]).unwrap();
    let (_, b, q) = after.surface.derivs([u, 0.0]).unwrap();
    let (p, q) = (Vec3::from(p), Vec3::from(q));
    let turn = angle_between(Vec3::from(a), Vec3::from(b));
    (turn, (p - q).length() / p.length())
}

// ---- sides of a sheet of several charts ----------

/// The odd `n`-gon start of `spans` spans per kite inside the 20 × 20 circle, and its bottom side,
/// from vertex `k = (n − 1)/2` to vertex `k + 1` (along x): the chart of that side's name (kite
/// `k − 1`, whose `T1` runs from the middle of the side to vertex `k`; kite `k`'s `S1` is the other
/// part) and the side's two ends, kite `k − 1`'s far corner and kite `k`'s.
fn bottom_side(n: usize, spans: usize) -> (TSpline, usize, [f64; 3], [f64; 3]) {
    let ts = TSpline::polygon_cage(n, [20.0, 20.0], spans, 3).unwrap();
    let k = (n - 1) / 2;
    let far = spans as f64;
    let a = ts.eval_in(k - 1, far, far).unwrap();
    let b = ts.eval_in(k, far, far).unwrap();
    (ts, k - 1, [a.x, a.y, a.z], [b.x, b.y, b.z])
}

/// The box under the side from `a` to `b` (along x at `y = a.y`, `z = 0`), outside the polygon:
/// `[a.x, b.x] × [a.y − 10, a.y] × [−depth, 0]`, and its top front edge, the side's.
fn box_under(a: [f64; 3], b: [f64; 3], depth: f64) -> (Brep, usize, bool) {
    let rec = make_box([a[0], a[1] - 10.0, -depth], [b[0] - a[0], 10.0, depth])
        .unwrap()
        .to_record()
        .unwrap()
        .0;
    let far = a[0] + (b[0] - a[0]);
    let (e, runs) = edge_between(&rec, [a[0], a[1], 0.0], [far, a[1], 0.0]);
    (rec, e, runs)
}

/// Every edge of the sheet (its two point keys and its line) has two faces, or one when both its
/// points lie on the sheet's side or are no cage points. For a sheet of several charts only: an
/// atlas keys a point by its cage point (`sheet` module notes, Keys), while a cage of one chart
/// numbers its keys in the order the faces meet them, so they are no cage points' indices (one
/// chart's faces are checked by [`shared_sides`]).
fn assert_pairs(out: &AttachedSheet) {
    let count = out.banded.homogeneous().len();
    let side: Vec<u32> = out
        .banded
        .sheet_sides()
        .iter()
        .flat_map(|s| s.points.iter().map(|&p| p as u32))
        .collect();
    let mut uses: std::collections::BTreeMap<(u32, u32, u32), usize> =
        std::collections::BTreeMap::new();
    for f in &out.faces {
        for (on, &line) in f.sides.iter().zip(&f.lines) {
            for w in on.windows(2) {
                let (a, b) = (w[0].key, w[1].key);
                *uses.entry((a.min(b), a.max(b), line)).or_default() += 1;
            }
        }
    }
    let edge = |k: u32| side.contains(&k) || k as usize >= count;
    for (&(a, b, line), &n) in &uses {
        assert!(
            n == 2 || (n == 1 && edge(a) && edge(b)),
            "the edge ({a}, {b}) on line {line} is used {n} times"
        );
    }
}

/// The two strips of the bottom side's run (after every chart's core faces): kite `k`'s `S1`
/// strip, then kite `k − 1`'s `T1` strip.
fn run_strips(out: &AttachedSheet, chart: usize, order: usize) -> (&SheetFace, &SheetFace) {
    let cores: usize = out
        .banded
        .attached_pieces_on(&[(chart, Side::T1, order)], &[])
        .unwrap()
        .iter()
        .map(|p| p.core.len())
        .sum();
    (&out.faces[cores], &out.faces[cores + 1])
}

/// The column the two strips share at the join, bit for bit, after `share_column` made it one
/// (what it measured before is the seam's `join_mismatch`, which the tests bound): kite `k`'s strip
/// at `t = 0` and kite `k − 1`'s at `s = 0`, each rising towards the side.
fn assert_join_column(a: &SheetFace, b: &SheetFace) {
    let ([na, _], [_, mb]) = (a.surface.count(), b.surface.count());
    assert_eq!(na, mb, "the strips have the same rows across");
    for i in 0..na {
        assert_eq!(
            a.surface.point(i, 0),
            b.surface.point(0, i),
            "row {i} of the join's column"
        );
    }
}

/// A pentagon's side attached across its join at G0, G1 and G2 to a box's top edge (a
/// plane): one chain, one edge; the join (u = 0) is a cage knot of the run; the strips of the two
/// kites share their column bit for bit; the side passes through the middle of the edge at the
/// join, the spoke's end; the order holds exactly; every edge has its two faces; and from G1 up the
/// edge, with two faces, has one flip. (It also covers a side of one chart on a box's top edge.)
#[test]
fn a_polygon_side_attaches_across_its_join() {
    crate::test_corpus::rig_fixes();
    let (ts, chart, a, b) = bottom_side(5, 2);
    let (rec, e, runs) = box_under(a, b, 10.0);
    let run = ts.sheet_run(chart, Side::T1).unwrap();
    assert_eq!(run.joins(), [0.0]);
    assert!(ts.run_lines(&run).contains(&0.0), "the join is a cage knot");
    for order in [0, 1, 2] {
        let tie = Tie {
            side: Side::T1,
            order,
            target: &rec,
            chain: vec![(e, runs)],
            pins: Vec::new(),
        };
        let out = spread_on(&ts, &[(chart, tie)]).unwrap();
        let seam = &out.seams[0];
        assert_eq!((seam.chart, seam.side), (chart, Side::T1));
        assert!(seam.exact, "G{order}: a plane's field is exact");
        assert!(seam.gap < 1e-9, "G{order}: gap {}", seam.gap);
        if order >= 1 {
            assert!(
                seam.angle <= angle_floor(),
                "G{order}: angle {}",
                seam.angle
            );
        }
        if order == 2 {
            assert!(seam.curvature < 1e-9, "G2: curvature {}", seam.curvature);
        }
        assert!(
            seam.join_mismatch < 1e-9,
            "G{order}: the kites' columns differed by {} before they were made one",
            seam.join_mismatch
        );
        let (sa, sb) = run_strips(&out, chart, order);
        assert_eq!(sa.rect, [[1.0, 2.0], [0.0, 2.0]], "kite k's strip");
        assert_eq!(sb.rect, [[0.0, 2.0], [1.0, 2.0]], "kite k - 1's strip");
        assert_join_column(sa, sb);
        let middle = Vec3::new((a[0] + b[0]) / 2.0, a[1], 0.0);
        let at = Vec3::from(sb.surface.eval(0.0, 2.0).unwrap());
        assert!(
            (at - middle).length() < 1e-9,
            "G{order}: the side misses the spoke's end: {at:?}"
        );
        assert_pairs(&out);
        assert_eq!(out.locked.len(), out.cage.homogeneous().len());
        assert_eq!(
            out.flips.len(),
            usize::from(order >= 1),
            "G{order}: one flip from G1 up, the edge having two faces"
        );
    }
}

/// The bottom side's tie at G1 on a chain of two edges of `rec`, the box's top edge from
/// `start` to `vertex` and its edge from `vertex` straight down by `depth`, each pinned to its own
/// face (the top, and the side face the second edge bounds).
fn crease_tie(rec: &Brep, start: [f64; 3], vertex: [f64; 3], depth: f64) -> Tie<'_> {
    let (e1, r1) = edge_between(rec, start, vertex);
    let (e2, r2) = edge_between(rec, vertex, [vertex[0], vertex[1], vertex[2] - depth]);
    let (f1, f2) = (faces_of(rec, e1), faces_of(rec, e2));
    let top = *f1.iter().find(|f| !f2.contains(f)).unwrap();
    let wall = *f2.iter().find(|f| !f1.contains(f)).unwrap();
    Tie {
        side: Side::T1,
        order: 1,
        target: rec,
        chain: vec![(e1, r1), (e2, r2)],
        pins: vec![(e1, top), (e2, wall)],
    }
}

/// A crease on the join: the bottom side on the top edge of the box
/// `[0, 4] × [y₀ − 10, y₀] × [−4, 0]`, from `x = 4` to `x = 0`, then down its edge at `x = 0`. The
/// two edges have one length (4, exactly), so their arc lengths are one number and the vertex
/// falls at half the run, `u = −2 + 4 · ½ = 0`: the join. One strip per kite, sharing their column
/// bit for bit.
///
/// Why G1 is exact here: the free row leaves the side along the kite map's cross derivative. Kite
/// `c`'s map is `M_c u(1 − v) + V_{c+1} uv + M_{c+1}(1 − u)v` (`u = s/spans`, `v = t/spans`, the
/// centre at the origin), so across its side `T1` (`v = 1`) it is `∂/∂v = u (V_{c+1} − M_c) + (1 − u)
/// M_{c+1}`; at the join (`u = 0`) that is `M_{c+1}`, the bottom side's middle, along `−y`: the
/// free row leaves along `+y`, which lies in both the top (`z = 0`) and the wall (`x = 0`). One
/// cross vector at the vertex lies in both tangent planes, so G1 holds on each side up to it and
/// nothing fades (as on a cage of one chart).
#[test]
fn a_chain_vertex_on_the_join_holds_g1_on_each_side() {
    crate::test_corpus::rig_fixes();
    let (ts, chart, a, _) = bottom_side(5, 2);
    let y = a[1];
    let rec = make_box([0.0, y - 10.0, -4.0], [4.0, 10.0, 4.0])
        .unwrap()
        .to_record()
        .unwrap()
        .0;
    let tie = crease_tie(&rec, [4.0, y, 0.0], [0.0, y, 0.0], 4.0);
    let out = spread_on(&ts, &[(chart, tie)]).unwrap();
    let seam = &out.seams[0];
    assert!(seam.exact, "G1 on each side up to the vertex, with no fade");
    assert!(seam.gap < 1e-9, "gap {}", seam.gap);
    assert!(seam.angle < 1e-7, "angle {}", seam.angle);
    assert!(seam.join_mismatch < 1e-9, "join {}", seam.join_mismatch);
    let (sa, sb) = run_strips(&out, chart, 1);
    assert_eq!(sa.rect, [[1.0, 2.0], [0.0, 2.0]], "kite k's strip, whole");
    assert_eq!(
        sb.rect,
        [[0.0, 2.0], [1.0, 2.0]],
        "kite k - 1's strip, whole"
    );
    assert_join_column(sa, sb);
    assert_pairs(&out);
    assert_eq!(out.flips.len(), 2);
    assert!(out.flips.iter().all(|f| f.pinned && f.chart == chart));
}

/// A crease inside a kite: the bottom side along the box's top edge from
/// vertex `k + 1` (the run's start) to vertex `k`, then down the box's left edge, half as long, so
/// the chain's vertex falls inside kite `k − 1`'s part, at two thirds of the run (`s = 2/3`): one
/// strip in kite `k` and two in kite `k − 1`, the two kites' strips sharing their column at the join
/// bit for bit.
/// Why G1 fades at the vertex (as the kernel's `targets` crease case does where the planes share no
/// leaving direction): across kite `k − 1`'s side the free row leaves along `−∂/∂v = −(u (V_k −
/// M_{k−1}) + (1 − u) M_k)` (the kite map above, `u = s/2 = 1/3`), which turns from `+y` at the
/// join towards the pentagon's next side. With the circle's radius 10, `V_k − M_{k−1} ≈ (1.82,
/// −5.59)` and `M_k ≈ (0, −8.09)`, so it is `≈ (−0.61, 7.26, 0)`, 4.8° off `+y`: it lies in the top
/// (`z = 0`) but not in the wall (`x = const`), whose projection drops its `x`. The two sides' cross
/// vectors at the vertex differ, no surface holds G1 there, and the order fades to G0 over the
/// element on each side: G0 everywhere, the vertex included, and the seam not
/// exact.
#[test]
fn a_chain_vertex_inside_a_kite_fades_to_g0_there() {
    crate::test_corpus::rig_fixes();
    let (ts, chart, a, b) = bottom_side(5, 2);
    let depth = (b[0] - a[0]) / 2.0;
    let (rec, _, _) = box_under(a, b, depth);
    let far = a[0] + (b[0] - a[0]);
    let tie = crease_tie(&rec, [far, a[1], 0.0], [a[0], a[1], 0.0], depth);
    let out = spread_on(&ts, &[(chart, tie)]).unwrap();
    let seam = &out.seams[0];
    assert!(!seam.exact, "G1 fades at the vertex");
    assert!(
        seam.gap < 1e-9,
        "G0 everywhere, the vertex included: gap {}",
        seam.gap
    );
    let (sa, sb) = run_strips(&out, chart, 1);
    assert_eq!(
        sb.rect[0][0], 0.0,
        "kite k - 1's first strip starts at the join"
    );
    assert!(sb.rect[0][1] < 2.0, "and ends at the chain's vertex");
    assert_join_column(sa, sb);
    assert_pairs(&out);
    assert_eq!(out.flips.len(), 2);
    assert!(out.flips.iter().all(|f| f.pinned && f.chart == chart));
    // A stop: the chain's vertex 1 pinned to the join, kite
    // k − 1's corner (s₀, t₁). The top edge then takes the run's first half and the left edge its
    // second, each edge's map affine; the vertex is the join, one strip per kite, and G1 holds
    // there on each side with no fade, as on the join above (the free row leaves along +y, in both
    // planes). A stop off the run is the cage's refusal.
    let tie = crease_tie(&rec, [far, a[1], 0.0], [a[0], a[1], 0.0], depth);
    let at_join = Stop {
        chart,
        pin: StopPin::Corner(3),
    };
    let layout = TieLayout {
        stops: vec![(1, at_join)],
        bisect: Vec::new(),
    };
    let tied = [(chart, Tied::Edges(tie.clone()))];
    let out = attached_sheet_banded(&ts, &tied, &[layout], &[], &[Band::Spread]).unwrap();
    let seam = &out.seams[0];
    assert!(seam.exact, "pinned to the join, G1 holds: {seam:?}");
    assert!(seam.gap < 1e-9, "gap {}", seam.gap);
    assert!(seam.angle < 1e-7, "angle {}", seam.angle);
    let (sa, sb) = run_strips(&out, chart, 1);
    assert_eq!(sa.rect, [[1.0, 2.0], [0.0, 2.0]], "kite k's strip, whole");
    assert_eq!(
        sb.rect,
        [[0.0, 2.0], [1.0, 2.0]],
        "kite k - 1's strip, whole"
    );
    assert_join_column(sa, sb);
    assert_pairs(&out);
    let off = TieLayout {
        stops: vec![(
            1,
            Stop {
                chart,
                pin: StopPin::Line(Side::S0, 1),
            },
        )],
        bisect: Vec::new(),
    };
    assert!(matches!(
        attached_sheet_with(&ts, &[(chart, tie)], &[off]),
        Err(Error::Declined { .. })
    ));
}

/// The tube of radius 10 about z, from z = 0 to 40, uncapped: its top circle as a closed chain
/// from its vertex at (10, 0, 40) round to it (its edges in order, each with whether the chain
/// runs along it), and an edge from the bottom up to the top (the seam).
fn tube() -> (Brep, Vec<(usize, bool)>, usize) {
    let circle = Profile::Arc {
        center: [0.0; 3],
        axis: [0.0, 0.0, 1.0],
        reference: [1.0, 0.0, 0.0],
        radius: 10.0,
        start: 0.0,
        end: 2.0 * PI,
    };
    let rec = extrude(
        &[circle],
        [0.0, 0.0, 1.0],
        40.0,
        0.0,
        DraftCorner::Round,
        false,
    )
    .unwrap()
    .to_record()
    .unwrap()
    .0;
    let z = |v: u32| rec.vertices[v as usize].point[2];
    let on_top: Vec<usize> = (0..rec.edges.len())
        .filter(|&e| {
            rec.edges[e]
                .vertices
                .iter()
                .all(|&v| (z(v) - 40.0).abs() < 1e-9)
        })
        .collect();
    let start = rec
        .vertices
        .iter()
        .position(|v| {
            let [x, y, z] = v.point;
            (x - 10.0).abs() < 1e-9 && y.abs() < 1e-9 && (z - 40.0).abs() < 1e-9
        })
        .unwrap() as u32;
    let mut chain = Vec::new();
    let mut at = start;
    while chain.len() < on_top.len() {
        let e = *on_top
            .iter()
            .find(|&&e| !chain.iter().any(|&(c, _)| c == e) && rec.edges[e].vertices.contains(&at))
            .unwrap();
        let [a, b] = rec.edges[e].vertices;
        let runs = a == at;
        chain.push((e, runs));
        at = if runs { b } else { a };
    }
    assert_eq!(at, start, "the top circle closes");
    let seam = (0..rec.edges.len())
        .find(|&e| {
            let [a, b] = rec.edges[e].vertices;
            (z(a) - z(b)).abs() > 1.0
        })
        .unwrap();
    (rec, chain, seam)
}

/// Closed runs: a ring of four charts of
/// two spans, three spans up from z = 40 over the tube's circle (each chart a quarter turn, from
/// angle 0 at chart 0's start), its inner side, a closed run, attached at G0, G1 and G2 to the
/// tube's top edge, a closed chain from the anchor's vertex, which a stop names. The way round is read from
/// the chain (the side runs anticlockwise, whichever way the edge does): at the run's quarter,
/// chart 1's start, the side is the circle's point at 90°. The order holds exactly; every join's
/// columns agree to rounding before they are made one, the wrap pair's at the anchor included;
/// chart 0's strip and chart 3's are one curve along the anchor's column; every edge has its two
/// faces. An open chain on the closed run is refused, naming the side.
#[test]
fn a_ring_s_closed_side_attaches_round_a_circle() {
    crate::test_corpus::rig_fixes();
    let (rec, top, seam_edge) = tube();
    let defs: Vec<ChartDef> = (0..4)
        .map(|_| grid_def(&[0.0, 1.0, 2.0], &[-1.0, 0.0, 1.0, 2.0, 3.0, 4.0]))
        .collect();
    let joins: Vec<Join> = (0..4)
        .map(|k| Join {
            a: (k, Side::S1),
            b: ((k + 1) % 4, Side::S0),
        })
        .collect();
    let points: Vec<Vec<HPoint>> = defs
        .iter()
        .enumerate()
        .map(|(k, d)| {
            let mut out = Vec::new();
            for t in d.t.iter().flatten() {
                for s in d.s.iter().flatten() {
                    // the step round the circle, the last chart's end the first's start (a
                    // point a join shares must be one point, bit for bit)
                    let step = (2 * k + *s as usize) % 8;
                    let (sn, cs) = det::sin_cos(2.0 * PI * step as f64 / 8.0);
                    out.push(HPoint {
                        x: 10.0 * cs,
                        y: 10.0 * sn,
                        z: 40.0 + 2.0 * t,
                        w: 1.0,
                    });
                }
            }
            out
        })
        .collect();
    let ts = TSpline::from_chart_points([3, 3], &defs, &joins, &points).unwrap();
    for order in [0, 1, 2] {
        let tie = Tie {
            side: Side::T0,
            order,
            target: &rec,
            chain: top.clone(),
            pins: Vec::new(),
        };
        // the anchor, chart 0's corner (s₀, t₀), pinned to the chain's first vertex
        let anchor = TieLayout {
            stops: vec![(
                0,
                Stop {
                    chart: 0,
                    pin: StopPin::Corner(0),
                },
            )],
            bisect: Vec::new(),
        };
        // the cage's own reach: this test is about the ring's closed run (a fill's own tests
        // cover its band)
        let tied = [(2, Tied::Edges(tie))];
        let out = attached_sheet_banded(&ts, &tied, &[anchor], &[], &[Band::Spread]).unwrap();
        let seam = &out.seams[0];
        assert_eq!((seam.chart, seam.side), (0, Side::T0), "named by chart 0");
        assert!(seam.exact, "G{order}: {seam:?}");
        assert!(seam.gap < 1e-9, "G{order}: gap {}", seam.gap);
        if order >= 1 {
            assert!(seam.angle < 1e-7, "G{order}: angle {}", seam.angle);
        }
        if order == 2 {
            assert!(seam.curvature < 1e-7, "G2: curvature {}", seam.curvature);
        }
        assert!(
            seam.join_mismatch < 1e-9,
            "G{order}: the joins' columns differed by {}",
            seam.join_mismatch
        );
        let cores: usize = out
            .cage
            .attached_pieces_on(&[(0, Side::T0, order)], &[])
            .unwrap()
            .iter()
            .map(|p| p.core.len())
            .sum();
        let strips = &out.faces[cores..cores + 4];
        let at = |f: &SheetFace, s: f64, t: f64| Vec3::from(f.surface.eval(s, t).unwrap());
        let quarter = at(&strips[1], 0.0, 0.0);
        assert!(
            (quarter - Vec3::new(0.0, 10.0, 40.0)).length() < 0.5,
            "G{order}: the run's quarter is at {quarter:?}"
        );
        let depth = strips[0].rect[1][1];
        assert_eq!(strips[3].rect[1][1], depth);
        for j in 0..=8 {
            let t = depth * f64::from(j) / 8.0;
            let off = (at(&strips[0], 0.0, t) - at(&strips[3], 2.0, t)).length();
            assert!(
                off < 1e-9,
                "G{order}: the wrap pair parts by {off} at t = {t}"
            );
        }
        assert_pairs(&out);
    }
    // the closed run on an open chain (the seam, up the tube): refused, naming the side
    let open = Tie {
        side: Side::T0,
        order: 1,
        target: &rec,
        chain: vec![(seam_edge, true)],
        pins: Vec::new(),
    };
    let refused = attached_sheet_on(&ts, &[(0, open)]).unwrap_err();
    assert!(
        matches!(&refused, Error::Declined { words, .. } if words.contains("side T0") && words.contains("closed loop")),
        "{refused:?}"
    );
}

/// A pentagon's vertex 2 is kite 1's corner of its sides `S1` (the polygon's side from vertex 1)
/// and `T1` (to vertex 3). On a block outside the pentagon round that vertex, its top at z = 0, the
/// two sides attach to the block's two edges there at G1 and at G2: a compatible corner on a corner
/// of an
/// atlas. The corner is compatible (one plane on both sides), so both seams are exact and hold
/// their corner fully, every face (the star faces too) stays in the plane, and the faces pair.
#[test]
fn two_polygon_sides_hold_a_compatible_corner_at_their_vertex() {
    crate::test_corpus::rig_fixes();
    let ts = TSpline::polygon_cage(5, [20.0, 20.0], 2, 3).unwrap();
    let vertex = |k: usize| {
        let p = ts.eval_in((k + 4) % 5, 2.0, 2.0).unwrap();
        [p.x, p.y]
    };
    let (v1, v2, v3) = (vertex(1), vertex(2), vertex(3));
    let at = |p: [f64; 2], by: f64| [by * p[0], by * p[1], -10.0];
    let corners = [
        at(v1, 1.0),
        at(v1, 3.0),
        at(v2, 3.0),
        at(v3, 3.0),
        at(v3, 1.0),
        at(v2, 1.0),
    ];
    let profile: Vec<Profile> = corners
        .iter()
        .zip(corners.iter().cycle().skip(1))
        .map(|(&start, &end)| Profile::Line { start, end })
        .collect();
    let rec = extrude(
        &profile,
        [0.0, 0.0, 1.0],
        10.0,
        0.0,
        DraftCorner::Round,
        true,
    )
    .unwrap()
    .to_record()
    .unwrap()
    .0;
    let top = |p: [f64; 2]| [p[0], p[1], 0.0];
    let (e1, r1) = edge_between(&rec, top(v1), top(v2));
    let (e2, r2) = edge_between(&rec, top(v2), top(v3));
    for order in [1, 2] {
        let tie = |side: Side, chain: Vec<(usize, bool)>| Tie {
            side,
            order,
            target: &rec,
            chain,
            pins: Vec::new(),
        };
        let ties = [
            (1, tie(Side::S1, vec![(e1, r1)])),
            (1, tie(Side::T1, vec![(e2, r2)])),
        ];
        let out = attached_sheet_on(&ts, &ties).unwrap();
        for seam in &out.seams {
            assert!(seam.exact, "G{order} {:?}: {seam:?}", seam.side);
            assert!(seam.gap < 1e-9, "G{order}: gap {}", seam.gap);
            assert!(
                seam.angle <= angle_floor(),
                "G{order}: angle {}",
                seam.angle
            );
            if order == 2 {
                assert!(seam.curvature < 1e-9, "G2: curvature {}", seam.curvature);
            }
            let held: Vec<_> = seam.corners.iter().flatten().collect();
            assert_eq!(held.len(), 1, "G{order}: one corner");
            assert!(held[0].full(), "G{order}: {:?}", held[0]);
        }
        // the charts round the star point add up to the whole outline, whichever way each is turned
        let nets: Vec<Net> = (out.faces.iter())
            .map(|f| surface_from_nurbs(&f.surface).unwrap())
            .collect();
        let parts: Vec<usize> = (0..nets.len()).collect();
        let outline = FlatOutline::of(&nets, &parts).unwrap().unwrap();
        let missed = outline.missed(&nets, &parts).unwrap().unwrap();
        assert!(missed < 1e-9, "G{order}: {missed}");
        for f in &out.faces {
            let [[s0, s1], [t0, t1]] = f.rect;
            for i in 0..=4 {
                for j in 0..=4 {
                    let s = s0 + (s1 - s0) * f64::from(i) / 4.0;
                    let t = t0 + (t1 - t0) * f64::from(j) / 4.0;
                    let p = f.surface.eval(s, t).unwrap();
                    assert!(p.z.abs() < 1e-9, "G{order} at ({s}, {t}): {p:?}");
                }
            }
        }
        assert_pairs(&out);
    }
}

/// S13: G2 to the box's top edge on triangles and pentagons with the star point 2 and 3 squares
/// from the side: the attach is exact (the enclosed residual: exact field, no fade, the
/// seam at rounding), spread, and with a thin band asked for: beside this star point the band does
/// not fit the grid, so the side is built spread; on the sheet with that star point's rings split,
/// as the refusal's tip says to do first, it fits. Spread, at 2 squares kite `k − 1`'s strip and
/// its star square share the edge
/// `t = 1`, `s ∈ [0, 1]`, a 3a edge (both its ends of valence 4): the strip keeps its inner rows,
/// so across it the strip and Fan and Peters' face agree in value and in their first and second
/// derivatives, to rounding (the star face's parameters are `9 s` and `9 t`, so its derivatives
/// across scale by 9 and 81).
///
/// And thin bands beside four star points: Fill's O-grid of 3 spans in a
/// window cut in a tube (a stadium, two straight sides and two half circles, and a lens of two
/// arcs; the windows of `tspline_fill`'s curved-faces test), its sides at G1 with half-cell bands.
/// Each band's lines come within three ring squares of a star point, so none fits until all four
/// rings are split, one split each. Each chart split its own squares, so a point on a join
/// was placed twice, by each chart's split rule, and could part by a rounding, which the atlas
/// refused ("chart 4 gives point …, which a join shares with a chart before it"); each such point
/// is now the lowest chart's (`cage` notes, `share_joined`).
#[test]
fn g2_next_to_a_star_point_is_exact_and_c2_onto_the_star_faces() {
    use crate::tspline_fill::{filled_sheet, FillRim};
    crate::test_corpus::rig_fixes();
    for n in [3, 5] {
        for spans in [2, 3] {
            let (ts, chart, a, b) = bottom_side(n, spans);
            let (rec, e, runs) = box_under(a, b, 10.0);
            let tie = Tie {
                side: Side::T1,
                order: 2,
                target: &rec,
                chain: vec![(e, runs)],
                pins: Vec::new(),
            };
            let tied = [(chart, Tied::Edges(tie.clone()))];
            let thin_on = |ts: &TSpline| {
                attached_sheet_banded(ts, &tied, &[], &[], &[Band::Thin(BAND_MOST)]).unwrap()
            };
            let out = spread_on(&ts, &[(chart, tie.clone())]).unwrap();
            let unfit = thin_on(&ts);
            assert_eq!(unfit.seams, out.seams, "n {n}, {spans} spans: built spread");
            assert_eq!(unfit.cage, out.cage, "n {n}, {spans} spans: built spread");
            let (round, _) = ts.split_squares_report(&[(0, [0.5, 0.5])]).unwrap();
            let thin = thin_on(&round);
            assert!(
                thin.seams[0].band.is_some(),
                "n {n}, {spans} spans: no band on the rounded star"
            );
            for (out, band) in [(&thin, "thin"), (&out, "spread")] {
                let seam = &out.seams[0];
                assert!(seam.exact, "n {n}, {spans} spans, {band}: {seam:?}");
                assert!(
                    seam.gap < 1e-9,
                    "n {n}, {spans} spans, {band}: gap {}",
                    seam.gap
                );
                assert!(
                    seam.angle <= angle_floor(),
                    "n {n}, {spans} spans, {band}: angle {}",
                    seam.angle
                );
                assert!(
                    seam.curvature < 1e-7,
                    "n {n}, {spans} spans, {band}: curvature {}",
                    seam.curvature
                );
                assert_pairs(out);
            }
            // the strip meets the star face across its far side only where it spreads
            if spans != 2 {
                continue;
            }
            let (_, strip) = run_strips(&out, chart, 2);
            assert_eq!(strip.rect, [[0.0, 2.0], [1.0, 2.0]]);
            let strip_net = surface_from_nurbs(&strip.surface).unwrap();
            let on_strip = |s: f64| strip.surface.eval(s, 1.0).unwrap();
            let star = out.faces[out.faces.len() - n..]
                .iter()
                .find(|f| {
                    let p = f.surface.eval(4.5, 9.0).unwrap();
                    Vec3::from(p - on_strip(0.5)).length() < 1e-6
                })
                .expect("the star face under the strip");
            let star_net = surface_from_nurbs(&star.surface).unwrap();
            for j in 0..8 {
                let s = (f64::from(j) + 0.5) / 8.0;
                // the strip from above its bottom side, the star face from below its top side
                // (`Span::Left` reads the span a parameter starts, `Span::Right` the one it ends)
                let up = strip_net
                    .derivs(s, 1.0, Span::Left, Span::Left, false, 0, 2)
                    .unwrap();
                let down = star_net
                    .derivs(9.0 * s, 9.0, Span::Left, Span::Right, false, 0, 2)
                    .unwrap();
                let jumps = [
                    (up[0][0] - down[0][0]).length(),
                    (up[0][1] - down[0][1] * 9.0).length(),
                    (up[0][2] - down[0][2] * 81.0).length(),
                ];
                for (k, jump) in jumps.iter().enumerate() {
                    assert!(
                        *jump < 1e-7,
                        "n {n}: derivative {k} across the 3a edge jumps by {jump} at s = {s}"
                    );
                }
            }
        }
    }

    // G1 bands on an O-grid of 3 spans round curved windows
    let about_x = |center: [f64; 3], radius: f64, a: f64, b: f64| Profile::Arc {
        center,
        axis: [1.0, 0.0, 0.0],
        reference: [0.0, 0.0, 1.0],
        radius,
        start: a,
        end: b,
    };
    let arc = |center: [f64; 3], a: f64, b: f64| about_x(center, 25.0, a, b);
    let lens = |center: [f64; 3], a: f64, b: f64| about_x(center, 125.0, a, b);
    let tip = det::atan2(0.8, 0.6);
    let windows = [
        vec![
            arc([-40.0, 30.0, 160.0], -PI / 2.0, PI / 2.0),
            Profile::Line {
                start: [-40.0, 5.0, 160.0],
                end: [-40.0, 5.0, 60.0],
            },
            arc([-40.0, 30.0, 60.0], PI / 2.0, 1.5 * PI),
            Profile::Line {
                start: [-40.0, 55.0, 60.0],
                end: [-40.0, 55.0, 160.0],
            },
        ],
        vec![
            lens([-40.0, 130.0, 110.0], tip, PI - tip),
            lens([-40.0, -70.0, 110.0], PI + tip, 2.0 * PI - tip),
        ],
    ];
    for profile in windows {
        let (sheet, chain) = tube_window(&profile);
        let rim = FillRim {
            body: &sheet,
            chain,
            holes: Vec::new(),
            order: 2,
            orders: Vec::new(),
            pins: Vec::new(),
            marks: Vec::new(),
            classes: Vec::new(),
            spans: 3,
            degree: 3,
        };
        let filled = filled_sheet(&rim).unwrap();
        assert_eq!(filled.start.plan.spans, 3);
        let sides: Vec<(usize, Side, usize)> = filled
            .sheet
            .seams
            .iter()
            .map(|s| (s.chart, s.side, 1))
            .collect();
        let bands: Vec<RunBand> = sides
            .iter()
            .map(|&(c, s, k)| (c, s, k, BAND_MOST))
            .collect();
        assert_eq!(filled.cage.bands_fitting(&sides, &bands).unwrap(), []);
        // each star point rounded by a square beside it, until none keeps its rings of unit squares
        let mut round = filled.cage.clone();
        let mut splits = 0;
        while let Some(star) = round.star_points().iter().find(|s| s.spacing == 1.0) {
            let squares = round.cage_squares().unwrap();
            let beside = squares
                .iter()
                .find(|q| q.outline.contains(&star.point))
                .unwrap();
            let (next, report) = round
                .split_squares_report(&[(beside.chart, beside.at)])
                .unwrap_or_else(|e| panic!("the ring split: {e}"));
            splits += report.round_star.len();
            round = next;
        }
        assert_eq!(splits, 4, "one ring split round each star point");
        let (ruled, _) = round.attach_rule_report(&sides).unwrap();
        assert_eq!(ruled.bands_fitting(&sides, &bands).unwrap(), bands);
    }
}

/// A window cut in a tube of radius 25 about z by a bar across x of the given profile (the windows
/// of `tspline_fill`'s curved-faces test), as a sheet: the tube's face round the window, and the
/// window's rim.
fn tube_window(profile: &[Profile]) -> (Body, Vec<(usize, bool)>) {
    use crate::boolean::{boolean, BooleanOp};
    use crate::tspline_fill::rim_loops;
    let bar = extrude(
        profile,
        [1.0, 0.0, 0.0],
        80.0,
        0.0,
        DraftCorner::Round,
        true,
    )
    .unwrap();
    let tube = crate::body::make_cylinder([0.0; 3], 25.0, 220.0).unwrap();
    let cut = boolean(tube, bar, BooleanOp::Subtract).unwrap().unwrap();
    let (rec, order) = cut.to_record().unwrap();
    let keep = |p: [f64; 3]| p[1] > 0.0 && p[2] > 20.0 && p[2] < 200.0;
    let face = (0..rec.faces.len())
        .find(|&f| {
            matches!(&rec.faces[f].surface, Surface::Cylinder { frame, .. } if frame.x_axis[2].abs() < 1e-9 && frame.y_axis[2].abs() < 1e-9)
                && rec.faces[f].loops.iter().any(|l| match l {
                    Loop::Edges { edges } => edges.iter().any(|u| {
                        rec.edges[u.edge as usize]
                            .vertices
                            .iter()
                            .any(|&v| keep(rec.vertices[v as usize].point))
                    }),
                    Loop::Vertex { .. } => false,
                })
        })
        .unwrap();
    let tolerance = cut.tolerance().unwrap();
    let (sheet, _) = crate::offset::offset_surface(&cut, &order, &[face], 0.0, tolerance).unwrap();
    let srec = sheet.to_record().unwrap().0;
    let window: Vec<usize> = (0..srec.edges.len())
        .filter(|&e| {
            srec.edges[e]
                .vertices
                .iter()
                .all(|&v| keep(srec.vertices[v as usize].point))
        })
        .collect();
    let chain = rim_loops(&srec, &window).unwrap().rim;
    (sheet, chain)
}

/// The stadium window of [`tube_window`] (two straight sides along the tube's rulings, each running
/// on smoothly into a half circle, the curvature jumping there) filled at G1, the app's default: no
/// crease, the sheet bending no tighter than a tenth of a millimetre anywhere, on a tube of radius
/// 25. The measure is a thin band's report's ([`BandSeam::radius`], `strip::least_radius`). A fill's
/// sides are Spread, so what they change reaches past the first cell, and every face is measured
/// whole; the stations are the report's with each step cut in four, so along a face they are among
/// these, and across a strip one cell deep they lie as close as the report's did across a
/// half-cell band's strip.
///
/// The sheet once bent to 0.0017 mm here, 8 mm past two of the line-arc vertices: the pull at a
/// smooth vertex was the free row's projection on the tube's tangent plane, and the start crosses
/// the window nearly square to that plane, so 0.35 was left of a row 9.6 long and the sheet doubled
/// back 0.04 mm from the rim. It is the row turned about the edge now, at its own length (kernel
/// `targets` notes, The pull at a smooth vertex). Neither the curvature's jump nor the band's width
/// made the fold: a thin band only squeezed it.
#[test]
fn a_filled_stadium_bends_no_tighter_than_a_tenth_of_a_millimetre() {
    use crate::tspline_fill::{filled_sheet, FillRim};
    crate::test_corpus::rig_fixes();
    let arc = |center: [f64; 3], a: f64, b: f64| Profile::Arc {
        center,
        axis: [1.0, 0.0, 0.0],
        reference: [0.0, 0.0, 1.0],
        radius: 25.0,
        start: a,
        end: b,
    };
    let stadium = [
        arc([-40.0, 30.0, 160.0], -PI / 2.0, PI / 2.0),
        Profile::Line {
            start: [-40.0, 5.0, 160.0],
            end: [-40.0, 5.0, 60.0],
        },
        arc([-40.0, 30.0, 60.0], PI / 2.0, 1.5 * PI),
        Profile::Line {
            start: [-40.0, 55.0, 60.0],
            end: [-40.0, 55.0, 160.0],
        },
    ];
    let (sheet, chain) = tube_window(&stadium);
    let rim = FillRim {
        body: &sheet,
        chain,
        holes: Vec::new(),
        order: 1,
        orders: Vec::new(),
        pins: Vec::new(),
        marks: Vec::new(),
        classes: Vec::new(),
        spans: 3,
        degree: 3,
    };
    let g1 = filled_sheet(&rim).unwrap();
    let stations = BAND_STATIONS.map(|n| 4 * (n - 1) + 1);
    let mut tightest = f64::INFINITY;
    for (k, face) in g1.sheet.faces.iter().enumerate() {
        let net = surface_from_nurbs(&face.surface).unwrap();
        if let Some(r) = least_radius(&net, face.rect, stations).unwrap() {
            assert!(
                r > 0.1,
                "face {k} of the stadium's fill bends to {r} mm in {:?}",
                face.rect
            );
            tightest = tightest.min(r);
        }
    }
    assert!(tightest.is_finite(), "a fill on a tube bends");
}

/// A chart on lines `s`, `t` with every line complete, every value saved.
fn grid_def(s: &[f64], t: &[f64]) -> ChartDef {
    let (ns, nt) = (s.len(), t.len());
    let mut segments: Vec<Segment> = (0..ns)
        .map(|i| Segment::Column {
            i,
            j0: 0,
            j1: nt - 1,
        })
        .collect();
    segments.extend((0..nt).map(|j| Segment::Row {
        j,
        i0: 0,
        i1: ns - 1,
    }));
    ChartDef {
        s: s.iter().map(|&v| Some(v)).collect(),
        t: t.iter().map(|&v| Some(v)).collect(),
        segments,
    }
}

/// A flat chart's points in its vertex order (row by row), at `at(s, t)` in the plane z = 0.
fn flat_points(def: &ChartDef, at: impl Fn(f64, f64) -> [f64; 2]) -> Vec<HPoint> {
    let mut out = Vec::new();
    for t in def.t.iter().flatten() {
        for s in def.s.iter().flatten() {
            let [x, y] = at(*s, *t);
            out.push(HPoint {
                x,
                y,
                z: 0.0,
                w: 1.0,
            });
        }
    }
    out
}

/// A side on a run of a low part and a high part through a quarter-turned join: chart 0 on lines −1
/// …
/// 3 each way (its point at `(s, t)` is `(s, t, 0)`), its side `S1` joined to chart 1's `T0`;
/// chart 1 turned, its `s` on 10 … 14 (`y = 13 − s`) and its `t` on 50 … 53 (`x = 3 + (t − 50)`).
/// Chart 0's `T0` and chart 1's `S1` are one side of the sheet along `y = 0`, `x ∈ [0, 5]`, the
/// join at `x = 3`. Attached at G0, G1 and G2 to a box's top edge there: the fit reads chart 1's
/// cross derivative the other way round, and the strips, `t ∈ [0, 1]` in chart 0 and
/// `s ∈ [12, 13]` in chart 1, are relabelled to one span across to be made exact together; the
/// order holds exactly, the two columns at the join agree to rounding before they are made one,
/// and are one after, bit for bit, and every edge has its two faces.
#[test]
fn a_side_through_a_turned_join_attaches_exactly() {
    crate::test_corpus::rig_fixes();
    let a = grid_def(&[-1.0, 0.0, 1.0, 2.0, 3.0], &[-1.0, 0.0, 1.0, 2.0, 3.0]);
    let b = grid_def(&[10.0, 11.0, 12.0, 13.0, 14.0], &[50.0, 51.0, 52.0, 53.0]);
    let points = [
        flat_points(&a, |s, t| [s, t]),
        flat_points(&b, |s, t| [3.0 + (t - 50.0), 13.0 - s]),
    ];
    let join = Join {
        a: (0, Side::S1),
        b: (1, Side::T0),
    };
    let ts = TSpline::from_chart_points([3, 3], &[a, b], &[join], &points).unwrap();
    let rec = make_box([0.0, -10.0, -10.0], [5.0, 10.0, 10.0])
        .unwrap()
        .to_record()
        .unwrap()
        .0;
    let (e, runs) = edge_between(&rec, [0.0, 0.0, 0.0], [5.0, 0.0, 0.0]);
    for order in [0, 1, 2] {
        let tie = Tie {
            side: Side::S1,
            order,
            target: &rec,
            chain: vec![(e, runs)],
            pins: Vec::new(),
        };
        let out = spread_on(&ts, &[(1, tie)]).unwrap();
        let seam = &out.seams[0];
        assert_eq!((seam.chart, seam.side), (0, Side::T0), "named by chart 0");
        assert!(seam.exact, "G{order}: {seam:?}");
        assert!(seam.gap < 1e-9, "G{order}: gap {}", seam.gap);
        if order >= 1 {
            assert!(
                seam.angle <= angle_floor(),
                "G{order}: angle {}",
                seam.angle
            );
        }
        assert!(
            seam.join_mismatch < 1e-9,
            "G{order}: the join's columns differed by {}",
            seam.join_mismatch
        );
        let (first, second) = run_strips_of(&out, 0, Side::T0, order);
        assert_eq!(first.rect, [[0.0, 3.0], [0.0, 1.0]], "chart 0's strip");
        assert_eq!(second.rect, [[12.0, 13.0], [50.0, 52.0]], "chart 1's strip");
        // chart 0's column at s = 3 rises with t into the sheet; chart 1's at t = 50 with s
        // falling from the side (s = 13) into the sheet
        let ([na, ma], [nb, _]) = (first.surface.count(), second.surface.count());
        assert_eq!(ma, nb);
        for j in 0..ma {
            assert_eq!(
                first.surface.point(na - 1, j),
                second.surface.point(nb - 1 - j, 0),
                "G{order}: row {j} of the join's column"
            );
        }
        assert_pairs(&out);
    }
}

/// The two strips of a side whose run has two parts, after every chart's core faces.
fn run_strips_of(
    out: &AttachedSheet,
    chart: usize,
    side: Side,
    order: usize,
) -> (&SheetFace, &SheetFace) {
    let cores: usize = out
        .banded
        .attached_pieces_on(&[(chart, side, order)], &[])
        .unwrap()
        .iter()
        .map(|p| p.core.len())
        .sum();
    (&out.faces[cores], &out.faces[cores + 1])
}

/// A chain vertex within the run map's rounding of a join : two charts side by
/// side along s, chart 1's values from 10⁶ (so its value at the join is not 0, and the map from the
/// run's parameter rounds there: its ulp is 1.2 · 10⁻¹⁰). The side `T0`, x from 0 to 6, attaches at
/// G0 to a box's top edge, 3 + 10⁻¹¹ long, and then down its right edge, 3 long: the vertex falls at
/// `u = 6 · L₁/(L₁ + L₂) ≈ 3 + 5 · 10⁻¹²`, inside chart 1's part in the run's parameter but on its
/// end in chart 1's values. The vertex is taken as the join, so every target piece is one face (no
/// `Internal` count mismatch), the strips are one per chart, and G0 holds.
///
/// Likewise a vertex placed by arc length a rounding beside a chart's line is put on the line
/// (`chain::settled`). The case: a round island in a
/// pocket (two half circles from 45°), filled as a ring with corners marked at its top and bottom
/// (`tspline_fill`'s marks, which cut its circle there), at G0. The island's side is a closed run of
/// four charts; three of its vertices are stops, and the fourth, between two of them, falls at
/// three quarters of their arc in exact arithmetic, on chart 1's line 3, but 3.000000000000001 as
/// placed. Cut there, the strip had a span a rounding wide and the sheet was refused ("the knot
/// vector is not valid here", from the products of the face's weight); on the line it builds, no
/// face a rounding wide. And a triangle tube's side cut a quarter along, the cut vertex given as
/// straight (passed inside a side of the fan, between two pieces of one edge on one wall face),
/// builds at G0.
#[test]
fn a_chain_vertex_within_rounding_of_a_join_is_the_join() {
    use crate::boolean::{boolean, BooleanOp};
    use crate::tspline_fill::{filled_sheet, rim_loops, FillRim, RimMark};
    use solidcore_nurbs::layout::Class;
    crate::test_corpus::rig_fixes();
    let lines = [-1.0, 0.0, 1.0, 2.0, 3.0];
    let far: Vec<f64> = (0..5).map(|k| 1e6 + f64::from(k)).collect();
    let a = grid_def(&lines, &lines);
    let b = grid_def(&far, &lines);
    let points = [
        flat_points(&a, |s, t| [s, t]),
        flat_points(&b, |s, t| [3.0 + (s - 1e6), t]),
    ];
    let join = Join {
        a: (0, Side::S1),
        b: (1, Side::S0),
    };
    let ts = TSpline::from_chart_points([3, 3], &[a, b], &[join], &points).unwrap();
    let long = 3.0 + 1e-11;
    let rec = make_box([0.0, -10.0, -3.0], [long, 10.0, 3.0])
        .unwrap()
        .to_record()
        .unwrap()
        .0;
    let (e1, r1) = edge_between(&rec, [0.0, 0.0, 0.0], [long, 0.0, 0.0]);
    let (e2, r2) = edge_between(&rec, [long, 0.0, 0.0], [long, 0.0, -3.0]);
    let tie = Tie {
        side: Side::T0,
        order: 0,
        target: &rec,
        chain: vec![(e1, r1), (e2, r2)],
        pins: Vec::new(),
    };
    let out = attached_sheet_on(&ts, &[(0, tie)]).unwrap();
    let seam = &out.seams[0];
    assert!(seam.gap < 1e-9, "gap {}", seam.gap);
    let (first, second) = run_strips_of(&out, 0, Side::T0, 0);
    assert_eq!(
        first.rect,
        [[0.0, 3.0], [0.0, 1.0]],
        "chart 0's strip, whole"
    );
    assert_eq!(second.rect[0][0], 1e6, "chart 1's strip from the join");
    assert_pairs(&out);

    // a vertex a rounding off a chart line is the line: the marked island
    let island: Vec<Profile> = [PI / 4.0, PI / 4.0 + PI]
        .map(|a| Profile::Arc {
            center: [20.0, 20.0, 20.0],
            axis: [0.0, 0.0, 1.0],
            reference: [1.0, 0.0, 0.0],
            radius: 5.0,
            start: a,
            end: a + PI,
        })
        .to_vec();
    let block = make_box([0.0; 3], [40.0, 40.0, 20.0]).unwrap();
    let pocket = make_box([10.0, 10.0, 10.0], [20.0, 20.0, 20.0]).unwrap();
    let pocketed = boolean(block, pocket, BooleanOp::Subtract)
        .unwrap()
        .unwrap();
    let prism = extrude(
        &island,
        [0.0, 0.0, -1.0],
        15.0,
        0.0,
        DraftCorner::Round,
        true,
    )
    .unwrap();
    let body = boolean(pocketed, prism, BooleanOp::Union).unwrap().unwrap();
    let (rec, order) = body.to_record().unwrap();
    let inside = |x: f64| (10.0 - 1e-9..=30.0 + 1e-9).contains(&x);
    let picked: Vec<usize> = (0..rec.edges.len())
        .filter(|&e| {
            rec.edges[e].vertices.iter().all(|&v| {
                let p = rec.vertices[v as usize].point;
                (p[2] - 20.0).abs() < 1e-9 && inside(p[0]) && inside(p[1])
            })
        })
        .collect();
    let loops = rim_loops(&rec, &picked).unwrap();
    let nearest = |p: [f64; 3]| {
        loops.holes[0]
            .iter()
            .map(|&(e, _)| {
                let d = body.edge_closest_point(&order, e, p).unwrap().unwrap();
                (d.distance, e)
            })
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .unwrap()
            .1
    };
    let marks: Vec<RimMark> = [[20.0, 25.0, 20.0], [20.0, 15.0, 20.0]]
        .map(|at| RimMark {
            edge: nearest(at),
            at,
            class: Class::Corner,
        })
        .to_vec();
    let fill_rim = |body, chain, holes, marks, classes| FillRim {
        body,
        chain,
        holes,
        order: 0,
        orders: Vec::new(),
        pins: Vec::new(),
        marks,
        classes,
        spans: 2,
        degree: 3,
    };
    let filled = filled_sheet(&fill_rim(
        &body,
        loops.rim.clone(),
        loops.holes.clone(),
        marks,
        Vec::new(),
    ))
    .unwrap_or_else(|e| panic!("the marked island does not fill: {e}"));
    let thinnest = filled
        .sheet
        .faces
        .iter()
        .map(|f| (f.rect[0][1] - f.rect[0][0]).min(f.rect[1][1] - f.rect[1][0]))
        .fold(f64::INFINITY, f64::min);
    assert!(thinnest > 1e-9, "a face {thinnest} wide");

    // a triangle tube's side cut a quarter along, the cut a straight vertex inside a side
    let h = 10.0 * 3f64.sqrt();
    let corners = [[-10.0, 0.0], [10.0, 0.0], [0.0, h]];
    let profile: Vec<Profile> = (0..3)
        .map(|i| {
            let ([x0, y0], [x1, y1]) = (corners[i], corners[(i + 1) % 3]);
            Profile::Line {
                start: [x0, y0, 0.0],
                end: [x1, y1, 0.0],
            }
        })
        .collect();
    let tube = extrude(
        &profile,
        [0.0, 0.0, -1.0],
        10.0,
        0.0,
        DraftCorner::Round,
        false,
    )
    .unwrap();
    let (rec, order) = tube.to_record().unwrap();
    let bottom = (0..rec.edges.len())
        .find(|&e| {
            rec.edges[e].vertices.iter().all(|&v| {
                let p = rec.vertices[v as usize].point;
                p[2].abs() < 1e-9 && p[1].abs() < 1e-9
            })
        })
        .unwrap();
    let cut = crate::trim::EdgeCut {
        edge: bottom,
        at: crate::trim::CutAt::Point([-5.0, 0.0, 0.0]),
    };
    let (cut, _) = crate::trim::split_edges(&tube, &order, &[cut])
        .unwrap()
        .split
        .unwrap();
    let rec = cut.to_record().unwrap().0;
    let top: Vec<usize> = (0..rec.edges.len())
        .filter(|&e| {
            rec.edges[e]
                .vertices
                .iter()
                .all(|&v| rec.vertices[v as usize].point[2] > -5.0)
        })
        .collect();
    let chain = rim_loops(&rec, &top).unwrap().rim;
    let quarter = chain
        .iter()
        .position(|&(e, along)| {
            let [a, b] = rec.edges[e].vertices;
            let p = rec.vertices[if along { a } else { b } as usize].point;
            (p[0] + 5.0).abs() < 1e-9 && p[1].abs() < 1e-9
        })
        .unwrap();
    let rim = fill_rim(
        &cut,
        chain,
        Vec::new(),
        Vec::new(),
        vec![(quarter, Class::Straight)],
    );
    let filled = filled_sheet(&rim)
        .unwrap_or_else(|e| panic!("the triangle's straight cut does not fill: {e}"));
    assert!(filled.sheet.seams.iter().all(|s| s.gap < 1e-9));
}

/// M3c end to end: a pentagon of 4 spans with the square at vertex `k` split (kite `k − 1`'s corner
/// of its sides `S1` and `T1`), its bottom side attached at G0, G1 and G2 to a box's top edge. The
/// split leaves short lines next to the side, which the attach rule now cuts across the whole run by
/// knot insertion, carried through the join into kite `k`, instead of refusing: the order holds
/// exactly, the join's columns agree to rounding before they are made one, and every edge has its
/// two faces.
#[test]
fn a_split_polygon_side_is_refined_across_its_join_and_attaches_exactly() {
    crate::test_corpus::rig_fixes();
    let (ts, chart, a, b) = bottom_side(5, 4);
    let ts = ts.split_squares_in(&[(chart, [3.5, 3.5])]).unwrap();
    let (rec, e, runs) = box_under(a, b, 10.0);
    for order in [0, 1, 2] {
        let tie = Tie {
            side: Side::T1,
            order,
            target: &rec,
            chain: vec![(e, runs)],
            pins: Vec::new(),
        };
        let out = attached_sheet_on(&ts, &[(chart, tie)]).unwrap();
        let seam = &out.seams[0];
        assert!(seam.exact, "G{order}: {seam:?}");
        assert!(seam.gap < 1e-9, "G{order}: gap {}", seam.gap);
        if order >= 1 {
            assert!(
                seam.angle <= angle_floor(),
                "G{order}: angle {}",
                seam.angle
            );
        }
        if order == 2 {
            assert!(seam.curvature < 1e-9, "G2: curvature {}", seam.curvature);
        }
        assert!(
            seam.join_mismatch < 1e-9,
            "G{order}: the join's columns differed by {}",
            seam.join_mismatch
        );
        assert!(out.cage.homogeneous().len() > ts.homogeneous().len());
        assert_pairs(&out);
    }
}

/// The open box's top rim, the
/// four sides of a flat cage over it attached to the rim's edges, each pinned to its wall. At each
/// corner side `b`'s edge runs along side `a`'s wall's normal, so the wrap test's `s` is 0 exactly,
/// in the
/// degenerate band, which builds (a wrap is refused only with `s` beyond its bound, and
/// this band): at G0 the rim is planar and so is every face; at G1 every corner holds G0 at its
/// point and reports the degenerate band, and the sheet meets the rim. The nine faces (four corner
/// faces, four strips, the core) meet along their twelve common sides.
#[test]
fn an_open_box_rim_takes_four_corners_in_the_degenerate_band() {
    crate::test_corpus::rig_fixes();
    let rec = make_box([0.0, 0.0, -10.0], [10.0, 10.0, 10.0])
        .unwrap()
        .to_record()
        .unwrap()
        .0;
    let top = face_where(&rec, |p| p[2].abs() < 1e-9);
    let cage = TSpline::flat_cage([10.0, 10.0], [4, 4], 3).unwrap();
    let edges = [
        (Side::T0, [0.0, 0.0, 0.0], [10.0, 0.0, 0.0]),
        (Side::S1, [10.0, 0.0, 0.0], [10.0, 10.0, 0.0]),
        (Side::T1, [0.0, 10.0, 0.0], [10.0, 10.0, 0.0]),
        (Side::S0, [0.0, 0.0, 0.0], [0.0, 10.0, 0.0]),
    ];
    for order in [0, 1] {
        let ties: Vec<Tie<'_>> = edges
            .iter()
            .map(|&(side, a, b)| {
                let (e, runs) = edge_between(&rec, a, b);
                let wall = faces_of(&rec, e).into_iter().find(|&f| f != top).unwrap();
                Tie {
                    side,
                    order,
                    target: &rec,
                    chain: vec![(e, runs)],
                    pins: vec![(e, wall)],
                }
            })
            .collect();
        let out = attached_sheet(&cage, &ties).unwrap();
        for seam in &out.seams {
            assert!(
                seam.gap < 1e-9,
                "G{order} {:?}: gap {}",
                seam.side,
                seam.gap
            );
            if order == 1 {
                for hold in &seam.corners {
                    let hold = hold.expect("every side's two ends are corners");
                    assert!(
                        hold.degenerate && hold.at_point == 0,
                        "{:?}: {hold:?}",
                        seam.side
                    );
                }
            }
        }
        if order == 0 {
            assert!(
                out.cage.points().iter().all(|p| p.z == 0.0),
                "a planar rim's cage is planar"
            );
            for f in &out.faces {
                assert!(
                    f.surface
                        .homogeneous()
                        .iter()
                        .all(|h| h.z.abs() <= 1e-12 * h.w.abs()),
                    "the face over {:?} leaves the plane",
                    f.rect
                );
            }
        }
        let (gap, sides) = shared_sides(&out);
        assert_eq!(sides, 12, "G{order}");
        assert!(gap < 1e-9, "G{order}: faces part by {gap}");
    }
}

/// T1 (attach to curves). The cage in the plane `x = 0`, its `s` along `+y` and
/// its `t` down `−z`; `S0` at G1 to the box's front left edge, down from its top corner at the
/// origin, so the sheet continues the box's left face (`x = 0`); `T0` at G0 to two curves picked in
/// reverse order: a 3D cubic spline of two Bézier pieces (each on `[0, 1]`, so the second is moved
/// on to `[1, 2]` when they are joined), given from its far end, and a rational quarter circle in
/// the plane `x = 0` from the box's corner, up to where the spline starts `1e-7` away. The chain
/// is put end to end and turned to run from the corner (ordering, orientation, the join
/// tolerance); one picked curve makes one strip, so the faces along `T0` are the corner face and
/// two strips; the side lies on both curves at every station, to the half gap at their joint
/// (their ends made one point there); the corner is shared and both sides hold there (the arc
/// leaves the corner along `+y`, in the left face's plane); `S0`'s G1 is exact. The same curves
/// at Tangent are refused: a curve has no faces beside it.
#[test]
fn a_side_follows_picked_curves_at_touch_beside_a_tangent_edge_side() {
    crate::test_corpus::rig_fixes();
    let rec = block();
    let (e, r) = edge_between(&rec, [0.0, 0.0, 0.0], [0.0, 0.0, -10.0]);
    let flat = TSpline::flat_cage([10.0, 5.0], [4, 2], 3).unwrap();
    let points: Vec<solidcore_record::Vec3> = flat
        .points()
        .iter()
        .map(|p| solidcore_record::Vec3::new(0.0, p.x, -2.0 * p.y))
        .collect();
    let cage = TSpline::new(flat.mesh().clone(), flat.degree(), &points, &flat.weights()).unwrap();
    let arc = Curve::Circle {
        frame: RecordFrame {
            origin: [0.0, 0.0, 5.0],
            x_axis: [0.0, 1.0, 0.0],
            y_axis: [0.0, 0.0, 1.0],
        },
        radius: 5.0,
    };
    let start = [0.0, 5.0, 5.0 + 1e-7];
    let (b1, b2, mid) = ([0.0, 5.0, 6.5], [0.3, 6.5, 7.5], [0.5, 7.5, 7.8]);
    let (c1, c2, far) = ([0.7, 8.5, 8.1], [0.8, 9.5, 8.0], [0.8, 10.0, 7.5]);
    let bezier = |points: Vec<[f64; 3]>| {
        (
            Curve::Spline {
                knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
                points,
            },
            [0.0, 1.0],
        )
    };
    let spline = vec![
        bezier(vec![far, c2, c1, mid]),
        bezier(vec![mid, b2, b1, start]),
    ];
    let curves = vec![spline, vec![(arc, [-PI / 2.0, 0.0])]];
    let s0 = Tie {
        side: Side::S0,
        order: 1,
        target: &rec,
        chain: vec![(e, r)],
        pins: Vec::new(),
    };
    let t0 = |order: usize| CurveTie {
        side: Side::T0,
        order,
        curves: curves.clone(),
        tolerance: 1e-5,
    };
    assert_eq!(
        curve_chain(&t0(0)).unwrap(),
        Ok(vec![(0, true), (1, false)]),
        "from the spline's free end, the arc run backwards"
    );
    let ties = [(0, Tied::Edges(s0.clone())), (0, Tied::Curves(t0(0)))];
    let out = attached_sheet_tied(&cage, &ties, &[]).unwrap();
    let (edge, touch) = (&out.seams[0], &out.seams[1]);
    assert_eq!((edge.side, touch.side), (Side::S0, Side::T0));
    assert!(
        edge.exact && edge.gap < 1e-9 && edge.angle < 1e-7,
        "S0 holds G1 exactly: {edge:?}"
    );
    assert!(
        touch.exact && touch.gap <= 1e-7,
        "T0 lies on its curves: {touch:?}"
    );
    let (Some(a), Some(b)) = (edge.corners[0], touch.corners[0]) else {
        panic!("the corner of S0 and T0 is shared: {edge:?}, {touch:?}");
    };
    assert!(a.full() && b.full(), "{a:?}, {b:?}");
    assert_eq!(
        along_t0(&out).len(),
        3,
        "the corner face and one strip per picked curve"
    );
    let ties = [(0, Tied::Edges(s0)), (0, Tied::Curves(t0(1)))];
    let refused = attached_sheet_tied(&cage, &ties, &[]).unwrap_err();
    assert!(
        matches!(refused, Error::Refused { reason, .. } if reason.contains("side T0") && reason.contains("no faces beside")),
        "Tangent to curves: {refused:?}"
    );
}

// ---- attaching keeps the user's grid and the sheet's smoothness -------------------------------

/// The cubic `n`-gon start of `spans` spans a kite in a circle of radius `r`, its middle lifted by
/// `0.3 r` as a bump that ends at the middles of the sides.
fn lifted_polygon(n: usize, spans: usize, r: f64) -> TSpline {
    let flat = TSpline::polygon_cage(n, [2.0 * r; 2], spans, 3).unwrap();
    let reach = r * det::cos(PI / n as f64);
    let points: Vec<solidcore_record::Vec3> = flat
        .points()
        .iter()
        .map(|p| {
            let rest = (1.0 - (p.x * p.x + p.y * p.y) / (reach * reach)).max(0.0);
            solidcore_record::Vec3::new(p.x, p.y, 0.3 * r * rest * rest)
        })
        .collect();
    let ctrl = solidcore_nurbs::tspline::weighted_points(&points, &flat.weights()).unwrap();
    TSpline::from_charts(flat.degree(), &flat.chart_defs(), flat.joins(), ctrl).unwrap()
}

/// The sheet running outwards from the straight side `a` to `b` of a polygon round the origin: a
/// level plane, or the half cylinder whose half circle stands on the side; with its edge from `a`
/// to `b`.
fn neighbour_beside(a: [f64; 3], b: [f64; 3], round: bool) -> (Brep, usize, bool) {
    let mid: [f64; 3] = std::array::from_fn(|k| 0.5 * (a[k] + b[k]));
    let away = mid[0].hypot(mid[1]);
    let out = [mid[0] / away, mid[1] / away, 0.0];
    let radius = 0.5 * (b[0] - a[0]).hypot(b[1] - a[1]);
    let profile = if round {
        Profile::Arc {
            center: mid,
            axis: out,
            reference: std::array::from_fn(|k| (a[k] - mid[k]) / radius),
            radius,
            start: 0.0,
            end: PI,
        }
    } else {
        Profile::Line { start: a, end: b }
    };
    let rec = extrude(&[profile], out, radius, 0.0, DraftCorner::Round, false)
        .unwrap()
        .to_record()
        .unwrap()
        .0;
    let (e, runs) = edge_between(&rec, a, b);
    (rec, e, runs)
}

/// The sheet's exact unit normal at `(s, t)` of chart `c`.
fn unit_normal(ts: &TSpline, c: usize, s: f64, t: f64) -> Vec3 {
    ts.normal_in(c, s, t)
        .unwrap()
        .unwrap_or_else(|| panic!("no normal at ({s}, {t}) of chart {c}"))
        .into()
}

/// The sheet's exact unit normals along lines across each of its charts, from the star point's
/// corner over `[0, to]` each way: seven lines each way and the diagonal, 24 steps a line.
fn normals_across(ts: &TSpline, to: f64) -> Vec<Vec<Vec3>> {
    let mut out = Vec::new();
    for c in 0..ts.chart_count() {
        for line in 0..15 {
            let fixed = to * (f64::from(line % 7) + 0.5) / 7.0;
            out.push(
                (0..=24)
                    .map(|i| {
                        let x = to * f64::from(i) / 24.0;
                        let (s, t) = match line / 7 {
                            0 => (x, fixed),
                            1 => (fixed, x),
                            _ => (x, x),
                        };
                        unit_normal(ts, c, s, t)
                    })
                    .collect(),
            );
        }
    }
    out
}

/// The angle between two unit vectors.
fn angle_between(a: Vec3, b: Vec3) -> f64 {
    a.cross(b).length().atan2(a.dot(b))
}

/// How far the normal turns along each of `lines`, summed over its steps.
fn turning(lines: &[Vec<Vec3>]) -> Vec<f64> {
    lines
        .iter()
        .map(|l| l.windows(2).map(|w| angle_between(w[0], w[1])).sum())
        .collect()
}

/// Attaching a sheet with a star point (a polygon start of 3 to 8 sides, 2 to 4 spans and two
/// sizes, its middle lifted; 4 sides the regular corner) keeps the user's grid and the sheet's
/// shape, at Touch, Tangent and Curvature beside each other, to level planes on every side and to
/// half cylinders on every other side:
/// - the cage keeps its points and lines, no star point's rings are split, and every free point
///   stays where it was;
/// - with no band asked for, the normal turns along lines across the whole sheet no more than with
///   every side asked Spread;
/// - the middle, the squares round the star point, does not get worse. A cubic row's function
///   reaches 2 squares in from it, and the deepest row an attachment sets is the edge at Touch and
///   Tangent and the first inner row at Curvature. So where the star point stands more than 2 (at
///   Curvature 3) squares from the sides the middle's normals are as they were, to rounding.
///   Nearer, the change's slope along a line through a square of the middle is, to first order, a
///   quadratic. One that stays within `m` of nothing goes at most from `m` to `-m` and back, so it
///   varies by at most `4 m`; and the change should die down from the sides inwards, so `m` is at
///   most the turn the attachment made at the sheet's sides. Hence a line there turns at most 4
///   times that turn more.
#[test]
fn attaching_keeps_a_star_sheets_grid_and_smoothness() {
    crate::test_corpus::rig_fixes();
    let mut wrong = Vec::new();
    for n in 3..=8usize {
        for spans in 2..=4usize {
            for (r, round) in [(10.0, false), (10.0, true), (35.0, false), (35.0, true)] {
                let case = format!("{n} sides, {spans} spans, radius {r}, round {round}");
                let ts = lifted_polygon(n, spans, r);
                let far = spans as f64;
                let corner = |c: usize| {
                    let p = ts.eval_in(c % n, far, far).unwrap();
                    [p.x, p.y, p.z]
                };
                // chart c's T1 names the side from its far corner to the next chart's
                let named: Vec<usize> = if round {
                    (0..n - 1).step_by(2).collect()
                } else {
                    (0..n).collect()
                };
                let beside: Vec<(Brep, usize, bool)> = named
                    .iter()
                    .map(|&c| neighbour_beside(corner(c), corner(c + 1), round))
                    .collect();
                let ties: Vec<(usize, Tie<'_>)> = named
                    .iter()
                    .zip(&beside)
                    .enumerate()
                    .map(|(i, (&c, (rec, e, runs)))| {
                        let tie = Tie {
                            side: Side::T1,
                            order: [1, 2, 0][i % 3],
                            target: rec,
                            chain: vec![(*e, *runs)],
                            pins: Vec::new(),
                        };
                        (c, tie)
                    })
                    .collect();
                let out = match (attached_sheet_on(&ts, &ties), spread_on(&ts, &ties)) {
                    (Ok(out), Ok(spread)) => {
                        let whole = |s: &AttachedSheet| -> f64 {
                            turning(&normals_across(&s.banded, far)).iter().sum()
                        };
                        let (got, want) = (whole(&out), whole(&spread));
                        if got > want * (1.0 + 1e-9) {
                            wrong.push(format!("{case}: the normal turns {got}, spread {want}"));
                        }
                        out
                    }
                    (a, b) => {
                        wrong.push(format!("{case}: {:?} {:?}", a.err(), b.err()));
                        continue;
                    }
                };
                let (before, after) = (ts.points(), out.cage.points());
                if after.len() != before.len() || out.cage.cage_lines() != ts.cage_lines() {
                    wrong.push(format!(
                        "{case}: {} points became {}",
                        before.len(),
                        after.len()
                    ));
                } else if (0..after.len()).any(|k| !out.locked[k] && after[k] != before[k]) {
                    wrong.push(format!("{case}: a free point moved"));
                }
                let sides: Vec<(usize, Side, usize)> =
                    ties.iter().map(|(c, t)| (*c, t.side, t.order)).collect();
                let (_, report) = ts.attach_rule_report(&sides).unwrap();
                if !report.round_star.is_empty() {
                    wrong.push(format!("{case}: rings split at {:?}", report.round_star));
                }

                // the middle
                let (was, is) = (normals_across(&ts, 1.0), normals_across(&out.banded, 1.0));
                let turned = was
                    .iter()
                    .flatten()
                    .zip(is.iter().flatten())
                    .map(|(a, b)| angle_between(*a, *b))
                    .fold(0.0, f64::max);
                let reach = if sides.iter().any(|s| s.2 == 2) { 3 } else { 2 };
                if spans > reach && turned > 1e-9 {
                    wrong.push(format!("{case}: the middle's normals turned by {turned}"));
                }
                let at_side = |s: &TSpline| -> Vec<Vec3> {
                    (0..n)
                        .flat_map(|c| (0..=24).map(move |i| (c, far * f64::from(i) / 24.0)))
                        .flat_map(|(c, x)| [(c, x, far), (c, far, x)])
                        .map(|(c, a, b)| unit_normal(s, c, a, b))
                        .collect()
                };
                let brought = at_side(&ts)
                    .iter()
                    .zip(at_side(&out.banded))
                    .map(|(a, b)| angle_between(*a, b))
                    .fold(0.0, f64::max);
                let over = turning(&was)
                    .iter()
                    .zip(turning(&is))
                    .map(|(a, b)| b - a)
                    .fold(f64::MIN, f64::max);
                if over > 4.0 * brought + 1e-9 {
                    wrong.push(format!(
                        "{case}: a line in the middle turns {over} more, the sides {brought}"
                    ));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

// ---- the halves of a tube split along its length ------------------------------------------------

/// A flat pentagon cage of 2 spans a kite, inscribed in the circle of radius `radius` round the z
/// axis, at height `z`. Kite 0's `T1` runs from the middle of a side to a vertex; its run goes on
/// into kite 1's `S1`, so it is that whole side.
fn pentagon(radius: f64, z: f64) -> TSpline {
    let ts = TSpline::polygon_cage(5, [2.0 * radius; 2], 2, 3).unwrap();
    let moved: Vec<solidcore_record::Vec3> = ts
        .points()
        .iter()
        .map(|p| solidcore_record::Vec3::new(p.x, p.y, p.z + z))
        .collect();
    let ctrl = solidcore_nurbs::tspline::weighted_points(&moved, &ts.weights()).unwrap();
    TSpline::from_charts(ts.degree(), &ts.chart_defs(), ts.joins(), ctrl).unwrap()
}

/// `p + a x + b y` coordinate by coordinate.
fn moved(p: [f64; 3], a: f64, x: [f64; 3], b: f64, y: [f64; 3]) -> [f64; 3] {
    [0, 1, 2].map(|k| p[k] + a * x[k] + b * y[k])
}

/// A side of [`pentagon`] in the plane: its ends `v` and `w` (kite 0's vertex and kite 1's), its
/// length, the unit direction along it from `v` to `w`, and the horizontal unit direction out of
/// the pentagon across it.
struct FlatSide {
    v: [f64; 3],
    w: [f64; 3],
    length: f64,
    along: [f64; 3],
    out: [f64; 3],
}

/// The side of `ts` between the vertices of kites 0 and `kite`.
fn flat_side(ts: &TSpline, kite: usize) -> FlatSide {
    let at = |chart: usize| {
        let p = ts.eval_in(chart, 2.0, 2.0).unwrap();
        [p.x, p.y, p.z]
    };
    let (v, w) = (at(0), at(kite));
    let (dx, dy) = (w[0] - v[0], w[1] - v[1]);
    let length = dx.hypot(dy);
    let mut out = [dy / length, -dx / length, 0.0];
    if out[0] * v[0] + out[1] * v[1] < 0.0 {
        out = [-out[0], -out[1], 0.0];
    }
    FlatSide {
        v,
        w,
        length,
        along: [dx / length, dy / length, 0.0],
        out,
    }
}

/// The chain of `rec`'s edges from its vertex at `from` to the one at `goal` through edges whose
/// vertices all lie in the plane through `from` square to `out` (a half tube's end arc), each with
/// whether the chain runs along the edge's own direction.
fn end_arc(rec: &Brep, mut from: [f64; 3], goal: [f64; 3], out: [f64; 3]) -> Vec<(usize, bool)> {
    let near = |p: [f64; 3], q: [f64; 3]| (0..3).all(|k| (p[k] - q[k]).abs() < 1e-6);
    let at = |v: u32| rec.vertices[v as usize].point;
    let end = from;
    let on_end = |e: &Edge| {
        e.vertices[0] != e.vertices[1]
            && e.vertices.iter().all(|&v| {
                (0..3)
                    .map(|k| (at(v)[k] - end[k]) * out[k])
                    .sum::<f64>()
                    .abs()
                    < 1e-6
            })
    };
    let mut chain: Vec<(usize, bool)> = Vec::new();
    while !near(from, goal) {
        let next = rec.edges.iter().enumerate().find_map(|(i, e)| {
            if chain.iter().any(|&(c, _)| c == i) || !on_end(e) {
                return None;
            }
            let [v0, v1] = e.vertices;
            if near(at(v0), from) {
                Some((i, true, at(v1)))
            } else if near(at(v1), from) {
                Some((i, false, at(v0)))
            } else {
                None
            }
        });
        let (i, runs, to) = next.unwrap_or_else(|| panic!("no edge of the end arc from {from:?}"));
        chain.push((i, runs));
        from = to;
        assert!(chain.len() <= 8, "the end arc does not reach {goal:?}");
    }
    chain
}

/// Each half of the split tube: its name, its record and the chain of its end arc.
type TubeHalf = (&'static str, Brep, Vec<(usize, bool)>);

/// The two halves of a sheet cylinder beside `side` of a [`pentagon`]: its axis in the plane z = 0
/// square to the side through its middle, its radius `2/5` of the side's length, its near end
/// `3/20` of it outside the pentagon, extruded from a whole circle at its far end drawn from the
/// side's direction (a sketch circle on a plane square to the axis), then split along its length by
/// the plane z = 0. Both halves lie on one cylinder's parametrisation, cut where its circle meets
/// that plane: at its start, and half way round, where the circle's arcs join (so a half's interval
/// can end a rounding beside the joint's knot). Named by the side of z = 0 their end arcs lie on.
fn tube_halves(side: &FlatSide) -> Vec<TubeHalf> {
    let l = side.length;
    let radius = 0.4 * l;
    let foot = {
        let m = moved(side.v, l / 2.0, side.along, 0.15 * l, side.out);
        [m[0], m[1], 0.0]
    };
    let tube = extrude(
        &[Profile::Arc {
            center: moved(foot, 2.0 * l, side.out, 0.0, side.along),
            axis: side.out.map(|x| -x),
            reference: side.along,
            radius,
            start: 0.0,
            end: 2.0 * PI,
        }],
        side.out.map(|x| -x),
        2.0 * l,
        0.0,
        DraftCorner::Round,
        false,
    )
    .unwrap();
    let corners = [(-1.0, -1.0), (3.0, -1.0), (3.0, 1.0), (-1.0, 1.0)]
        .map(|(a, b)| moved(foot, a * l, side.out, b * l, side.along));
    let lines: Vec<Profile> = (0..4)
        .map(|i| Profile::Line {
            start: corners[i],
            end: corners[(i + 1) % 4],
        })
        .collect();
    let plane = crate::sweep::planar_faces(&lines).unwrap();
    let parts = crate::trim::split_sheet(&tube, &plane).unwrap();
    assert_eq!(
        parts.len(),
        2,
        "the plane z = 0 cuts the tube in two halves"
    );
    let mut out = Vec::new();
    for part in &parts {
        let rec = part.to_record().unwrap().0;
        let chain = end_arc(
            &rec,
            moved(foot, -radius, side.along, 0.0, side.out),
            moved(foot, radius, side.along, 0.0, side.out),
            side.out,
        );
        let (c, _) = edge_curve(&rec, &rec.edges[chain[0].0]).unwrap();
        let (a, b) = c.param_bounds();
        let mid = c.derivs((a + b) / 2.0, Span::Left, 0).unwrap()[0];
        let name = if mid.z > 0.0 { "top" } else { "bottom" };
        out.push((name, rec, chain));
    }
    out.sort_by_key(|h| h.0 != "top");
    out
}

/// The variant name of a record value.
fn kind<T: std::fmt::Debug>(x: &T) -> String {
    format!("{x:?}")
        .split([' ', '{', '('])
        .next()
        .unwrap_or_default()
        .to_string()
}

/// A record curve's knots, or its kind.
fn curve_knots(c: &Curve) -> String {
    match c {
        Curve::Spline { knots, .. } | Curve::RationalSpline { knots, .. } => format!("{knots:?}"),
        other => kind(other),
    }
}

/// A record surface's knots, or its kind.
fn surface_knots(s: &Surface) -> String {
    match s {
        Surface::Spline {
            u_knots, v_knots, ..
        }
        | Surface::RationalSpline {
            u_knots, v_knots, ..
        } => format!("u {u_knots:?}, v {v_knots:?}"),
        other => kind(other),
    }
}

/// A pcurve's end points (u, v) and its knots.
fn pcurve_ends(c: &Curve2) -> String {
    let (knots, ends) = match c {
        Curve2::Spline { knots, points } => {
            (knots, [points.first().copied(), points.last().copied()])
        }
        Curve2::RationalSpline { knots, homogeneous } => {
            let flat = |p: Option<&[f64; 3]>| p.map(|&[u, v, w]| [u / w, v / w]);
            (knots, [homogeneous.first(), homogeneous.last()].map(flat))
        }
    };
    format!("{ends:?} on {knots:?}")
}

/// What a half's record says of its end arc, for the failure message: per edge its interval,
/// its knots (its NURBS form's), its tolerance, and per use its face, the loop's way along it,
/// its pcurve's ends and the face's knots and domain.
fn arc_record(rec: &Brep, chain: &[(usize, bool)]) -> String {
    let mut out = String::new();
    for &(e, runs) in chain {
        let edge = &rec.edges[e];
        write!(
            out,
            "\n    edge {e} ({}, the chain runs along it: {runs}): interval {:?}, knots {}, tolerance {:e} (body {:e})",
            kind(&edge.curve),
            edge.interval,
            curve_knots(edge.parameters()),
            edge.tolerance,
            rec.tolerance
        )
        .unwrap();
        for u in &edge.uses {
            let face = &rec.faces[u.face as usize];
            let Loop::Edges { edges } = &face.loops[u.r#loop as usize] else {
                continue;
            };
            let used = &edges[u.position as usize];
            write!(
                out,
                "\n      on face {} ({}): forward {}, pcurve {}, face knots {}, domain {:?}",
                u.face,
                kind(&face.surface),
                used.forward,
                pcurve_ends(&used.pcurve),
                surface_knots(face.parameters()),
                face.domain
            )
            .unwrap();
        }
    }
    out
}

/// A pentagon's side attached to the end arc of either half of a tube split along its length
/// ([`tube_halves`]; an iso line of the cylinder's NURBS form, at G0 the edge's own curve). The
/// halves are mirror images in shape, though not in parametrisation, and every half and order must
/// behave alike. The split computes its cuts, so a half's end arc can stop a rounding beside the
/// knot where the circle's arcs join; read as it stands, that end left a span of rounding width,
/// whose derivatives are rounding magnified by its inverse length: one half was refused at every
/// order, or the other built at G2 without holding it, while their mirror images built
/// (the edge's curve, and the neighbour's field with it, end on the knot: `chain::settled_range`).
/// Over sizes from 1 to 500, the sheet lying `1/8` of the side's length under the tube's axis, each
/// half must build at G0, G1 and G2 and hold exactly: where the end falls beside the knot differs
/// from size to size, the outcome may not. The failure message lists every case's outcome and what
/// the records say of the end arcs.
#[test]
fn a_side_attaches_to_either_half_of_a_split_tube_at_every_order() {
    crate::test_corpus::rig_fixes();
    let mut lines = Vec::new();
    let mut fine = true;
    for radius in [1.0, 2.0, 3.0, 5.0, 8.0, 13.0, 20.0, 64.0, 100.0, 500.0] {
        let l = flat_side(&pentagon(radius, 0.0), 1).length;
        let ts = pentagon(radius, -l / 8.0);
        for (name, rec, chain) in &tube_halves(&flat_side(&ts, 1)) {
            lines.push(format!(
                "circumradius {radius}, {name} half:{}",
                arc_record(rec, chain)
            ));
            for order in 0..=2 {
                let tie = Tie {
                    side: Side::T1,
                    order,
                    target: rec,
                    chain: chain.clone(),
                    pins: Vec::new(),
                };
                match attached_sheet_on(&ts, &[(0, tie)]) {
                    Ok(out) => {
                        let s = &out.seams[0];
                        let holds = s.exact
                            // the gap is a length: rounding of coordinates of the part's size
                            && s.gap < 1e-9 * radius.max(1.0)
                            // The angle is read from the cosine of two unit normals that agree to
                            // rounding: acos(1 − u) ≈ √(2u) ≈ 1.5e-8 for u = 2⁻⁵³·2, so no bound
                            // below that can hold; 1e-7, as the other attach tests use.
                            && (order < 1 || s.angle < 1e-7)
                            && (order < 2 || s.curvature < 1e-7);
                        fine &= holds;
                        lines.push(format!(
                            "  G{order}: {} (exact {}, gap {:.1e}, angle {:.1e}, curvature jump {:.1e}, join mismatch {:.1e})",
                            if holds { "builds and holds" } else { "builds but does not hold" },
                            s.exact,
                            s.gap,
                            s.angle,
                            s.curvature,
                            s.join_mismatch
                        ));
                    }
                    Err(e) => {
                        fine = false;
                        lines.push(format!(
                            "  G{order}: refused: {e} ({:?})",
                            crate::session::take_failure_detail()
                        ));
                    }
                }
            }
        }
    }
    assert!(
        fine,
        "a side attached to each half of the split tube:\n{}",
        lines.join("\n")
    );
}

/// One face of a sheet alone: its surface over its rectangle.
fn face_net(f: &SheetFace) -> Net {
    let mut net = surface_from_nurbs(&f.surface).unwrap();
    let [[s0, s1], [t0, t1]] = f.rect;
    let r = net.parameter_bounds();
    if [r.ul, r.ur, r.vb, r.vt] != [s0, s1, t0, t1] {
        net = extract_patch(&net, Rectangle::new(s0, s1, t0, t1)).unwrap();
    }
    net
}

/// A sheet body of one face on `net`, over its whole domain.
fn net_body(net: &Net) -> Body {
    let surface = solidcore::surface::surface::Surface::from(BSplineSurface::from_gw_nurb(net));
    crate::session::run("tspline_face", |k| {
        let mut b = solidcore::topology::brep::p3::new_brep(
            k,
            solidcore::geom::tol::USE_DEFAULT,
            solidcore::geom::tol::USE_DEFAULT,
        )?;
        solidcore::blend::fillet_executive::api::create_face_from_surface(k, &mut b, &surface)?;
        b.refresh_cached_topology();
        Ok(b)
    })
    .map(Body::new)
    .unwrap()
}

/// `net`'s face thickened by `d` (negative: against its normals), or (`symmetric`) by `d` half each
/// way, through the thicken the app uses: whether it made a valid solid with no face failing
/// SMLib's internal pole test ([`internal_poles`]), and one line saying so with its time.
fn thickened(net: &Net, d: f64, symmetric: bool) -> (bool, String) {
    let body = net_body(net);
    let start = std::time::Instant::now();
    let made = crate::offset::thicken(&body, d, symmetric);
    let ms = start.elapsed().as_secs_f64() * 1e3;
    // the full check: a proof of the volume's sign asks for nets, and the skin behind a symmetric
    // thicken stays on implicit offsets
    let (fine, outcome) = match made.and_then(|()| body.check(crate::check::CheckLevel::All)) {
        Ok(report) if report.is_valid() => (true, "a valid solid".to_string()),
        Ok(report) => (false, format!("no valid solid: {report}")),
        Err(e) => (false, format!("refused: {e}")),
    };
    let poles = internal_poles(&body);
    let way = if symmetric {
        "half each way"
    } else {
        "one way"
    };
    (
        fine && poles.is_empty(),
        format!("{d} {way}: {outcome} in {ms:.0} ms, internal poles {poles:?}"),
    )
}

/// The faces of `body` whose B-spline fails SMLib's `SmBSplineSurface` test #2, "Bad Internal
/// Pole" (degree + 1 control points of a span coincident within 1e-6, its tolerance: what a span
/// as thin as a face's stray past its extension's joint gives), each with
/// its index, whether it is an offset's certified net (it carries an offset definition), its
/// degrees, its spans and its shortest span in each direction.
fn internal_poles(body: &Body) -> Vec<String> {
    use solidcore::surface::surface::assert_valid::has_internal_pole;
    use solidcore::surface::surface::SurfaceKind;
    let found = crate::session::read_body("internal_poles", body, |k, b| {
        let mut out = Vec::new();
        for (i, f) in solidcore::topology::brep::p1::faces(b, None)?
            .into_iter()
            .enumerate()
        {
            let Some(s) = b.face(f)?.surface.as_ref() else {
                continue;
            };
            let SurfaceKind::BSpline(part) = s.kind() else {
                continue;
            };
            if !has_internal_pole(k, s, part, 1e-6)? {
                continue;
            }
            let spans = |knots: &[f64]| {
                let mut distinct = knots.to_vec();
                distinct.dedup();
                let shortest = distinct
                    .windows(2)
                    .map(|w| w[1] - w[0])
                    .fold(f64::INFINITY, f64::min);
                format!(
                    "{} spans, shortest {shortest:.1e}",
                    distinct.len().saturating_sub(1)
                )
            };
            let what = if s.offset_definition().is_some() {
                "an offset net"
            } else {
                "a B-spline"
            };
            out.push(match part.gw_nurb() {
                Some(n) => {
                    let (p, q) = n.degrees();
                    format!(
                        "face {i}, {what} of degrees ({p}, {q}), u {}, v {}",
                        spans(n.u_knots()),
                        spans(n.v_knots())
                    )
                }
                None => format!("face {i}, {what} with no NURB"),
            });
        }
        Ok(Some(out))
    })
    .unwrap();
    found.unwrap_or_default()
}

/// A cage side tied at Curvature to a cylinder's end arc and the next side at Tangent, meeting at
/// the arc's end. Where two tied sides meet, the corner face takes both sides' versions into one
/// homogeneous scale, each times the other side's edge weight. Read off the version's row 0, that
/// weight carries the arc's quadratic weight raised to the face's degree along the side (8 at
/// Curvature), so the corner face came out of degree `4 + 8 = 12` along the arc's side (`5 + 8`
/// beside a Curvature side), and the offset's regularity forms, of degree `12 p - 4`, passed their
/// cap of 128: the sheet built, but thickening it by any wall failed with "Bernstein product degree
/// too large" (`strip::version_scale` keeps the factor's own degree).
///
/// Here, with `l` the length of a [`pentagon`]'s side: kite 0's `T1` at Curvature to the end arc of
/// a cylinder of radius `1.6 l` square to the side, the arc of length `l` leaving the pentagon's
/// vertex level (the cylinder's top line) and dropping along the side; and its `S1` at Tangent to
/// the pentagon's next side itself, the edge of a level plane beyond it. Both neighbours' tangent
/// planes are the pentagon's at the corner, so the corner holds to its twist and every face stays
/// near the cage (with a neighbour turned off that plane the corner fades to Touch and the strips,
/// pulled off the cage, can fold: a refusal of the fixture's, not the degree's).
///
/// The sheet must build, and every face the attachment raised (all but the cage's bicubic faces)
/// must thicken into a valid solid: by a wall of `l / 35`, by twice that half
/// each way, and by `l / 45` one way, along its normals and against them, with no face failing SMLib's
/// internal pole test ([`thickened`]). So must the largest rational
/// face raised exactly to degrees (8, 10), those of a corner between an arc side at Curvature and
/// another sheet's rational edge at Tangent, and every face raised by a tie at Curvature to a half
/// circle whose NURBS form has a knot inside it ([`tube_halves`]). All of that spread, the cage's
/// own reach.
///
/// With a thin band of half the first cell on both sides (at Curvature a side's choice) each side
/// reports its band's width and tightest radius, and every face the attachment raised thickens by
/// half the least radius reported. The message (printed with `--nocapture`, and on failure) lists
/// every face's degrees, whether it is rational, how it thickened and what that cost, where, and
/// each band's report.
#[test]
fn a_sheet_with_a_corner_beside_an_arc_at_curvature_thickens() {
    crate::session::set_thread_fixes(solidcore::kernel::UpstreamFixes::NAMES.iter().copied())
        .unwrap();
    let ts = pentagon(15.0, 0.0);
    // T1's side from kite 0's vertex to kite 1's, and S1's to kite 4's
    let (arc_side, line_side) = (flat_side(&ts, 1), flat_side(&ts, 4));
    let (v, l) = (arc_side.v, arc_side.length);
    let (wall, thin_wall) = (l / 35.0, l / 45.0);
    let radius = 1.6 * l;
    let angle = 1.0 / 1.6;
    let (sn, cs) = det::sin_cos(angle);
    let center = [v[0], v[1], v[2] - radius];
    let mut arc_end = moved(center, radius * sn, arc_side.along, 0.0, arc_side.out);
    arc_end[2] += radius * cs;
    // the arc's axis: `z × along`, so that it runs from the top towards `along`
    let axis = [-arc_side.along[1], arc_side.along[0], 0.0];
    let cylinder = extrude(
        &[Profile::Arc {
            center,
            axis,
            reference: [0.0, 0.0, 1.0],
            radius,
            start: 0.0,
            end: angle,
        }],
        arc_side.out,
        1.5 * l,
        0.0,
        DraftCorner::Round,
        false,
    )
    .unwrap()
    .to_record()
    .unwrap()
    .0;
    let arc = edge_between(&cylinder, v, arc_end);
    // the level plane beyond S1
    let w = line_side.w;
    let plane = extrude(
        &[Profile::Line { start: v, end: w }],
        line_side.out,
        l / 2.0,
        0.0,
        DraftCorner::Round,
        false,
    )
    .unwrap()
    .to_record()
    .unwrap()
    .0;
    let line = edge_between(&plane, v, w);
    let ties = [
        (
            0,
            Tie {
                side: Side::T1,
                order: 2,
                target: &cylinder,
                chain: vec![arc],
                pins: Vec::new(),
            },
        ),
        (
            0,
            Tie {
                side: Side::S1,
                order: 1,
                target: &plane,
                chain: vec![line],
                pins: Vec::new(),
            },
        ),
    ];
    // the cage's own reach first
    let out = spread_on(&ts, &ties).unwrap_or_else(|e| panic!("the sheet does not build: {e}"));
    let mut lines = Vec::new();
    let mut fine = true;
    // the rational face of the most coefficients, raised further below
    let mut largest: Option<(usize, Net)> = None;
    for (i, f) in out.faces.iter().enumerate() {
        let net = face_net(f);
        let (p, q) = net.degrees();
        let rational = if net.is_rational() {
            "rational"
        } else {
            "polynomial"
        };
        let raised = (p, q) != (3, 3) || net.is_rational();
        let outcome = if raised {
            let (thickens, line) = thickened(&net, wall, false);
            let (both_ways, symmetric) = thickened(&net, 2.0 * wall, true);
            let (out_ok, outward) = thickened(&net, thin_wall, false);
            let (in_ok, inward) = thickened(&net, -thin_wall, false);
            fine &= thickens && both_ways && out_ok && in_ok;
            format!("{line}\n    {symmetric}\n    {outward}\n    {inward}")
        } else {
            "the cage's own (not thickened here)".to_string()
        };
        lines.push(format!(
            "  face {i} over {:?}: degrees ({p}, {q}), {rational}: {outcome}",
            f.rect
        ));
        if net.is_rational()
            && largest
                .as_ref()
                .is_none_or(|(_, l)| l.degrees().0 * l.degrees().1 < p * q)
        {
            largest = Some((i, net));
        }
    }
    // The heaviest corner these ties give: degree (8, 10), between an arc side at Curvature and
    // another sheet's rational edge at Tangent. The proofs' cost follows the
    // face's degrees, so the largest rational face here, raised exactly to 10 in its lower
    // degree (the same surface), stands for it: its tangent bound's product, of degree
    // `15 * 10 - 5 = 145`, passes the cap of 128.
    if let Some((i, net)) = largest {
        let (p, q) = net.degrees();
        let elevate = |by: usize, along: Direction| {
            solidcore::nurbs::srf_tool::p2::elevate_degree(&net, by, along).unwrap()
        };
        let raised = if q <= p && q < 10 {
            elevate(10 - q, Direction::V)
        } else if p < 10 {
            elevate(10 - p, Direction::U)
        } else {
            net.clone()
        };
        let (p, q) = raised.degrees();
        let (thickens, line) = thickened(&raised, wall, false);
        let (both_ways, symmetric) = thickened(&raised, 2.0 * wall, true);
        fine &= thickens && both_ways;
        lines.push(format!(
            "  face {i} raised to degrees ({p}, {q}), rational: {line}\n    \
             {symmetric}"
        ));
    } else {
        fine = false;
        lines.push("  no rational face to raise".to_string());
    }
    // a tie to a half circle, whose NURBS form has a knot inside it, which the faces along it
    // carry, on the cage lowered under the tube's axis
    let low = pentagon(15.0, -l / 8.0);
    let halves = tube_halves(&flat_side(&low, 1));
    lines.push("kite 0 T1 at Curvature to the top half of a split tube:".to_string());
    if let Some((_, rec, chain)) = halves.iter().find(|h| h.0 == "top") {
        let tie = Tie {
            side: Side::T1,
            order: 2,
            target: rec,
            chain: chain.clone(),
            pins: Vec::new(),
        };
        match spread_on(&low, &[(0, tie)]) {
            Ok(half) => {
                for (i, f) in half.faces.iter().enumerate() {
                    let net = face_net(f);
                    let (p, q) = net.degrees();
                    if (p, q) == (3, 3) && !net.is_rational() {
                        continue;
                    }
                    let (both_ways, symmetric) = thickened(&net, 2.0 * wall, true);
                    let (out_ok, outward) = thickened(&net, thin_wall, false);
                    let (in_ok, inward) = thickened(&net, -thin_wall, false);
                    fine &= both_ways && out_ok && in_ok;
                    lines.push(format!(
                        "  face {i} over {:?}: degrees ({p}, {q}), {}: {symmetric}\n    \
                             {outward}\n    {inward}",
                        f.rect,
                        if net.is_rational() {
                            "rational"
                        } else {
                            "polynomial"
                        }
                    ));
                }
            }
            Err(e) => {
                fine = false;
                lines.push(format!("  the sheet does not build: {e}"));
            }
        }
    } else {
        fine = false;
        lines.push("  no top half".to_string());
    }
    // a thin band of half the first cell on both sides (at Curvature it bends tightly): each reports
    // its width and, from exact derivatives at stations, its tightest radius, and no floor refuses a
    // tight one; the side at Curvature beside the arc bends, so a radius is reported. Every face the
    // attachment raised (its degrees above the cage's bicubic: the strips and the corner face, all
    // inside the bands) thickens by half the least radius reported: the report is measured at
    // stations, so it bounds the true least radius only up to its sampling, and the half is this
    // test's margin for that.
    lines.push("the thin bands:".to_string());
    let tied: Vec<(usize, Tied<'_>)> = ties
        .iter()
        .map(|(c, t)| (*c, Tied::Edges(t.clone())))
        .collect();
    // the bands fit beside this star point once its rings are split
    let (round, _) = ts.split_squares_report(&[(0, [0.5, 0.5])]).unwrap();
    let thin = attached_sheet_banded(&round, &tied, &[], &[], &[Band::Thin(BAND_MOST); 2])
        .unwrap_or_else(|e| panic!("the sheet with thin bands does not build: {e}"));
    let mut least = f64::INFINITY;
    for seam in &thin.seams {
        let Some(band) = &seam.band else {
            fine = false;
            lines.push(format!("  side {:?}: no band", seam.side));
            continue;
        };
        lines.push(format!(
            "  side {:?}: {} of the first cell, {:?} mm wide, tightest radius {:?}",
            seam.side, band.fraction, band.width, band.radius
        ));
        fine &= band.fraction == BAND_MOST && 0.0 < band.width[0] && band.width[0] <= band.width[1];
        if let Some(r) = band.radius {
            least = least.min(r);
        }
    }
    fine &= least.is_finite();
    let allowance = least / 2.0;
    for (i, f) in thin.faces.iter().enumerate() {
        let net = face_net(f);
        let (p, q) = net.degrees();
        if (p, q) == (3, 3) {
            continue;
        }
        let (thickens, line) = thickened(&net, allowance, false);
        fine &= thickens;
        lines.push(format!(
            "  face {i} over {:?}: degrees ({p}, {q}), by half the least radius, {allowance}: {line}",
            f.rect
        ));
    }
    // (with --nocapture: what each face's thicken cost, and where)
    println!("the sheet's faces thickened:\n{}", lines.join("\n"));
    assert!(
        fine,
        "the sheet's faces (seams {:?}):\n{}",
        out.seams,
        lines.join("\n")
    );
}

/// A tube capped by a T-spline: a sheet cylinder of radius `r` and height `2 r` whose top rim is
/// filled at Curvature and sewn on (an O-grid: four star points, whose faces are C2 pieces on
/// double knots, met by the tube's ruled wall across smooth edges).
fn capped_tube(r: f64) -> Body {
    use crate::tspline_fill::{fill, rim_loops, FillRim};
    let tube = extrude(
        &[0.0, PI].map(|a| Profile::Arc {
            center: [0.0; 3],
            axis: [0.0, 0.0, 1.0],
            reference: [1.0, 0.0, 0.0],
            radius: r,
            start: a,
            end: a + PI,
        }),
        [0.0, 0.0, 1.0],
        2.0 * r,
        0.0,
        DraftCorner::Round,
        false,
    )
    .unwrap();
    let rec = tube.to_record().unwrap().0;
    let top: Vec<usize> = (0..rec.edges.len())
        .filter(|&e| {
            rec.edges[e]
                .vertices
                .iter()
                .all(|&v| (rec.vertices[v as usize].point[2] - 2.0 * r).abs() < 1e-9 * r)
        })
        .collect();
    let rim = FillRim {
        body: &tube,
        chain: rim_loops(&rec, &top).unwrap().rim,
        holes: Vec::new(),
        order: 2,
        orders: Vec::new(),
        pins: Vec::new(),
        marks: Vec::new(),
        classes: Vec::new(),
        spans: 3,
        degree: 3,
    };
    fill(&rim, true).unwrap().body
}

/// The sheet of [`capped_tube`] thickened by a sixtieth of its radius one way, inward and outward
/// (the dome folds past about a forty-fifth of the radius inward). Each must make a solid the full
/// check takes, and takes again read back from its record, none of whose faces fails SMLib's internal pole test ([`internal_poles`]) and none of
/// whose edges has a sliver span or ends a hair beside a `C0` knot of its curve or a use's UV trim
/// ([`edge_sliver_report`], [`c0_knot_slivers`]).
///
/// Where a face meets the next across a smooth edge, the offsets' reach into each other is
/// rounding, and an extension that thin gives the offset's net a span whose control points
/// coincide. The extension is as wide whatever the size, so on a small tube it is the larger part
/// of a face. Without the cut of a net's sliver ends (`replace_implicit_offsets`) both fail the check.
#[test]
fn a_capped_tube_thickens() {
    crate::session::set_thread_fixes(solidcore::kernel::UpstreamFixes::NAMES.iter().copied())
        .unwrap();
    let r = 4.0;
    let checked = |body: &Body| match body.check(crate::check::CheckLevel::All) {
        Ok(report) if report.is_valid() => Ok(()),
        Ok(report) => Err(format!("the full check refuses it: {report}")),
        Err(e) => Err(format!("the full check could not run: {e:?}")),
    };
    let mut lines = Vec::new();
    let mut fine = true;
    for (what, thickness) in [("inward", -r / 60.0), ("outward", r / 60.0)] {
        let body = capped_tube(r);
        let made = crate::offset::thicken(&body, thickness, false)
            .map_err(|e| format!("refused: {e}"))
            .and_then(|()| checked(&body))
            .and_then(|()| {
                let rec = body.to_record().map_err(|e| format!("no record: {e}"))?.0;
                let back = Body::from_record(&rec, false).map_err(|e| format!("not read: {e}"))?;
                checked(&back.0).map_err(|e| format!("read back, {e}"))
            });
        let poles = internal_poles(&body);
        let slivers = edge_sliver_report(&body);
        let beside = c0_knot_slivers(&body);
        fine &= made.is_ok() && poles.is_empty() && slivers.is_empty() && beside.is_empty();
        lines.push(format!(
            "{what}: {made:?}; internal poles: {poles:?}; edges with a sliver span: {slivers:?}; \
             edge ends beside a C0 knot: {beside:?}"
        ));
    }
    assert!(fine, "{}", lines.join("\n"));
}

/// What a chain's vertex, or a knot of its one edge, lies beside in
/// [`a_place_beside_a_grid_line_is_on_it_at_every_size`].
#[derive(Clone, Copy, Debug)]
enum Beside {
    /// The vertex between two lines.
    Line,
    /// The vertex between a line and the arc it runs on into.
    Arc,
    /// The smooth inner knot of one spline edge.
    Knot,
}

/// A wall of size `k` on a chain whose vertex (or knot) lies `off` past the middle, and a flat cage
/// of four spans attached under it at `order`, the whole turned and moved away from the origin
/// where `away`: the sheet, and the wall's tolerance.
fn attached_beside(
    (k, off): (f64, f64),
    beside: Beside,
    order: usize,
    away: bool,
) -> Result<(AttachedSheet, f64)> {
    let turn = |p: [f64; 3]| {
        if !away {
            return p;
        }
        let ((s, c), (t, d)) = (det::sin_cos(0.7), det::sin_cos(0.4));
        let q = [c * p[0] - s * p[1], s * p[0] + c * p[1], p[2]];
        [q[0], d * q[1] - t * q[2], t * q[1] + d * q[2]]
    };
    let far = if away {
        [130.0, -812.0, 55.5]
    } else {
        [0.0; 3]
    };
    let at = |x: f64, y: f64, z: f64| {
        let p = turn([x, y, z]);
        [p[0] + far[0], p[1] + far[1], p[2] + far[2]]
    };
    let mid = 0.5 * k + off;
    let first = Profile::Line {
        start: at(0.0, 0.0, 0.0),
        end: at(mid, 0.0, 0.0),
    };
    let (sin, cos) = det::sin_cos(1.0);
    let (chain, joints) = match beside {
        Beside::Line => (
            vec![
                first,
                Profile::Line {
                    start: at(mid, 0.0, 0.0),
                    end: at(k, 0.0, 0.0),
                },
            ],
            vec![at(0.0, 0.0, 0.0), at(mid, 0.0, 0.0), at(k, 0.0, 0.0)],
        ),
        Beside::Arc => (
            vec![
                first,
                Profile::Arc {
                    center: at(mid, 0.5 * k, 0.0),
                    axis: turn([0.0, 0.0, 1.0]),
                    reference: turn([0.0, -1.0, 0.0]),
                    radius: 0.5 * k,
                    start: 0.0,
                    end: 1.0,
                },
            ],
            vec![
                at(0.0, 0.0, 0.0),
                at(mid, 0.0, 0.0),
                at(mid + 0.5 * k * sin, 0.5 * k * (1.0 - cos), 0.0),
            ],
        ),
        Beside::Knot => {
            let u = 4.0 * mid / k;
            let points = [
                [0.0, 0.0],
                [0.2, 0.03],
                [0.5, 0.06],
                [0.8, 0.02],
                [1.0, 0.0],
            ]
            .map(|[x, y]| {
                let [x, y, z] = at(x * k, y * k, 0.0);
                [x, y, z, 1.0]
            })
            .to_vec();
            (
                vec![Profile::Nurbs {
                    degree: 3,
                    points,
                    knots: vec![0.0, 0.0, 0.0, 0.0, u, 4.0, 4.0, 4.0, 4.0],
                }],
                vec![at(0.0, 0.0, 0.0), at(k, 0.0, 0.0)],
            )
        }
    };
    let wall = extrude(
        &chain,
        turn([0.0, 0.0, 1.0]),
        0.4 * k,
        0.0,
        DraftCorner::Round,
        false,
    )?;
    let rec = wall.to_record()?.0;
    let links = joints
        .windows(2)
        .map(|w| edge_between(&rec, w[0], w[1]))
        .collect();
    let cage = TSpline::flat_cage([k, 0.4 * k], [4, 3], 3).unwrap();
    let points: Vec<solidcore_record::Vec3> = cage
        .points()
        .iter()
        .map(|p| {
            let [x, y, z] = at(p.x, 0.0, p.y - 0.5 * k);
            solidcore_record::Vec3::new(x, y, z)
        })
        .collect();
    let ctrl = solidcore_nurbs::tspline::weighted_points(&points, &cage.weights()).unwrap();
    let cage = TSpline::from_charts(cage.degree(), &cage.chart_defs(), cage.joins(), ctrl).unwrap();
    let tie = Tie {
        side: Side::T1,
        order,
        target: &rec,
        chain: links,
        pins: Vec::new(),
    };
    Ok((attached_sheet(&cage, &[tie])?, rec.tolerance))
}

/// A wall `k` long on one edge of two cubics that meet tangent at `(k / 3, 0)`, each on a unit of
/// the edge's parameter, the second leaving the joint `ratio` times as fast as the first reaches it;
/// and a flat cage of `spans` spans attached under it at `order`: as made, and with its joints where the speed
/// is continuous. The two are one edge, or, `cut`, an edge each.
fn attached_to_two_cubics(
    (k, ratio, cut): (f64, f64, bool),
    spans: usize,
    order: usize,
) -> Result<[AttachedSheet; 2]> {
    let h = 0.1;
    let joint = 1.0 / 3.0;
    let points = [
        [0.0, 0.1],
        [0.1, 0.02],
        [joint - h, 0.0],
        [joint, 0.0],
        [joint + ratio * h, 0.0],
        [0.8, 0.05],
        [1.0, 0.15],
    ]
    .map(|[x, y]| [x * k, y * k, 0.0, 1.0])
    .to_vec();
    let (a, b) = ([0.0, 0.1 * k, 0.0], [k, 0.15 * k, 0.0]);
    let cubic = |points: &[[f64; 4]], knots: &[f64]| Profile::Nurbs {
        degree: 3,
        points: points.to_vec(),
        knots: knots.to_vec(),
    };
    let profile = if cut {
        let one = [0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0];
        vec![cubic(&points[..4], &one), cubic(&points[3..], &one)]
    } else {
        let two = [0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 2.0, 2.0, 2.0, 2.0];
        vec![cubic(&points, &two)]
    };
    let wall = extrude(
        &profile,
        [0.0, 0.0, 1.0],
        0.4 * k,
        0.0,
        DraftCorner::Round,
        false,
    )?;
    let rec = wall.to_record()?.0;
    let cage = TSpline::flat_cage([k, 0.4 * k], [spans, 3], 3).unwrap();
    let points: Vec<solidcore_record::Vec3> = cage
        .points()
        .iter()
        .map(|p| solidcore_record::Vec3::new(p.x, 0.05 * k, p.y - 0.5 * k))
        .collect();
    let cage = TSpline::new(cage.mesh().clone(), cage.degree(), &points, &cage.weights()).unwrap();
    let tie = Tie {
        side: Side::T1,
        order,
        target: &rec,
        chain: if cut {
            let o = [joint * k, 0.0, 0.0];
            vec![edge_between(&rec, a, o), edge_between(&rec, o, b)]
        } else {
            vec![edge_between(&rec, a, b)]
        },
        pins: Vec::new(),
    };
    Ok([
        attached_sheet(&cage, std::slice::from_ref(&tie))?,
        leaning_sheet(&cage, &[(0, Tied::Edges(tie))]),
    ])
}

/// The largest angle (radians) between the normals of two faces where one ends along the side and
/// the other starts, at 17 parameters across each, by the kernel's derivatives.
fn strips_normal_jump(faces: &[SheetFace]) -> f64 {
    let mut worst = 0.0f64;
    for (a, b) in faces.iter().flat_map(|a| faces.iter().map(move |b| (a, b))) {
        if a.rect[0][1] != b.rect[0][0] || a.rect[1] != b.rect[1] {
            continue;
        }
        let (u, [lo, hi]) = (a.rect[0][1], a.rect[1]);
        let (a, b) = (face_net(a), face_net(b));
        for j in 0..=16 {
            let v = lo + (hi - lo) * f64::from(j) / 16.0;
            let across = if j == 16 { Span::Right } else { Span::Left };
            let normal = |net: &Net, along| {
                let d = net.derivs(u, v, along, across, false, 1, 1).unwrap();
                d[1][0].cross(d[0][1])
            };
            let (l, r) = (normal(&a, Span::Right), normal(&b, Span::Left));
            worst = worst.max(normals_apart(l, r));
        }
    }
    worst
}

/// Two cubics whose speeds jump at their tangent joint, 1 to 3 as a loft through two curves of
/// unequal length gives it, as one edge or as two that meet there: the sheet's normal is continuous
/// there at every depth of the strip, inside a face or between two, where the joint lies where the speed is continuous, at `spans / (1 + ratio)` of the side, at
/// every size of the part: between two lines, on one, and a hundredth of a span beside one. With the
/// joint at the edge's middle parameter the normal jumped by up to 0.33 degrees inside the strip,
/// and between the strips of two edges with their vertex placed by arc length. A sheet as made may keep a
/// crease of up to 0.3 degrees.
///
/// The bound: a derivative on a span `h` of a coordinate up to `k` is known to `γ_n p k / h`, with
/// `h` the thinnest span there, over its own size, about `k / spans`; two of them make a normal, and
/// two normals the jump.
#[test]
fn two_tangent_cubics_leave_no_crease_at_their_joint() {
    crate::test_corpus::rig_fixes();
    let cases = [(3.0, 5, 0.25), (3.0, 4, 1.0), (4.0 / 1.01 - 1.0, 4, 0.01)];
    for ((ratio, spans, thinnest), cut) in cases.into_iter().flat_map(|c| [(c, false), (c, true)]) {
        for order in 0..=2 {
            for k in [0.1, 1.0, 10.0] {
                let edges = if cut { "two edges" } else { "one edge" };
                let name = format!("{edges}, {ratio} as fast, {spans} spans, G{order}, size {k}");
                let [made, sheet] = attached_to_two_cubics((k, ratio, cut), spans, order).unwrap();
                let jump = strips_normal_jump(&made.faces);
                let jump = made
                    .faces
                    .iter()
                    .map(joint_normal_jump)
                    .fold(jump, f64::max);
                assert!(jump <= 5e-3, "{name}: a crease of {jump} as made");
                let want = spans as f64 / (1.0 + ratio);
                let bound = 4.0 * gamma(64) * (3 * spans) as f64 / thinnest;
                let jump = strips_normal_jump(&sheet.faces);
                assert!(
                    jump <= bound,
                    "{name}: a crease of {jump} between strips, over {bound}"
                );
                let mut found = false;
                for f in &sheet.faces {
                    let net = face_net(f);
                    let (u, p) = (net.u_knots(), net.p());
                    found |= cut && (f.rect[0][1] - want).abs() < 1e-12;
                    found |= u
                        .windows(p)
                        .any(|w| w[0] == w[p - 1] && (w[0] - want).abs() < 1e-12);
                    let jump = joint_normal_jump(f);
                    assert!(jump <= bound, "{name}: a crease of {jump}, over {bound}");
                }
                assert!(found, "{name}: no joint at {want}");
            }
        }
    }
}

/// A sheet in the plane of a plate `0.2 k` thick, `spans` by 3 cells, attached at `order` to the two
/// cubic edges of the plate that start at the first of `points`, meet tangent at the fourth and end at the
/// last (each point times `k`); and at how many of its points the sheet lies turned over.
fn turned_over_beside_a_plate(
    points: &[[f64; 2]; 7],
    k: f64,
    spans: usize,
    order: usize,
) -> (AttachedSheet, usize) {
    let at = |[x, y]: [f64; 2]| [x * k, y * k, 0.0];
    let cubic = |points: &[[f64; 2]]| Profile::Nurbs {
        degree: 3,
        points: points
            .iter()
            .map(|&p| at(p))
            .map(|[x, y, z]| [x, y, z, 1.0])
            .collect(),
        knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
    };
    let (a, b) = (points[0], points[6]);
    let line = |a, b| Profile::Line {
        start: at(a),
        end: at(b),
    };
    let profile = [
        cubic(&points[..4]),
        cubic(&points[3..]),
        line(b, [b[0], 1.0]),
        line([b[0], 1.0], [a[0], 1.0]),
        line([a[0], 1.0], a),
    ];
    let plate = extrude(
        &profile,
        [0.0, 0.0, 1.0],
        0.2 * k,
        0.0,
        DraftCorner::Round,
        true,
    )
    .unwrap();
    let rec = plate.to_record().unwrap().0;
    let face = face_where(&rec, |p| p[2].abs() < 1e-9 * k);
    let chain = vec![
        edge_between(&rec, at(a), at(points[3])),
        edge_between(&rec, at(points[3]), at(b)),
    ];
    let cage = TSpline::flat_cage([k, 0.4 * k], [spans, 3], 3).unwrap();
    let placed: Vec<solidcore_record::Vec3> = cage
        .points()
        .iter()
        .map(|p| solidcore_record::Vec3::new(p.x, p.y - 0.5 * k, 0.0))
        .collect();
    let cage = TSpline::new(cage.mesh().clone(), cage.degree(), &placed, &cage.weights()).unwrap();
    let tie = Tie {
        side: Side::T1,
        order,
        target: &rec,
        pins: chain.iter().map(|&(e, _)| (e, face)).collect(),
        chain,
    };
    let sheet = attached_sheet(&cage, &[tie]).unwrap();
    let mut over = 0;
    for f in &sheet.faces {
        let [[u0, u1], [v0, v1]] = f.rect;
        for i in 0..200 {
            // closer together towards the face's ends, where an edge may start slowly
            let s = 0.5 - 0.5 * det::cos(PI * (f64::from(i) + 0.5) / 200.0);
            for j in 1..20 {
                let t = f64::from(j) / 20.0;
                let (_, su, sv) = f
                    .surface
                    .derivs([u0 + (u1 - u0) * s, v0 + (v1 - v0) * t])
                    .unwrap();
                let z = Vec3::from(su).cross(Vec3::from(sv)).z;
                over += usize::from(z.is_nan() || z <= 0.0);
            }
        }
    }
    (sheet, over)
}

/// A flat sheet attached to a plate's edge, a line running on into an arc that turns towards the sheet or
/// away, in the plate's plane: the sheet's own side beside the arc runs straight on from the edge's end,
/// as its cage's does. Its side is the first column's curve, whose control points lie on the cage's own
/// line `x = X` but for the first, the edge's end, and the second and third, which the targets set: with
/// the cage standing at `X`, the edge's end, they lie on it too. Left square to the edge the side swung
/// in by a tenth of the first row's length and back.
#[test]
fn a_sheets_own_side_runs_straight_on_from_an_arcs_end() {
    crate::test_corpus::rig_fixes();
    let (len, radius) = (50.0, 15.0);
    for degrees in [35.0f64, -35.0, 55.0] {
        for order in [1, 2] {
            for k in [0.1, 1.0, 100.0] {
                let turn = degrees.to_radians();
                let (sin, cos) = det::sin_cos(turn.abs());
                let away = -degrees.signum();
                let end = [len + radius * sin, away * radius * (1.0 - cos)];
                let at = |x: f64, y: f64| [x * k, y * k, 0.0];
                let line = |a: [f64; 2], b: [f64; 2]| Profile::Line {
                    start: at(a[0], a[1]),
                    end: at(b[0], b[1]),
                };
                let arc = Profile::Arc {
                    center: at(len, away * radius),
                    axis: [0.0, 0.0, away],
                    reference: [0.0, -away, 0.0],
                    radius: radius * k,
                    start: 0.0,
                    end: turn.abs(),
                };
                let profile = [
                    line([0.0, 0.0], [len, 0.0]),
                    arc,
                    line(end, [end[0], 60.0]),
                    line([end[0], 60.0], [0.0, 60.0]),
                    line([0.0, 60.0], [0.0, 0.0]),
                ];
                let plate = extrude(
                    &profile,
                    [0.0, 0.0, 1.0],
                    5.0 * k,
                    0.0,
                    DraftCorner::Round,
                    true,
                )
                .unwrap();
                let rec = plate.to_record().unwrap().0;
                let face = face_where(&rec, |p| p[2].abs() < 1e-9 * k);
                let chain = vec![
                    edge_between(&rec, at(0.0, 0.0), at(len, 0.0)),
                    edge_between(&rec, at(len, 0.0), at(end[0], end[1])),
                ];
                let flat = TSpline::flat_cage([end[0] * k, 60.0 * k], [5, 4], 3).unwrap();
                let points: Vec<solidcore_record::Vec3> = flat
                    .points()
                    .iter()
                    .map(|p| solidcore_record::Vec3::new(p.x, p.y - 70.0 * k, 0.0))
                    .collect();
                let cage =
                    TSpline::new(flat.mesh().clone(), flat.degree(), &points, &flat.weights())
                        .unwrap();
                let tie = Tie {
                    side: Side::T1,
                    order,
                    target: &rec,
                    pins: chain.iter().map(|&(e, _)| (e, face)).collect(),
                    chain,
                };
                let sheet = attached_sheet(&cage, &[tie]).unwrap();
                let mut stray = 0.0f64;
                for f in sheet.faces.iter().filter(|f| f.rect[0][1] >= 5.0) {
                    let [v0, v1] = f.rect[1];
                    for j in 0..=20 {
                        let v = v0 + (v1 - v0) * f64::from(j) / 20.0;
                        let (p, _, _) = f.surface.derivs([5.0, v]).unwrap();
                        stray = stray.max((p.x / k - end[0]).abs());
                    }
                }
                assert!(
                    stray < 1e-6,
                    "{degrees} deg, G{order}, size {k}: the side strays by {stray} of 60"
                );
            }
        }
    }
}

/// A plate's side in two edges that meet tangent, their handles uneven: short beside long at the joint,
/// so the edge's speed along the side changes many times over within a cell or two. A sheet in the
/// plate's plane attached to them lies one way up everywhere, on a straight side, a hollow one and one
/// that swings from side to side, at 3 to 5 spans, and its scaled copies too; it is one body that
/// passes the check. With the sheet's first row read at the grid's lines alone the row was a few times
/// too long between them, and every one of these sheets was turned over behind the edge.
#[test]
fn a_sheet_beside_a_flat_face_does_not_fold_where_the_edges_speed_changes() {
    crate::test_corpus::rig_fixes();
    let straight = [0.0, 0.1, 0.1, 0.4, 0.45, 0.9, 1.0].map(|x| [x, 0.0]);
    let hollow = [
        [0.0, 0.05],
        [0.1, 0.025],
        [0.38, 0.0],
        [0.4, 0.0],
        [0.7, 0.0],
        [0.75, 0.025],
        [1.0, 0.05],
    ];
    let swinging = [
        [0.0, -0.05],
        [0.25, -0.025],
        [0.2, 0.0],
        [0.5, 0.0],
        [0.55, 0.0],
        [0.9, 0.025],
        [1.0, 0.05],
    ];
    for (shape, points) in [
        ("straight", straight),
        ("hollow", hollow),
        ("swinging", swinging),
    ] {
        for order in [1, 2] {
            for (k, spans) in [(1.0, 3), (1.0, 4), (1.0, 5), (0.1, 4), (1000.0, 4)] {
                let name = format!("{shape}, G{order}, {spans} spans, size {k}");
                let (sheet, over) = turned_over_beside_a_plate(&points, k, spans, order);
                assert_eq!(over, 0, "{name}: points turned over");
                let seam = &sheet.seams[0];
                assert!(seam.gap < 1e-9 * k.max(1.0), "{name}: gap {}", seam.gap);
                assert!(seam.angle < 1e-6, "{name}: angle {}", seam.angle);
                let rec = crate::tspline_sheet::sheet_record(&sheet.faces, 1e-6).unwrap();
                let body = Body::from_record(&rec, false).unwrap().0;
                let check = body.check(crate::check::CheckLevel::All).unwrap();
                assert!(check.is_valid(), "{name}: {check}");
            }
        }
    }
}

/// A plate's straight side that runs on into a small arc of 45 degrees towards the sheet, its radius 1 or
/// 2% of the side: a sheet in the plate's plane attached to both lies one way up everywhere, at 3 to 8
/// spans, and its scaled copies too, and it is one body that passes the check. Its first rows are longer
/// than the arc's radius where nothing keeps them short of it: they crossed there, and the
/// sheet was turned over.
#[test]
fn a_sheet_beside_a_small_arc_that_turns_towards_it_does_not_fold() {
    crate::test_corpus::rig_fixes();
    for r in [0.01, 0.02] {
        // the arc as one cubic: its handles are 4/3 tan(turn / 4) of the radius
        let (s, c) = det::sin_cos(PI / 4.0);
        let (q, p) = det::sin_cos(PI / 16.0);
        let h = 4.0 / 3.0 * q / p * r;
        let joint = 1.0 - r * s;
        let end = [1.0, r * (c - 1.0)];
        let points = [
            [0.0, 0.0],
            [joint / 3.0, 0.0],
            [joint / 1.5, 0.0],
            [joint, 0.0],
            [joint + h, 0.0],
            [end[0] - h * c, end[1] + h * s],
            end,
        ];
        for order in [1, 2] {
            for (k, spans) in [(1.0, 3), (1.0, 5), (1.0, 8), (0.1, 4), (1000.0, 4)] {
                let name = format!("radius {r}, G{order}, {spans} spans, size {k}");
                let (sheet, over) = turned_over_beside_a_plate(&points, k, spans, order);
                assert_eq!(over, 0, "{name}: points turned over");
                let seam = &sheet.seams[0];
                assert!(seam.gap < 1e-9 * k.max(1.0), "{name}: gap {}", seam.gap);
                assert!(seam.angle < 1e-6, "{name}: angle {}", seam.angle);
                let rec = crate::tspline_sheet::sheet_record(&sheet.faces, 1e-6).unwrap();
                let body = Body::from_record(&rec, false).unwrap().0;
                let check = body.check(crate::check::CheckLevel::All).unwrap();
                assert!(check.is_valid(), "{name}: {check}");
            }
        }
    }
}

/// A flat cage of `spans` cells, each of its points put where `place` says, attached to the plate's edges
/// from each of `chain` to the next at `orders` along its side `side`, in the plate's top plane `z = 0`. The
/// sheet is attached again to the cage that is saved, as the app does.
fn attached_twice(
    profile: &[Profile],
    chain: &[[f64; 2]],
    (size, spans): ([f64; 2], [usize; 2]),
    place: &dyn Fn(f64, f64) -> [f64; 3],
    side: Side,
    orders: &[usize],
) -> AttachedSheet {
    let depth = 0.1 * size[0];
    let plate = extrude(
        profile,
        [0.0, 0.0, -1.0],
        depth,
        0.0,
        DraftCorner::Round,
        true,
    )
    .unwrap();
    let rec = plate.to_record().unwrap().0;
    let face = face_where(&rec, |p| p[2].abs() < 1e-9 * size[0]);
    let links: Vec<(usize, bool)> = chain
        .windows(2)
        .map(|w| edge_between(&rec, [w[0][0], w[0][1], 0.0], [w[1][0], w[1][1], 0.0]))
        .collect();
    let flat = TSpline::flat_cage(size, spans, 3).unwrap();
    let points: Vec<solidcore_record::Vec3> = flat
        .points()
        .iter()
        .map(|p| {
            let [x, y, z] = place(p.x, p.y);
            solidcore_record::Vec3::new(x, y, z)
        })
        .collect();
    let cage = TSpline::new(flat.mesh().clone(), flat.degree(), &points, &flat.weights()).unwrap();
    let order = *orders.iter().max().unwrap();
    let own: Vec<(usize, usize)> = (orders.iter().copied().enumerate())
        .filter(|&(_, o)| o != order)
        .collect();
    let ties = [(
        0,
        Tied::Edges(Tie {
            side,
            order,
            target: &rec,
            pins: links.iter().map(|&(e, _)| (e, face)).collect(),
            chain: links,
        }),
    )];
    let attached = |cage: &TSpline| {
        let (ruled, _) = cage.attach_rule_report(&[(0, side, order)]).unwrap();
        attached_sheet_banded(
            &ruled,
            &ties,
            &[],
            std::slice::from_ref(&own),
            &[Band::Spread],
        )
        .unwrap()
    };
    attached(&attached(&cage).cage)
}

/// A sheet in a plate's plane beside a line that runs on into an arc covers its outline and nothing else, and
/// its wall holds that area times the thickness. The outline: the edge, two straight sides and the far side,
/// `x` from 0 to the arc's end. An arc of the radius `r` that turns by `a` leaves the line's height by
/// `r² (sin a - a / 2 - sin 2a / 4)` in area, and a line that runs on from it adds a trapezium. The area is
/// held to a thousandth: the sheet's own side may still swing out by less than that in all where the edge
/// ends at Tangent. Four things ran such a sheet out of it:
/// - The line at one order and the arc at the other. The lean read the one order's row up to the joint and
///   the other's at it, and the sheet of 3 400 ran out to three million.
/// - An arc that turns towards the sheet down to the cage's own first row. The lean followed what was left
///   of that row, and the strip was laid back over itself.
/// - An edge that ends steeper than 60 degrees. The end's row was held to a lean of 2 for 1, so the sheet's
///   side left beside its outline.
/// - The same at Tangent, after an arc at Curvature on a grid that is coarse beside it. The leaning rows ran
///   the sheet 1.6 outside its outline; square ones cover it.
#[test]
fn a_flat_sheet_beside_a_line_and_an_arc_covers_its_outline() {
    crate::test_corpus::rig_fixes();
    // the line, the radius, the turn (positive towards the sheet), the depth, the line after the arc; the
    // cells, the orders of the line, the arc and the line after it
    let sheets: [([f64; 5], [usize; 2], [usize; 3]); 16] = [
        ([60.0, 12.0, 40.0, 50.0, 0.0], [6, 4], [1, 2, 2]),
        ([60.0, 12.0, 40.0, 50.0, 0.0], [6, 4], [2, 1, 1]),
        ([60.0, 12.0, -40.0, 50.0, 0.0], [6, 4], [1, 2, 2]),
        ([60.0, 12.0, -40.0, 50.0, 0.0], [6, 4], [2, 1, 1]),
        ([3000.0, 2000.0, 25.0, 4000.0, 0.0], [5, 5], [1, 2, 2]),
        ([3.0, 2.0, -25.0, 4.0, 0.0], [5, 5], [2, 1, 1]),
        ([34.0, 50.0, 45.0, 55.0, 0.0], [4, 4], [1, 1, 1]),
        ([3.4, 5.0, 45.0, 5.5, 0.0], [4, 4], [1, 1, 1]),
        ([60.0, 12.0, -75.0, 50.0, 0.0], [6, 4], [1, 1, 1]),
        ([60.0, 12.0, -75.0, 50.0, 0.0], [6, 4], [2, 2, 2]),
        ([60.0, 12.0, -72.0, 50.0, 25.0], [6, 4], [1, 1, 1]),
        ([60.0, 12.0, -72.0, 50.0, 25.0], [6, 4], [2, 2, 2]),
        ([44.738, 39.026, -78.0, 49.285, 11.343], [4, 6], [2, 2, 1]),
        ([7.033, 3.532, -64.0, 5.062, 3.02], [5, 6], [2, 2, 2]),
        ([7.874, 1.961, -63.0, 7.5, 0.0], [5, 6], [1, 1, 1]),
        (
            [574.548, 500.887, -75.0, 1188.59, 293.132],
            [5, 6],
            [2, 2, 1],
        ),
    ];
    for ([len, r, degrees, depth, last], spans, orders) in sheets {
        let name = format!("line {len}, radius {r}, {degrees} degrees, {last}, {orders:?}");
        let a = f64::to_radians(degrees.abs());
        let (sin, cos) = det::sin_cos(a);
        let away = -degrees.signum();
        let joint = [len, 0.0];
        let end = [len + r * sin, away * r * (1.0 - cos)];
        let line = |a: [f64; 2], b: [f64; 2]| Profile::Line {
            start: [a[0], a[1], 0.0],
            end: [b[0], b[1], 0.0],
        };
        let far = 2.0 * r + len + last;
        let z = [end[0] + last * cos, end[1] + away * last * sin];
        let mut profile = vec![
            line([0.0, 0.0], joint),
            Profile::Arc {
                center: [len, away * r, 0.0],
                axis: [0.0, 0.0, away],
                reference: [0.0, -away, 0.0],
                radius: r,
                start: 0.0,
                end: a,
            },
        ];
        let mut points = vec![[0.0, 0.0], joint, end];
        let mut each = orders[..2].to_vec();
        if last > 0.0 {
            profile.push(line(end, z));
            points.push(z);
            each.push(orders[2]);
        }
        profile.extend([
            line(z, [z[0], far]),
            line([z[0], far], [0.0, far]),
            line([0.0, far], [0.0, 0.0]),
        ]);
        let sheet = attached_twice(
            &profile,
            &points,
            ([z[0], depth], spans),
            &|x, y| [x, y - depth, 0.0],
            Side::T1,
            &each,
        );
        let left = r * r * (sin - 0.5 * a - 0.5 * sin * cos);
        let beyond = 0.5 * (end[1] + z[1]) * (z[0] - end[0]);
        let want = z[0] * depth + away * left + beyond;
        let rec = crate::tspline_sheet::sheet_record(&sheet.faces, 1e-6).unwrap();
        let body = Body::from_record(&rec, false).unwrap().0;
        let check = body.check(crate::check::CheckLevel::All).unwrap();
        assert!(check.is_valid(), "{name}: {check}");
        let area = body.area(1e-9).unwrap();
        assert!((area - want).abs() < 1e-3 * want, "{name}: {area}, {want}");
        let wall = 0.01 * len;
        crate::offset::thicken(&body, wall, false).unwrap();
        let volume = body.volume(1e-9).unwrap();
        assert!(
            (volume - area * wall).abs() < 1e-6 * area * wall,
            "{name}: {volume}, {}",
            area * wall
        );
    }
}

/// A slanted sheet at Curvature beside a line, an arc of about 80 degrees and a line takes a wall of 0.5. Its
/// cage's rows run along the edge towards the arc's end, where the lean is limited. The limit set in at a
/// kink, the lean's spline followed it in very small cells, and the wall folded there at 0.31.
#[test]
fn a_slanted_sheet_beside_a_long_arc_thickens() {
    crate::test_corpus::rig_fixes();
    let (len, r, a) = (58.26, 23.707, f64::to_radians(80.2));
    let (sin, cos) = det::sin_cos(a);
    let joint = [len, 0.0];
    let end = [len + r * sin, r * (1.0 - cos)];
    let last = [end[0] + 18.2 * cos, end[1] + 18.2 * sin];
    let line = |a: [f64; 2], b: [f64; 2]| Profile::Line {
        start: [a[0], a[1], 0.0],
        end: [b[0], b[1], 0.0],
    };
    let far = last[1] + 30.0;
    let profile = [
        line([0.0, 0.0], joint),
        Profile::Arc {
            center: [len, r, 0.0],
            axis: [0.0, 0.0, 1.0],
            reference: [0.0, -1.0, 0.0],
            radius: r,
            start: 0.0,
            end: a,
        },
        line(end, last),
        line(last, [last[0], far]),
        line([last[0], far], [0.0, far]),
        line([0.0, far], [0.0, 0.0]),
    ];
    // along the chord of the edge, and away from the plate at 30 degrees to its plane
    let ((s, c), (up, out)) = (det::sin_cos(0.41165), det::sin_cos(PI / 6.0));
    let sheet = attached_twice(
        &profile,
        &[[0.0, 0.0], joint, end, last],
        ([92.8, 67.5], [6, 6]),
        &|x, y| [x * c + y * out * s, x * s - y * out * c, -y * up],
        Side::T0,
        &[2, 2, 2],
    );
    let rec = crate::tspline_sheet::sheet_record(&sheet.faces, 1e-6).unwrap();
    let body = Body::from_record(&rec, false).unwrap().0;
    crate::offset::thicken(&body, 0.5, false).unwrap();
    let check = body.check(crate::check::CheckLevel::All).unwrap();
    assert!(check.is_valid(), "{check}");
}

/// A sheet attached to a straight wall along x of the size `k`, its next side along a curve at Touch, their
/// corner at the start or the end (`at_end`) of the wall's edge. The edge's control points lie at `places`
/// from the corner, each with the wall's width there, on `knots` from the corner.
fn beside_a_widening_wall(
    k: f64,
    order: usize,
    at_end: bool,
    places: &[[f64; 2]],
    knots: &[f64],
) -> AttachedSheet {
    let x = |t: f64| k * if at_end { 1.0 - t } else { t };
    let at = |t: f64, z: f64| CPoint::from_point(Vec3::new(x(t), 0.0, z * k));
    let degree = knots.len() - places.len() - 1;
    let mut net: Vec<Vec<CPoint>> = places
        .iter()
        .map(|&[t, width]| vec![at(t, 0.0), at(t, width)])
        .collect();
    let mut along = knots.to_vec();
    if at_end {
        net.reverse();
        along = along.iter().rev().map(|u| 1.0 - u).collect();
    }
    let across = vec![0.0, 0.0, 1.0, 1.0];
    let wall = net_body(&Net::new(net, degree, 1, along, across).unwrap());
    let rec = wall.to_record().unwrap().0;
    // the sheet hangs below the wall and leans out of its plane
    let cage = TSpline::flat_cage([k, 0.4 * k], [4, 3], 3).unwrap();
    let placed: Vec<solidcore_record::Vec3> = cage
        .points()
        .iter()
        .map(|p| solidcore_record::Vec3::new(p.x, 0.8 * (0.4 * k - p.y), p.y - 0.4 * k))
        .collect();
    let cage = TSpline::new(cage.mesh().clone(), cage.degree(), &placed, &cage.weights()).unwrap();
    let bezier = [[0.0, 0.0], [0.0, -0.15], [0.2, -0.25], [0.32, -0.4]];
    let curve = Curve::Spline {
        knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
        points: bezier
            .iter()
            .map(|p| [x(0.0), p[0] * k, p[1] * k])
            .collect(),
    };
    let ties = [
        (
            0,
            Tied::Edges(Tie {
                side: Side::T1,
                order,
                target: &rec,
                chain: vec![edge_between(&rec, [0.0; 3], [k, 0.0, 0.0])],
                pins: Vec::new(),
            }),
        ),
        (
            0,
            Tied::Curves(CurveTie {
                side: if at_end { Side::S1 } else { Side::S0 },
                order: 0,
                curves: vec![vec![(curve, [0.0, 1.0])]],
                tolerance: 1e-6 * k.max(1.0),
            }),
        ),
    ];
    leaning_sheet(&cage, &ties)
}

/// The sheet with its rows leaning, whatever is wrong with the plain one.
fn leaning_sheet(cage: &TSpline, ties: &[(usize, Tied<'_>)]) -> AttachedSheet {
    let made = attached_with(cage, ties, &[], &[], &[], Told::Attach, Way::Leaning);
    made.unwrap().sheet
}

/// The length the sheet leaves the edge with, at parts of the way from the corner to the first line.
fn row_beside_the_corner(sheet: &AttachedSheet, at_end: bool, cells: f64) -> Vec<f64> {
    let top = sheet.faces.iter().map(|f| f.rect[1][1]).fold(0.0, f64::max);
    let side = |f: &&SheetFace| {
        f.rect[1][1] == top && f.rect[0][usize::from(at_end)] == if at_end { cells } else { 0.0 }
    };
    let f = sheet.faces.iter().find(side).unwrap();
    let net = face_net(f);
    let [u0, u1] = f.rect[0];
    assert_eq!(u1 - u0, 1.0, "the corner face is one cell");
    (0..=20)
        .map(|i| {
            let t = f64::from(i) / 20.0;
            let u = if at_end { u1 - t } else { u0 + t };
            let span = if u == u1 { Span::Right } else { Span::Left };
            let d = net.derivs(u, top, span, Span::Right, false, 1, 1).unwrap();
            d[0][1].length()
        })
        .collect()
}

/// A sheet attached to a straight wall that widens along the edge, from 0.1 or 0.4 to 1, its next side along a
/// curve at Touch: beside that corner the wall's own cross parameter runs three times as fast at the
/// corner face's far end as at the corner. The row the sheet leaves with runs from its length at the corner
/// to its length at the first line and is never longer than both by more than a twentieth, or a tenth where the two ways to run it are blended, whichever end
/// of the side the corner is at, and the sheet is one body that passes the check (its net does not double
/// back on itself). So it is where the edge has a joint inside the corner face. A scaled copy has the same
/// rows, scaled.
#[test]
fn a_row_beside_a_corner_keeps_its_length_where_the_neighbour_widens() {
    crate::test_corpus::rig_fixes();
    let build = |k: f64, order: usize, at_end: bool, narrow: f64, joint: bool| {
        // the corner lies at the narrow end
        let width = |t: f64| [t, narrow + (1.0 - narrow) * t];
        // with a joint, a cubic in the edge's direction whose second derivative jumps at 0.1
        if joint {
            let places = [0.0, 0.025, 0.2 / 3.0, 0.4, 0.7, 1.0].map(width);
            let knots = [0.0, 0.0, 0.0, 0.0, 0.1, 0.1, 1.0, 1.0, 1.0, 1.0];
            beside_a_widening_wall(k, order, at_end, &places, &knots)
        } else {
            let places = [0.0, 1.0].map(width);
            beside_a_widening_wall(k, order, at_end, &places, &[0.0, 0.0, 1.0, 1.0])
        }
    };
    let cases = [1, 2].into_iter().flat_map(|order| {
        [false, true].into_iter().flat_map(move |at_end| {
            [(0.1, false), (0.4, false), (0.1, true), (0.4, true)]
                .map(|(narrow, joint)| (order, at_end, narrow, joint))
        })
    });
    for (order, at_end, narrow, joint) in cases {
        // the wall from 0.4 is where the two ways to run the row are blended, up to twice as far off
        let over = if narrow < 0.2 { 1.05 } else { 1.1 };
        let mut first: Option<Vec<f64>> = None;
        for k in [1.0, 0.1, 1000.0] {
            let name = format!(
                "G{order}, corner at the end {at_end}, from {narrow}, joint {joint}, size {k}"
            );
            let sheet = build(k, order, at_end, narrow, joint);
            let seam = &sheet.seams[0];
            assert!(seam.gap < 1e-9 * k.max(1.0), "{name}: gap {}", seam.gap);
            assert!(seam.angle < 1e-6, "{name}: angle {}", seam.angle);
            let rows: Vec<f64> = row_beside_the_corner(&sheet, at_end, 4.0)
                .iter()
                .map(|l| l / k)
                .collect();
            let most = rows[0].max(rows[20]);
            for (i, l) in rows.iter().enumerate() {
                assert!(*l <= over * most, "{name}: {l} at {i}, over {most}");
            }
            if let Some(same) = &first {
                for (a, b) in rows.iter().zip(same) {
                    assert!((a - b).abs() <= 1e-9, "{name}: {a}, not {b}");
                }
            }
            first.get_or_insert(rows);
            let rec = crate::tspline_sheet::sheet_record(&sheet.faces, 1e-6 * k.max(1.0)).unwrap();
            let body = Body::from_record(&rec, false).unwrap().0;
            let check = body.check(crate::check::CheckLevel::All).unwrap();
            assert!(check.is_valid(), "{name}: {}", check.text);
        }
    }
}

/// The same sheet beside a wall that narrows from 1 to 0.7 over an edge's first hundredth, which holds a
/// fifth of its length, and runs on slowly past a joint there. The wall's cross parameter changes its slope
/// at that joint many times over. The change stays at the joint: the sheet is made, the row it leaves with
/// is nowhere longer or shorter than at both ends by more than a twentieth, and it is one body that passes the
/// check. So it is for a scaled copy.
#[test]
fn a_corners_row_keeps_its_length_past_a_joint_where_the_edge_slows_down() {
    crate::test_corpus::rig_fixes();
    let places = [
        [0.0, 1.0],
        [0.1, 0.9],
        [0.198, 0.8],
        [0.2, 0.7],
        [0.4, 0.6],
        [0.7, 0.5],
        [1.0, 0.4],
    ];
    let knots = [0.0, 0.0, 0.0, 0.0, 0.01, 0.01, 0.01, 1.0, 1.0, 1.0, 1.0];
    for at_end in [false, true] {
        for k in [1.0, 0.1, 1000.0] {
            let name = format!("corner at the end {at_end}, size {k}");
            let sheet = beside_a_widening_wall(k, 1, at_end, &places, &knots);
            let row = row_beside_the_corner(&sheet, at_end, 4.0);
            let (a, b) = (row[0], row[row.len() - 1]);
            for r in &row {
                assert!(
                    *r <= 1.05 * a.max(b) && *r >= 0.95 * a.min(b),
                    "{name}: {row:?}"
                );
            }
            let rec = crate::tspline_sheet::sheet_record(&sheet.faces, 1e-6).unwrap();
            let body = Body::from_record(&rec, false).unwrap().0;
            let check = body.check(crate::check::CheckLevel::All).unwrap();
            assert!(check.is_valid(), "{name}: {check}");
        }
    }
}

/// Two places that are one point, or lie closer than any span of the grid is meant to be, reach the
/// sheet as one place, at every size of the part and wherever it stands. A chain's vertex between
/// two lines or a line and an arc, and the smooth knot of a spline edge, lie on the middle line of
/// the grid or 1e-9 to 1e-2 mm past it, on parts of 1 to 500 mm: the sheet builds and holds its
/// order, and the parts one offset leaves on the line all have the same faces.
///
/// Spans too thin built, and were refused only when the sheet was thickened ("cannot be extended past
/// its edges", "not proved regular", repeated control points), so one case of each kind and
/// failure is thickened too. How thin a span may be:
/// - **Across the side**, a 64th of a grid span, as far as `chain::SETTLE` puts a place that may lie
///   anywhere on a line.
/// - **Along it**, beside a knot of the edge or a vertex the chain runs on through smoothly, which have
///   one place where the speed is continuous (`chain::joint_places`, `chain::vertex_places`): moved to
///   a line a part `δ` of a span away, the sheet creases by a part of `δ`. So the place is on the line
///   only where the two are one point, and a span left beside it is wider than both limits of that: `chain::ONE_PLACE` of a grid span (every grid span is 1 here),
///   and `chain::ONE_POINT` of the edge. Below the first a second derivative over the span, known to
///   `γ_n / h²`, is no longer known to the seam's own bounds; below the second the body's checks take
///   its control points for one, and it cannot be offset. On these parts, `k / 4` of edge to a span,
///   1e-9 mm beside is the line and 1e-4 mm is not.
#[test]
fn a_place_beside_a_grid_line_is_on_it_at_every_size() {
    crate::test_corpus::rig_fixes();
    let sizes = [
        1.0, 2.0, 3.0, 5.0, 7.0, 10.0, 13.0, 20.0, 50.0, 80.0, 100.0, 300.0, 500.0,
    ];
    let offsets = [0.0, 1e-9, 1e-6, 1e-4, 1e-2];
    let mut wrong = Vec::new();
    for beside in [Beside::Line, Beside::Arc, Beside::Knot] {
        for order in 0..=2 {
            let mut faces = None;
            for (i, k) in sizes.into_iter().enumerate() {
                for off in offsets {
                    let name = format!("{beside:?}, G{order}, {k} mm, {off:e} mm beside");
                    let sheet = match attached_beside((k, off), beside, order, i % 2 == 1) {
                        Ok((sheet, _)) => sheet,
                        Err(e) => {
                            wrong.push(format!("{name}: refused: {e}"));
                            continue;
                        }
                    };
                    let seam = &sheet.seams[0];
                    // lengths to the rounding of the part's coordinates, away from the origin
                    let holds = seam.gap < 1e-9 * k.max(10.0)
                        && (order < 1 || seam.angle < 1e-6)
                        && (order < 2 || seam.curvature * k < 1e-4);
                    let mut spans = Vec::new();
                    for f in &sheet.faces {
                        let net = face_net(f);
                        // the edge over a span along it, on the side's edge of the face
                        let edge = |w: &[f64]| {
                            let at = |u, side| {
                                net.derivs(u, f.rect[1][1], side, Span::Right, false, 0, 0)
                                    .unwrap()[0][0]
                            };
                            (at(w[1], Span::Right) - at(w[0], Span::Left)).length()
                        };
                        for (along, knots) in [(true, net.u_knots()), (false, net.v_knots())] {
                            spans.extend(knots.windows(2).filter_map(|w| {
                                let h = w[1] - w[0];
                                let thin = if along {
                                    // the edge's length to the rounding of the part's coordinates
                                    h <= chain::ONE_PLACE
                                        || edge(w) <= chain::ONE_POINT - 1e-12 * k.max(1e3)
                                } else {
                                    h < chain::SETTLE * (1.0 - 1e-9)
                                };
                                (h > 0.0 && thin).then_some(h)
                            }));
                        }
                    }
                    if !holds || !spans.is_empty() {
                        wrong.push(format!(
                            "{name}: gap {:.1e}, angle {:.1e}, curvature {:.1e}, thin spans {spans:?}",
                            seam.gap, seam.angle, seam.curvature
                        ));
                    }
                    if off * 256.0 < k {
                        let n = sheet.faces.len();
                        if *faces.get_or_insert(n) != n {
                            wrong.push(format!("{name}: {n} faces, not {faces:?}"));
                        }
                    }
                }
            }
        }
    }
    for (k, off, beside) in [
        (1.0, 1e-6, Beside::Line),
        (1.0, 1e-4, Beside::Line),
        (80.0, 1e-4, Beside::Line),
        (10.0, 1e-4, Beside::Arc),
        (1.0, 1e-9, Beside::Knot),
        (80.0, 1e-6, Beside::Knot),
    ] {
        let (sheet, tolerance) = attached_beside((k, off), beside, 2, false).unwrap();
        let rec = crate::tspline_sheet::sheet_record(&sheet.faces, tolerance).unwrap();
        let body = Body::from_record(&rec, false).unwrap().0;
        let made = crate::offset::thicken(&body, 0.01 * k, false)
            .and_then(|()| body.check(crate::check::CheckLevel::All));
        if !made.as_ref().is_ok_and(crate::check::CheckReport::is_valid) {
            wrong.push(format!(
                "{beside:?}, {k} mm, {off:e} mm beside, thickened: {made:?}"
            ));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// A side of a sheet of several charts beside an edge drawn in as many equal pieces as it has spans:
/// every knot of the edge is a line of the grid in exact arithmetic and reaches it a rounding beside
/// it, through the map from the edge's own parameter. At Curvature, where the fades end on the lines
/// one span from the side's ends and its middle, the sheet held both values, more copies of one knot
/// than its degree allows, and could not be stitched. Five spans a chart to ten, over four intervals of
/// the edge's parameter: no two knots of a face lie within rounding of each other, the seam holds, and
/// the sheet passes the body check.
#[test]
fn an_edge_of_as_many_pieces_as_the_side_has_spans_gives_a_valid_sheet() {
    crate::test_corpus::rig_fixes();
    let mut wrong = Vec::new();
    for spans in 5..=10 {
        let (ts, chart, a, b) = bottom_side(5, spans);
        let pieces = 2 * spans;
        for [t0, t1] in [[0.0, 1.0], [0.3, 1.7], [0.0, 7.3], [-0.41, 0.23]] {
            let at = |i: usize| t0 + (t1 - t0) * i as f64 / pieces as f64;
            let mut knots = vec![t0; 3];
            knots.extend((0..=pieces).map(at));
            knots.extend([t1; 3]);
            if let Some(k) = knots.get_mut(pieces + 3) {
                *k = t1;
            }
            // the edge bows out of the polygon by a twentieth of its length
            let points = (0..pieces + 3)
                .map(|i| {
                    let g = knots[i + 1..i + 4].iter().sum::<f64>() / 3.0;
                    let x = (g - t0) / (t1 - t0);
                    let y = a[1] - 0.2 * (b[0] - a[0]) * x * (1.0 - x);
                    [a[0] + (b[0] - a[0]) * x, y, 0.0, 1.0]
                })
                .collect();
            let (s, c) = det::sin_cos(0.3);
            let wall = extrude(
                &[Profile::Nurbs {
                    degree: 3,
                    points,
                    knots,
                }],
                [0.0, -c, -s],
                5.0,
                0.0,
                DraftCorner::Round,
                false,
            )
            .unwrap();
            let rec = wall.to_record().unwrap().0;
            let (e, runs) = edge_between(&rec, a, b);
            for order in [1, 2] {
                let tie = Tie {
                    side: Side::T1,
                    order,
                    target: &rec,
                    chain: vec![(e, runs)],
                    pins: Vec::new(),
                };
                let name = format!("{spans} spans, [{t0}, {t1}], G{order}");
                let out = spread_on(&ts, &[(chart, tie)]).unwrap();
                let seam = &out.seams[0];
                assert!(seam.gap < 1e-9, "{name}: gap {}", seam.gap);
                assert!(seam.angle < 1e-6, "{name}: angle {}", seam.angle);
                for f in &out.faces {
                    let net = face_net(f);
                    for k in [net.u_knots(), net.v_knots()] {
                        wrong.extend(
                            k.windows(2)
                                .filter(|w| w[0] < w[1] && w[1] - w[0] < 1e-9)
                                .map(|w| format!("{name}: knots {} and {}", w[0], w[1])),
                        );
                    }
                }
                let sheet = crate::tspline_sheet::sheet_record(&out.faces, 1e-5).unwrap();
                let body = Body::from_record(&sheet, false).unwrap().0;
                let check = body.check(crate::check::CheckLevel::All).unwrap();
                if !check.is_valid() {
                    wrong.push(format!("{name}: {check}"));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// A sheet whose own points beside an attached side lie over the face it is attached to: the
/// pentagon's side attached to a plate's edge that lies `over` cage rows inside the polygon. The
/// row the order reads (the first inner one at G1, the second at G2) then lies over the plate where
/// `over` passes it: the sheet meets the plate exactly at its order and doubles back on itself, its
/// normal turned over, and the seam tells it at every line of the grid. Where the row lies beyond the
/// edge the seam says nothing, and with half a row of room the sheet lies one way up. (A row beyond the
/// edge by less than the pull can still fold in a spot, 1.2 rows over at G2: the seam does not tell
/// that.) Three sizes, alike.
#[test]
fn a_sheet_that_starts_over_its_neighbour_is_told() {
    crate::test_corpus::rig_fixes();
    for size in [0.1, 1.0, 50.0] {
        let ts = TSpline::polygon_cage(5, [20.0 * size; 2], 6, 3).unwrap();
        let [a, b] = [1, 2].map(|c| ts.eval_in(c, 6.0, 6.0).unwrap());
        // the distance from the side to its first inner row at the side's middle, a sixth of the way to
        // the sheet's; towards a corner the rows close in with the next side's middle, which lies
        // sin 36° sin 72° / cos 36° = 0.69 as far from the side
        let row = -a.y / 6.0;
        for (order, over, back) in [
            (1, 0.0, false),
            (1, 0.5, false),
            (1, 1.5, true),
            (2, 0.5, false),
            (2, 2.5, true),
        ] {
            let y = a.y + over * row;
            let plate = make_box(
                [a.x, y - 10.0 * size, -size],
                [b.x - a.x, 10.0 * size, size],
            )
            .unwrap()
            .to_record()
            .unwrap()
            .0;
            let (e, runs) = edge_between(&plate, [a.x, y, 0.0], [b.x, y, 0.0]);
            let top = face_where(&plate, |p| p[2].abs() < 1e-9 * size);
            let tie = Tie {
                side: Side::T1,
                order,
                target: &plate,
                chain: vec![(e, runs)],
                pins: vec![(e, top)],
            };
            let name = format!("size {size}, G{order}, {over} rows over");
            let out = spread_on(&ts, &[(1, tie)]).unwrap();
            let seam = &out.seams[0];
            assert!(seam.exact && seam.gap < 1e-9 * size, "{name}: {seam:?}");
            let [told, read] = seam.turned_back;
            assert!(read >= 10, "{name}: read at {read} lines");
            assert_eq!(told, if back { read } else { 0 }, "{name}");
            let mut ways = [0usize; 2];
            for f in &out.faces {
                let [[u0, u1], [v0, v1]] = f.rect;
                for i in 1..12 {
                    for j in 1..12 {
                        let [s, t] = [f64::from(i) / 12.0, f64::from(j) / 12.0];
                        let at = [u0 + (u1 - u0) * s, v0 + (v1 - v0) * t];
                        let (_, su, sv) = f.surface.derivs(at).unwrap();
                        let up = Vec3::from(su).cross(Vec3::from(sv)).z > 0.0;
                        ways[usize::from(up)] += 1;
                    }
                }
            }
            assert_eq!(
                ways.contains(&0),
                !back,
                "{name}: {ways:?} of its points each way up"
            );
        }
    }
}

/// The edges of `body` (in the body's edge order, as the check numbers them) whose B-spline curve
/// has a span narrower than 1e-5 in its parameter, or whose interval ends within 1e-5 short of an
/// interior knot (a sliver of curve kept past it): each with its index, degree, interval, every
/// such span with its knots' multiplicities. What the check's curve cusps and repeated control
/// points at 1e-6 are made of.
fn edge_sliver_report(body: &Body) -> Vec<String> {
    use solidcore::curve::curve::CurveKind;
    let found = crate::session::read_body("edge_slivers", body, |_, b| {
        let mut out = Vec::new();
        for (i, e) in solidcore::topology::brep::p1::edges(b, None)?
            .into_iter()
            .enumerate()
        {
            let Some(c) = b.edge(e)?.curve.as_ref() else {
                continue;
            };
            let CurveKind::BSpline(bsp) = c.kind() else {
                continue;
            };
            let Ok(n) = bsp.nurb_ref() else { continue };
            let ivl = solidcore::topology::edge::interval(b, e)?;
            let knots = n.knots();
            // the distinct knots and their multiplicities
            let mut runs: Vec<(f64, usize)> = Vec::new();
            for &t in knots {
                match runs.last_mut() {
                    Some((v, m)) if *v == t => *m += 1,
                    _ => runs.push((t, 1)),
                }
            }
            let mut thin = Vec::new();
            for w in runs.windows(2) {
                let ((a, ma), (z, mz)) = (w[0], w[1]);
                if z - a < 1e-5 {
                    thin.push(format!("[{a}, {z}] (x{ma}, x{mz})"));
                }
            }
            for &(t, m) in &runs {
                let inside = t > ivl.min() && t < ivl.max();
                if inside && (t - ivl.min() < 1e-5 || ivl.max() - t < 1e-5) {
                    thin.push(format!("knot {t} (x{m}) within 1e-5 of the interval's end"));
                }
            }
            if thin.is_empty() {
                continue;
            }
            out.push(format!(
                "edge {i}, degree {}, interval [{}, {}]: {}",
                n.degree(),
                ivl.min(),
                ivl.max(),
                thin.join(", ")
            ));
        }
        Ok(Some(out))
    })
    .unwrap();
    found.unwrap_or_default()
}

/// The edges of `body` (by their index in its edge list) whose interval, or a use's UV trim
/// over its own interval, ends a hair (at most 1e-9 of the curve's interval, not on it) beside
/// an interior knot of its B-spline curve of multiplicity its degree or more: the curve over the
/// interval then has an end span that thin, whose control points coincide (the check's cusp and
/// repeated control points, `SmBSplineCurve` tests #13 to #15).
fn c0_knot_slivers(body: &Body) -> Vec<String> {
    use solidcore::curve::curve::{Curve, CurveKind};
    // each of `ends` a hair beside an interior C0 knot of `c`: (gap, knot, multiplicity)
    let beside = |c: &Curve, ends: [f64; 2]| -> Vec<(f64, f64, usize)> {
        let CurveKind::BSpline(bsp) = c.kind() else {
            return Vec::new();
        };
        let Ok(n) = bsp.nurb_ref() else {
            return Vec::new();
        };
        let (lo, hi) = n.param_bounds();
        let hair = 1e-9 * (hi - lo);
        let mut runs: Vec<(f64, usize)> = Vec::new();
        for &t in n.knots() {
            if t <= lo || t >= hi {
                continue;
            }
            match runs.last_mut() {
                Some((v, m)) if *v == t => *m += 1,
                _ => runs.push((t, 1)),
            }
        }
        let mut out = Vec::new();
        for (t, mult) in runs.into_iter().filter(|&(_, m)| m >= n.degree()) {
            for end in ends {
                let gap = (end - t).abs();
                if gap > 0.0 && gap <= hair {
                    out.push((gap, t, mult));
                }
            }
        }
        out
    };
    crate::session::read_body("c0_knot_slivers", body, |_, b| {
        let mut out = Vec::new();
        for (i, e) in solidcore::topology::brep::p1::edges(b, None)?.into_iter().enumerate() {
            let ivl = solidcore::topology::edge::interval(b, e)?;
            if let Some(c) = solidcore::topology::edge::curve(b, e)? {
                for (gap, t, mult) in beside(c, [ivl.min(), ivl.max()]) {
                    out.push(format!("edge {i}: interval ends {gap:.1e} beside the knot {t} (x{mult})"));
                }
            }
            for (n, eu) in solidcore::topology::edge::edgeuses(b, e, None, None)?.into_iter().enumerate() {
                if let (Some(c), _) = solidcore::topology::edgeuse::p1::uv_trim_curve(b, eu)? {
                    let ivl = c.natural_interval();
                    for (gap, t, mult) in beside(c, [ivl.min(), ivl.max()]) {
                        out.push(format!("edge {i}, use {n}: UV trim ends {gap:.1e} beside the knot {t} (x{mult})"));
                    }
                }
            }
        }
        Ok(Some(out))
    })
    .unwrap()
    .unwrap_or_default()
}
