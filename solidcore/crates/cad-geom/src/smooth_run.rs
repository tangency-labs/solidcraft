//! Smooth curves through the points of a drawing's run of short lines ([`smooth_run`]): a line
//! where the run is straight, cubics where it bends, a corner where it turns sharply. A drawing
//! made from a mesh holds each curved edge as many chords; an illustrator wants the curve back,
//! with few points to pull.
//!
//! Each stretch between two corners is one cubic where one fits within the tolerance: its ends are
//! the stretch's, its end directions those of the parabola through the first and the last three
//! points, and the two arm lengths the least squares fit at the points' parameters, which start as
//! their share of the length and are moved to each point's nearest one a few times. Where one
//! cubic is not enough the stretch is cut into the longest pieces that fit, two neighbours
//! keeping one direction where they meet, so the curve stays smooth. The fit is measured at the
//! points, not proved.

use cad_values::{Seg2, Vec2};

use crate::vec_geom::Vec2Geom;

/// A turn of more than this, radians, is a corner whatever lies beside it.
const SHARP: f64 = 0.9;
/// A turn of more than this is a corner where the turns beside it are far smaller.
const KINK: f64 = 0.2;
/// How many times larger than both turns beside it a kink is.
const KINK_RATIO: f64 = 3.0;
/// How often the points' parameters are moved to their nearest ones before a fit is given up.
const PASSES: usize = 5;

/// The run through `points` in order as lines and cubics, end to end: each point lies within
/// about `tolerance` of them, a point nearer than that to the one before it left out. `closed`
/// joins the last point to the first (which need not be repeated). Empty for fewer than two
/// different points, for a point that is not finite and for a tolerance that is not positive.
#[must_use]
pub fn smooth_run(points: &[Vec2], closed: bool, tolerance: f64) -> Vec<Seg2> {
    let usable = tolerance.is_finite() && tolerance > 0.0 && points.iter().all(|p| p.is_finite());
    let mut run = if usable {
        thinned(points, closed, tolerance)
    } else {
        Vec::new()
    };
    if run.len() < 2 {
        return Vec::new();
    }
    // Two points there and back are no loop.
    let closed = closed && run.len() > 2;
    let mut seam = None;
    if closed {
        let turns = turns(&run, true);
        match (0..run.len()).find(|&i| corner(&turns, i, true)) {
            Some(first) => run.rotate_left(first),
            // Smooth all round: it starts and ends in one direction.
            None => {
                if let (Some(last), Some(a), Some(b)) = (run.last(), run.first(), run.get(1)) {
                    seam = through(*last, *a, *b);
                }
            }
        }
        run.extend(run.first().copied());
    }
    let turns = turns(&run, false);
    let mut out = Vec::new();
    let mut from = 0;
    for to in 1..run.len() {
        let end = to + 1 == run.len();
        if (end || corner(&turns, to, false))
            && let Some(stretch) = run.get(from..=to)
        {
            smooth_stretch(
                stretch,
                seam.filter(|_| from == 0),
                seam.filter(|_| end),
                tolerance,
                &mut out,
            );
            from = to;
        }
    }
    out
}

/// The points without those nearer than `reach` to the one kept before them, the last point kept.
fn thinned(points: &[Vec2], closed: bool, reach: f64) -> Vec<Vec2> {
    let mut run: Vec<Vec2> = Vec::with_capacity(points.len());
    for p in points {
        if run.last().is_none_or(|q| q.dist(*p) >= reach) {
            run.push(*p);
        }
    }
    let Some((first, last)) = points.first().zip(points.last()) else {
        return run;
    };
    if closed {
        while run.len() > 1 && run.last().is_some_and(|p| p.dist(*first) < reach) {
            run.pop();
        }
    } else if run.last() != Some(last) {
        if run.len() > 1 {
            run.pop();
        }
        if run.last() != Some(last) {
            run.push(*last);
        }
    }
    run
}

/// How far the run turns at each point, radians, without its sign; 0 at an open run's ends.
fn turns(run: &[Vec2], closed: bool) -> Vec<f64> {
    let at = |i: usize| run.get(i % run.len().max(1)).copied();
    (0..run.len())
        .map(|i| {
            if !closed && (i == 0 || i + 1 == run.len()) {
                return 0.0;
            }
            match (at(i + run.len() - 1), at(i), at(i + 1)) {
                (Some(a), Some(b), Some(c)) => (b - a).angle_between(c - b).abs(),
                _ => 0.0,
            }
        })
        .collect()
}

