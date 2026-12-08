//! Original: the runs a polyline is stroked in so that its sharp turns get round joins; no
//! implementation is ported from another product.
//!
//! A stroker that only mitres its joins draws a round-joined line by stroking each run between
//! two sharp turns on its own and putting a disc one line width across on every run end. A turn
//! is sharp when the cosine of its angle is below the caller's bound; where two points coincide
//! the turn has no angle and counts as sharp.

use std::borrow::Cow;

use cad_values::Vec2;
use solidcraft_math::prelude::*;

/// One run of a polyline: the points from one sharp turn or line end to the next, or a whole
/// loop that has no sharp turn.
#[derive(Clone, Debug, PartialEq)]
pub struct Run {
    /// The run's points in order. A sharp turn is the last point of one run and the first of
    /// the next.
    pub points: Vec<[f64; 2]>,
    /// Whether the run is a loop without ends: its last point joins its first.
    pub closed: bool,
}

/// Whether the turn at `here`, coming from `prev` and leaving for `next`, is sharper than the
/// angle whose cosine is `smooth_turn_cos`.
fn sharp(prev: [f64; 2], here: [f64; 2], next: [f64; 2], smooth_turn_cos: f64) -> bool {
    let [prev, here, next] = [prev, here, next].map(Vec2::from);
    let (into, out) = (here - prev, next - here);
    let scale = into.length() * out.length();
    !(scale > 0.0 && into.dot(out) >= smooth_turn_cos * scale)
}

/// Whether two points are closer than the minimum step.
fn too_close(a: [f64; 2], b: [f64; 2], min_step: f64) -> bool {
    Vec2::from(a).distance(Vec2::from(b)) < min_step
}

/// Borrow the path if its adjacent points are far enough apart. Otherwise return a copy
/// that retains only points at least `min_step` from the last retained point.
fn distinct_points(points: &[[f64; 2]], min_step: f64) -> Cow<'_, [[f64; 2]]> {
    let Some(repeat) = points.iter().zip(points.iter().skip(1)).position(|(&a, &b)| too_close(a, b, min_step)) else {
        return Cow::Borrowed(points);
    };
    let mut points = points.iter().copied();
    let mut distinct: Vec<_> = points.by_ref().take(repeat + 1).collect();
    for point in points.skip(1) {
        if !distinct.last().is_some_and(|&last| too_close(last, point, min_step)) {
            distinct.push(point);
        }
    }
    Cow::Owned(distinct)
}

/// The runs of the polyline through `points`, cut at every turn sharper than the angle whose
/// cosine is `smooth_turn_cos`.
///
/// A point closer than `min_step` to the one before it is left out, and so is the end of a
/// `closed` line that repeats its start. A `closed` line without a sharp turn is one closed run;
/// one with a sharp turn starts and ends at its first sharp turn. A single point is a run of one
/// point, and no points are no runs.
pub fn runs(points: &[[f64; 2]], closed: bool, min_step: f64, smooth_turn_cos: f64) -> Vec<Run> {
    let distinct = distinct_points(points, min_step);
    let mut points = distinct.as_ref();
    while closed
        && let Some((&last, rest)) = points.split_last()
        && rest.first().is_some_and(|&first| too_close(last, first, min_step))
    {
        points = rest;
    }
    let n = points.len();
    if closed && n > 2 {
        let before = points.iter().cycle().skip(n - 1);
        let after = points.iter().cycle().skip(1);
        let start = points.iter().zip(before).zip(after).position(|((&here, &prev), &next)| sharp(prev, here, next, smooth_turn_cos));
        return match start {
            // An open line from its first sharp turn round to that turn again.
            Some(start) => split_open(points.iter().cycle().skip(start).take(n + 1).copied(), smooth_turn_cos),
            None => vec![Run { points: points.to_vec(), closed: true }],
        };
    }
    split_open(points.iter().copied(), smooth_turn_cos)
}

/// Split an open path at its sharp turns, sharing each turn point between the adjacent runs.
fn split_open(mut points: impl Iterator<Item = [f64; 2]>, smooth_turn_cos: f64) -> Vec<Run> {
    let Some(mut prev) = points.next() else {
        return Vec::new();
    };
    let mut runs = Vec::new();
    let mut run = vec![prev];
    let mut points = points.peekable();
    while let Some(here) = points.next() {
        run.push(here);
        if points.peek().is_some_and(|&next| sharp(prev, here, next, smooth_turn_cos)) {
            let points = std::mem::replace(&mut run, vec![here]);
            runs.push(Run { points, closed: false });
        }
        prev = here;
    }
    runs.push(Run { points: run, closed: false });
    runs
}

#[cfg(test)]
mod tests {
    use super::*;
    use solidcraft_math::det::DetMath;

    /// 30 degrees: the turn a regular 12-gon makes at each corner.
    const COS_30: f64 = 0.866;

    fn ring(n: usize) -> Vec<[f64; 2]> {
        (0..n)
            .map(|i| {
                let a = std::f64::consts::TAU * i as f64 / n as f64;
                [50.0 + 5.0 * a.det_cos(), 50.0 + 5.0 * a.det_sin()]
            })
            .collect()
    }

