//! [`super::fold_curve`] against closed forms: hand values on a cylinder of radius 20 and a cone of
//! half angle 30° (radius 20 at z = 0, so its tip is 40 down the wall, at z = -34.641), and every
//! bound against a dense reading of the exact fold. The tests sample; the certificate doesn't.
#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use std::f64::consts::{FRAC_PI_2, FRAC_PI_6, PI, TAU};

use super::*;
use crate::develop::fold::fold_point;
use crate::develop::rigid::Rigid2;

const TARGET: f64 = 1e-6;

fn std_frame() -> Frame {
    Frame {
        origin: [0.0; 3],
        x_axis: [1.0, 0.0, 0.0],
        y_axis: [0.0, 1.0, 0.0],
    }
}

fn cylinder(radius: f64) -> Surface {
    Surface::Cylinder {
        frame: std_frame(),
        radius,
    }
}

fn cone(radius_at_origin: f64, half_angle: f64) -> Surface {
    Surface::Cone {
        frame: std_frame(),
        radius_at_origin,
        half_angle,
    }
}

const UP: Vec3 = Vec3::new(0.0, 0.0, 1.0);

/// The flat's origin on the wall at the angle `u`, height 0, read from outside.
fn outside(surface: &Surface, radius: f64, u: f64) -> FlatAnchor {
    let out = Vec3::new(det::cos(u), det::sin(u), 0.0);
    let at = out * radius;
    FlatAnchor::new(surface, at, (at, out), UP, Vec2::ZERO, 0.0, false).unwrap()
}

fn on_cylinder() -> FlatAnchor {
    outside(&cylinder(20.0), 20.0, 0.0)
}

fn on_cone() -> FlatAnchor {
    outside(&cone(20.0, FRAC_PI_6), 20.0, 0.0)
}

fn line(a: [f64; 2], b: [f64; 2]) -> Curve {
    Curve::Line {
        start: [a[0], a[1], 0.0],
        end: [b[0], b[1], 0.0],
    }
}

/// The circle about `c`, from its x axis counter-clockwise.
fn circle(c: [f64; 2], radius: f64) -> Curve {
    Curve::Circle {
        frame: Frame {
            origin: [c[0], c[1], 0.0],
            ..std_frame()
        },
        radius,
    }
}

fn folded(anchor: &FlatAnchor, curve: &Curve, span: [f64; 2], target: f64) -> Result<FoldedCurve> {
    fold_curve(&Kernel::default(), anchor, curve, span, target)
}

fn refusal(anchor: &FlatAnchor, curve: &Curve, span: [f64; 2]) -> DevelopFailure {
    let e = folded(anchor, curve, span, TARGET).unwrap_err();
    *e.develop_failure().unwrap()
}

/// The points and rates of a curve by the share of the way along its span.
struct Reader {
    span: [f64; 2],
    pieces: Vec<Smooth>,
}

impl Reader {
    fn new(curve: &Curve, span: [f64; 2]) -> Reader {
        let pieces = hermite::smooth_pieces(curve, span).unwrap();
        Reader { span, pieces }
    }

    fn at(&self, s: f64) -> (Vec3, Vec3) {
        let [a, b] = self.span;
        let t = if s >= 1.0 { b } else { a + (b - a) * s };
        let i = self.pieces.partition_point(|p| p.span()[1] < t);
        self.pieces[i].at(t).unwrap()
    }

    fn point(&self, s: f64) -> Vec3 {
        self.at(s).0
    }
}

fn made_reader(made: &FoldedCurve) -> Reader {
    Reader::new(&made.curve, made.span)
}

/// The exact fold onto the cylinder of `radius` round z from the angle 0 at height 0.
fn round_cylinder(radius: f64) -> impl Fn(Vec3) -> Vec3 {
    move |p| {
        let u = p.x / radius;
        Vec3::new(radius * det::cos(u), radius * det::sin(u), p.y)
    }
}

/// The exact fold onto the cone, by the chart's own point fold: the flat's origin is 40 from the
/// tip, along the chart's x axis.
fn round_cone(p: Vec3) -> Vec3 {
    let chart = Chart::of(&cone(20.0, FRAC_PI_6), 0.0).unwrap();
    let q = Vec2::new(40.0 + p.y, -p.x);
    fold_point(&chart, &Rigid2::IDENTITY, false, q, 0.0).unwrap()
}

/// The furthest the folded curve is from the exact fold of the flat one, at 1201 equal shares of
/// their spans. `allowed` is the reference's own rounding.
fn furthest(
    made: &FoldedCurve,
    curve: &Curve,
    span: [f64; 2],
    fold: &impl Fn(Vec3) -> Vec3,
    allowed: f64,
) -> f64 {
    let (flat, round) = (Reader::new(curve, span), made_reader(made));
    let far = (0..=1200)
        .map(|i| {
            let s = f64::from(i) / 1200.0;
            (round.point(s) - fold(flat.point(s))).length()
        })
        .fold(0.0, f64::max);
    assert!(
        far <= made.bound + allowed,
        "{far:e} off, past the bound {:e}",
        made.bound
    );
    far
}

/// Folded, proved within the target, and read against the exact fold.
fn checked(
    anchor: &FlatAnchor,
    curve: &Curve,
    span: [f64; 2],
    fold: &impl Fn(Vec3) -> Vec3,
) -> FoldedCurve {
    let made = folded(anchor, curve, span, TARGET).unwrap();
    assert!(made.bound <= TARGET);
    furthest(&made, curve, span, fold, 1e-12);
    made
}

fn length(made: &FoldedCurve) -> f64 {
    let round = made_reader(made);
    let p: Vec<Vec3> = (0..=4000)
        .map(|i| round.point(f64::from(i) / 4000.0))
        .collect();
    p.windows(2).map(|w| (w[1] - w[0]).length()).sum()
}

