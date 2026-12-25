//! Where a free-form curve comes nearest to touching a line or a circle, on the curve's exact pieces:
//! what a sketch solver brings to zero for a tangent whose touch it has to find.

use cad_values::{Seg2, Vec2};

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
}

/// How far from its start a piece of a free-form curve can go: it stays among its control points.
pub fn piece_reach(seg: &Seg2) -> f64 {
    let far = |from: Vec2, to: &[Vec2]| to.iter().map(|p| p.dist(from)).fold(0.0, f64::max);
    match seg {
        Seg2::Line { a, b } => a.dist(*b),
        Seg2::Cubic { p0, p1, p2, p3 } => far(*p0, &[*p1, *p2, *p3]),
        Seg2::Conic { a, apex, b, w } if *w >= 0.0 => far(*a, &[*apex, *b]),
        Seg2::Bezier { n, p } => far(p[0], p.get(..=usize::from(*n)).unwrap_or(p)),
        Seg2::Arc { .. } | Seg2::Conic { .. } => f64::INFINITY,
    }
}

/// How near a free-form curve is to touching `other`: `at(i, t)` is the point and the derivative of its piece `i`
/// of `pieces` at `t` in 0..=1. The gap turns where its rate changes sign between two steps; there
/// the turn is narrowed down on the curve itself, so the gap is exact however sharply it changes
/// beside a small circle, and up to an open curve's very ends (#39671). `reach(i)` is a distance
/// from piece `i`'s start that none of it is farther away than: moving by that much changes the gap by
/// no more, so a piece that can't come as near as a turn already found is not walked. `None`: no
/// exact curve.
pub fn turning_gap(
    pieces: usize,
    at: &dyn Fn(usize, f64) -> Option<(Vec2, Vec2)>,
    reach: &dyn Fn(usize) -> f64,
    other: Partner,
) -> Option<f64> {
    let last = pieces.checked_sub(1)?;
    let (start, end) = (at(0, 0.0)?.0, at(last, 1.0)?.0);
    let closed = start.dist(end) < 1e-9;
    let best = std::cell::Cell::new(None::<f64>);
    let take = |g: f64| {
        if best.get().is_none_or(|b| g.abs() < b.abs()) {
            best.set(Some(g));
        }
    };
    let turns = |x: f64, y: f64| (x <= 0.0 && y >= 0.0) || (x >= 0.0 && y <= 0.0);
    // An open curve's ends count too.
    if !closed {
        take(other.gap(start));
        take(other.gap(end));
    }
    // The nearest any point of each piece can be, those that can be nearest first.
    let mut nearest = (0..pieces)
        .map(|i| Some((other.gap(at(i, 0.0)?.0).abs() - reach(i), i)))
        .collect::<Option<Vec<_>>>()?;
    nearest.sort_unstable_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    for (least, i) in nearest {
        if best.get().is_some_and(|b| least > b.abs()) {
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
        for k in 1..=TURN_STEPS {
            let t = k as f64 / TURN_STEPS as f64;
            let (q, d) = at(i, t)?;
            let to = (t, other.rate(q, d));
            if turns(from.1, to.1) {
                take(other.gap(turn_between(&|t| at(i, t), other, from, to)?));
            }
            from = to;
        }
    }
    best.get()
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
            let found = turning_gap(1, &at, &|_| piece_reach(&bowl), other).unwrap();
            assert!((found - gap).abs() < 1e-12, "{off}: {found}");
        }
    }
}
