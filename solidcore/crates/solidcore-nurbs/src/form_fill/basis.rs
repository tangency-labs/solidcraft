//! Fixed tensor weights and one-sided rational derivative rows for guided fitting.
//! Knots and weights are validated once; applying a row visits only local controls.
use super::{Refusal, Result};
use crate::basis::{binomial, local_basis_array, Side};
use cad_geom::vec_geom::Vec3Geom as _;
use cad_values::Vec3;

const OP: &str = "geom::form_fill::basis";
const MAX_AXIS: usize = 2048;
const MAX_POINTS: usize = 1 << 20;
const MAX_ORDER: usize = 5;
type Table = [[f64; MAX_ORDER + 1]; MAX_ORDER + 1];
/// The U index, V index and scalar coefficient of a tensor derivative row.
pub type Term = (usize, usize, f64);

fn bad(reason: &'static str) -> Refusal {
    Refusal::Invalid {
        operation: OP,
        reason,
    }
}

/// Validate a clamped guided-fit axis without copying its knots.
pub(crate) fn validate_space(degree: usize, knots: &[f64]) -> Result<usize> {
    if !(1..=16).contains(&degree)
        || knots.len() > MAX_AXIS + 17
        || knots.iter().any(|k| !k.is_finite())
        || knots.windows(2).any(|w| matches!(w,[a,b] if a>b))
    {
        return Err(bad("invalid bounded tensor knot space"));
    }
    let count = knots
        .len()
        .checked_sub(degree + 1)
        .filter(|&n| degree < n && n <= MAX_AXIS)
        .ok_or_else(|| bad("invalid tensor count"))?;
    let lo = *knots.first().ok_or_else(|| bad("empty tensor knots"))?;
    let hi = *knots.last().ok_or_else(|| bad("empty tensor knots"))?;
    if lo >= hi
        || knots
            .get(..=degree)
            .ok_or_else(|| bad("tensor knot prefix"))?
            .iter()
            .any(|&k| k != lo)
        || knots
            .get(count..)
            .ok_or_else(|| bad("tensor knot suffix"))?
            .iter()
            .any(|&k| k != hi)
    {
        return Err(bad("tensor knots must be clamped"));
    }
    for run in knots.chunk_by(|a, b| a == b) {
        let first = *run.first().ok_or_else(|| bad("empty knot run"))?;
        if run.len() > degree + usize::from(first == lo || first == hi) {
            return Err(bad("invalid tensor knot multiplicity"));
        }
    }

    Ok(count)
}

#[derive(Clone, Debug)]
struct Axis {
    degree: usize,
    knots: Vec<f64>,
    count: usize,
}
impl Axis {
    fn new(degree: usize, knots: Vec<f64>) -> Result<Self> {
        let count = validate_space(degree, &knots)?;
        Ok(Self {
            degree,
            knots,
            count,
        })
    }
    fn basis(&self, t: f64, order: usize, left: bool) -> Result<(usize, Vec<f64>)> {
        if !t.is_finite() || order > MAX_ORDER {
            return Err(bad("invalid tensor differential request"));
        }
        let lo = *self
            .knots
            .first()
            .ok_or_else(|| bad("empty tensor knots"))?;
        let hi = *self.knots.last().ok_or_else(|| bad("empty tensor knots"))?;
        let t = t.max(lo).min(hi);
        let from_left = left && t > lo || t >= hi;
        let span = if from_left {
            self.knots.partition_point(|&k| k < t).checked_sub(1)
        } else {
            self.knots.partition_point(|&k| k <= t).checked_sub(1)
        }
        .filter(|&s| s >= self.degree && s < self.count)
        .ok_or_else(|| bad("no tensor span"))?;
        let first = span - self.degree;
        let side = if from_left { Side::Left } else { Side::Right };
        let values = (first..=span)
            .map(|i| {
                let knots = self
                    .knots
                    .get(i..i + self.degree + 2)
                    .ok_or_else(|| bad("incomplete local tensor knots"))?;
                local_basis_array(knots, t, side, order)
                    .get(order)
                    .copied()
                    .ok_or_else(|| bad("missing tensor derivative"))
            })
            .collect::<Result<Vec<_>>>()?;
        if values.iter().any(|v| !v.is_finite()) {
            return Err(bad("nonfinite tensor basis"));
        }
        Ok((first, values))
    }
}

