//! Clamped global interpolation using averaged knots and a pivoted linear solve, and its
//! closed form, which continues itself across its seam.
//! The same operator fits curve coordinates and tensor rows. See Piegl and Tiller,
//! The NURBS Book, algorithm A9.1.

use crate::eval::plan::{basis_ders, span_of, MAX_SPLINE_DEGREE};
use crate::{Result, SolidError, Vec3};

fn invalid(reason: &'static str) -> SolidError {
    SolidError::InvalidInput {
        operation: "spline interpolation",
        reason,
    }
}

/// Knot vector and fitted spline controls, in parameter order.
pub struct Interpolated<const N: usize> {
    /// Clamped knot vector.
    pub knots: Vec<f64>,
    /// Interpolating controls.
    pub controls: Vec<[f64; N]>,
}

/// Interpolate finite samples at strictly increasing parameters. The dense
/// solve is limited to 1,024 stations and at most 4,096 values per station.
pub fn curve<const N: usize>(
    parameters: &[f64],
    points: &[[f64; N]],
    degree: usize,
) -> Result<Interpolated<N>> {
    let system = System::new(parameters, degree)?;
    let controls = system.solve(points)?;
    Ok(Interpolated {
        knots: system.knots,
        controls,
    })
}

/// Interpolate a closed sequence: `points[i]` at `parameters[i]`, and `points[0]` again at
/// the last parameter (one parameter more than points), by a clamped spline of odd `degree`
/// with its interior knots at the inner parameters, its first and last control points both
/// exactly `points[0]`, and its first `degree - 1` derivatives equal at its two ends. It
/// continues itself across the seam as across each inner knot: the periodic spline through
/// the points (de Boor, A Practical Guide to Splines, periodic spline interpolation), which an
/// open fit of the same points (free at both ends) is not, its two ends then meeting at an
/// angle. An even degree is refused: on evenly spaced parameters its periodic system is
/// singular for an even count of points.
pub fn closed_curve<const N: usize>(
    parameters: &[f64],
    points: &[[f64; N]],
    degree: usize,
) -> Result<Interpolated<N>> {
    let m = points.len();
    if degree % 2 == 0
        || !(1..=MAX_SPLINE_DEGREE).contains(&degree)
        || !(2..=1023).contains(&m)
        || parameters.len() != m + 1
        || parameters.iter().any(|t| !t.is_finite())
        || parameters
            .windows(2)
            .any(|pair| matches!(pair, [a, b] if a >= b))
        || points.iter().flatten().any(|x| !x.is_finite())
    {
        return Err(invalid(
            "a closed fit needs an odd bounded degree, 2 to 1,023 finite points and one finite increasing parameter more",
        ));
    }
    let (Some(&first), Some(&last), Some(&seam)) =
        (parameters.first(), parameters.last(), points.first())
    else {
        return Err(invalid("missing closed interpolation input"));
    };
    let count = m + degree;
    let mut knots = vec![first; degree + 1];
    knots.extend(parameters.iter().skip(1).take(m - 1));
    knots.extend(std::iter::repeat_n(last, degree + 1));
    let knot = |i: usize| {
        knots
            .get(i)
            .copied()
            .ok_or_else(|| invalid("missing closed interpolation knot"))
    };
    // Every row is over all `count` controls. The value rows at the inner parameters.
    let mut rows: Vec<Vec<f64>> = Vec::new();
    for &t in parameters.iter().skip(1).take(m - 1) {
        let span = span_of(&knots, degree, count, t);
        let [basis, _] = basis_ders(&knots, span, degree, t)
            .ok_or_else(|| invalid("cannot evaluate closed interpolation basis"))?;
        let mut row = vec![0.0; count];
        for (x, value) in row
            .iter_mut()
            .skip(span.saturating_sub(degree))
            .zip(basis.into_iter().take(degree + 1))
        {
            *x = value;
        }
        rows.push(row);
    }
    // The k-th derivative at each end, k = 1 .. degree - 1: the first and last control points
    // of the k-th derivative curve (The NURBS Book eq. 3.8), which a clamped spline takes at
    // its ends, built from the `degree` controls at that end. Each row is scaled by the mean
    // parameter step to the k (its right-hand side is zero), so its size is that of a value
    // row whatever the parameters' scale.
    let step = (last - first) / m as f64;
    let ends = |from: usize| -> Result<Vec<Vec<Vec<f64>>>> {
        let mut q: Vec<Vec<f64>> = (0..degree)
            .map(|j| {
                let mut row = vec![0.0; count];
                if let Some(x) = row.get_mut(from + j) {
                    *x = 1.0;
                }
                row
            })
            .collect();
        let mut out = Vec::new();
        let mut power = 1.0;
        for k in 1..degree {
            power *= step;
            let mut next = Vec::new();
            for (j, pair) in q.windows(2).enumerate() {
                let i = from + j;
                let width = knot(i + degree + 1)? - knot(i + k)?;
                if width <= 0.0 {
                    return Err(invalid("closed interpolation knots do not advance"));
                }
                let f = (degree - k + 1) as f64 / width * power;
                if let [lower, upper] = pair {
                    next.push(upper.iter().zip(lower).map(|(u, l)| f * (u - l)).collect());
                }
            }
            q = next;
            out.push(q.clone());
        }
        Ok(out)
    };
    let (start, end) = (ends(0)?, ends(count - degree)?);
    for (at_start, at_end) in start.iter().zip(&end) {
        if let (Some(a), Some(b)) = (at_start.first(), at_end.last()) {
            rows.push(a.iter().zip(b).map(|(x, y)| x - y).collect());
        }
    }
    // The end controls are `seam` itself: their columns go to the right-hand side, and the
    // inner controls are solved for.
    let mut values = points.iter().skip(1).copied().collect::<Vec<_>>();
    values.extend(std::iter::repeat_n([0.0; N], degree - 1));
    let mut inner = Vec::new();
    for (row, value) in rows.iter().zip(values.iter_mut()) {
        let known = row.first().copied().unwrap_or(0.0) + row.last().copied().unwrap_or(0.0);
        for (v, s) in value.iter_mut().zip(seam) {
            *v -= known * s;
        }
        inner.push(
            row.iter()
                .skip(1)
                .take(count - 2)
                .copied()
                .collect::<Vec<f64>>(),
        );
    }
    let solved = System {
        knots: Vec::new(),
        rows: inner,
    }
    .solve(&values)?;
    let mut controls = vec![seam];
    controls.extend(solved);
    controls.push(seam);
    Ok(Interpolated { knots, controls })
}

