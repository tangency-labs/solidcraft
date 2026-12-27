//! A closed spline patch with its seam moved off a face that lies across it.
//!
//! A patch whose two boundaries along a direction meet (a tube or a ring written as a clamped
//! B-spline, its first and last control lines the same) has a seam there, where its parameter
//! starts and ends. A face on it that lies across that seam, without a seam edge, has no one set
//! of pcurves on the patch: its loop would jump from one end of the range to the other. The patch
//! is made to start elsewhere instead, inside the widest gap the face's boundary leaves round it:
//! that parameter's knot raised to the degree (which leaves the surface as it is), the patch split
//! there, and its two pieces joined the other way round at the old seam. It is the same surface,
//! one period further on past the new start, so the face lies on it once.

use crate::kernel::SurfaceEval;
use solidcore::sort::SliceSort as _;
use solidcore_record::brep::{Curve as BCurve, Surface as BSurface};

use super::extend::{self, Lines};

/// `surface` with its seam along `d` (0 for u, 1 for v) moved to `at`, inside its knot range;
/// `None` where the surface is no spline, does not close along `d` as the evaluator takes it (each
/// control line's two ends the same point and weight to rounding: a patch whose ends meet within
/// the tolerance has had them made one when its face was added, `topology::closed_within`), has
/// knots that are not clamped, or `at` is not inside its range. The result is the same surface:
/// nothing is moved but two ends a rounding apart, which become their mean.
pub(crate) fn reseamed(surface: &BSurface, d: usize, at: f64) -> Option<BSurface> {
    let (rational, u_knots, v_knots, grid) = extend::grid(surface)?;
    // Closed as the periods the face's trims are lifted by say it is: a file writes the two ends
    // of a ring as separate points, which come out of its own arithmetic a rounding apart.
    let closed = SurfaceEval::new(surface).ok()?.domain().period.get(d).copied().flatten().is_some();
    if !closed {
        return None;
    }
    match d {
        // Along u the lines are the grid's columns (one per v index); along v its rows.
        0 => {
            let mut columns = extend::transpose(&grid)?;
            join_ends(&mut columns);
            let u = reseam_direction(u_knots, &mut columns, at)?;
            extend::from_grid(rational, u, v_knots.clone(), extend::transpose(&columns)?)
        }
        1 => {
            let mut rows = grid;
            join_ends(&mut rows);
            let v = reseam_direction(v_knots, &mut rows, at)?;
            extend::from_grid(rational, u_knots.clone(), v, rows)
        }
        _ => None,
    }
}

/// The line `surface`, a spline clamped where its range along `d` starts, starts along: its first
/// control line, on the knots across. `None` for another surface.
pub(crate) fn first_line(surface: &BSurface, d: usize) -> Option<BCurve> {
    let (rational, u_knots, v_knots, grid) = extend::grid(surface)?;
    let (over, knots, line, count) = if d == 0 {
        (u_knots, v_knots, grid.first()?.clone(), grid.len())
    } else {
        (v_knots, u_knots, grid.iter().map(|r| r.first().copied()).collect::<Option<Vec<_>>>()?, grid.first()?.len())
    };
    let p = over.len().checked_sub(count)?.checked_sub(1)?;
    if over.get(..=p)?.iter().any(|k| Some(k) != over.first()) || !line.iter().all(|h| h[3] > 0.0) {
        return None;
    }
    let knots = knots.clone();
    Some(if rational {
        BCurve::RationalSpline { knots, homogeneous: line }
    } else {
        BCurve::Spline { knots, points: line.iter().map(|h| [h[0], h[1], h[2]]).collect() }
    })
}

/// A spline curve run the other way, at the negated parameter; `None` for another curve.
pub(crate) fn reversed(curve: &BCurve) -> Option<BCurve> {
    let back = |knots: &[f64]| knots.iter().rev().map(|k| -k).collect();
    Some(match curve {
        BCurve::Spline { knots, points } => BCurve::Spline { knots: back(knots), points: points.iter().rev().copied().collect() },
        BCurve::RationalSpline { knots, homogeneous } => {
            BCurve::RationalSpline { knots: back(knots), homogeneous: homogeneous.iter().rev().copied().collect() }
        }
        _ => return None,
    })
}

/// Each closed line's two ends made one, their mean (themselves where they are the same).
fn join_ends(lines: &mut Lines) {
    for line in lines {
        let (Some(&a), Some(&b)) = (line.first(), line.last()) else { continue };
        let joint = std::array::from_fn(|i| match (a.get(i), b.get(i)) {
            (Some(x), Some(y)) if x != y => 0.5 * (x + y),
            (Some(x), _) => *x,
            (None, _) => 0.0,
        });
        if let Some(x) = line.first_mut() {
            *x = joint;
        }
        if let Some(x) = line.last_mut() {
            *x = joint;
        }
    }
}

