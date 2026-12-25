//! One wall of a corner moved or drafted where an end face of the part changes slope at that corner: the
//! crease stays where it was at both ends (tangency-labs/solidcraft#39608). Every volume is by
//! hand.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::disallowed_methods // the closed form's oracle, not ops geometry
)]

use solidcore_ops::boolean::boolean;
use solidcore_ops::prism::extrude_planar_regions;
use solidcore_ops::{draft, offset_faces, Body, BooleanOp, CheckLevel};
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

/// At the new outside corner (20 - d, -d), the extension of the far top passes
/// below the bottom for d > 10. Both folds stay at x = 20 (#40254).
#[test]
fn outside_corner_keeps_both_folds_when_the_far_top_crosses_the_bottom() {
    let plan = [
        [0.0, 0.0],
        [20.0, 0.0],
        [40.0, 20.0],
        [40.0, 30.0],
        [0.0, 30.0],
    ];
    let side = [
        [0.0, 0.0],
        [20.0, 0.0],
        [40.0, -10.0],
        [40.0, 30.0],
        [20.0, 10.0],
        [0.0, 10.0],
    ];
    let upright = Plane {
        origin: Vec3::new(0.0, 0.0, 0.0),
        x: Vec3::new(1.0, 0.0, 0.0),
        y: Vec3::new(0.0, 0.0, 1.0),
    };
    let start = boolean(
        prism(&Plane::XY, &plan, -50.0, 50.0),
        prism(&upright, &side, -50.0, 50.0),
        BooleanOp::Intersect,
    )
    .unwrap()
    .unwrap();
    // The left half contributes 20 * 30 * 10, the right the integral of
    // (30 - t)(10 + 1.5 t) for t = x - 20 from 0 to 20.
    assert!((start.volume(1e-10).unwrap() - 15000.0).abs() < 1e-8);
    for d in (10..=16).map(f64::from) {
        let b = start.copy().unwrap();
        let order = b.to_record().unwrap().1;
        let f = b.face_at(&order, [10.0, 0.0, 5.0], 1e-3).unwrap().unwrap();
        offset_faces(&b, &order, &[f], d).unwrap();
        let report = b.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "{d}: {}", report.text);

        // The added trapezoid has parallel sides 20 and 20 - d, all 10 high.
        let want = 15000.0 + 10.0 * d * (20.0 - d / 2.0);
        let got = b.volume(1e-10).unwrap();
        assert!((got - want).abs() < 1e-8, "{d}: {got}, expected {want}");

        let mut ends = Vec::new();
        for vertex in b.to_record().unwrap().0.vertices {
            let [x, y, z] = vertex.point;
            if (x - (20.0 - d)).abs() < 1e-8 && (y + d).abs() < 1e-8 {
                ends.push(z);
            }
        }
        ends.sort_by(f64::total_cmp);
        assert!(
            matches!(ends.as_slice(), [lo, hi] if lo.abs() < 1e-8 && (hi - 10.0).abs() < 1e-8),
            "{d}: corner heights {ends:?}"
        );
    }
}

/// With a sloping near top and a shallower wall the corner moves twice as far
/// along x. At x = 4 the two top planes cut it at 38.4 and -6.4 (#40254).
#[test]
fn outside_corner_ends_on_the_near_slope_of_the_top() {
    let (lower, upper) = ([0.0, -0.5], [0.1, 2.9]);
    let b = part(0.5, lower, upper);
    let order = b.to_record().unwrap().1;
    let f = b.face_at(&order, [10.0, 0.0, 20.0], 1e-3).unwrap().unwrap();
    offset_faces(&b, &order, &[f], 8.0).unwrap();
    let report = b.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{}", report.text);
    let want = by_hand(0.5, lower, upper, [8.0, 0.0]);
    let got = b.volume(1e-10).unwrap();
    assert!((got - want).abs() < 1e-8, "{got}, expected {want}");
}