fn close(a: Vec3, b: [f64; 3], tol: f64) {
    assert!((a - Vec3::from_array(b)).length() <= tol, "{a:?} {b:?}");
}

fn ends(made: &FoldedCurve) -> [Vec3; 2] {
    let round = made_reader(made);
    [round.point(0.0), round.point(1.0)]
}

/// The distinct knots and how often each stands.
fn knots(made: &FoldedCurve) -> Vec<(f64, usize)> {
    let Curve::Spline { knots, points } = &made.curve else {
        panic!("{made:?}");
    };
    assert_eq!(knots.len(), points.len() + 4);
    let mut out: Vec<(f64, usize)> = Vec::new();
    for &k in knots {
        match out.last_mut() {
            Some((last, n)) if *last == k => *n += 1,
            _ => out.push((k, 1)),
        }
    }
    out
}

/// The furthest the cubics over two steps at a time, from the made curve's own points and rates,
/// are from the exact fold in their middles: what a bound that let the steps be twice as long would
/// pass.
fn loosened(
    made: &FoldedCurve,
    curve: &Curve,
    span: [f64; 2],
    fold: &impl Fn(Vec3) -> Vec3,
) -> f64 {
    let nodes: Vec<f64> = knots(made).iter().map(|k| k.0).collect();
    let share = |t: f64| (t - span[0]) / (span[1] - span[0]);
    let (flat, round) = (Reader::new(curve, span), made_reader(made));
    nodes
        .windows(3)
        .map(|w| {
            let h = w[2] - w[0];
            let ((p0, d0), (p1, d1)) = (round.at(share(w[0])), round.at(share(w[2])));
            let middle = (p0 + p1) * 0.5 + (d0 - d1) * (h / 8.0);
            (middle - fold(flat.point(share(0.5 * (w[0] + w[2]))))).length()
        })
        .fold(0.0, f64::max)
}

/// A flat line 60 across and 30 up on R20 is a helix: 3 radians round, 30 high, √4500 long.
#[test]
fn a_slanted_line_is_a_helix() {
    let l = line([0.0, 0.0], [60.0, 30.0]);
    let made = checked(&on_cylinder(), &l, [0.0, 1.0], &round_cylinder(20.0));
    let [a, b] = ends(&made);
    close(a, [20.0, 0.0, 0.0], 1e-12);
    close(b, [20.0 * det::cos(3.0), 20.0 * det::sin(3.0), 30.0], 1e-12);
    assert!((length(&made) - 4500.0_f64.sqrt()).abs() < 1e-4);
    assert!((made.u[0]).abs() < 1e-12 && (made.u[1] - 3.0).abs() < 1e-12);
    assert_eq!(made.span, [0.0, 1.0]);
}

/// The remainder is nearly reached: along a nearly level helix the fold's fourth derivative is
/// `S⁴/R³` of the bound's `1/R³` (`S` = 0.99). Steps twice as long are 16 times as far off.
#[test]
fn a_helix_reaches_most_of_its_bound() {
    let fold = round_cylinder(20.0);
    let l = line([0.0, 0.0], [99.0, 14.106_735_979_665_9]);
    let made = checked(&on_cylinder(), &l, [0.0, 1.0], &fold);
    let far = furthest(&made, &l, [0.0, 1.0], &fold, 1e-12);
    assert!(far > 0.9 * made.bound, "{far:e} of {:e}", made.bound);
    assert!(loosened(&made, &l, [0.0, 1.0], &fold) > 10.0 * made.bound);
}

/// The same on a cone, across the rulings, and passing the tip at a twentieth of the distance: the
/// bound of the distance from the tip and that of the fourth derivative hold, and steps twice as long pass
/// it.
#[test]
fn a_line_on_a_cone_stays_within_its_bound() {
    for y in [0.0, -38.0] {
        let l = line([-10.0, y], [12.0, y]);
        let made = checked(&on_cone(), &l, [0.0, 1.0], &round_cone);
        let far = furthest(&made, &l, [0.0, 1.0], &round_cone, 1e-12);
        assert!(far > made.bound / 16.0, "{y}: {far:e} of {:e}", made.bound);
        let twice = loosened(&made, &l, [0.0, 1.0], &round_cone);
        assert!(twice > made.bound, "{y}: {twice:e}");
        assert!((length(&made) - 22.0).abs() < 1e-4, "{y}");
    }
}

/// A line up a ruling is a line, and one along a parallel an arc of a circle. A little off they
/// still are, within the bound, which counts what they are off; further off they are not.
#[test]
fn rulings_and_parallels_are_kept() {
    let (anchor, fold) = (on_cylinder(), round_cylinder(20.0));
    for off in [0.0, 2e-7, 4e-7] {
        let l = line([5.0, -3.0], [5.0 + off, 30.0]);
        let made = checked(&anchor, &l, [0.0, 1.0], &fold);
        assert!(matches!(made.curve, Curve::Line { .. }), "{made:?}");
        assert!(made.bound >= off && made.bound < 2.0 * off + 1e-10);
        let l = line([-10.0, 7.0], [25.0, 7.0 + off]);
        let made = checked(&anchor, &l, [0.0, 1.0], &fold);
        let Curve::Circle { frame, radius } = &made.curve else {
            panic!("{made:?}");
        };
        assert!((radius - 20.0).abs() < 1e-12 && (frame.origin[2] - 7.0).abs() <= off);
        assert!((made.span[1] - 1.75).abs() < 1e-12 && made.bound < off + 1e-10);
        assert!(furthest(&made, &l, [0.0, 1.0], &fold, 1e-12) > 0.4 * off);
    }
    for b in [[5.0 + 2e-6, 30.0], [38.0, -3.0 + 4e-6]] {
        let made = checked(&anchor, &line([5.0, -3.0], b), [0.0, 1.0], &fold);
        assert!(matches!(made.curve, Curve::Spline { .. }), "{made:?}");
    }
}

