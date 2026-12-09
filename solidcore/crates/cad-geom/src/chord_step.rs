//! Copies along a path spaced by a straight line, as a chain's links sit on their pins: each
//! copy starts where a straight line of length `step` from the previous copy's start meets the
//! path further on ([`next_station`]). On a straight run that is `step` along the path; on a bend
//! of radius `r` each copy takes `2 r asin(step / 2r)` of it. [`chord_copies`] gives every copy's
//! station, its move from the original and, when the copies follow the path, its turn.
//!
//! The path is given as `point(d)`, its point at a distance `d` along it, and `tangent(d)`, its
//! direction there; the caller owns the path (lines, arcs, a closed loop).
//!
//! Pattern maths on plain values: a Pattern on Path whose spacing is a straight line turns these
//! copies into placements.

use crate::det;
use crate::vec_geom::Vec3Geom as _;
use cad_values::Vec3;

/// Most steps of `step` along the path [`next_station`] takes looking for a point `step` away
/// before it gives up: past them the path turns too tightly for the spacing.
pub const MAX_REACH_STEPS: usize = 64;

/// The most copies [`chord_copies`] reserves room for up front. More still come, the lists
/// growing as they are found, so a huge count is never one huge allocation.
const MAX_PREALLOCATED: usize = 4096;

/// Halvings of the interval [`next_station`] narrows the station down by.
pub const BISECTIONS: usize = 64;

/// Why [`chord_copies`] found no copies.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChordStepError {
    /// No point `step` away within [`MAX_REACH_STEPS`] steps along the path: it turns too
    /// tightly for the spacing.
    TooTight,
    /// The copies run past the end of an open path.
    PastEnd,
    /// A spacing that is not a positive finite number, or a point or direction the path could
    /// not give.
    Invalid,
}

/// One copy along the path ([`chord_copies`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ChordCopy {
    /// How far along the path the copy starts.
    pub station: f64,
    /// The move from the original's start to the copy's start.
    pub offset: Vec3,
    /// The angle (radians, right-handed about the normal) that turns the original onto the copy
    /// about the original's start; 0 when the copies are only moved.
    pub turn: f64,
}

fn finite(v: Vec3) -> bool {
    v.x.is_finite() && v.y.is_finite() && v.z.is_finite()
}