/// Cubic interpolation of a complete square grid with the same knots on both
/// axes. Samples are V-fast; the returned controls are U-fast.
pub fn cubic_tensor(samples: &[Vec3], parameters: &[f64]) -> Result<Interpolated<3>> {
    let n = parameters.len();
    if !(4..=65).contains(&n) || samples.len() != n * n {
        return Err(invalid(
            "a cubic tensor fit requires a complete bounded grid",
        ));
    }
    let system = System::new(parameters, 3)?;
    let mut first = vec![[0.0; 3]; n * n];
    let mut row = vec![[0.0; 3]; n];
    for v in 0..n {
        for (u, dst) in row.iter_mut().enumerate() {
            *dst = samples
                .get(u * n + v)
                .ok_or_else(|| invalid("missing interpolation sample"))?
                .to_array();
        }
        for (u, point) in system.solve(&row)?.into_iter().enumerate() {
            *first
                .get_mut(u * n + v)
                .ok_or_else(|| invalid("missing fitted row"))? = point;
        }
    }
    let mut controls = vec![[0.0; 3]; n * n];
    for (u, source) in first.chunks_exact(n).enumerate() {
        for (v, point) in system.solve(source)?.into_iter().enumerate() {
            *controls
                .get_mut(v * n + u)
                .ok_or_else(|| invalid("missing fitted column"))? = point;
        }
    }
    Ok(Interpolated {
        knots: system.knots,
        controls,
    })
}

struct System {
    knots: Vec<f64>,
    rows: Vec<Vec<f64>>,
}

