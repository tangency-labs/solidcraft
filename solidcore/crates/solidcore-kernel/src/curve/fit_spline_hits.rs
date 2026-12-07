//! Isolate interval lengths for which a polynomial fit spline span passes through a point.
//!
//! The continuity solve is linear in the hidden derivatives. Eliminate the rows on
//! either side of the edited span once, then use outward interval arithmetic for the
//! remaining rows. Bézier subdivision excludes boxes that cannot contain the target.
//! A work limit leaves a search unresolved rather than certifying absence of a hit.

use super::{bad, degree_order, validate_parameters, validate_points, MAX_BLOCK};
use crate::eval::ray_tensor::Interval as I;
use crate::math::Vec2;
use crate::Result;

const MAX_DEGREE: usize = 9;
const CONTROL_COUNT: usize = MAX_DEGREE + 1;
const RHS_COLUMNS: usize = MAX_BLOCK + 2;
const MAX_INTERVAL_BOXES: usize = 16_384;
const MAX_LOCAL_BOXES: usize = 128;
const MAX_LOCAL_DEPTH: usize = 28;
// A representable interval for each hit, with relative width below the drag's
// geometric tolerance. The caller evaluates the enclosed candidates in the sketch.
const INTERVAL_RESOLUTION: f64 = 1e-9;

type Point = [I; 2];
type Matrix = [[I; MAX_BLOCK]; MAX_BLOCK];
type Vectors = [Point; MAX_BLOCK];
type Values = [Point; MAX_BLOCK + 1];
type Controls = [Point; CONTROL_COUNT];

fn point(p: Vec2) -> Point {
    [I::point(p.x), I::point(p.y)]
}

#[derive(Default)]
struct Joint {
    lo: Matrix,
    diag: Matrix,
    hi: Matrix,
    rhs: Vectors,
}

struct Reduction {
    matrix: Matrix,
    offset: Vectors,
}

impl Reduction {
    fn apply(&self, joint: &mut Joint, n: usize, from_left: bool) {
        let side = if from_left { joint.lo } else { joint.hi };
        for row in 0..n {
            for col in 0..n {
                for k in 0..n {
                    joint.diag[row][col] =
                        joint.diag[row][col].sub(side[row][k].mul(self.matrix[k][col]));
                }
            }
            for axis in 0..2 {
                for k in 0..n {
                    joint.rhs[row][axis] =
                        joint.rhs[row][axis].sub(side[row][k].mul(self.offset[k][axis]));
                }
            }
        }
    }
}

/// Express each unknown as an offset minus a matrix times its remaining neighbour.
/// A pivot that cannot be proved nonzero leaves the corresponding interval unclassified.
fn reduce(mut coefficients: Matrix, link: Matrix, rhs: Vectors, n: usize) -> Option<Reduction> {
    let mut out = [[I::ZERO; RHS_COLUMNS]; MAX_BLOCK];
    for row in 0..n {
        out[row][..MAX_BLOCK].copy_from_slice(&link[row]);
        out[row][MAX_BLOCK..].copy_from_slice(&rhs[row]);
    }
    for col in 0..n {
        let pivot_size = |row: usize| {
            let x = coefficients[row][col];
            if x.is_finite() && (x.lo > 0.0 || x.hi < 0.0) {
                x.lo.abs().min(x.hi.abs())
            } else {
                0.0
            }
        };
        let pivot = (col..n).max_by(|&a, &b| pivot_size(a).total_cmp(&pivot_size(b)))?;
        if pivot_size(pivot) == 0.0 {
            return None;
        }
        coefficients.swap(pivot, col);
        out.swap(pivot, col);
        let scale = coefficients[col][col];
        for k in col..n {
            coefficients[col][k] = coefficients[col][k].div(scale);
        }
        for k in 0..RHS_COLUMNS {
            out[col][k] = out[col][k].div(scale);
        }
        for row in 0..n {
            if row == col {
                continue;
            }
            let factor = coefficients[row][col];
            for k in col + 1..n {
                coefficients[row][k] = coefficients[row][k].sub(factor.mul(coefficients[col][k]));
            }
            for k in 0..RHS_COLUMNS {
                out[row][k] = out[row][k].sub(factor.mul(out[col][k]));
            }
        }
    }
    let mut reduced = Reduction {
        matrix: Matrix::default(),
        offset: Vectors::default(),
    };
    for row in 0..n {
        reduced.matrix[row].copy_from_slice(&out[row][..MAX_BLOCK]);
        reduced.offset[row].copy_from_slice(&out[row][MAX_BLOCK..]);
    }
    Some(reduced)
}

