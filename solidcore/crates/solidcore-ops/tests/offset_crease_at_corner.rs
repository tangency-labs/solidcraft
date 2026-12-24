//! One wall of a corner moved where an end face of the part changes slope at that corner: the
//! crease stays where it was at both ends (tangency-labs/solidcraft#39608). Every volume is by
//! hand.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::disallowed_methods // the closed form's oracle, not ops geometry
)]

use solidcore_ops::boolean::boolean;
use solidcore_ops::prism::extrude_planar_regions;
use solidcore_ops::{blend, offset_faces, Blend, Body, BooleanOp, CheckLevel, Corners};
use solidcore_record::{Loop2, Plane, Region2, Vec2, Vec3};

/// The corner's x, and that of every crease.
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

/// The height over `base` at `x` of a face that has the slope `left` before the crease and
/// `right` after it.
fn height(base: f64, [left, right]: [f64; 2], x: f64) -> f64 {
    base + (x - S) * if x < S { left } else { right }
}

/// The part: walls y = 0 (x < 20) and y = `slope` (x - 20) in front, y = 30 behind, between a
/// lower face through z = 0 and an upper one through z = 40 at x = 20 with the slopes `lower`
/// and `upper`.
fn part(slope: f64, lower: [f64; 2], upper: [f64; 2]) -> Body {
    let far = slope * (END - S);
    let plan = [[0.0, 0.0], [S, 0.0], [END, far], [END, BACK], [0.0, BACK]];
    let block = prism(&Plane::XY, &plan, -60.0, 100.0);
    let mut side = Vec::new();
    for x in [-5.0, S, END + 5.0] {
        if x != S || lower[0] != lower[1] {
            side.push([x, height(0.0, lower, x)]);
        }
    }
    for x in [END + 5.0, S, -5.0] {
        if x != S || upper[0] != upper[1] {
            side.push([x, height(40.0, upper, x)]);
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

/// The volume of [`part`] with the front walls moved out by `out`. Over x the part is
/// `30 - front(x)` deep and `upper(x) - lower(x)` high, where `front` is the lower of the two
/// walls' lines at an inside corner (`slope < 0`) and the higher at an outside one, a wall of
/// slope m moved out by d being `d sqrt(1 + m^2)` lower. Between the crease and the walls' new
/// corner both are straight in x, so Simpson's rule on each piece is exact.
fn by_hand(slope: f64, lower: [f64; 2], upper: [f64; 2], out: [f64; 2]) -> f64 {
    let second = out[1] * (1.0 + slope * slope).sqrt();
    let lines = |x: f64| (-out[0], slope * (x - S) - second);
    let front = |x: f64| {
        let (a, b) = lines(x);
        if slope < 0.0 {
            a.min(b)
        } else {
            a.max(b)
        }
    };
    let corner = S + (second - out[0]) / slope;
    let section = |x: f64| (BACK - front(x)) * (height(40.0, upper, x) - height(0.0, lower, x));
    let piece =
        |a: f64, b: f64| (b - a) / 6.0 * (section(a) + 4.0 * section((a + b) / 2.0) + section(b));
    let (first, last) = (S.min(corner), S.max(corner));
    piece(0.0, first) + piece(first, last) + piece(last, END)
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

/// The second wall moved out 1.971 with the corner rounded 1.194: the corner goes to about x = 15.5,
/// clear of the crease in the lower face at x = 20, and the round goes with it.
///
/// Before the crease the part is `40 - 1.816 (x - 20)` high, straight in x, so the round adds the
/// area between the walls and its arc times the height over that area's centroid. With `h` half the
/// angle the walls turn by, the area is the kite between the corner, the arc's ends and its centre
/// less the sector, `r^2 (tan h - h)`. About the centre, along the line to the corner, the kite's
/// moment is `r^3 tan h (cos h + 1 / cos h) / 3` and the sector's `2 r^3 sin h / 3`.
///
/// At many creases such a round can't be taken off and the move is refused (solidcraft#39556). It can
/// be here.
#[test]
fn a_crease_at_a_rounded_corner_stays_when_a_wall_beside_it_moves() {
    let (slope, lower, upper) = (-0.483_f64, [0.816, -0.8], [-1.0, -1.0]);
    let (r, d) = (1.194, 1.971);
    let b = part(slope, lower, upper);
    let edge = solidcore_ops::pick::edges(&b, &[[S, 0.0, 20.0]], 1e-6)
        .unwrap()
        .unwrap();
    blend(&b, Blend::Round, &edge, &[r], &[], Corners::Filled).unwrap();
    let order = b.to_record().unwrap().1;
    let f = b.face_at(&order, [30.0, 10.0 * slope, 20.0], 1e-3).unwrap();
    offset_faces(&b, &order, &[f.expect("a wall")], d).unwrap();
    let report = b.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{}", report.text);

    let h = slope.abs().atan() / 2.0;
    let area = r * r * (h.tan() - h);
    let moment = r * r * r * (h.tan() * (h.cos() + 1.0 / h.cos()) - 2.0 * h.sin()) / 3.0;
    let from_corner = r / h.cos() - moment / area;
    // from the corner to the arc's centre: square to the line halfway between the walls
    let corner = S + d * (1.0 + slope * slope).sqrt() / slope;
    let middle = corner - from_corner * h.sin();
    let tall = height(40.0, upper, middle) - height(0.0, lower, middle);
    let want = by_hand(slope, lower, upper, [0.0, d]) + area * tall;
    let got = b.volume(1e-10).unwrap();
    assert!((got - want).abs() < 1e-7 * want, "{got}, not {want}");
}