/// On a cone: a ruling is a line, down to the tip itself but not past it, and an arc about the tip an
/// arc of a parallel. The bound counts what the drawn curve is off.
#[test]
fn a_cones_rulings_and_arcs_about_its_tip_are_kept() {
    let anchor = on_cone();
    let tip = [0.0, 0.0, -20.0 * 3.0_f64.sqrt()];
    // A flat ray at 30° from the anchor's, from 40 to 10 from the tip.
    let (s, c) = det::sin_cos(FRAC_PI_6);
    let ray = |rho: f64, off: f64| [-(rho * s + off * c), rho * c - off * s - 40.0];
    for off in [0.0, 5e-8] {
        let l = line(ray(40.0, 0.0), ray(10.0, off));
        let made = checked(&anchor, &l, [0.0, 1.0], &round_cone);
        assert!(matches!(made.curve, Curve::Line { .. }), "{made:?}");
        assert!(made.bound >= off && made.bound < 6.0 * off + 1e-10);
        let [a, b] = ends(&made);
        assert!(((a - b).length() - 30.0).abs() < 1e-9);
    }
    let made = folded(&anchor, &line([0.0, 5.0], [0.0, -40.0]), [0.0, 1.0], TARGET).unwrap();
    assert!(matches!(made.curve, Curve::Line { .. }), "{made:?}");
    close(ends(&made)[1], tip, 1e-9);
    let up = folded(&anchor, &line([0.0, -40.0], [0.0, 5.0]), [0.0, 1.0], TARGET).unwrap();
    close(ends(&up)[0], tip, 1e-9);
    let past = refusal(&anchor, &line([0.0, 5.0], [0.0, -41.0]), [0.0, 1.0]);
    assert_eq!(past, DevelopFailure::AtApex);

    // 25 from the tip, over 90° of the flat: 180° round the axis at radius 12.5.
    for off in [0.0, 5e-7] {
        let arc = circle([off, -40.0], 25.0);
        let span = [0.25 * PI, 0.75 * PI];
        let made = checked(&anchor, &arc, span, &round_cone);
        let Curve::Circle { radius, .. } = &made.curve else {
            panic!("{made:?}");
        };
        assert!((radius - 12.5).abs() < 1e-9 && (made.span[1] - PI).abs() < 1e-7);
        assert!(made.bound >= off && made.bound < off + 1e-9);
        let far = furthest(&made, &arc, span, &round_cone, 1e-12);
        assert!(far >= 0.9 * off, "{far:e}");
    }
    // Over 180° of the flat, a whole turn of the cone.
    let made = checked(&anchor, &circle([0.0, -40.0], 25.0), [0.0, PI], &round_cone);
    assert_eq!(made.span, [0.0, TAU]);
}

/// A square of 10 on a cone keeps its sides and its diagonals, measured along the wall.
#[test]
fn a_square_on_a_cone_keeps_its_lengths() {
    let anchor = on_cone();
    let p = [[-5.0, -20.0], [5.0, -20.0], [5.0, -10.0], [-5.0, -10.0]];
    let mut corners = Vec::new();
    for i in 0..4 {
        let l = line(p[i], p[(i + 1) % 4]);
        let made = checked(&anchor, &l, [0.0, 1.0], &round_cone);
        assert!((length(&made) - 10.0).abs() < 1e-5);
        corners.push(ends(&made));
    }
    // One flat point has one fold: the sides close.
    for i in 0..4 {
        close(corners[i][1], corners[(i + 1) % 4][0].to_array(), 1e-12);
    }
    for (a, b) in [(0, 2), (1, 3)] {
        let made = checked(&anchor, &line(p[a], p[b]), [0.0, 1.0], &round_cone);
        assert!((length(&made) - 200.0_f64.sqrt()).abs() < 1e-5);
        let [start, end] = ends(&made);
        close(start, corners[a][0].to_array(), 1e-12);
        close(end, corners[b][0].to_array(), 1e-12);
    }
}

/// The surface's seam plays no part: a circle drawn over it is the one drawn elsewhere, turned.
#[test]
fn a_curve_over_the_seam_is_the_same_curve_turned() {
    let c = circle([0.0, 0.0], 10.0);
    for (surface, name) in [
        (cylinder(20.0), "cylinder"),
        (cone(20.0, FRAC_PI_6), "cone"),
    ] {
        let first = folded(&outside(&surface, 20.0, 1.0), &c, [0.0, TAU], TARGET).unwrap();
        for u in [0.0, 3.0, PI, -3.1, -0.2] {
            let made = folded(&outside(&surface, 20.0, u), &c, [0.0, TAU], TARGET).unwrap();
            assert_eq!(knots(&made), knots(&first), "{name} {u}");
            let (s, c) = det::sin_cos(u - 1.0);
            let (one, other) = (made_reader(&first), made_reader(&made));
            for i in 0..=100 {
                let (p, q) = (
                    one.point(f64::from(i) / 100.0),
                    other.point(f64::from(i) / 100.0),
                );
                let turned = [p.x * c - p.y * s, p.x * s + p.y * c, p.z];
                close(q, turned, 1e-11);
            }
            assert!((made.u[1] - made.u[0] - (first.u[1] - first.u[0])).abs() < 1e-11);
        }
    }
}

