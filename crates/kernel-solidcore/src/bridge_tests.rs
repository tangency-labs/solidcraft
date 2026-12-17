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
    let gap = boundary_gap(&sheet, &rim, false, &even(5)).unwrap();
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
fn a_blend_too_coarse_for_its_rims_is_rebuilt_until_its_boundary_lies_on_them() {
    // Five stations round a closed radius-10 rim are four points of it: the cubic through them
    // strays from the circle by tenths of a millimetre, so the blend takes more stations.
    let low = open_tube(0.0, 0.0, 30.0);
    let high = open_tube(40.0, 0.0, 40.0);
    let (made, gap) = blend_between(&low, &rim_at(30.0), &high, &rim_at(40.0), [Continuity::G1; 2], [0.0, 0.0], None, None, 5, false).unwrap();
    assert!(gap <= BLEND_FIT, "the boundary lies on the rims: {gap}");
    for row in sample_grid(&made, 33, 9).unwrap() {
        for p in row {
            assert!((Vec3::new(p.x, p.y, 0.0).len() - 10.0).abs() < 2.0 * BLEND_FIT, "off the wall at {p:?}");
        }
    }
}

#[test]
fn stations_spread_evenly_along_chains_that_never_turn_and_bunch_gradually_where_they_do() {
    for count in [2, 5, 41, 641] {
        let flat = station_fractions(&[0.0; TURN_INTERVALS], count);
        assert_eq!(flat.len(), count);
        for (f, e) in flat.iter().zip(even(count)) {
            assert!((f - e).abs() < 1e-12, "{count} stations: {f} against {e}");
        }
    }
    // One sharp turn a twentieth of the way along: the stations crowd round it, no gap between
    // them grows past twice the even one, and neighbouring gaps differ by at most a quarter.
    let mut turn = vec![0.0; TURN_INTERVALS];
    turn[51] = std::f64::consts::FRAC_PI_2;
    let placed = station_fractions(&turn, 41);
    assert_eq!((placed.len(), placed.first().copied(), placed.last().copied()), (41, Some(0.0), Some(1.0)));
    for w in placed.windows(2) {
        assert!(w[1] > w[0], "rising: {placed:?}");
        assert!(w[1] - w[0] <= 2.0 / 40.0 + 1e-12, "a gap of {} in {placed:?}", w[1] - w[0]);
    }
    let near = placed.iter().filter(|f| (**f - 0.05).abs() < 0.05).count();
    assert!(near >= 10, "{near} stations within 0.05 of the turn, 4 when even: {placed:?}");
    let gaps: Vec<f64> = placed.windows(2).map(|w| w[1] - w[0]).collect();
    for g in gaps.windows(2) {
        assert!(g[1] <= 1.25 * g[0] && g[0] <= 1.25 * g[1], "neighbouring gaps {g:?} in {placed:?}");
    }
}

#[test]
fn breaks_become_stations_with_room_either_side() {
    let flat = even(41);
    assert_eq!(with_breaks(&flat, &[]), (flat.clone(), vec![]));
    let (params, breaks) = with_breaks(&flat, &[0.3, 0.3 + 1e-4, 0.511, 0.001]);
    assert_eq!(breaks.iter().map(|b| params[*b]).collect::<Vec<_>>(), vec![0.3, 0.511]);
    assert_eq!((params.first().copied(), params.last().copied()), (Some(0.0), Some(1.0)));
    assert!(params.windows(2).all(|w| w[1] > w[0]), "rising: {params:?}");
    let ends: Vec<usize> = std::iter::once(0).chain(breaks.iter().copied()).chain(std::iter::once(params.len() - 1)).collect();
    assert!(ends.windows(2).all(|w| w[1] >= w[0] + 3), "four stations a stretch: {ends:?}");
    // The station at 0.5 moves to 0.511 and its neighbours stretch with it: the spacing stays even
    // to within a tenth, where dropping it left a gap half the size of the one beside it.
    assert_eq!(params.len(), 41);
    let gaps: Vec<f64> = params.windows(2).map(|w| w[1] - w[0]).collect();
    assert!(gaps.windows(2).all(|g| g[1] <= 1.1 * g[0] && g[0] <= 1.1 * g[1]), "{gaps:?}");
}