fn binomial(n: usize, k: usize) -> f64 {
    // Up to degree nine, these integer numerators and their integer quotients are exact in f64.
    (1..=k).fold(1.0, |value, i| (value * (n + 1 - i) as f64) / i as f64)
}

fn signed(n: usize) -> f64 {
    if n.is_multiple_of(2) {
        1.0
    } else {
        -1.0
    }
}

/// Unit-span endpoint derivative response to one endpoint datum. With an interval
/// of length h the coefficient of order k in derivative r is this times h^(k-r).
fn unit_response(d: usize, r: usize, k: usize, from_end: bool, at_end: bool) -> I {
    let m = (d - 1) / 2;
    let sum = (0..=r)
        .map(|j| {
            let index = if at_end { d - j } else { j };
            let inward = if from_end { d - index } else { index };
            if !(k..=m).contains(&inward) {
                return 0.0;
            }
            let sign = if at_end { signed(j) } else { signed(r - j) };
            sign * binomial(r, j) * binomial(inward, k) * if from_end { signed(k) } else { 1.0 }
        })
        .sum::<f64>();
    I::point(sum * ((k + 1)..=r).map(|j| (d + 1 - j) as f64).product::<f64>())
}

fn powers(h: I) -> [I; CONTROL_COUNT] {
    let mut powers = [I::point(1.0); CONTROL_COUNT];
    for order in 1..CONTROL_COUNT {
        powers[order] = powers[order - 1].mul(h);
    }
    powers
}

struct Family {
    degree: usize,
    hidden: usize,
    values: Vec<Values>,
    intervals: Vec<f64>,
    span: usize,
    left: Option<Reduction>,
    right: Option<Reduction>,
    // [equation order][side of joint][endpoint of span][datum order]
    basis: [[[[I; MAX_BLOCK + 1]; 2]; 2]; MAX_BLOCK],
}

impl Family {
    fn new(
        points: &[Vec2],
        tips: &[Vec<Vec2>],
        degree: usize,
        continuity: usize,
        parameters: &[f64],
        span: usize,
    ) -> Result<Option<Self>> {
        let m = degree_order(degree)?;
        validate_points(points)?;
        let intervals = validate_parameters(points, parameters)?;
        if span >= intervals.len()
            || !(m..degree).contains(&continuity)
            || tips.len() != points.len()
        {
            return bad("invalid fit spline span hit search");
        }
        let hidden = continuity - m;
        let mut values = Vec::new();
        for (i, (p, row)) in points.iter().copied().zip(tips).enumerate() {
            if row.len() != m || row.iter().any(|tip| !super::bounded(*tip)) {
                return bad("invalid derivative tips for span hit search");
            }
            let mut data = [point(Vec2::ZERO); MAX_BLOCK + 1];
            data[0] = point(p);
            let endpoint = i == 0 || i + 1 == points.len();
            for (k, tip) in row.iter().copied().enumerate().map(|(k, tip)| (k + 1, tip)) {
                if endpoint || k <= m - hidden {
                    let factor = 3.0_f64.powi(k as i32)
                        * if i + 1 == points.len() {
                            signed(k)
                        } else {
                            1.0
                        };
                    let components = point(tip);
                    for axis in 0..2 {
                        data[k][axis] = components[axis].sub(data[0][axis]).mul(I::point(factor));
                    }
                }
            }
            values.push(data);
        }
        let basis = std::array::from_fn(|r| {
            std::array::from_fn(|side| {
                std::array::from_fn(|end| {
                    std::array::from_fn(|k| {
                        if r < hidden && k <= m {
                            unit_response(degree, m + 1 + r, k, end == 1, side == 0)
                        } else {
                            I::ZERO
                        }
                    })
                })
            })
        });
        let mut family = Self {
            degree,
            hidden,
            values,
            intervals,
            span,
            left: None,
            right: None,
            basis,
        };
        if hidden == 0 {
            return Ok(Some(family));
        }
        // Joint i matches the end of span i - 1 to the start of span i.
        for i in 1..span {
            let Some(mut row) = family.joint(i, None) else {
                return Ok(None);
            };
            if let Some(left) = &family.left {
                left.apply(&mut row, hidden, true);
            }
            let Some(left) = reduce(row.diag, row.hi, row.rhs, hidden) else {
                return Ok(None);
            };
            family.left = Some(left);
        }
        for i in (span + 2..family.values.len().saturating_sub(1)).rev() {
            let Some(mut row) = family.joint(i, None) else {
                return Ok(None);
            };
            if let Some(right) = &family.right {
                right.apply(&mut row, hidden, false);
            }
            let Some(right) = reduce(row.diag, row.lo, row.rhs, hidden) else {
                return Ok(None);
            };
            family.right = Some(right);
        }
        Ok(Some(family))
    }

