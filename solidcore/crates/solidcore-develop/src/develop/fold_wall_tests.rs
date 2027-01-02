//! Curves folded onto B-spline walls: cylinders and cones in their spline form against
//! [`fold_curve`]'s own, a parabola's wall against its arc length by hand, an ellipse's right round, and
//! each refusal. Every bound is read against a dense reading of the exact fold.
#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use super::*;
use crate::develop::test_surfaces::{conic, roof, saddle, sphere_octant, tangent_developable, W};
use crate::kernel::CancelToken;

/// The wall of ruled rows, `v` from 0 to 1.
fn ruled(u_knots: &[f64], row0: Vec<[f64; 4]>, row1: Vec<[f64; 4]>) -> Surface {
    Surface::RationalSpline {
        u_knots: u_knots.to_vec(),
        v_knots: vec![0.0, 0.0, 1.0, 1.0],
        homogeneous: row0
            .into_iter()
            .zip(row1)
            .map(|(a, b)| vec![a, b])
            .collect(),
    }
}

const ROUND: [f64; 12] = [0.0, 0.0, 0.0, 1.0, 1.0, 2.0, 2.0, 3.0, 3.0, 4.0, 4.0, 4.0];

/// A whole ellipse of semi-axes `a` and `b` at height `z`, from the x axis counter-clockwise.
fn oval([a, b]: [f64; 2], z: f64) -> Vec<[f64; 4]> {
    let on = |x: f64, y: f64| [a * x, b * y, z];
    let turn = [(1.0, 0.0), (0.0, 1.0), (-1.0, 0.0), (0.0, -1.0), (1.0, 0.0)];
    let mut row = vec![[a, 0.0, z, 1.0]];
    for w in turn.windows(2) {
        let ((x0, y0), (x1, y1)) = (w[0], w[1]);
        let c = conic(on(x0, y0), on(x0 + x1, y0 + y1), on(x1, y1));
        row.extend([c[1], c[2]]);
    }
    row
}

fn oval_wall(axes: [f64; 2], [z0, z1]: [f64; 2]) -> Surface {
    ruled(&ROUND, oval(axes, z0), oval(axes, z1))
}

/// The cone of half angle 30° and radius 20 at z = 0, between two heights.
fn cone_wall([z0, z1]: [f64; 2]) -> Surface {
    let r = |z: f64| [20.0 + z / 3.0_f64.sqrt(); 2];
    ruled(&ROUND, oval(r(z0), z0), oval(r(z1), z1))
}

/// Points without weights.
fn plain(rows: Vec<Vec<[f64; 3]>>, u_knots: Vec<f64>, v_knots: Vec<f64>) -> Surface {
    Surface::Spline {
        u_knots,
        v_knots,
        points: rows,
    }
}

/// The parabola `y = x²/40` over the pieces between `xs`, extruded 40 up z: exact in degree 2. The
/// pieces' parameters run at different speeds, so only the tangent runs on at a knot.
fn parabola(xs: &[f64]) -> Surface {
    let mut row = vec![[xs[0], xs[0] * xs[0] / 40.0]];
    let mut knots = vec![0.0; 3];
    let mut at = 0.0;
    for (i, w) in xs.windows(2).enumerate() {
        row.extend([
            [0.5 * (w[0] + w[1]), w[0] * w[1] / 40.0],
            [w[1], w[1] * w[1] / 40.0],
        ]);
        at += 1.0 + i as f64;
        knots.extend([at; 2]);
    }
    knots.push(at);
    raised(&row, knots)
}

fn raised(row: &[[f64; 2]], knots: Vec<f64>) -> Surface {
    let up = |&[x, y]: &[f64; 2]| vec![[x, y, 0.0], [x, y, 40.0]];
    plain(
        row.iter().map(up).collect(),
        knots,
        vec![0.0, 0.0, 1.0, 1.0],
    )
}

/// Its arc from the vertex to `x`: `x √(1 + (x/20)²) / 2 + 10 asinh(x / 20)`.
fn arc(x: f64) -> f64 {
    let q = x / 20.0;
    0.5 * x * (1.0 + q * q).sqrt() + 10.0 * det::asinh(q)
}

/// The exact fold onto the parabola's wall, the flat's origin at the vertex.
fn on_parabola(p: Vec3) -> Vec3 {
    let mut x = p.x;
    for _ in 0..60 {
        x -= (arc(x) - p.x) / (1.0 + x * x / 400.0).sqrt();
    }
    Vec3::new(x, x * x / 40.0, p.y)
}

/// Up along any of the walls here: the rulings of each have a part along z.
const SLANT: Vec3 = Vec3::new(0.1, 0.1, 1.0);

fn anchored(surface: &Surface, at: [f64; 3], out: [f64; 3]) -> FlatAnchor {
    turned(surface, at, out, 0.0, false).unwrap()
}

fn turned(
    surface: &Surface,
    at: [f64; 3],
    out: [f64; 3],
    angle: f64,
    flip: bool,
) -> Result<FlatAnchor> {
    let at = Vec3::from_array(at);
    let side = (at, Vec3::from_array(out));
    let k = Kernel::default();
    laid(&k, surface, at, side, SLANT, (Vec2::ZERO, angle), flip)
}

