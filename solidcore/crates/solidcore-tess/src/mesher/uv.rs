//! Parameters of points on a surface, on the evaluator's own surface form (so the parameters
//! the plan stores are the ones the evaluators use), and the tolerance-driven divisions of a
//! face's parameter box.

use std::cell::OnceCell;

use crate::vec::VecExt as _;
use solidcore::Vec3;
use solidcore::eval::plan::EvalSurface;
pub(crate) use solidcore::eval::plan::uv::{Domain, domain, unwrap};

use super::edges::{QUARTER_TURN, turn};
use super::poles::Face;
use super::size::Rules;
use solidcore::math::det;

/// Division of `range` along direction `d` so that between neighbouring lines the surface sags
/// at most the tolerance from its chord, the chord is at most `h` long and the normal turns
/// within the rules' facet angle, checked along iso-lines across `across`; at most `max_lines`
/// lines, ends included.
pub(crate) fn divide(s: &Face, d: usize, range: (f64, f64), across: (f64, f64), rules: &Rules, h: f64, max_lines: usize) -> Vec<f64> {
    #[cfg(test)]
    s.count_division(d);
    let (a0, a1) = range;
    if !(a1 > a0) {
        return vec![a0, a1];
    }
    // The whole range first: the limits split it, and no interval spans more than a quarter
    // turn of its iso-lines, so a closed iso-line is never taken for a flat one. Both ends
    // exactly: the end lines are the face's own parameter box, which the boundary nodes sit on.
    split(&[a0, a1], &Limits::new(s, d, across, rules, h), max_lines)
}

/// `lines` (increasing, ends included) with every interval that fails the same limits as
/// [`divide`] split until it passes: lines taken from a face's edge nodes meet the edges node for
/// node, but nothing else checks how far the surface turns between them inside the face.
pub(crate) fn refine(s: &Face, d: usize, lines: &[f64], across: (f64, f64), rules: &Rules, h: f64, max_lines: usize) -> Vec<f64> {
    split(lines, &Limits::new(s, d, across, rules, h), max_lines)
}

/// Breadth-first bisection of the intervals between `starts` until `limits` hold for each; from
/// two ends, at most one line more than `max_lines`. Neighbouring intervals share the [`Line`]
/// where they meet so every line's surface points are evaluated once, and reaching `max_lines`
/// refines every part of the range evenly rather than starving the tail.
fn split(starts: &[f64], limits: &Limits, max_lines: usize) -> Vec<f64> {
    if starts.len() < 2 {
        return starts.to_vec();
    }
    let limit = max_lines.max(2).saturating_add(1);
    let mut lines: Vec<Line> = starts.iter().map(|&x| Line::at(x)).collect();
    let mut queue: std::collections::VecDeque<(usize, usize, u32)> =
        (0..lines.len().saturating_sub(1)).map(|i| (i, i + 1, 0u32)).collect();
    while let Some((ia, ib, depth)) = queue.pop_front() {
        let Some((a, b)) = lines.get(ia).zip(lines.get(ib)) else { continue };
        if depth >= 20 || lines.len() >= limit || limits.hold(a, b) {
            continue;
        }
        let m = 0.5 * (a.x + b.x);
        let im = lines.len();
        lines.push(Line::at(m));
        queue.push_back((ia, im, depth + 1));
        queue.push_back((im, ib, depth + 1));
    }
    let mut out: Vec<f64> = lines.into_iter().map(|l| l.x).collect();
    out.sort_by(f64::total_cmp);
    out
}