impl System {
    fn new(parameters: &[f64], degree: usize) -> Result<Self> {
        let n = parameters.len();
        if !(1..=MAX_SPLINE_DEGREE).contains(&degree)
            || n <= degree
            || n > 1024
            || parameters.iter().any(|t| !t.is_finite())
            || parameters
                .windows(2)
                .any(|pair| matches!(pair, [a, b] if a >= b))
        {
            return Err(invalid(
                "the parameters must be finite and increasing with a bounded spline degree and count",
            ));
        }
        let first = *parameters
            .first()
            .ok_or_else(|| invalid("missing first interpolation parameter"))?;
        let last = *parameters
            .last()
            .ok_or_else(|| invalid("missing last interpolation parameter"))?;
        let mut knots = vec![first; degree + 1];
        for window in parameters.windows(degree).skip(1).take(n - degree - 1) {
            knots.push(window.iter().sum::<f64>() / degree as f64);
        }
        knots.extend(std::iter::repeat_n(last, degree + 1));
        if knots.iter().any(|v| !v.is_finite()) {
            return Err(invalid("averaging interpolation knots overflowed"));
        }
        let mut rows = vec![vec![0.0; n]; n];
        for (row, &t) in rows.iter_mut().zip(parameters) {
            let span = span_of(&knots, degree, n, t);
            let [basis, _] = basis_ders(&knots, span, degree, t)
                .ok_or_else(|| invalid("cannot evaluate interpolation basis"))?;
            for (x, value) in row
                .iter_mut()
                .skip(span.saturating_sub(degree))
                .zip(basis.into_iter().take(degree + 1))
            {
                *x = value;
            }
        }
        Ok(Self { knots, rows })
    }

    fn solve<const N: usize>(&self, points: &[[f64; N]]) -> Result<Vec<[f64; N]>> {
        let n = self.rows.len();
        if points.len() != n
            || !(1..=4096).contains(&N)
            || n.saturating_mul(N) > 1_048_576
            || points.iter().flatten().any(|x| !x.is_finite())
        {
            return Err(invalid(
                "interpolation requires bounded finite data at each parameter",
            ));
        }
        let mut a = self.rows.clone();
        let mut q = points.to_vec();
        for col in 0..n {
            let pivot = a
                .iter()
                .enumerate()
                .skip(col)
                .filter_map(|(i, row)| Some((i, row.get(col)?.abs())))
                .max_by(|x, y| x.1.total_cmp(&y.1))
                .filter(|(_, size)| *size > 1e-14)
                .ok_or_else(|| invalid("singular interpolation system"))?
                .0;
            a.swap(col, pivot);
            q.swap(col, pivot);
            let row = a
                .get(col)
                .ok_or_else(|| invalid("missing pivot row"))?
                .clone();
            let rhs = *q.get(col).ok_or_else(|| invalid("missing pivot sample"))?;
            let divisor = *row
                .get(col)
                .ok_or_else(|| invalid("missing pivot coefficient"))?;
            for (target, sample) in a.iter_mut().zip(&mut q).skip(col + 1) {
                let factor = *target
                    .get(col)
                    .ok_or_else(|| invalid("missing interpolation coefficient"))?
                    / divisor;
                if factor != 0.0 {
                    for (x, p) in target.iter_mut().zip(&row).skip(col) {
                        *x -= factor * p;
                    }
                    for (x, p) in sample.iter_mut().zip(rhs) {
                        *x -= factor * p;
                    }
                }
            }
        }
        let mut controls = vec![[0.0; N]; n];
        for (r, (row, mut value)) in a.iter().zip(q).enumerate().rev() {
            for (coefficient, point) in row.iter().zip(&controls).skip(r + 1) {
                for (x, p) in value.iter_mut().zip(point) {
                    *x -= coefficient * p;
                }
            }
            let divisor = *row
                .get(r)
                .ok_or_else(|| invalid("missing interpolation diagonal"))?;
            *controls
                .get_mut(r)
                .ok_or_else(|| invalid("missing interpolated control"))? =
                value.map(|x| x / divisor);
        }
        if controls.iter().flatten().any(|x| !x.is_finite()) {
            return Err(invalid("interpolation did not give finite control points"));
        }
        Ok(controls)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::det;

    #[test]
    fn cubic_tensor_reproduces_an_affine_patch_and_keeps_axis_order() {
        let parameter = [0.0, 0.25, 0.75, 1.0];
        let p = |u: f64, v: f64| Vec3::new(u, 2.0 * v, 3.0 * u - v);
        let samples: Vec<_> = parameter
            .into_iter()
            .flat_map(|u| parameter.map(|v| p(u, v)))
            .collect();
        let fit = cubic_tensor(&samples, &parameter).unwrap();
        assert_eq!(fit.knots, [0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0]);
        for (i, control) in fit.controls.into_iter().enumerate() {
            assert!(
                (Vec3::from(control) - p((i % 4) as f64 / 3.0, (i / 4) as f64 / 3.0)).length()
                    < 1e-12
            );
        }
        assert!(curve(&[0.0, 0.0, 1.0], &[[0.0]; 3], 2).is_err());
    }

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