/// Past a turn the curve goes on: 1.5 and 2.25 turns up a slant, and round a level.
#[test]
fn more_than_a_turn() {
    let (anchor, fold) = (on_cylinder(), round_cylinder(20.0));
    for turns in [1.5, 2.25] {
        let l = line([0.0, 0.0], [turns * TAU * 20.0, 10.0]);
        let made = checked(&anchor, &l, [0.0, 1.0], &fold);
        assert!((made.u[1] - made.u[0] - turns * TAU).abs() < 1e-9);
        let level = line([0.0, 0.0], [turns * TAU * 20.0, 0.0]);
        let made = checked(&anchor, &level, [0.0, 1.0], &fold);
        assert!(matches!(made.curve, Curve::Spline { .. }));
    }
    // Past the tip at 5, 161° of the cone's flat: 322° round the axis.
    let made = checked(
        &on_cone(),
        &line([-30.0, -35.0], [30.0, -35.0]),
        [0.0, 1.0],
        &round_cone,
    );
    assert!(made.u[1] - made.u[0] < TAU);
}

/// Exactly a turn, as drawn to three decimals or to the last bit, is a whole circle where its ends
/// meet within the target, else an arc.
#[test]
fn exactly_a_turn_is_a_whole_circle() {
    let (anchor, fold) = (on_cylinder(), round_cylinder(20.0));
    for (short, whole) in [(0.0, true), (-6e-7, true), (6e-7, true), (-2e-6, false)] {
        let l = line([0.0, 1.0], [TAU * 20.0 + short, 1.0]);
        let made = checked(&anchor, &l, [0.0, 1.0], &fold);
        assert!(matches!(made.curve, Curve::Circle { .. }), "{made:?}");
        assert_eq!(made.span[1] == TAU, whole, "{short}");
        if whole {
            let far = furthest(&made, &l, [0.0, 1.0], &fold, 1e-12);
            assert!(far >= 0.99 * short.abs() && made.bound < short.abs() + 1e-9);
        }
    }
    // Longer than that, it runs on over itself.
    let l = line([0.0, 1.0], [TAU * 20.0 + 2e-6, 1.0]);
    let made = checked(&anchor, &l, [0.0, 1.0], &fold);
    assert!(matches!(made.curve, Curve::Spline { .. }));
}

/// The flat reads the right way round from the side the face's normal points to: in a hole its
/// right is the other way round the axis. `flip` turns it over, `angle` turns it, and up is up
/// whichever way the surface's own axis runs.
#[test]
fn it_reads_right_from_the_faces_side() {
    let down = Surface::Cylinder {
        frame: Frame {
            y_axis: [0.0, -1.0, 0.0],
            ..std_frame()
        },
        radius: 20.0,
    };
    let cone_down = Surface::Cone {
        frame: Frame {
            y_axis: [0.0, -1.0, 0.0],
            ..std_frame()
        },
        radius_at_origin: 20.0,
        half_angle: -FRAC_PI_6,
    };
    let near = Vec3::new(20.0, 0.0, 0.0);
    let place = |surface: &Surface, normal: f64, angle: f64, flip: bool, p: [f64; 2]| {
        let normal = Vec3::new(normal, 0.0, 0.0);
        let anchor =
            FlatAnchor::new(surface, near, (near, normal), UP, Vec2::ZERO, angle, flip).unwrap();
        close(anchor.at(), [20.0, 0.0, 0.0], 1e-12);
        let made = folded(&anchor, &line([0.0, 0.0], p), [0.0, 1.0], TARGET).unwrap();
        ends(&made)[1]
    };
    for surface in [&cylinder(20.0), &down] {
        for (normal, flip, way) in [
            (1.0, false, 1.0),
            (-1.0, false, -1.0),
            (1.0, true, -1.0),
            (-1.0, true, 1.0),
        ] {
            let (s, c) = det::sin_cos(way * 0.25);
            close(
                place(surface, normal, 0.0, flip, [5.0, 3.0]),
                [20.0 * c, 20.0 * s, 3.0],
                1e-9,
            );
            // A quarter turn: right becomes up, up becomes left.
            let (s, c) = det::sin_cos(way * -0.15);
            close(
                place(surface, normal, FRAC_PI_2, flip, [5.0, 3.0]),
                [20.0 * c, 20.0 * s, 5.0],
                1e-9,
            );
        }
    }
    // The same cone, its axis up and down.
    for surface in [&cone(20.0, FRAC_PI_6), &cone_down] {
        let want = round_cone(Vec3::new(5.0, 3.0, 0.0));
        close(
            place(surface, 1.0, 0.0, false, [5.0, 3.0]),
            want.to_array(),
            1e-9,
        );
        let mirrored = [want.x, -want.y, want.z];
        close(place(surface, -1.0, 0.0, false, [5.0, 3.0]), mirrored, 1e-9);
    }
}

/// The way up only chooses the axis' sense: any lean will do, the other one turns the flat half round, and
/// square to the axis there is none.
#[test]
fn up_chooses_the_sense_of_the_axis() {
    let near = Vec3::new(20.0, 0.0, 0.0);
    let anchor = |up: Vec3| {
        FlatAnchor::new(
            &cylinder(20.0),
            near,
            (near, near),
            up,
            Vec2::ZERO,
            0.0,
            false,
        )
    };
    for (up, way) in [([9.0, 0.0, 0.01], 1.0), ([0.0, 3.0, -0.2], -1.0)] {
        let anchor = anchor(Vec3::from_array(up)).unwrap();
        let made = folded(&anchor, &line([0.0, 0.0], [5.0, 3.0]), [0.0, 1.0], TARGET).unwrap();
        let (s, c) = det::sin_cos(way * 0.25);
        close(ends(&made)[1], [20.0 * c, 20.0 * s, way * 3.0], 1e-9);
    }
    let square = anchor(Vec3::new(1.0, 0.0, 0.0)).unwrap_err();
    assert_eq!(
        square.develop_failure(),
        Some(&DevelopFailure::NoUnitDirection)
    );
}

