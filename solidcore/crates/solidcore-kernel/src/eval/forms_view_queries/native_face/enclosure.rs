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

    pub(super) fn bounds(&self, uv: [[f64; 2]; 2], remaining: &mut usize) -> Result<[Interval; 3]> {
        let rows = self.u_rows(uv[0], remaining)?;
        self.v_bounds(rows, uv[1], remaining)
    }

    /// Every V restriction above this U interval uses the same row enclosures.
    pub(super) fn u_rows(&self, range: [f64; 2], remaining: &mut usize) -> Result<Vec<Control>> {
        let [p, q] = self.net.degree();
        let [nu, _] = self.net.count();
        let [u, v] = self.ends;
        let [ku, _] = self.net.knots();
        spend(remaining, 8 * (q + 1) * (p + 1) * (p + 1))?;
        let mut rows = Vec::with_capacity(q + 1);
        for j in v - q..=v {
            let start = j * nu + u - p;
            let source = self
                .net
                .ctrl()
                .get(start..=start + p)
                .ok_or("missing Form join source row")?;
            let row = source.iter().map(|h| h.map(Interval::point)).collect();
            rows.push(de_boor(row, ku, u, |_| range)?);
        }
        Ok(rows)
    }

    pub(super) fn v_bounds(
        &self,
        rows: Vec<Control>,
        range: [f64; 2],
        remaining: &mut usize,
    ) -> Result<[Interval; 3]> {
        let [_, q] = self.net.degree();
        let [_, kv] = self.net.knots();
        spend(remaining, 8 * (q + 1) * (q + 1))?;
        let [x, y, z, w] = de_boor(rows, kv, self.ends[1], |_| range)?;
        let result = [x, y, z].map(|v| v.div(w));
        if w.lo <= 0.0 || result.iter().any(|v| !v.is_finite()) {
            return Err("native Form join rational bound is unresolved".into());
        }
        Ok(result)
    }
}

#[derive(Clone, Copy, Default)]
pub(super) struct Coefficient {
    pub(super) nominal: [f64; 4],
    pub(super) bounds: Control,
}

impl Coefficient {
    fn stored(nominal: [f64; 4]) -> Self {
        Self {
            bounds: nominal.map(Interval::point),
            nominal,
        }
    }
    fn bounded(nominal: [f64; 4], bounds: Control) -> Self {
        let nominal = zip(nominal, bounds, |value, bound| {
            if value.is_finite() {
                value.max(bound.lo).min(bound.hi)
            } else {
                bound.lo.midpoint(bound.hi)
            }
        });
        Self { nominal, bounds }
    }
}

/// The Bernstein extraction rows depend only on this axis's knot span. Applying
/// the same rows to every native control line avoids rebuilding the blossom at
/// every (u,v) coefficient of every tile.
pub(super) struct Extraction {
    pub(super) range: [f64; 2],
    start: usize,
    weights: Vec<Vec<(f64, Interval)>>,
}

impl Extraction {
    pub(super) fn spans(
        knots: &[f64],
        degree: usize,
        count: usize,
        [low, high]: [f64; 2],
        work: &mut usize,
    ) -> Result<Vec<Self>> {
        let mut spans = Vec::new();
        for (k, pair) in knots.windows(2).enumerate().take(count).skip(degree) {
            let &[a, b] = pair else {
                return Err("missing Form extraction span".into());
            };
            let range = [a.max(low), b.min(high)];
            if range[0] >= range[1] {
                continue;
            }
            let n = degree + 1;
            let mut weights = Vec::with_capacity(n);
            for i in 0..n {
                let mut row = Vec::with_capacity(n);
                // Evaluate the blossom of the identity basis, four scalar
                // basis functions at a time using the same homogeneous evaluator.
                for block in (0..n).step_by(4) {
                    spend(work, 10 * n * n)?;
                    let identity = (0..n)
                        .map(|j| {
                            Coefficient::stored(std::array::from_fn(|lane| {
                                f64::from(j == block + lane)
                            }))
                        })
                        .collect();
                    let out = blossom(
                        identity,
                        knots,
                        k,
                        |level| {
                            [if level > degree - i {
                                range[1]
                            } else {
                                range[0]
                            }; 2]
                        },
                        |left, right, parameter, a, b, t| {
                            // Evaluate a representative from the source knots alongside the
                            // interval. Both factors are formed directly for rational nets
                            // with a very small coefficient beside a large weight.
                            let alpha = (parameter - a) / (b - a);
                            let beta = (b - parameter) / (b - a);
                            let nominal =
                                zip(left.nominal, right.nominal, |x, y| x * beta + y * alpha);
                            Coefficient::bounded(nominal, blend(left.bounds, right.bounds, t))
                        },
                    )?;
                    row.extend(out.nominal.into_iter().zip(out.bounds).take(n - block));
                }
                weights.push(row);
            }
            spans.push(Self {
                range,
                start: k - degree,
                weights,
            });
        }
        Ok(spans)
    }