/// The middle of the widest gap that `spans` (intervals along a closed direction over `[a, b]`,
/// each taken round its period: a pcurve's control hull there, which encloses it) leave, inside
/// the range; `None` where there are none, where they cover a whole period, or where that middle
/// is the range's own end (the seam already lies in the gap). The gap is proved: no point of a
/// curve enclosed by a span lies in it.
pub(crate) fn gap_middle_of(spans: &[[f64; 2]], [a, b]: [f64; 2]) -> Option<f64> {
    let period = b - a;
    if !(period > 0.0 && period.is_finite()) {
        return None;
    }
    let mut on: Vec<[f64; 2]> = Vec::new();
    for &[lo, hi] in spans {
        if !(lo.is_finite() && hi.is_finite()) {
            continue;
        }
        let width = (hi - lo).max(0.0);
        if width >= period {
            return None;
        }
        let s = a + (lo.min(hi) - a).rem_euclid(period);
        let e = s + width;
        if e <= b {
            on.push([s, e]);
        } else {
            on.push([s, b]);
            on.push([a, e - period]);
        }
    }
    on.sort_by_erased(|x, y| x[0].total_cmp(&y[0]));
    // The covered parts, merged where they meet or overlap.
    let mut merged: Vec<[f64; 2]> = Vec::new();
    for x in on {
        match merged.last_mut() {
            Some(m) if x[0] <= m[1] => m[1] = m[1].max(x[1]),
            _ => merged.push(x),
        }
    }
    let (first, last) = (merged.first()?[0], merged.last()?[1]);
    // The gap across the range's ends first, then each between neighbours.
    let mut best = (first + period - last, last);
    for w in merged.windows(2) {
        match w {
            [x, y] if y[0] - x[1] > best.0 => best = (y[0] - x[1], x[1]),
            _ => {}
        }
    }
    if !(best.0 > 0.0) {
        return None;
    }
    let middle = a + (best.1 + 0.5 * best.0 - a).rem_euclid(period);
    let margin = 1e-6 * period;
    (middle > a + margin && middle < b - margin).then_some(middle)
}

/// Clamped `knots` and closed `lines` started at `at`: the new knots, the lines rewritten.
/// `items` without the one at `index` (all of them when `index` is past the end).
fn without_index<T: Copy>(items: &[T], index: usize) -> Vec<T> {
    items.iter().enumerate().filter(|(i, _)| *i != index).map(|(_, t)| *t).collect()
}

