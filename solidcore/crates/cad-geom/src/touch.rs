//! Where a free-form curve comes nearest to touching a line or a circle, on the curve's exact pieces:
//! what a sketch solver brings to zero for a tangent whose touch it has to find.

use cad_values::{Seg2, Vec2};

use crate::det::DetMath;
use crate::prelude::*;

/// Steps per exact piece of a free-form curve between which [`turning_gap`] looks for a turn.
const TURN_STEPS: usize = 24;

/// The line or round a free-form curve is tangent to.
#[derive(Clone, Copy, Debug)]
pub enum Partner {
    /// The endless line through two points.
    Line(Vec2, Vec2),
    /// The whole circle about a centre, with its radius.
    Round(Vec2, f64),
}

impl Partner {
    /// The signed gap from `q` to it.
    fn gap(self, q: Vec2) -> f64 {
        match self {
            Partner::Line(a, b) => (b - a).cross(q - a) / (b - a).len().max(1e-12),
            Partner::Round(c, r) => q.dist(c) - r,
        }
    }
    /// The gap's rate at `q` along `d`, up to a positive factor: zero where the curve running along
    /// `d` runs alongside it.
    fn rate(self, q: Vec2, d: Vec2) -> f64 {
        match self {
            Partner::Line(a, b) => (b - a).normalized().unwrap_or(Vec2::ZERO).cross(d),
            Partner::Round(c, _) => (q - c).dot(d),
        }
    }
    /// The sine of the angle at `q` between a curve running along `d` and it.
    fn sine(self, q: Vec2, d: Vec2) -> f64 {
        let d = d.normalized().unwrap_or(Vec2::ZERO);
        match self {
            Partner::Line(..) => self.rate(q, d),
            Partner::Round(c, _) => (q - c).normalized().unwrap_or(Vec2::ZERO).dot(d),
        }
    }
}

/// How near a free-form curve is to touching a line or a round.
#[derive(Clone, Copy, Debug)]
pub struct Touch {
    /// The gap where it turns, smallest of those along the curve.
    pub turn: Option<f64>,
    /// At the nearer end of an open curve: the gap there, and the sine of the angle between the
    /// two over the curve's length. Both are zero where they touch at the end.
    pub end: Option<[f64; 2]>,
}

impl Touch {
    /// One value that is zero where the two touch: the smallest turn's gap, or an end's gap and sine together.
    /// The sine pulls a curve that only passes through the end round until the gap turns, where the
    /// sine is zero and this is that turn's gap. It has no sign: with the gap's it would jump where
    /// the gap is zero, just where a curve through the end starts, and the solver could not turn it.
    pub fn gap(self) -> Option<f64> {
        let end = self.end.map(|[gap, sine]| gap.det_hypot(sine));
        [self.turn, end]
            .into_iter()
            .flatten()
            .min_by(|a, b| a.abs().total_cmp(&b.abs()))
    }
    /// Two values that are both zero where the two touch: a turn's gap alone while there is one, else an end's gap and
    /// sine each for itself.
    pub fn rows(self) -> [f64; 2] {
        self.turn
            .map(|gap| [gap, 0.0])
            .or(self.end)
            .unwrap_or_default()
    }
}

/// The control points of a piece of a free-form curve, which it stays among and whose sides, one to the
/// next, its direction stays between. `None` for a piece without such points.
fn piece_controls(seg: &Seg2) -> Option<Vec<Vec2>> {
    match seg {
        Seg2::Line { a, b } => Some(vec![*a, *b]),
        Seg2::Cubic { p0, p1, p2, p3 } => Some(vec![*p0, *p1, *p2, *p3]),
        Seg2::Conic { a, apex, b, w } if *w >= 0.0 => Some(vec![*a, *apex, *b]),
        Seg2::Bezier { n, p } => p.get(..=usize::from(*n)).map(<[Vec2]>::to_vec),
        Seg2::Arc { .. } | Seg2::Conic { .. } => None,
    }
}

/// What is known of a piece of a free-form curve beside `other` without walking it: how far from its
/// start it can go, and whether the gap to `other` can turn on it. The gap's rate is linear in the point
/// and in the direction there, so it keeps the sign it has for every control point with every side.
pub fn piece_bounds(seg: &Seg2, other: Partner) -> (f64, bool) {
    let Some(points) = piece_controls(seg) else {
        return (f64::INFINITY, true);
    };
    let Some(first) = points.first() else {
        return (f64::INFINITY, true);
    };
    let reach = points.iter().map(|p| p.dist(*first)).fold(0.0, f64::max);
    let (mut least, mut most) = (f64::INFINITY, f64::NEG_INFINITY);
    for side in points.windows(2) {
        let [a, b] = side else { continue };
        for p in &points {
            let rate = other.rate(*p, *b - *a);
            (least, most) = (least.min(rate), most.max(rate));
        }
    }
    (reach, !(least > 0.0 || most < 0.0))
}

