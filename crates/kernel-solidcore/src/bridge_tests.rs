//! Tests of the bridge core: the support surface's shape is read off a real body, and a bridge's
//! continuity is measured back off the surface it built.

use super::*;
use crate::{box_solid, cylinder};
use cad_geom::det::DetMath;

#[test]
fn nearest_distance_uses_a_point_on_the_curve_not_its_chord() {
    let curve = solidcore_record::brep::Curve::Circle {
        frame: solidcore_record::brep::Frame { origin: [0.0, 0.0, 0.0], x_axis: [1.0, 0.0, 0.0], y_axis: [0.0, 1.0, 0.0] },
        radius: 1.0,
    };
    let end = std::f64::consts::FRAC_PI_2;
    let line = ChainLine {
        curves: vec![(ExactCurve::read(&curve).unwrap(), [0.0, end])],
        samples: vec![
            Sample { p: Vec3::new(1.0, 0.0, 0.0), s: 0.0, edge: 0, t: 0.0 },
            Sample { p: Vec3::new(0.0, 1.0, 0.0), s: 2.0_f64.sqrt(), edge: 0, t: end },
        ],
        closed: false,
    };
    let distance = line.nearest_with_distance(Vec3::new(0.5, 0.5, 0.0)).1.unwrap();
    assert!((distance - (1.0 - 0.5_f64.sqrt())).abs() < 1e-12, "{distance}");
}

/// The shape of a bridge's cross-section at the parameter `u`, measured off the finished face (not
/// from the construction): position, unit tangent, curvature vector and the arclength derivative
/// of that curvature vector at the start of the cross-section. The samples run inwards from the
/// boundary, so nothing is asked of the surface outside its own domain.
fn section_at(body: &Body, u: f64) -> (Vec3, Vec3, Vec3, Vec3) {
    let (surf, [_, [v0, _]]) = the_face(body).unwrap();
    let h = 1e-3;
    let q: Vec<Vec3> = (0..5).map(|k| surf.point([u, v0 + k as f64 * h]).unwrap()).collect();
    let (f0, f1, f2, f3, f4) = (q[0], q[1], q[2], q[3], q[4]);
    let d1 = (f0 * -25.0 + f1 * 48.0 + f2 * -36.0 + f3 * 16.0 + f4 * -3.0) * (1.0 / (12.0 * h));
    let d2 = (f0 * 35.0 + f1 * -104.0 + f2 * 114.0 + f3 * -56.0 + f4 * 11.0) * (1.0 / (12.0 * h * h));
    let d3 = (f0 * -5.0 + f1 * 18.0 + f2 * -24.0 + f3 * 14.0 + f4 * -3.0) * (1.0 / (2.0 * h * h * h));
    let (t, bend, bend_change) = shape(d1, d2, d3).unwrap();
    (f0, t, bend, bend_change)
}

/// The same at the end of the cross-section (`v = v1`), with the samples running back inwards and
/// the odd derivatives turned round.
fn section_end_at(body: &Body, u: f64) -> (Vec3, Vec3, Vec3, Vec3) {
    let (surf, [_, [_, v1]]) = the_face(body).unwrap();
    let h = 1e-3;
    let q: Vec<Vec3> = (0..5).map(|k| surf.point([u, v1 - k as f64 * h]).unwrap()).collect();
    let (f0, f1, f2, f3, f4) = (q[0], q[1], q[2], q[3], q[4]);
    let d1 = (f0 * -25.0 + f1 * 48.0 + f2 * -36.0 + f3 * 16.0 + f4 * -3.0) * (-1.0 / (12.0 * h));
    let d2 = (f0 * 35.0 + f1 * -104.0 + f2 * 114.0 + f3 * -56.0 + f4 * 11.0) * (1.0 / (12.0 * h * h));
    let d3 = (f0 * -5.0 + f1 * 18.0 + f2 * -24.0 + f3 * 14.0 + f4 * -3.0) * (-1.0 / (2.0 * h * h * h));
    let (t, bend, bend_change) = shape(d1, d2, d3).unwrap();
    (f0, t, bend, bend_change)
}

/// The angle between two vectors, in degrees.
fn angle_deg(a: Vec3, b: Vec3) -> f64 {
    (a.normalized().unwrap().dot(b.normalized().unwrap())).clamp(-1.0, 1.0).det_acos().to_degrees()
}

/// Two planes 10 mm apart: the lower one leaves along +y, the upper one has no curvature, and the
/// direction between them is +z — an S-shaped bridge.
fn two_planes(count: usize) -> (Vec<Frame>, Vec<Frame>) {
    let mut a = Vec::new();
    let mut b = Vec::new();
    for i in 0..count {
        let y = 10.0 * i as f64 / (count - 1) as f64;
        a.push(Frame { p: Vec3::new(0.0, y, 0.0), leave: Vec3::new(0.0, 1.0, 0.0), bend: Vec3::ZERO, bend_change: Vec3::ZERO });
        b.push(Frame { p: Vec3::new(0.0, y, 10.0), leave: Vec3::new(0.0, -1.0, 0.0), bend: Vec3::ZERO, bend_change: Vec3::ZERO });
    }
    (a, b)
}

/// Two parallel circular cylinders of radius `r`, axes along x at z = r, 20 mm apart in y: their
/// lowest lines are the two boundaries. Each leaves towards the other along ∓y, bends up towards
/// its own axis (curvature 1/r), and its curvature does not change as it goes round — what does
/// change is purely tangential.
fn valley_between_cylinders(count: usize, r: f64) -> (Vec<Frame>, Vec<Frame>) {
    let mut a = Vec::new();
    let mut b = Vec::new();
    for i in 0..count {
        let y = 10.0 * i as f64 / (count - 1) as f64;
        a.push(Frame {
            p: Vec3::new(0.0, y, 0.0),
            leave: Vec3::new(0.0, 1.0, 0.0),
            bend: Vec3::new(0.0, 0.0, 1.0 / r),
            bend_change: Vec3::new(0.0, -1.0 / (r * r), 0.0),
        });
        b.push(Frame {
            p: Vec3::new(0.0, y + 20.0, 0.0),
            leave: Vec3::new(0.0, -1.0, 0.0),
            bend: Vec3::new(0.0, 0.0, 1.0 / r),
            bend_change: Vec3::new(0.0, 1.0 / (r * r), 0.0),
        });
    }
    (a, b)
}

/// The edges of `body`'s face `face` chained into one loop (its outer loop, as it runs).
fn loop_of(body: &Body, face: usize) -> Chain {
    let r = body.record();
    let solidcore_record::brep::Loop::Edges { edges } = &r.faces[face].loops[0] else { panic!("a vertex loop") };
    edges.iter().map(|u| (u.edge as usize, u.forward)).collect()
}

/// The face of `body` (its index) whose surface contains `at`.
fn face_at(body: &Body, at: Vec3) -> usize {
    let r = body.record();
    r.faces.iter().position(|f| ExactSurface::new(&f.surface).unwrap().project(at, None, 1e-6).is_some()).unwrap()
}

