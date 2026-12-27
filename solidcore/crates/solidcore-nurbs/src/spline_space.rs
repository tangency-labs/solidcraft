//! Clamped spline operators and deterministic confluent interpolation.
//!
//! Piegl and Tiller, The NURBS Book §§2, 5.2, 5.5 and 9.2. Ordered LU
//! reduction and first-maximum pivot ownership retain the authoring operator's
//! arithmetic. Basis evaluation and Boehm insertion reuse the existing evaluator.
//!
//! [`Monotone`] is a monotone piecewise cubic through increasing data, for reparameterising
//! curves (the curve-network surface's, solidcore's `nurbs::network`): Fritsch and Carlson,
//! "Monotone piecewise cubic interpolation", SIAM J. Numer. Anal. 17 (1980), with the weighted
//! harmonic-mean slopes of Fritsch and Butland (1984).
//!
//! Moved unchanged from solidcore's `geom::spline_space`, which keeps its types as thin wrappers
//! that map a [`Refusal`] to the error it gave before (`NurbsFailure` of the same name, operation
//! `geom::spline_space`).
use crate::basis::{local_basis_array, Side};
use crate::find_span;
use crate::MAX_SPLINE_DEGREE;

/// Most basis functions in a densely factored interpolation space.
pub const MAX_SPACE_DIMENSION: usize = 2048;

/// Why a spline-space operation is refused. The kernel maps each to its own error.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// Control, condition or matrix counts do not agree.
    CurveDefinition,
    /// The degree is not one the space takes.
    Degree,
    /// An index is out of range.
    Index,
    /// The input data is not valid.
    Input,
    /// The knot vector is not valid here, or two spaces do not nest.
    Knots,
    /// Bounded storage could not be allocated.
    Memory,
    /// A calculation did not give finite values.
    Numerical,
    /// A parameter is not finite or lies outside its domain.
    Parameter,
    /// The interpolation conditions do not determine a spline.
    Singular,
    /// A declared dimension bound was exceeded.
    Storage,
}

/// A spline-space result.
pub type Result<T> = core::result::Result<T, Refusal>;

fn refuse<T>(reason: Refusal) -> Result<T> {
    Err(reason)
}
fn filled<T: Clone>(count: usize, value: T) -> Result<Vec<T>> {
    if count > MAX_SPACE_DIMENSION * MAX_SPACE_DIMENSION {
        return refuse(Refusal::Storage);
    }
    let mut out = Vec::new();
    out.try_reserve_exact(count).map_err(|_| Refusal::Memory)?;
    out.resize(count, value);
    Ok(out)
}
fn checked_swap<T: Copy>(values: &mut [T], a: usize, b: usize) -> Result<()> {
    let x = *values.get(a).ok_or(Refusal::Index)?;
    let y = *values.get(b).ok_or(Refusal::Index)?;
    *values.get_mut(a).ok_or(Refusal::Index)? = y;
    *values.get_mut(b).ok_or(Refusal::Index)? = x;
    Ok(())
}

/// Values on which the factored linear operator acts, without changing reduction order.
pub trait Linear: Copy {
    /// Additive identity.
    fn zero() -> Self;
    /// Ordered sum.
    #[must_use]
    fn plus(self, other: Self) -> Self;
    /// Ordered scalar product.
    #[must_use]
    fn times(self, scalar: f64) -> Self;
    /// Four raw components for shared homogeneous knot insertion.
    fn to_h(self) -> [f64; 4];
    /// Recover the linear value from homogeneous components.
    fn from_h(value: [f64; 4]) -> Self;
    /// Whether all components are finite.
    fn finite(self) -> bool;
}
impl Linear for [f64; 4] {
    fn zero() -> Self {
        [0.0; 4]
    }
    fn plus(self, other: Self) -> Self {
        let [a, b, c, d] = self;
        let [e, f, g, h] = other;
        [a + e, b + f, c + g, d + h]
    }
    fn times(self, scalar: f64) -> Self {
        self.map(|x| x * scalar)
    }
    fn to_h(self) -> [f64; 4] {
        self
    }
    fn from_h(value: [f64; 4]) -> Self {
        value
    }
    fn finite(self) -> bool {
        self.into_iter().all(f64::is_finite)
    }
}

/// Numbers carried by the spline space, as its raw components `[x, 0, 0, 0]`.
impl Linear for f64 {
    fn zero() -> Self {
        0.0
    }
    fn plus(self, other: Self) -> Self {
        self + other
    }
    fn times(self, scalar: f64) -> Self {
        self * scalar
    }
    fn to_h(self) -> [f64; 4] {
        [self, 0.0, 0.0, 0.0]
    }
    fn from_h([x, ..]: [f64; 4]) -> Self {
        x
    }
    fn finite(self) -> bool {
        self.is_finite()
    }
}

/// A clamped B-spline space: a degree and a knot vector whose first and last `degree + 1` knots
/// are the domain's ends, interior knots repeated at most `degree` times (the space's splines
/// are continuous).
#[derive(Clone, Debug, PartialEq)]
pub struct Space {
    degree: usize,
    knots: Vec<f64>,
}

impl Space {
    /// Validate the bounded clamped knot space.
    pub fn new(degree: usize, knots: Vec<f64>) -> Result<Space> {
        if !(1..=MAX_SPLINE_DEGREE).contains(&degree) {
            return Err(Refusal::Degree);
        }
        let n = knots
            .len()
            .checked_sub(degree + 1)
            .filter(|&n| n > degree)
            .ok_or(Refusal::Knots)?;
        if n > MAX_SPACE_DIMENSION {
            return Err(Refusal::Storage);
        }
        let mut work = 16_384;
        crate::clamped::validate(&knots, n, &mut work).map_err(|_| Refusal::Knots)?;
        Ok(Self { degree, knots })
    }

    /// Polynomials of `degree` on `[a, b]` (one Bézier piece).
    pub fn polynomial(degree: usize, a: f64, b: f64) -> Result<Space> {
        if !(1..=MAX_SPLINE_DEGREE).contains(&degree) {
            return Err(Refusal::Degree);
        }
        let mut knots = filled(degree + 1, a)?;
        knots.extend(std::iter::repeat_n(b, degree + 1));
        Space::new(degree, knots)
    }

    /// Splines of `degree` with a simple knot at every interior break: `breaks` increase
    /// strictly, the first and last are the domain's ends.
    pub fn with_breaks(degree: usize, breaks: &[f64]) -> Result<Space> {
        let (Some(&a), Some(&b)) = (breaks.first(), breaks.last()) else {
            return refuse(Refusal::Input);
        };
        if breaks.len() > MAX_SPACE_DIMENSION {
            return refuse(Refusal::Storage);
        }
        if breaks.windows(2).any(|w| !matches!(w,[a,b] if a < b)) {
            return refuse(Refusal::Input);
        }
        if !(1..=MAX_SPLINE_DEGREE).contains(&degree) {
            return Err(Refusal::Degree);
        }
        let mut knots = filled(degree + 1, a)?;
        knots.extend(
            breaks
                .iter()
                .skip(1)
                .take(breaks.len().saturating_sub(2))
                .copied(),
        );
        knots.extend(std::iter::repeat_n(b, degree + 1));
        Space::new(degree, knots)
    }

    /// Polynomial degree.
    pub fn degree(&self) -> usize {
        self.degree
    }

    /// Complete immutable clamped knot vector.
    pub fn knots(&self) -> &[f64] {
        &self.knots
    }

    /// The number of basis functions (control points of a spline in the space).
    pub fn count(&self) -> usize {
        self.knots.len() - self.degree - 1
    }

    /// The domain `[a, b]`.
    pub fn domain(&self) -> [f64; 2] {
        [
            self.knots.first().copied().unwrap_or(f64::NAN),
            self.knots.last().copied().unwrap_or(f64::NAN),
        ]
    }

    /// The `der`-th derivatives at `t` (clamped to the domain) of the basis functions that do not
    /// vanish there: the index of the first one and their values.
    pub fn basis(&self, t: f64, der: usize) -> Result<(usize, Vec<f64>)> {
        let [a, b] = self.domain();
        if !t.is_finite() {
            return refuse(Refusal::Parameter);
        }
        let t = t.max(a).min(b);
        let (p, n) = (self.degree, self.count());
        let span = find_span(&self.knots, p, n, t).ok_or(Refusal::Knots)?;
        let side = if t >= b { Side::Left } else { Side::Right };
        let first = span - p;
        let values = (first..=span).map(|i| {
            self.knots.get(i..i + p + 2).map_or(0.0, |k| {
                local_basis_array(k, t, side, der.min(MAX_SPLINE_DEGREE))
                    .get(der)
                    .copied()
                    .unwrap_or(0.0)
            })
        });
        Ok((first, values.collect()))
    }