    fn joint(&self, index: usize, edited: Option<I>) -> Option<Joint> {
        let left = index.checked_sub(1)?;
        let outer = self.values.len() - 1;
        let m = (self.degree - 1) / 2;
        let mut row = Joint::default();
        for (side, s) in [(0, left), (1, index)] {
            let h = if s == self.span {
                edited?
            } else {
                I::point(*self.intervals.get(s)?)
            };
            let h_powers = powers(I::point(1.0).div(h));
            let sign = I::point(if side == 0 { 1.0 } else { -1.0 });
            for r in 0..self.hidden {
                let order = m + 1 + r;
                for end in 0..2 {
                    let fit = s + end;
                    let data = self.values.get(fit)?;
                    for k in 0..=m {
                        let a = self.basis[r][side][end][k]
                            .mul(sign)
                            .mul(h_powers[order - k]);
                        if fit > 0 && fit < outer && k > m - self.hidden {
                            let target = if fit < index {
                                &mut row.lo
                            } else if fit == index {
                                &mut row.diag
                            } else {
                                &mut row.hi
                            };
                            target[r][m - k] = target[r][m - k].add(a);
                        } else {
                            for axis in 0..2 {
                                row.rhs[r][axis] = row.rhs[r][axis].sub(a.mul(data[k][axis]));
                            }
                        }
                    }
                }
            }
        }
        Some(row)
    }

    fn controls(&self, h: I) -> Option<Controls> {
        let end = self.span + 1;
        let m = (self.degree - 1) / 2;
        let mut a = *self.values.get(self.span)?;
        let mut b = *self.values.get(end)?;
        if self.hidden > 0 {
            let mut first = if self.span > 0 {
                Some(self.joint(self.span, Some(h))?)
            } else {
                None
            };
            let mut second = if end + 1 < self.values.len() {
                Some(self.joint(end, Some(h))?)
            } else {
                None
            };
            if let (Some(row), Some(left)) = (&mut first, &self.left) {
                left.apply(row, self.hidden, true);
            }
            if let (Some(row), Some(right)) = (&mut second, &self.right) {
                right.apply(row, self.hidden, false);
            }
            let first = if let Some(row) = first {
                Some(reduce(row.diag, row.hi, row.rhs, self.hidden)?)
            } else {
                None
            };
            if let Some(row) = &mut second {
                if let Some(first) = &first {
                    first.apply(row, self.hidden, true);
                }
                let second = reduce(row.diag, Matrix::default(), row.rhs, self.hidden)?;
                for j in 0..self.hidden {
                    b[m - j] = second.offset[j];
                }
            }
            if let Some(first) = first {
                for j in 0..self.hidden {
                    a[m - j] = first.offset[j];
                    if end + 1 < self.values.len() {
                        for k in 0..self.hidden {
                            for axis in 0..2 {
                                a[m - j][axis] =
                                    a[m - j][axis].sub(first.matrix[j][k].mul(b[m - k][axis]));
                            }
                        }
                    }
                }
            }
        }
        let h_powers = powers(h);
        let denominator =
            |k: usize| I::point((0..k).map(|j| (self.degree - j) as f64).product::<f64>());
        let mut controls = [[I::ZERO; 2]; CONTROL_COUNT];
        for j in 0..=m {
            for k in 0..=j {
                let weight = I::point(binomial(j, k))
                    .mul(h_powers[k])
                    .div(denominator(k));
                for axis in 0..2 {
                    controls[j][axis] = controls[j][axis].add(weight.mul(a[k][axis]));
                    controls[self.degree - j][axis] = controls[self.degree - j][axis]
                        .add(weight.mul(I::point(signed(k))).mul(b[k][axis]));
                }
            }
        }
        Some(controls)
    }
}