/// The face's side is read at any of its points: here across the axis from the anchor.
#[test]
fn the_side_is_read_where_it_is_given() {
    let surface = cylinder(20.0);
    let near = Vec3::new(20.0, 0.0, 0.0);
    let across = Vec3::new(-20.0, 0.0, 9.0);
    for (normal, way) in [(-1.0, 1.0), (1.0, -1.0)] {
        let outward = (across, Vec3::new(normal, 0.0, 0.0));
        let anchor = FlatAnchor::new(&surface, near, outward, UP, Vec2::ZERO, 0.0, false).unwrap();
        let made = folded(&anchor, &line([0.0, 0.0], [5.0, 3.0]), [0.0, 1.0], TARGET).unwrap();
        let (s, c) = det::sin_cos(way * 0.25);
        close(ends(&made)[1], [20.0 * c, 20.0 * s, 3.0], 1e-9);
    }
}

/// The flat's point `from` lies on the anchor, which is the point of the wall nearest the one given.
#[test]
fn the_flats_point_lies_on_the_anchor() {
    let near = Vec3::new(0.0, 23.0, 4.0);
    let out = Vec3::new(0.0, 1.0, 0.0);
    for surface in [cylinder(20.0), cone(20.0, FRAC_PI_6)] {
        let anchor = FlatAnchor::new(
            &surface,
            near,
            (near, out),
            UP,
            Vec2::new(100.0, -7.0),
            0.7,
            false,
        )
        .unwrap();
        let l = line([100.0, -7.0], [103.0, -5.0]);
        let made = folded(&anchor, &l, [0.0, 1.0], TARGET).unwrap();
        close(ends(&made)[0], anchor.at().to_array(), 1e-12);
        let radius = det::hypot(anchor.at().x, anchor.at().y);
        if let Surface::Cylinder { .. } = surface {
            close(anchor.at(), [0.0, 20.0, 4.0], 1e-12);
        } else {
            // On the wall, and the way to it square to the ruling.
            assert!((radius - 20.0 - anchor.at().z * det::tan(FRAC_PI_6)).abs() < 1e-12);
            let off = near - anchor.at();
            assert!((off.y * 0.5 + off.z * det::cos(FRAC_PI_6)).abs() < 1e-12);
        }
    }
}

/// One rule for a flat line along a ruling: it may end at the tip, or short of it, not pass it. By
/// hand, for a cone of half angle 30° with radius 20 at z = 0: the point `ρ` from the tip has the
/// radius `ρ/2` and lies `ρ √3/2` above the tip; a flat ray 45° from the anchor's is 90° round.
#[test]
fn a_ruling_ends_at_the_tip_but_does_not_pass_it() {
    let anchor = on_cone();
    let span = [0.0, 1.0];
    let high = 3.0_f64.sqrt() / 2.0;
    let tip = -20.0 * 3.0_f64.sqrt();
    let half = 0.5_f64.sqrt();
    // The flat direction from the tip, and the direction round the axis it folds to.
    for (flat, round) in [([0.0, 1.0], [1.0, 0.0]), ([-half, half], [0.0, -1.0])] {
        let at = |rho: f64| [flat[0] * rho, flat[1] * rho - 40.0];
        let hand = |rho: f64| [0.5 * rho * round[0], 0.5 * rho * round[1], tip + rho * high];
        for near in [1.0, 1e-3, 0.0] {
            let made = folded(&anchor, &line(at(14.0), at(near)), span, TARGET).unwrap();
            assert!(matches!(made.curve, Curve::Line { .. }), "{made:?}");
            assert!(made.bound <= TARGET);
            let [a, b] = ends(&made);
            close(a, hand(14.0), 1e-9);
            close(b, hand(near), 1e-9);
        }
        for past in [-1e-3, -1.0, -14.0] {
            let why = refusal(&anchor, &line(at(14.0), at(past)), span);
            assert_eq!(why, DevelopFailure::AtApex, "{past}");
        }
    }
    // Not a ruling: a line that ends beside the tip, within the target of it.
    let off = line([-10.0, -30.0], [5e-7, -40.0]);
    assert_eq!(refusal(&anchor, &off, span), DevelopFailure::AtApex);
}

/// On a cone a curve that meets the ray behind the tip, or goes round the tip, is refused, and so is
/// one that comes to the tip; one that passes near either is not. The flat's tip is at (0, -40).
#[test]
fn behind_the_tip_is_refused() {
    let anchor = on_cone();
    let cut = DevelopFailure::BehindApexCut;
    let span = [0.0, 1.0];
    assert_eq!(
        refusal(&anchor, &line([-10.0, -50.0], [10.0, -50.0]), span),
        cut
    );
    assert_eq!(
        refusal(&anchor, &line([0.0, -45.0], [8.0, -45.0]), span),
        cut
    );
    assert_eq!(
        refusal(&anchor, &line([1e-15, -45.0], [8.0, -45.0]), span),
        cut
    );
    for r in [0.5, 10.0] {
        assert_eq!(refusal(&anchor, &circle([0.0, -40.0], r), [0.0, TAU]), cut);
        assert_eq!(refusal(&anchor, &circle([0.1, -40.2], r), [0.0, TAU]), cut);
    }
    let tip = DevelopFailure::AtApex;
    assert_eq!(
        refusal(&anchor, &line([-10.0, -40.0], [10.0, -40.0]), span),
        tip
    );
    assert_eq!(
        refusal(&anchor, &line([-10.0, -30.0], [0.0, -40.0 + 5e-7]), span),
        tip
    );
    // Beside the ray, and between it and the tip's other side; and a ruling that ends at the tip
    // but for an eighth of the target.
    for l in [
        line([-10.0, -30.0], [0.0, -40.0 + 1e-7]),
        line([0.01, -60.0], [0.01, -41.0]),
        line([1e-8, -45.0], [8.0, -45.0]),
        line([-10.0, -39.9], [10.0, -39.9]),
        line([-0.001, -45.0], [-8.0, -45.0]),
    ] {
        checked(&anchor, &l, span, &round_cone);
    }
    // The ray turns with the flat.
    let out = Vec3::new(1.0, 0.0, 0.0);
    let surface = cone(20.0, FRAC_PI_6);
    let turned = FlatAnchor::new(
        &surface,
        out * 20.0,
        (out * 20.0, out),
        UP,
        Vec2::ZERO,
        PI,
        false,
    )
    .unwrap();
    assert_eq!(
        refusal(&turned, &line([-10.0, 50.0], [10.0, 50.0]), span),
        cut
    );
}

