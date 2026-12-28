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

/// The sheet of #36839: the degree 2 spline with the control points (0, 0), (4, 3), (9, -2),
/// (14, 4), (19, 0), (25, 3), (30, 0) on even knots, raised 20 along z.
///
/// Its spans are parabolas, each with the Bezier points (middle of two neighbours, control point,
/// middle of the next two). At the knot 0.4, the point (11.5, 1), these two meet:
///   below: (6.5, 0.5), (9, -2), (11.5, 1):  r' = (5, 6), r'' = (0, 11)
///   above: (11.5, 1), (14, 4), (16.5, 2):   r' = (5, 6), r'' = (0, -10)
/// (over a unit parameter: r' twice the end leg, r'' twice the second difference). The curvature
/// (r' x r'') / |r'|^3 is 55 / 61^1.5 = 0.11544 below the knot and -50 / 61^1.5 = -0.10495 above.
fn knotted_sheet() -> Body {
    let control = [(0.0, 0.0), (4.0, 3.0), (9.0, -2.0), (14.0, 4.0), (19.0, 0.0), (25.0, 3.0), (30.0, 0.0)];
    let points: Vec<Vec3> = [0.0, 20.0].iter().flat_map(|z| control.iter().map(|(x, y)| Vec3::new(*x, *y, *z))).collect();
    let knots = [vec![0.0, 0.0, 0.0, 0.2, 0.4, 0.6, 0.8, 1.0, 1.0, 1.0], vec![0.0, 0.0, 1.0, 1.0]];
    crate::surfaces::tensor_sheet(&NurbsSurface::new([2, 1], knots, &points, &[1.0; 14]).unwrap()).unwrap()
}

/// [`knotted_sheet`] trimmed by the plane x = `x`, keeping the side `keep` is on.
fn knotted_sheet_cut(x: f64, keep: Vec3) -> Body {
    let plane = solidcore_record::Plane { origin: Vec3::new(x, 0.0, 0.0), x: Vec3::Y, y: Vec3::Z };
    crate::trim(&knotted_sheet(), &crate::SplitTool::Plane(plane), keep).unwrap()
}

/// The way a plane curve with the derivatives `r1` and `r2` (its third is zero) runs on, its
/// curvature vector and the arclength derivative of that vector, walked forwards (`way` 1) or
/// backwards (-1). With the unit tangent T, the normal N to its left and s the arclength:
/// k = (r1 x r2) / |r1|^3, dk/ds = -3 (r1 x r2)(r1 . r2) / |r1|^6, and the vector k N changes by
/// (dk/ds) N - k^2 T, turned round when the curve is walked backwards.
fn plane_curve_shape(r1: [f64; 2], r2: [f64; 2], way: f64) -> [Vec3; 3] {
    let square = r1[0] * r1[0] + r1[1] * r1[1];
    let speed = square.sqrt();
    let turn = r1[0] * r2[1] - r1[1] * r2[0];
    let k = turn / (square * speed);
    let change = -3.0 * turn * (r1[0] * r2[0] + r1[1] * r2[1]) / (square * square * square);
    let t = Vec3::new(r1[0] / speed, r1[1] / speed, 0.0);
    let n = Vec3::new(-t.y, t.x, 0.0);
    [t * way, n * k, (n * change - t * (k * k)) * way]
}

/// A G2 or G3 blend from a sheet cut along a spline knot starts with the curvature of the side
/// that was kept (#36839), whichever side that is; the shape past the cut takes no part. Between
/// two knots there is only one span, and nothing changes there.
#[test]
fn a_blend_from_a_sheet_cut_at_a_spline_knot_holds_the_kept_sides_curvature() {
    let below = plane_curve_shape([5.0, 6.0], [0.0, 11.0], 1.0);
    let above = plane_curve_shape([5.0, 6.0], [0.0, -10.0], -1.0);
    assert!((below[1].len() - 0.11544).abs() < 1e-5 && (above[1].len() - 0.10495).abs() < 1e-5, "{below:?} {above:?}");
    // Halfway along the span above the knot, r = (14, 2.75), r' = (16.5, 2) - (11.5, 1) and r''
    // is the span's own.
    let between = plane_curve_shape([5.0, 1.0], [0.0, -10.0], 1.0);
    // The low part leaves its cut towards +x, the high part towards -x.
    let cases = [
        ("below", Vec3::new(11.5, 1.0, 10.0), Vec3::new(6.5, 0.5, 10.0), [25.0, 45.0], below),
        ("above", Vec3::new(11.5, 1.0, 10.0), Vec3::new(16.5, 2.0, 10.0), [-2.0, -20.0], above),
        ("between", Vec3::new(14.0, 2.75, 10.0), Vec3::new(6.5, 0.5, 10.0), [28.0, 48.0], between),
    ];
    for (name, cut, keep, [near, far], [leave, bend, bend_change]) in cases {
        let sheet = knotted_sheet_cut(cut.x, keep);
        // A flat strip to blend to, y = 5 from x = `near` to `far`.
        let corners = [(near, 0.0), (far, 0.0), (near, 20.0), (far, 20.0)].map(|(x, z)| Vec3::new(x, 5.0, z));
        let knots = [vec![0.0, 0.0, 1.0, 1.0], vec![0.0, 0.0, 1.0, 1.0]];
        let strip = crate::surfaces::tensor_sheet(&NurbsSurface::new([1, 1], knots, &corners, &[1.0; 4]).unwrap()).unwrap();
        for order in [Continuity::G2, Continuity::G3] {
            let to = [Vec3::new(near, 5.0, 10.0)];
            let (made, _) = blend_between(&sheet, &[cut], &strip, &to, [order; 2], [0.0, 0.0], None, None, 9, false).unwrap();
            let (surf, [[u0, u1], [v0, _]]) = the_face(&made).unwrap();
            for u in [u0, 0.5 * (u0 + u1), u1] {
                let d = surf.partials(u, v0).unwrap();
                assert!((d[0][0] - Vec3::new(cut.x, cut.y, d[0][0].z)).len() < 1e-8, "{name} {order:?} {u}: {:?}", d[0][0]);
                let (t, k, change) = shape(d[0][1], d[0][2], d[0][3]).unwrap();
                assert!(t.dist(leave) < 1e-8, "{name} {order:?} {u}: {t:?}, {leave:?} expected");
                assert!(k.dist(bend) < 1e-8, "{name} {order:?} {u}: curvature {k:?}, {bend:?} expected");
                if order == Continuity::G3 {
                    assert!(change.dist(bend_change) < 1e-8, "{name} {u}: change of curvature {change:?}, {bend_change:?} expected");
                }
            }
        }
    }
}

