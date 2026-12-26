//! Where a curve crosses the boundary of a face, and the part of it the face itself holds.
//!
//! The face is the caller's test of a point (`holds`: within its trims, to whatever width the
//! caller reads them), as the geodesics carried on across faces read theirs
//! ([`crate::curve::geodesic_across`]). Between a parameter whose point the face holds and one
//! whose point it does not, bisection on the curve's own parameter finds a crossing to the
//! parameter's rounding; where the curve crosses more than once between them, one of the crossings.

use super::CurveEval;
use crate::math::Vec3;

/// Bisection steps to a crossing: the span between the two parameters over 2⁴⁸, near the rounding
/// of a parameter.
const CROSSING_STEPS: usize = 48;

impl CurveEval {
    /// The parameter between `off`, whose point `holds` does not hold, and `on`, whose point it
    /// does, where the curve crosses the boundary: the last one found still held, so the point
    /// there is on the face. A point the curve does not give is not held.
    pub fn face_crossing(&self, off: f64, on: f64, holds: &dyn Fn(Vec3) -> bool) -> f64 {
        let (mut off, mut on) = (off, on);
        for _ in 0..CROSSING_STEPS {
            let mid = 0.5 * (off + on);
            if self.held_at(mid, holds) {
                on = mid;
            } else {
                off = mid;
            }
        }
        on
    }

    /// `run`, a part of the curve's `range` that a wider reading of a face takes as on it, up to
    /// where the curve leaves the face itself (`holds`). A wide reading takes a curve for a little
    /// way past the face's boundary, which is another face's where the two are joined. Only an end
    /// inside `range` that lies in one of `shared` (the runs the faces joined to this one read) is
    /// moved, and only over that run, so that one of them has what is given up. An end is left as
    /// it is where the face holds it, or holds neither the far end nor the middle of what the two
    /// runs share.
    pub fn part_on_face(
        &self,
        run: [f64; 2],
        range: [f64; 2],
        shared: &[[f64; 2]],
        holds: &dyn Fn(Vec3) -> bool,
    ) -> [f64; 2] {
        // a parameter the face holds in what a shared run has of this one, from `end` toward `stop`
        let held = |end: f64, stop: f64| {
            shared
                .iter()
                .filter(|r| r[0] <= end && end <= r[1])
                .map(|r| {
                    if stop < end {
                        r[0].max(stop)
                    } else {
                        r[1].min(stop)
                    }
                })
                .flat_map(|t| [t, 0.5 * (t + end)])
                .find(|&t| self.held_at(t, holds))
        };
        let up_to = |end: f64, stop: f64, own: f64| {
            if end == own || self.held_at(end, holds) {
                return end;
            }
            held(end, stop).map_or(end, |on| self.face_crossing(end, on, holds))
        };
        let [lo, hi] = run;
        let hi = up_to(hi, lo, range[1]);
        [up_to(lo, hi, range[0]), hi]
    }

    fn held_at(&self, t: f64, holds: &dyn Fn(Vec3) -> bool) -> bool {
        self.point(t).is_some_and(holds)
    }
}

#[cfg(test)]
mod tests;