/// Whether the run has a corner at point `i`.
fn corner(turns: &[f64], i: usize, closed: bool) -> bool {
    let n = turns.len();
    let at = |i: usize| turns.get(i).copied().unwrap_or(0.0);
    let (before, after) = if closed && n > 0 {
        (at((i + n - 1) % n), at((i + 1) % n))
    } else {
        (i.checked_sub(1).map_or(0.0, at), at(i + 1))
    };
    at(i) > SHARP || (at(i) > KINK && at(i) > KINK_RATIO * before.max(after))
}

/// The direction at `b` of the parabola through `a`, `b` and `c` at their distances.
fn through(a: Vec2, b: Vec2, c: Vec2) -> Option<Vec2> {
    let (h, k) = (a.dist(b), b.dist(c));
    ((b - a) * (k / h) + (c - b) * (h / k)).normalized()
}

/// The direction at `a` of the parabola through `a`, `b` and `c` at their distances.
fn leaving(a: Vec2, b: Vec2, c: Vec2) -> Option<Vec2> {
    let (h, k) = (a.dist(b), b.dist(c));
    let (first, second) = ((b - a) / h, (c - b) / k);
    (first + (first - second) * (h / (h + k))).normalized()
}

/// A stretch with no corner inside, leaving along `start` and reaching its end along `end` where
/// given, added to `out`.
fn smooth_stretch(
    points: &[Vec2],
    start: Option<Vec2>,
    end: Option<Vec2>,
    tolerance: f64,
    out: &mut Vec<Seg2>,
) {
    let (Some(&a), Some(&b)) = (points.first(), points.last()) else {
        return;
    };
    let chord = b - a;
    let straight = a != b
        && points.iter().all(|p| {
            let t = ((*p - a).dot(chord) / chord.len2()).clamp(0.0, 1.0);
            p.dist(a.lerp(b, t)) <= 0.1 * tolerance
        });
    if straight {
        out.push(Seg2::Line { a, b });
        return;
    }
    let last = points.len() - 1;
    let start = start.or_else(|| match points {
        [a, b, c, ..] => leaving(*a, *b, *c),
        _ => None,
    });
    let end = end.or_else(|| match points {
        [.., a, b, c] => leaving(*c, *b, *a).map(|d| -d),
        _ => None,
    });
    let (Some(start), Some(end)) = (start, end) else {
        out.extend(points.windows(2).filter_map(|w| match w {
            [a, b] => Some(Seg2::Line { a: *a, b: *b }),
            _ => None,
        }));
        return;
    };
    // The directions a cubic may end in: the stretch's own two, and the parabola's between.
    let along = |i: usize| match i {
        0 => Some(start),
        i if i == last => Some(end),
        i => through(*points.get(i - 1)?, *points.get(i)?, *points.get(i + 1)?),
    };
    let piece = |i: usize, j: usize| {
        let (cubic, off) = fitted(points.get(i..=j)?, along(i)?, along(j)?);
        // One chord is always a piece: nothing lies between its ends.
        (j == i + 1 || off <= tolerance).then_some(cubic)
    };
    let mut from = 0;
    while from < last {
        // The longest piece from here: the rest of the stretch, else found by doubling its
        // length, then halving the gap between one that fits and one that doesn't.
        let (mut good, mut bad) = (from, last + 1);
        let mut found = None;
        let mut next = last;
        while next > good && next < bad {
            match piece(from, next) {
                Some(longer) => (found, good) = (Some(longer), next),
                None => bad = next,
            }
            let doubled = from + 2 * (good - from).max(1);
            next = if good == from {
                from + 1
            } else if doubled < bad {
                doubled
            } else {
                good + (bad - good) / 2
            };
        }
        let Some(cubic) = found else {
            break;
        };
        out.push(cubic);
        from = good;
    }
}

/// The cubic from the first to the last of `points` leaving along `leave` and reaching its end
/// along `reach`, with how far the farthest point lies from it.
fn fitted(points: &[Vec2], leave: Vec2, reach: Vec2) -> (Seg2, f64) {
    let a = points.first().copied().unwrap_or(Vec2::ZERO);
    let b = points.last().copied().unwrap_or(a);
    let cubic = |arms: (f64, f64)| [a, a + leave * arms.0, b - reach * arms.1, b];
    let third = a.dist(b) / 3.0;
    let mut at = shares(points);
    let mut best: Option<([Vec2; 4], f64)> = None;
    for _ in 0..PASSES {
        let control = cubic(arms(points, &at, leave, reach).unwrap_or((third, third)));
        let off = points.iter().zip(&at).fold(0.0_f64, |off, (p, t)| {
            off.max(p.dist(position(&control, *t)))
        });
        if best.as_ref().is_none_or(|(_, least)| off < *least) {
            best = Some((control, off));
        }
        for (p, t) in points.iter().zip(at.iter_mut()) {
            *t = nearer(&control, *p, *t);
        }
    }
    let ([p0, p1, p2, p3], off) = best.unwrap_or_else(|| (cubic((third, third)), 0.0));
    (Seg2::Cubic { p0, p1, p2, p3 }, off)
}

