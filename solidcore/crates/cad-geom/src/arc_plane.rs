//! A circular arc in space and a plane: whether a sampled polyline spans the arc, and whether the
//! arc lies in a plane and which way round it runs there.

use cad_values::Vec3;

use crate::vec_geom::Vec3Geom;
use crate::vector::{EFF_ZERO_SQ, parallel_sense};

/// Whether a polyline from `first` to `last` runs from the arc's `start` to its `end`: each end
/// within `tol` of the arc's.
#[must_use]
pub fn samples_span_arc(first: Vec3, last: Vec3, start: Vec3, end: Vec3, tol: f64) -> bool {
    first.dist(start) <= tol && last.dist(end) <= tol
}

/// How a circular arc (`center`, `normal`, `radius`, running counter-clockwise about `normal`)
/// lies in the plane `n·p = off` (`n` a unit normal). `Some(reversed)` when it lies in it: its
/// radius finite and longer than `tol`, its centre within `tol` of the plane and its normal within
/// `ang_tol_deg` degrees of `n` either way; `reversed` when its normal points against `n`, so the
/// arc runs clockwise seen along `n` (its ends swap for a counter-clockwise arc in the plane).
/// `None` otherwise.
#[must_use]
pub fn arc_sense_in_plane(
    center: Vec3,
    normal: Vec3,
    radius: f64,
    n: Vec3,
    off: f64,
    tol: f64,
    ang_tol_deg: f64,
) -> Option<bool> {
    let fits = radius.is_finite() && radius > tol && (n.dot(center) - off).abs() <= tol;
    let (parallel, against) = parallel_sense(normal.into(), n.into(), ang_tol_deg, EFF_ZERO_SQ);
    if fits && parallel { against } else { None }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TOL: f64 = 1e-5;
    /// 1e-9 rad in degrees.
    const ANG: f64 = 5.729_577_951_308_232e-8;

    fn v(x: f64, y: f64, z: f64) -> Vec3 {
        Vec3 { x, y, z }
    }

    #[test]
    fn samples_span_arc_needs_both_ends() {
        let (s, e) = (v(1.0, 0.0, 0.0), v(0.0, 1.0, 0.0));
        assert!(samples_span_arc(s, e, s, e, TOL));
        assert!(samples_span_arc(v(1.0, 5e-6, 0.0), e, s, e, TOL));
        assert!(!samples_span_arc(v(1.0, 2e-5, 0.0), e, s, e, TOL));
        assert!(!samples_span_arc(s, v(0.0, 1.0, 1e-3), s, e, TOL));
        // Reversed samples do not span it.
        assert!(!samples_span_arc(e, s, s, e, TOL));
    }

    #[test]
    fn arc_in_plane_with_its_sense() {
        let n = v(0.0, 0.0, 1.0);
        let c = v(3.0, 4.0, 2.0);
        assert_eq!(arc_sense_in_plane(c, n, 1.0, n, 2.0, TOL, ANG), Some(false));
        assert_eq!(arc_sense_in_plane(c, -n, 1.0, n, 2.0, TOL, ANG), Some(true));
        // A tilted plane.
        let t = v(0.0, 0.6, 0.8);
        let on = v(1.0, 0.0, 5.0);
        let off = t.dot(on);
        assert_eq!(
            arc_sense_in_plane(on, t, 2.0, t, off, TOL, ANG),
            Some(false)
        );
        assert_eq!(
            arc_sense_in_plane(on, -t, 2.0, t, off, TOL, ANG),
            Some(true)
        );
    }

    #[test]
    fn arc_off_the_plane_is_none() {
        let n = v(0.0, 0.0, 1.0);
        let c = v(0.0, 0.0, 0.0);
        // Centre off the plane.
        assert_eq!(arc_sense_in_plane(c, n, 1.0, n, 1e-3, TOL, ANG), None);
        // Normal tilted past the tolerance.
        assert_eq!(
            arc_sense_in_plane(c, v(0.0, 1e-6, 1.0), 1.0, n, 0.0, TOL, ANG),
            None
        );
        assert_eq!(
            arc_sense_in_plane(c, v(1.0, 0.0, 0.0), 1.0, n, 0.0, TOL, ANG),
            None
        );
        // Radius too small or not finite.
        assert_eq!(arc_sense_in_plane(c, n, 1e-6, n, 0.0, TOL, ANG), None);
        assert_eq!(arc_sense_in_plane(c, n, f64::NAN, n, 0.0, TOL, ANG), None);
        assert_eq!(
            arc_sense_in_plane(c, n, f64::INFINITY, n, 0.0, TOL, ANG),
            None
        );
        // No normal.
        assert_eq!(
            arc_sense_in_plane(c, v(0.0, 0.0, 0.0), 1.0, n, 0.0, TOL, ANG),
            None
        );
    }
}
