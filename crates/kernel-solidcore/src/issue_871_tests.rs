//! #871: a fillet that opened holes in the model must be refused, not accepted.

use cad_geom::det::DetMath;
use solidcore_record::Vec3;

use crate::{
    Body, BoolOp,
    build::{box_solid, cylinder},
    ops::boolean,
};

/// The part from #871: a plate with a narrower block on top and a window through both, filleted
/// at radius 1 along every edge of both end faces.
fn part() -> Body {
    let (a, b) = (12.74437365538526, 22.69275963366936);
    let base = box_solid(Vec3::new(9.5, 8.0, 0.0), Vec3::new(23.5, 29.5, 10.0)).unwrap();
    let top = box_solid(Vec3::new(9.5, a, 10.0), Vec3::new(23.5, b, 20.0)).unwrap();
    let joined = boolean(&base, &top, BoolOp::Union).unwrap().unwrap();
    let window = box_solid(Vec3::new(9.5, 14.0, 7.0), Vec3::new(23.5, 19.2, 14.1)).unwrap();
    boolean(&joined, &window, BoolOp::Cut).unwrap().unwrap()
}

fn edges() -> Vec<Vec3> {
    let yz = [
        (12.74437365538526, 15.0),
        (10.37218682769263, 10.0),
        (8.0, 5.0),
        (18.75, 0.0),
        (29.5, 5.0),
        (26.09637981683468, 10.0),
        (22.69275963366936, 15.0),
        (17.71856664452731, 20.0),
        (16.6, 7.0),
        (14.0, 10.55),
        (16.6, 14.100000000000001),
        (19.200000000000003, 10.55),
    ];
    [23.5, 9.5].iter().flat_map(|x| yz.iter().map(move |(y, z)| Vec3::new(*x, *y, *z))).collect()
}

/// Radius 1 on both the window's edges and the block's sides: the wall between them is 1.26
/// mm thick, so the rounds overlap and the end faces' boundaries cross. That result has
/// openings and is refused.
#[test]
fn overlapping_rounds_are_refused() {
    let p = part();
    assert_eq!(p.crossed_face_loops().unwrap(), 0);
    assert!(crate::fillet(&p, &edges(), 1.0).is_err(), "a fillet with openings in its surface was accepted");
    // The corner build makes that body (what #871 got): closed as topology, every face meshes,
    // but the loops of its end faces cross.
    let sel: Vec<(Vec3, f64)> = edges().into_iter().map(|e| (e, 1.0)).collect();
    if let Ok(b) = crate::blend_corner::fillet_radii(&p, &sel) {
        assert!(b.validity().is_empty() && b.crossed_face_loops().unwrap() > 0);
    }
}

/// Below half the wall the rounds fit: a closed solid with a round on every edge. Each end face's
/// round section at depth u into the round is the end face's outline moved in by
/// d = r − √(r² − (r − u)²), each edge parallel to itself and every corner mitred (two rounds
/// meeting at a corner beside an unpicked sharp edge, convex or concave: the owner's ruling of
/// 2026-10-30): the area less L d (L the outline's and the window's length together,
/// 2 · 41.5 + 2 · 12.3 = 107.6), plus d² at each of the six convex corners (the two strips
/// overlap) and less d² at each of the six concave ones (the two shoulders and the window's four
/// corners: the mitre takes the d × d square beyond both strips). The corner terms cancel, so
/// both ends remove 2 L ∫ d = 2 L r² (1 − π/4).
#[test]
fn rounds_that_fit_are_closed() {
    use std::f64::consts::FRAC_PI_4;
    let p = part();
    let r = 0.5;
    let b = crate::fillet(&p, &edges(), r).unwrap();
    assert!(b.validity().is_empty(), "{:?}", b.validity());
    assert_eq!(b.crossed_face_loops().unwrap(), 0);
    let (a, top) = (12.74437365538526, 22.69275963366936);
    let part_volume = 14.0 * (21.5 * 10.0 + (top - a) * 10.0 - 5.2 * 7.1);
    assert!((crate::measure(&p).unwrap().volume - part_volume).abs() < 1e-9 * part_volume);
    let length = 2.0 * (21.5 + 20.0) + 2.0 * (5.2 + 7.1);
    let removed = 2.0 * length * r * r * (1.0 - FRAC_PI_4);
    let v = crate::measure(&b).unwrap().volume;
    assert!((v - (part_volume - removed)).abs() < 1e-7 * part_volume, "{v} vs {}", part_volume - removed);
}