/// Where the gap turns twice between two steps, its rate has the same sign at both: of three steps in
/// a row, each a parameter with its rate, the two the rate dips to zero between, and a parameter
/// between them where it has the other sign (or is zero). `None` where it isn't seen to dip that far.
/// The dip is looked for at the turning point of the parabola through the three, then through the lowest
/// so far and the two beside it. Beside a line a cubic's rate is such a parabola. Beside a round, or on
/// a curve of a higher degree, it is only close to one, so two turns very near each other can be missed.
fn dip(
    at: &dyn Fn(usize, f64) -> Option<(Vec2, Vec2)>,
    i: usize,
    other: Partner,
    mut steps: [(f64, f64); 3],
) -> Option<[(f64, f64); 3]> {
    // The lower of the two steps the dip is between, and where it was last looked for.
    let mut first = None;
    let mut last = f64::NAN;
    for _ in 0..8 {
        let [a, b, c] = steps;
        let (ab, bc) = ((b.1 - a.1) / (b.0 - a.0), (c.1 - b.1) / (c.0 - b.0));
        let bend = (bc - ab) / (c.0 - a.0);
        // The parabola's lowest or highest point, and the two steps it lies between.
        let t = 0.5 * (a.0 + b.0 - ab / bend);
        let (lo, hi) = if t < b.0 { (a, b) } else { (b, c) };
        // (`t` is not a number where the three are the same)
        if t.is_nan() || t <= lo.0 || t >= hi.0 || lo.1 * hi.1 <= 0.0 {
            return None;
        }
        let sign = lo.1.signum();
        let near = *first.get_or_insert_with(|| (lo.1 * sign).min(hi.1 * sign));
        let lowest = sign * (a.1 + (t - a.0) * (ab + bend * (t - b.0)));
        if lowest > 0.9 * near || (t - last).abs() < 1e-9 {
            return None;
        }
        last = t;
        let (q, d) = at(i, t)?;
        let middle = (t, other.rate(q, d));
        if middle.1 * sign <= 0.0 {
            return Some([lo, middle, hi]);
        }
        // (`middle` lies between `a` and `b` or between `b` and `c`)
        let [p, q] = if t < b.0 { [middle, b] } else { [b, middle] };
        steps = if p.1 * sign <= q.1 * sign {
            [a, p, q]
        } else {
            [p, q, c]
        };
    }
    None
}