/// An anchor on the wall of `surface`, unrolled for it alone.
fn laid(
    k: &Kernel,
    surface: &Surface,
    at: Vec3,
    side: (Vec3, Vec3),
    up: Vec3,
    place: (Vec2, f64),
    flip: bool,
) -> Result<FlatAnchor> {
    FlatAnchor::on_wall(
        k,
        &UnrolledWall::new(k, surface)?,
        at,
        side,
        up,
        place,
        flip,
    )
}

/// Seen from the parabola's outer side (below it), x runs right.
fn at_vertex(surface: &Surface) -> FlatAnchor {
    anchored(surface, [0.0; 3], [0.0, -1.0, 0.0])
}

/// Folded within the target, and read against the exact fold.
fn follows(
    anchor: &FlatAnchor,
    curve: &Curve,
    span: [f64; 2],
    fold: &impl Fn(Vec3) -> Vec3,
) -> (FoldedCurve, f64) {
    let made = folded(anchor, curve, span, TARGET).unwrap();
    assert!(made.bound <= TARGET);
    let far = furthest(&made, curve, span, fold, 1e-11);
    (made, far)
}

/// The arc of the parabola from 0 to 20 is `10√2 + 10 asinh 1` = 22.955871, so a flat line to (22.955871,
/// 10) ends at (20, 10, 10) and keeps its length.
#[test]
fn a_line_on_a_parabolas_wall_has_its_length_by_hand() {
    let s = 10.0 * 2.0_f64.sqrt() + 10.0 * det::asinh(1.0);
    assert!((s - 22.955_871).abs() < 1e-6);
    for xs in [
        vec![-40.0, 40.0],
        vec![-40.0, 0.0, 40.0],
        vec![-40.0, 7.0, 40.0],
    ] {
        let anchor = at_vertex(&parabola(&xs));
        let l = line([0.0, 0.0], [s, 10.0]);
        let (made, far) = follows(&anchor, &l, [0.0, 1.0], &on_parabola);
        close(ends(&made)[0], [0.0; 3], 1e-9);
        close(ends(&made)[1], [20.0, 10.0, 10.0], 1e-9);
        assert!((length(&made) - det::hypot(s, 10.0)).abs() < 1e-4);
        assert!(far > made.bound / 100.0, "{far:e} of {:e}", made.bound);
    }
}

/// A plane that runs on into the parabola: the curvature jumps from 0 to 1/20 at the knot line x = 0.
/// Lines across it, along it and nearly along it, and circles through it and touching it from either
/// side, are followed within their bounds.
#[test]
fn a_jump_of_curvature_at_a_knot_line_is_counted() {
    let row = [
        [-30.0, 0.0],
        [-10.0, 0.0],
        [0.0, 0.0],
        [15.0, 0.0],
        [30.0, 22.5],
    ];
    let wall = raised(&row, vec![0.0, 0.0, 0.0, 1.0, 1.0, 2.0, 2.0, 2.0]);
    let fold = |p: Vec3| {
        if p.x < 0.0 {
            Vec3::new(p.x, 0.0, p.y)
        } else {
            on_parabola(p)
        }
    };
    let mut anchors = vec![at_vertex(&wall)];
    let aside = Vec3::new(-10.0, 0.0, 0.0);
    let from = Vec2::new(-10.0, 0.0);
    let side = (aside, Vec3::new(0.0, -1.0, 0.0));
    let k = Kernel::default();
    let other = laid(&k, &wall, aside, side, SLANT, (from, 0.0), false);
    anchors.push(other.unwrap());
    let lines = [
        ([-10.0, 5.0], [20.0, 12.0]),
        ([20.0, 5.0], [-10.0, 5.0]),
        ([0.0, 2.0], [0.0, 38.0]),
        ([0.0, 38.0], [0.0, 2.0]),
        ([-0.01, 2.0], [0.02, 38.0]),
        ([0.5, 2.0], [-0.1, 38.0]),
        ([1e-9, 2.0], [-1e-9, 38.0]),
        ([-5.0, 2.0], [0.0, 20.0]),
        ([0.0, 20.0], [5.0, 2.0]),
    ];
    for anchor in &anchors {
        for (a, b) in lines {
            follows(anchor, &line(a, b), [0.0, 1.0], &fold);
        }
        for x in [0.0, 3.0, 5.0, -5.0, 5.0 - 1e-5, 5.0 + 1e-8, 4.99] {
            follows(anchor, &circle([x, 20.0], 5.0), [0.0, TAU], &fold);
        }
    }
    // Along the line, and on the plane, one line.
    for (a, b) in [([0.0, 2.0], [0.0, 38.0]), ([-9.0, 2.0], [-2.0, 38.0])] {
        let made = folded(&anchors[0], &line(a, b), [0.0, 1.0], TARGET).unwrap();
        assert!(matches!(made.curve, Curve::Line { .. }), "{made:?}");
    }
}