/// A 600 by 150 mm sheet with crown in both directions. Its height is
/// 30(x/600)² + 9(y/150)² + 6(y/150)³. At the origin the requested diagonal
/// crosses the u edge in one direction and the v edge in the other.
#[test]
fn a_double_curvature_panel_corner_keeps_its_g3_frame() {
    let mut points = Vec::new();
    for (j, height_y) in [0.0, 0.0, 3.0, 15.0].into_iter().enumerate() {
        for (i, height_x) in [0.0, 0.0, 30.0].into_iter().enumerate() {
            points.push(Vec3::new(300.0 * i as f64, 50.0 * j as f64, height_x + height_y));
        }
    }
    let knots = [vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0], vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0]];
    let panel = crate::surfaces::tensor_sheet(&NurbsSurface::new([2, 3], knots, &points, &[1.0; 12]).unwrap()).unwrap();
    let boundary = chain(&panel, &[Vec3::new(300.0, 0.0, 7.5)]).unwrap();
    let leave = Vec3::new(1.0, -1.0, 0.0).normalized().unwrap();
    let frames = frames(&panel, 0, &boundary, leave, 5).unwrap();
    let corner = frames.iter().find(|f| f.p.len() < 1e-8).unwrap();
    let expected_bend = 60.0 * (leave.x / 600.0).det_powi(2) + 18.0 * (leave.y / 150.0).det_powi(2);
    let expected_change = 36.0 * (leave.y / 150.0).det_powi(3);
    assert!((corner.bend.z - expected_bend).abs() < 1e-10, "{corner:?}");
    assert!((corner.bend_change.z - expected_change).abs() < 1e-11, "{corner:?}");
}

#[test]
fn frames_read_a_plane_and_a_cylinder_wall() {
    // A 40 x 30 x 20 box: the top face's rim leaves along +x, a plane with no curvature.
    let b = box_solid(Vec3::ZERO, Vec3::new(40.0, 30.0, 20.0)).unwrap();
    let top = face_at(&b, Vec3::new(20.0, 15.0, 20.0));
    let rim = loop_of(&b, top);
    assert!(chain_closes(&b, &rim));
    let f = frames(&b, top, &rim, Vec3::new(1.0, 0.0, 0.0), 9).unwrap();
    assert_eq!(f.len(), 9);
    for s in &f {
        assert!((s.p.z - 20.0).abs() < 1e-9, "{s:?}");
        assert!(angle_deg(s.leave, Vec3::new(1.0, 0.0, 0.0)) < 1e-6, "{s:?}");
        assert!(s.bend.len() < 1e-6 && s.bend_change.len() < 1e-6, "{s:?}");
    }
    // The chain's picks work the same way: the rim's own points pick the rim's own edges.
    let picked = chain(&b, &[Vec3::new(20.0, 0.0, 20.0), Vec3::new(40.0, 15.0, 20.0)]).unwrap();
    assert_eq!(picked.len(), 2);

    // A cylinder's wall: along the axis it is straight, and a leave direction that is normal to it
    // has no tangent plane to work in.
    let c = cylinder(Vec3::ZERO, Vec3::new(0.0, 0.0, 1.0), 10.0, 30.0).unwrap();
    let wall = face_at(&c, Vec3::new(10.0, 0.0, 15.0));
    let ring = loop_of(&c, wall);
    let f = frames(&c, wall, &ring, Vec3::new(0.0, 0.0, 1.0), 5).unwrap();
    for s in &f {
        assert!(s.bend.len() < 1e-6, "the axis direction is straight: {s:?}");
    }
    // A leave direction that is normal to the support surface has no tangent plane to work in.
    assert!(frames(&b, top, &rim, Vec3::new(0.0, 0.0, 1.0), 9).is_err(), "a face's own normal is no direction to leave in");
    // On the cylinder's wall only a direction with a tangential part is usable.
    assert!(frames(&c, wall, &ring, Vec3::new(1.0, 0.0, 0.0), 5).is_ok());
}

#[test]
fn a_g1_bridge_meets_both_boundaries_tangentially() {
    let (a, b) = two_planes(9);
    let body = bridge(&a, &b, [Continuity::G1, Continuity::G1], [0.0, 0.0]).unwrap();
    for u in [0.0, 0.5, 1.0] {
        let (_, t, _, _) = section_at(&body, u);
        assert!(angle_deg(t, Vec3::new(0.0, 1.0, 0.0)) < 0.01, "the bridge leaves along the tangent: {u}");
    }
    // The boundary itself is on each support: the first and last rows of the grid.
    let grid = sample_grid(&body, 9, 7).unwrap();
    for (row, frame) in grid.iter().zip(&a) {
        assert!(row[0].dist(frame.p) < 1e-9, "{:?} vs {:?}", row[0], frame.p);
    }
    for (row, frame) in grid.iter().zip(&b) {
        assert!(row[6].dist(frame.p) < 1e-9, "{:?} vs {:?}", row[6], frame.p);
    }
}

#[test]
fn g2_and_g3_bridges_repeat_the_support_shape() {
    let (a, b) = valley_between_cylinders(9, 10.0);
    // A G2 bridge to two cylinders: each end holds the cylinder's own curvature (1/10 towards its
    // axis) and leaves along its tangent.
    let g2 = bridge(&a, &b, [Continuity::G2, Continuity::G2], [0.0, 0.0]).unwrap();
    for (i, u) in [(0usize, 0.0), (4, 0.5), (8, 1.0)] {
        let (p, t, bend, _) = section_at(&g2, u);
        assert!(p.dist(a[i].p) < 1e-9, "the boundary is on the cylinder: {p:?}");
        assert!(angle_deg(t, Vec3::new(0.0, 1.0, 0.0)) < 0.01, "leaves along the tangent: {u}");
        assert!((bend.dist(a[i].bend) / a[i].bend.len()) < 1e-3, "curvature {bend:?} vs {:?}", a[i].bend);
    }
    // The far end, read back to front.
    let (p, t, bend, _) = section_end_at(&g2, 1.0);
    assert!(p.dist(b[8].p) < 1e-9, "the far boundary is on its cylinder: {p:?}");
    assert!(angle_deg(t, Vec3::new(0.0, 1.0, 0.0)) < 0.01, "arrives along the far tangent");
    assert!((bend.dist(b[8].bend) / b[8].bend.len()) < 1e-3, "curvature {bend:?} vs {:?}", b[8].bend);

    // A G2 bridge leaves the change of curvature free; asking for G3 pins its normal part to the
    // cylinder's own (zero: a cylinder's curvature does not change as you go round it).
    let (_, _, _, free) = section_at(&g2, 0.0);
    let g3 = bridge(&a, &b, [Continuity::G3, Continuity::G3], [0.0, 0.0]).unwrap();
    let (_, _, bend3, held) = section_at(&g3, 0.0);
    assert!((bend3.dist(a[0].bend) / a[0].bend.len()) < 1e-3, "G3 still holds the curvature: {bend3:?}");
    let along_normal = |v: Vec3| v.dot(Vec3::new(0.0, 0.0, 1.0));
    assert!(along_normal(held).abs() < 1e-3, "a G3 bridge holds the change of curvature: {held:?}");
    assert!(along_normal(free).abs() > 1e-3, "a G2 bridge is free to change it: {free:?}");
}