    /// [`Space::basis`] from the left of `t`: at an interior knot, the derivatives of the
    /// polynomial piece that ends there (elsewhere the same as from the right).
    pub fn basis_left(&self, t: f64, der: usize) -> Result<(usize, Vec<f64>)> {
        let [a, b] = self.domain();
        if !t.is_finite() {
            return refuse(Refusal::Parameter);
        }
        let t = t.max(a).min(b);
        if t <= a {
            return self.basis(t, der);
        }
        let p = self.degree;
        // The span [k_s, k_{s+1}) with k_s < t ≤ k_{s+1}.
        let below = self.knots.partition_point(|&x| x < t);
        let span = below
            .checked_sub(1)
            .filter(|s| *s >= p)
            .ok_or(Refusal::Knots)?;
        let first = span - p;
        let values = (first..=span).map(|i| {
            self.knots.get(i..i + p + 2).map_or(0.0, |k| {
                local_basis_array(k, t, Side::Left, der.min(MAX_SPLINE_DEGREE))
                    .get(der)
                    .copied()
                    .unwrap_or(0.0)
            })
        });
        Ok((first, values.collect()))
    }

    /// The `der`-th derivative at `t` of the spline with control values `ctrl`.
    pub fn eval<T: Linear>(&self, ctrl: &[T], t: f64, der: usize) -> Result<T> {
        self.eval_mapped(ctrl, t, der, |v| v.to_h()).map(T::from_h)
    }

    /// Evaluate only local controls through a representation callback, without copying a net.
    pub fn eval_mapped<C>(
        &self,
        ctrl: &[C],
        t: f64,
        der: usize,
        value: impl Fn(&C) -> [f64; 4],
    ) -> Result<[f64; 4]> {
        if ctrl.len() != self.count() {
            return refuse(Refusal::CurveDefinition);
        }
        let (first, values) = self.basis(t, der)?;
        let result = values
            .iter()
            .zip(ctrl.iter().skip(first))
            .fold(<[f64; 4] as Linear>::zero(), |sum, (n, c)| {
                sum.plus(value(c).times(*n))
            });
        if !Linear::finite(result) {
            return refuse(Refusal::Numerical);
        }
        Ok(result)
    }

    /// The splines of this space with `breaks` added as simple knots (those already knots are
    /// left as they are). The result contains this space.
    pub fn refined(&self, breaks: &[f64]) -> Result<Space> {
        let [a, b] = self.domain();
        if breaks.len() > MAX_SPACE_DIMENSION {
            return Err(Refusal::Storage);
        }
        let mut knots = self.knots.clone();
        for &x in breaks {
            if x > a && x < b && !knots.contains(&x) {
                knots.push(x);
            }
        }
        cad_geom::sort::f64_total(&mut knots);
        Space::new(self.degree, knots)
    }
}

/// A condition on a spline: the value (`der` = 0) or a derivative at `t`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cond {
    /// Condition parameter.
    pub t: f64,
    /// Derivative order.
    pub der: usize,
}

/// Interpolation in a space: the spline whose values and derivatives at the conditions are given
/// (as many conditions as the space has basis functions). The system is factored once; each
/// [`Interpolant::fit`] solves it for new data, so one interpolant serves many curves and the
/// rows of a surface alike (the operator is linear).
#[derive(Clone, Debug)]
pub struct Interpolant {
    space: Space,
    conds: Vec<Cond>,
    lu: Lu,
    /// Rows past the conditions whose data is 0: a periodic interpolant's seam rows
    /// ([`Interpolant::periodic`]); none otherwise.
    seam: usize,
}

impl Interpolant {
    /// Factor a determined confluent interpolation system.
    pub fn new(space: Space, conds: Vec<Cond>) -> Result<Interpolant> {
        let n = space.count();
        if conds.len() != n {
            return refuse(Refusal::CurveDefinition);
        }
        let mut a = filled(n * n, 0.0)?;
        for (r, c) in conds.iter().enumerate() {
            let (first, values) = space.basis(c.t, c.der)?;
            for (k, v) in values.iter().enumerate() {
                if let Some(x) = a.get_mut(r * n + first + k) {
                    *x = *v;
                }
            }
        }
        let lu = Lu::new(n, a)?;
        Ok(Interpolant {
            space,
            conds,
            lu,
            seam: 0,
        })
    }

    /// Periodic interpolation: the spline of `space` (domain `[a, b]`, degree `p`) whose values
    /// at `nodes` (in `[a, b)`, increasing) are given and whose value and first `p - 1`
    /// derivatives at `b` are those at `a`, so that it closes on itself with the continuity of
    /// its interior knots (C^{p-1} across the seam where they are simple). The `p` seam rows,
    /// `B(b) - B(a)` for each derivative order, take 0 as data ([`Interpolant::fit`] adds them),
    /// so the space needs `nodes + p` basis functions: a space with simple knots at
    /// `a = t_0 < ... < t_n = b` interpolated at `t_0 .. t_{n-1}` (Schoenberg's periodic
    /// interpolation at the knots, which odd degrees always solve; de Boor, A Practical Guide to
    /// Splines, ch. IV). In the clamped form the spline's first and last control values are its
    /// value at the seam, equal to rounding.
    pub fn periodic(space: Space, nodes: Vec<f64>) -> Result<Interpolant> {
        let (n, p) = (space.count(), space.degree());
        let [a, b] = space.domain();
        if nodes.len().checked_add(p) != Some(n) {
            return refuse(Refusal::CurveDefinition);
        }
        if nodes.iter().any(|t| !(t.is_finite() && *t >= a && *t < b))
            || nodes.windows(2).any(|w| !matches!(w, [x, y] if x < y))
        {
            return refuse(Refusal::Parameter);
        }
        let mut a_mat = filled(n * n, 0.0)?;
        for (r, &t) in nodes.iter().enumerate() {
            let (first, values) = space.basis(t, 0)?;
            let row = a_mat.get_mut(r * n..(r + 1) * n).ok_or(Refusal::Index)?;
            for (x, v) in row.iter_mut().skip(first).zip(&values) {
                *x = *v;
            }
        }
        // Each seam row equilibrated: divided by its own largest coefficient. A derivative of
        // order d of the basis grows as the spans next to the seam to the power -d (a short
        // domain, or one short span beside the seam as with breaks `[0, 1e-8, 0.5, 1]`, gives
        // curvature coefficients near 6e16), and an unscaled row would set the factorisation's
        // pivot floor, relative to the matrix's largest entry, far above the value rows' pivots.
        // Equilibrated, every row's largest entry is 1 and the value rows' at least 1/(p + 1)
        // (a partition of unity over p + 1 functions). The rows take 0 as data, so the solution
        // is unchanged.
        let mut seam_row = filled(n, 0.0)?;
        for der in 0..p {
            seam_row.fill(0.0);
            for (t, sign) in [(b, 1.0), (a, -1.0)] {
                let (first, values) = space.basis(t, der)?;
                for (x, v) in seam_row.iter_mut().skip(first).zip(&values) {
                    *x += sign * v;
                }
            }
            let big = seam_row.iter().fold(0.0_f64, |m, x| m.max(x.abs()));
            let unit = if big > 0.0 && big.is_finite() {
                1.0 / big
            } else {
                1.0
            };
            let r = nodes.len() + der;
            let row = a_mat.get_mut(r * n..(r + 1) * n).ok_or(Refusal::Index)?;
            for (x, v) in row.iter_mut().zip(&seam_row) {
                *x = v * unit;
            }
        }
        let lu = Lu::new(n, a_mat)?;
        let conds = nodes.into_iter().map(|t| Cond { t, der: 0 }).collect();
        Ok(Interpolant {
            space,
            conds,
            lu,
            seam: p,
        })
    }