/// The first distance past `s` whose point is `step` from `s`'s in a straight line, to
/// `1 / 2^`[`BISECTIONS`] of a step. Along a path a straight line is never longer than the path,
/// so it is at least `step` further on. `end` is the furthest an open path's points go.
///
/// # Errors
/// [`ChordStepError::PastEnd`] when the path ends before a point `step` away,
/// [`ChordStepError::TooTight`] when none is found within [`MAX_REACH_STEPS`] steps,
/// [`ChordStepError::Invalid`] for a point the path cannot give or a spacing that is not a
/// positive finite number.
pub fn next_station(
    point: &impl Fn(f64) -> Option<Vec3>,
    s: f64,
    step: f64,
    end: Option<f64>,
) -> Result<f64, ChordStepError> {
    if !(step.is_finite() && step > 0.0 && s.is_finite()) {
        return Err(ChordStepError::Invalid);
    }
    let at = point(s)
        .filter(|p| finite(*p))
        .ok_or(ChordStepError::Invalid)?;
    let gap = |d: f64| -> Result<f64, ChordStepError> {
        let p = point(d)
            .filter(|p| finite(*p))
            .ok_or(ChordStepError::Invalid)?;
        Ok(p.distance(at) - step)
    };
    let (mut lo, mut hi) = (s, s + step);
    let mut tries = 0;
    while gap(hi)? < 0.0 {
        // An open path's points stop at its end, so no point past it is any further away.
        if end.is_some_and(|end| hi >= end) {
            return Err(ChordStepError::PastEnd);
        }
        lo = hi;
        hi += step;
        tries += 1;
        if tries > MAX_REACH_STEPS {
            return Err(ChordStepError::TooTight);
        }
    }
    for _ in 0..BISECTIONS {
        let mid = 0.5 * (lo + hi);
        if gap(mid)? < 0.0 {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    Ok(hi)
}

/// Whether station `s` is past an open path's `end`, beyond a small allowance for rounding.
fn beyond(s: f64, end: Option<f64>) -> bool {
    end.is_some_and(|end| s > end * (1.0 + 1e-5) + 1e-6)
}

/// The copies `1 .. n` of an original starting `from` along the path, spaced by a straight line
/// of `step` ([`next_station`]). With `orient` each copy lies along the line to the next copy's
/// start, as the original lies along the line to its own next, so every copy's far end is the
/// next one's start; the last one, with no start after it on the path, turns with the path
/// (`tangent`) instead. Without `orient` the copies are moved, not turned. `normal` is the axis
/// the copies turn about, `end` the furthest a copy may start (an open path's end).
///
/// # Errors
/// Those of [`next_station`], and [`ChordStepError::PastEnd`] when the last copy starts past
/// `end`.
#[allow(clippy::too_many_arguments)]
pub fn chord_copies(
    point: impl Fn(f64) -> Option<Vec3>,
    tangent: impl Fn(f64) -> Option<Vec3>,
    normal: Vec3,
    orient: bool,
    from: f64,
    step: f64,
    n: usize,
    end: Option<f64>,
) -> Result<Vec<ChordCopy>, ChordStepError> {
    let point_at = |d: f64| {
        point(d)
            .filter(|p| finite(*p))
            .ok_or(ChordStepError::Invalid)
    };
    // The start of every copy.
    let mut starts = Vec::with_capacity(n.saturating_add(1).min(MAX_PREALLOCATED));
    let mut s = from;
    starts.push(s);
    for _ in 1..n {
        s = next_station(&point, s, step, end)?;
        starts.push(s);
    }
    if beyond(s, end) {
        return Err(ChordStepError::PastEnd);
    }
    // The start after the last copy, which the last one lies toward, when the path has one.
    if orient
        && let Ok(after) = next_station(&point, s, step, end)
        && !beyond(after, end)
    {
        starts.push(after);
    }
    // The direction copy `i` lies along: to the next copy's start, else the path's.
    let along = |i: usize| -> Result<Vec3, ChordStepError> {
        let a = starts.get(i).copied().unwrap_or(from);
        if let Some(b) = starts.get(i + 1) {
            let d = point_at(*b)? - point_at(a)?;
            if d.length() > 1e-12 {
                return Ok(d);
            }
        }
        tangent(a)
            .filter(|t| finite(*t))
            .ok_or(ChordStepError::Invalid)
    };
    let p0 = point_at(from)?;
    let d0 = if orient {
        along(0)?
    } else {
        Vec3::new(0.0, 0.0, 0.0)
    };
    let mut out = Vec::with_capacity(n.saturating_sub(1).min(MAX_PREALLOCATED));
    for i in 1..n {
        let station = starts.get(i).copied().unwrap_or(from);
        let turn = if orient {
            let dk = along(i)?;
            det::atan2(d0.cross(dk).dot(normal), d0.dot(dk))
        } else {
            0.0
        };
        out.push(ChordCopy {
            station,
            offset: point_at(station)? - p0,
            turn,
        });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[allow(clippy::unnecessary_wraps)] // chord_copies takes a path that may end
    fn line(d: f64) -> Option<Vec3> {
        Some(Vec3::new(d, 0.0, 0.0))
    }

    /// A circle of radius `r` about the origin in the XY plane, from (r, 0, 0) anticlockwise.
    fn circle(r: f64) -> impl Fn(f64) -> Option<Vec3> {
        move |d: f64| Some(Vec3::new(r * det::cos(d / r), r * det::sin(d / r), 0.0))
    }

    fn circle_tangent(r: f64) -> impl Fn(f64) -> Option<Vec3> {
        move |d: f64| Some(Vec3::new(-det::sin(d / r), det::cos(d / r), 0.0))
    }

    const Z: Vec3 = Vec3::new(0.0, 0.0, 1.0);

    #[test]
    fn straight_run_spaces_copies_by_the_step() {
        let x = Some(Vec3::new(1.0, 0.0, 0.0));
        let copies = chord_copies(line, |_| x, Z, true, 2.0, 5.0, 4, None).unwrap();
        assert_eq!(copies.len(), 3);
        for (i, c) in copies.iter().enumerate() {
            let k = (i + 1) as f64;
            assert!((c.station - (2.0 + 5.0 * k)).abs() < 1e-9, "{c:?}");
            assert!(
                (c.offset.x - 5.0 * k).abs() < 1e-9 && c.offset.y.abs() < 1e-12,
                "{c:?}"
            );
            assert!(c.turn.abs() < 1e-9, "{c:?}");
        }
    }

    #[test]
    fn a_bend_takes_twice_the_half_angle_arc_per_copy() {
        // Each chord of 6 on a circle of radius 10 spans 2 asin(0.3) of turn.
        let (r, step) = (10.0_f64, 6.0_f64);
        let half = det::asin(step / (2.0 * r));
        let copies =
            chord_copies(circle(r), circle_tangent(r), Z, true, 0.0, step, 4, None).unwrap();
        for (i, c) in copies.iter().enumerate() {
            let k = (i + 1) as f64;
            assert!((c.station - 2.0 * r * half * k).abs() < 1e-9, "{c:?}");
            // The copy's start is the chord `step` from the previous one's.
            let p = Vec3::new(r, 0.0, 0.0) + c.offset;
            let q = circle(r)(2.0 * r * half * (k - 1.0)).unwrap();
            assert!((p.distance(q) - step).abs() < 1e-9, "{c:?}");
            // Every copy turns by one chord's angle more than the one before.
            assert!((c.turn - 2.0 * half * k).abs() < 1e-9, "{c:?}");
        }
    }

    #[test]
    fn copies_without_orient_are_only_moved() {
        let copies = chord_copies(
            circle(10.0),
            circle_tangent(10.0),
            Z,
            false,
            0.0,
            6.0,
            3,
            None,
        )
        .unwrap();
        assert!(copies.iter().all(|c| c.turn == 0.0));
    }

    #[test]
    fn an_open_path_refuses_copies_past_its_end() {
        let end = |d: f64| Some(Vec3::new(d.min(12.0), 0.0, 0.0));
        let x = |_| Some(Vec3::new(1.0, 0.0, 0.0));
        assert_eq!(
            chord_copies(end, x, Z, true, 0.0, 5.0, 4, Some(12.0)),
            Err(ChordStepError::PastEnd)
        );
        // Three copies fit: starts 0, 5, 10.
        assert_eq!(
            chord_copies(end, x, Z, true, 0.0, 5.0, 3, Some(12.0)).map(|c| c.len()),
            Ok(2)
        );
    }

    #[test]
    fn a_step_wider_than_the_bend_is_too_tight() {
        // No two points of a circle of radius 2 are 5 apart.
        let r = chord_copies(circle(2.0), circle_tangent(2.0), Z, true, 0.0, 5.0, 2, None);
        assert_eq!(r, Err(ChordStepError::TooTight));
    }

    #[test]
    fn hostile_input_is_refused_not_a_panic() {
        let nan = |_| Some(Vec3::new(f64::NAN, 0.0, 0.0));
        let x = |_| Some(Vec3::new(1.0, 0.0, 0.0));
        assert_eq!(
            chord_copies(nan, x, Z, true, 0.0, 5.0, 3, None),
            Err(ChordStepError::Invalid)
        );
        assert_eq!(
            chord_copies(line, x, Z, true, 0.0, f64::NAN, 3, None),
            Err(ChordStepError::Invalid)
        );
        assert_eq!(
            chord_copies(line, x, Z, true, 0.0, -1.0, 3, None),
            Err(ChordStepError::Invalid)
        );
        assert_eq!(
            chord_copies(|_| None, x, Z, true, 0.0, 5.0, 3, None),
            Err(ChordStepError::Invalid)
        );
        assert_eq!(
            chord_copies(line, x, Z, true, 0.0, 5.0, 0, None),
            Ok(Vec::new())
        );
    }
}