#[test]
fn crown_shapes_the_middle_without_touching_the_ends() {
    let (a, b) = valley_between_cylinders(11, 10.0);
    let base = bridge(&a, &b, [Continuity::G2, Continuity::G2], [0.0, 0.0]).unwrap();
    let (_, t0, bend0, _) = section_at(&base, 0.0);
    let mut heights = Vec::new();
    for crown in [-0.5, 0.0, 1.0, 2.0] {
        let body = bridge(&a, &b, [Continuity::G2, Continuity::G2], [crown, crown]).unwrap();
        let grid = sample_grid(&body, 11, 9).unwrap();
        heights.push(grid[5][4].z);
        // The ends hold in every case: the same boundary points, the same tangent, and the same
        // seam curvature as the uncrowned bridge.
        let (_, t, bend, _) = section_at(&body, 0.0);
        assert!(angle_deg(t, t0) < 0.01, "crown {crown} left the tangent alone");
        assert!(bend.dist(bend0) < 1e-9, "crown {crown} left the curvature alone: {bend:?} vs {bend0:?}");
        assert!(grid[5][0].dist(a[5].p) < 1e-9 && grid[5][8].dist(b[5].p) < 1e-9, "crown {crown} left the boundary alone");
    }
    let steps: Vec<f64> = heights.windows(2).map(|w| w[1] - w[0]).collect();
    assert!(steps.iter().all(|d| d.abs() > 1e-6 && d.signum() == steps[0].signum()), "a fuller crown moves the middle one way: {heights:?}");
}

#[test]
fn the_bridge_refuses_what_it_cannot_hold() {
    let (a, b) = two_planes(9);
    // Different station counts.
    assert!(bridge(&a[..6], &b, [Continuity::G1, Continuity::G1], [0.0, 0.0]).is_err());
    // A crown outside its range, and a crown that is not a number.
    for crown in [f64::NAN, 5.0, -1.0, f64::INFINITY] {
        assert!(bridge(&a, &b, [Continuity::G1, Continuity::G1], [crown, crown]).is_err(), "{crown}");
    }
    // Boundaries that meet: no room for a bridge.
    let same: Vec<Frame> = a.iter().map(|f| Frame { p: f.p, ..*f }).collect();
    assert!(bridge(&a, &same, [Continuity::G1, Continuity::G1], [0.0, 0.0]).is_err());
    // A station that is not a number.
    let mut bad = a.clone();
    bad[3].leave = Vec3::new(f64::NAN, 0.0, 0.0);
    assert!(bridge(&bad, &b, [Continuity::G1, Continuity::G1], [0.0, 0.0]).is_err());
    // Fewer than two stations.
    assert!(bridge(&a[..1], &b[..1], [Continuity::G1, Continuity::G1], [0.0, 0.0]).is_err());
    // G4 is past the bridge's Hermite rows: refused by the one check, not built as G3.
    let e = bridge(&a, &b, [Continuity::G4, Continuity::G1], [0.0, 0.0]).unwrap_err().to_string();
    assert!(e.contains("not supported yet") && e.contains("g4"), "{e}");
    // Every order from G0 to G3 builds.
    for (x, y) in [(Continuity::G0, Continuity::G0), (Continuity::G1, Continuity::G0), (Continuity::G3, Continuity::G1)] {
        let body = bridge(&a, &b, [x, y], [0.0, 0.0]).unwrap();
        let (_, t, _, _) = section_at(&body, 0.0);
        if x != Continuity::G0 {
            assert!(angle_deg(t, Vec3::new(0.0, 1.0, 0.0)) < 0.01, "{x:?}");
        }
    }
}

/// A radius-10 tube along z from `z0` to `z0 + 30`, turned `turn` radians about its axis (which
/// moves where its rim's seam sits), with the end face at `open_at` taken off: a surface body
/// whose rim there is a closed chain.
fn open_tube(z0: f64, turn: f64, open_at: f64) -> Body {
    let c = cylinder(Vec3::new(0.0, 0.0, z0), Vec3::Z, 10.0, 30.0).unwrap();
    let c = crate::transform(&c, Vec3::ZERO, Vec3::ZERO, Vec3::Z, turn).unwrap();
    let (_, rest) = crate::surfaces::unstitch(&c, &[Vec3::new(0.0, 0.0, open_at)]).unwrap();
    rest.unwrap()
}

/// Points round a radius-10 rim at height `z`.
fn rim_at(z: f64) -> Vec<Vec3> {
    (0..8).map(|k| f64::from(k) * std::f64::consts::FRAC_PI_4 + 0.1).map(|a| Vec3::new(10.0 * a.det_cos(), 10.0 * a.det_sin(), z)).collect()
}

/// How far a blend between two coaxial rims turns round the axis: the most, over its stations,
/// of the angle between where a cross-section starts and where it ends (zero for straight
/// rulings parallel to the axis).
fn worst_turn(body: &Body) -> f64 {
    let grid = sample_grid(body, 33, 9).unwrap();
    grid.iter()
        .map(|row| {
            let (a, b) = (row[0], row[row.len() - 1]);
            angle_deg(Vec3::new(a.x, a.y, 0.0), Vec3::new(b.x, b.y, 0.0))
        })
        .fold(0.0, f64::max)
}

#[test]
fn a_bridge_on_a_rim_chord_reports_the_circular_gap() {
    let tube = open_tube(0.0, 0.0, 30.0);
    let rim = ChainLine::of(&tube, &chain(&tube, &rim_at(30.0)).unwrap()).unwrap();
    let (a, b) = (rim.samples[0].p, rim.samples[1].p);
    let mid = (a + b) * 0.5;
    let expected = 10.0 - mid.x.det_hypot(mid.y);
    assert!(expected > 1e-5);
    let row = |dz: f64| -> Vec<Frame> {
        (0..5)
            .map(|i| Frame { p: a + (b - a) * (f64::from(i) / 4.0) + Vec3::Z * dz, leave: Vec3::Z, bend: Vec3::ZERO, bend_change: Vec3::ZERO })
            .collect()
    };
    let sheet = bridge(&row(0.0), &row(1.0), [Continuity::G0; 2], [0.0; 2]).unwrap();
    let gap = boundary_gap(&sheet, &rim, false).unwrap();
    assert!((gap - expected).abs() < 1e-10, "boundary gap {gap}, circular sagitta {expected}");
}

#[test]
fn a_blend_between_closed_rims_lines_their_seams_up() {
    // Two coaxial tubes 10 apart, the upper one turned a quarter round: its rim's seam is 90°
    // from the lower rim's. The blend between them is the cylinder wall between: every ruling
    // straight up the axis, none turning round it.
    let low = open_tube(0.0, 0.0, 30.0);
    let high = open_tube(40.0, std::f64::consts::FRAC_PI_2, 40.0);
    for orders in [[Continuity::G0, Continuity::G0], [Continuity::G1, Continuity::G1], [Continuity::G2, Continuity::G2]] {
        let (made, gap) = blend_between(&low, &rim_at(30.0), &high, &rim_at(40.0), orders, [0.0, 0.0], None, None, 65, false).unwrap();
        let turn = worst_turn(&made);
        // The boundary is a cubic through the stations on the rim: between them it strays by the
        // interpolation error of a circle at 65 stations (about 2e-5 mm here).
        assert!(gap < 1e-4, "{orders:?}: the boundary stays on the rims: {gap}");
        assert!(turn < 0.1, "{orders:?}: the blend turns {turn}° round the axis");
        // The wall between: radius 10 everywhere (G1 and G2 repeat a straight wall).
        for row in sample_grid(&made, 17, 9).unwrap() {
            for p in row {
                assert!((Vec3::new(p.x, p.y, 0.0).len() - 10.0).abs() < 1e-5, "{orders:?}: off the wall at {p:?}");
            }
        }
    }
}