    fn apply(&self, source: &[Coefficient], work: &mut usize) -> Result<Vec<Coefficient>> {
        let n = self.weights.len();
        let source = source
            .get(self.start..self.start + n)
            .ok_or("missing Form extraction source row")?;
        spend(work, n * (6 * n + 1))?;
        let anchor = *source.first().ok_or("empty Form extraction source")?;
        let hull = source
            .iter()
            .copied()
            .fold(anchor.bounds, |a, b| zip(a, b.bounds, Interval::hull));
        let relative: Vec<_> = source
            .iter()
            .map(|h| zip(h.bounds, anchor.bounds, Interval::sub))
            .collect();
        let mut output = Vec::with_capacity(n);
        for weights in &self.weights {
            // The basis is nonnegative and sums to one. Translate by a source
            // coefficient before summing so a large common world offset does
            // not amplify the uncertainty of the weights.
            let mut value = anchor.bounds;
            let mut nominal = [0.; 4];
            let mut active = None;
            let mut unique = true;
            for ((&(weight, w), delta), &point) in weights.iter().zip(&relative).zip(source) {
                if w.hi == 0. {
                    continue;
                }
                unique &= active.is_none();
                active = Some(point);
                value = zip(value, *delta, |v, d| v.add(w.mul(d)));
                nominal = zip(nominal, point.nominal, |sum, x| sum + weight * x);
            }
            output.push(if unique {
                active.ok_or("empty Form extraction basis support")?
            } else {
                Coefficient::bounded(
                    nominal,
                    zip(value, hull, |v, h| v.intersect(h).unwrap_or(h)),
                )
            });
        }
        Ok(output)
    }

    pub(super) fn columns(&self, net: &Nurbs, work: &mut usize) -> Result<Vec<Vec<Coefficient>>> {
        let [nu, nv] = net.count();
        let mut columns: Vec<_> = self
            .weights
            .iter()
            .map(|_| Vec::with_capacity(nv))
            .collect();
        for row in net.ctrl().chunks_exact(nu) {
            spend(work, row.len())?;
            let source: Vec<_> = row.iter().copied().map(Coefficient::stored).collect();
            for (column, h) in columns.iter_mut().zip(self.apply(&source, work)?) {
                column.push(h);
            }
        }
        Ok(columns)
    }

    pub(super) fn tile(
        &self,
        columns: &[Vec<Coefficient>],
        work: &mut usize,
    ) -> Result<Vec<Coefficient>> {
        let nu = columns.len();
        let mut result = vec![Coefficient::default(); nu * self.weights.len()];
        for (i, column) in columns.iter().enumerate() {
            for (out, h) in result
                .iter_mut()
                .skip(i)
                .step_by(nu)
                .zip(self.apply(column, work)?)
            {
                *out = h;
            }
        }
        Ok(result)
    }
}

pub(super) fn de_boor(
    row: Vec<Control>,
    knots: &[f64],
    span: usize,
    argument: impl Fn(usize) -> [f64; 2],
) -> Result<Control> {
    blossom(row, knots, span, argument, |a, b, _, _, _, t| {
        blend(a, b, t)
    })
}

fn blossom<T: Copy>(
    mut row: Vec<T>,
    knots: &[f64],
    span: usize,
    argument: impl Fn(usize) -> [f64; 2],
    mix: impl Fn(T, T, f64, f64, f64, Interval) -> T,
) -> Result<T> {
    let degree = row
        .len()
        .checked_sub(1)
        .ok_or("empty Form join coefficient row")?;
    let first = span
        .checked_sub(degree)
        .ok_or("invalid Form join span degree")?;
    for level in 1..=degree {
        let [low, high] = argument(level);
        for j in (level..=degree).rev() {
            let i = first + j;
            let a = *knots.get(i).ok_or("missing Form join start knot")?;
            let b = *knots
                .get(i + degree + 1 - level)
                .ok_or("missing Form join end knot")?;
            if !(a <= low && low <= high && high <= b && a < b) {
                return Err("invalid Form join knot restriction".into());
            }
            let Some([left, right]) = row.get_mut(j - 1..=j) else {
                return Err("missing Form join coefficient pair".into());
            };
            if high == a {
                *right = *left;
            } else if low != b {
                let t = Interval { lo: low, hi: high }
                    .sub(Interval::point(a))
                    .div(Interval::point(b).sub(Interval::point(a)))
                    .intersect(Interval::UNIT)
                    .ok_or("unresolved Form join knot ratio")?;
                *right = mix(*left, *right, low, a, b, t);
            }
        }
    }
    row.last()
        .copied()
        .ok_or_else(|| "empty Form join coefficient row".into())
}

fn blend(left: Control, right: Control, t: Interval) -> Control {
    // The blend is affine in a shared parameter. Its extremes over
    // the parameter interval occur at its two ends, even when the
    // coefficient intervals have a large common world translation.
    let lo = Interval::point(t.lo);
    let hi = Interval::point(t.hi);
    let one = Interval::point(1.);
    let (slo, shi) = (one.sub(lo), one.sub(hi));
    zip(left, right, |a, b| {
        let hull = a.hull(b);
        let low = a.mul(slo).add(b.mul(lo));
        let range = if t.lo == t.hi {
            low
        } else {
            low.hull(a.mul(shi).add(b.mul(hi)))
        };
        range.intersect(hull).unwrap_or(hull)
    })
}

/// Split at a representable native UV coordinate. Both child restrictions are
/// evaluated independently from the canonical net at these stored endpoints.
pub(super) fn children(uv: [[f64; 2]; 2], axis: usize) -> Option<[[[f64; 2]; 2]; 2]> {
    let [lo, hi] = *uv.get(axis)?;
    let cut = lo.midpoint(hi);
    if !(lo < cut && cut < hi) {
        return None;
    }
    let [mut left, mut right] = [uv; 2];
    left.get_mut(axis)?[1] = cut;
    right.get_mut(axis)?[0] = cut;
    Some([left, right])
}