/// Each point's share of the length up to it, 0 to 1.
fn shares(points: &[Vec2]) -> Vec<f64> {
    let mut length = 0.0;
    let mut out = vec![0.0];
    for w in points.windows(2) {
        if let [a, b] = w {
            length += a.dist(*b);
            out.push(length);
        }
    }
    if length > 0.0 {
        for s in &mut out {
            *s /= length;
        }
    }
    out
}

/// The least squares arm lengths of the cubic through `points` at the parameters `at`, or `None`
/// where they are not both ahead.
fn arms(points: &[Vec2], at: &[f64], leave: Vec2, reach: Vec2) -> Option<(f64, f64)> {
    let (a, b) = (*points.first()?, *points.last()?);
    let (mut xx, mut xy, mut yy, mut x, mut y) = (0.0, 0.0, 0.0, 0.0, 0.0);
    for (p, &t) in points.iter().zip(at) {
        let u = 1.0 - t;
        let (first, second) = (leave * (3.0 * u * u * t), reach * (-3.0 * u * t * t));
        let rest = *p - (a * (u * u * (1.0 + 2.0 * t)) + b * (t * t * (3.0 - 2.0 * t)));
        xx += first.dot(first);
        xy += first.dot(second);
        yy += second.dot(second);
        x += first.dot(rest);
        y += second.dot(rest);
    }
    let det = xx * yy - xy * xy;
    if det.is_nan() || det <= 1e-12 * xx * yy {
        return None;
    }
    let (one, two) = ((x * yy - y * xy) / det, (y * xx - x * xy) / det);
    let least = 1e-3 * a.dist(b);
    (one.is_finite() && two.is_finite() && one > least && two > least).then_some((one, two))
}

/// The cubic's point at `t`.
fn position(c: &[Vec2; 4], t: f64) -> Vec2 {
    let u = 1.0 - t;
    c[0] * (u * u * u) + c[1] * (3.0 * u * u * t) + c[2] * (3.0 * u * t * t) + c[3] * (t * t * t)
}