#[test]
fn a_closed_chain_blends_only_to_a_closed_chain() {
    // The tube's closed rim against one open edge of a box's top.
    let tube = open_tube(0.0, 0.0, 30.0);
    let b = box_solid(Vec3::new(-20.0, 30.0, 30.0), Vec3::new(20.0, 40.0, 40.0)).unwrap();
    let err = blend_between(&tube, &rim_at(30.0), &b, &[Vec3::new(0.0, 30.0, 40.0)], [Continuity::G1; 2], [0.0, 0.0], None, None, 33, false);
    assert!(matches!(&err, Err(KernelError::Invalid(m)) if m.contains("closed chain")), "{err:?}");
    let err = blend_between(&b, &[Vec3::new(0.0, 30.0, 40.0)], &tube, &rim_at(30.0), [Continuity::G1; 2], [0.0, 0.0], None, None, 33, false);
    assert!(matches!(&err, Err(KernelError::Invalid(m)) if m.contains("closed chain")), "{err:?}");
}

#[test]
fn a_blend_between_offset_strips_is_the_cubic_hermite_strip() {
    // Two 40-long boxes 10 apart in y, the second standing 5 higher: the blend from the first's
    // top rim (y = 10, z = 10) to the second's (y = 20, z = 15), G1 at both ends. Every
    // cross-section is the cubic Bézier that leaves each top face along it, at the speed chord/3
    // (chord = |(10, 5)|): control points (10, 10), (10 + chord/9, 10), (20 - chord/9, 15),
    // (20, 15) in (y, z), the same at every x.
    let a = box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(40.0, 10.0, 10.0)).unwrap();
    let b = box_solid(Vec3::new(0.0, 20.0, 5.0), Vec3::new(40.0, 30.0, 15.0)).unwrap();
    let (made, gap) =
        blend_between(&a, &[Vec3::new(20.0, 10.0, 10.0)], &b, &[Vec3::new(20.0, 20.0, 15.0)], [Continuity::G1; 2], [0.0, 0.0], None, None, 9, false)
            .unwrap();
    assert!(gap < 1e-9, "straight rims: the boundary is on them exactly: {gap}");
    let chord = 125f64.sqrt();
    let control = [(10.0, 10.0), (10.0 + chord / 9.0, 10.0), (20.0 - chord / 9.0, 15.0), (20.0, 15.0)];
    let bezier = |t: f64| {
        let w = [(1.0 - t).det_powi(3), 3.0 * t * (1.0 - t).det_powi(2), 3.0 * t * t * (1.0 - t), t.det_powi(3)];
        control.iter().zip(w).fold((0.0, 0.0), |(y, z), ((cy, cz), w)| (y + cy * w, z + cz * w))
    };
    let across = 11;
    for row in sample_grid(&made, 9, across).unwrap() {
        for (j, p) in row.iter().enumerate() {
            let (y, z) = bezier(j as f64 / (across - 1) as f64);
            assert!((p.y - y).abs() < 1e-9 && (p.z - z).abs() < 1e-9, "at v = {j}/{}: {p:?} vs the Hermite strip ({y}, {z})", across - 1);
        }
    }
    // G1 at both seams: the blend's normal is the top faces' (±z) all along each rim.
    let (surf, [[u0, u1], [v0, v1]]) = the_face(&made).unwrap();
    for i in 0..=16 {
        let u = u0 + (u1 - u0) * i as f64 / 16.0;
        for v in [v0, v1] {
            let (_, su, sv) = surf.derivs(u, v).unwrap();
            let n = su.cross(sv);
            let worst = angle_deg(Vec3::new(n.x, n.y, n.z), Vec3::Z).min(angle_deg(Vec3::new(n.x, n.y, n.z), Vec3::Z * -1.0));
            assert!(worst < 0.01, "at u = {u}, v = {v}: the normal is {worst}° off the top faces'");
        }
    }
}

#[test]
fn a_picked_seam_sets_where_a_closed_blend_starts() {
    // The same coaxial rims as above, but the upper chain told to start a quarter round from where
    // the lower one starts: the blend then turns a quarter round the axis, as asked.
    let low = open_tube(0.0, 0.0, 30.0);
    let high = open_tube(40.0, 0.0, 40.0);
    let free = blend_between(&low, &rim_at(30.0), &high, &rim_at(40.0), [Continuity::G1; 2], [0.0, 0.0], None, None, 65, false).unwrap().0;
    assert!(worst_turn(&free) < 0.1, "unpicked: no turn ({}°)", worst_turn(&free));
    let first = sample_grid(&free, 2, 2).unwrap()[0][0];
    let quarter = Vec3::new(-first.y, first.x, 40.0);
    let seams = Some([Vec3::new(first.x, first.y, 30.0), quarter]);
    let turned = blend_between(&low, &rim_at(30.0), &high, &rim_at(40.0), [Continuity::G1; 2], [0.0, 0.0], None, seams, 65, false).unwrap().0;
    let turn = worst_turn(&turned);
    assert!((turn - 90.0).abs() < 0.1, "the picked seams turn the blend a quarter round: {turn}°");
    // Seam points that are not numbers are refused.
    let bad = Some([Vec3::new(f64::NAN, 0.0, 30.0), quarter]);
    assert!(blend_between(&low, &rim_at(30.0), &high, &rim_at(40.0), [Continuity::G1; 2], [0.0, 0.0], None, bad, 65, false).is_err());
}

#[test]
fn a_blend_leaves_each_face_square_to_its_rim() {
    // Two 40-long boxes 10 apart in y, the second 5 higher and 3 along x: the chord between the
    // rims' middles runs (3, 10, 5). Each side still leaves its top face square to its rim,
    // (0, ±1, 0), so the ends of the blend run on from the boxes' side faces without a corner.
    // With `align` along that chord each side leaves along it instead, 16.7° off square.
    let a = box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(40.0, 10.0, 10.0)).unwrap();
    let b = box_solid(Vec3::new(3.0, 20.0, 5.0), Vec3::new(43.0, 30.0, 15.0)).unwrap();
    let (picks_a, picks_b) = ([Vec3::new(20.0, 10.0, 10.0)], [Vec3::new(23.0, 20.0, 15.0)]);
    let off_square = |align: Option<[Vec3; 2]>| -> f64 {
        let made = blend_between(&a, &picks_a, &b, &picks_b, [Continuity::G1; 2], [0.0, 0.0], align, None, 9, false).unwrap().0;
        let (surf, [[u0, u1], [v0, v1]]) = the_face(&made).unwrap();
        let mut worst = 0.0f64;
        for i in 0..=16 {
            let u = u0 + (u1 - u0) * i as f64 / 16.0;
            for v in [v0, v1] {
                let (_, _, sv) = surf.derivs(u, v).unwrap();
                worst = worst.max(angle_deg(Vec3::new(0.0, sv.y, sv.z), sv));
            }
        }
        worst
    };
    let square = off_square(None);
    assert!(square < 1e-6, "each side leaves square to its rim: {square}° off");
    let chord = Vec3::new(3.0, 10.0, 5.0);
    let along = off_square(Some([Vec3::new(20.0, 10.0, 10.0) + chord, Vec3::new(23.0, 20.0, 15.0) - chord]));
    let asked = (3f64 / 10.0).det_atan().to_degrees();
    assert!((along - asked).abs() < 1e-6, "`align` sets the direction: {along}° off square, {asked}° asked");
}

