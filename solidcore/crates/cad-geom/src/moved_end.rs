//! How far a Bezier curve and its parallel offset move when one end point of the curve is moved.
//!
//! Two curves that meet over a piece too short to matter are joined by moving the end of one of
//! them. [`moved_end_error`] bounds what that does to the curve's offset, so a caller can count it
//! against its tolerance.

use crate::vec_geom::Vec2Geom;
use cad_values::Vec2;

/// An upper bound of the distance, at equal parameters, between the parallel curves at `distance`
/// of the Bezier curve over `controls` and of the same curve with its first or its last control
/// point moved by `shift`. It bounds the distance between the two curves themselves too.
///
/// With `n` the degree, the moved curve is `c(t) + shift t^n` (`(1 - t)^n` for the first point),
/// and its derivative differs from `c'` by a vector along `shift` of at most `n |shift|`. The unit
/// normals differ by the angle `a` between the two derivatives, where `sin a` is at most
/// `n |c' x shift|` over the product of the two speeds. `|c' x shift|` is at most the largest
/// `|q x shift|` over the control vectors `q` of `c'`. The slowest speed of `c'` is at least the
/// smallest component `s` of a `q` along the chord, and that of the moved curve `s - n |shift|`.
/// The parallel curves are then at most `|shift| + |distance| 2 sin(a / 2)` apart. The angle is
/// acute, as `n |shift|` is less than `s / 2`, and `2 sin(a / 2) = sin a / cos(a / 2)` is at most
/// `1.01 sin a` while `sin a <= 0.2`.
///
/// `None` when that gives no bound: fewer than two or non-finite control points, a derivative with
/// a control vector that does not advance along the chord (a turn too far, or an end without
/// speed), a shift that is not small beside the speed, or numbers too large to multiply.
pub fn moved_end_error(controls: &[Vec2], shift: Vec2, distance: f64) -> Option<f64> {
    if !shift.is_finite() || !controls.iter().all(|p| p.is_finite()) {
        return None;
    }
    let (first, last) = (controls.first()?, controls.last()?);
    let n = controls.len().checked_sub(1).filter(|n| *n > 0)? as f64;
    let chord = (*last - *first).normalized()?;
    let mut slowest = f64::INFINITY;
    let mut across = 0.0_f64;
    for pair in controls.windows(2) {
        let [a, b] = pair else { return None };
        let q = (*b - *a) * n;
        slowest = slowest.min(q.dot(chord));
        across = across.max(q.cross(shift).abs() * n);
    }
    let moved = shift.len();
    if !(slowest > 0.0 && n * moved < 0.5 * slowest) {
        return None;
    }
    let speeds = slowest * (slowest - n * moved);
    let sine = across / speeds;
    let error = moved + distance.abs() * 1.01 * sine;
    (speeds.is_finite() && sine <= 0.2 && error.is_finite()).then_some(error)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    /// The point at `t` of the parallel curve at `d` of a cubic, from its Bernstein form.
    fn parallel(p: &[Vec2; 4], t: f64, d: f64) -> Vec2 {
        let s = 1.0 - t;
        let at = p[0] * (s * s * s)
            + p[1] * (3.0 * s * s * t)
            + p[2] * (3.0 * s * t * t)
            + p[3] * (t * t * t);
        let v = (p[1] - p[0]) * (s * s) + (p[2] - p[1]) * (2.0 * s * t) + (p[3] - p[2]) * (t * t);
        at + v.normalized().unwrap().perp() * d
    }

    #[test]
    fn the_parallel_curve_moves_no_more_than_the_bound() {
        let cubic = [(0.0, 0.0), (1.0, 0.4), (2.0, 0.4), (3.0, -0.2)].map(|(x, y)| Vec2::new(x, y));
        for shift in [(1e-4, 0.0), (0.0, 1e-4), (-3e-3, 2e-3), (0.0, 0.0)] {
            let shift = Vec2::new(shift.0, shift.1);
            for d in [0.0, 0.5, -2.0, 40.0] {
                let bound = moved_end_error(&cubic, shift, d).unwrap();
                // Moving an end moves the curve there by the whole shift.
                assert!(bound >= shift.len());
                for end in [0, 3] {
                    let mut moved = cubic;
                    moved[end] += shift;
                    for k in 0..=200 {
                        let t = f64::from(k) / 200.0;
                        let apart = parallel(&cubic, t, d).dist(parallel(&moved, t, d));
                        assert!(
                            apart <= bound + 1e-12,
                            "{shift:?}, {d}, {end}, {t}: {apart} > {bound}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn a_curve_without_a_bound_gives_none() {
        let v = |points: &[(f64, f64)]| {
            points
                .iter()
                .map(|(x, y)| Vec2::new(*x, *y))
                .collect::<Vec<_>>()
        };
        let small = Vec2::new(1e-6, 0.0);
        for controls in [
            v(&[]),
            v(&[(0.0, 0.0)]),
            v(&[(0.0, 0.0), (0.0, 0.0)]),
            // No speed at the start.
            v(&[(0.0, 0.0), (0.0, 0.0), (1.0, 1.0), (2.0, 0.0)]),
            // It turns back.
            v(&[(0.0, 0.0), (2.0, 0.0), (1.0, 1.0), (3.0, 1.0)]),
            v(&[(0.0, 0.0), (f64::NAN, 0.0), (2.0, 0.0)]),
        ] {
            assert_eq!(moved_end_error(&controls, small, 1.0), None, "{controls:?}");
        }
        let line = v(&[(0.0, 0.0), (1.0, 0.0)]);
        assert_eq!(moved_end_error(&line, Vec2::new(0.6, 0.0), 1.0), None);
        assert_eq!(
            moved_end_error(&line, Vec2::new(f64::INFINITY, 0.0), 1.0),
            None
        );
        assert_eq!(moved_end_error(&line, small, f64::INFINITY), None);
        // The product of the speeds is out of range, which would read as no turn at all.
        let long = v(&[(0.0, 0.0), (1e160, 0.0)]);
        assert_eq!(moved_end_error(&long, Vec2::new(0.0, 1e-4), 1e160), None);
    }
}
