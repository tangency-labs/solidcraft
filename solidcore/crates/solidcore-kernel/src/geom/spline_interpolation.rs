//! Clamped global interpolation using averaged knots and a pivoted linear solve: the neutral
//! `solidcore-nurbs`' (moved there unchanged), with its refusal as this kernel's `SolidError`.
//! The NURBS Book, algorithm A9.1.

use super::spline_space::{contract, tensor_fit, Interpolant, Space};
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

/// The end tangent of the cubic interpolant of `points`, at the first of `parameters`.
pub fn cubic_start_tangent(parameters: &[f64], points: &[Vec3]) -> Result<Vec3> {
    let points = points.iter().map(|p| p.to_array()).collect::<Vec<_>>();
    let fit = curve(parameters, &points, 3)?;
    let controls = fit.controls.into_iter().map(Vec3::from).collect::<Vec<_>>();
    let space = Space::new(3, fit.knots)?;
    space.eval(&controls, space.domain()[0], 1)
}

/// Where each axis of [`cubic_tensor_with_end_tangents`] gains a knot inside its first and last
/// span, as a fraction of the span from the end: near it, a tangent bends only its corner.
const END_TANGENT_KNOT: f64 = 0.1;

/// [`cubic_tensor`] with prescribed end tangents of the boundary curves at chosen corners,
/// `(u, v)` = (0, 0), (1, 0), (1, 1), (0, 1) in that order: `tangents[c][0]` towards the next
/// corner, `tangents[c][1]` towards the previous one, each for a parameter that grows away from
/// corner `c`.
///
/// Every sample is still interpolated. The two controls an axis gains take the end slopes: the
/// prescribed ones, and the plain interpolant's where none is. So a boundary curve depends only
/// on the samples and tangents along it, and grids that share those share the curve.
pub fn cubic_tensor_with_end_tangents(
    samples: &[Vec3],
    parameters: &[f64],
    tangents: &[[Option<Vec3>; 2]; 4],
) -> Result<Interpolated<3>> {
    let plain = cubic_tensor(samples, parameters)?;
    if tangents.iter().flatten().all(Option::is_none) {
        return Ok(plain);
    }
    let n = parameters.len();
    let along_u = |v: usize| plain.controls.iter().skip(v * n).take(n);
    let net: Vec<Vec<Vec3>> = (0..n)
        .map(|v| along_u(v).copied().map(Vec3::from).collect())
        .collect();
    let space = Space::new(3, plain.knots)?;
    let inset = |end: f64, inner: usize| {
        let inner = space.knots().get(inner).copied().unwrap_or(end);
        end + END_TANGENT_KNOT * (inner - end)
    };
    let [a, b] = space.domain();
    let refined = space.refined(&[inset(a, 4), inset(b, n - 1)])?;
    let hermite = Interpolant::complete(refined, parameters)?;
    let rows = hermite
        .conds()
        .iter()
        .map(|c| space.basis(c.t, c.der))
        .collect::<Result<Vec<_>>>()?;
    // The conditions of an axis: the stations, then the slopes at its start and end.
    let (last, start, end) = (n - 1, n, n + 1);
    let slopes = [
        (start, 0, 1.0),
        (0, start, 1.0),
        (last, start, 1.0),
        (end, 0, -1.0),
        (end, last, -1.0),
        (last, end, -1.0),
        (0, end, -1.0),
        (start, last, 1.0),
    ];
    let datum = |u: usize, v: usize| {
        if u < n && v < n {
            return samples.get(u * n + v).copied().unwrap_or(Vec3::ZERO);
        }
        let prescribed = slopes
            .iter()
            .zip(tangents.iter().flatten())
            .find_map(|(&(a, b, sign), t)| t.filter(|_| (a, b) == (u, v)).map(|t| t * sign));
        prescribed.unwrap_or_else(|| {
            let along = rows.get(v).zip(rows.get(u));
            along.map_or(Vec3::ZERO, |(v, u)| contract(&net, v, u))
        })
    };
    let fitted = tensor_fit(&hermite, &hermite, datum)?;
    let controls = (0..n + 2)
        .flat_map(|v| fitted.iter().filter_map(move |across| across.get(v)))
        .map(|p| p.to_array())
        .collect();
    Ok(Interpolated {
        knots: hermite.space().knots().to_vec(),
        controls,
    })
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

    #[test]
    fn prescribed_corner_tangents_are_taken_and_the_rest_stays_the_plain_fit() {
        let stations = [0.0, 0.125, 0.25, 0.5, 0.75, 0.875, 1.0];
        let samples: Vec<Vec3> = stations
            .iter()
            .flat_map(|&u| stations.map(|v| Vec3::new(u + 0.1 * v * v, v, u * u * u * u - v * u)))
            .collect();
        let eval = |fit: &Interpolated<3>, [u, v]: [(f64, usize); 2]| {
            let space = Space::new(3, fit.knots.clone()).unwrap();
            let points: Vec<Vec3> = fit.controls.iter().copied().map(Vec3::from).collect();
            let net: Vec<Vec<Vec3>> = points.chunks(space.count()).map(<[_]>::to_vec).collect();
            let row = |(t, der)| space.basis(t, der).unwrap();
            contract(&net, &row(v), &row(u))
        };
        let plain = cubic_tensor(&samples, &stations).unwrap();
        let none = cubic_tensor_with_end_tangents(&samples, &stations, &[[None; 2]; 4]).unwrap();
        assert_eq!(
            (none.knots, none.controls),
            (plain.knots.clone(), plain.controls.clone())
        );
        // Each corner with the parameter and the sign of its way to the next corner; the way to
        // the previous one is the other parameter's.
        let corners = [
            ([0.0, 0.0], 0, [1.0, 1.0]),
            ([1.0, 0.0], 1, [1.0, -1.0]),
            ([1.0, 1.0], 0, [-1.0, -1.0]),
            ([0.0, 1.0], 1, [-1.0, 1.0]),
        ];
        for (c, ([u, v], next, signs)) in corners.into_iter().enumerate() {
            for (way, sign) in signs.into_iter().enumerate() {
                let t = Vec3::new(0.7, -0.2, 0.4);
                let mut tangents = [[None; 2]; 4];
                tangents[c][way] = Some(t);
                let fit = cubic_tensor_with_end_tangents(&samples, &stations, &tangents).unwrap();
                for (i, &a) in stations.iter().enumerate() {
                    for (j, &b) in stations.iter().enumerate() {
                        let p = eval(&fit, [(a, 0), (b, 0)]);
                        assert!(p.distance(samples[i * stations.len() + j]) < 1e-13);
                    }
                }
                let along_u = (next == 0) == (way == 0);
                let [du, dv] = [[(u, 1), (v, 0)], [(u, 0), (v, 1)]];
                let (set, kept) = if along_u { (du, dv) } else { (dv, du) };
                assert!(
                    (eval(&fit, set) * sign).distance(t) < 1e-12,
                    "corner {c} {way}"
                );
                assert!(eval(&fit, kept).distance(eval(&plain, kept)) < 1e-12);
            }
        }
        // The plain boundary's own tangent.
        let boundary: Vec<Vec3> = samples.iter().step_by(stations.len()).copied().collect();
        let start = cubic_start_tangent(&stations, &boundary).unwrap();
        assert!(start.distance(eval(&plain, [(0.0, 1), (0.0, 0)])) < 1e-13);
    }
}