/// A cylinder's and a cone's spline forms give the very curves their closed forms do, for either side,
/// at an angle and on: across their knot lines, past their ends along the rulings, and round.
#[test]
fn round_walls_as_splines_agree_with_their_closed_forms() {
    let walls = [
        (cylinder(20.0), oval_wall([20.0; 2], [-5.0, 30.0])),
        (cone(20.0, FRAC_PI_6), cone_wall([-20.0, 20.0])),
    ];
    let curves = [
        (line([-10.0, 3.0], [25.0, 14.0]), [0.0, 1.0]),
        (line([4.0, -10.0], [4.0, 60.0]), [0.0, 1.0]),
        (circle([2.0, 5.0], 12.0), [0.0, TAU]),
        (circle([-20.0, 0.0], 5.0), [1.0, 3.0]),
    ];
    for (exact, spline) in &walls {
        for u in [0.0, 0.7, FRAC_PI_2, 4.0] {
            for (angle, flip) in [(0.0, false), (0.6, false), (0.0, true), (-2.0, true)] {
                let out = Vec3::new(det::cos(u), det::sin(u), 0.0);
                let at = out * 20.0;
                let k = Kernel::default();
                let one =
                    FlatAnchor::new(exact, at, (at, out), UP, Vec2::ZERO, angle, flip).unwrap();
                let two = laid(&k, spline, at, (at, out), UP, (Vec2::ZERO, angle), flip).unwrap();
                close(two.at(), at.to_array(), 1e-12);
                for (curve, span) in &curves {
                    let a = folded(&one, curve, *span, 1e-9).unwrap();
                    let b = folded(&two, curve, *span, TARGET).unwrap();
                    let (ra, rb) = (made_reader(&a), made_reader(&b));
                    let line = matches!(a.curve, Curve::Line { .. });
                    for i in 0..=400 {
                        let s = f64::from(i) / 400.0;
                        let far = (ra.point(s) - rb.point(s)).length();
                        let allowed = a.bound + b.bound + 1e-11;
                        assert!(
                            far <= allowed,
                            "{u} {angle} {flip} {line}: {far:e} {allowed:e}"
                        );
                    }
                    let [ea, eb] = [ends(&a), ends(&b)];
                    let apart = (ea[1] - eb[1]).length();
                    assert!(apart <= a.bound + b.bound + 1e-8, "{apart:e}");
                }
            }
        }
    }
}

/// On the wall of an ellipse 60 by 40: a level line one way round long ends where it began, one of a
/// turn and a half runs over the seam, wherever it is anchored, and says how far round it is.
#[test]
fn a_closed_wall_is_gone_round() {
    let (a, b) = (30.0, 20.0);
    let wall = oval_wall([a, b], [0.0, 25.0]);
    // The trapezoid rule on a smooth period.
    let speed = |t: f64| det::hypot(a * det::sin(t), b * det::cos(t));
    let round: f64 = (0..4096)
        .map(|i| speed(f64::from(i) * TAU / 4096.0))
        .sum::<f64>()
        * TAU
        / 4096.0;
    for t in [0.0, 1.1, 3.0, 6.2] {
        let (s, c) = det::sin_cos(t);
        let (at, out) = ([a * c, b * s, 10.0], [b * c, a * s, 0.0]);
        let anchor = anchored(&wall, at, out);
        for turns in [1.0, 1.5, -1.0] {
            let l = line([0.0, 2.0], [turns * round, 2.0]);
            let made = folded(&anchor, &l, [0.0, 1.0], TARGET).unwrap();
            let [p, q] = ends(&made);
            close(p, [at[0], at[1], 12.0], 1e-8);
            let far = made.u[1] - made.u[0];
            if turns.abs() == 1.0 {
                close(q, p.to_array(), 1e-7);
                assert!((far - TAU).abs() < 1e-6, "{far}");
            } else {
                close(q, [-at[0], -at[1], 12.0], 1e-7);
                assert!((far - 3.0 * PI).abs() < 1e-6, "{far}");
            }
            assert!((length(&made) - turns.abs() * round).abs() < 1e-4);
        }
    }
}

/// The straight lines may run along either parameter.
#[test]
fn the_straight_lines_may_run_along_u() {
    let Surface::Spline {
        u_knots,
        v_knots,
        points,
    } = parabola(&[-40.0, 0.0, 40.0])
    else {
        panic!()
    };
    let rows = |j: usize| points.iter().map(|row| row[j]).collect();
    let wall = plain(vec![rows(0), rows(1)], v_knots, u_knots);
    let l = line([-3.0, 0.0], [20.0, 15.0]);
    follows(&at_vertex(&wall), &l, [0.0, 1.0], &on_parabola);
}

/// Far from the origin the enclosures are wider, and the bound still holds.
#[test]
fn a_wall_far_from_the_origin_is_followed() {
    let off = Vec3::new(3000.0, -2000.0, 1500.0);
    let Surface::Spline {
        u_knots,
        v_knots,
        points,
    } = parabola(&[-40.0, 0.0, 40.0])
    else {
        panic!()
    };
    let moved = |p: &[f64; 3]| (Vec3::from_array(*p) + off).to_array();
    let points = points.iter().map(|row| row.iter().map(moved).collect());
    let wall = plain(points.collect(), u_knots, v_knots);
    let anchor = anchored(&wall, off.to_array(), [0.0, -1.0, 0.0]);
    let fold = |p: Vec3| on_parabola(p) + off;
    follows(
        &anchor,
        &line([-20.0, 1.0], [25.0, 18.0]),
        [0.0, 1.0],
        &fold,
    );
    follows(&anchor, &circle([4.0, 10.0], 8.0), [0.0, TAU], &fold);
}

