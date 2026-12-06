//! Clamped global interpolation using averaged knots and a pivoted linear solve, and its
//! closed form, which continues itself across its seam.
//! The same operator fits curve coordinates and tensor rows. See Piegl and Tiller,
//! The NURBS Book, algorithm A9.1.

use crate::eval::plan::basis::basis_derivatives;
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
/// with its interior knots at the inner parameters and its first `degree - 1` derivatives
/// equal at its two ends. It continues itself across the seam as across each inner knot:
/// the periodic spline through the points, which an open fit of the same points (free at
/// both ends) is not, its two ends then meeting at an angle. An even degree is refused: on
/// evenly spaced parameters its periodic system is singular for an even count of points.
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
    {
        return Err(invalid(
            "a closed fit needs an odd bounded degree, 2 to 1,023 points and one finite increasing parameter more",
        ));
    }
    let (first, last) = match (parameters.first(), parameters.last()) {
        (Some(&first), Some(&last)) => (first, last),
        _ => return Err(invalid("missing closed interpolation parameters")),
    };
    let count = m + degree;
    let mut knots = vec![first; degree + 1];
    knots.extend(parameters.iter().skip(1).take(m - 1));
    knots.extend(std::iter::repeat_n(last, degree + 1));
    // Each function alive at `t` with its derivatives up to `degree - 1`, written into a row.
    let ders = |t: f64| -> Result<Vec<Vec<f64>>> {
        let (start, alive) = basis_derivatives(&knots, degree, count, t, degree - 1)
            .ok_or_else(|| invalid("cannot evaluate closed interpolation basis"))?;
        let mut rows = vec![vec![0.0; count]; degree];
        for (j, function) in alive.iter().enumerate() {
            for (row, value) in rows.iter_mut().zip(function) {
                *row.get_mut(start + j)
                    .ok_or_else(|| invalid("closed interpolation basis out of range"))? = *value;
            }
        }
        Ok(rows)
    };
    let mut rows = Vec::with_capacity(count);
    for &t in parameters {
        let mut at = ders(t)?;
        rows.push(std::mem::take(
            at.first_mut()
                .ok_or_else(|| invalid("missing closed interpolation row"))?,
        ));
    }
    // Derivative k at the start minus derivative k at the end: zero for k = 1 .. degree - 1.
    let (start, end) = (ders(first)?, ders(last)?);
    for (a, b) in start.iter().zip(&end).skip(1) {
        rows.push(a.iter().zip(b).map(|(x, y)| x - y).collect());
    }
    let mut values = points.to_vec();
    values.push(
        *points
            .first()
            .ok_or_else(|| invalid("missing first closed interpolation point"))?,
    );
    values.extend(std::iter::repeat_n([0.0; N], degree - 1));
    let system = System { knots, rows };
    let controls = system.solve(&values)?;
    Ok(Interpolated {
        knots: system.knots,
        controls,
    })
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

    /// The point and derivatives up to `order` of a fitted curve at `t`.
    fn jet(fit: &Interpolated<2>, degree: usize, t: f64, order: usize) -> Vec<[f64; 2]> {
        let (start, alive) =
            basis_derivatives(&fit.knots, degree, fit.controls.len(), t, order).unwrap();
        let mut out = vec![[0.0; 2]; order + 1];
        for (j, function) in alive.iter().enumerate() {
            let c = fit.controls[start + j];
            for (o, value) in out.iter_mut().zip(function) {
                o[0] += value * c[0];
                o[1] += value * c[1];
            }
        }
        out
    }

    #[test]
    fn a_closed_fit_continues_itself_across_its_seam() {
        // Nine points round a unit circle at uneven parameters, closed at 1. The open fit of
        // the same ten points (the first repeated) leaves and returns at different slopes; the
        // closed one holds the first two derivatives equal at its two ends, as equations, so
        // they differ only by the solve's rounding (operands of size up to 1e3 here, 1e-12
        // is a thousand units of their last place).
        let parameters = [0.0, 0.09, 0.2, 0.33, 0.41, 0.55, 0.62, 0.78, 0.9, 1.0];
        let tau = std::f64::consts::TAU;
        let points: Vec<[f64; 2]> = parameters[..9]
            .iter()
            .map(|t| [(tau * t).cos(), (tau * t).sin()])
            .collect();
        let fit = closed_curve(&parameters, &points, 3).unwrap();
        assert_eq!(fit.controls.len(), 12);
        for (t, p) in parameters.iter().zip(points.iter().chain([&points[0]])) {
            let at = jet(&fit, 3, *t, 0)[0];
            assert!(
                (at[0] - p[0]).hypot(at[1] - p[1]) < 1e-12,
                "{t}: {at:?} not {p:?}"
            );
        }
        let (start, end) = (jet(&fit, 3, 0.0, 2), jet(&fit, 3, 1.0, 2));
        for k in 1..=2 {
            let gap = (start[k][0] - end[k][0]).hypot(start[k][1] - end[k][1]);
            assert!(
                gap < 1e-12,
                "derivative {k}: {:?} at the start, {:?} at the end",
                start[k],
                end[k]
            );
        }
        let mut repeated = points.clone();
        repeated.push(points[0]);
        let open = curve(&parameters, &repeated, 3).unwrap();
        let (open_start, open_end) = (jet(&open, 3, 0.0, 1)[1], jet(&open, 3, 1.0, 1)[1]);
        assert!((open_start[0] - open_end[0]).hypot(open_start[1] - open_end[1]) > 1e-3);
        // Refused: an even degree, a missing closing parameter, too few points.
        assert!(closed_curve(&parameters, &points, 2).is_err());
        assert!(closed_curve(&parameters[..9], &points, 3).is_err());
        assert!(closed_curve(&[0.0, 1.0], &points[..1], 3).is_err());
    }
}