/// One Newton step from `t` toward the parameter of the cubic's point nearest `p`.
fn nearer(c: &[Vec2; 4], p: Vec2, t: f64) -> f64 {
    let u = 1.0 - t;
    let (d0, d1, d2) = (c[1] - c[0], c[2] - c[1], c[3] - c[2]);
    let speed = (d0 * (u * u) + d1 * (2.0 * u * t) + d2 * (t * t)) * 3.0;
    let bend = ((d1 - d0) * u + (d2 - d1) * t) * 6.0;
    let off = position(c, t) - p;
    let slope = speed.dot(speed) + off.dot(bend);
    let next = t - off.dot(speed) / slope;
    if slope > 0.0 && next.is_finite() {
        next.clamp(0.0, 1.0)
    } else {
        t
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::TAU;

    /// `n + 1` points on the ellipse of half axes `a` and `b` over `turn` radians.
    fn on_ellipse(a: f64, b: f64, turn: f64, n: usize) -> Vec<Vec2> {
        (0..=n)
            .map(|i| {
                let d = Vec2::from_angle(turn * i as f64 / n as f64);
                Vec2::new(a * d.x, b * d.y)
            })
            .collect()
    }

    fn joined(segs: &[Seg2]) -> bool {
        segs.windows(2)
            .all(|w| matches!(w, [a, b] if ends(a).1 == ends(b).0))
    }

    fn ends(s: &Seg2) -> (Vec2, Vec2) {
        match *s {
            Seg2::Line { a, b } => (a, b),
            Seg2::Cubic { p0, p3, .. } => (p0, p3),
            _ => panic!("{s:?}"),
        }
    }

    /// A circle of radius 50 in 157 chords (each sags 0.01) is a few cubics, every point of which
    /// lies within 0.02 of the circle, joined without a kink all the way round.
    #[test]
    fn a_circle_of_chords_becomes_a_few_smooth_cubics() {
        let circle = on_ellipse(50.0, 50.0, TAU, 157);
        let segs = smooth_run(&circle, true, 0.01);
        assert!((4..=8).contains(&segs.len()), "{} pieces", segs.len());
        assert!(joined(&segs));
        let mut before: Option<Vec2> = None;
        let mut first = None;
        for s in &segs {
            let Seg2::Cubic { p0, p1, p2, p3 } = *s else {
                panic!("{s:?}")
            };
            for i in 0..=20 {
                let r = position(&[p0, p1, p2, p3], f64::from(i) / 20.0).len();
                assert!((r - 50.0).abs() < 0.02, "{r}");
            }
            let (leaves, reaches) = ((p1 - p0).normalized().unwrap(), (p3 - p2).normalized());
            if let Some(d) = before {
                assert!(d.dist(leaves) < 1e-9);
            }
            first = first.or(Some(leaves));
            before = reaches;
        }
        assert!(before.unwrap().dist(first.unwrap()) < 1e-9, "the seam");
        assert!(ends(&segs[0]).0.dist(ends(&segs[segs.len() - 1]).1) < 1e-12);
    }

    /// A tilted circle's image, an ellipse of half axes 30 and 12: each point of the cubics lies on
    /// it within 0.03, by x^2/a^2 + y^2/b^2 = 1 and its slope.
    #[test]
    fn a_circle_seen_at_an_angle_stays_an_ellipse() {
        let segs = smooth_run(&on_ellipse(30.0, 12.0, TAU, 120), true, 0.01);
        assert!(segs.len() <= 12, "{} pieces", segs.len());
        for s in &segs {
            let Seg2::Cubic { p0, p1, p2, p3 } = *s else {
                panic!("{s:?}")
            };
            for i in 0..=20 {
                let p = position(&[p0, p1, p2, p3], f64::from(i) / 20.0);
                let off = p.x * p.x / 900.0 + p.y * p.y / 144.0 - 1.0;
                let slope = 2.0 * Vec2::new(p.x / 900.0, p.y / 144.0).len();
                assert!((off / slope).abs() < 0.03, "{p:?}");
            }
        }
    }

    #[test]
    fn straight_runs_are_one_line_and_corners_stay() {
        let v = |x: f64, y: f64| Vec2::new(x, y);
        let along: Vec<Vec2> = (0..=10).map(|i| v(f64::from(i), 0.0)).collect();
        assert_eq!(
            smooth_run(&along, false, 0.01),
            [Seg2::Line {
                a: v(0.0, 0.0),
                b: v(10.0, 0.0)
            }]
        );
        let square = [
            v(0.0, 0.0),
            v(5.0, 0.0),
            v(10.0, 0.0),
            v(10.0, 10.0),
            v(0.0, 10.0),
        ];
        let segs = smooth_run(&square, true, 0.01);
        assert_eq!(segs.len(), 4, "{segs:?}");
        assert!(segs.iter().all(|s| matches!(s, Seg2::Line { .. })));
        // A straight line, a corner of 90 degrees, then a quarter circle about (20, 0).
        let mut run = vec![v(-10.0, 0.0)];
        run.extend(
            on_ellipse(10.0, 10.0, TAU / 4.0, 20)
                .iter()
                .map(|p| v(20.0 - p.x, p.y)),
        );
        let segs = smooth_run(&run, false, 0.01);
        assert_eq!(
            segs[0],
            Seg2::Line {
                a: run[0],
                b: run[1]
            }
        );
        assert!(joined(&segs) && segs[1..].iter().all(|s| matches!(s, Seg2::Cubic { .. })));
        assert!(segs.len() <= 4, "{} pieces", segs.len());
        assert_eq!(ends(&segs[segs.len() - 1]).1, run[run.len() - 1]);
    }

    #[test]
    fn a_run_with_nothing_to_draw_is_empty() {
        let p = Vec2::new(1.0, 2.0);
        assert!(smooth_run(&[], true, 0.01).is_empty());
        assert!(smooth_run(&[p], false, 0.01).is_empty());
        assert!(smooth_run(&[p, p, p], true, 0.01).is_empty());
        assert!(smooth_run(&[p, Vec2::new(f64::NAN, 0.0)], false, 0.01).is_empty());
        assert!(smooth_run(&[p, Vec2::ZERO], false, 0.0).is_empty());
        assert_eq!(smooth_run(&[p, Vec2::ZERO], true, 0.01).len(), 1);
    }
}
