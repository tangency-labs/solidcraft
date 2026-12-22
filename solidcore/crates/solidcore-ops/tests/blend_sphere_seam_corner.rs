//! What a sphere's own parameterisation must not change in a blend beside it: its seam at a
//! corner (T-7759), and where a section circle of it starts (#36541, at its test).
//!
//! T-7759: a box set into a sphere, turned about the sphere's axis so that one of its bottom
//! corners lies on the sphere's seam (the meridian its seam edge runs on), all twelve of the
//! box's edges rounded r 5. A seam is only the sphere's parameterisation, and the sphere is
//! symmetric about Z, so the same box turned 15 degrees further, no corner on the seam, is the
//! same solid turned: its rounded volume and area are the same. On the seam the corner was built
//! lopsided (its patch 31.18 mm^2 against 77.49 at the other three, the rounds beside it larger):
//! the volumes differed by 3.27 mm^3 (5.5e-6 of it) and the areas by 0.82 mm^2 (2.2e-5). The
//! sphere is turned about its axis so its seam leaves the corner before the round is built; the
//! two then agree to 1.6e-7 (volume) and 4.2e-7 (area), the corners' fill patches being fitted on
//! each sphere's own parameterisation. The bound, 1e-6 of each, sits between the two.
#![allow(
    clippy::disallowed_methods, // closed-form placements, not ops geometry
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::panic,
    clippy::expect_used
)] // test helpers

mod common;

use common::{all_fixes, edge_at, kernel_copy, rel, volume};
use solidcore::topology::edge;
use solidcore_ops::affine::rotation;
use solidcore_ops::boolean::boolean;
use solidcore_ops::{
    blend, make_box, make_cylinder, make_sphere, Blend, Body, BooleanOp, CheckLevel, Corners,
};

/// The angle in degrees about +Z of the middle of `b`'s seam edge (both its sides on one face).
fn seam_angle(b: &Body) -> f64 {
    let (k, mut brep) = kernel_copy(b);
    let seams: Vec<_> = brep
        .edge_list()
        .to_vec()
        .into_iter()
        .filter(|&e| {
            edge::faces(&brep, e, None).unwrap().len() == 1
                && edge::is_seam(&k, &mut brep, e).unwrap()
        })
        .collect();
    assert_eq!(seams.len(), 1, "one seam edge");
    let e = seams[0];
    let interval = brep.edge(e).unwrap().interval;
    let mid = edge::curve(&brep, e)
        .unwrap()
        .unwrap()
        .evaluate_point(&k, 0.5 * (interval.min() + interval.max()))
        .unwrap();
    mid.y.atan2(mid.x).to_degrees()
}

/// The sphere r 50 at the origin and the box 50 x 50 x 75 standing on z 0, centred on Z and
/// turned about it so that its corner (25, 25) lies `off` degrees past the sphere's seam, joined;
/// the box's twelve edges rounded r 5.
fn rounded(off: f64) -> Body {
    let sphere = make_sphere([0.0; 3], 50.0).unwrap();
    let bx = make_box([-25.0, -25.0, 0.0], [50.0, 50.0, 75.0]).unwrap();
    let a = (seam_angle(&sphere) - 45.0 + off).to_radians();
    bx.transform(&rotation([0.0; 3], [0.0, 0.0, 1.0], a).unwrap())
        .unwrap();
    let b = boolean(sphere, bx, BooleanOp::Union).unwrap().unwrap();
    // every edge between two faces: the box's twelve (the boolean may leave a side's foot in two
    // pieces), not the sphere's seam
    let edges: Vec<usize> = {
        let (_, brep) = kernel_copy(&b);
        brep.edge_list()
            .iter()
            .enumerate()
            .filter(|&(_, &e)| edge::faces(&brep, e, None).unwrap().len() == 2)
            .map(|(i, _)| i)
            .collect()
    };
    blend(&b, Blend::Round, &edges, &[5.0], &[], Corners::Filled).unwrap();
    b.check_solid().unwrap();
    assert!(b.check(CheckLevel::All).unwrap().is_valid());
    b
}

/// The sum of `b`'s faces' areas.
fn area(b: &Body) -> f64 {
    let (rec, order) = b.to_record().unwrap();
    (0..rec.faces.len())
        .map(|i| b.face_area(&order, i, 1e-10).unwrap())
        .sum()
}

#[test]
fn a_corner_on_the_spheres_seam_rounds_as_one_off_it() {
    let (on, off) = (rounded(0.0), rounded(15.0));
    let (v_on, v_off) = (volume(&on), volume(&off));
    let (a_on, a_off) = (area(&on), area(&off));
    assert!(
        (v_on - v_off).abs() <= 1e-6 * v_on,
        "volume {v_on} vs {v_off}"
    );
    assert!(
        (a_on - a_off).abs() <= 1e-6 * a_on,
        "area {a_on} vs {a_off}"
    );
}

