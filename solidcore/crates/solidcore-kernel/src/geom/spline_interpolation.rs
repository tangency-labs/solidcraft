//! Clamped global interpolation using averaged knots and a pivoted linear solve: the neutral
//! `solidcore-nurbs`' (moved there unchanged), with its refusal as this kernel's `SolidError`.
//! The NURBS Book, algorithm A9.1.

use crate::{Result, SolidError, Vec3};

pub use solidcore_nurbs::interpolation::Interpolated;

fn invalid(error: solidcore_nurbs::interpolation::Invalid) -> SolidError {
    SolidError::InvalidInput {
        operation: "spline interpolation",
        reason: error.reason(),
    }
}

/// Interpolate finite samples at strictly increasing parameters. The dense
/// solve is limited to 1,024 stations and at most 4,096 values per station.
pub fn curve<const N: usize>(
    parameters: &[f64],
    points: &[[f64; N]],
    degree: usize,
) -> Result<Interpolated<N>> {
    solidcore_nurbs::interpolation::curve(parameters, points, degree).map_err(invalid)
}

/// Interpolate a closed sequence, back at `points[0]` at the last parameter, its first
/// `degree - 1` derivatives equal at its two ends (`solidcore_nurbs::interpolation::closed_curve`).
pub fn closed_curve<const N: usize>(
    parameters: &[f64],
    points: &[[f64; N]],
    degree: usize,
) -> Result<Interpolated<N>> {
    solidcore_nurbs::interpolation::closed_curve(parameters, points, degree).map_err(invalid)
}

/// Cubic interpolation of a complete square grid with the same knots on both
/// axes. Samples are V-fast; the returned controls are U-fast.
pub fn cubic_tensor(samples: &[Vec3], parameters: &[f64]) -> Result<Interpolated<3>> {
    solidcore_nurbs::interpolation::cubic_tensor(samples, parameters, |s| s.to_array())
        .map_err(invalid)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::eval::plan::{basis_ders, span_of};
    use crate::math::det;

    /// The derivative of a fitted curve: a spline of one degree less on the inner knots
    /// (The NURBS Book eq. 3.8).
    fn derivative(fit: &Interpolated<2>, degree: usize) -> Interpolated<2> {
        let k = &fit.knots;
        let controls = fit
            .controls
            .windows(2)
            .enumerate()
            .map(|(i, w)| {
                let f = degree as f64 / (k[i + degree + 1] - k[i + 1]);
                [f * (w[1][0] - w[0][0]), f * (w[1][1] - w[0][1])]
            })
            .collect();
        Interpolated {
            knots: k[1..k.len() - 1].to_vec(),
            controls,
        }
    }

    /// The point and first derivative of a fitted curve at `t`.
    fn jet(fit: &Interpolated<2>, degree: usize, t: f64) -> [[f64; 2]; 2] {
        let span = span_of(&fit.knots, degree, fit.controls.len(), t);
        let [values, slopes] = basis_ders(&fit.knots, span, degree, t).unwrap();
        let mut out = [[0.0; 2]; 2];
        for j in 0..=degree {
            let c = fit.controls[span - degree + j];
            for x in 0..2 {
                out[0][x] += values[j] * c[x];
                out[1][x] += slopes[j] * c[x];
            }
        }
        out
    }

    #[test]
    fn a_closed_fit_continues_itself_across_its_seam() {
        // Nine points round a unit circle at uneven parameters, closed at 1. The open fit of
        // the same ten points (the first repeated) leaves and returns at different slopes; the
        // closed one starts and ends on the same control point and holds the first two
        // derivatives equal at its two ends as equations, so they differ only by the rounding
        // of a solve of ten unknowns (the derivatives are of size up to 40 here; held to 1e-9,
        // where the open fit's first derivatives differ by more than 1e-3). The same points on
        // parameters 4e8 times as long fit the same way.
        let tau = std::f64::consts::TAU;
        let unit = [0.0, 0.09, 0.2, 0.33, 0.41, 0.55, 0.62, 0.78, 0.9, 1.0];
        let points: Vec<[f64; 2]> = unit[..9]
            .iter()
            .map(|t| [det::cos(tau * t), det::sin(tau * t)])
            .collect();
        for scale in [1.0, 4e8] {
            let parameters = unit.map(|t| t * scale);
            let fit = closed_curve(&parameters, &points, 3).unwrap();
            assert_eq!(fit.controls.len(), 12);
            assert_eq!(fit.controls[0], points[0]);
            assert_eq!(fit.controls[11], points[0]);
            for (t, p) in parameters.iter().zip(points.iter().chain([&points[0]])) {
                let at = jet(&fit, 3, *t)[0];
                assert!(
                    det::hypot(at[0] - p[0], at[1] - p[1]) < 1e-12,
                    "{scale}, {t}: {at:?} not {p:?}"
                );
            }
            let slope = derivative(&fit, 3);
            let ends = |t: f64| [jet(&fit, 3, t)[1], jet(&slope, 2, t)[1]];
            let (start, end) = (ends(0.0), ends(scale));
            for k in 0..2 {
                // derivative k + 1, in the parameter's unit: scaled back to [0, 1]
                let size = if k == 0 { scale } else { scale * scale };
                let gap = det::hypot(start[k][0] - end[k][0], start[k][1] - end[k][1]) * size;
                assert!(
                    gap < 1e-9,
                    "{scale}: derivative {}: {:?} at the start, {:?} at the end",
                    k + 1,
                    start[k],
                    end[k]
                );
            }
        }
        let mut repeated = points.clone();
        repeated.push(points[0]);
        let open = curve(&unit, &repeated, 3).unwrap();
        let (open_start, open_end) = (jet(&open, 3, 0.0)[1], jet(&open, 3, 1.0)[1]);
        assert!(det::hypot(open_start[0] - open_end[0], open_start[1] - open_end[1]) > 1e-3);
        // Refused: an even degree, a missing closing parameter, too few points.
        assert!(closed_curve(&unit, &points, 2).is_err());
        assert!(closed_curve(&unit[..9], &points, 3).is_err());
        assert!(closed_curve(&[0.0, 1.0], &points[..1], 3).is_err());
    }
}