/// A corner inside one spline stays one, its knot of full multiplicity; a knot the curve runs through
/// smoothly is a double one, and so is one where only the rounding of the two sides differs.
#[test]
fn a_corner_at_a_knot_stays_a_corner() {
    let (anchor, fold) = (on_cylinder(), round_cylinder(20.0));
    let spline = |inner: f64| Curve::Spline {
        knots: vec![0.0, 0.0, 0.0, 0.0, 0.3, 0.3, 0.3, 1.0, 1.0, 1.0, 1.0],
        points: [
            [0.0, 0.0],
            [1.0, 5.0],
            [7.0, 7.0],
            [10.0, 10.0],
            [inner, 17.0],
            [30.0, 5.0],
            [31.0, 0.0],
        ]
        .map(|[x, y]| [x, y, 0.0])
        .to_vec(),
    };
    for (inner, times) in [(17.0, 2), (12.0, 3)] {
        let c = spline(inner);
        let made = checked(&anchor, &c, [0.0, 1.0], &fold);
        let all = knots(&made);
        let at_knot = all.iter().find(|k| k.0 == 0.3).unwrap();
        assert_eq!(at_knot.1, times, "{inner}");
        assert!(all[1..all.len() - 1].iter().all(|k| k.1 == 2 || k.0 == 0.3));
    }
    let c = Curve::Polyline {
        points: vec![
            [0.0; 3],
            [10.0, 5.0, 0.0],
            [20.0, 10.0, 0.0],
            [20.0, 20.0, 0.0],
        ],
    };
    let made = checked(&anchor, &c, [0.0, 3.0], &fold);
    let of = |t: f64| knots(&made).iter().find(|k| k.0 == t).unwrap().1;
    assert_eq!((of(1.0), of(2.0)), (2, 3));
}

/// Free curves, one with uneven weights, on both surfaces, whole and in part.
#[test]
fn free_curves_stay_within_their_bounds() {
    let clamped = vec![0.0, 0.0, 0.0, 0.0, 0.4, 1.0, 1.0, 1.0, 1.0];
    let weighted = [
        [-12.0, -8.0, 1.0],
        [-9.0, 9.0, 4.0],
        [2.0, 12.0, 0.2],
        [8.0, -14.0, 3.0],
        [15.0, 6.0, 0.7],
    ];
    let rational = Curve::RationalSpline {
        knots: clamped.clone(),
        homogeneous: weighted
            .iter()
            .map(|&[x, y, w]| [x * w, y * w, 0.0, w])
            .collect(),
    };
    let plain = Curve::Spline {
        knots: clamped,
        points: weighted.iter().map(|&[x, y, _]| [x, y, 0.0]).collect(),
    };
    let ellipse = Curve::Ellipse {
        frame: std_frame(),
        radii: [14.0, 5.0],
    };
    for (c, span) in [
        (&rational, [0.0, 1.0]),
        (&plain, [0.0, 1.0]),
        (&plain, [0.1, 0.85]),
        (&ellipse, [0.0, TAU]),
        (&circle([3.0, 4.0], 11.0), [-1.0, 4.0]),
    ] {
        let made = checked(&on_cylinder(), c, span, &round_cylinder(20.0));
        assert_eq!(made.span, span);
        let made = checked(&on_cone(), c, span, &round_cone);
        assert_eq!(made.span, span);
    }
}

/// A hundredth and a hundred times the size, to a target that much smaller and larger, take the same steps.
#[test]
fn it_scales() {
    let count = |size: f64| {
        let c = Curve::Ellipse {
            frame: std_frame(),
            radii: [14.0 * size, 5.0 * size],
        };
        let fold = round_cylinder(20.0 * size);
        let anchor = outside(&cylinder(20.0 * size), 20.0 * size, 0.0);
        let made = folded(&anchor, &c, [0.0, TAU], TARGET * size).unwrap();
        assert!(made.bound <= TARGET * size);
        furthest(&made, &c, [0.0, TAU], &fold, 1e-12 * size);
        let anchor = outside(&cone(20.0 * size, FRAC_PI_6), 20.0 * size, 0.0);
        let on_cone = folded(&anchor, &c, [0.0, TAU], TARGET * size).unwrap();
        (knots(&made).len(), knots(&on_cone).len())
    };
    let one = count(1.0);
    assert_eq!(count(0.01), one);
    assert_eq!(count(100.0), one);
}

