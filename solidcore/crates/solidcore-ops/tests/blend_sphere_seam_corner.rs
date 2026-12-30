//! What a sphere's own parameterisation must not change in a blend beside it: its seam at a
//! corner (T-7759), where a section circle of it starts (#36541, at its test), and where its
//! poles lie (#41978, at its tests).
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
use solidcore::blend::chain_seams::{
    sphere_seam_turns_off_corners, sphere_seam_turns_onto_pole_edges, turn_seams,
};
use solidcore::topology::{edge, vertex};
use solidcore_ops::affine::rotation;
use solidcore_ops::boolean::boolean;
use solidcore_ops::prism::extrude_planar_regions;
use solidcore_ops::{
    blend, blend_with, chamfer_sides_facing, make_box, make_cylinder, make_sphere, Blend,
    BlendOptions, Body, BooleanOp, ChamferSecond, CheckLevel, Corners, Turn,
};
use solidcore_record::{Loop2, Plane, Region2, Vec2};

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

/// The exact input polygon, counter-clockwise, with its corner on the sphere's axis.
const HEXAGON: [[f64; 2]; 6] = [
    [0.0, 0.0],
    [6.4, 0.0],
    [9.2, 3.2],
    [7.6, 7.4],
    [2.8, 8.6],
    [-1.6, 4.6],
];

/// A six-sided post like the one of (solidcraft#39598), reflected in XZ when `mirror` is true,
/// spun about Z, then tilted about X. Its bottom is inside the ball and its top is z = 27.
/// Return the unrounded union and the two selected arcs' native indices.
fn hexagonal_post(spin: f64, tilt: f64, mirror: bool) -> (Body, Vec<usize>) {
    all_fixes();
    let context = format!("spin {spin}, tilt {tilt}, mirror {mirror}");
    let mut points: Vec<_> = HEXAGON
        .iter()
        .map(|&[x, y]| Vec2::new(x, if mirror { -y } else { y }))
        .collect();
    if mirror {
        points.reverse();
    }
    let region = Region2 {
        outer: Loop2::polygon(&points),
        holes: Vec::new(),
    };
    let post = extrude_planar_regions(&Plane::XY, &[region], 0.0, 27.0)
        .unwrap_or_else(|e| panic!("{context}: post: {e:?}"));
    let spin = spin.to_radians();
    let tilt = tilt.to_radians();
    for (axis, angle) in [([0.0, 0.0, 1.0], spin), ([1.0, 0.0, 0.0], tilt)] {
        let matrix = rotation([0.0; 3], axis, angle)
            .unwrap_or_else(|e| panic!("{context}: rotation: {e:?}"));
        post.transform(&matrix)
            .unwrap_or_else(|e| panic!("{context}: transform: {e:?}"));
    }
    let sphere = make_sphere([0.0; 3], 18.0).unwrap_or_else(|e| panic!("{context}: sphere: {e:?}"));
    let body = boolean(sphere, post, BooleanOp::Union)
        .unwrap_or_else(|e| panic!("{context}: union: {e:?}"))
        .unwrap_or_else(|| panic!("{context}: empty union"));
    let picks = [
        [3.2, 0.0, 313.76_f64.sqrt()],
        [-0.8, 2.3, 318.07_f64.sqrt()],
    ];
    let edges = picks
        .iter()
        .map(|&[x, y, z]| {
            let y = if mirror { -y } else { y };
            let (x, y) = (
                x * spin.cos() - y * spin.sin(),
                x * spin.sin() + y * spin.cos(),
            );
            edge_at(
                &body,
                [
                    x,
                    y * tilt.cos() - z * tilt.sin(),
                    y * tilt.sin() + z * tilt.cos(),
                ],
            )
        })
        .collect();
    (body, edges)
}

/// Two selected meridians share a mitre and keep their aligned seam. One arc instead ends
/// on the other wall and still needs the seam turned off its far corner. Count distinct
/// selected edges at the same pole, irrespective of reflection or selection order.
#[test]
fn only_a_shared_pole_mitre_keeps_its_aligned_seam() {
    for (spin, mirror, swap) in [
        (0.0, false, false),
        (37.0, false, true),
        (270.0, true, false),
    ] {
        for count in [1, 2] {
            let (body, mut picked) = hexagonal_post(spin, 0.0, mirror);
            if swap {
                picked.reverse();
            }
            let (mut k, mut brep) = kernel_copy(&body);
            let selected: Vec<_> = picked
                .iter()
                .take(count)
                .map(|&i| brep.edge_list()[i])
                .collect();
            let turns = sphere_seam_turns_onto_pole_edges(&k, &mut brep, &selected)
                .unwrap_or_else(|e| panic!("spin {spin}, count {count}: pole turns: {e:?}"));
            turn_seams(&mut k, &mut brep, turns)
                .unwrap_or_else(|e| panic!("spin {spin}, count {count}: turn: {e:?}"));
            let corners = sphere_seam_turns_off_corners(&k, &mut brep, &selected)
                .unwrap_or_else(|e| panic!("spin {spin}, count {count}: corner turns: {e:?}"));
            assert_eq!(
                corners.is_empty(),
                count == 2,
                "spin {spin}, mirror {mirror}, swap {swap}, count {count}: {corners:?}"
            );
        }
    }
}