#[test]
fn a_blend_between_offset_tubes_reads_stations_on_the_walls_seams() {
    // A radius-10 tube and a radius-6 one standing 8 off its axis: the blend leaves each rim at an
    // angle, so a station on the vertex where a wall's two halves meet is at a corner of one
    // half's parameters. It is read on the other half, and the blend builds at every order.
    let low = open_tube(0.0, 0.0, 30.0);
    let high = cylinder(Vec3::new(8.0, 0.0, 50.0), Vec3::Z, 6.0, 25.0).unwrap();
    let (_, high) = crate::surfaces::unstitch(&high, &[Vec3::new(8.0, 0.0, 50.0)]).unwrap();
    let high = high.unwrap();
    let rim6: Vec<Vec3> = rim_at(50.0).into_iter().map(|p| Vec3::new(8.0 + p.x * 0.6, p.y * 0.6, 50.0)).collect();
    for orders in [[Continuity::G1; 2], [Continuity::G2; 2], [Continuity::G3; 2]] {
        let made = blend_between(&low, &rim_at(30.0), &high, &rim6, orders, [0.0, 0.0], None, None, 41, false);
        let (_, gap) = made.unwrap_or_else(|e| panic!("{orders:?}: {e:?}"));
        assert!(gap < 1e-3, "{orders:?}: {gap}");
    }
}

/// The solid of tangency-labs/solidcore#3458's script: a radius-25 cylinder over z in [-20, 0] and a
/// radius-15 one over [40, 60], the upper one's bottom rim blended to the lower one's top rim at
/// `orders` and `crown` (the script asks for [`SCRIPT_CROWN`]), stitched into one closed solid when
/// `stitch`.
const SCRIPT_CROWN: [f64; 2] = [3.0, 2.43];

fn blended_cylinders(orders: [Continuity; 2], crown: [f64; 2], stitch: bool) -> Body {
    let low = cylinder(Vec3::new(0.0, 0.0, -20.0), Vec3::Z, 25.0, 20.0).unwrap();
    let high = cylinder(Vec3::new(0.0, 0.0, 40.0), Vec3::Z, 15.0, 20.0).unwrap();
    let (made, _) =
        blend_between(&high, &[Vec3::new(-15.0, 0.0, 40.0)], &low, &[Vec3::new(-25.0, 0.0, 0.0)], orders, crown, None, None, 41, stitch).unwrap();
    made
}

#[test]
fn a_blend_between_closed_rims_has_no_crease_along_its_seam() {
    // Round two closed rims the stations close on themselves, and the face's two sides of its
    // seam (its first and last stations) are one surface: the same tangent plane on both. The
    // fit holds the derivatives along the rims equal at the two ends as equations, so the
    // normals there differ by rounding only (sine of the angle under 1e-10, where an open fit
    // left 1.2e-3 rad between them).
    for orders in [[Continuity::G0; 2], [Continuity::G1; 2], [Continuity::G2; 2]] {
        let made = blended_cylinders(orders, SCRIPT_CROWN, false);
        let (surf, [[u0, u1], [v0, v1]]) = the_face(&made).unwrap();
        for k in 0..=8 {
            let v = v0 + (v1 - v0) * f64::from(k) / 8.0;
            let normal = |u: f64| {
                let (_, du, dv) = surf.derivs(u, v).unwrap();
                du.cross(dv).normalized().unwrap()
            };
            // the seam's two sides start and end on the same control row: one point
            assert_eq!(surf.point([u0, v]), surf.point([u1, v]), "{orders:?}: the seam opens at v = {v}");
            let crease = normal(u0).cross(normal(u1)).len();
            assert!(crease < 1e-10, "{orders:?}: the seam bends by {crease} rad at v = {v}");
        }
    }
}

#[test]
fn the_solid_of_two_cylinders_joined_by_a_blend_shells() {
    // Every face moved 3 inward: the cavity repeats the solid's 5 faces, 7 edges and 4
    // vertices; open at the top, the top face is a ring from radius 12 to 15 instead of a disc
    // and a cap of the cavity.
    //
    // Volumes by the divergence theorem with F = (0, 0, z), piece by piece, from the blend's
    // B-spline (Gauss-Legendre per knot span; orders 16 and 24 agree to 1e-6 mm3): the solid
    // 20 pi 25^2 + 20 pi 15^2 + the region inside the blend, 104346.289514; the cavity, every
    // face 3 inward (cylinders r 22 over [-17, 0] and r 12 over [40, 57], the blend's offset
    // S - 3 n over the same parameters), 70165.942267, and 3 pi 12^2 more open at the top.
    // The kernel's offset of the blend is a fitted surface: 1e-5 of the volume (0.34 mm3) is
    // what a fit 3e-5 mm off would move over the cavity's area of about 10,000 mm2.
    let solid = blended_cylinders([Continuity::G1; 2], SCRIPT_CROWN, true);
    assert_eq!((solid.face_count(), solid.edge_count(), solid.vertex_count()), (5, 7, 4));
    for (open, faces, want) in [(vec![], 10, 34180.347247), (vec![Vec3::new(0.0, 0.0, 60.0)], 9, 32823.179221)] {
        let shelled = crate::shell(&solid, &open, 3.0).unwrap_or_else(|e| panic!("open at {open:?}: {e}"));
        assert_eq!((shelled.face_count(), shelled.edge_count(), shelled.vertex_count()), (faces, 14, 8), "open at {open:?}");
        let volume = shelled.volume_at(1e-6).unwrap();
        assert!((volume - want).abs() < 1e-5 * want, "open at {open:?}: volume {volume}, {want} by the divergence theorem");
    }
    // The script's other settings: a G2 blend, and one without crown. Each shells to the same
    // faces, edges and vertices, and the solid also grows outward, every face moved 3 out with
    // the same neighbours (the offset there refused the crease as a seam that opens).
    for (orders, crown) in [([Continuity::G2; 2], SCRIPT_CROWN), ([Continuity::G1; 2], [0.0, 0.0])] {
        let solid = blended_cylinders(orders, crown, true);
        assert_eq!((solid.face_count(), solid.edge_count(), solid.vertex_count()), (5, 7, 4), "{orders:?} {crown:?}");
        let shelled = crate::shell(&solid, &[], 3.0).unwrap_or_else(|e| panic!("{orders:?} {crown:?}: {e}"));
        assert_eq!((shelled.face_count(), shelled.edge_count(), shelled.vertex_count()), (10, 14, 8), "{orders:?} {crown:?}");
    }
    let grown = crate::offset_solid(&solid, 3.0, false).unwrap_or_else(|e| panic!("outward: {e}"));
    assert_eq!((grown.face_count(), grown.edge_count(), grown.vertex_count()), (5, 7, 4), "outward");
}