/// Whether the surface between the parameter points `a` and `b` is within the tolerance (at
/// their middle), the side length `h` and the facet angle: no point is needed between them.
pub(crate) fn fine_between(s: &EvalSurface, rules: &Rules, h: f64, a: [f64; 2], b: [f64; 2]) -> bool {
    let at = |q: [f64; 2]| s.derivs(q[0], q[1]).map(crate::vec::k3);
    let (Some((pa, sua, sva)), Some((pb, sub, svb))) = (at(a), at(b)) else { return true };
    if pa.dist(pb) > h * (1.0 + 1e-9) {
        return false;
    }
    let mid = [0.5 * (a[0] + b[0]), 0.5 * (a[1] + b[1])];
    let sag = at(mid).map_or(0.0, |(m, _, _)| m.dist((pa + pb) * 0.5));
    let rules = &rules.along(pa, pb);
    if sag > rules.tol {
        return false;
    }
    let Some(t) = rules.turn else { return true };
    // At a pole the normal is undefined: take it from just inside the segment.
    let normal = |q: [f64; 2], toward: [f64; 2], su: Vec3, sv: Vec3| {
        su.cross(sv).normalized().or_else(|| {
            at([q[0] + 1e-4 * (toward[0] - q[0]), q[1] + 1e-4 * (toward[1] - q[1])])
                .and_then(|(_, su, sv)| su.cross(sv).normalized())
        })
    };
    match (normal(a, b, sua, sva), normal(b, a, sub, svb)) {
        (Some(na), Some(nb)) => !t.exceeds(det::acos(na.dot(nb).clamp(-1.0, 1.0)), sag),
        _ => true,
    }
}

/// An iso-line's extent below which it is a point, as a fraction of the chord tolerance (which
/// is never finer than a millionth of the body, so this is far above rounding).
const POINT: f64 = 1e-6;

/// How many points of each line the limits are checked at, its ends included.
const ACROSS: usize = 5;

/// A line of the division at parameter `x`, with the surface's point and derivatives at its
/// points across, each evaluated when it is first read: both intervals that meet at the line
/// read them.
struct Line {
    x: f64,
    at: [OnceCell<Option<(Vec3, Vec3, Vec3)>>; ACROSS],
}

impl Line {
    fn at(x: f64) -> Line {
        Line { x, at: [const { OnceCell::new() }; ACROSS] }
    }
}

/// What every interval between two lines of direction `d` is held to: the tolerance, the side
/// length `h`, the facet angle and a quarter turn, checked at the positions `ys` across.
struct Limits<'a> {
    s: &'a Face,
    d: usize,
    rules: &'a Rules,
    h: f64,
    ys: [f64; ACROSS],
}