/// Composite Simpson integration of the smooth one-dimensional paper integrals below,
/// with 2048 subintervals. The round's substitution removes the square root at d = 0.
fn paper_integral(f: impl Fn(f64) -> f64, lo: f64, hi: f64) -> f64 {
    let pairs = 1024_u32;
    let h = (hi - lo) / (2.0 * f64::from(pairs));
    let odd: f64 = (1..=pairs)
        .map(|i| f(lo + (2.0 * f64::from(i) - 1.0) * h))
        .sum();
    let even: f64 = (1..pairs).map(|i| f(lo + 2.0 * f64::from(i) * h)).sum();
    (f(lo) + f(hi) + 4.0 * odd + 2.0 * even) * h / 3.0
}

/// Ball plus the post above its upper hemisphere: `4 pi R^3/3 + h area(P) - integral_P H`,
/// where `H = sqrt(R^2-x^2-y^2)`. The planar divergence of `(x,y) f` is H for
/// `f = (R^3-H^3)/(3(x^2+y^2)) = (R^2+RH+H^2)/(3(R+H))`. Thus each directed polygon
/// edge p to q contributes `cross(p,q) integral_0^1 f(p+t(q-p)) dt` to the overlap.
/// This is a boundary integral of the exact polygon, not a regular-hexagon approximation.
fn paper_post_volume(points: &[[f64; 2]], height: f64, radius: f64) -> f64 {
    let above: f64 = points
        .iter()
        .zip(points.iter().cycle().skip(1))
        .map(|(&[x, y], &[u, v])| {
            let overlap = paper_integral(
                |t| {
                    let x = x + t * (u - x);
                    let y = y + t * (v - y);
                    let h = (radius * radius - x * x - y * y).sqrt();
                    (radius * radius + radius * h + h * h) / (3.0 * (radius + h))
                },
                0.0,
                1.0,
            );
            (x * v - y * u) * (0.5 * height - overlap)
        })
        .sum();
    4.0 * std::f64::consts::PI * radius.powi(3) / 3.0 + above
}

/// In the selected wall's coordinates, t runs along its ray from the pole and d outwards.
/// The added height is `sqrt(B^2-t^2)-sqrt(C^2-t^2)`, with
/// `A = sqrt(R^2+2Rr)`, `B = A-sqrt(2rd-d^2)`, `C = sqrt(R^2-d^2)` and
/// `0 <= d <= Rr/(R+r)` (the sphere contact). The t primitive for radius Q is
/// `(t sqrt(Q^2-t^2)+Q^2 asin(t/Q))/2`. At an end plane t is linear in d;
/// at a two-round mitre it starts at `-d cot(theta/2)`. Integrate that primitive
/// from `start*d` to `length+end*d`, then substitute `d=r(1-cos(beta))`,
/// `0 <= beta <= acos(r/(R+r))`, to remove the square root at the wall rail.
fn paper_round_volume(radius: f64, r: f64, start: f64, length: f64, end: f64) -> f64 {
    let a = (radius * radius + 2.0 * radius * r).sqrt();
    let primitive = |q: f64, t: f64| 0.5 * (t * (q * q - t * t).sqrt() + q * q * (t / q).asin());
    paper_integral(
        |beta| {
            let d = r * (1.0 - beta.cos());
            let b = a - r * beta.sin();
            let c = (radius * radius - d * d).sqrt();
            let lo = start * d;
            let hi = length + end * d;
            (primitive(b, hi) - primitive(b, lo) - primitive(c, hi) + primitive(c, lo))
                * r
                * beta.sin()
        },
        0.0,
        (r / (radius + r)).acos(),
    )
}