/// The volume the box 10 x 10 x 17.5 keeps when a ball of radius `r` about its top corner
/// (0, 0, 17.5) is cut out of it and its top edge along y = 0 is chamfered 1 mm. The ball takes
/// an eighth of itself, `pi r^3 / 6`. The chamfer takes the prism over the triangle
/// `y + w <= 1` (`w` the depth below the top), from the ball, `x = sqrt(r^2 - y^2 - w^2)`, to
/// `x = 10`: `5 - I`, with `I` the ball's `x` over the triangle. In polar coordinates, with
/// `m(t) = 1 / (cos t + sin t)` the triangle's far side, `I` is the integral over the quarter
/// turn of `(r^3 - (r^2 - m^2)^(3/2)) / 3`, smooth in `t`, by Simpson's rule in 200 steps.
fn chamfered_beside_a_ball_cut(r: f64) -> f64 {
    let f = |t: f64| {
        let m = 1.0 / (t.cos() + t.sin());
        (r.powi(3) - (r * r - m * m).powf(1.5)) / 3.0
    };
    let (n, quarter) = (200_u32, std::f64::consts::FRAC_PI_2);
    let h = quarter / f64::from(n);
    let inner: f64 = (1..n)
        .map(|i| f(f64::from(i) * h) * if i % 2 == 1 { 4.0 } else { 2.0 })
        .sum();
    let over_triangle = (f(0.0) + inner + f(quarter)) * h / 3.0;
    1750.0 - std::f64::consts::PI * r.powi(3) / 6.0 - (5.0 - over_triangle)
}

/// #36541: a chamfer that runs into a ball cut ends on the arc where its flat meets the ball.
/// The section circle's start, the direction of the edge, falls in the middle of that arc, and
/// the section comes back as the arc's two halves, neither from rail to rail: the chamfer was
/// refused with any second edge beside it (one edge alone was built another way). The far bottom
/// edge meets neither the ball nor the first chamfer, so its own 1 mm chamfer takes 5 mm^3 more.
#[test]
fn a_chamfer_into_a_ball_cut_takes_another_edge_with_it() {
    all_fixes();
    for (r, on_edge) in [(2.5, 6.25), (5.0, 7.5)] {
        let cut = || {
            let bx = make_box([0.0; 3], [10.0, 10.0, 17.5]).unwrap();
            let ball = make_sphere([0.0, 0.0, 17.5], r).unwrap();
            boolean(bx, ball, BooleanOp::Subtract).unwrap().unwrap()
        };
        let chamfered = |at: &[[f64; 3]]| {
            let b = cut();
            let edges: Vec<usize> = at.iter().map(|&p| edge_at(&b, p)).collect();
            blend(&b, Blend::Chamfer, &edges, &[1.0], &[], Corners::Filled).unwrap();
            assert!(b.check(CheckLevel::All).unwrap().is_valid());
            volume(&b)
        };
        let want = chamfered_beside_a_ball_cut(r);
        let (beside, far) = ([on_edge, 0.0, 17.5], [5.0, 10.0, 0.0]);
        let one = chamfered(&[beside]);
        assert!(rel(one, want) < 1e-6, "r {r}, one edge: {one} vs {want}");
        let two = chamfered(&[beside, far]);
        let want = want - 5.0;
        assert!(rel(two, want) < 1e-6, "r {r}, two edges: {two} vs {want}");
    }
}

/// #36541 on a cylinder: a hole of radius 1 through (5, 0, 17.5), leaning 35 degrees in the
/// plane of the edge, away from the piece of the edge chamfered. The chamfer's flat cuts it in an
/// ellipse whose angles start on the end arc. At `y` in from the wall and `w` below the top the
/// chamfer runs from x = 0 to the hole, `5 + w tan 35 - sqrt(1 - y^2) / cos 35`; over the triangle
/// `y + w <= 1` (area 1/2, the integral of `w` over it 1/6, that of `sqrt(1 - y^2)` pi/4 - 1/3)
/// it takes `5/2 + tan 35 / 6 - (pi/4 - 1/3) / cos 35`. The far bottom edge takes 5 mm^3 more.
#[test]
fn a_chamfer_into_a_leaning_hole_takes_another_edge_with_it() {
    all_fixes();
    let lean = 35.0_f64.to_radians();
    let hole = make_cylinder([5.0, 0.0, -30.0], 1.0, 80.0).unwrap();
    hole.transform(&rotation([5.0, 0.0, 17.5], [0.0, 1.0, 0.0], -lean).unwrap())
        .unwrap();
    let bx = make_box([0.0; 3], [10.0, 10.0, 17.5]).unwrap();
    let b = boolean(bx, hole, BooleanOp::Subtract).unwrap().unwrap();
    let before = volume(&b);
    let edges = [[0.3, 0.0, 17.5], [5.0, 10.0, 0.0]].map(|p| edge_at(&b, p));
    blend(&b, Blend::Chamfer, &edges, &[1.0], &[], Corners::Filled).unwrap();
    assert!(b.check(CheckLevel::All).unwrap().is_valid());
    let cut = std::f64::consts::FRAC_PI_4 - 1.0 / 3.0;
    let want = 2.5 + lean.tan() / 6.0 - cut / lean.cos() + 5.0;
    let took = before - volume(&b);
    assert!((took - want).abs() < 1e-5, "{took} vs {want}");
}