/// #19687: a 0.05 mm round of the top rim of a Ø1 × 1000 mm pin, with a 0.12 mm square notch on
/// the rim and a Ø0.1 mm boss in the middle, fits: no wall or face there is narrower than two
/// rounds. The check for crossed boundaries followed each edge at a thousandth of the body's
/// 1000 mm, so it drew the Ø0.9 mm rim as two segments over its diameter, which crossed the notch,
/// and refused the round. It removes what the round of the unnotched rim would, 2π (R − x̄) A
/// (A = (1 − π/4) r², x̄ the section's centroid in from the rim), less the notch's 0.12 mm of rim
/// and plus its three edges' 0.24 mm, each at A per length; the corners where they meet make up
/// the rest (within 1 %).
#[test]
fn a_small_round_on_a_long_pin_is_not_refused_as_crossed() {
    use std::f64::consts::{FRAC_PI_4, PI};
    let pin = cylinder(Vec3::new(0.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 1.0), 0.5, 1000.0).unwrap();
    let notch = box_solid(Vec3::new(-0.06, 0.44, 999.5), Vec3::new(0.06, 0.56, 1000.0)).unwrap();
    let notched = boolean(&pin, &notch, BoolOp::Cut).unwrap().unwrap();
    let boss = cylinder(Vec3::new(0.0, 0.0, 1000.0), Vec3::new(0.0, 0.0, 1.0), 0.05, 0.4).unwrap();
    let p = boolean(&notched, &boss, BoolOp::Union).unwrap().unwrap();
    let y = (0.5f64 * 0.5 - 0.06 * 0.06).sqrt();
    let picks = [
        Vec3::new(0.0, -0.5, 1000.0),
        Vec3::new(0.0, 0.44, 1000.0),
        Vec3::new(-0.06, (0.44 + y) / 2.0, 1000.0),
        Vec3::new(0.06, (0.44 + y) / 2.0, 1000.0),
    ];
    let r = 0.05;
    let b = crate::fillet(&p, &picks, r).unwrap();
    assert!(b.validity().is_empty(), "{:?}", b.validity());
    assert_eq!(b.crossed_face_loops().unwrap(), 0);
    let area = (1.0 - FRAC_PI_4) * r * r;
    let xbar = (r * r * r / 2.0 - PI * r * r / 4.0 * (r - 4.0 * r / (3.0 * PI))) / area;
    let expected = 2.0 * PI * (0.5 - xbar) * area + (0.24 - 0.12) * area;
    let removed = crate::measure(&p).unwrap().volume - crate::measure(&b).unwrap().volume;
    assert!((removed - expected).abs() < 0.01 * expected, "removed {removed}, expected about {expected}");
}

/// The upper half of a torus (centre circle radius `major`, tube Ø1) turned 90° about Z, a
/// Ø0.12 mm notch 0.25 mm deep centred on the outer rim of its flat face at +X, and that rim
/// and the notch's edge rounded at 0.05 mm (#24998).
fn notched_half_ring_rounded(major: f64) -> Body {
    use std::f64::consts::FRAC_PI_2;
    let t = crate::build::torus(Vec3::new(0.0, 0.0, 0.0), major, 0.5).unwrap();
    let t = crate::ops::transform(&t, Vec3::new(0.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 1.0), FRAC_PI_2).unwrap();
    let m = major + 2.0;
    let lower = box_solid(Vec3::new(-m, -m, -1.5), Vec3::new(m, m, 0.0)).unwrap();
    let half = boolean(&t, &lower, BoolOp::Cut).unwrap().unwrap();
    let notch = cylinder(Vec3::new(major + 0.5, 0.0, 0.0), Vec3::new(0.0, 0.0, 1.0), 0.06, 0.25).unwrap();
    let p = boolean(&half, &notch, BoolOp::Cut).unwrap().unwrap();
    assert_eq!(p.crossed_face_loops().unwrap(), 0);
    let b = crate::fillet(&p, &[Vec3::new(0.0, -(major + 0.5), 0.0), Vec3::new(major + 0.44, 0.0, 0.0)], 0.05).unwrap();
    assert!(b.validity().is_empty(), "{:?}", b.validity());
    assert_eq!(b.crossed_face_loops().unwrap(), 0);
    b
}