    #[test]
    fn an_open_line_is_cut_at_its_sharp_turns_only() {
        // A right angle at (10, 0), then a 10 degree bend at (10, 10).
        let bend = [10.0 + 10.0 * (10f64.to_radians()).det_sin(), 10.0 + 10.0 * (10f64.to_radians()).det_cos()];
        let line = [[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], bend];
        assert_eq!(
            runs(&line, false, 1e-3, COS_30),
            [Run { points: vec![[0.0, 0.0], [10.0, 0.0]], closed: false }, Run { points: vec![[10.0, 0.0], [10.0, 10.0], bend], closed: false },]
        );
    }

    #[test]
    fn a_smooth_loop_is_one_closed_run_with_or_without_its_start_repeated() {
        let loop_ = ring(48);
        let expected = [Run { points: loop_.clone(), closed: true }];
        assert_eq!(runs(&loop_, true, 1e-3, COS_30), expected);
        // A full circle flattened from 0 to a whole turn ends on its first point again.
        let mut repeated = loop_.clone();
        repeated.push(loop_[0]);
        assert_eq!(runs(&repeated, true, 1e-3, COS_30), expected);
        // Not closed, the same points are an open line with two ends.
        assert_eq!(runs(&repeated, false, 1e-3, COS_30), [Run { points: repeated.clone(), closed: false }]);
    }

    #[test]
    fn a_loop_with_corners_starts_and_ends_at_its_first_corner() {
        let square = [[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]];
        let sides = runs(&square, true, 1e-3, COS_30);
        let sides: Vec<_> = sides.iter().map(|run| (run.points.clone(), run.closed)).collect();
        assert_eq!(
            sides,
            [
                (vec![[0.0, 0.0], [10.0, 0.0]], false),
                (vec![[10.0, 0.0], [10.0, 10.0]], false),
                (vec![[10.0, 10.0], [0.0, 10.0]], false),
                (vec![[0.0, 10.0], [0.0, 0.0]], false),
            ]
        );
        // A drop: an arc from 30 to 330 degrees and the point where its end tangents meet, the
        // only corner (a 60 degree turn). The one run goes from that point round to it again.
        let mut drop_: Vec<[f64; 2]> = (0..=40)
            .map(|i| {
                let a = (30.0 + 7.5 * f64::from(i)).to_radians();
                [5.0 * a.det_cos(), 5.0 * a.det_sin()]
            })
            .collect();
        let tip = [5.0 / (30f64.to_radians()).det_cos(), 0.0];
        drop_.push(tip);
        let round = runs(&drop_, true, 1e-3, COS_30);
        assert_eq!(round.len(), 1);
        assert_eq!(round[0].points.len(), 43);
        assert_eq!((round[0].points[0], round[0].points[42], round[0].closed), (tip, tip, false));
        assert_eq!(round[0].points[1..42], drop_[..41]);
    }

    #[test]
    fn points_closer_than_the_step_are_one_point() {
        let line = [[0.0, 0.0], [0.0, 0.0004], [10.0, 0.0], [10.0, 0.0], [20.0, 0.0]];
        assert_eq!(runs(&line, false, 1e-3, COS_30), [Run { points: vec![[0.0, 0.0], [10.0, 0.0], [20.0, 0.0]], closed: false }]);
        let dot = [[3.0, 4.0], [3.0, 4.0]];
        assert_eq!(runs(&dot, false, 1e-3, COS_30), [Run { points: vec![[3.0, 4.0]], closed: false }]);
        assert_eq!(runs(&dot, true, 1e-3, COS_30), [Run { points: vec![[3.0, 4.0]], closed: false }]);
        assert!(runs(&[], true, 1e-3, COS_30).is_empty());
    }

    #[test]
    fn consecutive_near_points_are_compared_with_the_last_point_kept() {
        let points = [[0.0, 0.0], [0.0006, 0.0], [0.0012, 0.0], [0.0018, 0.0], [2.0, 0.0]];
        assert_eq!(runs(&points, false, 1e-3, COS_30), [Run { points: vec![points[0], points[2], points[4]], closed: false }]);
    }

    #[test]
    fn a_closed_loop_drops_a_near_duplicate_and_its_repeated_start() {
        let square = [[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]];
        let repeated = [square[0], square[1], [10.0, 0.0004], square[2], square[3], square[0]];
        assert_eq!(runs(&repeated, true, 1e-3, COS_30), runs(&square, true, 1e-3, COS_30));
    }

    #[test]
    fn a_point_that_is_not_a_number_cuts_the_line_and_nothing_panics() {
        let line = [[0.0, 0.0], [10.0, 0.0], [f64::NAN, 0.0], [30.0, 0.0], [40.0, 0.0]];
        for closed in [false, true] {
            let cut = runs(&line, closed, 1e-3, COS_30);
            assert!(cut.len() > 1, "{cut:?}");
            assert!(cut.iter().all(|run| !run.closed));
        }
        assert_eq!(runs(&[[0.0, 0.0], [1.0, 0.0]], false, f64::NAN, f64::NAN).len(), 1);
    }
}