/// How near a free-form curve is to touching `other`: `at(i, t)` is the point and the derivative of its piece `i`
/// of `pieces` at `t` in 0..=1. The gap turns where its rate changes sign between two steps; there
/// (or dips past zero and back between them, [`dip`]) the turn is narrowed down on the curve itself, so
/// the gap is exact however sharply it changes beside a small circle, and up to an open curve's very ends (#39671). `bounds(i)` gives a distance
/// from piece `i`'s start that none of it is farther away than: moving by that much changes the gap by
/// no more, so a piece that can't come as near as a turn already found is not walked. Nor is one
/// `bounds(i)` says, beside that distance, the gap can't turn on ([`piece_bounds`]). `None`: no exact curve.
pub fn turning_gap(
    pieces: usize,
    at: &dyn Fn(usize, f64) -> Option<(Vec2, Vec2)>,
    bounds: &dyn Fn(usize) -> (f64, bool),
    other: Partner,
) -> Option<Touch> {
    let last = pieces.checked_sub(1)?;
    // Where the derivative vanishes (control points on one spot) the curve still has a direction,
    // that of the points beside it.
    let at = |i: usize, t: f64| {
        let (q, d) = at(i, t)?;
        let d = if d.len() > 1e-12 {
            d
        } else {
            at(i, if t < 0.5 { t + 1e-6 } else { t - 1e-6 })?.1
        };
        Some((q, d))
    };
    let (start, end) = (at(0, 0.0)?, at(last, 1.0)?);
    let closed = start.0.dist(end.0) < 1e-9;
    let turn = std::cell::Cell::new(None::<f64>);
    let take = |g: f64| {
        if turn.get().is_none_or(|b| g.abs() < b.abs()) {
            turn.set(Some(g));
        }
    };
    let turns = |x: f64, y: f64| (x <= 0.0 && y >= 0.0) || (x >= 0.0 && y <= 0.0);
    // The nearest any point of each piece can be, those that can be nearest first; and about how long
    // the curve is, over the middle of each piece.
    let mut length = 0.0;
    let mut nearest = Vec::with_capacity(pieces);
    for i in 0..pieces {
        let (q, middle) = (at(i, 0.0)?.0, at(i, 0.5)?.0);
        length += q.dist(middle) + middle.dist(at(i, 1.0)?.0);
        let (reach, can_turn) = bounds(i);
        nearest.push((other.gap(q).abs() - reach, i, can_turn));
    }
    nearest.sort_unstable_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    for (least, i, can_turn) in nearest {
        if turn.get().is_some_and(|b| least > b.abs()) {
            break;
        }
        let (q, d) = at(i, 0.0)?;
        let mut from = (0.0, other.rate(q, d));
        // Where the pieces meet at a corner, the gap turns at the corner itself.
        let before = if i > 0 {
            Some(i - 1)
        } else {
            closed.then_some(last)
        };
        if let Some(before) = before
            && let Some((q0, d0)) = at(before, 1.0)
            && turns(other.rate(q0, d0), from.1)
        {
            take(other.gap(q));
        }
        if !can_turn {
            continue;
        }
        let mut earlier = None;
        for k in 1..=TURN_STEPS {
            let t = k as f64 / TURN_STEPS as f64;
            let (q, d) = at(i, t)?;
            let to = (t, other.rate(q, d));
            if turns(from.1, to.1) {
                take(other.gap(turn_between(&|t| at(i, t), other, from, to)?));
            }
            if let Some(earlier) = earlier
                && let Some([lo, middle, hi]) = dip(&at, i, other, [earlier, from, to])
            {
                take(other.gap(turn_between(&|t| at(i, t), other, lo, middle)?));
                take(other.gap(turn_between(&|t| at(i, t), other, middle, hi)?));
            }
            earlier = Some(from);
            from = to;
        }
    }
    // An open curve's end is a touch only where the curve also runs along the other there.
    let ends = [start, end].map(|(q, d)| [other.gap(q), length * other.sine(q, d)]);
    let nearer = |a: &[f64; 2], b: &[f64; 2]| a[0].det_hypot(a[1]).total_cmp(&b[0].det_hypot(b[1]));
    Some(Touch {
        turn: turn.get(),
        end: ends.into_iter().min_by(nearer).filter(|_| !closed),
    })
}

