//! Clamped spline operators and deterministic confluent interpolation.
//!
//! Piegl and Tiller, The NURBS Book §§2, 5.2, 5.5 and 9.2. Ordered LU
//! reduction and first-maximum pivot ownership retain the authoring operator's
//! arithmetic. Basis evaluation and Boehm insertion reuse the existing evaluator.
//!
//! [`Monotone`] is a monotone piecewise cubic through increasing data, for reparameterising
//! curves (the curve-network surface's, [`crate::nurbs::network`]): Fritsch and Carlson,
//! "Monotone piecewise cubic interpolation", SIAM J. Numer. Anal. 17 (1980), with the weighted
//! harmonic-mean slopes of Fritsch and Butland (1984).
use crate::error::nurbs::NurbsFailure;
use crate::eval::pcurve::find_span;
use crate::math::Vec3;
use crate::{Result, SolidError};
use cad_nurbs::basis::{local_basis_array, Side};

/// Most basis functions in a densely factored interpolation space.
pub const MAX_SPACE_DIMENSION: usize = 2048;
const MAX_SPLINE_DEGREE: usize = crate::eval::plan::MAX_SPLINE_DEGREE;

const OP: &str = "geom::spline_space";
fn refuse<T>(reason: NurbsFailure) -> Result<T> {
    Err(SolidError::nurbs(OP, reason))
}
fn filled<T: Clone>(count: usize, value: T) -> Result<Vec<T>> {
    if count > MAX_SPACE_DIMENSION * MAX_SPACE_DIMENSION {
        return refuse(NurbsFailure::Storage);
    }
    let mut out = Vec::new();
    out.try_reserve_exact(count)
        .map_err(|_| SolidError::nurbs(OP, NurbsFailure::Memory))?;
    out.resize(count, value);
    Ok(out)
}
fn checked_swap<T: Copy>(values: &mut [T], a: usize, b: usize) -> Result<()> {
    let x = *values
        .get(a)
        .ok_or_else(|| SolidError::nurbs(OP, NurbsFailure::Index))?;
    let y = *values
        .get(b)
        .ok_or_else(|| SolidError::nurbs(OP, NurbsFailure::Index))?;
    *values
        .get_mut(a)
        .ok_or_else(|| SolidError::nurbs(OP, NurbsFailure::Index))? = y;
    *values
        .get_mut(b)
        .ok_or_else(|| SolidError::nurbs(OP, NurbsFailure::Index))? = x;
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

/// Points carried by the spline space, as its raw components `[x, y, z, 0]`.
impl Linear for Vec3 {
    fn zero() -> Self {
        Vec3::ZERO
    }
    fn plus(self, other: Self) -> Self {
        self + other
    }
    fn times(self, scalar: f64) -> Self {
        self * scalar
    }
    fn to_h(self) -> [f64; 4] {
        [self.x, self.y, self.z, 0.0]
    }
    fn from_h([x, y, z, _]: [f64; 4]) -> Self {
        Vec3::new(x, y, z)
    }
    fn finite(self) -> bool {
        self.x.is_finite() && self.y.is_finite() && self.z.is_finite()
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
            return Err(SolidError::nurbs(OP, NurbsFailure::Degree));
        }
        let n = knots
            .len()
            .checked_sub(degree + 1)
            .filter(|&n| n > degree)
            .ok_or_else(|| SolidError::nurbs(OP, NurbsFailure::Knots))?;
        if n > MAX_SPACE_DIMENSION {
            return Err(SolidError::nurbs(OP, NurbsFailure::Storage));
        }
        let mut work = 16_384;
        crate::eval::ray_spline::Axis::validate(&knots, n, &mut work)
            .map_err(|_| SolidError::nurbs(OP, NurbsFailure::Knots))?;
        Ok(Self { degree, knots })
    }

    /// Polynomials of `degree` on `[a, b]` (one Bézier piece).
    pub fn polynomial(degree: usize, a: f64, b: f64) -> Result<Space> {
        if !(1..=MAX_SPLINE_DEGREE).contains(&degree) {
            return Err(SolidError::nurbs(OP, NurbsFailure::Degree));
        }
        let mut knots = filled(degree + 1, a)?;
        knots.extend(std::iter::repeat_n(b, degree + 1));
        Space::new(degree, knots)
    }

    /// Splines of `degree` with a simple knot at every interior break: `breaks` increase
    /// strictly, the first and last are the domain's ends.
    pub fn with_breaks(degree: usize, breaks: &[f64]) -> Result<Space> {
        let (Some(&a), Some(&b)) = (breaks.first(), breaks.last()) else {
            return refuse(NurbsFailure::Input);
        };
        if breaks.len() > MAX_SPACE_DIMENSION {
            return refuse(NurbsFailure::Storage);
        }
        if breaks.windows(2).any(|w| !matches!(w,[a,b] if a < b)) {
            return refuse(NurbsFailure::Input);
        }
        if !(1..=MAX_SPLINE_DEGREE).contains(&degree) {
            return Err(SolidError::nurbs(OP, NurbsFailure::Degree));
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
            return refuse(NurbsFailure::Parameter);
        }
        let t = t.max(a).min(b);
        let (p, n) = (self.degree, self.count());
        let span = find_span(&self.knots, p, n, t)
            .ok_or_else(|| SolidError::nurbs(OP, NurbsFailure::Knots))?;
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
            return refuse(NurbsFailure::Parameter);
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
            .ok_or_else(|| SolidError::nurbs(OP, NurbsFailure::Knots))?;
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
            return refuse(NurbsFailure::CurveDefinition);
        }
        let (first, values) = self.basis(t, der)?;
        let result = values
            .iter()
            .zip(ctrl.iter().skip(first))
            .fold(<[f64; 4] as Linear>::zero(), |sum, (n, c)| {
                sum.plus(value(c).times(*n))
            });
        if !Linear::finite(result) {
            return refuse(NurbsFailure::Numerical);
        }
        Ok(result)
    }

    /// The splines of this space with `breaks` added as simple knots (those already knots are
    /// left as they are). The result contains this space.
    pub fn refined(&self, breaks: &[f64]) -> Result<Space> {
        let [a, b] = self.domain();
        if breaks.len() > MAX_SPACE_DIMENSION {
            return Err(SolidError::nurbs(OP, NurbsFailure::Storage));
        }
        let mut knots = self.knots.clone();
        for &x in breaks {
            if x > a && x < b && !knots.contains(&x) {
                knots.push(x);
            }
        }
        knots.sort_by(f64::total_cmp);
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
}