#[test]
fn a_cubic_free_to_change_its_bend_at_joints_follows_a_path_through_them() {
    // 10 mm straight, a quarter circle of radius 1, 10 mm straight: the bend jumps at both joints.
    let quarter = std::f64::consts::FRAC_PI_2;
    let total = 20.0 + quarter;
    let at = |f: f64| -> [f64; 3] {
        let s = f * total;
        if s <= 10.0 {
            [s, 0.0, 0.0]
        } else if s <= 10.0 + quarter {
            [10.0 + (s - 10.0).det_sin(), 1.0 - (s - 10.0).det_cos(), 0.0]
        } else {
            [11.0, 1.0 + s - 10.0 - quarter, 0.0]
        }
    };
    let gap = |p: [f64; 3], q: [f64; 3]| Vec3::new(p[0] - q[0], p[1] - q[1], p[2] - q[2]).len();
    let miss = |c: &CurveN<3>| (0..=4000).map(|i| f64::from(i) / 4000.0).map(|f| gap(c.eval(f).unwrap().0, at(f))).fold(0.0, f64::max);
    let flat = even(21);
    let smooth = CurveN::<3>::interpolate(&flat, &flat.iter().map(|f| at(*f)).collect::<Vec<_>>(), 3).unwrap();
    let (params, breaks) = with_breaks(&flat, &[10.0 / total, (10.0 + quarter) / total]);
    assert_eq!(breaks.len(), 2);
    let broken = piecewise_cubic(&params, &params.iter().map(|f| at(*f)).collect::<Vec<_>>(), &breaks).unwrap();
    let (smooth_miss, broken_miss) = (miss(&smooth), miss(&broken));
    assert!(broken_miss < smooth_miss / 10.0, "{broken_miss} on {} stations, {smooth_miss} on 21 without breaks", params.len());
    for &b in &breaks {
        let (l, r) = (broken.eval(params[b] - 1e-9).unwrap().1, broken.eval(params[b] + 1e-9).unwrap().1);
        assert!(gap(l, r) < 1e-6 * total, "one slope at the joint: {l:?} against {r:?}");
    }
}

