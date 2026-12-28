//! What a sphere's own parameterisation must not change in a blend beside it: its seam at a
//! corner (T-7759), where a section circle of it starts (#36541, at its test), and where it
//! crosses a bore's rim (#22901, at its test).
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

/// The ball r 3 at the origin with a bore r 1.5 along Z cut through it, the bore's axis 1 from
/// the ball's centre in the direction `turn` degrees about Z. The bore's own seam lies at
/// acos(0.8178681931579773) (35.12 degrees) from +X, clear of the ball's seam, so the two seams cut
/// each rim into a longer and a shorter half.
fn off_centre_bore(turn: f64) -> Body {
    let (s, c) = turn.to_radians().sin_cos();
    let bore = make_cylinder([c, s, -5.0], 1.5, 10.0).unwrap();
    let seam = 0.817_868_193_157_977_3_f64.acos();
    bore.transform(&rotation([c, s, 0.0], [0.0, 0.0, 1.0], seam).unwrap())
        .unwrap();
    let ball = make_sphere([0.0; 3], 3.0).unwrap();
    boolean(ball, bore, BooleanOp::Subtract).unwrap().unwrap()
}

/// The two halves of [`off_centre_bore`]'s upper rim, the longer first.
fn upper_rim(b: &Body, turn: f64) -> [usize; 2] {
    let (s, c) = turn.to_radians().sin_cos();
    let (k, brep) = kernel_copy(b);
    let mut halves = Vec::new();
    for (i, &e) in brep.edge_list().iter().enumerate() {
        let interval = brep.edge(e).unwrap().interval;
        let curve = edge::curve(&brep, e).unwrap().unwrap();
        let at = |f: f64| {
            let t = interval.min() + f * (interval.max() - interval.min());
            curve.evaluate_point(&k, t).unwrap()
        };
        let mid = at(0.5);
        let on_bore = ((mid.x - c).hypot(mid.y - s) - 1.5).abs() < 1e-3;
        // (a seam of the bore runs straight down it, its middle at z 0)
        if on_bore && mid.z > 0.5 {
            let long: f64 = (0..32_u32)
                .map(|n| at(f64::from(n) / 32.0).distance(at(f64::from(n + 1) / 32.0)))
                .sum();
            halves.push((long, i));
        }
    }
    halves.sort_by(|a, b| b.0.total_cmp(&a.0));
    assert_eq!(halves.len(), 2, "the rim's two halves");
    [halves[0].1, halves[1].1]
}

/// The volume a chamfer of `d` on both faces takes off [`off_centre_bore`]'s upper rim, to first
/// order in `d`: `d^2 / 2` times the integral of `sin psi` along the rim, `psi` the angle between
/// the two faces' normals. Smooth and periodic in the angle about the bore, so 2000 even steps
/// give it to rounding.
fn first_order_chamfer(d: f64) -> f64 {
    let steps = 2000_u32;
    let h = std::f64::consts::TAU / f64::from(steps);
    let sum: f64 = (0..steps)
        .map(|i| {
            let (s, c) = (f64::from(i) * h).sin_cos();
            let (x, y) = (1.0 + 1.5 * c, 1.5 * s);
            let z = (9.0 - x * x - y * y).sqrt();
            let dz = -(x * -1.5 * s + y * 1.5 * c) / z;
            let cos_psi = (x * c + y * s) / 3.0;
            (1.0 - cos_psi * cos_psi).sqrt() * (1.5_f64 * 1.5 + dz * dz).sqrt()
        })
        .sum();
    0.5 * d * d * h * sum
}

/// #22901: the ball is the same all round Z, so the same bore set off its centre in any
/// direction takes the same chamfer. Only the ball's seam then lies elsewhere on the rim. Beside
/// it the chamfer was refused at some directions and sizes, and built at the sizes next to them:
/// - with the longer half picked (the chamfer runs on into the other), the section at the seam's
///   end was looked for on one side of the seam only, and one on the far rim was taken;
/// - with both halves picked, the bore's seam was turned onto the ball's, where the halves meet.
#[test]
fn a_chamfer_on_an_off_centre_bores_rim_is_the_same_all_round_the_ball() {
    all_fixes();
    let removed = |turn: f64, both: bool, d: f64| {
        let b = off_centre_bore(turn);
        let whole = volume(&b);
        let halves = upper_rim(&b, turn);
        let picks = if both { &halves[..] } else { &halves[..1] };
        let sizes = vec![d; picks.len()];
        blend(&b, Blend::Chamfer, picks, &sizes, &[], Corners::Filled)
            .unwrap_or_else(|e| panic!("{turn} degrees, both {both}, {d}: {e:?}"));
        b.check_solid().unwrap();
        whole - volume(&b)
    };
    // (`rel` measures against 1 at least, and these volumes are a few hundredths)
    let apart = |got: f64, want: f64| (got / want - 1.0).abs();
    for d in [0.08, 0.1] {
        let plain = removed(30.0, true, d);
        // the next order in d is about d / 10 of the first
        let first = first_order_chamfer(d);
        assert!(apart(plain, first) < 0.02, "{d}: {plain} against {first}");
        for (turn, both) in [(120.0, false), (130.0, false), (233.0, true)] {
            let got = removed(turn, both, d);
            assert!(
                apart(got, plain) < 1e-4,
                "{turn} degrees, both {both}, {d}: {got} against {plain}"
            );
        }
    }
}

/// #22901, the rim close to the ball's pole: a ball r 7.803 with a bore r 2.9 whose axis is 2.988
/// from the centre, so the rim passes 0.088 from the pole, and a chamfer of 0.087. There a section
/// found across the seam can be the wrong one of two. The chamfer takes the same off in every
/// direction of the bore, and never nothing without a message.
#[test]
fn a_chamfer_on_a_rim_close_to_the_balls_pole_takes_its_whole_share() {
    all_fixes();
    let mut wrong = Vec::new();
    for turn in [30.0_f64, 32.2, 45.0, 75.0] {
        let (s, c) = turn.to_radians().sin_cos();
        let bore = make_cylinder([2.988 * c, 2.988 * s, -23.409], 2.9, 46.818).unwrap();
        let ball = make_sphere([0.0; 3], 7.803).unwrap();
        let b = boolean(ball, bore, BooleanOp::Subtract).unwrap().unwrap();
        // (-0.7634, 0.4268) lies on the rim of the bore at 75 degrees
        let (ps, pc) = (turn - 75.0).to_radians().sin_cos();
        let at = [
            -0.7634 * pc - 0.4268 * ps,
            -0.7634 * ps + 0.4268 * pc,
            7.7538,
        ];
        // (the point is given to four decimals)
        let edge = common::nearest_edge(&b, at);
        let whole = volume(&b);
        match blend(&b, Blend::Chamfer, &[edge], &[0.087], &[], Corners::Filled) {
            Ok(_) => {
                b.check_solid().unwrap();
                let off = whole - volume(&b);
                if (off / 0.0639 - 1.0).abs() > 0.01 {
                    wrong.push(format!("{turn} degrees: {off} off"));
                }
            }
            Err(e) => wrong.push(format!("{turn} degrees: {e:?}")),
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}