/// The curves of a chain share their joints, over a knot line and round a corner.
#[test]
fn a_chain_on_a_wall_shares_its_joints() {
    let anchor = at_vertex(&parabola(&[-40.0, 0.0, 40.0]));
    let p = [[-5.0, 0.0], [12.0, 0.0], [12.0, 9.0], [-5.0, 9.0]];
    let sides: Vec<_> = (0..4)
        .map(|i| (line(p[i], p[(i + 1) % 4]), [0.0, 1.0]))
        .collect();
    let made = fold_chain(&Kernel::default(), &anchor, &sides, true, TARGET).unwrap();
    for i in 0..4 {
        let next = &made[(i + 1) % 4];
        assert_eq!(made[i].end(true), next.end(false));
        assert!(made[i].bound <= TARGET);
        furthest(&made[i], &sides[i].0, [0.0, 1.0], &on_parabola, 1e-11);
    }
}

/// Past the wall's end across its rulings there is nothing to lie on; on the end there is.
#[test]
fn a_wall_ends_across_its_rulings() {
    let wall = parabola(&[-40.0, 0.0, 20.0]);
    let anchor = at_vertex(&wall);
    let end = arc(20.0);
    let past = refusal(&anchor, &line([0.0, 0.0], [end + 0.1, 0.0]), [0.0, 1.0]);
    assert!(
        matches!(past, DevelopFailure::OffSurface { .. }),
        "{past:?}"
    );
    let past = refusal(
        &anchor,
        &line([end + 1.0, 0.0], [end + 1.0, 9.0]),
        [0.0, 1.0],
    );
    assert!(
        matches!(past, DevelopFailure::OffSurface { .. }),
        "{past:?}"
    );
    follows(
        &anchor,
        &line([0.0, 0.0], [end, 5.0]),
        [0.0, 1.0],
        &on_parabola,
    );
    let along = line([end, 0.0], [end, 60.0]);
    follows(&anchor, &along, [0.0, 1.0], &on_parabola);
}

/// Where a cone's rulings meet, and behind that, seen from the anchor, a spline cone refuses what
/// the cone does.
#[test]
fn a_spline_cone_refuses_its_tip_and_what_is_behind() {
    let wall = cone_wall([-20.0, 20.0]);
    let anchor = anchored(&wall, [20.0, 0.0, 0.0], [1.0, 0.0, 0.0]);
    let tip = refusal(&anchor, &line([0.0, 5.0], [0.0, -41.0]), [0.0, 1.0]);
    assert_eq!(tip, DevelopFailure::AtApex);
    let past = refusal(&anchor, &circle([0.0, -40.0], 10.0), [0.0, TAU]);
    assert_eq!(past, DevelopFailure::BehindApexCut);
}

/// What doesn't unroll, or can't be read, is refused before any curve.
#[test]
fn walls_that_dont_unroll_are_refused() {
    let why = |s: &Surface| {
        let e = turned(s, [0.3, 0.2, 0.1], [0.3, 0.2, 1.0], 0.0, false).unwrap_err();
        *e.develop_failure().unwrap()
    };
    let share = |s: &Surface| match why(s) {
        DevelopFailure::Stretches { share } => share,
        other => panic!("{other:?}"),
    };
    // An eighth of a sphere: a total curvature of π / 2, over 6π.
    let octant = share(&sphere_octant());
    assert!((octant - 1.0 / 12.0).abs() < 1e-3, "{octant}");
    assert!(share(&saddle()) > 1e-3);
    assert!(matches!(
        why(&roof()),
        DevelopFailure::Crease { .. } | DevelopFailure::NoRulings
    ));
    assert_eq!(why(&cylinder(3.0)), DevelopFailure::NotSpline);
    // A twisted ruled wall: straight lines, and no flat.
    let rows = vec![
        vec![[0.0, 0.0, 0.0], [0.0, 1.0, 10.0]],
        vec![[10.0, 0.0, 0.0], [10.0, 4.0, 10.0]],
    ];
    let knots = vec![0.0, 0.0, 1.0, 1.0];
    let twisted = plain(rows, knots.clone(), knots);
    assert!(share(&twisted) > 1e-3);
}

/// The rulings of a tangent developable turn: a small figure on it closes and keeps its lengths.
#[test]
fn a_tangent_developable_keeps_lengths() {
    let wall = tangent_developable(0.5, 1.5);
    let k = Kernel::default();
    // The point at u = 0.5, l = 1.
    let near = Vec3::new(1.5, 1.25, 7.0 / 12.0);
    let foot = UnrolledWall::new(&k, &wall)
        .and_then(|wall| wall.foot(&k, near))
        .unwrap();
    let at = foot.at;
    let side = (at, foot.normal);
    let anchor = laid(&k, &wall, at, side, foot.ruling, (Vec2::ZERO, 0.4), false).unwrap();
    let arc = circle([0.02, 0.01], 0.05);
    let made = folded(&anchor, &arc, [0.0, TAU], TARGET).unwrap();
    let [p, q] = ends(&made);
    assert!((p - q).length() < 1e-8);
    assert!((length(&made) - TAU * 0.05).abs() < 1e-6);
}

/// `up` turns the flat over, and one square to the rulings says nothing.
#[test]
fn up_is_the_callers() {
    let wall = parabola(&[-40.0, 40.0]);
    let k = Kernel::default();
    let on = |up: [f64; 3]| {
        let side = (Vec3::ZERO, Vec3::new(0.0, -1.0, 0.0));
        let up = Vec3::from_array(up);
        laid(&k, &wall, Vec3::ZERO, side, up, (Vec2::ZERO, 0.0), false)
    };
    let l = line([0.0, 0.0], [arc(20.0), 10.0]);
    let up = folded(&on([1.0, 0.0, 0.5]).unwrap(), &l, [0.0, 1.0], TARGET).unwrap();
    close(ends(&up)[1], [20.0, 10.0, 10.0], 1e-8);
    let down = folded(&on([0.0, 0.0, -1.0]).unwrap(), &l, [0.0, 1.0], TARGET).unwrap();
    close(ends(&down)[1], [-20.0, 10.0, -10.0], 1e-8);
    let why = on([1.0, 0.0, 0.0]).unwrap_err();
    assert_eq!(
        why.develop_failure(),
        Some(&DevelopFailure::NoUnitDirection)
    );
}