#[test]
fn a_blend_between_rounded_corners_places_its_stations_at_the_corners() {
    // Two boxes, each with its top end edge rounded (radius 1), facing across a 10 mm gap. Each
    // chain runs 39 mm along the top, a quarter circle 1.6 mm long, then 9 mm down the end. With
    // a station on each joint the blend fits its chains on 75 control points along: the stations
    // thin out gradually from the corners, one doubling more than packing them there (43).
    let low = crate::fillet(&box_solid(Vec3::ZERO, Vec3::new(40.0, 10.0, 10.0)).unwrap(), &[Vec3::new(40.0, 5.0, 10.0)], 1.0).unwrap();
    let high =
        crate::fillet(&box_solid(Vec3::new(0.0, 20.0, 5.0), Vec3::new(40.0, 30.0, 15.0)).unwrap(), &[Vec3::new(40.0, 25.0, 15.0)], 1.0).unwrap();
    let corner = 1.0 - std::f64::consts::FRAC_1_SQRT_2;
    let picks_low = [Vec3::new(20.0, 10.0, 10.0), Vec3::new(40.0 - corner, 10.0, 10.0 - corner), Vec3::new(40.0, 10.0, 5.0)];
    let picks_high = [Vec3::new(20.0, 20.0, 15.0), Vec3::new(40.0 - corner, 20.0, 15.0 - corner), Vec3::new(40.0, 20.0, 10.0)];
    let (made, gap) = blend_between(&low, &picks_low, &high, &picks_high, [Continuity::G1; 2], [0.0, 0.0], None, None, 9, false).unwrap();
    assert!(gap <= BLEND_FIT, "the boundary lies on the chains: {gap}");
    let r = made.record();
    let Some(solidcore_record::brep::Surface::Spline { points, .. }) = r.faces.first().map(|f| &f.surface) else {
        panic!("the blend is no B-spline")
    };
    assert!(points.len() <= 78, "{} control points along it", points.len());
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

/// `n` points along `f` over [0, 1].
fn path(n: usize, f: impl Fn(f64) -> Vec3) -> Vec<Vec3> {
    (0..n).map(|i| f(i as f64 / (n - 1) as f64)).collect()
}

/// The point a fraction `f` of the way along the polyline `p` by arclength, and the direction
/// the polyline runs there.
fn along_polyline(p: &[Vec3], f: f64) -> (Vec3, Vec3) {
    let s: Vec<f64> = std::iter::once(0.0).chain(p.windows(2).scan(0.0, |s, w| Some(*s + w[0].dist(w[1])).inspect(|x| *s = *x))).collect();
    let at = |f: f64| {
        let target = f.clamp(0.0, 1.0) * s[s.len() - 1];
        let k = s.partition_point(|x| *x < target).clamp(1, p.len() - 1);
        p[k - 1] + (p[k] - p[k - 1]) * ((target - s[k - 1]) / (s[k] - s[k - 1]))
    };
    (at(f), (at(f + 1e-4) - at(f - 1e-4)).normalized().unwrap())
}

/// How far each pair's chord leans off square to the chains' mean direction, in degrees, with
/// the mean arclength of the pair.
fn leans(a: &[Vec3], b: &[Vec3], pairs: &[[f64; 2]]) -> Vec<(f64, f64)> {
    let length = |p: &[Vec3]| p.windows(2).map(|w| w[0].dist(w[1])).sum::<f64>();
    let (la, lb) = (length(a), length(b));
    pairs
        .iter()
        .map(|[fa, fb]| {
            let ((pa, ta), (pb, tb)) = (along_polyline(a, *fa), along_polyline(b, *fb));
            let chord = pb - pa;
            let off = chord.dot((ta + tb).normalized().unwrap()) / chord.len();
            (0.5 * (fa * la + fb * lb), off.clamp(-1.0, 1.0).det_asin().to_degrees().abs())
        })
        .collect()
}

#[test]
fn square_pairs_meet_straight_across_and_pin_the_ends() {
    // Two parallel lines 3 apart, the second starting 5 before the first and ending 2 short of it
    // (and the same with the two swapped): away from the ends the pairs run straight across,
    // within the run-outs of three times each overhang they swing to pair the ends.
    let a = path(2049, |f| Vec3::new(100.0 * f, 0.0, 0.0));
    let b = path(2049, |f| Vec3::new(-5.0 + 103.0 * f, 3.0, 0.0));
    for (a, b) in [(&a, &b), (&b, &a)] {
        let pairs = square_pairing(a, b).unwrap().pairs(&even(41)).unwrap().0;
        assert_eq!((pairs[0], pairs[40]), ([0.0, 0.0], [1.0, 1.0]), "the ends pair");
        assert!(pairs.windows(2).all(|w| w[1][0] > w[0][0] && w[1][1] > w[0][1]), "both chains' fractions rise strictly: {pairs:?}");
        let total = 0.5 * (100.0 + 103.0);
        for (m, lean) in leans(a, b, &pairs) {
            if m > 15.0 && m < total - 6.0 {
                assert!(lean < 1e-6, "square across at {m}: {lean}° off");
            }
        }
    }
}

/// A line, and 3 beside it one that climbs 2 between x = 40 and 44.
fn line_and_step() -> (Vec<Vec3>, Vec<Vec3>) {
    let a = path(2049, |f| Vec3::new(100.0 * f, 0.0, 0.0));
    let b = path(2049, |f| {
        let x = 100.0 * f;
        let u = ((x - 40.0) / 4.0).clamp(0.0, 1.0);
        Vec3::new(x, 3.0, 2.0 * u * u * (3.0 - 2.0 * u))
    });
    (a, b)
}

/// Each pair's chord direction, with where it starts along the first chain.
fn chords(a: &[Vec3], b: &[Vec3], pairs: &[[f64; 2]]) -> Vec<(f64, Vec3)> {
    pairs.iter().map(|[fa, fb]| (along_polyline(a, *fa).0.x, (along_polyline(b, *fb).0 - along_polyline(a, *fa).0).normalized().unwrap())).collect()
}

#[test]
fn square_pairs_leave_a_bend_square_to_it_and_fan_on_the_straight_chain() {
    // The climbing chain bends where the line beside it runs straight, and it is longer, so equal
    // fractions pair points that drift apart along x after the step. Square pairs meet straight
    // across clear of it. Through the climb the chords run nearer square to the climbing chain than
    // to the line, at most 7.5 degrees off it, so the pairs fan out on the line; neighbouring
    // chords lean under 3.5 degrees apart.
    let (a, b) = line_and_step();
    let equal: Vec<[f64; 2]> = even(161).iter().map(|f| [*f; 2]).collect();
    let worst = |pairs: &[[f64; 2]]| leans(&a, &b, pairs).iter().map(|(_, l)| *l).fold(0.0f64, f64::max);
    assert!(worst(&equal) > 2.0, "equal fractions lean after the step: {}°", worst(&equal));
    let pairs = square_pairing(&a, &b).unwrap().pairs(&even(161)).unwrap().0;
    let chords = chords(&a, &b, &pairs);
    let off = |c: Vec3, t: Vec3| c.dot(t).abs().clamp(0.0, 1.0).det_asin().to_degrees();
    let (mut off_line, mut off_climb) = (0.0f64, 0.0f64);
    for ((x, c), [_, fb]) in chords.iter().zip(&pairs) {
        if (x - 42.0).abs() > 6.0 {
            assert!(c.x.abs() < 1e-6, "straight across at x = {x}: chord {c:?}");
        }
        let (pb, tb) = along_polyline(&b, *fb);
        if pb.x > 40.0 && pb.x < 44.0 {
            (off_line, off_climb) = (off_line.max(off(*c, Vec3::X)), off_climb.max(off(*c, tb)));
        }
    }
    assert!(off_climb < 7.5 && off_climb < off_line, "through the climb the chords run {off_climb}° off square to it, {off_line}° to the line");
    let lean = |c: Vec3| c.x.clamp(-1.0, 1.0).det_asin().to_degrees();
    for w in chords.windows(2) {
        assert!((lean(w[0].1) - lean(w[1].1)).abs() < 3.5, "neighbouring chords at x = {} lean {}° and {}°", w[0].0, lean(w[0].1), lean(w[1].1));
    }
}

#[test]
fn square_pairs_take_the_nearest_partner() {
    // Two rims over rounded box ends, each running 9 up the end, a quarter circle of radius 1, then
    // 39 along the top; the second 10 over in y and 5 higher. The end face just past the second's
    // corner turns faster than the first's top, so a chord from that top to the point level with
    // it on the end is square to their spine, 22 long; the nearest partner, straight across, is
    // the rib. Along the tops, clear of the corner, the pairs meet within 0.6 degrees of straight
    // across.
    let rim = |y: f64, top: f64| {
        let quarter = std::f64::consts::FRAC_PI_2;
        path(4097, move |f| {
            let s = f * (48.0 + quarter);
            if s <= 9.0 {
                Vec3::new(40.0, y, top - 10.0 + s)
            } else if s <= 9.0 + quarter {
                Vec3::new(39.0 + (s - 9.0).det_cos(), y, top - 1.0 + (s - 9.0).det_sin())
            } else {
                Vec3::new(39.0 - (s - 9.0 - quarter), y, top)
            }
        })
    };
    let (a, b) = (rim(10.0, 10.0), rim(20.0, 15.0));
    let pairs = square_pairing(&a, &b).expect("the rims pair square").pairs(&even(81)).unwrap().0;
    for (x, c) in chords(&a, &b, &pairs) {
        if x < 25.0 {
            assert!(c.x.abs() < 0.01, "straight across the tops at x = {x}: {c:?}");
        }
    }
}

#[test]
fn the_pairing_finds_where_each_chain_reaches_a_point() {
    // Where either chain of the step pairs reaches a fraction of its length, the measure is where
    // that pair stands: a joint on either chain maps to the station that lands on it.
    let (a, b) = line_and_step();
    let pairing = square_pairing(&a, &b).unwrap();
    let at = even(41);
    let (pairs, _) = pairing.pairs(&at).unwrap();
    for (f, [fa, fb]) in at.iter().zip(&pairs) {
        for (side, g) in [(0, fa), (1, fb)] {
            let back = pairing.measure_at(side, *g).unwrap();
            assert!((back - f).abs() < 1e-9, "chain {side} at {g} maps back to {back}, not {f}");
        }
    }
}

#[test]
fn a_section_leaves_both_faces_within_its_plane() {
    // One face climbs along y at 37 degrees, the other is flat; the chord crosses 2.4 in x and
    // drops 4 to the flat one, square to the mean of the two directions. The section plane square
    // to that mean holds the chord and meets both chains equally far off square; each side leaves its face within it, towards the other,
    // so the cross-section's four control points lie in one plane. A section plane within 30
    // degrees of a chain's direction leaves that side square to its chain instead.
    let (c, s) = (0.8, 0.6);
    let (ta, na, tb, nb) = (Vec3::new(0.0, c, s), Vec3::new(0.0, -s, c), Vec3::new(0.0, 1.0, 0.0), Vec3::new(0.0, 0.0, 1.0));
    let chord = Vec3::new(2.4, 4.0 * s / (1.0 + c), -4.0);
    let normal = (ta + tb).normalized().unwrap();
    assert!(chord.dot(normal).abs() < 1e-12, "the plane holds the chord");
    assert!((chord.dot(ta).abs() - chord.dot(tb).abs()).abs() < 1e-12, "both off square alike");
    let la = section_leave(na, normal, ta, chord).unwrap();
    let lb = section_leave(nb, normal, tb, chord * -1.0).unwrap();
    for (l, n, towards) in [(la, na, chord), (lb, nb, chord * -1.0)] {
        assert!(l.dot(n).abs() < 1e-12 && l.dot(normal).abs() < 1e-12 && l.dot(towards) > 0.0, "{l:?} in the face and the plane, towards the other");
    }
    let (p1, p2) = (la, chord + lb);
    assert!(p2.dot(p1.cross(chord)).abs() < 1e-12, "the control points P0 = 0, {p1:?}, {p2:?}, P3 = {chord:?} lie in one plane");
    let shallow = Vec3::new(0.0, 0.3, 1.0).normalized().unwrap();
    assert!(section_leave(nb, shallow, tb, chord).is_none(), "a plane 17 degrees off the chain leaves square to it");
}

#[test]
fn a_blend_between_rims_of_unequal_length_meets_them_straight_across() {
    // Two boxes 3 apart in x, the second 2 lower and starting 5 further back in y: its rim is
    // 105 long, the first's 100. Past the run-out of three times that overhang each station
    // pairs points level in y, so every cross-section is the same S in the xz plane, chord
    // (3, 0, -2), leaving each top face at speed (1 + 2) chord / 3 (crown 2): both ends then
    // bend at 4 / (3 h^2) with h = chord / 3, which is 12 / 13 per mm, a roll radius of 1.083.
    // The rims may run either way: stations 7 to 33 are clear of a run-out at either end.
    let a = box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(10.0, 100.0, 10.0)).unwrap();
    let b = box_solid(Vec3::new(13.0, -5.0, 0.0), Vec3::new(23.0, 100.0, 8.0)).unwrap();
    let (made, gap) =
        blend_between(&a, &[Vec3::new(10.0, 50.0, 10.0)], &b, &[Vec3::new(13.0, 50.0, 8.0)], [Continuity::G1; 2], [2.0, 2.0], None, None, 41, false)
            .unwrap();
    assert!(gap < 1e-9, "straight rims: {gap}");
    let (surf, [[u0, u1], [v0, v1]]) = the_face(&made).unwrap();
    let want = 12.0 / 13.0;
    for k in 7..=33 {
        let u = u0 + (u1 - u0) * k as f64 / 40.0;
        let (pa, pb) = (surf.point([u, v0]).unwrap(), surf.point([u, v1]).unwrap());
        assert!((pa.y - pb.y).abs() < 1e-6, "station {k} pairs y = {} with y = {}", pa.y, pb.y);
        let (bend_a, bend_b) = (section_at(&made, u).2.len(), section_end_at(&made, u).2.len());
        for bend in [bend_a, bend_b] {
            assert!((bend - want).abs() < 1e-3 * want, "station {k}: the ends bend at {bend_a} and {bend_b} per mm, {want} square across");
        }
    }
}