/// Validated immutable basis shared by a guided patch's repeated coordinate solves.
#[derive(Clone, Debug)]
pub struct TensorBasis {
    axes: [Axis; 2],
    weights: Vec<f64>,
    rational: bool,
}
/// A frozen linear row for normal curvature perpendicular to a tensor side.
pub struct TransverseRow {
    /// Unit normal, oriented toward the optional reference.
    pub normal: Vec3,
    /// Control coefficients of the unit transverse second derivative.
    pub terms: Vec<Term>,
    /// Squared transverse speed before normalization.
    pub speed_squared: f64,
    /// Signed normal curvature at the current control net.
    pub curvature: f64,
}

impl TensorBasis {
    /// Cancel the along-side component of the cross derivative and normalize its speed.
    /// With the resulting tangent direction fixed, curvature is the normal projection of
    /// the directional second derivative. A supplied normal orients both sides alike.
    pub fn transverse_row<C>(
        &self,
        points: &[C],
        uv: [f64; 2],
        along_u: bool,
        reference: Option<Vec3>,
        point: impl Fn(&C) -> [f64; 3],
    ) -> Result<Option<TransverseRow>> {
        let u = Vec3::from(self.apply(points, &self.row(uv, [1, 0], [false; 2])?, &point)?);
        let v = Vec3::from(self.apply(points, &self.row(uv, [0, 1], [false; 2])?, &point)?);
        let Some(mut normal) = u.cross(v).normalized() else {
            return Ok(None);
        };
        if reference.is_some_and(|n| normal.dot(n) < 0.0) {
            normal = -normal;
        }
        let (edge, cross, along, across) = if along_u {
            (u, v, [2, 0], [0, 2])
        } else {
            (v, u, [0, 2], [2, 0])
        };
        let Some(tangent) = edge.normalized() else {
            return Ok(None);
        };
        let speed = cross.dot(normal.cross(tangent));
        let speed_squared = speed * speed;
        if !speed_squared.is_finite()
            || speed_squared <= f64::MIN_POSITIVE
            || speed.abs() <= 1e-8 * cross.length()
        {
            return Ok(None);
        }
        let shift = -cross.dot(tangent) / edge.length();
        let mut terms = Vec::new();
        let mut curvature = 0.0;
        for (orders, scale) in [(across, 1.0), ([1, 1], 2.0 * shift), (along, shift * shift)] {
            let row = self.row(uv, orders, [false; 2])?;
            let factor = scale / speed_squared;
            curvature += factor * normal.dot(Vec3::from(self.apply(points, &row, &point)?));
            terms.extend(row.into_iter().map(|(i, j, c)| (i, j, c * factor)));
        }
        Ok(curvature.is_finite().then_some(TransverseRow {
            normal,
            terms,
            speed_squared,
            curvature,
        }))
    }

    /// Detect a reversal between sampled normals, refining rapid turns in parameter space.
    pub fn normal_reversal<C>(
        &self,
        points: &[C],
        a: ([f64; 2], Vec3),
        b: ([f64; 2], Vec3),
        remaining: usize,
        point: &impl Fn(&C) -> [f64; 3],
    ) -> bool {
        if a.1.dot(b.1) > 0.0 {
            return false;
        }
        if remaining == 0 {
            return true;
        }
        let mid = [(a.0[0] + b.0[0]) * 0.5, (a.0[1] + b.0[1]) * 0.5];
        let Some(normal) = self.normal(points, mid, point).map(Vec3::from) else {
            return true;
        };
        self.normal_reversal(points, a, (mid, normal), remaining - 1, point)
            || self.normal_reversal(points, (mid, normal), b, remaining - 1, point)
    }