/// The nearest point of the parabola's wall and its ruling: off the wall square to it, above its top, and
/// on its inner side. As near two places, or beside an end, a point has none.
#[test]
fn the_ruling_nearest_a_point() {
    let k = Kernel::default();
    let wall = parabola(&[-40.0, 0.0, 20.0]);
    let wall = UnrolledWall::new(&k, &wall).unwrap();
    let at = |p: [f64; 3]| wall.ruling_at(&k, Vec3::from_array(p));
    for (p, foot) in [
        ([12.0, 3.6, 25.0], [12.0, 3.6, 25.0]),
        // The wall's normal at x = 12 runs along (-0.6, 1).
        ([9.0, 8.6, 55.0], [12.0, 3.6, 55.0]),
        ([15.0, -1.4, -8.0], [12.0, 3.6, -8.0]),
        // Half way to the centre of its bend.
        ([0.0, 10.0, 5.0], [0.0, 0.0, 5.0]),
        ([20.0, 10.0, 0.0], [20.0, 10.0, 0.0]),
    ] {
        let (on, along) = at(p).unwrap();
        close(on, foot, 1e-7);
        close(along * along.z.signum(), [0.0, 0.0, 1.0], 1e-12);
    }
    let why = |p: [f64; 3]| *at(p).unwrap_err().develop_failure().unwrap();
    assert_eq!(why([0.0, 30.0, 5.0]), DevelopFailure::NoUnitDirection);
    let beside = why([21.0, 11.0, 5.0]);
    assert!(
        matches!(beside, DevelopFailure::OffSurface { .. }),
        "{beside:?}"
    );
}

/// Only a wall that runs on into itself counts turns.
#[test]
fn a_closed_wall_goes_round() {
    let round = oval_wall([30.0, 20.0], [0.0, 25.0]);
    assert!(anchored(&round, [30.0, 0.0, 10.0], [1.0, 0.0, 0.0]).goes_round());
    assert!(!at_vertex(&parabola(&[-40.0, 40.0])).goes_round());
    assert!(on_cylinder().goes_round());
}

/// The time of 100 curves on a closed wall of four spans, printed.
#[test]
#[ignore = "prints a time"]
fn a_hundred_curves_on_a_wall_timed() {
    const { assert!(W < 1.0) };
    let wall = oval_wall([30.0, 20.0], [0.0, 25.0]);
    let from = std::time::Instant::now();
    let anchor = anchored(&wall, [30.0, 0.0, 10.0], [1.0, 0.0, 0.0]);
    let ready = from.elapsed();
    let mut pieces = 0;
    for i in 0..100 {
        let x = -40.0 + 0.8 * f64::from(i);
        let made = if i % 2 == 0 {
            folded(
                &anchor,
                &line([x, -5.0], [x + 6.0, 3.0]),
                [0.0, 1.0],
                TARGET,
            )
        } else {
            folded(&anchor, &circle([x, 0.0], 4.0), [0.0, PI], TARGET)
        };
        pieces += knots(&made.unwrap()).len() - 1;
    }
    let all = from.elapsed();
    println!("anchor {ready:?}; 100 curves, {pieces} pieces: {all:?}");
}

/// The surface as a file gives it: its straight lines raised to degree 3 and cut once, turned by 37° about
/// a skew axis, moved far off, and every coordinate cut to `digits` after the point.
fn read_back(surface: &Surface, off: Vec3, digits: f64) -> (Surface, impl Fn(Vec3) -> Vec3) {
    let Surface::Spline {
        u_knots, points, ..
    } = surface.clone()
    else {
        panic!("no weights here")
    };
    let axis = Vec3::new(1.0, 2.0, 2.0) * (1.0 / 3.0);
    let (s, c) = det::sin_cos(37.0_f64.to_radians());
    let moved = move |p: Vec3| p * c + axis.cross(p) * s + axis * (axis.dot(p) * (1.0 - c)) + off;
    // Cubic on [0, 1] with a knot at 0.4: each control at the mean of its knots.
    let shares = [0.0, 0.4 / 3.0, 1.4 / 3.0, 2.4 / 3.0, 1.0];
    let cut = |x: f64| (x * digits).round() / digits;
    let points = points.iter().map(|row| {
        let (a, b) = (Vec3::from_array(row[0]), Vec3::from_array(row[1]));
        let at = |s: &f64| moved(a + (b - a) * *s).to_array().map(cut);
        shares.iter().map(at).collect()
    });
    let v_knots = vec![0.0, 0.0, 0.0, 0.0, 0.4, 1.0, 1.0, 1.0, 1.0];
    (plain(points.collect(), u_knots, v_knots), moved)
}