/// A block whose top outline has a 0.019 mm edge between two long ones (#35276): picking the two
/// long edges only is refused with the two picks named, the gap measured and the edge between
/// them pointed out; picking that edge too chains all three.
#[test]
fn picked_edges_that_stop_short_name_the_gap_and_the_edge_between() {
    use solidcore_record::{Loop2, Plane, Region2, Vec2};
    let pts = [(0.0, 0.0), (40.0, 0.0), (40.0, 10.0), (20.019, 12.0), (20.0, 12.0), (0.0, 10.0)].map(|(x, y)| Vec2::new(x, y));
    let block = crate::extrude(&Plane::XY, &[Region2 { outer: Loop2::polygon(&pts), holes: vec![] }], 0.0, 5.0).unwrap().remove(0);
    let (left, right, tiny) = (Vec3::new(10.0, 11.0, 5.0), Vec3::new(30.0095, 11.0, 5.0), Vec3::new(20.0095, 12.0, 5.0));
    let Err(e) = chain(&block, &[left, right]) else { panic!("two edges 0.019 mm apart were chained") };
    assert_eq!(
        e.to_string(),
        "invalid input: the picked edges do not run on from one another: picked edges 1 and 2 (numbered from 1 in the order picked) end 0.019 mm apart; the body's edge between them is not picked: pick it too to join them"
    );
    // The pick numbers follow the order picked, the first pick of an edge given twice included.
    let Err(e) = chain(&block, &[right, right, left]) else { panic!("picks that do not run on were chained") };
    assert!(e.to_string().contains("picked edges 1 and 3 (numbered from 1 in the order picked) end 0.019 mm apart"), "{e}");
    assert_eq!(chain(&block, &[left, tiny, right]).unwrap().len(), 3);
}

/// Three picked edges that meet at one corner of a cube fork there: two run on through the corner
/// and the third starts at it. That is not a gap: no two of them end apart, and the refusal names
/// the third pick, not a distance.
#[test]
fn a_picked_edge_starting_at_a_corner_the_others_pass_through_is_named_as_a_fork() {
    use solidcore_record::{Loop2, Plane, Region2, Vec2};
    let pts = [(0.0, 0.0), (10.0, 0.0), (10.0, 10.0), (0.0, 10.0)].map(|(x, y)| Vec2::new(x, y));
    let cube = crate::extrude(&Plane::XY, &[Region2 { outer: Loop2::polygon(&pts), holes: vec![] }], 0.0, 10.0).unwrap().remove(0);
    let (along_x, along_y, upright) = (Vec3::new(5.0, 0.0, 10.0), Vec3::new(0.0, 5.0, 10.0), Vec3::new(0.0, 0.0, 5.0));
    let Err(e) = chain(&cube, &[along_x, along_y, upright]) else { panic!("three edges at one corner were chained") };
    assert_eq!(
        e.to_string(),
        "invalid input: the picked edges do not run on from one another: picked edge 3 (numbered from 1 in the order picked) forks off at a corner where two of the others already meet"
    );
}

/// A planar sheet `[0, 20] x [0, 20]` lying in `z = height`.
fn flat_square_sheet(height: f64) -> Body {
    let points = [Vec3::new(0.0, 0.0, height), Vec3::new(20.0, 0.0, height), Vec3::new(0.0, 20.0, height), Vec3::new(20.0, 20.0, height)];
    let knots = [vec![0.0, 0.0, 1.0, 1.0], vec![0.0, 0.0, 1.0, 1.0]];
    crate::surfaces::tensor_sheet(&NurbsSurface::new([1, 1], knots, &points, &[1.0; 4]).unwrap()).unwrap()
}

/// A planar annular sector in `z = height` between radii `r_in` and `r_out`, sweeping `[-2π/3, 2π/3]`
/// (240° about the origin, built from three exact 80° rational quadratic circular arcs).
fn annular_c_sheet(r_in: f64, r_out: f64, height: f64) -> Body {
    let start = -2.0 * std::f64::consts::FRAC_PI_3;
    let span = 4.0 * std::f64::consts::FRAC_PI_3 / 3.0;
    let half = 0.5 * span;
    let w_mid = half.det_cos();
    let mut arc_xy = Vec::new();
    let mut arc_w = Vec::new();
    for seg in 0..3 {
        let a0 = start + f64::from(seg) * span;
        let a1 = a0 + span;
        let am = a0 + half;
        if seg == 0 {
            arc_xy.push((a0.det_cos(), a0.det_sin()));
            arc_w.push(1.0);
        }
        arc_xy.push((am.det_cos() / w_mid, am.det_sin() / w_mid));
        arc_w.push(w_mid);
        arc_xy.push((a1.det_cos(), a1.det_sin()));
        arc_w.push(1.0);
    }
    let mut points = Vec::new();
    let mut weights = Vec::new();
    for r in [r_in, r_out] {
        for (&(cx, cy), &w) in arc_xy.iter().zip(&arc_w) {
            points.push(Vec3::new(r * cx, r * cy, height));
            weights.push(w);
        }
    }
    let knots_u = vec![0.0, 0.0, 0.0, 1.0 / 3.0, 1.0 / 3.0, 2.0 / 3.0, 2.0 / 3.0, 1.0, 1.0, 1.0];
    let knots_v = vec![0.0, 0.0, 1.0, 1.0];
    crate::surfaces::tensor_sheet(&NurbsSurface::new([2, 1], [knots_u, knots_v], &points, &weights).unwrap()).unwrap()
}

/// Issue #35702: two parallel horizontal planar sheets offset purely along their normal (`z = 0`
/// and `z = 10`) have `mid_b - mid_a ∥ n`, yet each sheet's `x = 20` boundary has an unambiguous
/// outward direction `(+1, 0, 0)`. Blending them without `align` must succeed and produce the
/// exact cubic C-blend leaving both sheets outward along `+x`.
#[test]
fn a_blend_between_parallel_offset_sheets_leaves_each_outward() {
    let low = flat_square_sheet(0.0);
    let high = flat_square_sheet(10.0);
    let (made, gap) = blend_between(
        &low,
        &[Vec3::new(20.0, 10.0, 0.0)],
        &high,
        &[Vec3::new(20.0, 10.0, 10.0)],
        [Continuity::G1; 2],
        [0.0, 0.0],
        None,
        None,
        9,
        false,
    )
    .unwrap();
    assert!(gap < 1e-9, "straight rims stay on the sheets: {gap}");
    // Exact cubic Bézier cross-section in (x, z): (20, 0), (20 + 10/9, 0), (20 + 10/9, 10), (20, 10).
    let control = [(20.0, 0.0), (20.0 + 10.0 / 9.0, 0.0), (20.0 + 10.0 / 9.0, 10.0), (20.0, 10.0)];
    let bezier = |t: f64| {
        let w = [(1.0 - t).det_powi(3), 3.0 * t * (1.0 - t).det_powi(2), 3.0 * t * t * (1.0 - t), t.det_powi(3)];
        control.iter().zip(w).fold((0.0, 0.0), |(x, z), ((cx, cz), w)| (x + cx * w, z + cz * w))
    };
    let across = 11;
    for row in sample_grid(&made, 9, across).unwrap() {
        for (j, p) in row.iter().enumerate() {
            let (x, z) = bezier(j as f64 / (across - 1) as f64);
            assert!((p.x - x).abs() < 1e-9 && (p.z - z).abs() < 1e-9, "at v = {j}/{}: {p:?} vs ({x}, {z})", across - 1);
        }
    }
    let (sewn, _) = blend_between(
        &low,
        &[Vec3::new(20.0, 10.0, 0.0)],
        &high,
        &[Vec3::new(20.0, 10.0, 10.0)],
        [Continuity::G1; 2],
        [0.0, 0.0],
        None,
        None,
        9,
        true,
    )
    .unwrap();
    assert_eq!(sewn.face_count(), 3);
}