fn may_hit(controls: Controls, degree: usize, target: Vec2) -> bool {
    let mut pending = vec![(controls, 0)];
    for _ in 0..MAX_LOCAL_BOXES {
        let Some((mut row, depth)) = pending.pop() else {
            return false;
        };
        if row
            .iter()
            .take(degree + 1)
            .any(|p| !p[0].is_finite() || !p[1].is_finite())
        {
            return true;
        }
        let hull = |axis: usize| {
            row.iter()
                .take(degree + 1)
                .skip(1)
                .fold(row[0][axis], |hull, p| hull.hull(p[axis]))
        };
        let x = hull(0);
        let y = hull(1);
        if target.x < x.lo || target.x > x.hi || target.y < y.lo || target.y > y.hi {
            continue;
        }
        // At this point subdivision in h is more effective than another split in u.
        let interval_width = |axis: usize| {
            row.iter()
                .take(degree + 1)
                .map(|p| p[axis].hi - p[axis].lo)
                .fold(0.0, f64::max)
        };
        if depth == MAX_LOCAL_DEPTH
            || ((x.hi - x.lo) <= 2.0 * interval_width(0)
                && (y.hi - y.lo) <= 2.0 * interval_width(1))
        {
            return true;
        }
        let mut left = [[I::ZERO; 2]; CONTROL_COUNT];
        let mut right = left;
        left[0] = row[0];
        right[degree] = row[degree];
        for level in 1..=degree {
            for j in 0..=degree - level {
                for axis in 0..2 {
                    row[j][axis] = row[j][axis].add(row[j + 1][axis]).mul(I::point(0.5));
                }
            }
            left[level] = row[0];
            right[degree - level] = row[degree - level];
        }
        pending.push((right, depth + 1));
        pending.push((left, depth + 1));
    }
    !pending.is_empty()
}

/// Progress through the bounded search for candidate parameter intervals.
pub enum SpanHitProgress {
    /// More boxes remain to classify.
    Pending,
    /// The brackets enclose every possible hit, possibly including indistinguishable misses.
    Complete(Vec<[f64; 2]>),
    /// Narrow brackets found before the precision or work limit. Coverage is incomplete.
    Unresolved(Vec<[f64; 2]>),
}

/// Persistent search so callers can limit the amount of work done on each mouse frame.
pub struct SpanHitSearch {
    family: Family,
    target: Vec2,
    pending: Vec<[f64; 2]>,
    hits: Vec<[f64; 2]>,
    visited: usize,
    unresolved: bool,
}