impl<'a> Limits<'a> {
    fn new(s: &'a Face, d: usize, across: (f64, f64), rules: &'a Rules, h: f64) -> Limits<'a> {
        let ys = std::array::from_fn(|k| across.0 + (across.1 - across.0) * k as f64 / (ACROSS - 1) as f64);
        Limits { s, d, rules, h, ys }
    }

    /// The rules for what lies between the lines `from` and `to`. A line runs the whole way across
    /// the face: in a plan finer in a box, one is put in for the box only where the box takes in most
    /// of its length. Elsewhere it would divide the rest of the face for nothing, and
    /// [`super::sag::refine`] divides the triangles that reach into the box.
    fn rules_between(&self, from: &Line, to: &Line) -> Rules {
        if self.rules.focus.is_none() {
            return *self.rules;
        }
        let point = |line: &Line, k: usize, y: f64| (*line.at.get(k)?.get_or_init(|| self.derivs(line.x, y))).map(|d| d.0);
        let in_box = |(k, &y): (usize, &f64)| point(from, k, y).zip(point(to, k, y)).is_some_and(|(a, b)| self.rules.along(a, b).focus.is_some());
        if 2 * self.ys.iter().enumerate().filter(|at| in_box(*at)).count() > ACROSS { *self.rules } else { self.rules.outside() }
    }

    /// The surface's point and derivatives at `x` along the division's direction and `y` across.
    fn derivs(&self, x: f64, y: f64) -> Option<(Vec3, Vec3, Vec3)> {
        let (u, v) = if self.d == 0 { (x, y) } else { (y, x) };
        self.s.derivs(u, v).map(crate::vec::k3)
    }

    /// Whether the surface between the iso-lines `from` and `to` is within the tolerance, the side
    /// length `h` and the facet angle, and spans at most a quarter turn of each iso-line (as an
    /// edge segment does, see [`QUARTER_TURN`]): a turn read from the points, since a spline's
    /// parameter is no angle.
    fn hold(&self, from: &Line, to: &Line) -> bool {
        let (a, b) = (from.x, to.x);
        let rules = self.rules_between(from, to);
        self.ys.iter().zip(from.at.iter().zip(&to.at)).all(|(&y, (at_a, at_b))| {
            let on = |known: &OnceCell<_>, x: f64| *known.get_or_init(|| self.derivs(x, y).map(crate::vec::k3));
            let (Some((pa, sua, sva)), Some((pb, sub, svb))) = (on(at_a, a), on(at_b, b)) else { return true };
            if pa.dist(pb) > self.h * (1.0 + 1e-9) {
                return false;
            }
            let rules = rules.along(pa, pb);
            let tol = rules.tol;
            // At the middle, then the quarters; the first point off the chord settles it.
            let at = |x: f64| self.derivs(x, y).map(crate::vec::k3).map(|(p, _, _)| p);
            let pm = at(a + (b - a) * 0.5);
            let quarters = [0.25, 0.75].into_iter().map(|f| at(a + (b - a) * f));
            let mut sag = 0.0f64;
            for q in std::iter::once(pm).chain(quarters).flatten() {
                sag = sag.max(q.dist_to_segment(pa, pb));
                if sag > tol {
                    return false;
                }
            }
            // The two half chords of an arc turning θ differ by θ/2; a closed iso-line's by π.
            // An iso-line within a millionth of the tolerance of one point (a pole) turns no
            // amount: its directions are rounding.
            if let Some(pm) = pm
                && pa.dist(pm).max(pm.dist(pb)) > POINT * tol
                && 2.0 * turn(pm - pa, pb - pm) > QUARTER_TURN
            {
                return false;
            }
            let Some(t) = rules.turn else { return true };
            // At a pole the normal is undefined: take it from just inside the segment.
            let normal = |x: f64| self.derivs(x, y).map(crate::vec::k3).and_then(|(_, su, sv)| su.cross(sv).normalized());
            let na = sua.cross(sva).normalized().or_else(|| normal(a + 1e-4 * (b - a)));
            let nb = sub.cross(svb).normalized().or_else(|| normal(b - 1e-4 * (b - a)));
            match (na, nb) {
                (Some(na), Some(nb)) => !t.exceeds(det::acos(na.dot(nb).clamp(-1.0, 1.0)), sag),
                _ => true,
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use solidcore::eval::plan::EvalCurve;

    fn cylinder() -> Face {
        let s = EvalSurface::Revolved {
            profile: EvalCurve { degree: 1, knots: vec![0.0, 0.0, 1.0, 1.0], ctrl: vec![[3.0, 0.0, 0.0, 1.0], [3.0, 0.0, 4.0, 1.0]] },
            origin: (Vec3::ZERO).into(),
            axis: (Vec3::Z).into(),
            transform: [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]],
            swap: false,
        };
        Face::new(s, 0.0)
    }

    #[test]
    fn divides_the_turn_but_not_the_straight_direction() {
        let s = cylinder();
        let turn =
            divide(&s, 1, (0.0, std::f64::consts::TAU), (0.0, 1.0), &Rules { tol: 0.01, max_len: f64::INFINITY, turn: None, focus: None }, f64::INFINITY, 10_000);
        let along =
            divide(&s, 0, (0.0, 1.0), (0.0, std::f64::consts::TAU), &Rules { tol: 0.01, max_len: f64::INFINITY, turn: None, focus: None }, f64::INFINITY, 10_000);
        assert_eq!(along, vec![0.0, 1.0]);
        // Chord sag r(1 − cos(θ/2)) ≤ 0.01 with r = 3 needs θ ≤ 0.163: at least 39 segments.
        assert!(turn.len() >= 40 && turn.len() < 80, "{}", turn.len());
        // With a longest side the straight direction is divided too: 4 mm in sides ≤ 0.5.
        let along = divide(&s, 0, (0.0, 1.0), (0.0, std::f64::consts::TAU), &Rules { tol: 0.01, max_len: f64::INFINITY, turn: None, focus: None }, 0.5, 10_000);
        assert_eq!(along.len(), 9);
    }

    /// A quarter of a cylinder as a rational quadratic spline (as SMLib holds a bend), its range a
    /// rounding over π/2 as a boundary's pcurves give it: the quarter turn is read from the
    /// surface, not the parameter, so at a tolerance above its sag it is one interval; and a whole
    /// turn is still divided into quarters however coarse the tolerance.
    #[test]
    fn a_quarter_turn_is_read_from_the_surface_not_the_parameter() {
        let w = std::f64::consts::FRAC_1_SQRT_2;
        let q = std::f64::consts::FRAC_PI_2;
        let s = EvalSurface::nurbs(
            [1, 2],
            [vec![0.0, 0.0, 40.0, 40.0], vec![0.0, 0.0, 0.0, q, q, q]],
            [2, 3],
            vec![[1.0, 0.0, 0.0, 1.0], [1.0, 0.0, 40.0, 1.0], [w, w, 0.0, w], [w, w, 40.0 * w, w], [0.0, 1.0, 0.0, 1.0], [0.0, 1.0, 40.0, 1.0]],
        );
        let s = Face::new(s, 0.0);
        let coarse = Rules { tol: 3.0, max_len: f64::INFINITY, turn: None, focus: None };
        assert_eq!(divide(&s, 1, (-6.7e-13, q), (0.0, 40.0), &coarse, f64::INFINITY, 10_000), vec![-6.7e-13, q]);
        let whole = divide(&cylinder(), 1, (0.0, std::f64::consts::TAU), (0.0, 1.0), &Rules { tol: 100.0, ..coarse }, f64::INFINITY, 10_000);
        assert_eq!(whole.len(), 5, "{whole:?}");
    }

    /// The first and last lines are the range's ends to the last bit: the boundary nodes sit on
    /// them, and a line a rounding inside would be taken for an interior one (a drill point's
    /// cone, where a0 + (a1 − a0) is not a1).
    #[test]
    fn divides_with_the_ends_exactly() {
        let (a0, a1) = (-1.010485317689877, 1.083909784703316);
        let lines = divide(&cylinder(), 1, (a0, a1), (0.0, 1.0), &Rules { tol: 0.01, max_len: f64::INFINITY, turn: None, focus: None }, f64::INFINITY, 10_000);
        assert_eq!(lines.first().copied(), Some(a0));
        assert_eq!(lines.last().copied(), Some(a1));
    }

    /// A line's points are evaluated once, for the interval that ends at it and the one that
    /// starts there: a radius 3 mm turn divided at 0.01 mm, the count of evaluations. An interval
    /// that fails is settled by the first point off its chord.
    #[test]
    fn a_lines_points_are_evaluated_once() {
        let rules = Rules { tol: 0.01, max_len: f64::INFINITY, turn: None, focus: None };
        let (turn, axis) = ((0.0, std::f64::consts::TAU), (0.0, 1.0));
        let s = cylinder();
        let lines = divide(&s, 1, turn, axis, &rules, f64::INFINITY, 10_000);
        let (intervals, asked) = (lines.len() - 1, s.evaluated());
        // Each line's five points, the three between them in every interval kept, and in every
        // interval split (one fewer) at most three more.
        let kept = ACROSS * lines.len() + 3 * ACROSS * intervals;
        assert!((kept..=kept + 3 * (intervals - 1)).contains(&asked), "{asked} evaluations for {} lines", lines.len());

        // The same lines checked again: nothing to split.
        let s = cylinder();
        assert_eq!(refine(&s, 1, &lines, axis, &rules, f64::INFINITY, 10_000), lines);
        assert_eq!(s.evaluated(), kept, "{} lines", lines.len());
    }

    /// #35050: when a division reaches `max_lines`, breadth-first bisection distributes its lines
    /// across the whole parameter range instead of spending all of them on the start.
    #[test]
    fn capped_division_distributes_lines_across_the_whole_range() {
        let s = cylinder();
        let span = 40.3 * std::f64::consts::TAU;
        let rules = Rules { tol: 1e-4, max_len: f64::INFINITY, turn: None, focus: None };
        let lines = divide(&s, 1, (0.0, span), (0.0, 1.0), &rules, f64::INFINITY, 128);
        assert_eq!(lines.len(), 129);
        assert!(lines.windows(2).all(|w| w[0] < w[1]));
        let mut quarters = [0usize; 4];
        for &x in &lines {
            let q = (((x / span) * 4.0) as usize).min(3);
            quarters[q] += 1;
        }
        for (i, &count) in quarters.iter().enumerate() {
            assert!(count >= 24, "quarter {i} starved: {quarters:?}");
        }
    }
}