fn reseam_direction(knots: &[f64], lines: &mut Lines, at: f64) -> Option<Vec<f64>> {
    let n = lines.first()?.len();
    let p = knots.len().checked_sub(n)?.checked_sub(1)?;
    if p == 0 {
        return None;
    }
    let (a, b) = (*knots.get(p)?, *knots.get(n)?);
    // A start within rounding of an interior knot is that knot (the middle of a gap placed
    // symmetrically about one comes out a rounding off it): raised beside it, the two leave a
    // span with no width to speak of, which reads as one knot repeated past the degree + 1.
    let at = knots
        .iter()
        .copied()
        .filter(|&k| a < k && k < b && (k - at).abs() <= 1e-9 * (b - a))
        .min_by(|x, y| (x - at).abs().total_cmp(&(y - at).abs()))
        .unwrap_or(at);
    if !(a < at && at < b) {
        return None;
    }
    if knots.get(..=p)?.iter().any(|t| *t != a) || knots.get(n..)?.iter().any(|t| *t != b) {
        return None;
    }
    // Closed exactly: each line's two ends, which become one interior control point, are one.
    if !lines.iter().all(|l| l.first() == l.last()) {
        return None;
    }
    // `at` raised to the degree (Boehm's insertion, one at a time).
    let mut knots = knots.to_vec();
    let mut given = knots.iter().filter(|t| **t == at).count();
    if given == p + 1 {
        // A full interior run splits the patch. If its two endpoint control lines agree
        // exactly (including weights), one knot and the duplicate point on every line
        // are redundant: removing them joins the same two polynomial pieces at degree p.
        let s = knots.iter().position(|t| *t == at)?;
        let left = s.checked_sub(1)?;
        if !lines.iter().all(|line| matches!((line.get(left), line.get(s)), (Some(a), Some(b)) if a == b)) {
            return None;
        }
        knots = without_index(&knots, s);
        for line in lines.iter_mut() {
            *line = without_index(line, s);
        }
        given -= 1;
    } else if given > p {
        return None;
    }
    for _ in given..p {
        let k = knots.iter().rposition(|t| *t <= at)?;
        let r = knots.iter().filter(|t| **t == at).count();
        for line in lines.iter_mut() {
            *line = extend::inserted(&knots, line, p, k, r, at)?;
        }
        knots = knots.iter().take(k + 1).chain(std::iter::once(&at)).chain(knots.iter().skip(k + 1)).copied().collect();
    }
    // The control point the surface passes through at `at` (its knot `p` times from `s` on).
    let s = knots.iter().position(|t| *t == at)?;
    let m = s.checked_sub(1)?;
    let count = knots.len();
    let period = b - a;
    let inner_left = knots.get(p + 1..s)?;
    let inner_right = knots.get(s + p..count.checked_sub(p + 1)?)?;
    let new_knots: Vec<f64> = std::iter::repeat_n(at, p + 1)
        .chain(inner_right.iter().copied())
        .chain(std::iter::repeat_n(b, p))
        .chain(inner_left.iter().map(|t| t + period))
        .chain(std::iter::repeat_n(at + period, p + 1))
        .collect();
    // Period translation can round a distinct inner knot onto the end clamp. Never
    // publish that collapsed span as an over-multiple knot (nor any other invalid run).
    if new_knots.iter().zip(new_knots.iter().skip(p + 1)).any(|(lo, hi)| lo == hi) {
        return None;
    }
    for line in lines.iter_mut() {
        // The old seam, one point of the line now: its two ends are the same point.
        let joint = *line.first()?;
        let mut out: Vec<[f64; 4]> = line.get(m..)?.to_vec();
        if let Some(x) = out.last_mut() {
            *x = joint;
        }
        out.extend_from_slice(line.get(1..=m)?);
        *line = out;
    }
    (new_knots.len() == lines.first()?.len() + p + 1).then_some(new_knots)
}

#[cfg(test)]
mod tests {
    use super::*;

    // De Boor evaluation of a homogeneous quadratic line, independent of reseaming.
    fn point(knots: &[f64], line: &[[f64; 4]], t: f64) -> [f64; 4] {
        let k = knots.iter().rposition(|&u| u <= t).unwrap().min(line.len() - 1);
        let mut work = [line[k - 2], line[k - 1], line[k]];
        for r in 1..=2 {
            for j in (r..=2).rev() {
                let i = k - 2 + j;
                let alpha = (t - knots[i]) / (knots[i + 3 - r] - knots[i]);
                let prev = work[j - 1];
                for (w, p) in work[j].iter_mut().zip(prev) {
                    *w = (1.0 - alpha) * p + alpha * *w;
                }
            }
        }
        work[2]
    }

    #[test]
    fn reseam_at_full_interior_multiplicity_preserves_patch() {
        let pi = std::f64::consts::PI;
        let knots = [0.0, 0.0, 0.0, pi, pi, pi, 2.0 * pi, 2.0 * pi, 2.0 * pi];
        let lines: Lines = [0.0, 0.5]
            .into_iter()
            .map(|z| {
                [[0.0, 0.0, z, 1.0], [1.0, 1.0, z, 1.0], [2.0, 0.0, z, 1.0], [2.0, 0.0, z, 1.0], [1.0, -1.0, z, 1.0], [0.0, 0.0, z, 1.0]].to_vec()
            })
            .collect();
        for at in [pi, f64::from_bits(pi.to_bits() + 1)] {
            let mut moved = lines.clone();
            let result = reseam_direction(&knots, &mut moved, at).expect("continuous full-multiplicity seam");
            assert_eq!(result[0], pi);
            assert!(result.windows(4).all(|w| w[0] != w[3]));
            for (old, new) in lines.iter().zip(&moved) {
                for t in [0.0, 0.25 * pi, 0.75 * pi, pi, 1.25 * pi, 1.75 * pi] {
                    let shifted = if t < pi { t + 2.0 * pi } else { t };
                    for (a, b) in point(&knots, old, t).into_iter().zip(point(&result, new, shifted)) {
                        assert!((a - b).abs() < 32.0 * f64::EPSILON, "{a} vs {b}");
                    }
                }
            }
        }
        let mut broken = lines;
        broken[1][3][0] += 0.25;
        assert!(reseam_direction(&knots, &mut broken, pi).is_none());
    }
}