/// A wall read from a file, its coordinates rounded and its straight lines of degree 3, is followed within
/// the bound, the rounding in it.
#[test]
fn a_wall_read_from_a_file_is_followed() {
    let k = Kernel::default();
    let l = line([0.0, 0.0], [arc(20.0), 10.0]);
    for xs in [vec![-40.0, 40.0], vec![-40.0, 7.0, 40.0]] {
        for off in [Vec3::ZERO, Vec3::new(2000.0, -1000.0, 500.0)] {
            let (wall, moved) = read_back(&parabola(&xs), off, 1e9);
            let way = |d: [f64; 3]| moved(Vec3::from_array(d)) - moved(Vec3::ZERO);
            let at = moved(Vec3::ZERO);
            let side = (at, way([0.0, -1.0, 0.0]));
            let up = way([0.0, 0.0, 1.0]);
            let anchor = laid(&k, &wall, at, side, up, (Vec2::ZERO, 0.0), false).unwrap();
            let made = folded(&anchor, &l, [0.0, 1.0], 1e-5).unwrap();
            let far = furthest(&made, &l, [0.0, 1.0], &|p| moved(on_parabola(p)), 1e-8);
            assert!(
                made.bound <= 1e-5 && far <= 1e-5,
                "{far:e} {:e}",
                made.bound
            );
            let long = det::hypot(arc(20.0), 10.0);
            assert!((length(&made) - long).abs() < 1e-4);
        }
    }
}

/// The wall through two lines that turn from each other, `y = lift x z / 100`. Along its middle it
/// stretches most, by half the square of `lift / 20`.
fn twisted(lift: f64) -> Surface {
    let rows = vec![
        vec![[0.0, 0.0, 0.0], [0.0, 0.0, 10.0]],
        vec![[10.0, 0.0, 0.0], [10.0, lift, 10.0]],
    ];
    let knots = vec![0.0, 0.0, 1.0, 1.0];
    plain(rows, knots.clone(), knots)
}

/// How far from flat a wall is, by hand: refused with that, and followed where it is next to nothing.
#[test]
fn a_twisted_walls_stretch_is_named_or_counted() {
    let on = |lift: f64| {
        turned(
            &twisted(lift),
            [5.0, 0.0, 5.0],
            [0.0, -1.0, 0.0],
            0.0,
            false,
        )
    };
    let e = on(4.0).unwrap_err();
    let Some(DevelopFailure::Stretches { share }) = e.develop_failure() else {
        panic!("{e}")
    };
    assert!((share - 0.02).abs() < 1e-9, "{share}");
    // Beside the middle by 4 the share is half the square of 4e-5; along the middle it is 0.
    let anchor = on(1e-3).unwrap();
    let l = line([-4.0, 4.0], [4.0, 4.0]);
    let made = folded(&anchor, &l, [0.0, 1.0], 1e-6).unwrap();
    assert!(
        made.bound >= 8.0 * 8e-10 && made.bound <= 1e-6,
        "{:e}",
        made.bound
    );
    assert!((length(&made) - 8.0).abs() <= 2.0 * made.bound);
    let why = folded(&anchor, &l, [0.0, 1.0], 1e-9).unwrap_err();
    assert!(matches!(
        why.develop_failure(),
        Some(DevelopFailure::Stretches { .. })
    ));
}

/// A closed wall whose seam is off by a hair is 20 mm above its rows off by 20 times that: counted, or
/// refused, and never given as less.
#[test]
fn a_seam_that_doesnt_close_is_counted_above_the_wall_too() {
    let (low, mut high) = (oval([30.0, 20.0], 0.0), oval([30.0, 20.0], 1.0));
    for c in high.iter_mut().rev().take(2) {
        c[0] += 1e-6 * c[3];
    }
    let wall = ruled(&ROUND, low, high);
    let anchor = anchored(&wall, [30.0, 0.0, 0.5], [1.0, 0.0, 0.0]);
    let over = line([-3.0, 19.5], [3.0, 19.5]);
    assert!(folded(&anchor, &over, [0.0, 1.0], 1e-5).is_err());
    let made = folded(&anchor, &over, [0.0, 1.0], 1e-4).unwrap();
    assert!(made.bound >= 1.9e-5, "{:e}", made.bound);
    let clear = folded(&anchor, &line([1.0, 19.5], [3.0, 19.5]), [0.0, 1.0], 1e-5);
    assert!(clear.unwrap().bound <= 1e-5);
}

/// A curve that ends a hair past the wall's end is on it; one further past isn't.
#[test]
fn a_curve_may_end_a_hair_past_the_wall() {
    let wall = parabola(&[-40.0, 0.0, 20.0]);
    let anchor = at_vertex(&wall);
    let l = |past: f64| line([0.0, 0.0], [arc(20.0) + past, 5.0]);
    let made = folded(&anchor, &l(0.15 * TARGET), [0.0, 1.0], TARGET).unwrap();
    assert!(made.bound <= TARGET && made.bound >= 0.15 * TARGET);
    close(ends(&made)[1], [20.0, 10.0, 5.0], TARGET);
    let past = refusal(&anchor, &l(TARGET), [0.0, 1.0]);
    assert!(matches!(past, DevelopFailure::OffSurface { .. }));
}