/// A line, and 3 beside it one that climbs 2 between x = 40 and 41: tighter than the gap.
fn line_and_fold() -> (Vec<Vec3>, Vec<Vec3>) {
    let a = path(2049, |f| Vec3::new(100.0 * f, 0.0, 0.0));
    let b = path(2049, |f| {
        let x = 100.0 * f;
        let u = (x - 40.0).clamp(0.0, 1.0);
        Vec3::new(x, 3.0, 2.0 * u * u * (3.0 - 2.0 * u))
    });
    (a, b)
}

#[test]
fn square_pairs_keep_both_chains_moving_through_a_fold() {
    // A point near the fold's climb has up to four square partners. The pairs run through the
    // middle of the fold with each chain moving at least a quarter as fast as the other, never
    // standing still, and straight across clear of the climbing chain's turning (averaged over
    // 2 gaps) either side of it. Through it they fan out on the line, the line's points past the
    // climb pairing back to its top: up to 40 degrees off the chains' mean direction.
    let (a, b) = line_and_fold();
    let pairs = square_pairing(&a, &b).unwrap().pairs(&even(161)).unwrap().0;
    let length = |p: &[Vec3]| p.windows(2).map(|w| w[0].dist(w[1])).sum::<f64>();
    let (la, lb) = (length(&a), length(&b));
    for w in pairs.windows(2) {
        let (da, db) = ((w[1][0] - w[0][0]) * la, (w[1][1] - w[0][1]) * lb);
        assert!(da > 0.0 && db > 0.0 && da.min(db) > 0.24 * da.max(db), "both chains move: {da} and {db}");
    }
    for ((_, lean), [fa, _]) in leans(&a, &b, &pairs).iter().zip(&pairs) {
        let x = 100.0 * fa;
        let most = if (x - 42.5).abs() > 7.5 { 1e-6 } else { 40.0 };
        assert!(*lean < most, "at x = {x}: {lean}° off square");
    }
}