    /// Own bounded clamped axes and positive weights once, independently of coordinates.
    pub fn new(degree: [usize; 2], knots: [Vec<f64>; 2], weights: Vec<f64>) -> Result<Self> {
        let [u, v] = knots;
        let axes = [Axis::new(degree[0], u)?, Axis::new(degree[1], v)?];
        if axes[0]
            .count
            .checked_mul(axes[1].count)
            .filter(|&n| n <= MAX_POINTS)
            != Some(weights.len())
            || weights.iter().any(|&w| !w.is_finite() || w <= 0.)
        {
            return Err(bad("invalid fixed tensor weights"));
        }
        let rational = weights.iter().any(|&w| w != 1.);
        Ok(Self {
            axes,
            weights,
            rational,
        })
    }
    /// Degrees, knot vectors and control counts of the tensor axes.
    pub fn axes(&self) -> [(usize, &[f64], usize); 2] {
        self.axes
            .each_ref()
            .map(|axis| (axis.degree, axis.knots.as_slice(), axis.count))
    }
    /// The fixed weights, U varying fastest.
    pub fn weights(&self) -> &[f64] {
        &self.weights
    }
    /// One fixed weight at its stable local coefficient identity.
    pub fn weight(&self, i: usize, j: usize) -> Option<f64> {
        if i >= self.axes[0].count || j >= self.axes[1].count {
            return None;
        }
        self.weights.get(j * self.axes[0].count + i).copied()
    }
    /// Tensor derivative row, with exact one-sided knot ownership and total order at most five.
    pub fn row(&self, uv: [f64; 2], orders: [usize; 2], left: [bool; 2]) -> Result<Vec<Term>> {
        let [du, dv] = orders;
        if du.checked_add(dv).is_none_or(|n| n > MAX_ORDER) {
            return Err(bad("tensor derivative order exceeds the guided-fit bound"));
        }
        if !self.rational {
            let (iu, bu) = self.axes[0].basis(uv[0], du, left[0])?;
            let (iv, bv) = self.axes[1].basis(uv[1], dv, left[1])?;
            let mut out = Vec::new();
            for (b, nv) in bv.iter().enumerate() {
                for (a, nu) in bu.iter().enumerate() {
                    out.push((iu + a, iv + b, nu * nv));
                }
            }
            return Ok(out);
        }
        let ders =
            |axis: &Axis, t: f64, top: usize, left: bool| -> Result<(usize, Vec<Vec<f64>>)> {
                let mut first = 0;
                let mut output = Vec::new();
                for order in 0..=top {
                    let (index, row) = axis.basis(t, order, left)?;
                    first = index;
                    output.push(row);
                }
                Ok((first, output))
            };
        let (iu, bu) = ders(&self.axes[0], uv[0], du, left[0])?;
        let (iv, bv) = ders(&self.axes[1], uv[1], dv, left[1])?;
        let width = (
            bu.first().map_or(0, Vec::len),
            bv.first().map_or(0, Vec::len),
        );
        let value = |rows: &[Vec<f64>], order: usize, i: usize| -> Result<f64> {
            rows.get(order)
                .and_then(|row| row.get(i))
                .copied()
                .ok_or_else(|| bad("incomplete tensor derivative table"))
        };
        let mut wd = [[0.; MAX_ORDER + 1]; MAX_ORDER + 1];
        for b in 0..width.1 {
            for a in 0..width.0 {
                let w = self
                    .weight(iu + a, iv + b)
                    .ok_or_else(|| bad("missing tensor weight"))?;
                for (k, row) in wd.iter_mut().enumerate().take(du + 1) {
                    for (l, out) in row.iter_mut().enumerate().take(dv + 1) {
                        *out += w * value(&bu, k, a)? * value(&bv, l, b)?;
                    }
                }
            }
        }
        let w0 = wd[0][0];
        if !w0.is_finite() || w0 <= 0. {
            return Err(bad("a patch's weights vanish"));
        }
        let mut out = Vec::new();
        for b in 0..width.1 {
            for a in 0..width.0 {
                let w = self
                    .weight(iu + a, iv + b)
                    .ok_or_else(|| bad("missing tensor weight"))?;
                let mut r = [[0.; MAX_ORDER + 1]; MAX_ORDER + 1];
                for total in 0..=du + dv {
                    for k in 0..=du.min(total) {
                        let l = total - k;
                        if l > dv {
                            continue;
                        }
                        let mut x = w * value(&bu, k, a)? * value(&bv, l, b)?;
                        for i in 0..=k {
                            for j in 0..=l {
                                if i == 0 && j == 0 {
                                    continue;
                                }
                                x -= binomial(k, i)
                                    * binomial(l, j)
                                    * table(&wd, i, j)?
                                    * table(&r, k - i, l - j)?;
                            }
                        }
                        *r.get_mut(k)
                            .and_then(|row| row.get_mut(l))
                            .ok_or_else(|| bad("tensor derivative table index"))? = x / w0;
                    }
                }
                let coefficient = table(&r, du, dv)?;
                if !coefficient.is_finite() {
                    return Err(bad("nonfinite tensor derivative row"));
                }
                out.push((iu + a, iv + b, coefficient));
            }
        }
        Ok(out)
    }
    /// Apply an exact row to mutable Cartesian solve coordinates, without copying their net.
    /// The sum is the kernel vector's `+=` of `point * coefficient`, coordinate by coordinate.
    pub fn apply<C>(
        &self,
        points: &[C],
        row: &[Term],
        point: impl Fn(&C) -> [f64; 3],
    ) -> Result<[f64; 3]> {
        if points.len() != self.weights.len() || row.len() > 17 * 17 {
            return Err(bad("tensor row or net dimensions"));
        }
        let mut sum = [0.0; 3];
        for &(i, j, c) in row {
            if i >= self.axes[0].count || j >= self.axes[1].count || !c.is_finite() {
                return Err(bad("invalid tensor row identity"));
            }
            let p = point(
                points
                    .get(j * self.axes[0].count + i)
                    .ok_or_else(|| bad("missing tensor row control"))?,
            );
            for (s, p) in sum.iter_mut().zip(p) {
                *s += p * c;
            }
        }
        sum.into_iter()
            .all(f64::is_finite)
            .then_some(sum)
            .ok_or_else(|| bad("nonfinite tensor row application"))
    }
    /// Normal using the guided fitter's existing 1e-9 differential cutoff: the kernel vector's
    /// cross product of the two first derivatives, divided by its length (the square root of
    /// its dot product with itself) when that is above 1e-9 and finite.
    pub fn normal<C>(
        &self,
        points: &[C],
        uv: [f64; 2],
        point: impl Fn(&C) -> [f64; 3],
    ) -> Option<[f64; 3]> {
        let [ux, uy, uz] = self
            .apply(points, &self.row(uv, [1, 0], [false; 2]).ok()?, &point)
            .ok()?;
        let [vx, vy, vz] = self
            .apply(points, &self.row(uv, [0, 1], [false; 2]).ok()?, &point)
            .ok()?;
        let n = [
            (uy * vz) - (uz * vy),
            (uz * vx) - (ux * vz),
            (ux * vy) - (uy * vx),
        ];
        let [x, y, z] = n;
        let l = ((x * x) + (y * y) + (z * z)).sqrt();
        (l > 1e-9 && l.is_finite()).then(|| n.map(|c| c / l))
    }
}
fn table(table: &Table, i: usize, j: usize) -> Result<f64> {
    table
        .get(i)
        .and_then(|row| row.get(j))
        .copied()
        .ok_or_else(|| bad("tensor derivative table index"))
}
