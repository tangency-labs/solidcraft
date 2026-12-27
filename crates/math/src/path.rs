//! A path's dash phase carried from one piece to the next.
//!
//! Main keeps this in `cad_geom::path`; it moved here unchanged.

use solidcraft_values::{Vec2, Vec3};

use crate::vec_geom::{Vec2Geom as _, Vec3Geom as _};

/// Dash phase carried along consecutive pieces of one path. The caller decides when a source
/// or visibility change starts a new run, and whether two endpoints share its canonical grid cell.
#[derive(Clone, Copy, Debug, Default)]
pub struct DashPhase {
    phase: f64,
    end: Option<Vec2>,
}

impl DashPhase {
    /// The preceding piece's endpoint, for a caller's canonical grid comparison.
    #[must_use]
    pub fn end(&self) -> Option<Vec2> {
        self.end
    }

    /// Start a new independent run.
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// The phase at this piece's start, then retain its endpoint and advanced phase. Segment
    /// lengths are supplied by the caller's existing curve-length evaluator, in path order.
    /// Closed pieces begin and end their own run. Invalid numbers reset the run and return None.
    pub fn advance(
        &mut self,
        ends: [Vec2; 2],
        closed: bool,
        lengths: impl IntoIterator<Item = f64>,
        pattern: &[f64],
        join_tolerance: f64,
        same_cell: bool,
    ) -> Option<f64> {
        let previous = *self;
        self.reset();
        if !ends.iter().all(|p| p.is_finite())
            || !join_tolerance.is_finite()
            || join_tolerance < 0.0
            || !pattern.iter().all(|length| length.is_finite() && *length >= 0.0)
        {
            return None;
        }
        let length = lengths.into_iter().try_fold(0.0, |sum, length| (length.is_finite() && length >= 0.0).then_some(sum + length))?;
        let period: f64 = pattern.iter().sum();
        if !(length.is_finite() && period.is_finite() && period > 0.0) {
            return None;
        }
        let connected = !closed && previous.end.is_some_and(|end| end.dist(ends[0]) <= join_tolerance || same_cell);
        let phase = if connected { previous.phase } else { 0.0 };
        let next = (phase + length).rem_euclid(period);
        if !next.is_finite() {
            return None;
        }
        self.phase = next;
        self.end = (!closed).then_some(ends[1]);
        Some(phase)
    }
}

/// `p` turned by `angle` about the unit axis `k` through `center` (right hand).
#[must_use]
pub fn rotate_about(p: Vec3, center: Vec3, k: Vec3, angle: f64) -> Vec3 {
    let v = p - center;
    let (s, c) = crate::det::sin_cos(angle);
    center + v * c + k.cross(v) * s + k * (k.dot(v) * (1.0 - c))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dash_phase_tracks_lengths_and_resets_independent_runs() {
        let mut phase = DashPhase::default();
        let pattern = [3.0, 0.75];
        let a = Vec2::new(0.0, 0.0);
        let b = Vec2::new(4.0, 0.0);
        let c = Vec2::new(5.0, 0.0);
        assert_eq!(phase.advance([a, b], false, [1.0, 3.0], &pattern, 1e-9, false), Some(0.0));
        assert_eq!(phase.advance([b, c], false, [1.0], &pattern, 1e-9, false), Some(0.25));
        assert_eq!(phase.advance([b, c], false, [1.0], &pattern, 1e-9, false), Some(0.0), "a physical gap starts again");
        phase.reset();
        assert_eq!(phase.advance([c, a], false, [5.0], &pattern, 1e-9, false), Some(0.0));
        assert_eq!(phase.advance([a, a], true, [2.0], &pattern, 1e-9, false), Some(0.0));
        assert_eq!(phase.end(), None, "a closed piece finishes its run");
    }

    #[test]
    fn dash_phase_accepts_tolerant_and_canonical_joins_without_moving_points() {
        let pattern = [3.0, 0.75];
        for (next, same_cell, expected) in [(1.0 + 5e-10, false, 1.0), (1.0 + 5e-7, true, 1.0), (1.0 + 5e-7, false, 0.0)] {
            let mut phase = DashPhase::default();
            phase.advance([Vec2::ZERO, Vec2::new(1.0, 0.0)], false, [1.0], &pattern, 1e-9, false).unwrap();
            let end = Vec2::new(2.0, 0.0);
            assert_eq!(phase.advance([Vec2::new(next, 0.0), end], false, [1.0], &pattern, 1e-9, same_cell), Some(expected));
            assert_eq!(phase.end(), Some(end));
        }
        let mut phase = DashPhase::default();
        for lengths in [[f64::NAN], [f64::INFINITY], [-1.0]] {
            assert_eq!(phase.advance([Vec2::ZERO, Vec2::new(1.0, 0.0)], false, lengths, &pattern, 1e-9, false), None);
            assert_eq!(phase.end(), None);
        }
        assert_eq!(phase.advance([Vec2::ZERO; 2], false, [1.0], &[0.0], 1e-9, false), None);
        assert_eq!(phase.advance([Vec2::new(f64::NAN, 0.0); 2], false, [1.0], &pattern, 1e-9, false), None);
    }
}