    /// Interpolation by a single polynomial piece of the lowest degree that meets `conds` (degree
    /// one less than their number, at least one: a lone value is held constant), on `[a, b]`;
    /// with more than four conditions, a cubic spline whose interior knots average the
    /// conditions' parameters (taken as a sequence with one entry per condition, NURBS Book eq.
    /// 9.8 applied to that confluent sequence, which keeps every basis function's support over
    /// the condition it is matched with).
    pub fn lowest(conds: Vec<Cond>, a: f64, b: f64) -> Result<Interpolant> {
        let mut conds = conds;
        if conds.len() > MAX_SPACE_DIMENSION {
            return Err(Refusal::Storage);
        }
        if conds.iter().any(|c| !c.t.is_finite() || c.t < a || c.t > b) {
            return refuse(Refusal::Parameter);
        }
        if conds.len() == 1 {
            let c = conds.first().copied().ok_or(Refusal::Input)?;
            // A constant: the value and a zero slope (the caller supplies zero data for it).
            conds.push(Cond { t: c.t, der: 1 });
        }
        let k = conds.len();
        if k <= 4 {
            return Interpolant::new(Space::polynomial(k.saturating_sub(1).max(1), a, b)?, conds);
        }
        let mut tau: Vec<f64> = conds.iter().map(|c| c.t).collect();
        cad_geom::sort::f64_total(&mut tau);
        let mut breaks = vec![a];
        for j in 1..k - 3 {
            breaks.push(
                (tau.get(j).copied().ok_or(Refusal::Parameter)?
                    + tau.get(j + 1).copied().ok_or(Refusal::Parameter)?
                    + tau.get(j + 2).copied().ok_or(Refusal::Parameter)?)
                    / 3.0,
            );
        }
        breaks.push(b);
        if breaks.windows(2).any(|w| !matches!(w,[a,b] if a < b)) {
            return refuse(Refusal::Parameter);
        }
        Interpolant::new(Space::with_breaks(3, &breaks)?, conds)
    }

    /// The complete cubic spline interpolant of a space with simple knots at `breaks`: values at
    /// the breaks and first derivatives at both ends of the domain (NURBS Book §9.2.2, end
    /// derivatives given). `space` must have as many basis functions as there are breaks and two
    /// more, as a cubic space with those breaks does.
    pub fn complete(space: Space, breaks: &[f64]) -> Result<Interpolant> {
        let [a, b] = space.domain();
        let mut conds: Vec<Cond> = breaks.iter().map(|&t| Cond { t, der: 0 }).collect();
        conds.push(Cond { t: a, der: 1 });
        conds.push(Cond { t: b, der: 1 });
        Interpolant::new(space, conds)
    }

    /// Space retained by the factored interpolation operator.
    pub fn space(&self) -> &Space {
        &self.space
    }

    /// Ordered interpolation conditions.
    pub fn conds(&self) -> &[Cond] {
        &self.conds
    }

    /// The control values of the spline meeting the conditions with `data` (one per condition).
    pub fn fit<T: Linear>(&self, data: &[T]) -> Result<Vec<T>> {
        if data.len() != self.conds.len() {
            return refuse(Refusal::CurveDefinition);
        }
        let out = if self.seam == 0 {
            self.lu.solve(data)?
        } else {
            let mut all = filled(data.len() + self.seam, T::zero())?;
            for (slot, value) in all.iter_mut().zip(data) {
                *slot = *value;
            }
            self.lu.solve(&all)?
        };
        if out.iter().any(|x| !x.finite()) {
            return refuse(Refusal::Numerical);
        }
        Ok(out)
    }
}

/// Ordered dense LU with partial pivoting; ties retain the first row.
#[derive(Clone, Debug)]
struct Lu {
    n: usize,
    a: Vec<f64>,
    piv: Vec<usize>,
}
impl Lu {
    fn new(n: usize, mut a: Vec<f64>) -> Result<Self> {
        if n > MAX_SPACE_DIMENSION {
            return Err(Refusal::Storage);
        }
        if n == 0 || n.checked_mul(n) != Some(a.len()) {
            return refuse(Refusal::CurveDefinition);
        }
        if a.iter().any(|x| !x.is_finite()) {
            return refuse(Refusal::Numerical);
        }
        let scale = a.iter().fold(0.0_f64, |m, x| m.max(x.abs()));
        if scale <= 0.0 || !scale.is_finite() {
            return refuse(Refusal::Singular);
        }
        let mut piv = filled(n, 0usize)?;
        for k in 0..n {
            let (mut best, mut big) = (k, 0.0);
            for r in k..n {
                let x = a.get(r * n + k).copied().ok_or(Refusal::Index)?.abs();
                if x > big {
                    (best, big) = (r, x);
                }
            }
            if !big.is_finite() || big <= scale * 1e-13 {
                return refuse(Refusal::Singular);
            }
            *piv.get_mut(k).ok_or(Refusal::Index)? = best;
            if best != k {
                for c in 0..n {
                    checked_swap(&mut a, k * n + c, best * n + c)?;
                }
            }
            let d = *a.get(k * n + k).ok_or(Refusal::Index)?;
            for r in k + 1..n {
                let f = *a.get(r * n + k).ok_or(Refusal::Index)? / d;
                *a.get_mut(r * n + k).ok_or(Refusal::Index)? = f;
                if f != 0.0 {
                    for c in k + 1..n {
                        let upper = *a.get(k * n + c).ok_or(Refusal::Index)?;
                        *a.get_mut(r * n + c).ok_or(Refusal::Index)? -= f * upper;
                    }
                }
            }
        }
        Ok(Self { n, a, piv })
    }
    fn solve<T: Linear>(&self, b: &[T]) -> Result<Vec<T>> {
        let n = self.n;
        if b.len() != n {
            return refuse(Refusal::CurveDefinition);
        }
        if b.iter().any(|x| !x.finite()) {
            return refuse(Refusal::Numerical);
        }
        let mut x = filled(n, T::zero())?;
        for (out, value) in x.iter_mut().zip(b) {
            *out = *value;
        }
        for (k, &p) in self.piv.iter().enumerate() {
            checked_swap(&mut x, k, p)?;
        }
        for r in 0..n {
            let row = self.a.get(r * n..r * n + r).ok_or(Refusal::Index)?;
            let prefix = x.get(..r).ok_or(Refusal::Index)?;
            let initial = *x.get(r).ok_or(Refusal::Index)?;
            let acc = row
                .iter()
                .zip(prefix)
                .fold(initial, |acc, (l, xc)| acc.plus(xc.times(-l)));
            *x.get_mut(r).ok_or(Refusal::Index)? = acc;
        }
        for r in (0..n).rev() {
            let row = self
                .a
                .get(r * n + r + 1..(r + 1) * n)
                .ok_or(Refusal::Index)?;
            let suffix = x.get(r + 1..).ok_or(Refusal::Index)?;
            let initial = *x.get(r).ok_or(Refusal::Index)?;
            let acc = row
                .iter()
                .zip(suffix)
                .fold(initial, |acc, (u, xc)| acc.plus(xc.times(-u)));
            let diagonal = *self.a.get(r * n + r).ok_or(Refusal::Index)?;
            *x.get_mut(r).ok_or(Refusal::Index)? = acc.times(1.0 / diagonal);
        }
        Ok(x)
    }
}

/// The control values in `to` of the spline with control values `ctrl` in `from`, which `to`
/// contains: the same domain, a degree at least as high, and every knot of `from` among those of
/// `to` (with a polynomial `from` when the degree rises). Exact: Bézier degree elevation (NURBS
/// Book §5.5) to the target degree, then Boehm knot insertion (§5.2) of the knots `to` adds.
pub fn embed<T: Linear>(from: &Space, ctrl: &[T], to: &Space) -> Result<Vec<T>> {
    if ctrl.len() != from.count() {
        return refuse(Refusal::CurveDefinition);
    }
    let ([a0, b0], [a1, b1]) = (from.domain(), to.domain());
    if a0 != a1 || b0 != b1 {
        return refuse(Refusal::Knots);
    }
    let mut p = from.degree();
    let mut knots = from.knots().to_vec();
    let mut pts: Vec<T> = ctrl.to_vec();
    if p > to.degree() {
        return refuse(Refusal::Knots);
    }
    if p < to.degree() {
        if from.count() != p + 1 {
            return Err(Refusal::Degree);
        }
        while p < to.degree() {
            pts = elevate_bezier(&pts);
            p += 1;
        }
        knots = filled(p + 1, a0)?;
        knots.extend(std::iter::repeat_n(b0, p + 1));
    }
    // The knots `to` adds: a merge of the two sorted vectors.
    let target = to.knots();
    let mut missing = Vec::new();
    let mut j = 0;
    for &x in target {
        match knots.get(j) {
            Some(&k) if k == x => j += 1,
            Some(&k) if k < x => return refuse(Refusal::Knots),
            _ => missing.push(x),
        }
    }
    if j != knots.len() {
        return refuse(Refusal::Knots);
    }
    let mut h: Vec<[f64; 4]> = pts.iter().map(|x| x.to_h()).collect();
    for x in missing {
        (knots, h) =
            crate::knot_cut::insert_guide_knot(p, &knots, &h, x).map_err(|_| Refusal::Knots)?;
    }
    if knots.as_slice() != target {
        return refuse(Refusal::Knots);
    }
    if h.iter().flatten().any(|x| !x.is_finite()) {
        return refuse(Refusal::Numerical);
    }
    Ok(h.into_iter().map(T::from_h).collect())
}

