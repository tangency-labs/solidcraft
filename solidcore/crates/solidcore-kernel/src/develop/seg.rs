//! The points of a polyline that follows a profile segment ([`crate::prism::profile::Seg2`]),
//! its chords keeping about a tolerance of the curve.
//!
//! Not upstream (SolidCraft's planar profiles, moved into the kernel with the sheet development,
//! docs/layers.md §1). The polyline is sized from a bound on the curve's second derivative: not a
//! certificate; the development uses it only where it compares within its own tolerances.
//!
//! Deviations: none (no upstream counterpart). No recursion.

use std::f64::consts::TAU;

use super::plane::Planar;
use crate::math::{det, Vec2};
use crate::prism::profile::{Seg2, MAX_BEZIER_CTRL, MAX_BEZIER_DEGREE};

/// Most points [`SegMeasure::polyline`] takes for one segment.
const MAX_POLYLINE: usize = 4096;

/// The control points `p[0..=n]` of a Bézier segment, its degree held to 1 through
/// [`MAX_BEZIER_DEGREE`].
fn bez(n: u8, p: &[Vec2; MAX_BEZIER_CTRL]) -> &[Vec2] {
    let k = match usize::from(n) {
        0 => 1,
        k => k.min(MAX_BEZIER_DEGREE),
    };
    p.get(..=k).unwrap_or(p.as_slice())
}

/// The measures of a profile segment the development reads (module documentation).
pub(crate) trait SegMeasure {
    /// Points along it from its start to its end whose chords keep about `tol` of it.
    fn polyline(&self, tol: f64) -> Vec<Vec2>;
}

impl SegMeasure for Seg2 {
    fn polyline(&self, tol: f64) -> Vec<Vec2> {
        let pieces = |x: f64| {
            let n = x.ceil();
            if n >= MAX_POLYLINE as f64 {
                MAX_POLYLINE
            } else if n >= 2.0 {
                n as usize
            } else {
                2
            }
        };
        let points = |n: usize| {
            (0..=n)
                .map(|i| self.point_at(i as f64 / n as f64))
                .collect()
        };
        match *self {
            Seg2::Line { a, b } => vec![a, b],
            Seg2::Arc { radius, sweep, .. } => {
                let tol = tol.max(radius.abs() * 1e-6).max(1e-9);
                let step = if tol < radius {
                    2.0 * det::acos((1.0 - tol / radius).clamp(-1.0, 1.0))
                } else {
                    TAU / 8.0
                };
                points(pieces(sweep.abs() / step.max(1e-6)))
            }
            Seg2::Cubic { p0, p1, p2, p3 } => {
                // Chord error of n pieces ≈ max second difference / (8 n²).
                let bow = (p0 - p1 * 2.0 + p2).len().max((p1 - p2 * 2.0 + p3).len()) * 6.0;
                points(pieces((bow / (8.0 * tol.max(1e-9))).sqrt()))
            }
            Seg2::Conic { a, apex, b, w } => {
                let bow = (a - apex * 2.0 + b).len() * 2.0 * w.max(1.0);
                points(pieces((bow / (8.0 * tol.max(1e-9))).sqrt()))
            }
            Seg2::Bezier { n, ref p } => {
                // Second derivative ≤ n(n−1) × the largest second difference of the controls.
                let c = bez(n, p);
                let n = f64::from(n);
                let d2 = c
                    .iter()
                    .zip(c.iter().skip(1))
                    .zip(c.iter().skip(2))
                    .map(|((a, b), d)| (*a - *b * 2.0 + *d).len())
                    .fold(0.0, f64::max)
                    * n
                    * (n - 1.0);
                points(pieces((d2 / (8.0 * tol.max(1e-9))).sqrt()))
            }
        }
    }
}
