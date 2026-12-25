//! One wall of a corner moved or drafted where an end face of the part changes slope at that corner: the
//! crease stays where it was at both ends (tangency-labs/solidcraft#39608). Then the same where the
//! end face, or the corner's other wall, changes slope a little beside the corner (#33940). Every
//! volume is by hand.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::disallowed_methods // the closed form's oracle, not ops geometry
)]

use solidcore_ops::boolean::boolean;
use solidcore_ops::prism::extrude_planar_regions;
use solidcore_ops::{draft, offset_faces, Body, BooleanOp, CheckLevel};
use solidcore_record::{Loop2, Plane, Region2, Seg2, Vec2, Vec3};
use std::f64::consts::PI;

/// The corner's x, and that of every crease at it.
const S: f64 = 20.0;
/// The part runs from x = 0 to here,
const END: f64 = 40.0;
/// and from its two walls to y = here.
const BACK: f64 = 30.0;

/// The solid over the polygon `points` of `plane`, from `start` to `end` along its normal.
fn prism(plane: &Plane, points: &[[f64; 2]], start: f64, end: f64) -> Body {
    let corners: Vec<Vec2> = points.iter().map(|p| Vec2::new(p[0], p[1])).collect();
    let region = Region2 {
        outer: Loop2::polygon(&corners),
        holes: vec![],
    };
    extrude_planar_regions(plane, &[region], start, end).unwrap()
}

/// The height at `x` of a face that has the height `base` at the crease, the slope `left` before
/// it and `right` after it.
fn height_beside(base: f64, crease: f64, [left, right]: [f64; 2], x: f64) -> f64 {
    base + (x - crease) * if x < crease { left } else { right }
}

/// [`height_beside`] with the crease at the corner.
fn height(base: f64, slopes: [f64; 2], x: f64) -> f64 {
    height_beside(base, S, slopes, x)
}

/// The part: walls y = 0 (x < 20) and y = `slope` (x - 20) in front, y = 30 behind, between a
/// lower face through z = 0 and an upper one through z = 40 at x = `crease` with the slopes
/// `lower` and `upper`.
fn part_beside(slope: f64, crease: f64, lower: [f64; 2], upper: [f64; 2]) -> Body {
    let far = slope * (END - S);
    let plan = [[0.0, 0.0], [S, 0.0], [END, far], [END, BACK], [0.0, BACK]];
    let block = prism(&Plane::XY, &plan, -200.0, 300.0);
    let mut side = Vec::new();
    for x in [-5.0, crease, END + 5.0] {
        if x != crease || lower[0] != lower[1] {
            side.push([x, height_beside(0.0, crease, lower, x)]);
        }
    }
    for x in [END + 5.0, crease, -5.0] {
        if x != crease || upper[0] != upper[1] {
            side.push([x, height_beside(40.0, crease, upper, x)]);
        }
    }
    let upright = Plane {
        origin: Vec3::new(0.0, 0.0, 0.0),
        x: Vec3::new(1.0, 0.0, 0.0),
        y: Vec3::new(0.0, 0.0, 1.0),
    };
    let between = prism(&upright, &side, -100.0, 100.0);
    boolean(block, between, BooleanOp::Intersect)
        .unwrap()
        .unwrap()
}

/// [`part_beside`] with the crease at the corner.
fn part(slope: f64, lower: [f64; 2], upper: [f64; 2]) -> Body {
    part_beside(slope, S, lower, upper)
}

/// The volume of [`part_beside`] with the front walls moved out by `out`: over x it is `30 - front(x)`
/// deep and `upper(x) - lower(x)` high, `front` the lower of the two walls' lines at an inside
/// corner (`slope < 0`) and the higher at an outside one. Between the ends, the crease and the
/// walls' new corner both are straight in x, so Simpson's rule on each piece is exact.
fn by_hand_beside(slope: f64, crease: f64, lower: [f64; 2], upper: [f64; 2], out: [f64; 2]) -> f64 {
    let second = out[1] * (1.0 + slope * slope).sqrt();
    let front = |x: f64| {
        let (a, b) = (-out[0], slope * (x - S) - second);
        if slope < 0.0 {
            a.min(b)
        } else {
            a.max(b)
        }
    };
    let section = |x: f64| {
        (BACK - front(x))
            * (height_beside(40.0, crease, upper, x) - height_beside(0.0, crease, lower, x))
    };
    let corner = (S + (second - out[0]) / slope).clamp(0.0, END);
    let (mut from, mut volume) = (0.0, 0.0);
    for to in [corner.min(crease), corner.max(crease), END] {
        volume +=
            (to - from) / 6.0 * (section(from) + 4.0 * section((from + to) / 2.0) + section(to));
        from = to;
    }
    volume
}