/// For this polygon, `u0=(1,0)`, `u5=(-a,b)/L`, `L=sqrt(a^2+b^2)` and
/// `cot(theta/2)=b/(L+a)`. Both strips start on that mitre. Strip 0 ends on wall 1:
/// `t=6.4-d*2.8/3.2`. Strip 5 ends on wall 4, with unnormalised outward
/// normal `N=(-4.0,4.4)`, so `t=L-d*(N.n5)/(N.u5)`.
/// These disjoint strips add to the unrounded union; their shared bisector has zero volume.
fn paper_hexagonal_rounds_volume() -> f64 {
    let (a, b) = (1.6_f64, 4.6_f64);
    let length = a.hypot(b);
    let start = -b / (length + a);
    let end = -(4.0 * b - 4.4 * a) / (4.0 * a + 4.4 * b);
    paper_post_volume(&HEXAGON, 27.0, 18.0)
        + paper_round_volume(18.0, 1.0, start, 6.4, -2.8 / 3.2)
        + paper_round_volume(18.0, 1.0, start, length, end)
}

/// At the pole the wall rays are (1,0) and (-1.6,4.6)/sqrt(23.72), so the
/// corner angle is atan2(4.6,-1.6), about 109.2 degrees. Each concave r=1 round
/// has its spine on |m|=18+r and n.m=r: its wall rail's radius is
/// sqrt((18+r)^2-r^2)=sqrt(360). Reflection across the corner bisector interchanges
/// the two tori, so their mitre is in that plane; it adds no corner face. Six walls,
/// one top, one sphere and two rounds give ten faces. Every rigid placement has exactly
/// the same volume and area. The absolute volume follows from the polygon/hemisphere
/// overlap and the two torus strips in [`paper_hexagonal_rounds_volume`]; the equator
/// is an independent placement control, not a numeric volume oracle.
#[test]
fn a_non_square_pole_corner_has_the_same_rounds_in_every_orientation() {
    let paper_volume = paper_hexagonal_rounds_volume();
    for mirror in [false, true] {
        let rounded = |spin, tilt, swap| {
            let (body, mut edges) = hexagonal_post(spin, tilt, mirror);
            if swap {
                edges.reverse();
            }
            let context = format!("spin {spin}, tilt {tilt}, mirror {mirror}, swap {swap}");
            let made = blend_with(
                &body,
                Blend::Round,
                &edges,
                &[1.0],
                &[],
                Corners::Filled,
                BlendOptions {
                    turn: Turn::Auto,
                    ..BlendOptions::default()
                },
            )
            .unwrap_or_else(|e| panic!("{context}: round: {e:?}"));
            assert_eq!(made.dropped, vec![false; 2], "{context}");
            body.check_solid()
                .unwrap_or_else(|e| panic!("{context}: solid: {e:?}"));
            assert!(
                body.check(CheckLevel::All)
                    .unwrap_or_else(|e| panic!("{context}: check: {e:?}"))
                    .is_valid(),
                "{context}"
            );
            let faces = body
                .counts()
                .unwrap_or_else(|e| panic!("{context}: counts: {e:?}"))[0];
            assert_eq!(
                faces, 10,
                "{context}: two mitred rounds, no extra corner patch"
            );
            let rail_radius = 360.0_f64.sqrt();
            let tilt = tilt.to_radians();
            let upright_end =
                solidcore::Point3::new(0.0, -rail_radius * tilt.sin(), rail_radius * tilt.cos());
            let (_, brep) = kernel_copy(&body);
            assert!(
                brep.vertex_list().iter().any(|&v| {
                    vertex::point(&brep, v)
                        .unwrap_or_else(|e| panic!("{context}: vertex: {e:?}"))
                        .distance(upright_end)
                        <= 1e-6
                }),
                "{context}: wall rails meet the upright at radius sqrt(360)"
            );
            let v = volume(&body);
            assert!(
                (v - paper_volume).abs() <= 1e-4,
                "{context}: volume {v} vs paper integral {paper_volume}"
            );
            (v, area(&body))
        };
        let (want_volume, want_area) = rounded(0.0, -90.0, false);
        for spin in [0.0, 37.0, 53.7, 90.0, 180.0, -121.3, 270.0] {
            let (v, a) = rounded(spin, 0.0, false);
            assert!(
                (v - want_volume).abs() <= 1e-4,
                "mirror {mirror}, spin {spin}: volume {v} vs {want_volume}"
            );
            assert!(
                (a - want_area).abs() <= 1e-4,
                "mirror {mirror}, spin {spin}: area {a} vs {want_area}"
            );
        }
        let (v, a) = rounded(37.0, 0.0, true);
        assert!((v - want_volume).abs() <= 1e-4, "swapped volume {v}");
        assert!((a - want_area).abs() <= 1e-4, "swapped area {a}");
    }
}