/// The matrix of [`embed`] from `from` to `to`: for each control value in `to`, the control
/// values of `from` it combines and their coefficients, zeros left out. Column `j` is [`embed`] of
/// the `j`-th unit vector, so the matrix carries any spline of `from` into `to` exactly as
/// [`embed`] does (Boehm knot insertion, NURBS Book §5.2), and is refused where it is. A fill
/// that ties one patch's boundary to another's finer one solves for the coarser points through
/// it.
pub fn embedding(from: &Space, to: &Space) -> Result<Vec<Vec<(usize, f64)>>> {
    let n = from.count();
    let mut rows: Vec<Vec<(usize, f64)>> = vec![Vec::new(); to.count()];
    let mut unit = vec![0.0; n];
    for j in 0..n {
        *unit.get_mut(j).ok_or(Refusal::Index)? = 1.0;
        let column = embed(from, &unit, to)?;
        *unit.get_mut(j).ok_or(Refusal::Index)? = 0.0;
        if column.len() != rows.len() {
            return refuse(Refusal::CurveDefinition);
        }
        for (row, c) in rows.iter_mut().zip(column) {
            if c != 0.0 {
                row.push((j, c));
            }
        }
    }
    Ok(rows)
}

/// The tensor-product interpolant of the data `f(k, l)`, condition `k` of `along` and condition
/// `l` of `across`: `along` applied to each column of data (fixed `l`), then `across` to each
/// row of the control values found (fixed control index along). The net is `net[a][b]`, `a`
/// along and `b` across. Interpolation is linear in the data, so the order of the two steps
/// does not change the net (up to rounding).
pub fn tensor_fit<T: Linear>(
    along: &Interpolant,
    across: &Interpolant,
    mut f: impl FnMut(usize, usize) -> T,
) -> Result<Vec<Vec<T>>> {
    let (ns, nt) = (along.conds().len(), across.conds().len());
    let mut cols: Vec<Vec<T>> = Vec::new();
    for l in 0..nt {
        let data: Vec<T> = (0..ns).map(|k| f(k, l)).collect();
        cols.push(along.fit(&data)?);
    }
    let mut net = Vec::new();
    for a in 0..along.space().count() {
        let data = cols
            .iter()
            .map(|c| c.get(a).copied().ok_or(Refusal::Index))
            .collect::<Result<Vec<T>>>()?;
        net.push(across.fit(&data)?);
    }
    Ok(net)
}

/// A tensor-product net evaluated from precomputed basis functions: `Σ N_k M_l net[i + k][j +
/// l]` for `n = (i, N)` along and `m = (j, M)` across, as [`Space::basis`] returns them (values
/// or derivatives). Entries outside the net count as zero.
pub fn contract<T: Linear>(net: &[Vec<T>], n: &(usize, Vec<f64>), m: &(usize, Vec<f64>)) -> T {
    let mut sum = T::zero();
    for (k, nk) in n.1.iter().enumerate() {
        let Some(col) = net.get(n.0 + k) else {
            continue;
        };
        for (l, ml) in m.1.iter().enumerate() {
            if let Some(p) = col.get(m.0 + l) {
                sum = sum.plus(p.times(nk * ml));
            }
        }
    }
    sum
}

/// A Bézier piece's control values one degree higher, the same polynomial (NURBS Book eq. 5.36):
/// `Qᵢ = (i/(p+1))·Pᵢ₋₁ + (1 − i/(p+1))·Pᵢ`.
fn elevate_bezier<T: Linear>(pts: &[T]) -> Vec<T> {
    let p = pts.len().saturating_sub(1);
    let at = |i: usize| pts.get(i).copied().unwrap_or_else(T::zero);
    (0..=p + 1)
        .map(|i| {
            let a = i as f64 / (p + 1) as f64;
            let prev = if i == 0 {
                T::zero()
            } else {
                at(i - 1).times(a)
            };
            prev.plus(at(i).times(1.0 - a))
        })
        .collect()
}

/// The largest factor on a [`Monotone`]'s end slope that keeps it increasing for any data: the
/// side of Fritsch and Carlson's square, which bounds the function through two points. Through
/// three points or more any factor below 5 would do (both derived at
/// [`Monotone::with_end_factors`]).
pub const MAX_END_FACTOR: f64 = 3.0;

/// A monotone piecewise cubic Hermite function through `(x_k, y_k)`, both strictly increasing
/// (Fritsch and Carlson): slopes are the weighted harmonic means of the neighbouring secants
/// (Fritsch and Butland), the secant at the ends. Its slope is positive everywhere, and through
/// two points it is the straight line. With end factors ([`Monotone::with_end_factors`]) an end
/// interval through three points or more is its cubic run at another speed.
#[derive(Clone, Debug, PartialEq)]
pub struct Monotone {
    x: Vec<f64>,
    y: Vec<f64>,
    m: Vec<f64>,
    /// The factor on each end slope that the end interval's change of speed carries (1: none).
    ends: [f64; 2],
}

impl Monotone {
    /// The monotone cubic through `(x, y)`.
    ///
    /// # Errors
    ///
    /// [`Refusal::Input`] for fewer than two points, counts that differ, or values that
    /// are not finite or do not increase strictly; [`Refusal::Numerical`] for points so
    /// close together that a slope is not a finite number.
    pub fn new(x: Vec<f64>, y: Vec<f64>) -> Result<Monotone> {
        let n = x.len();
        if n < 2 || y.len() != n {
            return refuse(Refusal::Input);
        }
        let increasing = |v: &[f64]| {
            v.iter().all(|t| t.is_finite()) && v.windows(2).all(|w| matches!(w, [a, b] if a < b))
        };
        if !increasing(&x) || !increasing(&y) {
            return refuse(Refusal::Input);
        }
        let h: Vec<f64> = x
            .windows(2)
            .filter_map(|w| match w {
                [a, b] => Some(b - a),
                _ => None,
            })
            .collect();
        let d: Vec<f64> = y
            .windows(2)
            .zip(&h)
            .filter_map(|(w, h)| match w {
                [a, b] => Some((b - a) / h),
                _ => None,
            })
            .collect();
        let mut m = Vec::new();
        m.push(d.first().copied().unwrap_or(0.0));
        for ((hh, dd), _) in h.windows(2).zip(d.windows(2)).zip(1..n - 1) {
            if let ([h0, h1], [d0, d1]) = (hh, dd) {
                let (w1, w2) = (2.0 * h1 + h0, h1 + 2.0 * h0);
                m.push((w1 + w2) / (w1 / d0 + w2 / d1));
            }
        }
        m.push(d.last().copied().unwrap_or(0.0));
        // Finite points can still give a secant that overflows (a rise over a width below
        // the smallest normal number), and then no slope is a number.
        if !h.iter().chain(&d).chain(&m).all(|c| c.is_finite()) {
            return refuse(Refusal::Numerical);
        }
        Ok(Monotone {
            x,
            y,
            m,
            ends: [1.0, 1.0],
        })
    }

