//! Outward bounds for trim and native join certificates.
use super::{disjoint, spend, Interval, QueryError, Result, MAX_DEGREE};
use crate::eval::ray_tensor::{halve_curve, zip, Control};
use crate::eval::spline::Nurbs;

pub(super) fn curve_clear(
    controls: &[Control],
    rect: [f64; 4],
    remaining: &mut usize,
    depth: usize,
) -> Result<bool> {
    spend(remaining, controls.len())?;
    let mut bounds = None;
    for &[x, y, _, w] in controls {
        let p = [x.div(w), y.div(w)];
        if w.lo <= 0.0 || p.iter().any(|v| !v.is_finite()) {
            return Err("unresolved Form trim clearance bound".into());
        }
        bounds = Some(bounds.map_or(p, |old| zip(old, p, Interval::hull)));
    }
    let [x, y] = bounds.ok_or("empty Form trim clearance bound")?;
    if disjoint([x.lo, y.lo, x.hi, y.hi], rect) {
        return Ok(true);
    }
    if depth >= 12 || (rect[0] <= x.lo && x.hi <= rect[2] && rect[1] <= y.lo && y.hi <= rect[3]) {
        return Ok(false);
    }
    let [a, b] = halve_curve(controls, remaining).map_err(QueryError::Subdivision)?;
    Ok(
        curve_clear(&a, rect, remaining, depth + 1)?
            && curve_clear(&b, rect, remaining, depth + 1)?,
    )
}

/// A closed rectangle inside one nonempty native knot span. Evaluate de Boor
/// directly on the canonical coefficients at the whole parameter interval.
/// Every discarded preimage thus has its own certificate from original data.
pub(super) struct ChartSpan<'a> {
    net: &'a Nurbs,
    ends: [usize; 2],
}

impl<'a> ChartSpan<'a> {
    pub(super) fn new(net: &'a Nurbs, uv: [[f64; 2]; 2]) -> Result<Self> {
        let [nu, nv] = net.count();
        if nu.checked_mul(nv) != Some(net.ctrl().len()) || net.ctrl().len() > super::MAX_CONTROLS {
            return Err("invalid Form join source coefficient count".into());
        }
        let mut ends = [0; 2];
        for ((((&range, knots), degree), count), end) in uv
            .iter()
            .zip(net.knots())
            .zip(net.degree())
            .zip(net.count())
            .zip(&mut ends)
        {
            let k = knots
                .partition_point(|&v| v <= range[0])
                .checked_sub(1)
                .ok_or("missing Form join knot span")?;
            if !(1..=MAX_DEGREE).contains(&degree)
                || k < degree
                || k >= count
                || knots.get(k + 1).is_none_or(|&b| range[1] > b)
            {
                return Err("invalid Form join native knot span".into());
            }
            *end = k;
        }
        Ok(Self { net, ends })
    }

    /// The (i,j)th homogeneous Bernstein ordinate is the symmetric polar form
    /// with i high U arguments and j high V arguments. Computing these from
    /// the original knot span includes extraction and end-restriction rounding.
    pub(super) fn controls(&self, uv: [[f64; 2]; 2], work: &mut usize) -> Result<Vec<Control>> {
        let [p, q] = self.net.degree();
        let [u, v] = self.ends;
        let [nu, _] = self.net.count();
        let [ku, kv] = self.net.knots();
        let count = (p + 1) * (q + 1);
        spend(work, 8 * count * ((p + 1) * (p + 1) + (q + 1) * (q + 1)))?;
        let mut result = vec![[Interval::ZERO; 4]; count];
        for i in 0..=p {
            let mut rows = Vec::new();
            for j in v - q..=v {
                let start = j * nu + u - p;
                let source = self
                    .net
                    .ctrl()
                    .get(start..=start + p)
                    .ok_or("missing Form source row")?;
                let row = source.iter().map(|h| h.map(Interval::point)).collect();
                rows.push(de_boor(row, ku, u, |level| {
                    [uv[0][usize::from(level > p - i)]; 2]
                })?);
            }
            for (j, out) in result.iter_mut().skip(i).step_by(p + 1).enumerate() {
                *out = de_boor(rows.clone(), kv, v, |level| {
                    [uv[1][usize::from(level > q - j)]; 2]
                })?;
            }
        }
        Ok(result)
    }

    pub(super) fn bounds(&self, uv: [[f64; 2]; 2], remaining: &mut usize) -> Result<[Interval; 3]> {
        let [p, q] = self.net.degree();
        let [nu, _] = self.net.count();
        let [u, v] = self.ends;
        let [ku, kv] = self.net.knots();
        spend(
            remaining,
            8 * ((q + 1) * (p + 1) * (p + 1) + (q + 1) * (q + 1)),
        )?;
        let mut rows = Vec::with_capacity(q + 1);
        for j in v - q..=v {
            let start = j * nu + u - p;
            let source = self
                .net
                .ctrl()
                .get(start..=start + p)
                .ok_or("missing Form join source row")?;
            let row = source.iter().map(|h| h.map(Interval::point)).collect();
            rows.push(de_boor(row, ku, u, |_| uv[0])?);
        }
        let [x, y, z, w] = de_boor(rows, kv, v, |_| uv[1])?;
        let result = [x, y, z].map(|v| v.div(w));
        if w.lo <= 0.0 || result.iter().any(|v| !v.is_finite()) {
            return Err("native Form join rational bound is unresolved".into());
        }
        Ok(result)
    }
}

pub(super) fn de_boor(
    mut row: Vec<Control>,
    knots: &[f64],
    span: usize,
    argument: impl Fn(usize) -> [f64; 2],
) -> Result<Control> {
    let degree = row
        .len()
        .checked_sub(1)
        .ok_or("empty Form join coefficient row")?;
    for level in 1..=degree {
        let [low, high] = argument(level);
        for j in (level..=degree).rev() {
            let i = span - degree + j;
            let a = *knots.get(i).ok_or("missing Form join start knot")?;
            let b = *knots
                .get(i + degree + 1 - level)
                .ok_or("missing Form join end knot")?;
            if !(a <= low && low <= high && high <= b && a < b) {
                return Err("invalid Form join knot restriction".into());
            }
            if high == a {
                row[j] = row[j - 1];
            } else if low != b {
                let t = Interval { lo: low, hi: high }
                    .sub(Interval::point(a))
                    .div(Interval::point(b).sub(Interval::point(a)))
                    .intersect(Interval::UNIT)
                    .ok_or("unresolved Form join knot ratio")?;
                let s = Interval::point(1.0).sub(t);
                row[j] = zip(row[j - 1], row[j], |left, right| {
                    let hull = left.hull(right);
                    left.mul(s)
                        .add(right.mul(t))
                        .intersect(hull)
                        .unwrap_or(hull)
                });
            }
        }
    }
    row.last()
        .copied()
        .ok_or_else(|| "empty Form join coefficient row".into())
}

/// Split at a representable native UV coordinate. Both child restrictions are
/// evaluated independently from the canonical net at these stored endpoints.
pub(super) fn children(uv: [[f64; 2]; 2], axis: usize) -> Option<[[[f64; 2]; 2]; 2]> {
    let [lo, hi] = *uv.get(axis)?;
    let cut = lo.midpoint(hi);
    if !(lo < cut && cut < hi) {
        return None;
    }
    let mut result = [uv; 2];
    result[0][axis][1] = cut;
    result[1][axis][0] = cut;
    Some(result)
}