/// Far from the origin the bound counts the rounding of the larger numbers, and still holds.
#[test]
fn far_from_the_origin() {
    let far = Vec3::new(3e5, -2e5, 1e5);
    let surface = Surface::Cylinder {
        frame: Frame {
            origin: far.to_array(),
            ..std_frame()
        },
        radius: 20.0,
    };
    let out = Vec3::new(1.0, 0.0, 0.0);
    let anchor = FlatAnchor::new(
        &surface,
        far + out * 20.0,
        (far + out * 20.0, out),
        UP,
        Vec2::ZERO,
        0.0,
        false,
    )
    .unwrap();
    let near = round_cylinder(20.0);
    let c = circle([0.0, 0.0], 9.0);
    let made = folded(&anchor, &c, [0.0, TAU], TARGET).unwrap();
    furthest(&made, &c, [0.0, TAU], &|p| near(p) + far, 1e-10);
    // Its rounding alone: a line up a ruling.
    let l = line([0.0, 0.0], [0.0, 10.0]);
    let made = folded(&anchor, &l, [0.0, 1.0], TARGET).unwrap();
    assert!(made.bound > 1e-10 && made.bound < 1e-7, "{:e}", made.bound);
}

/// A cone of so small a half angle that its tip is 2e10 away: its numbers can't prove the target,
/// and it says so.
#[test]
fn a_cone_too_close_to_a_cylinder_is_not_certified() {
    let anchor = outside(&cone(20.0, 1e-9), 20.0, 0.0);
    for l in [line([0.0, 0.0], [9.0, 5.0]), line([0.0, 0.0], [0.0, 5.0])] {
        let why = refusal(&anchor, &l, [0.0, 1.0]);
        assert!(
            matches!(why, DevelopFailure::NotCertified { .. }),
            "{why:?}"
        );
    }
    // At a half angle of 0.01 it can.
    let anchor = outside(&cone(20.0, 0.01), 20.0, 0.0);
    folded(&anchor, &line([0.0, 0.0], [9.0, 5.0]), [0.0, 1.0], TARGET).unwrap();
}

/// What isn't a flat curve, a cylinder or a cone, or a place on one, is refused by name.
#[test]
fn bad_input_is_refused() {
    let anchor = on_cylinder();
    let raised = Curve::Line {
        start: [0.0; 3],
        end: [1.0, 1.0, 0.5],
    };
    let span = [0.0, 1.0];
    assert_eq!(
        refusal(&anchor, &raised, span),
        DevelopFailure::OffFlat { off: 0.5 }
    );
    let point = line([1.0, 1.0], [1.0, 1.0]);
    assert_eq!(refusal(&anchor, &point, span), DevelopFailure::EdgeNoLength);
    let l = line([0.0, 0.0], [1.0, 1.0]);
    for target in [0.0, -1.0, f64::NAN] {
        let e = folded(&anchor, &l, span, target).unwrap_err();
        assert_eq!(e.develop_failure(), Some(&DevelopFailure::NotFinite));
    }
    let out = Vec3::new(1.0, 0.0, 0.0);
    let new = |surface: &Surface, near: Vec3, normal: Vec3| {
        let e = FlatAnchor::new(
            surface,
            near,
            (out * 20.0, normal),
            UP,
            Vec2::ZERO,
            0.0,
            false,
        )
        .unwrap_err();
        *e.develop_failure().unwrap()
    };
    let plane = Surface::Plane {
        origin: [0.0; 3],
        u_axis: [1.0, 0.0, 0.0],
        v_axis: [0.0, 1.0, 0.0],
    };
    assert_eq!(new(&plane, out, out), DevelopFailure::NotExactClass);
    let up = Vec3::new(0.0, 0.0, 1.0);
    assert_eq!(
        new(&cylinder(20.0), up, out),
        DevelopFailure::NoUnitDirection
    );
    assert_eq!(
        new(&cylinder(20.0), out, up),
        DevelopFailure::NoUnitDirection
    );
    let below = Vec3::new(0.1, 0.0, -50.0);
    assert_eq!(
        new(&cone(20.0, FRAC_PI_6), below, out),
        DevelopFailure::AtApex
    );
}

/// A chain's joints are one point exactly, a level and an upright line's among them, and each curve
/// stays within its bound of the exact fold after its ends moved.
#[test]
fn a_chains_curves_share_their_ends() {
    let corners = [
        [0.0, 0.0],
        [12.0, 1e-7],
        [12.0 + 1e-7, 10.0],
        [3.0, 14.0],
        [0.0, 0.0],
    ];
    let curves: Vec<_> = corners
        .windows(2)
        .map(|w| (line(w[0], w[1]), [0.0, 1.0]))
        .collect();
    let anchor = on_cylinder();
    let made = fold_chain(&Kernel::default(), &anchor, &curves, true, TARGET).unwrap();
    assert_eq!(made.len(), 4);
    assert!(matches!(made[0].curve, Curve::Circle { .. }));
    assert!(matches!(made[1].curve, Curve::Line { .. }));
    let truth = round_cylinder(20.0);
    for (i, one) in made.iter().enumerate() {
        let next = &made[(i + 1) % 4];
        assert_eq!(one.end(true), next.end(false), "joint {i}");
        assert!(one.bound <= TARGET, "{}", one.bound);
        let (flat, reader) = (Reader::new(&curves[i].0, [0.0, 1.0]), made_reader(one));
        for j in 0..=200 {
            let s = f64::from(j) / 200.0;
            let off = (reader.point(s) - truth(flat.point(s))).length();
            assert!(off <= one.bound, "{i} at {s}: {off:e} past {:e}", one.bound);
        }
    }
    // Open, the last curve and the first are left alone.
    let open = fold_chain(&Kernel::default(), &anchor, &curves[..3], false, TARGET).unwrap();
    assert_eq!(open.len(), 3);
    // One curve closes on itself.
    let around = [(circle([0.0, 0.0], 5.0), [0.0, TAU])];
    let made = fold_chain(&Kernel::default(), &anchor, &around, true, TARGET).unwrap();
    assert_eq!(made[0].end(true), made[0].end(false));
}