impl Interpolant {
    /// Factor a determined confluent interpolation system.
    pub fn new(space: Space, conds: Vec<Cond>) -> Result<Interpolant> {
        let n = space.count();
        if conds.len() != n {
            return refuse(NurbsFailure::CurveDefinition);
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
        Ok(Interpolant { space, conds, lu })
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
            return Err(SolidError::nurbs(OP, NurbsFailure::Storage));
        }
        if conds.iter().any(|c| !c.t.is_finite() || c.t < a || c.t > b) {
            return refuse(NurbsFailure::Parameter);
        }
        if conds.len() == 1 {
            let c = conds
                .first()
                .copied()
                .ok_or_else(|| SolidError::nurbs(OP, NurbsFailure::Input))?;
            // A constant: the value and a zero slope (the caller supplies zero data for it).
            conds.push(Cond { t: c.t, der: 1 });
        }
        let k = conds.len();
        if k <= 4 {
            return Interpolant::new(Space::polynomial(k.saturating_sub(1).max(1), a, b)?, conds);
        }
        let mut tau: Vec<f64> = conds.iter().map(|c| c.t).collect();
        tau.sort_by(f64::total_cmp);
        let mut breaks = vec![a];
        for j in 1..k - 3 {
            breaks.push(
                (tau.get(j)
                    .copied()
                    .ok_or_else(|| SolidError::nurbs(OP, NurbsFailure::Parameter))?
                    + tau
                        .get(j + 1)
                        .copied()
                        .ok_or_else(|| SolidError::nurbs(OP, NurbsFailure::Parameter))?
                    + tau
                        .get(j + 2)
                        .copied()
                        .ok_or_else(|| SolidError::nurbs(OP, NurbsFailure::Parameter))?)
                    / 3.0,
            );
        }
        breaks.push(b);
        if breaks.windows(2).any(|w| !matches!(w,[a,b] if a < b)) {
            return refuse(NurbsFailure::Parameter);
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
            return refuse(NurbsFailure::CurveDefinition);
        }
        let out = self.lu.solve(data)?;
        if out.iter().any(|x| !x.finite()) {
            return refuse(NurbsFailure::Numerical);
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
            return Err(SolidError::nurbs(OP, NurbsFailure::Storage));
        }
        if n == 0 || n.checked_mul(n) != Some(a.len()) {
            return refuse(NurbsFailure::CurveDefinition);
        }
        if a.iter().any(|x| !x.is_finite()) {
            return refuse(NurbsFailure::Numerical);
        }
        let scale = a.iter().fold(0.0_f64, |m, x| m.max(x.abs()));
        if scale <= 0.0 || !scale.is_finite() {
            return refuse(NurbsFailure::Singular);
        }
        let mut piv = filled(n, 0usize)?;
        for k in 0..n {
            let (mut best, mut big) = (k, 0.0);
            for r in k..n {
                let x = a
                    .get(r * n + k)
                    .copied()
                    .ok_or_else(|| SolidError::nurbs(OP, NurbsFailure::Index))?
                    .abs();
                if x > big {
                    (best, big) = (r, x);
                }
            }
            if !big.is_finite() || big <= scale * 1e-13 {
                return refuse(NurbsFailure::Singular);
            }
            *piv.get_mut(k)
                .ok_or_else(|| SolidError::nurbs(OP, NurbsFailure::Index))? = best;
            if best != k {
                for c in 0..n {
                    checked_swap(&mut a, k * n + c, best * n + c)?;
                }
            }
            let d = *a
                .get(k * n + k)
                .ok_or_else(|| SolidError::nurbs(OP, NurbsFailure::Index))?;
            for r in k + 1..n {
                let f = *a
                    .get(r * n + k)
                    .ok_or_else(|| SolidError::nurbs(OP, NurbsFailure::Index))?
                    / d;
                *a.get_mut(r * n + k)
                    .ok_or_else(|| SolidError::nurbs(OP, NurbsFailure::Index))? = f;
                if f != 0.0 {
                    for c in k + 1..n {
                        let upper = *a
                            .get(k * n + c)
                            .ok_or_else(|| SolidError::nurbs(OP, NurbsFailure::Index))?;
                        *a.get_mut(r * n + c)
                            .ok_or_else(|| SolidError::nurbs(OP, NurbsFailure::Index))? -=
                            f * upper;
                    }
                }
            }
        }
        Ok(Self { n, a, piv })
    }
    fn solve<T: Linear>(&self, b: &[T]) -> Result<Vec<T>> {
        let n = self.n;
        if b.len() != n {
            return refuse(NurbsFailure::CurveDefinition);
        }
        if b.iter().any(|x| !x.finite()) {
            return refuse(NurbsFailure::Numerical);
        }
        let mut x = filled(n, T::zero())?;
        for (out, value) in x.iter_mut().zip(b) {
            *out = *value;
        }
        for (k, &p) in self.piv.iter().enumerate() {
            checked_swap(&mut x, k, p)?;
        }
        for r in 0..n {
            let row = self
                .a
                .get(r * n..r * n + r)
                .ok_or_else(|| SolidError::nurbs(OP, NurbsFailure::Index))?;
            let prefix = x
                .get(..r)
                .ok_or_else(|| SolidError::nurbs(OP, NurbsFailure::Index))?;
            let initial = *x
                .get(r)
                .ok_or_else(|| SolidError::nurbs(OP, NurbsFailure::Index))?;
            let acc = row
                .iter()
                .zip(prefix)
                .fold(initial, |acc, (l, xc)| acc.plus(xc.times(-l)));
            *x.get_mut(r)
                .ok_or_else(|| SolidError::nurbs(OP, NurbsFailure::Index))? = acc;
        }
        for r in (0..n).rev() {
            let row = self
                .a
                .get(r * n + r + 1..(r + 1) * n)
                .ok_or_else(|| SolidError::nurbs(OP, NurbsFailure::Index))?;
            let suffix = x
                .get(r + 1..)
                .ok_or_else(|| SolidError::nurbs(OP, NurbsFailure::Index))?;
            let initial = *x
                .get(r)
                .ok_or_else(|| SolidError::nurbs(OP, NurbsFailure::Index))?;
            let acc = row
                .iter()
                .zip(suffix)
                .fold(initial, |acc, (u, xc)| acc.plus(xc.times(-u)));
            let diagonal = *self
                .a
                .get(r * n + r)
                .ok_or_else(|| SolidError::nurbs(OP, NurbsFailure::Index))?;
            *x.get_mut(r)
                .ok_or_else(|| SolidError::nurbs(OP, NurbsFailure::Index))? =
                acc.times(1.0 / diagonal);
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
        return refuse(NurbsFailure::CurveDefinition);
    }
    let ([a0, b0], [a1, b1]) = (from.domain(), to.domain());
    if a0 != a1 || b0 != b1 {
        return refuse(NurbsFailure::Knots);
    }
    let mut p = from.degree();
    let mut knots = from.knots().to_vec();
    let mut pts: Vec<T> = ctrl.to_vec();
    if p > to.degree() {
        return refuse(NurbsFailure::Knots);
    }
    if p < to.degree() {
        if from.count() != p + 1 {
            return Err(SolidError::nurbs(OP, NurbsFailure::Degree));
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
            Some(&k) if k < x => return refuse(NurbsFailure::Knots),
            _ => missing.push(x),
        }
    }
    if j != knots.len() {
        return refuse(NurbsFailure::Knots);
    }
    let mut h: Vec<[f64; 4]> = pts.iter().map(|x| x.to_h()).collect();
    for x in missing {
        (knots, h) = crate::eval::pcurve::insert_guide_knot(p, &knots, &h, x)
            .map_err(|_| SolidError::nurbs(OP, NurbsFailure::Knots))?;
    }
    if knots.as_slice() != target {
        return refuse(NurbsFailure::Knots);
    }
    if h.iter().flatten().any(|x| !x.is_finite()) {
        return refuse(NurbsFailure::Numerical);
    }
    Ok(h.into_iter().map(T::from_h).collect())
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
            .map(|c| {
                c.get(a)
                    .copied()
                    .ok_or_else(|| SolidError::nurbs(OP, NurbsFailure::Index))
            })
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
    /// [`NurbsFailure::Input`] for fewer than two points, counts that differ, or values that
    /// are not finite or do not increase strictly; [`NurbsFailure::Numerical`] for points so
    /// close together that a slope is not a finite number.
    pub fn new(x: Vec<f64>, y: Vec<f64>) -> Result<Monotone> {
        let n = x.len();
        if n < 2 || y.len() != n {
            return refuse(NurbsFailure::Input);
        }
        let increasing = |v: &[f64]| {
            v.iter().all(|t| t.is_finite()) && v.windows(2).all(|w| matches!(w, [a, b] if a < b))
        };
        if !increasing(&x) || !increasing(&y) {
            return refuse(NurbsFailure::Input);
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
            return refuse(NurbsFailure::Numerical);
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
    /// As [`Monotone::new`]; [`NurbsFailure::Input`] for a factor that is not a number in
    /// `(0, MAX_END_FACTOR]`; [`NurbsFailure::Numerical`] for an end slope that overflows
    /// once scaled (a finite secant near the largest number times the factor).
    pub fn with_end_factors(x: Vec<f64>, y: Vec<f64>, factors: [f64; 2]) -> Result<Monotone> {
        if !factors.iter().all(|f| *f > 0.0 && *f <= MAX_END_FACTOR) {
            return refuse(NurbsFailure::Input);
        }
        let mut f = Monotone::new(x, y)?;
        let last = f.m.len().saturating_sub(1);
        let [first_factor, last_factor] = factors;
        // The end slope is the factor times the end secant either way (scaled through two
        // points, the change of speed's `τ'(0) = σ` through more): a finite secant can
        // overflow there, and then the end slope is not a number.
        for (k, factor) in [(0, first_factor), (last, last_factor)] {
            if !f.m.get(k).is_some_and(|m| (m * factor).is_finite()) {
                return refuse(NurbsFailure::Numerical);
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

    #[test]
    fn standard_nurbs_failures_keep_unsupported_limit_and_invalid_classification() {
        let unsupported = Space::polynomial(usize::MAX, 0., 1.).unwrap_err();
        assert_eq!(unsupported.nurbs_failure(), Some(&NurbsFailure::Degree));
        let limit = Space::with_breaks(1, &vec![0.; MAX_SPACE_DIMENSION + 1]).unwrap_err();
        assert_eq!(limit.nurbs_failure(), Some(&NurbsFailure::Storage));
        let invalid = Space::new(1, vec![0., 0., f64::NAN, 1.]).unwrap_err();
        assert_eq!(invalid.nurbs_failure(), Some(&NurbsFailure::Knots));
        let singular = Interpolant::new(
            Space::polynomial(1, 0., 1.).unwrap(),
            vec![Cond { t: 0.5, der: 0 }; 2],
        )
        .unwrap_err();
        assert_eq!(singular.nurbs_failure(), Some(&NurbsFailure::Singular));
        for error in [unsupported, limit, invalid, singular] {
            assert!(!error.is_defect());
        }
    }
    #[test]
    fn ordered_fill_band_and_dense_solve_the_analytic_tridiagonal_system() {
        use crate::geom::ordered_solve::{Band, Normal};
        // A has diagonal 4 and adjacent entries -1. x_i=i+1 gives
        // b=(2,4,...,14,25) for eight scalar coordinates.
        let rhs = vec![2., 4., 6., 8., 10., 12., 14., 25.];
        let mut left = Band::new(8, 1).unwrap();
        let mut right = Normal::new(8, 1).unwrap();
        let mut dense = Normal::new(8, 7).unwrap();
        for r in 0usize..8 {
            for s in 0usize..8 {
                let value = if r == s {
                    4.
                } else if r.abs_diff(s) == 1 {
                    -1.
                } else {
                    0.
                };
                left.add(r, s, value);
                right.add(r, s, value);
                dense.add(r, s, value);
            }
        }
        for actual in [
            left.solve(rhs.clone()).unwrap(),
            right.solve(rhs.clone()).unwrap(),
            dense.solve(rhs).unwrap(),
        ] {
            for (i, value) in actual.into_iter().enumerate() {
                assert!((value - (i + 1) as f64).abs() < 1e-12);
            }
        }
    }

    #[test]
    fn ordered_fill_schur_elimination_and_cross_patch_promotion_preserve_known_solution() {
        use crate::geom::ordered_solve::Normal;
        // The two interiors meet at shared coordinate 2. Optionally coupling
        // coordinates 1 and 3 promotes both into the dense Schur block.
        for cross in [false, true] {
            let mut matrix =
                Normal::blocks(vec![Some(0), Some(0), None, Some(1), Some(1)]).unwrap();
            for r in 0usize..5 {
                for s in 0usize..5 {
                    let value = if r == s {
                        4.
                    } else if r.abs_diff(s) == 1 {
                        -1.
                    } else if cross && matches!((r, s), (1, 3) | (3, 1)) {
                        0.25
                    } else {
                        0.
                    };
                    matrix.add(r, s, value);
                }
            }
            let rhs = if cross {
                vec![6., -8.75, 1., 12., -7.]
            } else {
                vec![6., -9.5, 1., 12.5, -7.]
            };
            let actual = matrix.solve(rhs).unwrap();
            for (value, want) in actual.into_iter().zip([1., -2., 0.5, 3., -1.]) {
                assert!((value - want).abs() < 1e-12);
            }
        }
        let mut no_shared = Normal::blocks(vec![Some(0), Some(0)]).unwrap();
        no_shared.add(0, 0, 2.);
        no_shared.add(1, 1, 4.);
        for (value, want) in no_shared
            .solve(vec![6., -8.])
            .unwrap()
            .into_iter()
            .zip([3., -2.])
        {
            assert!((value - want).abs() < 1e-12);
        }
    }

    #[test]
    fn ordered_fill_refuses_hostile_dimensions_shapes_and_singular_systems_with_standard_errors() {
        use crate::error::nurbs::LinearSolveFailure as F;
        use crate::geom::ordered_solve::{Band, Normal, MAX_SHARED_UNKNOWNS};
        let check = |error: F, reason: F| {
            let error: SolidError = crate::geom::ordered_solve::error(error);
            assert_eq!(
                error.nurbs_failure(),
                Some(&NurbsFailure::LinearSolve(reason))
            );
            assert!(!error.is_defect());
        };
        check(Band::new(usize::MAX, 0).err().unwrap(), F::TooLarge);
        check(Band::new(1, usize::MAX).err().unwrap(), F::InvalidShape);
        check(
            Normal::blocks(vec![Some(usize::MAX)]).err().unwrap(),
            F::InvalidShape,
        );
        check(
            Band::new(1, 0).unwrap().solve(vec![0.]).unwrap_err(),
            F::FitSingular,
        );
        check(
            Normal::new(2, 1).unwrap().solve(vec![0., 0.]).unwrap_err(),
            F::PatchSingular,
        );
        let mut band = Band::new(1, 0).unwrap();
        band.add(0, 0, 1.);
        check(band.clone().solve(vec![]).unwrap_err(), F::InvalidShape);
        check(band.solve(vec![f64::NAN]).unwrap_err(), F::FitNonFinite);
        let mut dense = Normal::new(1, 1).unwrap();
        dense.add(0, 0, 1.);
        check(dense.solve(vec![f64::NAN]).unwrap_err(), F::PatchNonFinite);
        let mut blocks = Normal::blocks(vec![None]).unwrap();
        blocks.add(usize::MAX, 0, 1.);
        check(blocks.solve(vec![0.]).unwrap_err(), F::InvalidShape);
        let count = MAX_SHARED_UNKNOWNS + 1;
        check(
            Normal::blocks(vec![None; count])
                .unwrap()
                .solve(vec![0.; count])
                .unwrap_err(),
            F::SharedLimit { given: count },
        );
        let mut band = Band::new(1, 0).unwrap();
        band.add(0, 0, 4.);
        band.add(usize::MAX, usize::MAX, 1.);
        assert_eq!(band.solve(vec![4.]).unwrap(), vec![1.]);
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

    /// The end slopes of extreme data and factors (#24168 review). A finite secant of 2^1023
    /// (a rise of 2^508 over 2^-515) times 3 overflows: refused as numerical, through two
    /// points (the slope scaled) and through three (the change of speed), at either end; at
    /// factor 1 the same data still builds. A factor of 2^-55 is in range: through three
    /// points the end slope is that factor times the end secant, at either end, where
    /// `1 + (σ − 1) g` would round `σ − 1` to −1 and give 0.
    #[test]
    fn monotone_end_factors_refuse_an_overflow_and_keep_a_tiny_slope() {
        let numerical = |r: &Result<Monotone>| {
            r.as_ref()
                .is_err_and(|e| matches!(e.nurbs_failure(), Some(NurbsFailure::Numerical)))
        };
        let (w, rise) = (
            crate::math::det::powi(2.0, -515),
            crate::math::det::powi(2.0, 508),
        );
        // the steep secant at the first end, then at the last; through three points the other
        // interval is a unit wide, so the inner slope stays a number
        let cases = [
            (vec![0.0, w], vec![0.0, rise], [[3.0, 1.0], [1.0, 3.0]]),
            (
                vec![0.0, w, 1.0],
                vec![0.0, rise, 2.0 * rise],
                [[3.0, 1.0], [3.0, 3.0]],
            ),
            (
                vec![-1.0, 0.0, w],
                vec![0.0, rise, 2.0 * rise],
                [[1.0, 3.0], [3.0, 3.0]],
            ),
        ];
        for (x, y, scaled) in cases {
            assert!(Monotone::with_end_factors(x.clone(), y.clone(), [1.0, 1.0]).is_ok());
            for factors in scaled {
                let r = Monotone::with_end_factors(x.clone(), y.clone(), factors);
                assert!(numerical(&r), "{factors:?}: {r:?}");
            }
        }
        let tiny = crate::math::det::powi(2.0, -55);
        let (x, y) = (vec![0.0, 0.5, 1.0], vec![0.0, 0.5, 1.0]);
        let first = Monotone::with_end_factors(x.clone(), y.clone(), [tiny, 1.0]).unwrap();
        let last = Monotone::with_end_factors(x, y, [1.0, tiny]).unwrap();
        assert_eq!(first.eval(0.0)[1], tiny);
        assert_eq!(last.eval(1.0)[1], tiny);
    }

    #[test]
    fn monotone_cubic_is_monotone_and_straight_through_two_points() {
        let m = Monotone::new(vec![0.0, 0.3, 0.5, 1.0], vec![0.0, 0.05, 0.9, 1.0]).unwrap();
        let mut last = -1.0;
        for k in 0..=200 {
            let [y, d, _] = m.eval(f64::from(k) / 200.0);
            assert!(y >= last && d >= 0.0, "{k}");
            last = y;
        }
        assert!(close_to(m.eval(0.3)[0], 0.05) && close_to(m.eval(0.5)[0], 0.9));
        let line = Monotone::new(vec![0.0, 1.0], vec![2.0, 4.0]).unwrap();
        assert!(
            close_to(line.eval(0.25)[0], 2.5)
                && close_to(line.eval(0.7)[1], 2.0)
                && close_to(line.eval(0.7)[2], 0.0)
        );
        assert!(Monotone::new(vec![0.0, 0.0], vec![0.0, 1.0]).is_err());
        assert!(Monotone::new(vec![0.0, 1.0], vec![1.0, 0.0]).is_err());
        assert!(Monotone::new(vec![0.0, f64::NAN], vec![0.0, 1.0]).is_err());
        // A width below the smallest normal number: each point is finite and increases, but
        // the secant 1 / 1e-310 overflows. Refused, not a cubic whose value is NaN at its ends.
        let tiny = Monotone::new(vec![0.0, 1e-310], vec![0.0, 1.0]);
        assert!(
            tiny.as_ref()
                .is_err_and(|e| matches!(e.nurbs_failure(), Some(NurbsFailure::Numerical))),
            "{tiny:?}"
        );
    }
}