    /// [`Monotone::new`] with the slope at each end made `factors` times that end's secant (a
    /// factor of exactly 1 leaves the end as it is). The values at the points are unchanged, and
    /// so is everything but the end intervals.
    ///
    /// Through two points both ends are ends: the cubic's end slopes are scaled. Any factors in
    /// `(0, MAX_END_FACTOR]` keep it increasing. Write `α` and `β` for the end slopes in secants.
    /// Fritsch and Carlson (1980) show the cubic is monotone when `α` and `β` both lie in
    /// `[0, 3]`. Past 3 it is monotone only for some `β` (their region reaches `α = 4` at
    /// `β = 1`), so the largest factor would depend on the data. A factor of 0 stops the
    /// function at that end.
    ///
    /// In `(0, 3]²` the slope is positive everywhere but at one corner. On an interval the slope
    /// is `Δ q(t)` with `q(t) = α + (6 − 4α − 2β) t + 3 (α + β − 2) t²`. Where `α + β > 2` its
    /// least value on `[0, 1]` is at `t* = (2α + β − 3) / (3 (α + β − 2))` when that lies inside,
    /// and it is `α − (2α + β − 3)² / (3 (α + β − 2))`. Fritsch and Carlson's ellipse is where
    /// that value is 0; it meets the square's sides `α = 3` and `β = 3` only at their ends: at
    /// `α = 3` the value is `β (3 − β) / (3 (β + 1))`, 0 only for `β = 0` or `β = 3`. Factors are
    /// above 0, so the one point left is `α = β = 3`, where `q(t) = 3 (1 − 2t)²` touches 0 at
    /// the midpoint. So the function stops only where both factors are [`MAX_END_FACTOR`].
    ///
    /// Through three points or more an end interval keeps its strength-1 cubic `c` and runs it
    /// at another speed (#24168 review). Scaling the cubic's end slope instead would move its
    /// second derivative at the inner node: a cubic Hermite's there is `(2 m₀ + 4 m₁ − 6 Δ) / h`,
    /// so `m₀ → σ m₀` adds `2 (σ − 1) m₀ / h` on one side only. The function would then be C1
    /// there with a jump the strength-1 function does not have, and a cubic spline with a
    /// simple knot there misses a curve placed by it by about that jump times `h² / 8`. On the
    /// first interval, with `s = (x − x₀) / h`, the function is `c(x₀ + h τ(s))` with the
    /// quartic `τ(s) = s + (σ − 1) s (1 − s)³`: the polynomial of least degree with `τ(0) = 0`,
    /// `τ(1) = 1`, `τ'(0) = σ`, `τ'(1) = 1` and `τ''(1) = 0`. Its slope at `x₀` is `σ c'(x₀)`,
    /// `σ` secants. At the inner node `τ' = 1` and `τ'' = 0`, so the value, slope and second
    /// derivative (`c'' τ'² + c' τ'' / h`) are `c`'s: the function is as smooth there as at
    /// strength 1. The last interval takes the mirror image, `1 − τ(1 − s)`.
    ///
    /// It increases for any factor in `(0, 5)`, whatever the data. Its slope is `c' τ'`, and
    /// `c' > 0`. `τ'(s) = 1 + (σ − 1) g(s)` with `g(s) = (1 − s)² (1 − 4s)`; `g' = (1 − s)
    /// (12 s − 6)` is 0 inside only at `s = ½`, so `g` runs from `g(½) = −¼` to `g(0) = 1`. So
    /// `τ' ≥ σ` for `σ < 1` and `τ' ≥ (5 − σ) / 4` for `σ > 1`. `τ` maps `[0, 1]` onto itself,
    /// so `c` is read on its own interval only.
    ///
    /// At factor 1 the function is C1 at its nodes as well: Fritsch and Butland's slopes do not
    /// match second derivatives. That jump comes from the data, not from a factor. It is 0
    /// where the points lie on a line. Through three evenly spaced points with the middle value
    /// `e` off the line it is `64 e²` (secants `1 ± 2e`, inner slope `1 − 4e²`); with uneven
    /// spacing it is first order in `e`. The change of speed leaves it as it is.
    ///
    /// # Errors
    ///
    /// As [`Monotone::new`]; [`Refusal::Input`] for a factor that is not a number in
    /// `(0, MAX_END_FACTOR]`; [`Refusal::Numerical`] for an end slope that overflows
    /// once scaled (a finite secant near the largest number times the factor).
    pub fn with_end_factors(x: Vec<f64>, y: Vec<f64>, factors: [f64; 2]) -> Result<Monotone> {
        if !factors.iter().all(|f| *f > 0.0 && *f <= MAX_END_FACTOR) {
            return refuse(Refusal::Input);
        }
        let mut f = Monotone::new(x, y)?;
        let last = f.m.len().saturating_sub(1);
        let [first_factor, last_factor] = factors;
        // The end slope is the factor times the end secant either way (scaled through two
        // points, the change of speed's `τ'(0) = σ` through more): a finite secant can
        // overflow there, and then the end slope is not a number.
        for (k, factor) in [(0, first_factor), (last, last_factor)] {
            if !f.m.get(k).is_some_and(|m| (m * factor).is_finite()) {
                return refuse(Refusal::Numerical);
            }
        }
        if f.m.len() > 2 {
            f.ends = factors;
            return Ok(f);
        }
        for (k, factor) in [(0, first_factor), (last, last_factor)] {
            if factor != 1.0 {
                if let Some(slot) = f.m.get_mut(k) {
                    *slot *= factor;
                }
            }
        }
        Ok(f)
    }

    /// The change of speed on interval `k` ([`Monotone::with_end_factors`]): `τ(s)`, `τ'(s)`
    /// and `τ''(s)` at `s` in `[0, 1]`, or `None` where the interval keeps its speed.
    fn speed(&self, k: usize, s: f64) -> Option<[f64; 3]> {
        let n = self.x.len();
        let [first, last] = self.ends;
        // τ(s) = s + (σ − 1) s (1 − s)³ and its derivatives, written with σ itself:
        // `τ' = 1 + (σ − 1) g = σ g + (1 − g)` with `g = (1 − s)² (1 − 4s)`, so at the end
        // (`g = 1`) it is σ exactly, where `σ − 1` would round to −1 for σ below 2^-53 and
        // give 0. `τ = σ s r³ + s (1 − r³)` the same way. `τ'' = (σ − 1) g'` keeps σ − 1:
        // rounding it moves `τ''` by a part of `τ''` itself.
        let quartic = |sigma: f64, s: f64| {
            let r = 1.0 - s;
            let (r3, g) = (r * r * r, r * r * (1.0 - 4.0 * s));
            [
                sigma * s * r3 + s * (1.0 - r3),
                sigma * g + (1.0 - g),
                (sigma - 1.0) * r * (12.0 * s - 6.0),
            ]
        };
        if n < 3 {
            None
        } else if k == 0 && first != 1.0 {
            Some(quartic(first, s))
        } else if k + 2 == n && last != 1.0 {
            // the mirror image 1 − τ(1 − s)
            let [t, d1, d2] = quartic(last, 1.0 - s);
            Some([1.0 - t, d1, -d2])
        } else {
            None
        }
    }