impl SpanHitSearch {
    /// Set up the search with the geometry at the start of the drag.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        points: &[Vec2],
        tips: &[Vec<Vec2>],
        degree: usize,
        continuity: usize,
        parameters: &[f64],
        span: usize,
        bounds: [f64; 2],
        target: Vec2,
    ) -> Result<Option<Self>> {
        if !super::finite(target)
            || !bounds[0].is_finite()
            || !bounds[1].is_finite()
            || bounds[0] <= 0.0
            || bounds[1] <= bounds[0]
        {
            return bad("invalid span hit search bounds");
        }
        // A cursor on a fit endpoint hits the span for every interval.
        if points.get(span) == Some(&target)
            || span.checked_add(1).and_then(|end| points.get(end)) == Some(&target)
        {
            return Ok(None);
        }
        Ok(
            Family::new(points, tips, degree, continuity, parameters, span)?.map(|family| {
                let mut pending = Vec::new();
                let [mut lo, end] = bounds;
                let start = family.intervals.get(span).copied().unwrap_or(1.0);
                while lo < end {
                    let hi = (lo * 2.0).min(end);
                    pending.push([lo, hi]);
                    lo = hi;
                }
                let distance = |[lo, hi]: [f64; 2]| (lo.sqrt() * hi.sqrt() / start).ln().abs();
                pending.sort_by(|&a, &b| distance(b).total_cmp(&distance(a)));
                Self {
                    family,
                    target,
                    pending,
                    hits: Vec::new(),
                    visited: 0,
                    unresolved: false,
                }
            }),
        )
    }

    /// Advance by a bounded number of interval boxes, retaining all unresolved boxes.
    pub fn advance(&mut self, boxes: usize) -> SpanHitProgress {
        for _ in 0..boxes.min(16) {
            let Some([lo, hi]) = self.pending.pop() else {
                let hits = std::mem::take(&mut self.hits);
                return if self.unresolved {
                    SpanHitProgress::Unresolved(hits)
                } else {
                    SpanHitProgress::Complete(hits)
                };
            };
            self.visited += 1;
            if self.visited > MAX_INTERVAL_BOXES {
                return SpanHitProgress::Unresolved(std::mem::take(&mut self.hits));
            }
            let controls = self.family.controls(I { lo, hi });
            if controls.is_some_and(|c| !may_hit(c, self.family.degree, self.target)) {
                continue;
            }
            let mid = lo.sqrt() * hi.sqrt();
            if hi - lo <= INTERVAL_RESOLUTION * lo || !(lo < mid && mid < hi) {
                if let Some(last) = self.hits.last_mut().filter(|last| last[1] == lo) {
                    last[1] = hi;
                } else {
                    self.hits.push([lo, hi]);
                }
            } else if controls.is_none()
                && hi - lo <= 0.01 * lo
                && self.family.controls(I::point(mid)).is_none()
            {
                // A range where even the midpoint has an unprovable pivot must not consume the
                // search budget. Record its uncertainty and keep isolating other intervals.
                self.unresolved = true;
            } else {
                self.pending.push([mid, hi]);
                self.pending.push([lo, mid]);
            }
        }
        SpanHitProgress::Pending
    }
}

#[cfg(test)]
mod tests {
    use super::super::fit_point_spline_beziers_with_parameters;
    use super::*;

    #[test]
    fn cubic_search_keeps_both_known_cursor_hits() {
        // Cubic Hermite substitution gives this target at (h,u) = (1,1/4) and (2,3/4).
        let points = [Vec2::ZERO, Vec2::new(1.0, 0.0)];
        let tips = [
            vec![Vec2::new(77.0 / 72.0, 2.5 / 3.0)],
            vec![Vec2::new(1.0 - 55.0 / 72.0, 0.5 / 3.0)],
        ];
        let mut search = SpanHitSearch::new(
            &points,
            &tips,
            3,
            1,
            &[0.0, 1.0],
            0,
            [0.5, 4.0],
            Vec2::new(0.5, 0.375),
        )
        .unwrap()
        .unwrap();
        let hits = loop {
            match search.advance(16) {
                SpanHitProgress::Pending => {}
                SpanHitProgress::Complete(hits) => break hits,
                SpanHitProgress::Unresolved(_) => panic!("isolated cubic hits"),
            }
        };
        for h in [1.0, 2.0] {
            assert!(
                hits.iter()
                    .any(|&[lo, hi]| lo - 1e-12 <= h && hi + 1e-12 >= h),
                "{hits:?}"
            );
        }
    }

    #[test]
    fn c8_span_enclosure_keeps_controls_with_elimination_on_both_sides() {
        let points = [
            (-12., -3.),
            (-8., 2.),
            (-4., 1.),
            (0., -1.),
            (3., 2.),
            (7., 3.),
            (11., 1.),
        ]
        .map(|(x, y)| Vec2::new(x, y));
        let tips = points.map(|p| vec![p; 4]);
        let family = Family::new(&points, &tips, 9, 8, &[], 2).unwrap().unwrap();
        for h in [0.85, 1.0, 1.15] {
            let parameters = [0.0, 1.0, 2.0, 2.0 + h, 3.0 + h, 4.0 + h, 5.0 + h];
            let (spans, _) =
                fit_point_spline_beziers_with_parameters(&points, &tips, 9, 8, &parameters)
                    .unwrap();
            let enclosure = family
                .controls(I {
                    lo: h - 1e-8,
                    hi: h + 1e-8,
                })
                .unwrap();
            for (bounds, cp) in enclosure.iter().zip(&spans[2]) {
                assert!(
                    bounds[0].lo <= cp.x
                        && cp.x <= bounds[0].hi
                        && bounds[1].lo <= cp.y
                        && cp.y <= bounds[1].hi,
                    "{h} {bounds:?} {cp:?}"
                );
            }
        }
    }
}