#[test]
fn a_straight_chain_leaves_in_order_opposite_a_fold() {
    // Opposite the fold the line's stations bunch while the chords swing fast. Each side leaves its
    // face (the line's flat top, the climbing chain's face square to y) within the plane square to
    // its pair's spine, or square to its chain where that plane lies within 60 degrees of it, a
    // third of the chord out. Those handle points advance along each chain at least 0.3 as far as
    // the chain itself: neither row swings back.
    let (a, b) = line_and_fold();
    let (pairs, spine) = square_pairing(&a, &b).unwrap().pairs(&even(161)).unwrap();
    let leave = |n: Vec3, plane: Vec3, t: Vec3, towards: Vec3| {
        section_leave(n, plane, t, towards).unwrap_or_else(|| {
            let across = n.cross(t).normalized().unwrap();
            if across.dot(towards) < 0.0 { across * -1.0 } else { across }
        })
    };
    let rows: Vec<[Vec3; 4]> = pairs
        .iter()
        .zip(&spine)
        .map(|([fa, fb], m)| {
            let ((pa, ta), (pb, tb)) = (along_polyline(&a, *fa), along_polyline(&b, *fb));
            let (chord, nb) = (pb - pa, tb.cross(Vec3::Y));
            let h = chord.len() / 3.0;
            [pa, pa + leave(Vec3::Z, *m, ta, chord) * h, pb + leave(nb, *m, tb, chord * -1.0) * h, pb]
        })
        .collect();
    for w in rows.windows(2) {
        for (edge, tip) in [(0, 1), (3, 2)] {
            let step = w[1][edge] - w[0][edge];
            let ahead = (w[1][tip] - w[0][tip]).dot(step.normalized().unwrap());
            assert!(ahead > 0.3 * step.len(), "at x = {}: the handle on chain {edge} moves {ahead} where the chain moves {}", w[0][0].x, step.len());
        }
    }
}