/// #24998: a 0.05 mm round of the notched outer rim of a large thin half torus (centre circle
/// Ø1000, tube Ø1) fits as it does at Ø200. The check for crossed boundaries followed the flat
/// face's two Ø1000 rims, 0.95 mm apart, at a thousandth of their size, so their polylines
/// crossed and the round was refused. Only the ring's length changes with the centre circle's
/// radius R (the notch and the rounds' corners at it are the same), so the volume is a R + b,
/// a the volume per mm of R: the half tube's section π r²/2 (r = 0.5) swept round the axis,
/// π² r², less the rim round's section S swept round it, 2π S. S lies between the flat face,
/// the tube and the round's circle (radius ρ = 0.05, its centre C at (c, ρ) from the tube's
/// centre O, c = √((r − ρ)² − ρ²), touching the tube at T on the ray OC at angle
/// θ = atan(ρ / c)): the tube's sector OT less the triangle O (c, 0) C and the round's sector
/// from (c, 0) round to T, S = r² θ / 2 − c ρ / 2 − ρ² (π/2 + θ) / 2 = 0.00063462 mm². So
/// the Ø1000 body is 400 a more than the Ø200 one.
#[test]
fn a_small_round_on_a_large_thin_ring_is_not_refused_as_crossed() {
    use std::f64::consts::{FRAC_PI_2, PI};
    let (r, rho) = (0.5f64, 0.05f64);
    let c = ((r - rho) * (r - rho) - rho * rho).sqrt();
    let theta = (rho / c).det_atan();
    let s = r * r * theta / 2.0 - c * rho / 2.0 - rho * rho * (FRAC_PI_2 + theta) / 2.0;
    let a = PI * PI * r * r - 2.0 * PI * s;
    let small = crate::measure(&notched_half_ring_rounded(100.0)).unwrap().volume;
    let large = crate::measure(&notched_half_ring_rounded(500.0)).unwrap().volume;
    assert!((large - small - 400.0 * a).abs() < 1e-3, "{large} - {small} vs {}", 400.0 * a);
}

/// A planar face whose boundary is too long to check, even at the body's chord, counts as
/// crossed instead of passing unchecked. A fillet is refused for such a face only when the
/// fillet made or changed it: a face it carried over unchanged is at the same point before and
/// after, the mean of its edges' ends.
#[test]
fn a_face_too_large_to_check_counts_as_crossed() {
    use solidcraft_geom::Vec3Geom;
    let b = box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(10.0, 10.0, 10.0)).unwrap();
    let pick = [Vec3::new(10.0, 5.0, 10.0)];
    let rounded = crate::fillet(&b, &pick, 1.0).unwrap();
    assert_eq!((b.crossed_face_loops().unwrap(), rounded.crossed_face_loops().unwrap()), (0, 0));
    // Each face of the box has four boundary segments: past a cap of three, no face can be checked.
    crate::body::CROSSED_SEGMENT_BUDGET.with(|c| c.set(Some((3, 0))));
    let before = b.crossed_faces().unwrap();
    let after = rounded.crossed_faces().unwrap();
    let refused = crate::fillet(&b, &pick, 1.0);
    crate::body::CROSSED_SEGMENT_BUDGET.with(|c| c.set(None));
    assert_eq!(before.len(), 6, "every face of the box counts as crossed: {before:?}");
    let near = |p: Vec3, q: Vec3| p.dist(q) < 1e-9;
    assert!(before.iter().any(|&p| near(p, Vec3::new(0.0, 5.0, 5.0))), "a square face is at its centre: {before:?}");
    // The round leaves the faces at x = 0 and z = 0 as they were; the four others it trims or
    // cuts an arc into, and the round itself is not planar.
    assert_eq!(after.len(), 6, "{after:?}");
    let kept: Vec<Vec3> = after.iter().copied().filter(|&p| before.iter().any(|&q| near(p, q))).collect();
    assert_eq!(kept.len(), 2, "only the untouched faces are where they were: {kept:?}");
    assert!(refused.is_err(), "a fillet that made faces too large to check was accepted");
}

/// A face of many small loops is followed whole, not counted as too large to check: the budget
/// grows 64 segments an edge. Here a plate with 36 holes in its top face and the budget's least
/// lowered to 200 stands for a grille of thousands of holes at the real least (100,000). Rounding
/// an outer edge trims the top face: with no budget an edge, the face would be too large to check
/// both before and after, at points the trim moves apart, and the round would be refused.
#[test]
fn a_face_of_many_small_holes_is_checked_in_full() {
    use solidcore_record::{Loop2, Plane, Region2, Vec2};
    let (n, pitch) = (6usize, 4.0);
    let side = pitch * n as f64;
    let outer = Loop2::polygon(&[Vec2::ZERO, Vec2::new(side, 0.0), Vec2::new(side, side), Vec2::new(0.0, side)]);
    let holes = (0..n * n).map(|i| Loop2::circle(Vec2::new(pitch * (0.5 + (i % n) as f64), pitch * (0.5 + (i / n) as f64)), 1.0)).collect();
    let plate = crate::extrude(&Plane::XY, &[Region2 { outer, holes }], 0.0, 2.0).unwrap().remove(0);
    let pick = [Vec3::new(side, side * 0.5, 2.0)];
    crate::body::CROSSED_SEGMENT_BUDGET.with(|c| c.set(Some((200, 0))));
    let flat = (plate.crossed_faces().unwrap().len(), crate::fillet(&plate, &pick, 0.5).is_err());
    crate::body::CROSSED_SEGMENT_BUDGET.with(|c| c.set(Some((200, 64))));
    let per_edge = (plate.crossed_faces().unwrap(), crate::fillet(&plate, &pick, 0.5));
    crate::body::CROSSED_SEGMENT_BUDGET.with(|c| c.set(None));
    assert_eq!(flat, (2, true), "with no budget an edge, the top and bottom faces are too large and the round is refused");
    let (before, rounded) = per_edge;
    assert!(before.is_empty(), "{before:?}");
    let rounded = rounded.unwrap();
    assert_eq!(rounded.face_count(), plate.face_count() + 1);
    assert_eq!(rounded.crossed_face_loops().unwrap(), 0);
}