/// The point where the gap's rate is zero between the parameters `lo` and `hi`, each with its
/// rate, of opposite signs: false position, the end that stays put given half its weight, never
/// outside the two.
fn turn_between(
    at: &dyn Fn(f64) -> Option<(Vec2, Vec2)>,
    other: Partner,
    mut lo: (f64, f64),
    mut hi: (f64, f64),
) -> Option<Vec2> {
    let mut t = if lo.1 == 0.0 { lo.0 } else { hi.0 };
    let mut side = 0;
    for _ in 0..60 {
        if lo.1 == 0.0 || hi.1 == 0.0 {
            break;
        }
        let next = (lo.0 + (hi.0 - lo.0) * lo.1 / (lo.1 - hi.1)).clamp(lo.0, hi.0);
        let moved = (next - t).abs();
        t = next;
        let (q, d) = at(t)?;
        let rate = other.rate(q, d);
        if rate == 0.0 || moved < 1e-13 {
            break;
        }
        if (rate > 0.0) == (lo.1 > 0.0) {
            lo = (t, rate);
            if side == 1 {
                hi.1 *= 0.5;
            }
            side = 1;
        } else {
            hi = (t, rate);
            if side == 2 {
                lo.1 *= 0.5;
            }
            side = 2;
        }
    }
    at(t).map(|(q, _)| q)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A circle on the normal of the parabola y = x² / 20 at x = 4, where the slope is 0.4: its centre
    /// as far off as its radius it touches, 0.2 nearer it is 0.2 too deep, however small it is.
    #[test]
    fn a_small_circle_is_measured_at_its_nearest_point() {
        let bowl = Seg2::Conic {
            a: Vec2::new(-10.0, 5.0),
            apex: Vec2::new(0.0, -5.0),
            b: Vec2::new(10.0, 5.0),
            w: 1.0,
        };
        let normal = Vec2::new(-0.4, 1.0).normalized().unwrap();
        for (off, gap) in [(1.0, 0.0), (0.8, -0.2)] {
            let other = Partner::Round(Vec2::new(4.0, 0.8) + normal * off, 1.0);
            let at = |_: usize, t: f64| Some((bowl.point_at(t), bowl.derivative(t)));
            let found = turning_gap(1, &at, &|_| piece_bounds(&bowl, other), other)
                .and_then(Touch::gap)
                .unwrap();
            assert!((found - gap).abs() < 1e-12, "{off}: {found}");
        }
    }

    /// A line of slope 3 through the end (10, 5) of that parabola, whose slope there is 1, passes at an
    /// angle and is no touch; of slope 1 it is.
    #[test]
    fn passing_through_an_end_at_an_angle_is_no_touch() {
        let bowl = Seg2::Conic {
            a: Vec2::new(-10.0, 5.0),
            apex: Vec2::new(0.0, -5.0),
            b: Vec2::new(10.0, 5.0),
            w: 1.0,
        };
        let end = Vec2::new(10.0, 5.0);
        for (slope, touches) in [(3.0, false), (1.0, true)] {
            let other = Partner::Line(end, end + Vec2::new(1.0, slope));
            let at = |_: usize, t: f64| Some((bowl.point_at(t), bowl.derivative(t)));
            let gap = turning_gap(1, &at, &|_| piece_bounds(&bowl, other), other)
                .and_then(Touch::gap)
                .unwrap();
            assert_eq!(gap.abs() < 1e-9, touches, "slope {slope}: {gap}");
        }
    }

    /// A curve whose gap to the line y = 0 turns at 0.501 and at 0.54, both between two steps, and that
    /// touches it at the second: that touch is found. So it is with the two turns in the first and in the last
    /// step, and beside a round so large that it is nearly that line. Moved off the line by less than
    /// it wiggles, it is that far from touching.
    #[test]
    fn two_turns_between_two_steps_are_both_found() {
        for (first, second) in [
            (0.501, 0.54),
            (0.003, 0.037),
            (0.963, 0.997),
            (0.51, 0.5101),
        ] {
            // The cubic with that rate, zero at `second`, by its control points.
            let rate = |t: f64| 10000.0 * (t - first) * (t - second);
            let from_start = |t: f64| {
                10000.0 * (t * t * t / 3.0 - (first + second) * t * t / 2.0 + first * second * t)
            };
            let (y0, y3) = (-from_start(second), from_start(1.0) - from_start(second));
            for off in [0.0, 1e-6] {
                let seg = Seg2::Cubic {
                    p0: Vec2::new(0.0, y0 + off),
                    p1: Vec2::new(100.0 / 3.0, y0 + rate(0.0) / 3.0 + off),
                    p2: Vec2::new(200.0 / 3.0, y3 - rate(1.0) / 3.0 + off),
                    p3: Vec2::new(100.0, y3 + off),
                };
                let at = |_: usize, t: f64| Some((seg.point_at(t), seg.derivative(t)));
                let line = Partner::Line(Vec2::new(0.0, 0.0), Vec2::new(1.0, 0.0));
                let round = Partner::Round(Vec2::new(100.0 * second, -1e7), 1e7);
                for other in [line, round] {
                    let found = turning_gap(1, &at, &|_| piece_bounds(&seg, other), other)
                        .and_then(Touch::gap)
                        .unwrap();
                    assert!(
                        (found - off).abs() < 1e-7,
                        "{first} {second} {off}: {found}"
                    );
                }
            }
        }
    }

    /// A round about as large as the curve's own bend, so that the gap turns at 0.270 and at 0.286,
    /// both between the same two steps, where its rate is no parabola. The round goes through the first
    /// of the two: it touches there.
    #[test]
    fn two_turns_between_two_steps_are_found_beside_a_round_of_the_curves_own_bend() {
        let seg = Seg2::Cubic {
            p0: Vec2::new(0.0, 0.0),
            p1: Vec2::new(10.0, 60.0),
            p2: Vec2::new(90.0, 40.0),
            p3: Vec2::new(70.0, -10.0),
        };
        let centre = Vec2::new(38.081, 0.884);
        let rate = |t: f64| (seg.point_at(t) - centre).dot(seg.derivative(t));
        let (mut lo, mut hi) = (0.26, 0.28);
        assert!(rate(lo) * rate(hi) < 0.0 && rate(hi) * rate(0.29) < 0.0);
        for _ in 0..60 {
            let middle = 0.5 * (lo + hi);
            if rate(middle) * rate(lo) > 0.0 {
                lo = middle;
            } else {
                hi = middle;
            }
        }
        let other = Partner::Round(centre, seg.point_at(lo).dist(centre));
        let at = |_: usize, t: f64| Some((seg.point_at(t), seg.derivative(t)));
        let found = turning_gap(1, &at, &|_| piece_bounds(&seg, other), other)
            .and_then(Touch::gap)
            .unwrap();
        assert!(found.abs() < 1e-9, "{found}");
    }
}