/// A curve with no length is left out and the chain runs on over it; a refusal names its curve.
#[test]
fn a_chain_skips_a_point_and_names_a_refused_curve() {
    let whole = [0.0, 1.0];
    let still = Curve::Spline {
        knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
        points: vec![[5.0, 5.0, 0.0]; 4],
    };
    let curves = [
        (line([0.0, 0.0], [5.0, 5.0]), whole),
        (still.clone(), whole),
        (line([5.0, 5.0], [9.0, 2.0]), whole),
    ];
    let k = Kernel::default();
    let anchor = on_cylinder();
    let made = fold_chain(&k, &anchor, &curves, false, TARGET).unwrap();
    assert_eq!(made.len(), 2);
    assert_eq!(made[0].end(true), made[1].end(false));
    let none = fold_chain(&k, &anchor, &[(still, whole)], true, TARGET).unwrap();
    assert!(none.is_empty());
    let raised = Curve::Line {
        start: [9.0, 2.0, 0.0],
        end: [9.0, 3.0, 1.0],
    };
    let [a, b, c] = curves;
    let e = fold_chain(&k, &anchor, &[a, b, c, (raised, whole)], false, TARGET).unwrap_err();
    assert_eq!(e.curve, 3);
    assert_eq!(
        e.why.develop_failure(),
        Some(&DevelopFailure::OffFlat { off: 1.0 })
    );
}

/// Two lines nearly along a parallel, at two heights: each alone is an arc, and those can't share
/// an end, so the later one is followed by cubics. At one height both stay arcs.
#[test]
fn arcs_at_two_heights_still_share_their_end() {
    let k = Kernel::default();
    let anchor = on_cylinder();
    let whole = [0.0, 1.0];
    let bent = [
        (line([0.0, 0.0], [10.0, 0.02 * TARGET]), whole),
        (line([10.0, 0.02 * TARGET], [20.0, 0.06 * TARGET]), whole),
    ];
    for (curve, span) in &bent {
        let alone = fold_curve(&k, &anchor, curve, *span, TARGET / 3.0).unwrap();
        assert!(alone.is_arc());
    }
    let made = fold_chain(&k, &anchor, &bent, false, TARGET).unwrap();
    assert!(made[0].is_arc() && !made[1].is_arc());
    assert_eq!(made[0].end(true), made[1].end(false));
    assert!(made.iter().all(|one| one.bound <= TARGET));
    let level = [
        (line([0.0, 3.0], [10.0, 3.0]), whole),
        (line([10.0, 3.0], [20.0, 3.0]), whole),
    ];
    let made = fold_chain(&k, &anchor, &level, false, TARGET).unwrap();
    assert!(made.iter().all(FoldedCurve::is_arc));
    let gap = made[0].end(true).unwrap() - made[1].end(false).unwrap();
    assert!(gap.length() < 1e-11, "{:e}", gap.length());
}

/// Drawn ends too far apart to meet within the target are refused, by the curve that would be moved;
/// ends less than a quarter of the target apart meet within it.
#[test]
fn ends_too_far_apart_for_the_target_are_refused() {
    let k = Kernel::default();
    let target = 1e-6;
    let anchor = outside(&cylinder(0.1), 0.1, 0.0);
    let whole = [0.0, 1.0];
    let chain = |start: f64| {
        [
            (line([0.0, 0.0], [0.1, 6e-7]), whole),
            (line([0.1, start], [0.1, 0.1]), whole),
        ]
    };
    let refused = fold_chain(&k, &anchor, &chain(1.5e-6), false, target).unwrap_err();
    assert!(
        matches!(
            refused.why.develop_failure(),
            Some(DevelopFailure::NotCertified { bound, .. }) if *bound > target
        ),
        "{refused:?}"
    );
    for start in [6e-7, 8e-7, 4e-7] {
        let made = fold_chain(&k, &anchor, &chain(start), false, target).unwrap();
        assert!(made.iter().all(|one| one.bound <= target), "{start:e}");
        assert_eq!(made[0].end(true), made[1].end(false));
    }
}

/// A curve of more smooth pieces than the budget is refused, though each piece is one step; one of just
/// as many is folded. A straight run up the cylinder, 0.001 between corners.
#[test]
fn more_smooth_pieces_than_the_budget_are_refused() {
    let run = |pieces: usize| {
        let at = |third: usize| [0.0, third as f64 / 3.0 * 0.001, 0.0];
        let mut knots = vec![0.0; 4];
        for i in 1..pieces {
            knots.extend([i as f64; 3]);
        }
        knots.extend([pieces as f64; 4]);
        let curve = Curve::Spline {
            knots,
            points: (0..=3 * pieces).map(at).collect(),
        };
        folded(&on_cylinder(), &curve, [0.0, pieces as f64], TARGET)
    };
    assert!(run(MAX_PIECES).unwrap().bound <= TARGET);
    let refused = run(MAX_PIECES + 1).unwrap_err();
    assert!(
        matches!(
            refused.develop_failure(),
            Some(DevelopFailure::NotCertified { .. })
        ),
        "{refused:?}"
    );
}

/// How far round a curve reaches is read between its steps too: a circle's widest points lie at none
/// of their ends.
#[test]
fn the_angle_reached_includes_where_the_curve_turns_back() {
    let k = Kernel::default();
    let r = 5.0;
    let round = |from: f64| {
        let span = [from, from + TAU];
        let made = fold_curve(&k, &on_cylinder(), &circle([0.0, 0.0], r), span, TARGET).unwrap();
        made.u[1] - made.u[0]
    };
    for from in [0.0, 0.3, 1.234] {
        let off = (round(from) - 2.0 * r / 20.0).abs();
        assert!(off <= 2.0 * TARGET / 20.0 + 1e-12, "{from}: {off:e}");
    }
}

#[path = "fold_wall_tests.rs"]
mod wall;