/// The side of a knot is the face's: on its left as its boundary runs. Where the boundary crosses
/// the knot the face has both sides, and the shape is read as with no boundary given.
#[test]
fn a_boundary_along_a_knot_tells_the_side_its_shape_is_read_on() {
    let sheet = knotted_sheet();
    let support = Support::of(sheet.record(), 0, 20.0).unwrap();
    let below = plane_curve_shape([5.0, 6.0], [0.0, 11.0], 1.0);
    let above = plane_curve_shape([5.0, 6.0], [0.0, -10.0], 1.0);
    let along = below[0];
    let leave = |_: Vec3| Ok(along);
    let read = |run: Option<Vec3>| support.station(Vec3::new(11.5, 1.0, 10.0), &leave, run, &mut Walk::new(20.0), true).unwrap().0;
    // The normal is T x z, so left of a boundary running up is -T: the part below the knot.
    for (run, [_, bend, bend_change]) in [(Vec3::Z, below), (Vec3::Z * -1.0, above)] {
        let f = read(Some(run));
        assert!(f.bend.dist(bend) < 1e-9 && f.bend_change.dist(bend_change) < 1e-9, "{run:?}: {f:?}, {bend:?} {bend_change:?} expected");
    }
    let free = read(None);
    for run in [along, along * -1.0, along + Vec3::Z] {
        let f = read(Some(run));
        assert_eq!((f.leave, f.bend, f.bend_change), (free.leave, free.bend, free.bend_change), "{run:?}");
    }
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
fn a_station_on_a_joint_whose_edges_leave_a_gap_lies_at_the_joint() {
    // Two 10 mm lines, the second starting 1e-7 past the first's end, as an imported chain's
    // edges can. A station on the joint, or in the gap, lies at the first line's end: the second
    // line's start parameter read on the first line is that line's start, 10 mm away.
    let gap = 1e-7;
    let line = |start: [f64; 3], end: [f64; 3]| ExactCurve::read(&solidcore_record::brep::Curve::Line { start, end }).unwrap();
    let sample = |x: f64, y: f64, s: f64, edge: usize, t: f64| Sample { p: Vec3::new(x, y, 0.0), s, edge, t };
    let chain = ChainLine {
        curves: vec![(line([0.0; 3], [10.0, 0.0, 0.0]), [0.0, 1.0]), (line([10.0 + gap, 0.0, 0.0], [10.0 + gap, 10.0, 0.0]), [0.0, 1.0])],
        samples: vec![
            sample(0.0, 0.0, 0.0, 0, 0.0),
            sample(10.0, 0.0, 10.0, 0, 1.0),
            sample(10.0 + gap, 0.0, 10.0 + gap, 1, 0.0),
            sample(10.0 + gap, 10.0, 20.0 + gap, 1, 1.0),
        ],
        closed: false,
    };
    let joints = chain.joints(false);
    assert_eq!(joints.len(), 1);
    let joint = Vec3::new(10.0, 0.0, 0.0);
    let on_joint = chain.stations_at(&joints, false).unwrap();
    for (s, station) in
        [(10.0 + gap / 2.0, chain.at(10.0 + gap / 2.0).unwrap()), (10.0 + gap, chain.at(10.0 + gap).unwrap()), (joints[0], on_joint[0])]
    {
        assert!(station.p.dist(joint) <= 2.0 * gap, "at {s}: {:?} on edge {}", station.p, station.edge);
    }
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

/// #38505's cylinders, both 10 high: radius 4 from z = 0, and radius 18 from `gap` above it,
/// turned by `turn` about the axis (its rims' vertices with it).
fn coaxial_cylinders(gap: f64, turn: f64) -> (Body, Body) {
    let low = cylinder(Vec3::ZERO, Vec3::Z, 4.0, 10.0).unwrap();
    let high = cylinder(Vec3::new(0.0, 0.0, 10.0 + gap), Vec3::Z, 18.0, 10.0).unwrap();
    (low, crate::transform(&high, Vec3::ZERO, Vec3::ZERO, Vec3::Z, turn).unwrap())
}

/// The two rims of [`coaxial_cylinders`] blended at 41 stations (Blend Surface's own count) and
/// stitched: its faces and its volume, checked closed.
fn coaxial_blend(gap: f64, turn: f64, orders: [Continuity; 2]) -> (usize, f64) {
    let (low, high) = coaxial_cylinders(gap, turn);
    let (rim_low, rim_high) = ([Vec3::new(4.0, 0.0, 10.0)], [Vec3::new(18.0, 0.0, 10.0 + gap)]);
    let (made, _) = blend_between(&low, &rim_low, &high, &rim_high, orders, [0.0, 0.0], None, None, 41, true)
        .unwrap_or_else(|e| panic!("gap {gap}, turned {turn}, {orders:?}: {e}"));
    assert!(!made.is_surface(), "gap {gap}, turned {turn}, {orders:?}: not closed");
    (made.face_count(), made.volume_at(1e-6).unwrap())
}

/// Rims whose vertices stand at one angle pair vertex to vertex at any size: the second rim's
/// stations start on its vertex itself, not a rounding error to one side of it (#38505).
#[test]
fn a_closed_rim_in_line_with_the_first_starts_on_its_own_vertex() {
    for gap in [2.0, 5.0, 10.0, 20.0, 30.0] {
        let (low, high) = coaxial_cylinders(gap, 0.0);
        let line = |body: &Body, pick: Vec3| ChainLine::of(body, &chain(body, &[pick]).unwrap()).unwrap();
        let low = line(&low, Vec3::new(4.0, 0.0, 10.0));
        let high = line(&high, Vec3::new(18.0, 0.0, 10.0 + gap));
        let (start, backwards) = pair_with(&low.stations(41, 0.0, false).unwrap(), &high, None).unwrap();
        for count in [41, 81] {
            let paired = high.stations(count, start, backwards).unwrap();
            assert_eq!(paired[0].p, high.samples[0].p, "gap {gap}, {count} stations: the blend's seam is off the rim's vertex");
        }
    }
}

/// Station `i` of a closed chain lies at `total * i / (count - 1)`, rounded in that order. That keeps
/// a blend between closed chains, if not refitted, the same to the last bit as in earlier versions.
/// At `total * (i / (count - 1))` it is a rounding error off.
#[test]
fn a_closed_chains_stations_are_rounded_in_one_order() {
    let (low, high) = coaxial_cylinders(5.0, 1.0);
    for (body, pick) in [(&low, Vec3::new(4.0, 0.0, 10.0)), (&high, Vec3::new(18.0, 0.0, 15.0))] {
        let line = ChainLine::of(body, &chain(body, &[pick]).unwrap()).unwrap();
        let total = line.length();
        for (start, backwards, sign) in [(0.0, false, 1.0), (0.3 * total, false, 1.0), (0.3 * total, true, -1.0)] {
            let stations: Vec<Vec3> = line.stations(41, start, backwards).unwrap().iter().map(|s| s.p).collect();
            let at = |along: &dyn Fn(f64) -> f64| (0..41).map(|i| line.at(start + sign * along(f64::from(i))).unwrap().p).collect::<Vec<_>>();
            assert_eq!(stations, at(&|i| total * i / 40.0), "from {start}, backwards {backwards}");
            assert_ne!(stations, at(&|i| total * (i / 40.0)), "from {start}, backwards {backwards}: the two orders agree here");
        }
    }
}

/// #38505: a G0 blend between coaxial round rims is the cone between them, at every distance
/// (5 was refused; 2, 10 and 20 were not), and whatever the angle between the rims' vertices.
///
/// Volume: pi 4^2 10 + pi 18^2 10 + pi gap / 3 (4^2 + 4 18 + 18^2) = 3400 pi + 412 pi gap / 3.
/// The rims are cubics through 40 even steps of 2 pi / 40 round the circle, off it by at most
/// R h^4 / 384 = 18 (0.15708)^4 / 384 = 2.9e-5 mm, so the blend holds within
/// 2 pi 18 (2.9e-5) 20 = 0.066 mm3 of the cone's volume at the widest gap. The sliver between a
/// cubic and its circle, at most 2 pi 18 (2.9e-5) = 0.0033 mm2, is in neither face: summed over
/// the faces as flux of p / 3, with p at most 44 mm, it can leave out 0.049 mm3 more.
#[test]
fn a_blend_between_coaxial_round_rims_is_the_cone_between_them() {
    use std::f64::consts::{FRAC_PI_2, PI};
    for (gap, turn) in [(2.0, 0.0), (5.0, 0.0), (10.0, 0.0), (20.0, 0.0), (5.0, FRAC_PI_2), (5.0, 1.0)] {
        let (faces, volume) = coaxial_blend(gap, turn, [Continuity::G0; 2]);
        let want = 3400.0 * PI + 412.0 * PI * gap / 3.0;
        assert_eq!(faces, 5, "gap {gap}, turned {turn}: two walls, two caps and the blend");
        assert!((volume - want).abs() < 0.12, "gap {gap}, turned {turn}: volume {volume}, {want} by the frustum");
    }
}

/// The same rims 5 apart joined G1: each cross-section leaves both walls straight along the axis.
///
/// Its Bezier has the control points (r, z) = (4, 10), (4, 10 + a), (18, 15 - a), (18, 15) with
/// a = chord / 9, chord = sqrt(14^2 + 5^2). So r = 4 + 14 s with s = 3 v^2 - 2 v^3, and
/// dz/dv = 3 a (1 - v)^2 + 6 (5 - 2 a) v (1 - v) + 3 a v^2. The integrals over v of dz, s dz and
/// s^2 dz are 5, 5/2 and 5/3 + 4 a / 35, so the volume under the blend is
/// pi (16 5 + 112 5/2 + 196 (5/3 + 4 a / 35)) = pi (360 + 980/3 + 22.4 a), and the two cylinders
/// add 3400 pi. The cubic round the rims keeps within 2 pi 18 (2.9e-5) 5 = 0.017 mm3 of it, and
/// the sliver beside it (as for the cone, p at most 31 mm) within 0.034 mm3 more.
#[test]
fn a_tangent_blend_between_coaxial_round_rims_holds_its_sections_volume() {
    use std::f64::consts::PI;
    let a = 221f64.sqrt() / 9.0;
    let want = PI * (3400.0 + 360.0 + 980.0 / 3.0 + 22.4 * a);
    let (faces, volume) = coaxial_blend(5.0, 0.0, [Continuity::G1; 2]);
    assert_eq!(faces, 5);
    assert!((volume - want).abs() < 0.06, "volume {volume}, {want} by its cross-section");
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

/// A box's top front rim, straight from (0, 0, 10) to (100, 0, 10), and a block 6 out and 4
/// higher whose top front rim jogs back from y 6 to 14 at x = 40, both corners of the jog rounded
/// (radius 3) (#35201): the box, the block, and picks along the block's rim.
fn box_and_jogged_block() -> (Body, Body, [Vec3; 5]) {
    let low = box_solid(Vec3::new(0.0, -20.0, 0.0), Vec3::new(100.0, 0.0, 10.0)).unwrap();
    let p = solidcore_record::Vec2::new;
    let corners = [p(0.0, 6.0), p(40.0, 6.0), p(40.0, 14.0), p(100.0, 14.0), p(100.0, 26.0), p(0.0, 26.0)];
    let segs = (0..6).map(|i| solidcore_record::Seg2::Line { a: corners[i], b: corners[(i + 1) % 6] }).collect();
    let region = solidcore_record::Region2 { outer: solidcore_record::Loop2 { segs }, holes: vec![] };
    let block = crate::extrude(&solidcore_record::Plane::XY, &[region], 0.0, 14.0).unwrap().remove(0);
    let step = crate::fillet(&block, &[Vec3::new(40.0, 6.0, 7.0), Vec3::new(40.0, 14.0, 7.0)], 3.0).unwrap();
    let picks = [
        Vec3::new(20.0, 6.0, 14.0),
        Vec3::new(39.12, 6.88, 14.0),
        Vec3::new(40.0, 10.0, 14.0),
        Vec3::new(40.88, 13.12, 14.0),
        Vec3::new(70.0, 14.0, 14.0),
    ];
    (low, step, picks)
}

#[test]
fn a_blend_leaves_each_edge_carrying_its_face_on_past_it() {
    // The jog's own edge, x = 40 from y 9 to 11, runs towards the box. Its block side faces +x and
    // holds the way to the box best, but carried on past this edge it rises; the top carried on
    // past it runs out along +x. The blend leaves the top there, as it does the straight rim
    // (along -y), and never back down over the side.
    let (low, step, picks) = box_and_jogged_block();
    let chain_b = chain(&step, &picks).unwrap();
    let line = ChainLine::of(&step, &chain_b).unwrap();
    let towards = (ChainLine::of(&low, &chain(&low, &[Vec3::new(50.0, 0.0, 10.0)]).unwrap()).unwrap().middle().unwrap() - line.middle().unwrap())
        .normalized()
        .unwrap();
    let sides = support_faces(step.record(), &chain_b, towards, step.size(), FaceChoice::PastEdge).unwrap();
    let stations = line.stations(201, 0.0, false).unwrap();
    let frames = frames_on(step.record(), &sides, &stations, &line, Leave::Across(towards), &[]).unwrap();
    let leave_at = |at: Vec3| frames.iter().min_by(|f, g| f.p.dist(at).total_cmp(&g.p.dist(at))).unwrap().leave;
    let (jog, rim) = (leave_at(Vec3::new(40.0, 10.0, 14.0)), leave_at(Vec3::new(20.0, 6.0, 14.0)));
    assert!(jog.dot(Vec3::X) > 0.999, "the blend leaves the jog's edge along {jog:?}");
    assert!(rim.dot(Vec3::Y * -1.0) > 0.999, "the blend leaves the straight rim along {rim:?}");
}

#[test]
fn a_blend_opposite_a_rounded_jog_meets_both_rims_straight_across_clear_of_it() {
    // The box's rim blended to the jogged block's (#35201). 25 clear of the jog each cross-section
    // meets both rims straight across; beside it they lean at most 7 along x. The fan beside the
    // jog's rounds pivots outside the blend, so it does not fold. The blend passes SMLib's check
    // and stitches to both bodies.
    let (low, step, picks) = box_and_jogged_block();
    let blend =
        |stitch: bool| blend_between(&low, &[Vec3::new(50.0, 0.0, 10.0)], &step, &picks, [Continuity::G1; 2], [0.0; 2], None, None, 41, stitch);
    let (made, gap) = blend(false).unwrap();
    let (worst, (clear, at)) = leans_along_x(&made, 40.0);
    assert!(clear < 0.05, "clear of the jog a cross-section leans {clear} along x at x = {at}");
    assert!(worst <= 7.0, "the cross-sections lean up to {worst} along x");
    assert!(gap <= BLEND_FIT, "the boundary lies {gap} off its edges");
    let turn = worst_neighbour_turn(&made);
    assert!(turn < 30.0, "neighbouring normals turn by {turn} degrees");
    assert!(crate::validation::failing_check(&made).unwrap().passed(), "SMLib's check of the blend");
    blend(true).unwrap_or_else(|e| panic!("stitched: {e}"));
}

/// The largest angle (degrees) between the normals of neighbouring points of the blend's face,
/// on a grid of 2001 along by 41 across: a fold turns them by most of 180.
fn worst_neighbour_turn(made: &Body) -> f64 {
    let (surf, [[u0, u1], [v0, v1]]) = the_face(made).unwrap();
    let (along, across) = (2000, 40);
    let normal = |i: u32, j: u32| {
        let (u, v) = (u0 + (u1 - u0) * f64::from(i) / f64::from(along), v0 + (v1 - v0) * f64::from(j) / f64::from(across));
        let (_, su, sv) = surf.derivs(u, v).unwrap();
        su.cross(sv).normalized().unwrap()
    };
    let mut worst = 0.0f64;
    for i in 0..=along {
        for j in 0..=across {
            let n = normal(i, j);
            if i < along {
                worst = worst.max(angle_deg(n, normal(i + 1, j)));
            }
            if j < across {
                worst = worst.max(angle_deg(n, normal(i, j + 1)));
            }
        }
    }
    worst
}

/// How far the blend's cross-sections (its face's lines across, from boundary to boundary) lean
/// along x: the worst, and the worst of those 25 or more clear of `x` at both ends, with where it
/// starts.
fn leans_along_x(made: &Body, x: f64) -> (f64, (f64, f64)) {
    let (surf, [[u0, u1], [v0, v1]]) = the_face(made).unwrap();
    let (mut worst, mut clear) = (0.0f64, (0.0f64, 0.0));
    for k in 0..=400 {
        let u = u0 + (u1 - u0) * f64::from(k) / 400.0;
        let (pa, pb) = (surf.point([u, v0]).unwrap(), surf.point([u, v1]).unwrap());
        let drift = (pb.x - pa.x).abs();
        worst = worst.max(drift);
        if (pa.x - x).abs() >= 25.0 && (pb.x - x).abs() >= 25.0 && drift > clear.0 {
            clear = (drift, pa.x);
        }
    }
    (worst, clear)
}

#[test]
fn a_blend_opposite_a_rounded_climb_lies_on_both_rims_and_stitches() {
    // A box's top front rim, straight from (0, 0, 10) to (100, 0, 10), blended to the front rim of
    // a block 6 out whose top climbs from z 14 to 24 at x = 40, both corners of the climb rounded
    // (radius 4), leaving 2 of wall between them (#35201). Paired square, 25 clear of the climb
    // each cross-section meets both rims straight across, and the fan beside the rounds does not
    // fold. It passes SMLib's check, lies on both rims and stitches.
    let low = box_solid(Vec3::new(0.0, -20.0, 0.0), Vec3::new(100.0, 0.0, 10.0)).unwrap();
    let block = box_solid(Vec3::new(0.0, 6.0, 0.0), Vec3::new(100.0, 26.0, 24.0)).unwrap();
    let notch = box_solid(Vec3::new(-1.0, 5.0, 14.0), Vec3::new(40.0, 27.0, 25.0)).unwrap();
    let block = crate::boolean(&block, &notch, crate::BoolOp::Cut).unwrap().unwrap();
    let step = crate::fillet(&block, &[Vec3::new(40.0, 16.0, 14.0), Vec3::new(40.0, 16.0, 24.0)], 4.0).unwrap();
    let picks = [
        Vec3::new(20.0, 6.0, 14.0),
        Vec3::new(37.17, 6.0, 15.17),
        Vec3::new(40.0, 6.0, 19.0),
        Vec3::new(42.83, 6.0, 22.83),
        Vec3::new(70.0, 6.0, 24.0),
    ];
    let blend =
        |stitch: bool| blend_between(&low, &[Vec3::new(50.0, 0.0, 10.0)], &step, &picks, [Continuity::G1; 2], [0.0; 2], None, None, 41, stitch);
    let (made, gap) = blend(false).unwrap();
    let (_, (clear, at)) = leans_along_x(&made, 40.0);
    assert!(clear < 0.05, "clear of the climb a cross-section leans {clear} along x at x = {at}");
    assert!(gap <= BLEND_FIT, "the boundary lies {gap} off its edges");
    let turn = worst_neighbour_turn(&made);
    assert!(turn < 30.0, "neighbouring normals turn by {turn} degrees");
    assert!(crate::validation::failing_check(&made).unwrap().passed(), "SMLib's check of the blend");
    blend(true).unwrap_or_else(|e| panic!("stitched: {e}"));
}

#[test]
fn a_blend_down_from_a_posts_top_rim_leaves_by_its_wall_and_closes_the_body() {
    // A post (radius 8, top at z 40) above a wider disc (radius 18, 2 off its axis, top at
    // z 27.5), G0 at both rims. Carried on past the post's top rim, its top runs across and holds
    // none of the way down; its wall holds it all, so the blend leaves by the wall. It stitches to
    // both into one closed body.
    let post = cylinder(Vec3::new(0.0, 0.0, 30.0), Vec3::Z, 8.0, 10.0).unwrap();
    let disc = cylinder(Vec3::new(2.0, 0.0, 0.0), Vec3::Z, 18.0, 27.5).unwrap();
    let rim = chain(&post, &[Vec3::new(8.0, 0.0, 40.0)]).unwrap();
    let sides = support_faces(post.record(), &rim, Vec3::Z * -1.0, post.size(), FaceChoice::PastEdge).unwrap();
    let wall = face_at(&post, Vec3::new(8.0, 0.0, 35.0));
    assert!(sides.iter().all(|s| (s.face, s.forward) == (wall, None)), "{sides:?}, the wall is {wall}");
    let blend = |stitch: bool| {
        blend_between(
            &post,
            &[Vec3::new(8.0, 0.0, 40.0)],
            &disc,
            &[Vec3::new(20.0, 0.0, 27.5)],
            [Continuity::G0; 2],
            [0.0; 2],
            None,
            None,
            41,
            stitch,
        )
    };
    blend(false).unwrap_or_else(|e| panic!("blended: {e}"));
    let (made, _) = blend(true).unwrap_or_else(|e| panic!("stitched: {e}"));
    assert_eq!(made.shell_count(), 1);
    assert!(made.is_manifold_solid().unwrap(), "one closed body");
}

/// A prism over the polygon `corners` (in order round it) from z `from` to `to`.
fn prism(corners: &[(f64, f64)], from: f64, to: f64) -> Body {
    let p = |(x, y): (f64, f64)| solidcore_record::Vec2::new(x, y);
    let segs = (0..corners.len()).map(|i| solidcore_record::Seg2::Line { a: p(corners[i]), b: p(corners[(i + 1) % corners.len()]) }).collect();
    let region = solidcore_record::Region2 { outer: solidcore_record::Loop2 { segs }, holes: vec![] };
    crate::extrude(&solidcore_record::Plane::XY, &[region], from, to).unwrap().remove(0)
}

#[test]
fn a_blend_from_a_straight_rim_to_a_rounded_jog_stitches() {
    // A box's top rim, straight along x at y -2, blended G1 to the rim of a block 8 high whose
    // front jogs from y 5.74 to 11.17 at x 50, both corners of the jog rounded (radius 1.5).
    let (y0, y1, y2, x) = (-1.999673261799897, 5.737020426849557, 11.167504047743009, 50.02881257254031);
    let low = prism(&[(0.0, y0), (100.0, y0), (100.0, -40.0), (0.0, -40.0)], 0.0, 10.0);
    let block = prism(&[(0.0, y1), (x, y1), (x, y2), (100.0, y2), (100.0, 40.0), (0.0, 40.0)], 2.0, 10.0);
    let step = crate::fillet(&block, &[Vec3::new(x, y1, 6.0), Vec3::new(x, y2, 6.0)], 1.5).unwrap();
    let picks = [
        Vec3::new(24.264406286270155, y1, 10.0),
        Vec3::new(49.58947274432013, 6.176360255069736, 10.0),
        Vec3::new(x, 8.452262237296283, 10.0),
        Vec3::new(50.46815240076049, 10.72816421952283, 10.0),
        Vec3::new(75.76440628627016, y2, 10.0),
    ];
    let blend =
        |stitch: bool| blend_between(&low, &[Vec3::new(50.0, y0, 10.0)], &step, &picks, [Continuity::G1; 2], [0.0; 2], None, None, 41, stitch);
    let (made, _) = blend(false).unwrap();
    assert!(crate::validation::failing_check(&made).unwrap().passed(), "SMLib's check of the blend");
    blend(true).unwrap_or_else(|e| panic!("stitched: {e}"));
}

#[test]
fn a_flat_blend_to_a_jog_tighter_than_the_gap_does_not_fold() {
    // Two rims at one height: straight along y 0, and jogging from y 6 to 20 at x 40, both corners
    // rounded by 3. The blend is a flat sheet of 100 x 20 less the 40 x 14 step: 1440 mm², the two
    // rounds' corners cancelling. Its square-paired sections cross beside the jog.
    let low = prism(&[(0.0, 0.0), (100.0, 0.0), (100.0, -20.0), (0.0, -20.0)], 0.0, 10.0);
    let block = prism(&[(0.0, 6.0), (40.0, 6.0), (40.0, 20.0), (100.0, 20.0), (100.0, 40.0), (0.0, 40.0)], 0.0, 10.0);
    let step = crate::fillet(&block, &[Vec3::new(40.0, 6.0, 5.0), Vec3::new(40.0, 20.0, 5.0)], 3.0).unwrap();
    let mid = 3.0 * std::f64::consts::FRAC_1_SQRT_2;
    let picks = [
        Vec3::new(20.0, 6.0, 10.0),
        Vec3::new(37.0 + mid, 9.0 - mid, 10.0),
        Vec3::new(40.0, 13.0, 10.0),
        Vec3::new(43.0 - mid, 17.0 + mid, 10.0),
        Vec3::new(70.0, 20.0, 10.0),
    ];
    let (made, _) = blend_between(&low, &[Vec3::new(50.0, 0.0, 10.0)], &step, &picks, [Continuity::G1; 2], [0.0; 2], None, None, 41, false).unwrap();
    let turn = worst_neighbour_turn(&made);
    assert!(turn < 1.0, "neighbouring normals of a flat sheet turn by {turn} degrees");
    let area = crate::measure(&made).unwrap().area;
    assert!((area - 1440.0).abs() < 0.2, "the area is {area}");
}

#[test]
fn blends_between_the_rims_of_two_boxes_sew_to_them() {
    // Each blend's boundary rounds the rims' corners, so refining it never brings it onto them, and
    // the plain fit is kept. From a box 16 wide to one 20 wide 5 above it, it sews into one closed
    // solid; refined to 0.0083 off the rims, with the corners 0.0111 off, it does not. The narrow
    // gaps' blends fold beside the corners and stay open, but are not refused.
    let square = |w: f64, x: f64, from: f64, to: f64| {
        prism(&[(x - w / 2.0, -w / 2.0), (x + w / 2.0, -w / 2.0), (x + w / 2.0, w / 2.0), (x - w / 2.0, w / 2.0)], from, to)
    };
    let rim = |w: f64, x: f64, z: f64| [(0.0, -1.0), (1.0, 0.0), (0.0, 1.0), (-1.0, 0.0)].map(|(i, j)| Vec3::new(x + i * w / 2.0, j * w / 2.0, z));
    for (low, high, x, from) in [(16.0, 20.0, 0.0, 25.0), (10.0, 20.0, 2.0, 22.0), (16.0, 30.0, 2.0, 22.0)] {
        let (a, b) = (square(low, 0.0, 0.0, 20.0), square(high, x, from, from + 10.0));
        for order in [Continuity::G1, Continuity::G2] {
            let (made, _) = blend_between(&a, &rim(low, 0.0, 20.0), &b, &rim(high, x, from), [order; 2], [0.0; 2], None, None, 41, true)
                .unwrap_or_else(|e| panic!("{low} to {high}, {order:?}: {e}"));
            if x == 0.0 {
                assert_eq!((made.shell_count(), made.is_manifold_solid().unwrap()), (1, true), "{order:?}: one closed solid");
                // 0.70.0 gives 10753.193 (G1) and 10753.792 (G2) mm³.
                let volume = crate::measure(&made).unwrap().volume;
                assert!((volume - 10753.5).abs() < 0.5, "{order:?}: {volume}");
            }
        }
    }
}

/// A slot 10 tall from height `z`: half cylinders of radius `r` round points `h` either side of the
/// z axis, along x or along y, and the flat sides between them. With a point on each edge of its
/// rim at height `rim`.
fn slot(r: f64, h: f64, along_x: bool, z: f64, rim: f64) -> (Body, [Vec3; 4]) {
    use solidcore_record::{Seg2, Vec2};
    use std::f64::consts::{FRAC_PI_2, PI};
    let turned = |x: f64, y: f64| if along_x { Vec2::new(x, y) } else { Vec2::new(-y, x) };
    let quarter = if along_x { 0.0 } else { FRAC_PI_2 };
    let segs = vec![
        Seg2::Line { a: turned(-h, -r), b: turned(h, -r) },
        Seg2::Arc { center: turned(h, 0.0), radius: r, start: quarter - FRAC_PI_2, sweep: PI },
        Seg2::Line { a: turned(h, r), b: turned(-h, r) },
        Seg2::Arc { center: turned(-h, 0.0), radius: r, start: quarter + FRAC_PI_2, sweep: PI },
    ];
    let region = solidcore_record::Region2 { outer: solidcore_record::Loop2 { segs }, holes: vec![] };
    let body = crate::extrude(&solidcore_record::Plane::XY, &[region], z, z + 10.0).unwrap().remove(0);
    let picks = [(0.0, -r), (h + r, 0.0), (0.0, r), (-h - r, 0.0)].map(|(x, y)| {
        let p = turned(x, y);
        Vec3::new(p.x, p.y, rim)
    });
    (body, picks)
}

/// The largest distance of 8000 points along each boundary of `made` from the outlines it runs
/// between: a slot along x of radius `r0` and half length `h0`, and one along x or y.
fn off_slots(made: &Body, (r0, h0): (f64, f64), (r1, h1, along_x): (f64, f64, bool)) -> f64 {
    let off = |x: f64, y: f64, r: f64, h: f64| ((x - x.clamp(-h, h)).det_hypot(y) - r).abs();
    let (surf, [[u0, u1], [v0, v1]]) = the_face(made).unwrap();
    (0..8000)
        .map(|i| {
            let u = u0 + (u1 - u0) * f64::from(i) / 8000.0;
            let (p, q) = (surf.point([u, v0]).unwrap(), surf.point([u, v1]).unwrap());
            let (x, y) = if along_x { (q.x, q.y) } else { (q.y, q.x) };
            off(p.x, p.y, r0, h0).max(off(x, y, r1, h1))
        })
        .fold(0.0, f64::max)
}

#[test]
fn a_blend_refined_between_two_slots_keeps_the_pairing_of_its_first_stations() {
    // The slots of `blend-ending-on-a-slot-0.71.0.sc`. The cubic through 41 stations lies 0.032 off
    // their rims beside the rounds' ends, so the blend takes more stations, along the pairing the
    // 41 have: its seam still ends on the upper rim where 0.71.0 put it. Paired again on more
    // stations, it ends 0.51 further round.
    //
    // The volume, by the divergence theorem: both slots, 24768.637, and the region inside the
    // cross-sections between them (each a cubic up the lower wall to its partner, at equal fractions
    // of the two rims' lengths, measured as the kernel does, in 64 chords per edge), 33803.885.
    let (low, rim_low) = slot(10.0, 10.0, true, 0.0, 10.0);
    let (high, rim_high) = slot(15.042234337, 17.481777999, false, 40.0, 40.0);
    let blend =
        |stitch: bool| blend_between(&low, &rim_low, &high, &rim_high, [Continuity::G2, Continuity::G0], [0.0; 2], None, None, 41, stitch).unwrap();
    let (made, gap) = blend(false);
    assert!(gap <= BLEND_FIT, "the boundary lies on the rims: {gap}");
    let (surf, [[u0, _], [_, v1]]) = the_face(&made).unwrap();
    let seam = surf.point([u0, v1]).unwrap();
    assert!(seam.dist(Vec3::new(-13.421931, -24.272991, 40.0)) < 1e-3, "the seam ends at {seam:?}");
    let (solid, _) = blend(true);
    assert!(solid.is_manifold_solid().unwrap(), "one closed solid");
    let volume = crate::measure(&solid).unwrap().volume;
    assert!((volume - 58572.522).abs() < 0.02, "the volume is {volume}");
}

#[test]
fn a_refined_blend_between_two_slots_reports_its_gap_and_sews_within_it() {
    // Beside a round's end the boundary strays most between the samples of its gap: read at the
    // samples alone, each of these gaps is 6 to 7 % short, more than the twentieth Stitch is given
    // over it, and the blend stays open. The distances here are from the slots' own outlines.
    for (r0, h0, r1, h1, rise, orders) in [
        (11.35, 18.47, 5.43, 6.08, 9.67, [Continuity::G2, Continuity::G0]),
        (8.23, 18.13, 15.66, 7.79, 27.64, [Continuity::G1, Continuity::G1]),
        (7.29, 21.24, 11.48, 18.10, 26.91, [Continuity::G1, Continuity::G1]),
    ] {
        let (low, rim_low) = slot(r0, h0, true, 0.0, 10.0);
        let (high, rim_high) = slot(r1, h1, false, 10.0 + rise, 10.0 + rise);
        let blend = |stitch: bool| blend_between(&low, &rim_low, &high, &rim_high, orders, [0.0; 2], None, None, 41, stitch).unwrap();
        let (made, gap) = blend(false);
        let real = off_slots(&made, (r0, h0), (r1, h1, false));
        assert!(gap <= BLEND_FIT && (gap - real).abs() < 0.01 * real, "radius {r0} to {r1}: a gap of {gap}, {real} measured");
        assert!(blend(true).0.is_manifold_solid().unwrap(), "radius {r0} to {r1}: one closed solid");
    }
}

#[test]
fn a_blend_sewn_to_open_imported_sheets_keeps_edges_that_part_within_its_gap() {
    // The blend's spline edges part from the slots' rims by its gap, under 0.002 mm. The slots are
    // open tubes from a file, so a refusal for a loose edge would name one of theirs (#39712):
    // there is none, neither from the choice of a fit nor at the feature's end.
    let flat_at = |body: &Body, z: f64| {
        let rec = body.record();
        let on = |e: &solidcore_record::brep::Edge| e.vertices.iter().all(|&v| (rec.vertices[v as usize].point[2] - z).abs() < 1e-9);
        (0..rec.faces.len()).find(|&f| rec.edges.iter().filter(|e| e.uses.iter().any(|u| u.face as usize == f)).all(on)).unwrap()
    };
    let from_a_file = |body: &Body, ends: [f64; 2]| {
        let sheet = crate::remove_faces(body, &ends.map(|z| flat_at(body, z))).unwrap();
        let source = |face| Some(crate::FaceSource::Imported { item: 0, face, payload_sha256: None, producer: None });
        let sources = (0..sheet.face_count() as u64).map(source).collect();
        sheet.with_face_sources(Some(std::sync::Arc::new(sources)))
    };
    let ((low, rim_low), (high, rim_high)) = (slot(8.23, 18.13, true, 0.0, 10.0), slot(15.66, 7.79, false, 37.64, 37.64));
    let (low, high) = (from_a_file(&low, [0.0, 10.0]), from_a_file(&high, [37.64, 47.64]));
    let (made, gap) = blend_between(&low, &rim_low, &high, &rim_high, [Continuity::G1; 2], [0.0; 2], None, None, 41, true).unwrap();
    assert!(gap > 1e-6 && gap < 2e-3, "a gap of {gap}");
    assert!(made.is_surface() && made.shell_count() == 1, "one open sheet, of {} shells", made.shell_count());
    crate::validation::check_kept(&made).unwrap_or_else(|e| panic!("{e}"));
}

#[test]
fn a_blend_that_cuts_across_the_ends_of_two_narrow_slots_is_left_apart_not_refused() {
    // Slots 80 x 2 and 80 x 3: 41 stations, 4 apart, cut across their ends, and no fit lies on the
    // rims. The plain one is kept, 0.834 off at its peak and 0.771 at the largest of 257 even
    // points. SMLib's check refuses the body sewn within the peak ("Face Near missing Seam").
    let (low, rim_low) = slot(1.0, 39.0, true, 0.0, 10.0);
    let (high, rim_high) = slot(1.5, 38.5, true, 15.0, 15.0);
    for orders in [[Continuity::G0; 2], [Continuity::G1; 2]] {
        let blend = |stitch: bool| blend_between(&low, &rim_low, &high, &rim_high, orders, [0.0; 2], None, None, 41, stitch).unwrap();
        let (made, gap) = blend(false);
        let real = off_slots(&made, (1.0, 39.0), (1.5, 38.5, true));
        assert!(real > 0.8 && (gap - real).abs() < 0.01 * real, "{orders:?}: a gap of {gap}, {real} measured");
        let (sewn, said) = blend(true);
        assert_eq!(said, gap, "{orders:?}: the gap reported");
        assert_eq!((sewn.shell_count(), sewn.face_count()), (3, 13), "{orders:?}: two slots of six faces and the blend");
    }
}

#[test]
fn a_blend_that_does_not_close_is_made_of_the_plain_fit_in_every_validation_mode() {
    use crate::validation::{Validation, check_kept, detach_kept, validating_recorded};
    // A slot 40 x 2 across one of 40 x 20, 5 above it. Sewn to them, the fit nearest the rims leaves
    // three shells. The plain one makes one solid, of 10105.383892 mm³ in 0.70.0.
    let ((low, rim_low), (high, rim_high)) = (slot(10.0, 10.0, true, 0.0, 10.0), slot(1.0, 19.0, false, 15.0, 15.0));
    let blend = |stitch: bool| blend_between(&low, &rim_low, &high, &rim_high, [Continuity::G0; 2], [0.0; 2], None, None, 41, stitch).unwrap();
    let (_, plain_gap) = plain_blend(&low, &rim_low, &high, &rim_high, [Continuity::G0; 2], [0.0; 2], None, None, 41).unwrap();
    assert!(plain_gap > 0.1 && blend(false).1 < BLEND_FIT, "not sewn, the nearest fit is kept");
    let one_solid = |(made, gap): &(Body, f64), when: &str| {
        assert_eq!(*gap, plain_gap, "{when}: the gap of the fit that was sewn");
        assert!(made.is_manifold_solid().unwrap(), "{when}: one closed solid");
        let volume = crate::measure(made).unwrap().volume;
        assert!((volume - 10105.383892).abs() < 1e-3, "{when}: {volume}");
        detach_kept(made).run().unwrap_or_else(|e| panic!("{when}: {e}"));
        check_kept(made).unwrap_or_else(|e| panic!("{when}: {e}"));
    };
    one_solid(&blend(true), "called directly");
    for (mode, record) in [(Validation::EachFeature, false), (Validation::EachStep, false), (Validation::Off, false), (Validation::Off, true)] {
        let when = format!("{mode:?}, recorded {record}");
        let (made, recorded) = validating_recorded(mode, record, || blend(true));
        assert_eq!(recorded.deferred, record || mode == Validation::EachFeature, "{when}: whether a check is left to the feature's end");
        one_solid(&made, &when);
    }
}

#[test]
fn of_the_ways_to_sew_a_blend_the_first_that_comes_out_best_is_kept() {
    // Those of 10 and more come out open, those of 20 and more closed; 30 and more are refused by
    // the check.
    let judge = |made: &u8, best: Option<Sewn>| -> Result<Option<Sewn>> {
        let came = [Sewn::Unmeasured, Sewn::Open, Sewn::Closed].get(usize::from(*made / 10)).copied();
        let came = came.ok_or_else(|| KernelError::Failed("SMLib stitch: refused".into()))?;
        Ok(Some(came).filter(|came| best.is_none_or(|best| *came > best)))
    };
    let tried = std::cell::Cell::new(0);
    let sewn = |made: u8| {
        let tried = &tried;
        move || -> Result<Option<u8>> {
            tried.set(tried.get() + 1);
            Ok(Some(made))
        }
    };
    let failed = || -> Result<Option<u8>> { Err(KernelError::Failed("bridge: sample".into())) };
    let same = || -> Result<Option<u8>> { Ok(None) };
    let kept = |tries: &[&dyn Fn() -> Result<Option<u8>>], enough: Sewn| {
        tried.set(0);
        (best_sewn(tries, enough, judge).unwrap(), tried.get())
    };
    assert_eq!(kept(&[&sewn(21), &sewn(22), &sewn(23)], Sewn::Closed), (Some(21), 1), "closed: nothing else is tried");
    assert_eq!(kept(&[&sewn(11), &sewn(12), &sewn(23)], Sewn::Closed), (Some(23), 3), "the one that closes");
    assert_eq!(kept(&[&sewn(11), &sewn(12), &sewn(13)], Sewn::Closed), (Some(11), 3), "none closes: the first");
    assert_eq!(kept(&[&sewn(1), &sewn(12), &sewn(3)], Sewn::Closed), (Some(12), 3), "the one that can be measured");
    assert_eq!(kept(&[&sewn(11), &sewn(22), &sewn(23)], Sewn::Open), (Some(11), 1), "open is enough");
    assert_eq!(kept(&[&sewn(31), &same, &sewn(13)], Sewn::Open), (Some(13), 2), "the first is refused by the check");
    assert_eq!(kept(&[&failed, &sewn(12), &failed], Sewn::Closed), (Some(12), 1), "the others don't build");
    assert_eq!(kept(&[&sewn(31), &failed, &same], Sewn::Closed), (None, 1), "none passes");
}

#[test]
fn a_cancelled_sewing_of_a_blend_ends_with_the_stitch_under_way() {
    let ((low, rim_low), (high, rim_high)) = (slot(1.0, 39.0, true, 0.0, 10.0), slot(1.5, 38.5, true, 15.0, 15.0));
    let fit = || plain_blend(&low, &rim_low, &high, &rim_high, [Continuity::G0; 2], [0.0; 2], None, None, 41);
    // Cancelled as the evaluation cancels (the kernel's stop) and as solidcore's own calls are.
    for own in [false, true] {
        let (stop, token) = (solidcraft_smlib::stop::Stop::new(), solidcore_ops::cancel::CancelToken::new());
        let (stitches, plain) = (std::cell::Cell::new(0), std::cell::Cell::new(false));
        let sew = || {
            let plain = || {
                plain.set(true);
                fit()
            };
            sew_blend((&low, &rim_low), (&high, &rim_high), fit().unwrap(), plain, |bodies, tol| {
                stitches.set(stitches.get() + 1);
                let sewn = crate::stitch(bodies, tol);
                if own {
                    token.cancel()
                } else {
                    stop.stop()
                }
                sewn
            })
        };
        let ended = if own { solidcore_ops::cancel::within(&token, sew) } else { stop.within(sew) };
        assert!(ended.is_err(), "own {own}: cancelled");
        assert_eq!((stitches.get(), plain.get()), (1, false), "own {own}: nothing else is sewn or fitted");
    }
}

#[test]
fn a_blend_keeps_the_first_fit_that_passes_its_check() {
    // Fits of 10 and more fail SMLib's check, those of 20 and more fold or stray from the chains.
    let judge = |made: &u8| -> Result<Fit> { Ok([Fit::Passes, Fit::OnItsChains, Fit::Poor].into_iter().nth(usize::from(*made / 10)).unwrap()) };
    let failed = || -> Result<u8> { Err(KernelError::Failed("bridge: sample".into())) };
    let fit = |made: u8| move || -> Result<u8> { Ok(made) };
    let kept = |fits: &[&dyn Fn() -> Result<u8>]| first_passing(fits, judge);
    assert_eq!(kept(&[&fit(1), &fit(2), &fit(3)]).unwrap(), 1, "the square fit passes");
    assert_eq!(kept(&[&failed, &fit(2), &fit(3)]).unwrap(), 2, "the square fit fails to build");
    assert_eq!(kept(&[&fit(11), &fit(2), &fit(3)]).unwrap(), 2, "the square fit fails its check");
    assert_eq!(kept(&[&fit(11), &fit(12), &fit(3)]).unwrap(), 3, "both fail their check, the third passes");
    assert_eq!(kept(&[&fit(21), &fit(2), &fit(3)]).unwrap(), 2, "the square fit folds");
    assert_eq!(kept(&[&fit(11), &fit(12), &fit(13)]).unwrap(), 11, "none passes: the first on its chains");
    assert_eq!(kept(&[&fit(21), &fit(12), &fit(13)]).unwrap(), 12, "none passes: the first on its chains, though not the first");
    assert_eq!(kept(&[&fit(21), &fit(22), &failed]).unwrap(), 22, "none is any good: the last that builds");
    assert_eq!(kept(&[&fit(11), &failed, &failed]).unwrap(), 11, "the others fail to build");
    assert!(kept(&[&failed, &failed, &failed]).is_err(), "none builds");
    let stop = solidcore_ops::cancel::CancelToken::new();
    stop.cancel();
    let cancelled = solidcore_ops::cancel::within(&stop, || kept(&[&failed, &fit(2)]));
    assert!(cancelled.is_err(), "a cancelled build is not built again");
}

#[test]
fn a_refit_stops_at_a_failed_rebuild_with_the_nearest_fit_and_at_a_cancel_with_it() {
    // Each rebuild on `count` stations lies 1 / count off; from 161 stations on, rebuilds fail.
    let build = |count: usize| -> Result<(usize, f64)> {
        if count >= 161 {
            return Err(KernelError::Failed("bridge: sample".into()));
        }
        Ok((count, 1.0 / count as f64))
    };
    let first = (41, 1.0 / 41.0);
    assert_eq!(refine(first, 41, false, build).unwrap().0, 81, "the nearest that built");
    let stop = solidcore_ops::cancel::CancelToken::new();
    let cancelled = solidcore_ops::cancel::within(&stop, || {
        refine(first, 41, false, |count| {
            if count >= 161 {
                stop.cancel();
            }
            build(count)
        })
    });
    assert!(cancelled.is_err(), "a cancelled rebuild is not taken for a failed one");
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
    let (near_corner, _) = support.station(Vec3::new(10.0, 0.0, 0.005), &down, None, &mut walk, true).unwrap();
    assert!(near_corner.bend.is_finite() && near_corner.bend_change.is_finite());
    assert_eq!(walk.step, initial_step, "walk.step must remain local per station");

    // Subsequent interior station still uses the initial step and reads exact cylinder curvature.
    support.range = orig_range;
    let around = |_n: Vec3| Ok(Vec3::new(0.0, 1.0, 0.0));
    let (interior, _) = support.station(Vec3::new(10.0, 0.0, 10.0), &around, None, &mut walk, true).unwrap();
    assert!((interior.bend - Vec3::new(-0.1, 0.0, 0.0)).len() < 1e-5, "{:?}", interior.bend);
    assert!(interior.bend_change.is_finite() && (interior.bend_change - Vec3::new(0.0, -0.01, 0.0)).len() < 1e-4, "{:?}", interior.bend_change);
    assert_eq!(walk.step, initial_step);
}
