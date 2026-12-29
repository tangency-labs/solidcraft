//! Tests of the bridge core: the support surface's shape is read off a real body, and a bridge's
//! continuity is measured back off the surface it built.

use super::*;
use crate::{box_solid, cylinder};
use solidcraft_math::det::DetMath;

#[test]
fn nearest_distance_uses_a_point_on_the_curve_not_its_chord() {
    let frame =
        scx_num::frame::Frame::new(crate::scx::point([0.0; 3]), crate::scx::vector([0.0, 0.0, 1.0]), crate::scx::vector([1.0, 0.0, 0.0])).unwrap();
    let curve = Curve::Circle(scx_curve::Circle::new(frame, scx_num::units::Length::from_mm(1.0), scx_num::frame::Sense::Forward).unwrap());
    let end = std::f64::consts::FRAC_PI_2;
    let line = ChainLine {
        curves: vec![(curve, [0.0, end])],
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
    let ids = body.ids().unwrap();
    let f = body.scx().unwrap().face(body.face_id(face).unwrap()).unwrap();
    let outer = f.loops().next().unwrap();
    outer.uses().map(|u| (ids.edge_index(u.edge().id()).unwrap(), u.sense() == scx_num::frame::Sense::Forward)).collect()
}

/// The face of `body` (its index) whose surface contains `at`.
fn face_at(body: &Body, at: Vec3) -> usize {
    body.scx().unwrap().faces().position(|f| SurfaceEval::new(f.surface()).project(at, None, 1e-6).is_some()).unwrap()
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
    let plane = solidcraft_values::Plane { origin: Vec3::new(x, 0.0, 0.0), x: Vec3::Y, y: Vec3::Z };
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
                let p = surf.point([u, v0]).unwrap();
                assert!((p - Vec3::new(cut.x, cut.y, p.z)).len() < 1e-8, "{name} {order:?} {u}: {p:?}");
                let [d1, d2, d3] = surf.line_derivatives([u, v0], [0.0, 1.0]).unwrap();
                let (t, k, change) = shape(d1, d2, d3).unwrap();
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
    let support = Support::of(&sheet, 0, 20.0).unwrap();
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

/// #764's stitched blend: two boxes, a blend sheet from an edge of one to an edge of the other,
/// sewn to both. Each sewn edge is a box edge already shared by two faces, so the sewn body has
/// three faces on it (non-manifold), which scx_stitch does not build yet (`EdgePending::Radial`).
/// The repro dump holds the two boxes and the unsewn blend sheet.
#[test]
fn a_blend_stitched_to_two_boxes_edges_is_one_body() {
    let a = crate::box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(40.0, 10.0, 10.0)).unwrap();
    let b = crate::box_solid(Vec3::new(0.0, 20.0, 5.0), Vec3::new(40.0, 30.0, 15.0)).unwrap();
    let orders = [Continuity::G2, Continuity::G1];
    let (pa, pb) = ([Vec3::new(20.0, 10.0, 10.0)], [Vec3::new(20.0, 20.0, 15.0)]);
    let (sheet, _) = blend_between(&a, &pa, &b, &pb, orders, [0.5, 0.0], None, None, 41, false).unwrap();
    let case = "stitch_blend_sheet_to_box_edges";
    crate::test_repro::dump(case, &[("box_a", &a), ("box_b", &b), ("blend_sheet", &sheet)]);
    let sewn = crate::stitch(&[&a, &b, &sheet], 1e-6);
    crate::test_repro::note(
        case,
        &format!("scx_stitch::stitch([box_a, box_b, blend_sheet], Want::Closed): {:?}", sewn.as_ref().map(|s| s.face_count())),
    );
    let sewn = sewn.unwrap();
    assert_eq!(sewn.face_count(), 13);
}

/// A blend stitched along one straight edge of each body is joined there and free only at its two
/// ends, whether the bodies are blocks (which stay closed, so the shells are as many as before) or
/// open sheets. Two blocks have 12 edges each and the strip between them 4, two of them shared.
#[test]
fn a_strip_stitched_to_one_edge_of_each_body_is_free_only_at_its_ends() {
    let block = |y: f64, z: f64| box_solid(Vec3::new(0.0, y, z), Vec3::new(40.0, y + 10.0, z + 10.0)).unwrap();
    for rise in [0.0, 5.0] {
        let (a, b) = (block(0.0, 0.0), block(20.0, rise));
        let (from, to) = (Vec3::new(20.0, 10.0, 10.0), Vec3::new(20.0, 20.0, 10.0 + rise));
        for open in [false, true] {
            // Open: the block without its bottom, whose four edges there are free.
            let given = |b: &Body, middle: Vec3| {
                let bottom = b.face_at(middle, 1e-6).unwrap();
                if open { crate::remove_faces(b, &[bottom]).unwrap() } else { b.clone() }
            };
            let (a, b) = (given(&a, Vec3::new(20.0, 5.0, 0.0)), given(&b, Vec3::new(20.0, 25.0, rise)));
            let (made, _) = blend_between(&a, &[from], &b, &[to], [Continuity::G1; 2], [0.0, 0.0], None, None, 9, true)
                .unwrap_or_else(|e| panic!("rise {rise}, open {open}: {e}"));
            assert_eq!(made.edge_count(), 12 + 12 + 4 - 2, "rise {rise}, open {open}");
            assert_eq!(made.open_edge_count().unwrap(), if open { 4 + 4 + 2 } else { 2 }, "rise {rise}, open {open}");
        }
    }
}

/// The outlines of two blocks, Low 16 x 12.8 (z 0 to 10) and High 8 x 6.4 (z 40 to 50), both centred on
/// the z axis, blended and stitched. Each side of the outline is a face of its own, and neighbours
/// share the edge that runs from corner to corner, so the blend stays on the edges beside a corner too
/// and sews: the blocks' twelve faces less the two caps it covers, and its four (APP-136, scx PF11619).
///
/// Volume: High's outline is Low's at half the size, corner over corner, and both walls are left
/// straight along z. So the section at v is Low's outline scaled by k = 1 - w / 2, where w is the
/// sum of the later half of the Bernstein polynomials of degree 2 c - 1 (c conditions at each end), and
/// a station's height is z = 10 + 30 w + (chord / 3) (sum of j B_j / n over the first half - sum of
/// (n - j) B_j / n over the later half). The blend holds 204.8 times the integral of k^2 dz, with the
/// chord's mean over the outline. At G0 that is the frustum 10 (204.8 + 51.2 + 102.4) = 3584; the
/// blocks add 2560. The outlines are straight and a chord changes smoothly along them, so the cubic
/// through the stations holds each volume well within 1e-4.
#[test]
fn a_blend_between_two_outlines_turns_their_corners_and_sews() {
    let low = box_solid(Vec3::new(-8.0, -6.4, 0.0), Vec3::new(8.0, 6.4, 10.0)).unwrap();
    let high = box_solid(Vec3::new(-4.0, -3.2, 40.0), Vec3::new(4.0, 3.2, 50.0)).unwrap();
    let rim = |x: f64, y: f64, z: f64| [Vec3::new(0.0, -y, z), Vec3::new(x, 0.0, z), Vec3::new(0.0, y, z), Vec3::new(-x, 0.0, z)];
    let (from, to) = (rim(8.0, 6.4, 10.0), rim(4.0, 3.2, 40.0));
    for (order, want) in [(Continuity::G0, 6144.0), (Continuity::G1, 6163.693349), (Continuity::G2, 6174.211388), (Continuity::G3, 6180.953721)] {
        for (a, pa, b, pb) in [(&low, &from, &high, &to), (&high, &to, &low, &from)] {
            let (made, gap) = blend_between(a, pa, b, pb, [order; 2], [0.0; 2], None, None, 41, true).unwrap_or_else(|e| panic!("{order:?}: {e}"));
            assert!(gap <= made.tolerance(), "{order:?}: {gap} off the outlines");
            assert_eq!((made.face_count(), made.open_edge_count().unwrap()), (14, 0), "{order:?}");
            assert!(!made.is_surface(), "{order:?}: not closed");
            let volume = made.volume_at(1e-7).unwrap();
            assert!((volume - want).abs() < 1e-4, "{order:?}: volume {volume}, {want} by its sections");
        }
        // Unsewn it is one sheet of the four faces, open along the two outlines only.
        let (sheet, _) = blend_between(&low, &from, &high, &to, [order; 2], [0.0; 2], None, None, 41, false).unwrap();
        assert_eq!((sheet.face_count(), sheet.open_edge_count().unwrap(), sheet.shell_count()), (4, 8, 1), "{order:?}");
    }
}

/// A chain along a block's top front edge and down its corner: the blend leaves the first edge along the
/// top and the second along the front, and those two meet along the first edge itself, so no
/// direction leads on from both. Refused with the corner named; at G0, as the refusal says, it builds.
#[test]
fn a_corner_no_direction_leads_on_from_is_refused_at_its_place() {
    let bar = |x: f64, y: f64| box_solid(Vec3::new(x, y, 0.0), Vec3::new(x + 10.0, y + 8.0, 6.0)).unwrap();
    let (a, b) = (bar(0.0, 0.0), bar(20.0, 16.0));
    let picks = |x: f64, y: f64| [Vec3::new(x + 5.0, y, 6.0), Vec3::new(x + 10.0, y, 3.0), Vec3::new(x + 10.0, y + 4.0, 0.0)];
    let made = |order: Continuity| blend_between(&a, &picks(0.0, 0.0), &b, &picks(20.0, 16.0), [order; 2], [0.0; 2], None, None, 25, false);
    let refused = made(Continuity::G1).unwrap_err().to_string();
    assert!(refused.contains("can't leave the corner at (10.000, 0.000, 6.000)") && refused.contains("use G0"), "{refused}");
    let (sheet, _) = made(Continuity::G0).unwrap();
    assert_eq!(sheet.face_count(), 3, "a face for each edge");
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
        let paired = pair_with(&low.stations(41, 0.0, false).unwrap(), &high).unwrap();
        assert_eq!(paired[0].p, high.samples[0].p, "gap {gap}: the blend's seam is off the rim's vertex");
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
    use solidcraft_values::{Loop2, Plane, Region2, Vec2};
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
    use solidcraft_values::{Loop2, Plane, Region2, Vec2};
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
    let frame = scx_num::frame::Frame::WORLD;
    let radius = scx_num::units::Length::from_mm(1.0);
    let circle = scx_curve::Curve::Circle(scx_curve::Circle::new(frame, radius, scx_num::frame::Sense::Forward).unwrap());
    let pi = std::f64::consts::PI;
    let tau = std::f64::consts::TAU;
    let c0 = circle.clone();
    let c1 = circle.clone();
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
    let single_curve = circle.clone();
    let single_end = curve_point(&single_curve, tau - gap).unwrap();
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
    let mut support = Support::of(&cyl, f, 100.0).unwrap();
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

/// A flat ring from radius 25 to 40, and 20 above it a flat sheet whose rim is the closed cubic
/// through `through`: the two bodies, and a pick on each edge of the spline's rim.
fn ring_and_spline(through: &[[f64; 2]]) -> (Body, Body, Vec<Vec3>) {
    use solidcraft_values::{Loop2, Plane, Region2, Seg2, Vec2};
    let ring = Region2 { outer: Loop2::circle(Vec2::ZERO, 40.0), holes: vec![Loop2::circle(Vec2::ZERO, 25.0)] };
    let ring = crate::patch_region(&Plane::XY, &ring).unwrap();
    let points: Vec<_> = through.iter().chain(&through[..1]).map(|p| scx_num::vector2d::Point2::new(p[0], p[1])).collect();
    let v = |p: scx_num::vector2d::Point2| Vec2::new(p.x, p.y);
    let pieces = scx_planar::spline::fit_beziers(&points, scx_planar::spline::Closure::Closed).unwrap();
    let segs: Vec<Seg2> = pieces.iter().map(|&[a, b, c, d]| Seg2::Cubic { p0: v(a), p1: v(b), p2: v(c), p3: v(d) }).collect();
    let above = Plane { origin: Vec3::new(0.0, 0.0, 20.0), ..Plane::XY };
    let sheet = crate::patch_region(&above, &Region2 { outer: Loop2 { segs }, holes: vec![] }).unwrap();
    let picks = (0..sheet.edge_count()).map(|e| crate::curvature_comb::edge_middle(&sheet, e).unwrap().unwrap()).collect();
    (ring, sheet, picks)
}

/// The least distance of a bridge's face from the z axis, and the range of its normal's z along its
/// first boundary.
fn inside_and_lean(made: &Body) -> (f64, [f64; 2]) {
    let least = sample_grid(made, 361, 97).unwrap().iter().flatten().map(|p| p.x.det_hypot(p.y)).fold(f64::INFINITY, f64::min);
    let (surf, [[u0, u1], [v0, _]]) = the_face(made).unwrap();
    let lean = (0..360).map(|i| {
        let (_, su, sv) = surf.derivs(u0 + (u1 - u0) * f64::from(i) / 360.0, v0).unwrap();
        su.cross(sv).normalized().unwrap().z
    });
    (least, lean.fold([f64::INFINITY, f64::NEG_INFINITY], |[lo, hi], z| [lo.min(z), hi.max(z)]))
}

/// A blend from a flat ring's outer edge to a closed spline round it and above it carries the ring on
/// past that edge all the way round, whichever way the spline's middle lies from the ring's.
///
/// Truth: the spline stands outside radius 40 everywhere, so a face that leaves the ring's edge
/// outward runs outward all along each station, and no point of it is inside that edge. A cubic
/// through 41 even stations of the edge strays from it by `40 (2 pi / 40)^4 / 384`, 6.4e-5. The
/// face lies in the ring's plane along the edge, on one side of it: its normal is one of `±z` all round.
#[test]
fn a_blend_from_a_flat_ring_s_edge_leaves_it_outward_all_round() {
    let mut wrong = Vec::new();
    for (what, through) in [
        ("5 aside", [[65.0, 5.0], [15.0, 65.0], [-55.0, 5.0], [10.0, -60.0]]),
        ("10 aside", [[70.0, 10.0], [20.0, 65.0], [-50.0, 5.0], [10.0, -55.0]]),
        ("in line", [[0.0, 60.0], [65.0, 5.0], [5.0, -70.0], [-60.0, -5.0]]),
    ] {
        let (ring, sheet, picks) = ring_and_spline(&through);
        for g in [Continuity::G1, Continuity::G2] {
            for ring_first in [true, false] {
                let edge = [Vec3::new(0.0, -40.0, 0.0)];
                let made = if ring_first {
                    blend_between(&ring, &edge, &sheet, &picks, [g, Continuity::G0], [0.0; 2], None, None, 41, false)
                } else {
                    blend_between(&sheet, &picks, &ring, &edge, [Continuity::G0, g], [0.0; 2], None, None, 41, false)
                };
                let case = format!("{what}, {g:?}, ring first {ring_first}");
                match made {
                    Err(e) => wrong.push(format!("{case}: {e}")),
                    Ok((made, gap)) => {
                        let (least, [lo, hi]) = inside_and_lean(&made);
                        let lean = if ring_first { lo.abs().min(hi.abs()) < 1.0 - 1e-6 || lo * hi < 0.0 } else { false };
                        if least < 40.0 - 6.5e-5 || lean {
                            wrong.push(format!("{case}: least radius {least}, normal z {lo} to {hi}, gap {gap}"));
                        }
                    }
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}