/// [`by_hand_beside`] with the crease at the corner.
fn by_hand(slope: f64, lower: [f64; 2], upper: [f64; 2], out: [f64; 2]) -> f64 {
    by_hand_beside(slope, S, lower, upper, out)
}

/// Each wall in turn moved out and in, at an inside and an outside corner, under an upper face
/// that dips or peaks there and over a flat or a creased lower one.
///
/// Where both the walls' edge and the crease are inside edges, two of the four edges at the
/// corner are inside and two outside, by turns. The four faces no longer meet in one point once
/// a wall has moved, and each edge was ended at the nearer of its two cuts, which let the sloped
/// face at one end run on past the crease with no message.
#[test]
fn a_crease_at_a_corner_stays_when_a_wall_beside_it_moves() {
    let flat = [0.0, 0.0];
    let ends = [
        (flat, [-0.3, 0.4]),
        (flat, [0.0, 0.5]),
        (flat, [0.3, -0.4]),
        ([0.5, -0.25], flat),
        ([-0.5, 0.25], flat),
        ([1.0, -1.0], [0.6, 0.0]),
        ([0.4, -0.2], [-0.2, 0.7]),
    ];
    let mut wrong = Vec::new();
    for slope in [-0.5, 0.5] {
        for (lower, upper) in ends {
            let start = part(slope, lower, upper);
            let got = start.volume(1e-10).unwrap();
            let want = by_hand(slope, lower, upper, [0.0; 2]);
            assert!((got - want).abs() < 1e-8 * want, "{got}, not {want}");
            for d in [-1.5, -0.3, 0.3, 1.5] {
                for (wall, out) in [[d, 0.0], [0.0, d]].into_iter().enumerate() {
                    let what = format!("slope {slope}, {lower:?} {upper:?}, wall {wall} by {d}");
                    let b = start.copy().unwrap();
                    let order = b.to_record().unwrap().1;
                    let at = [[10.0, 0.0, 20.0], [30.0, 10.0 * slope, 20.0]];
                    let f = b.face_at(&order, at.into_iter().nth(wall).unwrap(), 1e-3);
                    if let Err(e) = offset_faces(&b, &order, &[f.unwrap().expect("a wall")], d) {
                        wrong.push(format!("{what}: {e}"));
                        continue;
                    }
                    let report = b.check(CheckLevel::All).unwrap();
                    assert!(report.is_valid(), "{what}: {}", report.text);
                    let got = b.volume(1e-10).unwrap();
                    let want = by_hand(slope, lower, upper, out);
                    if (got - want).abs() > 1e-8 * want {
                        wrong.push(format!("{what}: {got}, not {want}"));
                    }
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// The first wall moved out 9 at an inside corner where the upper face falls 2.9 before the crease:
/// carried on to the walls' new corner at x = 38 that half lies at z = -12.2, below the lower face,
/// and the other half at z = 41.8. The corner's edge ends at 41.8, the cut it reaches last from
/// below, though the other is further from its middle.
#[test]
fn a_crease_stays_where_a_steep_face_would_pass_the_corner_s_other_end() {
    let (lower, upper) = ([0.0, 0.0], [-2.9, 0.1]);
    let b = part(-0.5, lower, upper);
    let order = b.to_record().unwrap().1;
    let f = b.face_at(&order, [10.0, 0.0, 20.0], 1e-3).unwrap();
    offset_faces(&b, &order, &[f.expect("a wall")], 9.0).unwrap();
    let report = b.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{}", report.text);
    let want = by_hand(-0.5, lower, upper, [9.0, 0.0]);
    let got = b.volume(1e-10).unwrap();
    assert!((got - want).abs() < 1e-8 * want, "{got}, not {want}");
}

/// The first wall drafted 3 degrees each way about z = 0 at an inside corner where both end faces
/// change slope.
///
/// With `t` the angle's tangent the wall is y = t z, so at (x, z) the front is the lower of `t z`
/// and the other wall's `w = -(x - 20) / 2`; they cross at `z = w / t`. Over the height at x the
/// front adds up in closed form, a square in x between the crease and where that crossing passes
/// an end face, so Simpson's rule on each piece is exact.
#[test]
fn a_crease_at_a_corner_stays_when_a_wall_beside_it_is_drafted() {
    let (slope, lower, upper) = (-0.5, [0.4, -0.2], [-0.2, 0.7]);
    let up = [0.0, 0.0, 1.0];
    for angle in [3.0_f64.to_radians(), -3.0_f64.to_radians()] {
        let b = part(slope, lower, upper);
        let order = b.to_record().unwrap().1;
        let f = b.face_at(&order, [10.0, 0.0, 20.0], 1e-3).unwrap();
        draft(&b, &order, &[f.expect("a wall")], [0.0; 3], up, up, angle).unwrap();
        let report = b.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "{}", report.text);

        let t = angle.tan();
        let section = |x: f64| {
            let (low, high) = (height(0.0, lower, x), height(40.0, upper, x));
            let w = slope * (x - S);
            let c = (w / t).clamp(low, high);
            let front = if t > 0.0 {
                t * (c * c - low * low) / 2.0 + w * (high - c)
            } else {
                w * (c - low) + t * (high * high - c * c) / 2.0
            };
            BACK * (high - low) - front
        };
        let mut ends = vec![0.0, S, END];
        for (base, slopes) in [(0.0, lower), (40.0, upper)] {
            for (k, half) in slopes.into_iter().zip([0.0..S, S..END]) {
                // slope (x - 20) = t (base + k (x - 20))
                let x = S + t * base / (slope - t * k);
                if half.contains(&x) {
                    ends.push(x);
                }
            }
        }
        ends.sort_by(f64::total_cmp);
        let mut want = 0.0;
        for piece in ends.windows(2) {
            let (p, q) = (piece[0], piece[1]);
            want += (q - p) / 6.0 * (section(p) + 4.0 * section((p + q) / 2.0) + section(q));
        }
        let got = b.volume(1e-10).unwrap();
        assert!(
            (got - want).abs() < 1e-8 * want,
            "{angle}: {got}, not {want}"
        );
    }
}

const FLAT: [f64; 2] = [0.0, 0.0];

/// Asserts that `b` is a sound body of the volume `want`.
fn holds(b: &Body, want: f64) {
    let report = b.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{}", report.text);
    let got = b.volume(1e-10).unwrap();
    assert!((got - want).abs() < 1e-8 * want, "{got}, not {want}");
}

/// The first wall moved out at an inside corner, the top creased 1 mm past it: up to the crease
/// (0.4 mm) the part is right. 9 mm out the crease has to end on the moved wall, which the move
/// can't build: it says so and leaves the part as it was, and never runs the first half of the
/// top on past the crease.
#[test]
fn a_crease_past_an_inside_corner_is_not_run_over() {
    let (slope, crease, upper) = (-0.5, 21.0, [-2.9, 0.1]);
    for (d, builds) in [(0.4, true), (9.0, false)] {
        let b = part_beside(slope, crease, FLAT, upper);
        let order = b.to_record().unwrap().1;
        let f = b.face_at(&order, [10.0, 0.0, 20.0], 1e-3).unwrap();
        let moved = offset_faces(&b, &order, &[f.expect("a wall")], d);
        assert_eq!(moved.is_ok(), builds, "{d}");
        let out = if builds { d } else { 0.0 };
        holds(&b, by_hand_beside(slope, crease, FLAT, upper, [out, 0.0]));
    }
}

/// The first wall moved out at an outside corner, the top creased in a valley 8 mm before it: the
/// walls' new corner reaches the crease at 4 mm, and past it the second wall meets the first half
/// of the top.
#[test]
fn a_wall_moves_out_past_a_valley_beside_an_outside_corner() {
    let (slope, crease, upper) = (0.5, 12.0, [0.0, 0.3]);
    for d in [3.0, 4.0, 6.0] {
        let b = part_beside(slope, crease, FLAT, upper);
        let order = b.to_record().unwrap().1;
        let f = b.face_at(&order, [10.0, 0.0, 20.0], 1e-3).unwrap();
        offset_faces(&b, &order, &[f.expect("a wall")], d).unwrap();
        holds(&b, by_hand_beside(slope, crease, FLAT, upper, [d, 0.0]));
    }
}

/// The first wall moved out at an outside corner by just what brings the new corner to the crease,
/// the top and the bottom both creased there, so steep before it that their first halves cross
/// 20 / 2.9 mm behind the crease, before the old corner. The part between them past the second wall
/// is not the wall's: the move is built without it, or refused with the part left as it was.
#[test]
fn a_wall_moved_to_a_crease_of_top_and_bottom_takes_nothing_past_the_other_wall() {
    let (slope, upper) = (0.5, [-2.9, 0.1]);
    let lower = [2.9, -0.1];
    for (crease, d) in [(12.0, 4.0), (8.0, 6.0)] {
        let b = part_beside(slope, crease, lower, upper);
        let order = b.to_record().unwrap().1;
        let f = b.face_at(&order, [10.0, 0.0, 20.0], 1e-3).unwrap();
        let moved = offset_faces(&b, &order, &[f.expect("a wall")], d);
        let out = if moved.is_ok() { d } else { 0.0 };
        holds(&b, by_hand_beside(slope, crease, lower, upper, [out, 0.0]));
    }
}

/// The block x 0 to 40, y 0 to 30, z 0 to the lower of 38 + x and 40 + y / 2 with a leg in front
/// of its wall y = 0, up to x = 40: `side` is the leg's other side, from that wall to the leg's
/// end. `round` stands in for the last piece of the side.
fn legged(side: &[[f64; 2]], round: Option<Seg2>) -> Body {
    let mut corners = vec![[0.0, 0.0]];
    corners.extend(side);
    corners.extend([[40.0, side.last().unwrap()[1]], [40.0, 30.0], [0.0, 30.0]]);
    let corners: Vec<Vec2> = corners.iter().map(|p| Vec2::new(p[0], p[1])).collect();
    let mut outer = Loop2::polygon(&corners);
    if let Some(round) = round {
        *outer.segs.get_mut(side.len() - 1).unwrap() = round;
    }
    let region = Region2 {
        outer,
        holes: vec![],
    };
    let mut body = extrude_planar_regions(&Plane::XY, &[region], 0.0, 100.0).unwrap();
    let left = [[-5.0, -5.0], [45.0, -5.0], [45.0, 83.0], [-5.0, 33.0]];
    let front = [[-20.0, -5.0], [40.0, -5.0], [40.0, 60.0], [-20.0, 30.0]];
    for (x, under) in [([1.0, 0.0], left), ([0.0, 1.0], front)] {
        let plane = Plane {
            origin: Vec3::new(0.0, 0.0, 0.0),
            x: Vec3::new(x[0], x[1], 0.0),
            y: Vec3::new(0.0, 0.0, 1.0),
        };
        let under = prism(&plane, &under, -100.0, 100.0);
        body = boolean(body, under, BooleanOp::Intersect).unwrap().unwrap();
    }
    body
}

/// The wall beside a leg moved out by more than 4 mm, where the slope 38 + x ends on it, and to or
/// past the place where the leg's side turns: a valley, a ridge just there, a round.
///
/// By hand: the block out to y = -d less the 17^3 / 3 the slope takes off it, and the leg from
/// there on. Its section at y = -u is (40 - side) (40 - u / 2), exact by Simpson's rule for a
/// straight side; the round of radius 4 about (24, -6) leaves its square less a quarter disc.
#[test]
fn a_wall_moves_out_past_the_place_where_the_leg_beside_it_turns() {
    let leg = |from: f64, lean: f64| {
        let at = |u: f64| (20.0 + lean * (u - 5.0)) * (40.0 - u / 2.0);
        (12.0 - from) / 6.0 * (at(from) + 4.0 * at((from + 12.0) / 2.0) + at(12.0))
    };
    let round = Seg2::Arc {
        center: Vec2::new(24.0, -6.0),
        radius: 4.0,
        start: PI,
        sweep: PI / 2.0,
    };
    let cases = [
        (
            "a valley",
            legged(&[[20.0, 0.0], [20.0, -5.0], [14.0, -12.0]], None),
            7.0,
            leg(7.0, 6.0 / 7.0),
        ),
        (
            "to a ridge",
            legged(&[[20.0, 0.0], [20.0, -5.0], [26.0, -12.0]], None),
            5.0,
            leg(5.0, -6.0 / 7.0),
        ),
        (
            "to a round",
            legged(&[[20.0, 0.0], [20.0, -6.0], [24.0, -10.0]], Some(round)),
            6.0,
            2880.0 - 576.0 + 148.0 * PI - 32.0 / 3.0,
        ),
    ];
    let mut refused = Vec::new();
    for (name, b, d, leg) in cases {
        let order = b.to_record().unwrap().1;
        let f = b.face_at(&order, [10.0, 0.0, 20.0], 1e-3).unwrap();
        if let Err(e) = offset_faces(&b, &order, &[f.expect("a wall")], d) {
            refused.push(format!("{name}: {e}"));
            continue;
        }
        let block = 40.0 * (40.0 * (30.0 + d) + (900.0 - d * d) / 4.0);
        holds(&b, block - 17.0_f64.powi(3) / 3.0 + leg);
    }
    assert!(refused.is_empty(), "{refused:#?}");
}