    /// The value and the first two derivatives at `t` (clamped to the points' range).
    pub fn eval(&self, t: f64) -> [f64; 3] {
        let n = self.x.len();
        let (Some(&lo), Some(&hi)) = (self.x.first(), self.x.last()) else {
            return [0.0; 3];
        };
        // held to [lo, hi], a NaN left one (an if-chain: the panic-site check reads named
        // bounds of `clamp` as unproven)
        let t = if t < lo {
            lo
        } else if t > hi {
            hi
        } else {
            t
        };
        let k = self
            .x
            .partition_point(|x| *x <= t)
            .saturating_sub(1)
            .min(n.saturating_sub(2));
        let g = |v: &[f64], i: usize| v.get(i).copied().unwrap_or(0.0);
        let (x0, x1, y0, y1, m0, m1) = (
            g(&self.x, k),
            g(&self.x, k + 1),
            g(&self.y, k),
            g(&self.y, k + 1),
            g(&self.m, k),
            g(&self.m, k + 1),
        );
        let h = x1 - x0;
        let s = (t - x0) / h;
        let speed = self.speed(k, s);
        let s = speed.map_or(s, |[tau, ..]| tau);
        let (s2, s3) = (s * s, s * s * s);
        let value = (2.0 * s3 - 3.0 * s2 + 1.0) * y0
            + (s3 - 2.0 * s2 + s) * h * m0
            + (-2.0 * s3 + 3.0 * s2) * y1
            + (s3 - s2) * h * m1;
        let d1 = ((6.0 * s2 - 6.0 * s) * y0
            + (3.0 * s2 - 4.0 * s + 1.0) * h * m0
            + (-6.0 * s2 + 6.0 * s) * y1
            + (3.0 * s2 - 2.0 * s) * h * m1)
            / h;
        let d2 = ((12.0 * s - 6.0) * y0
            + (6.0 * s - 4.0) * h * m0
            + (-12.0 * s + 6.0) * y1
            + (6.0 * s - 2.0) * h * m1)
            / (h * h);
        match speed {
            // the cubic at x₀ + h τ(s): the chain rule
            Some([_, ds, dds]) => [value, d1 * ds, d2 * ds * ds + d1 * dds / h],
            None => [value, d1, d2],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn number(x: f64) -> [f64; 4] {
        [x, 2.0 * x, -x, 1.0]
    }

    /// The embedding's coefficients give the same curve: a cubic with uneven knots, refined by
    /// breaks between and on its own, read at points across it; a space that does not hold the
    /// other's knots is refused.
    #[test]
    fn embedding_gives_the_same_curve_in_the_finer_space() {
        let from = Space::new(3, vec![0.0, 0.0, 0.0, 0.0, 0.3, 0.55, 1.0, 1.0, 1.0, 1.0]).unwrap();
        let to = from.refined(&[0.1, 0.3, 0.42, 0.8, 0.97]).unwrap();
        let points: Vec<[f64; 4]> = (0..from.count())
            .map(|i| {
                let x = i as f64;
                [x, x * x * 0.3 - 1.0, 0.2 * x * x * x - x, 1.0 + 0.1 * x]
            })
            .collect();
        let tie = embedding(&from, &to).unwrap();
        assert_eq!(tie.len(), to.count());
        let carried: Vec<[f64; 4]> = tie
            .iter()
            .map(|row| {
                row.iter()
                    .fold([0.0; 4], |s, &(m, c)| s.plus(points[m].times(c)))
            })
            .collect();
        for i in 0..=50 {
            let t = f64::from(i) / 50.0;
            let (a, b) = (
                from.eval(&points, t, 0).unwrap(),
                to.eval(&carried, t, 0).unwrap(),
            );
            for (x, y) in a.iter().zip(b) {
                assert!((x - y).abs() <= 1e-12, "t {t}: {a:?} {b:?}");
            }
        }
        let other = Space::new(3, vec![0.0, 0.0, 0.0, 0.0, 0.5, 1.0, 1.0, 1.0, 1.0]).unwrap();
        assert!(embedding(&from, &other).is_err());
    }

    #[test]
    fn confluent_cubic_fit_matches_independently_derived_hermite_controls() {
        // f(t)=2+3t-4t²+5t³; f(0)=2,f'(0)=3,f(1)=6,f'(1)=10.
        let conditions = vec![
            Cond { t: 1., der: 1 },
            Cond { t: 0., der: 0 },
            Cond { t: 1., der: 0 },
            Cond { t: 0., der: 1 },
        ];
        let operator = Interpolant::new(Space::polynomial(3, 0., 1.).unwrap(), conditions).unwrap();
        let controls = operator
            .fit(&[number(10.), number(2.), number(6.), number(3.)])
            .unwrap();
        for (actual, want) in controls.iter().zip([2., 3., 8. / 3., 6.]) {
            assert!((actual[0] - want).abs() < 1e-12);
        }
        for t in [0., 0.125, 0.5, 0.875, 1.] {
            let p = operator.space().eval(&controls, t, 0).unwrap();
            let expected = 2. + 3. * t - 4. * t * t + 5. * t * t * t;
            assert!((p[0] - expected).abs() < 1e-12);
            assert!((p[1] - 2. * expected).abs() < 1e-12);
            assert!((p[2] + expected).abs() < 1e-12);
        }
    }

    /// A bicubic polynomial lies in every tensor-product cubic space, so the complete
    /// interpolants of its values and end derivatives give it back, with its derivatives.
    #[test]
    fn tensor_fit_of_complete_interpolants_reproduces_a_bicubic() {
        let f = |u: f64, v: f64| 1.0 + 2.0 * u - v * v + 3.0 * u * u * u * v + u * v * v * v;
        let fu = |u: f64, v: f64| 2.0 + 9.0 * u * u * v + v * v * v;
        let fv = |u: f64, v: f64| -2.0 * v + 3.0 * u * u * u + 3.0 * u * v * v;
        let fuv = |u: f64, v: f64| 9.0 * u * u + 3.0 * v * v;
        let (ub, vb) = ([0.0, 0.25, 0.6, 1.0], [0.0, 0.5, 1.0]);
        let iu = Interpolant::complete(Space::with_breaks(3, &ub).unwrap(), &ub).unwrap();
        let iv = Interpolant::complete(Space::with_breaks(3, &vb).unwrap(), &vb).unwrap();
        let (cu, cv) = (iu.conds().to_vec(), iv.conds().to_vec());
        let net = tensor_fit(&iu, &iv, |k, l| {
            let (c, d) = (cu[k], cv[l]);
            match (c.der, d.der) {
                (0, 0) => f(c.t, d.t),
                (1, 0) => fu(c.t, d.t),
                (0, _) => fv(c.t, d.t),
                _ => fuv(c.t, d.t),
            }
        })
        .unwrap();
        for (u, v) in [(0.1, 0.9), (0.5, 0.3), (0.95, 0.05)] {
            let n0 = iu.space().basis(u, 0).unwrap();
            let n1 = iu.space().basis(u, 1).unwrap();
            let m0 = iv.space().basis(v, 0).unwrap();
            let m1 = iv.space().basis(v, 1).unwrap();
            assert!((contract(&net, &n0, &m0) - f(u, v)).abs() < 1e-12);
            assert!((contract(&net, &n1, &m0) - fu(u, v)).abs() < 1e-12);
            assert!((contract(&net, &n0, &m1) - fv(u, v)).abs() < 1e-12);
            assert!((contract(&net, &n1, &m1) - fuv(u, v)).abs() < 1e-12);
        }
    }

    /// Periodic cubic interpolation at `n` uniform knots of `cos 2πt`. On uniform knots the
    /// periodic spline is `Σ c_k B(t n − k)` with `c_k = λ cos(2πk/n)` (a Fourier mode stays a
    /// mode): at a knot the cubic B-splines weigh `(1, 4, 1) / 6`, so the value there is
    /// `λ cos(2πk/n) (4 + 2 cos 2δ) / 6` with `δ = π/n`, and interpolation gives
    /// `λ = 6 / (4 + 2 cos 2δ)`. Halfway between knots they weigh `(1, 23, 23, 1) / 48`, so with
    /// `θ` the angle there, `c_k + c_{k+1} = 2λ cos θ cos δ` and `c_{k−1} + c_{k+2} =
    /// 2λ cos θ cos 3δ` give `S = λ cos θ (2 cos 3δ + 46 cos δ) / 48`. The seam closes with
    /// its value, slope and curvature, and the clamped form's end controls are the seam's value.
    #[test]
    fn periodic_cubic_interpolation_is_the_closed_form_fourier_mode() {
        use cad_geom::det::cos;
        use std::f64::consts::PI;
        let n = 8usize;
        let breaks: Vec<f64> = (0..=n).map(|k| k as f64 / n as f64).collect();
        let space = Space::with_breaks(3, &breaks).unwrap();
        let nodes: Vec<f64> = breaks[..n].to_vec();
        let operator = Interpolant::periodic(space, nodes.clone()).unwrap();
        let data: Vec<f64> = nodes.iter().map(|t| cos(2.0 * PI * t)).collect();
        let c = operator.fit(&data).unwrap();
        let sp = operator.space();
        let d = PI / n as f64;
        let lambda = 6.0 / (4.0 + 2.0 * cos(2.0 * d));
        for k in 0..n {
            let t = (k as f64 + 0.5) / n as f64;
            let want = lambda * cos(2.0 * PI * t) * (2.0 * cos(3.0 * d) + 46.0 * cos(d)) / 48.0;
            assert!((sp.eval(&c, t, 0).unwrap() - want).abs() < 1e-12, "{t}");
            assert!((sp.eval(&c, nodes[k], 0).unwrap() - data[k]).abs() < 1e-12);
        }
        for der in 0..3 {
            let (a, b) = (
                sp.eval(&c, 0.0, der).unwrap(),
                sp.eval(&c, 1.0, der).unwrap(),
            );
            assert!(
                (a - b).abs() < 1e-9 * (1.0 + a.abs()),
                "order {der}: {a} {b}"
            );
        }
        assert!((c[0] - c[c.len() - 1]).abs() < 1e-12);
        // a constant stays itself; data of the wrong length and nodes past the seam are refused
        let one = operator.fit(&vec![2.5; n]).unwrap();
        assert!(one.iter().all(|x| (x - 2.5).abs() < 1e-12));
        assert_eq!(operator.fit(&[1.0]).unwrap_err(), Refusal::CurveDefinition);
        let sp2 = Space::with_breaks(3, &breaks).unwrap();
        let mut past = nodes.clone();
        past[n - 1] = 1.0;
        assert_eq!(
            Interpolant::periodic(sp2.clone(), past).unwrap_err(),
            Refusal::Parameter
        );
        assert_eq!(
            Interpolant::periodic(sp2, nodes[1..].to_vec()).unwrap_err(),
            Refusal::CurveDefinition
        );
    }

    /// Periodic interpolation on a short domain is the unit domain's scaled: one cubic span over
    /// `[0, 1e-6]` with its value at 0 given closes on itself only as a constant (its value,
    /// slope and curvature equal at both ends leave `c₁ + c₂ + c₃ = 0`, `2c₂ + 3c₃ = 0` and
    /// `6c₃ = 0` of its power form), so every control value is the given 2.5. Its seam rows,
    /// unscaled, grow as `1e6^d` and the factorisation called the system singular.
    #[test]
    fn periodic_interpolation_on_a_short_domain_is_the_unit_domains() {
        for h in [1e-6, 1.0, 1e6] {
            let operator =
                Interpolant::periodic(Space::polynomial(3, 0.0, h).unwrap(), vec![0.0]).unwrap();
            let c = operator.fit(&[2.5]).unwrap();
            assert!(c.iter().all(|x| (x - 2.5).abs() < 1e-12), "{h}: {c:?}");
        }
    }

    /// The periodic system as it was factored before its seam rows were equilibrated: the seam
    /// row of order d scaled by `(b - a)^d` only. The rows take 0 as data, so where this
    /// factorises its solution is the equilibrated system's.
    fn periodic_lu_scaled_by_the_domain(space: &Space, nodes: &[f64]) -> Result<Lu> {
        let (n, p) = (space.count(), space.degree());
        let [a, b] = space.domain();
        let mut m = vec![0.0; n * n];
        let mut put = |r: usize, (first, values): (usize, Vec<f64>), sign: f64| {
            for (k, v) in values.iter().enumerate() {
                m[r * n + first + k] += sign * v;
            }
        };
        for (r, &t) in nodes.iter().enumerate() {
            put(r, space.basis(t, 0)?, 1.0);
        }
        let mut scale = 1.0;
        for der in 0..p {
            put(nodes.len() + der, space.basis(b, der)?, scale);
            put(nodes.len() + der, space.basis(a, der)?, -scale);
            scale *= b - a;
        }
        Lu::new(n, m)
    }

    /// The largest weight a derivative of order `der` at the seam puts on a control value (of
    /// the basis at `a` or `b`): rounding of the controls by `ε` moves that derivative by up to
    /// this weight times `ε` times the controls' size, so a seam jump is judged against it.
    fn seam_weight(space: &Space, der: usize) -> f64 {
        let [a, b] = space.domain();
        [a, b]
            .iter()
            .flat_map(|&t| space.basis(t, der).unwrap().1)
            .fold(0.0_f64, |m, x| m.max(x.abs()))
    }

    /// A span of 1e-8 beside the seam: with cubic breaks `[0, 1e-8, 0.5, 1]` the first B-splines'
    /// second derivatives at 0 are of order `6 / h₁² = 6e16` (`h₁` = 1e-8), so the curvature
    /// seam row scaled by the domain's length (1) alone set the pivot floor near 6000 and the
    /// system was refused as singular. Equilibrated, it is built. A constant is periodic, so
    /// constant data gives every control value that constant (the interpolant is unique), to
    /// the system's conditioning: the slope seam row's weights at `b` are `3 / 0.5 = 6` against
    /// `3 / h₁ = 3e8` at `a`, so the controls next to `b` are fixed only through a coupling of
    /// `2e-8` and carry rounding of `ε / 2e-8 ≈ 1.1e-8` of their size (bounded here by 1e-7,
    /// a margin of ten). `cos 2πt` at the nodes is met at the nodes, and the seam closes: each
    /// seam row's residual, divided by its largest weight, is at rounding level (the derivative
    /// of order d at `a` is itself only known to that weight times `ε` times the controls'
    /// size).
    #[test]
    fn periodic_interpolation_beside_a_very_short_span_is_built() {
        use cad_geom::det::cos;
        use std::f64::consts::PI;
        let breaks = [0.0, 1e-8, 0.5, 1.0];
        let nodes = breaks[..3].to_vec();
        let space = Space::with_breaks(3, &breaks).unwrap();
        assert_eq!(
            periodic_lu_scaled_by_the_domain(&space, &nodes).unwrap_err(),
            Refusal::Singular
        );
        let operator = Interpolant::periodic(space, nodes.clone()).unwrap();
        let one = operator.fit(&[2.5; 3]).unwrap();
        assert!(one.iter().all(|x| (x - 2.5).abs() < 1e-7 * 2.5), "{one:?}");
        let data: Vec<f64> = nodes.iter().map(|t| cos(2.0 * PI * t)).collect();
        let c = operator.fit(&data).unwrap();
        let sp = operator.space();
        let size = c.iter().fold(1.0_f64, |m, x| m.max(x.abs()));
        for (t, y) in nodes.iter().zip(&data) {
            assert!(
                (sp.eval(&c, *t, 0).unwrap() - y).abs() < 1e-12 * size,
                "{t}"
            );
        }
        for der in 0..3 {
            let jump = sp.eval(&c, 1.0, der).unwrap() - sp.eval(&c, 0.0, der).unwrap();
            let w = seam_weight(sp, der);
            assert!(
                jump.abs() <= 1e-12 * w * size,
                "order {der}: {jump} (weight {w})"
            );
        }
    }

    /// On ordinary spacing the equilibrated seam rows change nothing: the rows take 0 as data,
    /// so scaling one leaves the solution, and the controls agree with the system scaled by the
    /// domain's length alone to rounding (1e-12 of their size), uniform and uneven breaks, on
    /// the unit domain and a longer one, cubic and linear.
    #[test]
    fn equilibrated_seam_rows_leave_ordinary_periodic_fits_unchanged() {
        use cad_geom::det::{cos, sin};
        use std::f64::consts::PI;
        let uniform: Vec<f64> = (0..=8).map(|k| k as f64 / 8.0).collect();
        let cases: [(usize, Vec<f64>); 4] = [
            (3, uniform),
            (3, vec![0.0, 0.2, 0.45, 0.7, 1.0]),
            (3, vec![0.0, 0.4, 1.9, 2.2, 3.0]),
            (1, vec![0.0, 0.3, 1.1, 2.0]),
        ];
        for (degree, breaks) in cases {
            let l = breaks[breaks.len() - 1];
            let nodes = breaks[..breaks.len() - 1].to_vec();
            let space = Space::with_breaks(degree, &breaks).unwrap();
            let reference = periodic_lu_scaled_by_the_domain(&space, &nodes).unwrap();
            let operator = Interpolant::periodic(space, nodes.clone()).unwrap();
            let data: Vec<f64> = nodes
                .iter()
                .map(|t| cos(2.0 * PI * t / l) + 0.3 * sin(4.0 * PI * t / l))
                .collect();
            let c = operator.fit(&data).unwrap();
            let mut rhs = data.clone();
            rhs.resize(c.len(), 0.0);
            let want = reference.solve(&rhs).unwrap();
            let size = want.iter().fold(0.0_f64, |m, x| m.max(x.abs()));
            for (x, y) in c.iter().zip(&want) {
                assert!((x - y).abs() <= 1e-12 * size, "{breaks:?}: {x} {y}");
            }
        }
    }

    #[test]
    fn ordered_lu_preserves_first_maximum_pivot_and_known_solution() {
        // A*[1,2,3]=[5,6,8]; the first-column maximum ties in rows1 and2.
        let factor = Lu::new(3, vec![0., 1., 1., 2., 2., 0., 2., 0., 2.]).unwrap();
        assert_eq!(factor.piv[0], 1);
        let result = factor.solve(&[[5.; 4], [6.; 4], [8.; 4]]).unwrap();
        assert_eq!(result, [[1.; 4], [2.; 4], [3.; 4]]);
        assert!(Lu::new(2, vec![1., 1., 1., 1.]).is_err());
        assert!(factor.solve(&[[1.; 4]]).is_err());
        assert!(factor.solve(&[[f64::NAN; 4]; 3]).is_err());
    }

    #[test]
    fn embedding_preserves_homogeneous_values_and_direct_difference_factors() {
        let from = Space::polynomial(1, 0., 1.).unwrap();
        let to = Space::with_breaks(3, &[0., 0.125, 0.5, 1.]).unwrap();
        let values = [[2., 3., 4., 1.], [5., -2., 8., 2.]];
        let embedded = embed(&from, &values, &to).unwrap();
        for t in [0., 0.01, 0.125, 0.5, 0.99, 1.] {
            let before = from.eval(&values, t, 0).unwrap();
            let after = to.eval(&embedded, t, 0).unwrap();
            for (a, b) in before.into_iter().zip(after) {
                assert!((a - b).abs() < 1e-12);
            }
        }
        assert!(embed(&to, &embedded, &from).is_err());
        let from = Space::polynomial(1, -1., 2.).unwrap();
        let tiny = 2.0 - f64::EPSILON;
        let target = Space::with_breaks(1, &[-1., tiny, 2.]).unwrap();
        let source = [[1., 0., 0., 1e12], [2., 0., 0., 1.]];
        let split = embed(&from, &source, &target).unwrap();
        let alpha = (tiny + 1.) / 3.;
        let beta = (2. - tiny) / 3.;
        let want = source[1][3] * alpha + source[0][3] * beta;
        assert_eq!(split[1][3], want);
        assert_ne!(
            split[1][3],
            source[1][3] * alpha + source[0][3] * (1. - alpha)
        );
    }

    #[test]
    fn hostile_space_and_interpolation_requests_are_bounded_refusals() {
        assert!(Space::polynomial(usize::MAX, 0., 1.).is_err());
        assert!(Space::with_breaks(usize::MAX, &[0., 1.]).is_err());
        assert!(Space::new(1, vec![0., 0., 0.5, 0.5, 1., 1.]).is_err());
        assert!(Space::new(1, vec![0., 0., f64::NAN, 1.]).is_err());
        let space = Space::polynomial(3, 0., 1.).unwrap();
        assert!(space.basis(f64::NAN, 0).is_err());
        assert!(space
            .basis(0.5, usize::MAX)
            .unwrap()
            .1
            .iter()
            .all(|&x| x == 0.));
        assert!(Interpolant::new(space.clone(), vec![Cond { t: 0.5, der: 0 }; 4]).is_err());
        assert!(Interpolant::lowest(
            vec![Cond { t: 0.5, der: 0 }; MAX_SPACE_DIMENSION + 1],
            0.,
            1.
        )
        .is_err());
        assert!(space.refined(&vec![0.5; MAX_SPACE_DIMENSION + 1]).is_err());
    }

    fn close_to(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-10
    }

    /// End factors (#24168): each end slope is the factor times the end secant, the slope stays
    /// positive for every factor in `(0, 3]` (through four points the end intervals' change of
    /// speed, positive for factors below 5), factor 1 is [`Monotone::new`] itself, and a factor
    /// out of range or not a number is refused. Through two points both ends are ends: the
    /// slope is positive for any two factors in range but 3 and 3, where it is `3 (1 − 2t)²`
    /// secants, 0 at the midpoint ([`Monotone::with_end_factors`]).
    #[test]
    fn monotone_end_factors_scale_the_end_slopes_and_keep_it_increasing() {
        // uneven data: a steep middle makes the slope beside each end large against its secant
        let (x, y) = (vec![0.0, 0.1, 0.5, 1.0], vec![0.0, 0.02, 0.95, 1.0]);
        let (d0, d2) = (0.02 / 0.1, 0.05 / 0.5);
        for a in [0.1, 0.25, 0.5, 1.0, 2.0, 3.0] {
            for b in [0.1, 1.0, 3.0] {
                let m = Monotone::with_end_factors(x.clone(), y.clone(), [a, b]).unwrap();
                assert!(close_to(m.eval(0.0)[1], a * d0) && close_to(m.eval(1.0)[1], b * d2));
                for (xk, yk) in x.iter().zip(&y) {
                    assert!(close_to(m.eval(*xk)[0], *yk));
                }
                for k in 0..=2000 {
                    let d = m.eval(f64::from(k) / 2000.0)[1];
                    assert!(d > 0.0, "factors {a}, {b}: slope {d} at {k}");
                }
            }
            // two points: both ends are ends; positive but at the corner of the square
            let two = Monotone::with_end_factors(vec![0.0, 1.0], vec![0.0, 1.0], [a, 3.0]).unwrap();
            for k in 0..=200 {
                let t = f64::from(k) / 200.0;
                let d = two.eval(t)[1];
                if a < 3.0 || k != 100 {
                    assert!(d > 0.0, "{a}: slope {d} at {t}");
                } else {
                    assert!(d.abs() < 1e-12, "3 and 3: slope {d} at the midpoint");
                }
                if a == 3.0 {
                    let want = 3.0 * (1.0 - 2.0 * t) * (1.0 - 2.0 * t);
                    assert!((d - want).abs() < 1e-12, "3 and 3: {d} vs {want} at {t}");
                }
            }
        }
        let plain = Monotone::new(x.clone(), y.clone()).unwrap();
        assert_eq!(
            Monotone::with_end_factors(x.clone(), y.clone(), [1.0, 1.0]).unwrap(),
            plain
        );
        for bad in [0.0, -1.0, 3.0 + 1e-9, f64::NAN, f64::INFINITY] {
            assert!(Monotone::with_end_factors(x.clone(), y.clone(), [bad, 1.0]).is_err());
            assert!(Monotone::with_end_factors(x.clone(), y.clone(), [1.0, bad]).is_err());
        }
    }

    /// End factors through four points (#24168 review): the end intervals change speed, so
    /// beside each inner node next to an end the value, slope and second derivative are the
    /// strength-1 function's (`τ(1) = 1`, `τ'(1) = 1`, `τ''(1) = 0`), and the interval between
    /// the inner nodes is the strength-1 cubic itself. Read at `ε = 1e-9` inside the end
    /// interval, where `τ − s`, `τ' − 1` and `τ''` are of order `(ε/h)³`, `(ε/h)²` and `ε/h`
    /// (`h = 0.1` and `0.5`): the second derivatives agree within 1e-5 per unit², where scaling
    /// the end slope alone moves the one beside `x₁` by `2 (σ − 1) m₀ / h₀`, 8 at `σ = 3`.
    #[test]
    fn monotone_end_factors_keep_the_inner_nodes_as_smooth_as_strength_one() {
        let (x, y) = (vec![0.0, 0.1, 0.5, 1.0], vec![0.0, 0.02, 0.95, 1.0]);
        let one = Monotone::new(x.clone(), y.clone()).unwrap();
        let eps = 1e-9;
        for a in [0.1, 0.5, 2.0, 3.0] {
            for b in [0.1, 1.0, 3.0] {
                let m = Monotone::with_end_factors(x.clone(), y.clone(), [a, b]).unwrap();
                for t in [0.1 - eps, 0.5 + eps] {
                    let (f, g) = (m.eval(t), one.eval(t));
                    assert!(
                        (f[0] - g[0]).abs() < 1e-12
                            && (f[1] - g[1]).abs() < 1e-9
                            && (f[2] - g[2]).abs() < 1e-5,
                        "factors {a}, {b} at {t}: {f:?} vs {g:?}"
                    );
                }
                for k in 0..=100 {
                    let t = 0.1 + 0.4 * f64::from(k) / 100.0;
                    assert_eq!(m.eval(t), one.eval(t), "factors {a}, {b} at {t}");
                }
            }
        }
    }
}