/// In a chain each curve has a third of the target, and a fifth of that past the wall's end.
#[test]
fn a_chain_may_end_a_hair_past_the_wall() {
    let anchor = at_vertex(&parabola(&[-40.0, 0.0, 20.0]));
    let k = Kernel::default();
    let chain = |past: f64| {
        let l = line([0.0, 0.0], [arc(20.0) + past, 5.0]);
        fold_chain(&k, &anchor, &[(l, [0.0, 1.0])], false, TARGET)
    };
    let made = chain(0.06 * TARGET).unwrap();
    assert!(made[0].bound <= TARGET && made[0].bound >= 0.06 * TARGET);
    let past = chain(0.15 * TARGET).unwrap_err();
    assert!(matches!(
        past.why.develop_failure(),
        Some(DevelopFailure::OffSurface { .. })
    ));
}

/// What a target must be is asked before a curve with no length is left out.
#[test]
fn a_chain_without_a_length_asks_for_a_target() {
    let anchor = at_vertex(&parabola(&[-40.0, 40.0]));
    let k = Kernel::default();
    let point = [(line([1.0, 1.0], [1.0, 1.0]), [0.0, 1.0])];
    assert!(fold_chain(&k, &anchor, &point, false, TARGET)
        .unwrap()
        .is_empty());
    for target in [f64::NAN, f64::INFINITY, 0.0, -1.0] {
        let why = fold_chain(&k, &anchor, &point, false, target)
            .unwrap_err()
            .why;
        assert_eq!(why.develop_failure(), Some(&DevelopFailure::NotFinite));
    }
}

/// A spline so far off that its numbers can't tell it from a point within the target is refused, not
/// left out; the same one where they can is a point only when it is one.
#[test]
fn a_short_spline_far_off_is_not_left_out() {
    let anchor = at_vertex(&parabola(&[-40.0, 40.0]));
    let k = Kernel::default();
    let short = |x: f64, long: f64| {
        let points = vec![[x, 0.0, 0.0], [x + long, 0.0, 0.0]];
        let knots = vec![0.0, 0.0, 1.0, 1.0];
        let chain = [(Curve::Spline { knots, points }, [0.0, 1.0])];
        fold_chain(&k, &anchor, &chain, false, TARGET)
    };
    assert!(short(1e9, 1e-4).is_err());
    assert_eq!(short(1.0, 1e-4).unwrap().len(), 1);
    assert!(short(1.0, 0.0).unwrap().is_empty());
}

/// A spline of 20 spans, each too short to be told from a point, is 20 times as long as a whole: it is not
/// left out. At x = 1e6 a place is known to 1.4e-7, a span is 1e-7 long and the spline 2e-6, twice the target;
/// it lies far past the wall's end at x = 40, so it is refused, but not for having no length. Without one it
/// is left out.
#[test]
fn a_spline_of_many_short_spans_is_not_left_out() {
    let anchor = at_vertex(&parabola(&[-40.0, 40.0]));
    let k = Kernel::default();
    let spans = |long: f64| {
        let points = (0..=20).map(|i| [1e6 + long * f64::from(i), 0.0, 0.0]);
        let inner = (0..=20).map(f64::from);
        let knots = std::iter::once(0.0).chain(inner).chain([20.0]).collect();
        let points = points.collect();
        let chain = [(Curve::Spline { knots, points }, [0.0, 20.0])];
        fold_chain(&k, &anchor, &chain, false, TARGET)
    };
    let why = spans(1e-7).unwrap_err().why;
    let why = why.develop_failure();
    assert_ne!(why, Some(&DevelopFailure::EdgeNoLength));
    assert!(spans(0.0).unwrap().is_empty());
}

/// Between two rows of very different weights, `x = 10 u` and `z = 100 v / (1 + 9 v)`: the point at z = 50 is
/// at v = 1/11, and is found.
#[test]
fn a_ruling_of_uneven_weights_is_read_by_its_length() {
    let wall = ruled(
        &[0.0, 0.0, 1.0, 1.0],
        vec![[0.0, 0.0, 0.0, 1.0], [10.0, 0.0, 0.0, 1.0]],
        vec![[0.0, 0.0, 100.0, 10.0], [100.0, 0.0, 100.0, 10.0]],
    );
    let k = Kernel::default();
    let wall = UnrolledWall::new(&k, &wall).unwrap();
    for z in [0.5, 5.0, 9.5] {
        let (on, along) = wall.ruling_at(&k, Vec3::new(5.0, 1.0, z)).unwrap();
        close(on, [5.0, 0.0, z], 1e-9);
        close(along, [0.0, 0.0, 1.0], 1e-12);
    }
}

/// The cone from `y = z² / 40` at x = 0, z from -40 to 40, to itself at half the size at x = 100. Its straight
/// lines run to (200, 0, 0), so those of the two ends lean to either side of level.
fn half_size() -> Surface {
    let row = |x: f64, k: f64| {
        [[40.0, 40.0], [-40.0, 0.0], [40.0, -40.0]].map(|[y, z]| [x, k * y, k * z])
    };
    let rows = row(0.0, 1.0).into_iter().zip(row(100.0, 0.5));
    plain(
        rows.map(|(a, b)| vec![a, b]).collect(),
        vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        vec![0.0, 0.0, 1.0, 1.0],
    )
}

