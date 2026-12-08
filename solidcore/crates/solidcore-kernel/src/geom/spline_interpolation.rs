//! Clamped global interpolation using averaged knots and a pivoted linear solve: the neutral
//! `cad-nurbs`' (moved there unchanged), with its refusal as this kernel's `SolidError`.
//! The NURBS Book, algorithm A9.1.

use super::spline_space::{contract, tensor_fit, Interpolant, Space};
use crate::{Result, SolidError, Vec3};

pub use cad_nurbs::interpolation::Interpolated;

fn invalid(error: cad_nurbs::interpolation::Invalid) -> SolidError {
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
    cad_nurbs::interpolation::curve(parameters, points, degree).map_err(invalid)
}

/// Cubic interpolation of a complete square grid with the same knots on both
/// axes. Samples are V-fast; the returned controls are U-fast.
pub fn cubic_tensor(samples: &[Vec3], parameters: &[f64]) -> Result<Interpolated<3>> {
    cad_nurbs::interpolation::cubic_tensor(samples, parameters, |s| s.to_array()).map_err(invalid)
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