/// Issue #35702: two 240° C-shaped annular sheets whose local outward boundary normal turns 120°
/// past `mid_b - mid_a` on both ends. Every station must leave strictly outward from its sheet
/// (radially outward from the inner sheet, radially inward from the outer sheet) with no sign flip.
#[test]
fn a_blend_between_curved_c_chains_leaves_outward_without_flipping() {
    let inner = annular_c_sheet(5.0, 10.0, 0.0);
    let outer = annular_c_sheet(15.0, 20.0, 5.0);
    for orders in [[Continuity::G1; 2], [Continuity::G2; 2]] {
        let (made, gap) =
            blend_between(&inner, &[Vec3::new(10.0, 0.0, 0.0)], &outer, &[Vec3::new(15.0, 0.0, 5.0)], orders, [0.0, 0.0], None, None, 33, false)
                .unwrap();
        assert!(gap < 1e-3, "{orders:?}: boundary stays on the arcs: {gap}");
        let (surf, [[u0, u1], [v0, v1]]) = the_face(&made).unwrap();
        for i in 0..=32 {
            let u = u0 + (u1 - u0) * f64::from(i) / 32.0;
            for (label, v) in [("start", v0), ("end", v1)] {
                let (p, _, sv) = surf.derivs(u, v).unwrap();
                let radial = Vec3::new(p.x, p.y, 0.0).normalized().unwrap();
                let dir = sv.normalized().unwrap();
                assert!(
                    dir.dot(radial) > 0.999 && dir.z.abs() < 1e-4,
                    "{orders:?} {label} at u={u:.3}, p={p:?}: tangent {dir:?} flipped relative to radial {radial:?}"
                );
            }
        }
        for row in sample_grid(&made, 33, 9).unwrap() {
            for p in row {
                let r = p.x.det_hypot(p.y);
                assert!((10.0 - 1e-2..=15.0 + 1e-2).contains(&r), "{orders:?}: blend folded outside [10, 15]: r={r} at {p:?}");
            }
        }
    }
}

/// Issue #35702: two concentric closed planar rings in the same plane (`z = 0`) share the exact
/// same centroid (`mid_a == mid_b == (0, 0, 0)`), yet each rim has a well-defined radial outward
/// direction. Blending without `align` must build the flat annulus between them.
#[test]
fn a_blend_between_concentric_planar_rings_builds_the_annulus() {
    let inner_cyl = cylinder(Vec3::new(0.0, 0.0, -5.0), Vec3::Z, 10.0, 5.0).unwrap();
    let (inner_discs, _) = crate::surfaces::unstitch(&inner_cyl, &[Vec3::new(0.0, 0.0, 0.0)]).unwrap();
    let inner_disc = &inner_discs[0];
    let outer_cyl = cylinder(Vec3::new(0.0, 0.0, -5.0), Vec3::Z, 20.0, 5.0).unwrap();
    let hole_cyl = cylinder(Vec3::new(0.0, 0.0, -10.0), Vec3::Z, 15.0, 20.0).unwrap();
    let outer_tube = crate::boolean(&outer_cyl, &hole_cyl, crate::BoolOp::Cut).unwrap().unwrap();
    let (outer_rings, _) = crate::surfaces::unstitch(&outer_tube, &[Vec3::new(17.5, 0.0, 0.0)]).unwrap();
    let outer_ring = &outer_rings[0];
    let ring_picks = |r: f64| -> Vec<Vec3> {
        (0..8).map(|k| f64::from(k) * std::f64::consts::FRAC_PI_4 + 0.1).map(|a| Vec3::new(r * a.det_cos(), r * a.det_sin(), 0.0)).collect()
    };
    let (made, gap) =
        blend_between(inner_disc, &ring_picks(10.0), outer_ring, &ring_picks(15.0), [Continuity::G1; 2], [0.0, 0.0], None, None, 65, false).unwrap();
    assert!(gap < 1e-4, "annulus boundary stays on the rims: {gap}");
    for row in sample_grid(&made, 33, 9).unwrap() {
        for p in row {
            let r = p.x.det_hypot(p.y);
            assert!(p.z.abs() < 1e-6 && (10.0 - 1e-3..=15.0 + 1e-3).contains(&r), "off the flat annulus at {p:?} (r={r})");
        }
    }
}