/// Two adjacent edges of a planar face that meet at a shared tolerant vertex `v` (such as a
/// fillet rail meeting a grazing tangent seam on a planar face, #35695) may have unclamped curve
/// endpoints up to `v.tolerance` from `v`, so their first segments cross inside `v`'s tolerance
/// disk even though the face boundary does not cross itself. Crossings inside the shared vertex's
/// tolerance ball are ignored; crossings outside it (or between non-adjacent edges) still count.
#[test]
fn adjacent_edges_crossing_within_shared_vertex_tolerance_do_not_count_as_crossed() {
    use solidcore_record::brep::{Curve, Loop};
    let b = box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(10.0, 10.0, 10.0)).unwrap();
    let base = b.record().clone();

    // Pick the top face (z = 10) and its corner vertex at (0, 0, 10).
    let top_fi = base
        .faces
        .iter()
        .enumerate()
        .find_map(|(fi, f)| {
            let Loop::Edges { edges } = f.loops.first()? else { return None };
            let all_top = edges
                .iter()
                .all(|u| base.edges[u.edge as usize].vertices.iter().all(|&vi| (base.vertices[vi as usize].point[2] - 10.0).abs() < 1e-9));
            all_top.then_some(fi)
        })
        .unwrap();
    let corner_vi =
        base.vertices.iter().position(|v| (v.point[0]).abs() < 1e-9 && (v.point[1]).abs() < 1e-9 && (v.point[2] - 10.0).abs() < 1e-9).unwrap() as u32;
    let Loop::Edges { edges: top_edges } = &base.faces[top_fi].loops[0] else { panic!() };
    let incident: Vec<usize> = top_edges.iter().map(|u| u.edge as usize).filter(|&ei| base.edges[ei].vertices.contains(&corner_vi)).collect();
    assert_eq!(incident.len(), 2);

    // Perturb the two incident edges' curves near `corner_vi` (0, 0, 10):
    // - Horizontal edge along +X (y = 0) stays at y = 0, starting at (0, 0).
    // - Vertical edge along +Y (x = 0) starts at (1e-4, -1.5e-4, 10) and runs to (0, 10, 10),
    //   so it crosses the horizontal edge at (~1e-4, 0, 10), ~1e-4 mm from the shared vertex.
    // Move the shared vertex to (0, -1.5e-4, 10) so both curve endpoints lie within 2e-4 mm of it.
    let make_body = |v_tol: f64| {
        let mut rec = base.clone();
        rec.vertices[corner_vi as usize].point = [0.0, -1.5e-4, 10.0];
        rec.vertices[corner_vi as usize].tolerance = v_tol;
        for &ei in &incident {
            let e = &mut rec.edges[ei];
            let other_vi = if e.vertices[0] == corner_vi { e.vertices[1] } else { e.vertices[0] };
            let other = rec.vertices[other_vi as usize].point;
            // The edge running toward (0, 10, 10) gets shifted to start at (1e-4, -1.5e-4, 10).
            if other[1] > 5.0 {
                let p0 = if e.vertices[0] == corner_vi { [1e-4, -1.5e-4, 10.0] } else { other };
                let p1 = if e.vertices[1] == corner_vi { [1e-4, -1.5e-4, 10.0] } else { other };
                e.curve = Curve::Line { start: p0, end: p1 };
                e.nurbs = None;
                e.interval = [0.0, 1.0];
            }
        }
        Body::from_record(rec).unwrap()
    };

    // Crossing at (1e-4, 0) is sqrt((1e-4)^2 + (1.5e-4)^2) = 1.80e-4 mm from vertex (0, -1.5e-4).
    // Within v.tolerance = 3e-4 mm: not counted as crossed.
    assert_eq!(make_body(3e-4).crossed_face_loops().unwrap(), 0);
    // Outside v.tolerance = 1.6e-4 mm (still > size*1e-6 = 1e-5 mm): still flagged as crossed.
    assert_eq!(make_body(1.6e-4).crossed_face_loops().unwrap(), 1);
}