/// A wall's lean is one for the whole wall, and each of its lines has the sense that runs on from the next:
/// toward the tip, or away from it, at every place alike.
#[test]
fn the_lines_of_a_wall_have_one_sense() {
    let k = Kernel::default();
    let wall = UnrolledWall::new(&k, &half_size()).unwrap();
    let lean = wall.lean();
    assert!((lean.length() - 1.0).abs() < 1e-12);
    // As far above level as below it.
    assert!(lean.z.abs() < 1e-9 && lean.x.abs() > 0.9, "{lean:?}");
    for (y, z) in [
        (40.0, 40.0),
        (10.0, 20.0),
        (0.0, 0.0),
        (10.0, -20.0),
        (40.0, -40.0),
    ] {
        let (on, along) = wall.ruling_at(&k, Vec3::new(0.0, y, z)).unwrap();
        close(on, [0.0, y, z], 1e-9);
        let to_tip = Vec3::new(200.0, -y, -z);
        close(
            along * (lean.x.signum() * to_tip.length()),
            to_tip.to_array(),
            1e-7,
        );
    }
    let parallel = UnrolledWall::new(&k, &parabola(&[-40.0, 0.0, 20.0])).unwrap();
    close(parallel.lean(), [0.0, 0.0, 1.0], 1e-12);
}

/// A wall that bends one way and then the other: `y = x³ / 1200` from x = -20 to 20, 40 high. The line of
/// its whole length, 5 up at either end from the middle, ends on its ends, and keeps to it between.
#[test]
fn a_wall_may_bend_both_ways_in_turn() {
    let row = [
        [-20.0, -20.0 / 3.0],
        [-20.0 / 3.0, 20.0 / 3.0],
        [20.0 / 3.0, -20.0 / 3.0],
        [20.0, 20.0 / 3.0],
    ];
    let wall = raised(&row, vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0]);
    // Simpson's rule on √(1 + (x²/400)²) from 0 to 20.
    let steps = 2000;
    let speed = |i: i32| {
        let x = 20.0 * f64::from(i) / f64::from(steps);
        (1.0 + (x * x / 400.0) * (x * x / 400.0)).sqrt()
    };
    let inner: f64 = (1..steps)
        .map(|i| if i % 2 == 1 { 4.0 } else { 2.0 } * speed(i))
        .sum();
    let half = (speed(0) + inner + speed(steps)) * 20.0 / f64::from(steps) / 3.0;
    let anchor = anchored(&wall, [0.0, 0.0, 20.0], [0.0, -1.0, 0.0]);
    let inside = 1.0 - 1e-9;
    let l = line([-half * inside, -5.0], [half * inside, 5.0]);
    let made = folded(&anchor, &l, [0.0, 1.0], TARGET).unwrap();
    assert!(made.bound <= TARGET);
    close(ends(&made)[0], [-20.0, -20.0 / 3.0, 15.0], 1e-6);
    close(ends(&made)[1], [20.0, 20.0 / 3.0, 25.0], 1e-6);
    assert!((length(&made) - det::hypot(2.0 * half, 10.0)).abs() < 1e-4);
}

/// A call that is stopped stops: before the wall is unrolled, before a place on it is sought, and before
/// a curve.
#[test]
fn a_stopped_call_stops_on_a_wall() {
    let surface = parabola(&[-40.0, 0.0, 20.0]);
    let wall = UnrolledWall::new(&Kernel::default(), &surface).unwrap();
    let anchor = at_vertex(&surface);
    let mut k = Kernel::default();
    let token = CancelToken::new();
    token.cancel();
    k.set_cancel_token(token);
    let stopped = |e: &SolidError| matches!(e, SolidError::Cancelled { .. });
    assert!(stopped(&UnrolledWall::new(&k, &surface).unwrap_err()));
    assert!(stopped(&wall.ruling_at(&k, Vec3::ZERO).unwrap_err()));
    let l = [(line([0.0, 0.0], [5.0, 5.0]), [0.0, 1.0])];
    assert!(stopped(
        &fold_chain(&k, &anchor, &l, false, TARGET).unwrap_err().why
    ));
}

/// It stops too while the line is chosen that a wall is unrolled along. Three are tried over a flat wall of 8
/// spans: after the one question at the start, the 12th is in the second of them. With the 8 cells alone it
/// would be asked 9 times in all.
#[test]
fn a_stopped_call_stops_while_a_line_is_chosen() {
    let row: Vec<[f64; 2]> = (0..=8).map(|i| [10.0 * f64::from(i), 0.0]).collect();
    let inner = (0..=8).map(f64::from);
    let knots = std::iter::once(0.0).chain(inner).chain([8.0]).collect();
    let wall = raised(&row, knots);
    assert!(UnrolledWall::new(&Kernel::default(), &wall).is_ok());
    let mut k = Kernel::default();
    let token = CancelToken::after_polls(12);
    k.set_cancel_token(token.clone());
    let why = UnrolledWall::new(&k, &wall).unwrap_err();
    assert!(matches!(why, SolidError::Cancelled { .. }), "{why:?}");
    assert_eq!(token.polls(), Some(12));
}

/// The corner of a wall is a place on it, whatever its first knot rounds to.
#[test]
fn a_wall_starts_at_its_first_knot() {
    for (a, b) in [(-2.29, 92.52), (-0.7, 0.1), (-13.37, 4.2)] {
        let row = [[-40.0, 40.0], [0.0, -40.0], [40.0, 40.0]];
        let wall = raised(&row, vec![a, a, a, b, b, b]);
        for x in [-40.0, 40.0] {
            let anchor = anchored(&wall, [x, 40.0, 0.0], [x.signum(), -0.5, 0.0]);
            close(anchor.at(), [x, 40.0, 0.0], 1e-9);
        }
    }
}