#[test]
fn closed_chain_line_keeps_last_edge_parameter_at_seam() {
    // 1. ChainLine::of stores the last edge's own end parameter on the closing sample.
    let cyl = cylinder(Vec3::ZERO, Vec3::Z, 10.0, 20.0).unwrap();
    let top = face_at(&cyl, Vec3::new(0.0, 0.0, 20.0));
    let loop_chain = loop_of(&cyl, top);
    let built = ChainLine::of(&cyl, &loop_chain).unwrap();
    assert!(built.closed);
    let prev = built.samples[built.samples.len() - 2];
    let closing = built.samples[built.samples.len() - 1];
    assert_eq!(closing.edge, prev.edge);
    assert_eq!(closing.t, prev.t);

    // 2. Two half-circle edges with distinct intervals [0, pi] and [pi, 2*pi] and a small
    // closing gap (> 1e-12): evaluating at the seam must never interpolate t backwards from
    // 2*pi toward 0 on the last edge.
    let circle = solidcore_record::brep::Curve::Circle {
        frame: solidcore_record::brep::Frame { origin: [0.0, 0.0, 0.0], x_axis: [1.0, 0.0, 0.0], y_axis: [0.0, 1.0, 0.0] },
        radius: 1.0,
    };
    let pi = std::f64::consts::PI;
    let tau = std::f64::consts::TAU;
    let c0 = ExactCurve::read(&circle).unwrap();
    let c1 = ExactCurve::read(&circle).unwrap();
    let gap = 1e-5;
    let p_start = Vec3::new(1.0, 0.0, 0.0);
    let p_mid = Vec3::new(-1.0, 0.0, 0.0);
    let p_end = Vec3::new(1.0, -gap, 0.0);
    let line = ChainLine {
        curves: vec![(c0, [0.0, pi]), (c1, [pi, tau])],
        samples: vec![
            Sample { p: p_start, s: 0.0, edge: 0, t: 0.0 },
            Sample { p: p_mid, s: pi, edge: 0, t: pi },
            Sample { p: p_mid, s: pi, edge: 1, t: pi },
            Sample { p: p_end, s: tau - gap, edge: 1, t: tau - gap },
            Sample { p: p_start, s: tau, edge: 1, t: tau - gap },
        ],
        closed: true,
    };
    let st = line.at(tau - 0.5 * gap).unwrap();
    assert_eq!(st.edge, 1);
    assert!(st.p.dist(p_start) < 1e-4, "seam teleported to {:?}", st.p);
    let (_, dist) = line.nearest_with_distance(Vec3::new(1.0, -0.5 * gap, 0.0));
    assert!(dist.unwrap() < 1e-4, "unexpected seam distance: {dist:?}");

    // 3. Single closed circular edge with interval [0, 2*pi - gap] and a closing sample at
    // p_start: nearest-point refinement on the closing window must measure against both the
    // end parameter and the start seam endpoint.
    let single_curve = ExactCurve::read(&circle).unwrap();
    let single_end = single_curve.point(tau - gap).unwrap();
    let single = ChainLine {
        curves: vec![(single_curve, [0.0, tau - gap])],
        samples: vec![
            Sample { p: p_start, s: 0.0, edge: 0, t: 0.0 },
            Sample { p: p_mid, s: pi, edge: 0, t: pi },
            Sample { p: single_end, s: tau - gap, edge: 0, t: tau - gap },
            Sample { p: p_start, s: tau, edge: 0, t: tau - gap },
        ],
        closed: true,
    };
    let seam_gap = p_start.dist(single_end);
    let q_start = p_start + (single_end - p_start) * 0.25;
    let (_, d_start) = single.nearest_with_distance(q_start);
    assert!(d_start.is_some_and(|d| (d - 0.25 * seam_gap).abs() < 1e-9), "expected ~0.25 * {seam_gap}, got {d_start:?}");
    let q_end = p_start + (single_end - p_start) * 0.75;
    let (_, d_end) = single.nearest_with_distance(q_end);
    assert!(d_end.is_some_and(|d| (d - 0.25 * seam_gap).abs() < 1e-9), "expected ~0.25 * {seam_gap}, got {d_end:?}");
}

#[test]
fn support_station_does_not_permanently_shrink_walk_step() {
    let cyl = cylinder(Vec3::ZERO, Vec3::Z, 10.0, 20.0).unwrap();
    let f = face_at(&cyl, Vec3::new(10.0, 0.0, 10.0));
    let mut support = Support::of(cyl.record(), f, 100.0).unwrap();
    let orig_range = support.range;
    let mut walk = Walk::new(100.0);
    let initial_step = walk.step;
    assert!((initial_step - 0.1).abs() < 1e-12, "{initial_step}");

    // Narrow v-range forces pick(h) to shrink `h` several times for this station.
    support.range[1] = (0.0, 0.01);
    let down = |_n: Vec3| Ok(Vec3::new(0.0, 0.0, -1.0));
    let (near_corner, _) = support.station(Vec3::new(10.0, 0.0, 0.005), &down, &mut walk, true).unwrap();
    assert!(near_corner.bend.is_finite() && near_corner.bend_change.is_finite());
    assert_eq!(walk.step, initial_step, "walk.step must remain local per station");

    // Subsequent interior station still uses the initial step and reads exact cylinder curvature.
    support.range = orig_range;
    let around = |_n: Vec3| Ok(Vec3::new(0.0, 1.0, 0.0));
    let (interior, _) = support.station(Vec3::new(10.0, 0.0, 10.0), &around, &mut walk, true).unwrap();
    assert!((interior.bend - Vec3::new(-0.1, 0.0, 0.0)).len() < 1e-5, "{:?}", interior.bend);
    assert!(interior.bend_change.is_finite() && (interior.bend_change - Vec3::new(0.0, -0.01, 0.0)).len() < 1e-4, "{:?}", interior.bend_change);
    assert_eq!(walk.step, initial_step);
}

/// A planar sheet `[x0, x1] x [0, 20]` lying in `z = height`.
fn flat_sheet(x0: f64, x1: f64, height: f64) -> Body {
    let points = [Vec3::new(x0, 0.0, height), Vec3::new(x1, 0.0, height), Vec3::new(x0, 20.0, height), Vec3::new(x1, 20.0, height)];
    let knots = [vec![0.0, 0.0, 1.0, 1.0], vec![0.0, 0.0, 1.0, 1.0]];
    crate::surfaces::tensor_sheet(&NurbsSurface::new([1, 1], knots, &points, &[1.0; 4]).unwrap()).unwrap()
}

/// The unaligned blend from the `x = 20` edge of `[0, 20]²` at `z = 0` to the `x = 5` edge of
/// `[-15, 5] x [0, 20]` at `z = 10`, with the outward frames refusing as `refusal` says (none: they
/// build), and the least and greatest `x` it reaches.
fn over_the_sheet_blend(refusal: Option<KernelError>) -> Result<(f64, f64)> {
    REFUSE_OUTWARD.with(|r| *r.borrow_mut() = refusal);
    let made = blend_between(
        &flat_sheet(0.0, 20.0, 0.0),
        &[Vec3::new(20.0, 10.0, 0.0)],
        &flat_sheet(-15.0, 5.0, 10.0),
        &[Vec3::new(5.0, 10.0, 10.0)],
        [Continuity::G1; 2],
        [0.0, 0.0],
        None,
        None,
        9,
        false,
    );
    REFUSE_OUTWARD.with(|r| *r.borrow_mut() = None);
    let (made, _) = made?;
    let xs: Vec<f64> = sample_grid(&made, 9, 11)?.into_iter().flatten().map(|p| p.x).collect();
    Ok((xs.iter().copied().fold(f64::INFINITY, f64::min), xs.iter().copied().fold(f64::NEG_INFINITY, f64::max)))
}

/// #35842 review: whatever the outward frames refuse, an unaligned blend falls back to the frames
/// main built it from, so nothing main built becomes a refusal. Here the second sheet's edge lies
/// over the first: main's direction from the first chain's middle (20, 10, 0) to the second's
/// (5, 10, 10) projects to -x on the first sheet, so main's blend leaves it back over itself and
/// stays within x 5 to 20 (0.69.0 built it there: x 5 to 20, 362.6088 mm²). The outward frames
/// leave the first sheet along +x, past x = 20. A stop is not a refusal: it stops the blend.
#[test]
fn an_unaligned_blend_the_outward_frames_refuse_builds_on_mains_frames() {
    let (low, high) = over_the_sheet_blend(None).unwrap();
    assert!(high > 20.0 + 0.1 && low > 5.0 - 1e-9, "outward from both sheets: x {low} to {high}");
    let (low, high) = over_the_sheet_blend(Some(KernelError::Failed("refused".into()))).unwrap();
    assert!(low > 5.0 - 1e-9 && high < 20.0 + 1e-9, "main's frames, back over the first sheet: x {low} to {high}");
    let stopped = over_the_sheet_blend(Some(KernelError::Stopped("blend: cancelled".into())));
    assert!(matches!(stopped, Err(KernelError::Stopped(_))), "{stopped:?}");
}
