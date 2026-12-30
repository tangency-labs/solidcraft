//! What a sphere's own parameterisation must not change in a blend beside it: its seam at a
//! corner (T-7759), where a section circle of it starts (#36541, at its test), beside a rim that
//! it does not meet (#22901, at its tests), and where its poles lie (#41978, at its tests).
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
use solidcore_ops::cancel::{self, CancelToken};
use solidcore_ops::{
    blend, chamfer_sides_facing, make_box, make_cylinder, make_sphere, Blend, Body, BooleanOp,
    ChamferSecond, CheckLevel, Corners,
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

/// The three edges that meet at the corner of [`corner_rounded`], each by a point on it.
const AT_CORNER: [[f64; 3]; 3] = [
    [8.0, 0.0, 49.355_850_717_012_27],
    [0.0, 8.0, 49.355_850_717_012_27],
    [0.0, 0.0, 60.0],
];

/// The sphere r 50 at the origin and the box 20 x 20 x 75 from it along +Z, joined, the box
/// turned about X by `turn` degrees before the join (the sphere's axis stays on Z, so at 0 the
/// box's upright edge leaves the sphere at its pole, at -90 on its equator); its edges through
/// `picks` (turned with it) rounded `r`, with every fix on as the app runs.
fn corner_rounded(turn: f64, picks: &[[f64; 3]], r: f64) -> Body {
    all_fixes();
    let sphere = make_sphere([0.0; 3], 50.0).unwrap();
    let bx = make_box([0.0; 3], [20.0, 20.0, 75.0]).unwrap();
    let a = turn.to_radians();
    bx.transform(&rotation([0.0; 3], [1.0, 0.0, 0.0], a).unwrap())
        .unwrap();
    let b = boolean(sphere, bx, BooleanOp::Union).unwrap().unwrap();
    let edges: Vec<usize> = picks
        .iter()
        .map(|&[x, y, z]| {
            edge_at(
                &b,
                [x, y * a.cos() - z * a.sin(), y * a.sin() + z * a.cos()],
            )
        })
        .collect();
    let made = blend(&b, Blend::Round, &edges, &[r], &[], Corners::Filled).unwrap();
    assert_eq!(made.dropped, vec![false; picks.len()]);
    b.check_solid().unwrap();
    assert!(b.check(CheckLevel::All).unwrap().is_valid());
    b
}

/// The volume (within 1e-7 of it) and area (1e-6) of the rounds with the corner on the pole are
/// those with it on the equator, off the seam: a sphere is the same all round. Gives the volume.
fn same_at_pole_and_equator(picks: &[[f64; 3]], r: f64) -> f64 {
    let (pole, equator) = (
        corner_rounded(0.0, picks, r),
        corner_rounded(-90.0, picks, r),
    );
    let (v, w) = (volume(&pole), volume(&equator));
    assert!(
        (v - w).abs() <= 1e-7 * w,
        "{picks:?} r {r}: volume {v} vs {w}"
    );
    let (a, c) = (area(&pole), area(&equator));
    assert!(
        (a - c).abs() <= 1e-6 * c,
        "{picks:?} r {r}: area {a} vs {c}"
    );
    w
}

/// A corner on the sphere's pole (tangency-labs/solidcraft#36573). The seam stops short of it, at
/// the box's next corner, and every seam ends at the pole: turned off that next corner, it ran
/// into the patch the three rounds share at the pole, which came out 14.74 mm^2 of 47.82 (the
/// volume 11.64 mm^3 too large at r 4). The volumes named are 0.69.0's, which it gives with the
/// corner on the pole, on +Y, -Y and -X alike.
#[test]
fn a_corner_on_the_spheres_pole_rounds_as_one_on_its_equator() {
    for (r, want) in [(2.0, 534721.2328), (4.0, 534750.2516), (6.0, 534787.6033)] {
        let v = same_at_pole_and_equator(&AT_CORNER, r);
        assert!(
            (v - want).abs() <= 1e-7 * want,
            "r {r}: volume {v} vs {want}"
        );
    }
}

/// Fewer than three of the edges at the pole rounded: no patch there, and the seam is turned off
/// the box's next corner, without which all but the two arcs are refused, as in 0.69.0.
#[test]
fn rounds_that_only_end_at_the_spheres_pole_build_as_on_its_equator() {
    let [arc, other_arc, _] = AT_CORNER;
    let next_arc = [20.0, 8.0, (50.0_f64 * 50.0 - 464.0).sqrt()];
    let next_upright = [20.0, 0.0, 60.0];
    for r in [2.0, 4.0, 6.0] {
        for (picks, at_4) in [
            (vec![arc], Some(534772.033)),
            (vec![arc, next_arc], Some(534796.874)),
            (vec![arc, next_arc, next_upright], Some(534695.644)),
            (vec![arc, other_arc], None),
            (vec![arc, next_upright], Some(534672.991)),
        ] {
            let v = same_at_pole_and_equator(&picks, r);
            if let (Some(want), true) = (at_4, r == 4.0) {
                assert!(
                    (v - want).abs() <= 1e-7 * want,
                    "{picks:?}: volume {v} vs {want}"
                );
            }
        }
    }
}

/// As [`corner_rounded`] with the box's upright edge on the pole, the box turned about the
/// sphere's axis by `spin` degrees before the join.
fn corner_rounded_about(spin: f64, picks: &[[f64; 3]], r: f64) -> Body {
    all_fixes();
    let sphere = make_sphere([0.0; 3], 50.0).unwrap();
    let bx = make_box([0.0; 3], [20.0, 20.0, 75.0]).unwrap();
    let a = spin.to_radians();
    bx.transform(&rotation([0.0; 3], [0.0, 0.0, 1.0], a).unwrap())
        .unwrap();
    let b = boolean(sphere, bx, BooleanOp::Union).unwrap().unwrap();
    let edges: Vec<usize> = picks
        .iter()
        .map(|&[x, y, z]| {
            edge_at(
                &b,
                [x * a.cos() - y * a.sin(), x * a.sin() + y * a.cos(), z],
            )
        })
        .collect();
    let made = blend(&b, Blend::Round, &edges, &[r], &[], Corners::Filled)
        .unwrap_or_else(|e| panic!("spin {spin}, r {r}, {picks:?}: {e:?}"));
    assert_eq!(made.dropped, vec![false; picks.len()]);
    b.check_solid().unwrap();
    assert!(b.check(CheckLevel::All).unwrap().is_valid());
    b
}

/// A corner on the sphere's pole, whichever way it points about the axis
/// (tangency-labs/solidcraft#36945 and #36944). The sphere is the same all round and the box
/// turned about its axis is the same solid turned, so each volume and area is that of the corner
/// on the equator, off the seam and the poles. Where neither of the box's sides lay on the seam,
/// the seam was one more edge at the pole: the two arcs came out 1.08 mm^3 short at r 4 and the
/// three edges were refused. One arc alone, the seam along the other side's arc, was not a closed
/// solid (the first arc turned 270 degrees, the other one as built).
#[test]
fn a_corner_on_the_spheres_pole_rounds_the_same_whichever_way_it_points() {
    let [arc, other_arc, upright] = AT_CORNER;
    for r in [2.0, 4.0, 6.0] {
        for picks in [
            vec![arc],
            vec![arc, other_arc],
            vec![arc, other_arc, upright],
            vec![other_arc],
        ] {
            let equator = corner_rounded(-90.0, &picks, r);
            let (w, c) = (volume(&equator), area(&equator));
            for spin in [0.0, 37.0, 90.0, 180.0, 270.0] {
                let turned = corner_rounded_about(spin, &picks, r);
                let (v, a) = (volume(&turned), area(&turned));
                assert!(
                    (v - w).abs() <= 1e-7 * w,
                    "{picks:?} r {r} turned {spin}: volume {v} vs {w}"
                );
                assert!(
                    (a - c).abs() <= 1e-6 * c,
                    "{picks:?} r {r} turned {spin}: area {a} vs {c}"
                );
            }
        }
    }
}

/// The ball r 40 at the origin and a cylinder r 13 along Z, its axis 20 from the centre in the
/// direction `turn` degrees about Z, put together by `op`; and a point of the upper rim.
fn off_centre_cylinder(turn: f64, op: BooleanOp) -> (Body, [f64; 3]) {
    let (s, c) = turn.to_radians().sin_cos();
    let cylinder = make_cylinder([20.0 * c, 20.0 * s, -60.0], 13.0, 120.0).unwrap();
    let ball = make_sphere([0.0; 3], 40.0).unwrap();
    // the rim's point furthest from the ball's axis, 33 from it
    let at = [33.0 * c, 33.0 * s, 511.0_f64.sqrt()];
    (boolean(ball, cylinder, op).unwrap().unwrap(), at)
}

/// #22901: the ball is the same all round Z, so its rim with an off-centre cylinder takes the same
/// chamfer or round in every direction. At 45 degrees the rim passes 1.14 from the ball's seam
/// without meeting it, and the blend's line on the ball crosses the seam twice. The chamfer of the
/// bore's rim then took 25.36 off for 88.59, and the other three were refused.
/// At 135 degrees the seam is out of reach.
#[test]
fn a_blend_on_a_rim_beside_the_balls_seam_is_the_one_on_a_rim_away_from_it() {
    all_fixes();
    let blended = |turn: f64, op: BooleanOp, kind: Blend| {
        let (b, at) = off_centre_cylinder(turn, op);
        let whole = volume(&b);
        let edge = common::nearest_edge(&b, at);
        blend(&b, kind, &[edge], &[1.5], &[], Corners::Filled)
            .unwrap_or_else(|e| panic!("{turn} degrees, {op:?}, {kind:?}: {e:?}"));
        b.check_solid().unwrap();
        (volume(&b) - whole).abs()
    };
    for (op, kind) in [
        (BooleanOp::Subtract, Blend::Chamfer),
        (BooleanOp::Subtract, Blend::Round),
        (BooleanOp::Union, Blend::Chamfer),
        (BooleanOp::Union, Blend::Round),
    ] {
        let (beside, away) = (blended(45.0, op, kind), blended(135.0, op, kind));
        assert!(
            (beside / away - 1.0).abs() < 1e-5,
            "{op:?}, {kind:?}: {beside} beside the seam, {away} away from it"
        );
    }
}

/// The most cancellation polls a round over the ball's pole takes in
/// [`a_round_over_the_balls_pole_is_the_one_away_from_it`]: 65,322 and 73,831 there, and about
/// 70,000 and 29,000 more with the ball turned about Z as well.
const MOST_POLLS: u64 = 90_000;

/// #22901: a bore's rim nearer to the ball's pole than the round's size. The round lies over the
/// pole, where the ball's seam ends however the ball is turned about Z, so that turn is not tried:
/// its pass took up to minutes to be refused like the pass before it. The round builds on the ball
/// placed with its poles elsewhere (#41978), and takes what it takes on the same part made about Y,
/// with the pole and the seam out of reach.
#[test]
fn a_round_over_the_balls_pole_is_the_one_away_from_it() {
    all_fixes();
    for (ball, bore, off, turn, r) in [
        (94.45_f64, 30.698, 31.17, 252.17_f64, 0.9209),
        (32.384, 13.182, 13.402, 155.92, 1.0546),
    ] {
        // the rim's point nearest the ball's axis
        let near = off - bore;
        let height = (ball * ball - near * near).sqrt();
        let rounded = |turn: f64, about_y: bool| {
            let (s, c) = turn.to_radians().sin_cos();
            let cylinder =
                make_cylinder([off * c, off * s, -3.0 * ball], bore, 6.0 * ball).unwrap();
            let mut at = [near * c, near * s, height];
            if about_y {
                let turned =
                    rotation([0.0; 3], [1.0, 0.0, 0.0], std::f64::consts::FRAC_PI_2).unwrap();
                cylinder.transform(&turned).unwrap();
                at = [at[0], -at[2], at[1]];
            }
            let whole = make_sphere([0.0; 3], ball).unwrap();
            let part = boolean(whole, cylinder, BooleanOp::Subtract)
                .unwrap()
                .unwrap();
            let before = volume(&part);
            let edge = common::nearest_edge(&part, at);
            let counted = CancelToken::after_polls(u64::MAX);
            cancel::within(&counted, || {
                blend(&part, Blend::Round, &[edge], &[r], &[], Corners::Filled)
            })
            .unwrap_or_else(|e| panic!("ball {ball}, about Y {about_y}: {e:?}"));
            part.check_solid().unwrap();
            if !about_y {
                let polls = counted.polls().unwrap();
                assert!(polls < MOST_POLLS, "ball {ball}: {polls} polls");
            }
            before - volume(&part)
        };
        let (over, away) = (rounded(turn, false), rounded(180.0, true));
        assert!(
            (over / away - 1.0).abs() < 1e-5,
            "ball {ball}: {over} over the pole, {away} away from it"
        );
    }
}

/// The ball of radius `r_ball` about the origin, cut by a cylinder of radius `r` about the axis
/// through its centre leaning `lean` degrees from +Z towards `toward` degrees about it: from
/// `from` along that axis to well past the ball.
fn ball_cut_along(r_ball: f64, r: f64, from: f64, lean: f64, toward: f64) -> Body {
    let tool = make_cylinder([0.0, 0.0, from], r, 4.0 * r_ball).unwrap();
    for (axis, by) in [([0.0, 1.0, 0.0], lean), ([0.0, 0.0, 1.0], toward)] {
        tool.transform(&rotation([0.0; 3], axis, by.to_radians()).unwrap())
            .unwrap();
    }
    let ball = make_sphere([0.0; 3], r_ball).unwrap();
    boolean(ball, tool, BooleanOp::Subtract).unwrap().unwrap()
}

/// The edges of `b` between two faces whose middles lie `height` along the axis of
/// [`ball_cut_along`]: the cut's rim there, in the pieces the seams leave it in.
fn rim_at(b: &Body, height: f64, lean: f64, toward: f64) -> Vec<usize> {
    let (lean, toward) = (lean.to_radians(), toward.to_radians());
    let axis = [
        lean.sin() * toward.cos(),
        lean.sin() * toward.sin(),
        lean.cos(),
    ];
    let (k, brep) = kernel_copy(b);
    let rim: Vec<usize> = brep
        .edge_list()
        .iter()
        .enumerate()
        .filter(|&(_, &e)| {
            let on = brep.edge(e).unwrap().interval;
            let curve = edge::curve(&brep, e).unwrap().unwrap();
            let mid = curve
                .evaluate_point(&k, 0.5 * (on.min() + on.max()))
                .unwrap();
            let along = mid.x * axis[0] + mid.y * axis[1] + mid.z * axis[2];
            edge::faces(&brep, e, None).unwrap().len() == 2 && (along - height).abs() < 1e-6
        })
        .map(|(i, _)| i)
        .collect();
    assert!(!rim.is_empty(), "a rim at {height}");
    rim
}

/// What a chamfer takes off the rim, of radius `r`, where a form of revolution about an axis
/// through the centre of a ball of radius `r_ball` cuts it. In the half plane of the distance
/// from the axis and the height along it, the rim is `E = (r, sqrt(r_ball^2 - r^2))`, the foot on
/// the ball `Q` is the chord `on_ball` from `E`, turned `2 asin(on_ball / (2 r_ball))` about the
/// centre away from the axis, and the foot on the form is `foot`. The section between the arc from
/// `E` to `Q`, the line from `Q` to `foot` and the form's straight side back to `E`, turned
/// about the axis: `|closed integral of pi x^2 dh|`, for the arc `pi r_ball^3 (sin t - sin^3 t / 3)`
/// between its angles, for a line `pi (h1 - h0) (x0^2 + x0 x1 + x1^2) / 3`.
fn chamfer_takes(r_ball: f64, r: f64, on_ball: f64, foot: [f64; 2]) -> f64 {
    let rim = [r, (r_ball * r_ball - r * r).sqrt()];
    let from = rim[1].atan2(rim[0]);
    let to = from - 2.0 * (on_ball / (2.0 * r_ball)).asin();
    let on = [r_ball * to.cos(), r_ball * to.sin()];
    let arc = |t: f64| r_ball.powi(3) * (t.sin() - t.sin().powi(3) / 3.0);
    let line =
        |a: [f64; 2], b: [f64; 2]| (b[1] - a[1]) * (a[0] * a[0] + a[0] * b[0] + b[0] * b[0]) / 3.0;
    std::f64::consts::PI * (arc(to) - arc(from) + line(on, foot) + line(foot, rim)).abs()
}

/// #41978: a ball of radius 10 with a bore of radius 6 through its centre, the bore leaning 45
/// degrees. The ball's pole lies on its face 8.13 degrees, 1.418 mm, from the bore's rim, and a
/// blend that reaches past it was refused: a chamfer of 1.4 mm built and one of 2 mm did not,
/// though the ball is the same whichever way the bore runs. Chamfers of one distance and of two
/// take what [`chamfer_takes`] gives, and a round takes what it takes with the bore along Z.
#[test]
fn a_leaning_bore_s_rim_is_blended_past_the_ball_s_pole() {
    all_fixes();
    let bored = |lean: f64| ball_cut_along(10.0, 6.0, -20.0, lean, 0.0);
    let before = volume(&bored(45.0));
    for (on_ball, down) in [(1.4, 1.4), (2.0, 2.0), (6.0, 6.0), (3.0, 2.0)] {
        let b = bored(45.0);
        let rim = rim_at(&b, 8.0, 45.0, 0.0);
        if on_ball == down {
            blend(&b, Blend::Chamfer, &rim, &[on_ball], &[], Corners::Filled).unwrap();
        } else {
            let second = ChamferSecond::Distance(down);
            chamfer_sides_facing(&b, &rim, on_ball, second, [1.0, 0.0, 1.0]).unwrap();
        }
        assert!(b.check(CheckLevel::All).unwrap().is_valid());
        let want = chamfer_takes(10.0, 6.0, on_ball, [6.0, 8.0 - down]);
        let took = before - volume(&b);
        assert!(
            (took - want).abs() < 1e-6 * want,
            "{on_ball} by {down}: {took}, not {want}"
        );
    }
    let round = |lean: f64| {
        let b = bored(lean);
        let rim = rim_at(&b, 8.0, lean, 0.0);
        blend(&b, Blend::Round, &rim, &[1.0], &[], Corners::Filled).unwrap();
        assert!(b.check(CheckLevel::All).unwrap().is_valid());
        before - volume(&b)
    };
    let (leaning, upright) = (round(45.0), round(0.0));
    assert!(
        (leaning - upright).abs() < 1e-5 * upright,
        "round 1: {leaning}, not {upright}"
    );
}

/// #41978 where both of the ball's poles lie on its face and its seam runs from one to the other
/// without meeting the rim: a ball of radius 20 cut flat square to a line leaning 35 degrees, away
/// from the seam, the flat 6 in radius. The ball is placed with its axis along that line for the
/// blend, and its old poles are no longer points of it. Left on the face, they made the chamfered
/// body fail its check.
#[test]
fn a_leaning_flat_s_rim_is_chamfered_with_both_of_the_ball_s_poles_beside_it() {
    all_fixes();
    let height = (400.0_f64 - 36.0).sqrt();
    let cut = || ball_cut_along(20.0, 15.0, height, 35.0, 170.0);
    let before = volume(&cut());
    let b = cut();
    let rim = rim_at(&b, height, 35.0, 170.0);
    blend(&b, Blend::Chamfer, &rim, &[4.0], &[], Corners::Filled).unwrap();
    assert!(b.check(CheckLevel::All).unwrap().is_valid());
    let want = chamfer_takes(20.0, 6.0, 4.0, [2.0, height]);
    let took = before - volume(&b);
    assert!((took - want).abs() < 1e-6 * want, "{took}, not {want}");
}