/// The neighbouring square-corner case already builds at cardinal angles. Its one-arc
/// round must also build at the reported refused angles. Its volume is the r 50 ball
/// plus the 20 x 20 x 75 post, minus the hemisphere overlap, plus one torus strip
/// ([`paper_post_volume`], [`paper_round_volume`]). The two perpendicular end planes
/// are x=0 and x=20, so the strip's t limits are 0 and 20 at every d: no mitre.
#[test]
fn a_single_pole_arc_rounds_at_diagonal_and_cardinal_angles() {
    let square = [[0.0, 0.0], [20.0, 0.0], [20.0, 20.0], [0.0, 20.0]];
    let paper_volume =
        paper_post_volume(&square, 75.0, 50.0) + paper_round_volume(50.0, 4.0, 0.0, 20.0, 0.0);
    let picks = [AT_CORNER[0]];
    let equator = corner_rounded(-90.0, &picks, 4.0);
    let (want_volume, want_area) = (volume(&equator), area(&equator));
    for spin in [0.0, 37.0, 45.0, 90.0, 180.0, 270.0] {
        let body = corner_rounded_about(spin, &picks, 4.0);
        let (v, a) = (volume(&body), area(&body));
        assert!(
            (v - paper_volume).abs() <= 1e-3,
            "spin {spin}: volume {v} vs paper integral {paper_volume}"
        );
        assert!(
            (v - want_volume).abs() <= 1e-3,
            "spin {spin}: volume {v} vs {want_volume}"
        );
        assert!(
            (a - want_area).abs() <= 1e-3,
            "spin {spin}: area {a} vs {want_area}"
        );
    }
}

/// A triangular post with one corner on the ball's axis and its first wall along X, all three
/// arcs rounded: the arc on the seam ends at a corner with the third selected arc, so the seam
/// must still turn away there. Volume: the ball and the post by [`paper_post_volume`], plus the
/// rounds' fill. Outside the triangle, at a distance d from a wall at the distance c from the
/// axis, that wall's round stands `sqrt(B^2-t^2)` high with `A^2 = (R+r)^2-(c+r)^2` and
/// `B = A-sqrt(2rd-d^2)`, up to the contact at `d+c = (c+r)R/(R+r)`; beside a corner the lower of
/// the two rounds counts. Integrated on paper less the ball's own height, the fill is
/// 2.5527956, and the whole 33758.0689. The corners' small fitted patches stay within 0.005.
#[test]
fn a_loop_through_the_pole_rounds_with_an_arc_on_the_seam() {
    let triangle = [[0.0, 0.0], [6.164_836_1, 0.0], [-2.329_891_1, 7.669_542_6]];
    let fill = 2.552_795_6;
    let paper_volume = paper_post_volume(&triangle, 30.0, 20.0) + fill;
    all_fixes();
    for spin in [0.0_f64, 37.0] {
        let points: Vec<_> = triangle.iter().map(|&p| Vec2::from(p)).collect();
        let region = Region2 {
            outer: Loop2::polygon(&points),
            holes: Vec::new(),
        };
        let post = extrude_planar_regions(&Plane::XY, &[region], 6.0, 30.0)
            .unwrap_or_else(|e| panic!("spin {spin}: post: {e:?}"));
        let turn = spin.to_radians();
        let matrix = rotation([0.0; 3], [0.0, 0.0, 1.0], turn)
            .unwrap_or_else(|e| panic!("spin {spin}: rotation: {e:?}"));
        post.transform(&matrix)
            .unwrap_or_else(|e| panic!("spin {spin}: transform: {e:?}"));
        let sphere =
            make_sphere([0.0; 3], 20.0).unwrap_or_else(|e| panic!("spin {spin}: sphere: {e:?}"));
        let body = boolean(sphere, post, BooleanOp::Union)
            .unwrap_or_else(|e| panic!("spin {spin}: union: {e:?}"))
            .unwrap_or_else(|| panic!("spin {spin}: empty union"));
        let edges: Vec<_> = triangle
            .iter()
            .zip(triangle.iter().cycle().skip(1))
            .map(|(&[x, y], &[u, v])| {
                let (x, y) = (0.5 * (x + u), 0.5 * (y + v));
                let z = (400.0 - x * x - y * y).sqrt();
                let (sin, cos) = turn.sin_cos();
                edge_at(&body, [x * cos - y * sin, x * sin + y * cos, z])
            })
            .collect();
        blend(&body, Blend::Round, &edges, &[0.7348], &[], Corners::Filled)
            .unwrap_or_else(|e| panic!("spin {spin}: round: {e:?}"));
        body.check_solid()
            .unwrap_or_else(|e| panic!("spin {spin}: solid: {e:?}"));
        let made = volume(&body);
        assert!(
            (made - paper_volume).abs() <= 5e-3,
            "spin {spin}: volume {made} vs paper {paper_volume}"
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
