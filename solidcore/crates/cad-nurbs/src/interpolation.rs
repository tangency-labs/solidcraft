//! Clamped global interpolation using averaged knots and a pivoted linear solve.
//! The same operator fits curve coordinates and tensor rows. See Piegl and Tiller,
//! The NURBS Book, algorithm A9.1.

//!
//! Moved from solidcore's `geom::spline_interpolation`, which wraps these and turns [`Invalid`]
//! into its `SolidError::InvalidInput` for the operation `spline interpolation`; the arithmetic is
//! unchanged.

use crate::{basis_ders, span_of, MAX_SPLINE_DEGREE};

/// Why an interpolation is refused: the reason, in the words the kernel's `SolidError` gave.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Invalid(pub &'static str);

impl Invalid {
    /// What was wrong with the input.
    #[must_use]
    pub fn reason(self) -> &'static str {
        self.0
    }
}

/// The kernel's words for it (`SolidError::InvalidInput` of the operation `spline interpolation`).
impl std::fmt::Display for Invalid {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "spline interpolation: invalid input: {}", self.0)
    }
}

impl std::error::Error for Invalid {}

type Result<T> = std::result::Result<T, Invalid>;

fn invalid(reason: &'static str) -> Invalid {
    Invalid(reason)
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

/// Cubic interpolation of a complete square grid with the same knots on both
/// axes. Samples are V-fast; the returned controls are U-fast. `coordinates` reads a sample's
/// three coordinates.
pub fn cubic_tensor<S>(
    samples: &[S],
    parameters: &[f64],
    coordinates: impl Fn(&S) -> [f64; 3],
) -> Result<Interpolated<3>> {
    let n = parameters.len();
    if !(4..=65).contains(&n) || samples.len() != n * n {
        return Err(invalid(
            "a cubic tensor fit requires a complete bounded grid",
        ));
    }
    let system = System::new(parameters, 3)?;
    let data = samples.iter().map(coordinates).collect::<Vec<_>>();
    let controls = system.solve_tensor(&data)?;
    Ok(Interpolated {
        knots: system.knots,
        controls,
    })
}

/// Where the extra knot of a [`cubic_tensor_with_end_tangents`] axis lies inside
/// the first and last knot span, as a fraction of that span measured from the end.
/// The end slope's correction is confined to the neighbourhood of its corner: a tenth keeps it
/// within the first interpolation station of the Form root fits (#24961) without a sharp bend.
const END_TANGENT_KNOT: f64 = 0.1;

/// Derivatives of the cubic interpolant of `points` at its two ends, each with
/// respect to a parameter that grows from that end into the curve. The ends are
/// at the first and last of `parameters`.
pub fn cubic_end_tangents(parameters: &[f64], points: &[[f64; 3]]) -> Result<[[f64; 3]; 2]> {
    let system = System::new(parameters, 3)?;
    let controls = system.solve(points)?;
    let [start, end] = system.end_rows()?;
    let slope = |row: &[f64]| {
        let mut sum = [0.0; 3];
        for (w, c) in row.iter().zip(&controls) {
            for (s, x) in sum.iter_mut().zip(c) {
                *s += x * w;
            }
        }
        sum
    };
    Ok([slope(&start), slope(&end).map(|x: f64| -x)])
}

/// [`cubic_tensor`] with prescribed end tangents of the boundary curves at chosen
/// corners. The corners are `(u, v)` = (0, 0), (1, 0), (1, 1), (0, 1) in that order;
/// `tangents[c][0]` is the derivative of the boundary from corner `c` towards the
/// next corner, `tangents[c][1]` towards the previous one, each with respect to a
/// boundary parameter that grows away from corner `c` over the parameter range.
///
/// The surface still interpolates every sample. Each axis gains one knot inside
/// its first and last knot span, and the two extra controls take Hermite data: the
/// prescribed tangents, and for every other boundary datum (the cross-boundary
/// slopes at each station, the remaining end tangents and the corner twists) the
/// value of the plain interpolant, so without prescribed tangents the result is
/// the plain interpolant itself, refined. The map from samples and tangents to
/// controls stays linear, and a boundary curve depends only on the samples and
/// tangents along it, so neighbouring grids that share a boundary and its tangents
/// share the fitted curve.
pub fn cubic_tensor_with_end_tangents(
    samples: &[[f64; 3]],
    parameters: &[f64],
    tangents: &[[Option<[f64; 3]>; 2]; 4],
) -> Result<Interpolated<3>> {
    let plain = cubic_tensor(samples, parameters, |s| *s)?;
    if tangents.iter().flatten().all(Option::is_none) {
        return Ok(plain);
    }
    let n = parameters.len();
    let old = System::new(parameters, 3)?;
    let hermite = System::hermite(parameters)?;
    // Weights of the plain basis for each Hermite datum: the stations, then the
    // slope at the first and at the last parameter.
    let mut weights = old.rows.clone();
    weights.extend(old.end_rows()?);
    let m = n + 2;
    // `across[a][v]`: datum `a` along U of each plain control column.
    let mut across = vec![[0.0; 3]; m * n];
    for (a, w) in weights.iter().enumerate() {
        for v in 0..n {
            let mut sum = [0.0; 3];
            for (u, weight) in w.iter().enumerate() {
                let c = plain
                    .controls
                    .get(v * n + u)
                    .ok_or_else(|| invalid("missing plain control"))?;
                for (s, x) in sum.iter_mut().zip(c) {
                    *s += weight * x;
                }
            }
            *across
                .get_mut(a * n + v)
                .ok_or_else(|| invalid("missing Hermite column"))? = sum;
        }
    }
    let mut data = vec![[0.0; 3]; m * m];
    for a in 0..m {
        for (b, w) in weights.iter().enumerate() {
            let mut sum = [0.0; 3];
            for (v, weight) in w.iter().enumerate() {
                let c = across
                    .get(a * n + v)
                    .ok_or_else(|| invalid("missing Hermite column"))?;
                for (s, x) in sum.iter_mut().zip(c) {
                    *s += weight * x;
                }
            }
            *data
                .get_mut(a * m + b)
                .ok_or_else(|| invalid("missing Hermite datum"))? = sum;
        }
    }
    // The samples themselves at the stations, so they stay interpolated exactly.
    for u in 0..n {
        for v in 0..n {
            *data
                .get_mut(u * m + v)
                .ok_or_else(|| invalid("missing Hermite datum"))? = *samples
                .get(u * n + v)
                .ok_or_else(|| invalid("missing interpolation sample"))?;
        }
    }
    // The datum of each corner tangent, as (U datum, V datum, sign): data are the
    // stations 0..n, then the slope at the first (n) and the last (n + 1) parameter.
    // From corner (1, 0), for example, the next corner (1, 1) is along +V and the
    // previous one, (0, 0), along -U.
    let (first, last, start, end) = (0, n - 1, n, n + 1);
    let slots = [
        [(start, first, 1.0), (first, start, 1.0)],
        [(last, start, 1.0), (end, first, -1.0)],
        [(end, last, -1.0), (last, end, -1.0)],
        [(first, end, -1.0), (start, last, 1.0)],
    ];
    for (corner, pair) in tangents.iter().zip(slots) {
        for (tangent, (a, b, sign)) in corner.iter().zip(pair) {
            if let Some(t) = tangent {
                if !t.iter().all(|x| x.is_finite()) {
                    return Err(invalid("a prescribed end tangent must be finite"));
                }
                *data
                    .get_mut(a * m + b)
                    .ok_or_else(|| invalid("missing Hermite datum"))? = t.map(|x| x * sign);
            }
        }
    }
    let controls = hermite.solve_tensor(&data)?;
    Ok(Interpolated {
        knots: hermite.knots,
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

    /// The cubic system for values at `parameters` and slopes at both ends: the
    /// averaged knots plus one knot inside the first and the last span.
    fn hermite(parameters: &[f64]) -> Result<Self> {
        let plain = Self::new(parameters, 3)?;
        let n = parameters.len();
        let at = |i: usize| {
            plain
                .knots
                .get(i)
                .copied()
                .ok_or_else(|| invalid("missing interpolation knot"))
        };
        let (start, after) = (at(3)?, at(4)?);
        let (before, end) = (at(n - 1)?, at(n)?);
        // Each knot lies strictly inside its span, or the end would hold five knots and its
        // slope no control. Stations far from zero for their spacing round the inset onto
        // the end; the number next to the end is the knot then, where the span holds one.
        let first = start + END_TANGENT_KNOT * (after - start);
        let first = if first > start {
            first
        } else {
            crate::next_up(start)
        };
        let last = end - END_TANGENT_KNOT * (end - before);
        let last = if last < end {
            last
        } else {
            crate::next_down(end)
        };
        if !(start < first && first < after && before < last && last < end && first < last) {
            return Err(invalid("an end span holds no knot for its end tangent"));
        }
        let inner = [first, last];
        let mut knots = plain
            .knots
            .iter()
            .chain(&inner)
            .copied()
            .collect::<Vec<_>>();
        knots.sort_by(f64::total_cmp);
        let mut system = Self {
            knots,
            rows: Vec::new(),
        };
        for &t in parameters {
            system.rows.push(system.row(t, 0)?);
        }
        let [first, last] = system.end_rows()?;
        system.rows.push(first);
        system.rows.push(last);
        Ok(system)
    }

    /// Basis values (`derivative` 0) or first derivatives (1) at `t`, one per control.
    fn row(&self, t: f64, derivative: usize) -> Result<Vec<f64>> {
        let degree = 3;
        let count = self.knots.len().saturating_sub(degree + 1);
        let span = span_of(&self.knots, degree, count, t);
        let ders = basis_ders(&self.knots, span, degree, t)
            .ok_or_else(|| invalid("cannot evaluate interpolation basis"))?;
        let values = ders
            .get(derivative)
            .ok_or_else(|| invalid("unsupported interpolation derivative"))?;
        let mut row = vec![0.0; count];
        for (x, value) in row
            .iter_mut()
            .skip(span.saturating_sub(degree))
            .zip(values.iter().take(degree + 1))
        {
            *x = *value;
        }
        Ok(row)
    }

    /// Derivative rows at the first and the last knot of the domain.
    fn end_rows(&self) -> Result<[Vec<f64>; 2]> {
        let first = *self
            .knots
            .first()
            .ok_or_else(|| invalid("missing first interpolation knot"))?;
        let last = *self
            .knots
            .last()
            .ok_or_else(|| invalid("missing last interpolation knot"))?;
        Ok([self.row(first, 1)?, self.row(last, 1)?])
    }

    /// Interpolate a square V-fast data grid along U, then along V; the controls are U-fast.
    fn solve_tensor(&self, data: &[[f64; 3]]) -> Result<Vec<[f64; 3]>> {
        let n = self.rows.len();
        if data.len() != n * n {
            return Err(invalid("a tensor interpolation requires a complete grid"));
        }
        let mut first = vec![[0.0; 3]; n * n];
        let mut row = vec![[0.0; 3]; n];
        for v in 0..n {
            for (u, dst) in row.iter_mut().enumerate() {
                *dst = *data
                    .get(u * n + v)
                    .ok_or_else(|| invalid("missing interpolation sample"))?;
            }
            for (u, point) in self.solve(&row)?.into_iter().enumerate() {
                *first
                    .get_mut(u * n + v)
                    .ok_or_else(|| invalid("missing fitted row"))? = point;
            }
        }
        let mut controls = vec![[0.0; 3]; n * n];
        for u in 0..n {
            let source = first
                .get(u * n..(u + 1) * n)
                .ok_or_else(|| invalid("missing fitted row"))?;
            for (v, point) in self.solve(source)?.into_iter().enumerate() {
                *controls
                    .get_mut(v * n + u)
                    .ok_or_else(|| invalid("missing fitted column"))? = point;
            }
        }
        Ok(controls)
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
        let p = |u: f64, v: f64| [u, 2.0 * v, 3.0 * u - v];
        let samples: Vec<_> = parameter
            .into_iter()
            .flat_map(|u| parameter.map(|v| p(u, v)))
            .collect();
        let fit = cubic_tensor(&samples, &parameter, |s| *s).unwrap();
        assert_eq!(fit.knots, [0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0]);
        for (i, control) in fit.controls.into_iter().enumerate() {
            let want = p((i % 4) as f64 / 3.0, (i / 4) as f64 / 3.0);
            let gap = control
                .iter()
                .zip(want)
                .map(|(a, b)| (a - b) * (a - b))
                .sum::<f64>();
            assert!(gap < 1e-24);
        }
        assert!(curve(&[0.0, 0.0, 1.0], &[[0.0]; 3], 2).is_err());
    }

    fn plus(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
        std::array::from_fn(|i| a[i] + b[i])
    }
    fn distance(a: [f64; 3], b: [f64; 3]) -> f64 {
        a.iter()
            .zip(b)
            .map(|(x, y)| (x - y) * (x - y))
            .sum::<f64>()
            .sqrt()
    }

    // Value (0) or first derivative (1) along each axis of a fitted tensor.
    fn eval(fit: &Interpolated<3>, [u, v]: [f64; 2], [du, dv]: [usize; 2]) -> [f64; 3] {
        let n = fit.knots.len() - 4;
        let row = |t: f64, d: usize| {
            let span = span_of(&fit.knots, 3, n, t);
            let ders = basis_ders(&fit.knots, span, 3, t).unwrap();
            let mut row = vec![0.0; n];
            for k in 0..4 {
                row[span - 3 + k] = ders[d][k];
            }
            row
        };
        let (a, b) = (row(u, du), row(v, dv));
        let mut sum = [0.0; 3];
        for (j, wb) in b.iter().enumerate() {
            for (i, wa) in a.iter().enumerate() {
                sum = plus(sum, fit.controls[j * n + i].map(|x| x * (wa * wb)));
            }
        }
        sum
    }

    // A tensor polynomial of degree three in each variable: every cubic spline space
    // with these end parameters contains it, so interpolation reproduces it exactly.
    fn bicubic(u: f64, v: f64) -> [f64; 3] {
        [
            u + 0.3 * v * v,
            v - 0.2 * u * u * u,
            u * u * v + v * v * v - u * u * u,
        ]
    }
    fn bicubic_slope(u: f64, v: f64, axis: usize) -> [f64; 3] {
        if axis == 0 {
            [1.0, -0.6 * u * u, 2.0 * u * v - 3.0 * u * u]
        } else {
            [0.6 * v, 1.0, u * u + 3.0 * v * v]
        }
    }
    const STATIONS: [f64; 9] = [0.0, 0.0625, 0.125, 0.25, 0.5, 0.75, 0.875, 0.9375, 1.0];
    const CORNERS: [[f64; 2]; 4] = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];

    // The partial derivative and its sign that a corner tangent prescribes: from corner
    // `c` towards its next (`side` 0) or previous (1) corner, one coordinate changes.
    fn slot(c: usize, side: usize) -> (usize, f64) {
        let from = CORNERS[c];
        let to = CORNERS[if side == 0 { (c + 1) % 4 } else { (c + 3) % 4 }];
        let axis = usize::from(from[0] == to[0]);
        (axis, to[axis] - from[axis])
    }

    /// Stations at `2^52 + 0, 1, 3, 4`, where neighbouring numbers are 1 apart: a tenth of
    /// the one span, 0.4, rounds onto its ends, so the end tangents' knots are the numbers
    /// next to the ends, `2^52 + 1` and `2^52 + 3`. The values `0, 1, 3, 4` with slope 1 at
    /// both ends are the line `t - 2^52`, whose controls are its values at the knots'
    /// Greville points: `0, 1/3, 4/3, 8/3, 11/3, 4` past `2^52`.
    #[test]
    fn end_tangent_knots_stay_inside_their_spans_where_the_inset_rounds_away() {
        let a = 4_503_599_627_370_496.0_f64; // 2^52
        let stations = [a, a + 1.0, a + 3.0, a + 4.0];
        let system = System::hermite(&stations).unwrap();
        assert_eq!(
            system.knots,
            [
                a,
                a,
                a,
                a,
                a + 1.0,
                a + 3.0,
                a + 4.0,
                a + 4.0,
                a + 4.0,
                a + 4.0
            ]
        );
        let controls = system
            .solve(&[[0.0], [1.0], [3.0], [4.0], [1.0], [1.0]])
            .unwrap();
        let line = [0.0, 1.0 / 3.0, 4.0 / 3.0, 8.0 / 3.0, 11.0 / 3.0, 4.0];
        for (c, expected) in controls.iter().zip(line) {
            assert!((c[0] - expected).abs() < 1e-12, "{controls:?}");
        }
        // the narrowest span four stations fit in, three numbers wide, still holds both
        let narrow = System::hermite(&[a, a + 1.0, a + 2.0, a + 3.0]).unwrap();
        assert_eq!(narrow.knots.get(4..6), Some(&[a + 1.0, a + 2.0][..]));
    }

    #[test]
    fn end_tangents_of_an_interpolated_cubic_are_its_derivatives() {
        let c = |t: f64| [t, t * t, t * t * t];
        let points = STATIONS.map(c);
        let [start, end] = cubic_end_tangents(&STATIONS, &points).unwrap();
        // C'(0) = (1, 0, 0); at the end the parameter runs backwards: -C'(1) = -(1, 2, 3).
        assert!(distance(start, [1.0, 0.0, 0.0]) < 1e-12);
        assert!(distance(end, [-1.0, -2.0, -3.0]) < 1e-12);
        assert!(cubic_end_tangents(&STATIONS, &points[..8]).is_err());
    }

    #[test]
    fn prescribed_end_tangents_hold_at_their_corners_and_keep_every_sample() {
        let n = STATIONS.len();
        let samples: Vec<_> = STATIONS
            .iter()
            .flat_map(|&u| STATIONS.map(|v| bicubic(u, v)))
            .collect();
        let plain = cubic_tensor(&samples, &STATIONS, |s| *s).unwrap();
        let none = cubic_tensor_with_end_tangents(&samples, &STATIONS, &[[None; 2]; 4]).unwrap();
        assert_eq!(
            (none.knots, none.controls),
            (plain.knots.clone(), plain.controls)
        );
        // The surface's own corner slopes: the refined interpolant is the surface again.
        let own: [[Option<[f64; 3]>; 2]; 4] = std::array::from_fn(|c| {
            std::array::from_fn(|side| {
                let (axis, sign) = slot(c, side);
                Some(bicubic_slope(CORNERS[c][0], CORNERS[c][1], axis).map(|x| x * sign))
            })
        });
        let same = cubic_tensor_with_end_tangents(&samples, &STATIONS, &own).unwrap();
        assert_eq!(same.knots.len(), plain.knots.len() + 2);
        for i in 0..=16 {
            for j in 0..=16 {
                let (u, v) = (f64::from(i) / 16.0, f64::from(j) / 16.0);
                assert!(distance(eval(&same, [u, v], [0, 0]), bicubic(u, v)) < 1e-12);
            }
        }
        // Eight different tangents, one per slot.
        let bent: [[Option<[f64; 3]>; 2]; 4] = std::array::from_fn(|c| {
            std::array::from_fn(|side| {
                let k = (2 * c + side) as f64;
                own[c][side].map(|t| plus(t, [0.01 * k, -0.02, 0.03 - 0.005 * k]))
            })
        });
        let fit = cubic_tensor_with_end_tangents(&samples, &STATIONS, &bent).unwrap();
        for (c, pair) in bent.iter().enumerate() {
            for (side, tangent) in pair.iter().enumerate() {
                let (axis, sign) = slot(c, side);
                let d = if axis == 0 { [1, 0] } else { [0, 1] };
                let slope = eval(&fit, CORNERS[c], d).map(|x| x * sign);
                assert!(
                    distance(slope, tangent.unwrap()) < 1e-10,
                    "corner {c} side {side}"
                );
            }
        }
        for (i, &u) in STATIONS.iter().enumerate() {
            for (j, &v) in STATIONS.iter().enumerate() {
                assert!(distance(eval(&fit, [u, v], [0, 0]), samples[i * n + j]) < 1e-12);
            }
        }
        // A boundary curve depends only on its own samples and end tangents.
        let mut moved = samples.clone();
        moved[4 * n + 4] = plus(moved[4 * n + 4], [0.5, -0.25, 1.0]);
        let other = cubic_tensor_with_end_tangents(&moved, &STATIONS, &bent).unwrap();
        for k in 0..=32 {
            let t = f64::from(k) / 32.0;
            for uv in [[t, 0.0], [1.0, t], [t, 1.0], [0.0, t]] {
                assert!(distance(eval(&other, uv, [0, 0]), eval(&fit, uv, [0, 0])) < 1e-12);
            }
        }
        let mut infinite = bent;
        infinite[1][0] = Some([f64::INFINITY, 0.0, 0.0]);
        assert!(cubic_tensor_with_end_tangents(&samples, &STATIONS, &infinite).is_err());
    }
}
