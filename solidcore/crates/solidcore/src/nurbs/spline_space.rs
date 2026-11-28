//! Spline function spaces and the linear operators a curve-network surface is built from: a
//! clamped B-spline space ([`Space`]), interpolation in it with derivative (Hermite) conditions
//! ([`Interpolant`]), carrying a spline into a larger space that contains it ([`embed`]: Bézier
//! degree elevation and knot insertion, exact), and a monotone piecewise cubic through increasing
//! data ([`Monotone`], for reparameterising curves).
//!
//! These are the pieces that make several splines compatible (one degree, one knot vector), so
//! that their control values combine linearly: lofting, Coons and Gordon surfaces, and
//! cross-boundary derivative conditions all reduce to them ([`super::network`]).
//!
//! Upstream: none (not upstream; solidcore-native). Moved from SolidCraft's
//! `crates/geom/src/spline_space.rs` with the curve-network surface (#23840). Sources: Piegl and
//! Tiller, *The NURBS Book*, 2nd ed., §2.2–2.3 (basis functions and their derivatives), §5.2
//! (knot insertion), §5.5 (degree elevation; the Bézier case), §9.2.1 (global interpolation,
//! knots by averaging the parameters) and §9.2.2 (interpolation with end derivatives); Fritsch
//! and Carlson, "Monotone piecewise cubic interpolation", SIAM J. Numer. Anal. 17 (1980), with
//! the weighted harmonic-mean slopes of Fritsch and Butland (1984).
//!
//! | Rust              | Upstream |
//! |-------------------|----------|
//! | [`Space`]         | none     |
//! | [`Interpolant`]   | none     |
//! | [`embed`]         | none     |
//! | [`Monotone`]      | none     |
//!
//! Deviations: none (no upstream counterpart). The basis functions are the kernel's
//! ([`basis_derivs`], A2.3) and knot insertion is [`Curve::refine`] (A5.4), in place of the
//! SolidCraft copy's own; the values agree to rounding. Input is hostile: constructors check
//! sizes and finiteness, and a failure is an `InvalidInput` naming it. No recursion.

use crate::error::{Result, SolidError};
use crate::limits::try_reserve_total;
use crate::math::Vec3;
use crate::nurbs::basis_basic::basis_derivs;
use crate::nurbs::crv_basic::Curve;
use crate::nurbs::knots::{KnotVector, Side};
use crate::nurbs::math::CPoint;

const OP: &str = "nurbs::spline_space";

/// Most basis functions a space used for interpolation may have (its systems are solved
/// densely).
pub const MAX_SPACE_DIMENSION: usize = 2048;
/// The highest degree of a space (the record's highest spline degree).
pub const MAX_DEGREE: usize = 16;
/// Most knots of one space.
const MAX_KNOTS: usize = 1 << 14;

fn bad(reason: &'static str) -> SolidError {
    SolidError::invalid_input(OP, reason)
}

/// `x` held within `[lo, hi]`, a NaN left one, as `f64::clamp` does. An if-chain, not
/// `f64::clamp`: the panic-site check reads named bounds as unproven.
#[allow(clippy::manual_clamp)]
pub(crate) fn hold(x: f64, lo: f64, hi: f64) -> f64 {
    if x < lo {
        lo
    } else if x > hi {
        hi
    } else {
        x
    }
}

/// Whether `a > b` (false where either is NaN).
pub(crate) fn gt(a: f64, b: f64) -> bool {
    matches!(a.partial_cmp(&b), Some(core::cmp::Ordering::Greater))
}

/// Values a spline can carry: numbers and points (vectors).
pub trait Linear: Copy {
    /// The zero value.
    fn zero() -> Self;
    /// The sum.
    #[must_use]
    fn plus(self, o: Self) -> Self;
    /// The value scaled by `s`.
    #[must_use]
    fn times(self, s: f64) -> Self;
    /// The value as a non-rational control point (knot insertion works on those).
    fn to_cpoint(self) -> CPoint;
    /// The value of a non-rational control point.
    fn from_cpoint(c: CPoint) -> Self;
    /// Whether every component is finite.
    fn is_finite(self) -> bool;
}

impl Linear for f64 {
    fn zero() -> Self {
        0.0
    }
    fn plus(self, o: Self) -> Self {
        self + o
    }
    fn times(self, s: f64) -> Self {
        self * s
    }
    fn to_cpoint(self) -> CPoint {
        CPoint::from_point(Vec3::new(self, 0.0, 0.0))
    }
    fn from_cpoint(c: CPoint) -> Self {
        c.x
    }
    fn is_finite(self) -> bool {
        f64::is_finite(self)
    }
}

impl Linear for Vec3 {
    fn zero() -> Self {
        Vec3::ZERO
    }
    fn plus(self, o: Self) -> Self {
        self + o
    }
    fn times(self, s: f64) -> Self {
        self * s
    }
    fn to_cpoint(self) -> CPoint {
        CPoint::from_point(self)
    }
    fn from_cpoint(c: CPoint) -> Self {
        Vec3::new(c.x, c.y, c.z)
    }
    fn is_finite(self) -> bool {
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
    domain: [f64; 2],
}

impl Space {
    /// The space of `degree` on `knots`.
    ///
    /// # Errors
    ///
    /// `InvalidInput` for a degree outside 1 to [`MAX_DEGREE`], knots not finite or
    /// decreasing, too few or too many knots, more than [`MAX_SPACE_DIMENSION`] basis
    /// functions, a knot vector not clamped on a non-empty domain, or an interior knot repeated
    /// more often than the degree or lying on a domain end.
    pub fn new(degree: usize, knots: Vec<f64>) -> Result<Space> {
        if degree == 0 || degree > MAX_DEGREE {
            return Err(bad("a spline space's degree is outside 1 to 16"));
        }
        if knots.len() > MAX_KNOTS {
            return Err(bad("a knot vector past the bound"));
        }
        if knots.iter().any(|k| !k.is_finite()) {
            return Err(bad("a knot is not a finite number"));
        }
        if knots.windows(2).any(|w| matches!(w, [a, b] if b < a)) {
            return Err(bad("knots must not decrease"));
        }
        let n = knots
            .len()
            .checked_sub(degree + 1)
            .filter(|n| *n > degree)
            .ok_or_else(|| bad("too few knots for the degree"))?;
        if n > MAX_SPACE_DIMENSION {
            return Err(bad("a spline space past the bound"));
        }
        let (Some(&a), Some(&b)) = (knots.first(), knots.last()) else {
            return Err(bad("too few knots for the degree"));
        };
        let clamped = a < b
            && knots.iter().take(degree + 1).all(|k| *k == a)
            && knots.iter().skip(n).all(|k| *k == b);
        if !clamped {
            return Err(bad("the knot vector must be clamped on a non-empty domain"));
        }
        let inner: Vec<f64> = knots
            .iter()
            .skip(degree + 1)
            .take(n - degree - 1)
            .copied()
            .collect();
        let mut run = 0;
        for w in inner.windows(2) {
            run = if matches!(w, [x, y] if x == y) {
                run + 1
            } else {
                0
            };
            if run + 1 > degree {
                return Err(bad(
                    "an interior knot is repeated more often than the degree",
                ));
            }
        }
        if inner.first().is_some_and(|k| *k == a) || inner.last().is_some_and(|k| *k == b) {
            return Err(bad("an interior knot lies on a domain end"));
        }
        Ok(Space {
            degree,
            knots,
            domain: [a, b],
        })
    }

    /// Polynomials of `degree` on `[a, b]` (one Bézier piece).
    ///
    /// # Errors
    ///
    /// As [`Space::new`].
    pub fn polynomial(degree: usize, a: f64, b: f64) -> Result<Space> {
        let mut knots = Vec::new();
        knots.extend(std::iter::repeat_n(a, degree + 1));
        knots.extend(std::iter::repeat_n(b, degree + 1));
        Space::new(degree, knots)
    }

    /// Splines of `degree` with a simple knot at every interior break: `breaks` increase
    /// strictly, the first and last are the domain's ends.
    ///
    /// # Errors
    ///
    /// `InvalidInput` for no breaks or breaks that do not increase; as [`Space::new`].
    pub fn with_breaks(degree: usize, breaks: &[f64]) -> Result<Space> {
        let (Some(&a), Some(&b)) = (breaks.first(), breaks.last()) else {
            return Err(bad("no breaks"));
        };
        if breaks.len() > MAX_SPACE_DIMENSION
            || breaks.iter().any(|t| !t.is_finite())
            || breaks.windows(2).any(|w| !matches!(w, [x, y] if x < y))
        {
            return Err(bad("the breaks must increase"));
        }
        let mut knots = Vec::new();
        knots.extend(std::iter::repeat_n(a, degree + 1));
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

    /// The degree.
    pub fn degree(&self) -> usize {
        self.degree
    }

    /// The knot vector.
    pub fn knots(&self) -> &[f64] {
        &self.knots
    }

    /// The number of basis functions (control values of a spline in the space).
    pub fn count(&self) -> usize {
        self.knots.len().saturating_sub(self.degree + 1)
    }

    /// The domain `[a, b]`.
    pub fn domain(&self) -> [f64; 2] {
        self.domain
    }

    /// The `der`-th derivatives at `t` (clamped to the domain) of the basis functions that do not
    /// vanish there: the index of the first one and their values. At an interior knot, those of
    /// the polynomial piece that starts there; at the domain's end, those of the last piece.
    ///
    /// # Errors
    ///
    /// `InvalidInput` for a `t` that is not finite; those of [`basis_derivs`].
    pub fn basis(&self, t: f64, der: usize) -> Result<(usize, Vec<f64>)> {
        let [a, b] = self.domain;
        if !t.is_finite() {
            return Err(bad("a parameter is not a finite number"));
        }
        let t = hold(t, a, b);
        let side = if t >= b { Side::Left } else { Side::Right };
        self.basis_from(t, der, side)
    }

    /// [`Space::basis`] from the left of `t`: at an interior knot, the derivatives of the
    /// polynomial piece that ends there (elsewhere the same as from the right).
    ///
    /// # Errors
    ///
    /// As [`Space::basis`].
    pub fn basis_left(&self, t: f64, der: usize) -> Result<(usize, Vec<f64>)> {
        let [a, b] = self.domain;
        if !t.is_finite() {
            return Err(bad("a parameter is not a finite number"));
        }
        let t = hold(t, a, b);
        if t <= a {
            return self.basis(t, der);
        }
        self.basis_from(t, der, Side::Left)
    }

    fn basis_from(&self, t: f64, der: usize, side: Side) -> Result<(usize, Vec<f64>)> {
        let knots = KnotVector::from_slice(&self.knots)?;
        let found = basis_derivs(&knots, self.degree, t, side, der)?;
        let first = found
            .span
            .checked_sub(self.degree)
            .ok_or_else(|| bad("a knot span before the first basis function"))?;
        let values = found
            .derivs
            .get(der)
            .cloned()
            .ok_or_else(|| bad("a derivative order past the basis"))?;
        Ok((first, values))
    }

    /// The `der`-th derivative at `t` of the spline with control values `ctrl`.
    ///
    /// # Errors
    ///
    /// `InvalidInput` for a count of control values that is not the space's; as
    /// [`Space::basis`].
    pub fn eval<T: Linear>(&self, ctrl: &[T], t: f64, der: usize) -> Result<T> {
        if ctrl.len() != self.count() {
            return Err(bad("control values that do not match the space"));
        }
        let (first, values) = self.basis(t, der)?;
        Ok(values
            .iter()
            .zip(ctrl.iter().skip(first))
            .fold(T::zero(), |acc, (n, c)| acc.plus(c.times(*n))))
    }

    /// The splines of this space with `breaks` added as simple knots (those already knots are
    /// left as they are). The result contains this space.
    ///
    /// # Errors
    ///
    /// As [`Space::new`].
    pub fn refined(&self, breaks: &[f64]) -> Result<Space> {
        let [a, b] = self.domain;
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
    /// Where.
    pub t: f64,
    /// Which derivative (0: the value).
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
    /// The interpolant of `conds` in `space`.
    ///
    /// # Errors
    ///
    /// `InvalidInput` for a count of conditions that is not the space's, or conditions that do
    /// not determine a spline; as [`Space::basis`].
    pub fn new(space: Space, conds: Vec<Cond>) -> Result<Interpolant> {
        let n = space.count();
        if conds.len() != n {
            return Err(bad(
                "as many interpolation conditions as basis functions are needed",
            ));
        }
        let size = n
            .checked_mul(n)
            .ok_or_else(|| bad("a system past the bound"))?;
        let mut a: Vec<f64> = Vec::new();
        if !try_reserve_total(&mut a, size) {
            return Err(bad("a system past the bound"));
        }
        a.resize(size, 0.0);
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

    /// Interpolation by a single polynomial piece of the lowest degree that meets `conds`
    /// (degree one less than their number, at least one: a lone value is held constant), on
    /// `[a, b]`; with more than four conditions, a cubic spline whose interior knots average the
    /// conditions' parameters (taken as a sequence with one entry per condition, NURBS Book eq.
    /// 9.8 applied to that confluent sequence, which keeps every basis function's support over
    /// the condition it is matched with).
    ///
    /// # Errors
    ///
    /// `InvalidInput` for a parameter outside `[a, b]` or parameters that repeat too often; as
    /// [`Interpolant::new`].
    pub fn lowest(conds: Vec<Cond>, a: f64, b: f64) -> Result<Interpolant> {
        let mut conds = conds;
        if conds.iter().any(|c| !c.t.is_finite() || c.t < a || c.t > b) {
            return Err(bad("an interpolation parameter is outside the domain"));
        }
        if let [c] = conds.as_slice() {
            // A constant: the value and a zero slope (the caller supplies zero data for it).
            let t = c.t;
            conds.push(Cond { t, der: 1 });
        }
        let k = conds.len();
        if k <= 4 {
            return Interpolant::new(Space::polynomial(k.saturating_sub(1).max(1), a, b)?, conds);
        }
        let mut tau: Vec<f64> = conds.iter().map(|c| c.t).collect();
        tau.sort_by(f64::total_cmp);
        let mut breaks = vec![a];
        for w in tau.windows(3).skip(1).take(k - 4) {
            if let [x, y, z] = w {
                breaks.push((x + y + z) / 3.0);
            }
        }
        breaks.push(b);
        if breaks.windows(2).any(|w| !matches!(w, [x, y] if x < y)) {
            return Err(bad("the interpolation parameters repeat too often"));
        }
        Interpolant::new(Space::with_breaks(3, &breaks)?, conds)
    }

    /// The space it interpolates in.
    pub fn space(&self) -> &Space {
        &self.space
    }

    /// Its conditions.
    pub fn conds(&self) -> &[Cond] {
        &self.conds
    }

    /// The control values of the spline meeting the conditions with `data` (one per condition).
    ///
    /// # Errors
    ///
    /// `InvalidInput` for a count of data that is not the conditions', or control values that
    /// are not finite.
    pub fn fit<T: Linear>(&self, data: &[T]) -> Result<Vec<T>> {
        if data.len() != self.conds.len() {
            return Err(bad("as many interpolation values as conditions are needed"));
        }
        let out = self.lu.solve(data)?;
        if out.iter().any(|x| !x.is_finite()) {
            return Err(bad("interpolation did not give finite control values"));
        }
        Ok(out)
    }
}

/// An LU factorisation with partial pivoting of a dense square matrix (row-major).
#[derive(Clone, Debug)]
struct Lu {
    n: usize,
    a: Vec<f64>,
    piv: Vec<usize>,
}

/// `v[i]` and `v[j]` swapped, or the index error.
fn swap_at<T: Copy>(v: &mut [T], i: usize, j: usize) -> Result<()> {
    let (Some(&x), Some(&y)) = (v.get(i), v.get(j)) else {
        return Err(bad("an index past its system"));
    };
    if let Some(slot) = v.get_mut(i) {
        *slot = y;
    }
    if let Some(slot) = v.get_mut(j) {
        *slot = x;
    }
    Ok(())
}

/// `a[i]`, or the matrix error.
fn at(a: &[f64], i: usize) -> Result<f64> {
    a.get(i)
        .copied()
        .ok_or_else(|| bad("a matrix index past its size"))
}

impl Lu {
    fn new(n: usize, mut a: Vec<f64>) -> Result<Lu> {
        if Some(a.len()) != n.checked_mul(n) {
            return Err(bad("a matrix of the wrong size"));
        }
        let singular = || bad("the interpolation conditions do not determine a spline");
        let scale = a.iter().fold(0.0f64, |m, x| m.max(x.abs()));
        if !(scale > 0.0 && scale.is_finite()) {
            return Err(singular());
        }
        let mut piv = vec![0; n];
        for k in 0..n {
            let (mut best, mut big) = (k, 0.0);
            for r in k..n {
                let x = at(&a, r * n + k)?.abs();
                if x > big {
                    (best, big) = (r, x);
                }
            }
            if !gt(big, scale * 1e-13) {
                return Err(singular());
            }
            if let Some(p) = piv.get_mut(k) {
                *p = best;
            }
            if best != k {
                for c in 0..n {
                    swap_at(&mut a, k * n + c, best * n + c)?;
                }
            }
            let d = at(&a, k * n + k)?;
            for r in k + 1..n {
                let f = at(&a, r * n + k)? / d;
                if let Some(x) = a.get_mut(r * n + k) {
                    *x = f;
                }
                if f != 0.0 {
                    for c in k + 1..n {
                        let u = at(&a, k * n + c)?;
                        if let Some(x) = a.get_mut(r * n + c) {
                            *x -= f * u;
                        }
                    }
                }
            }
        }
        Ok(Lu { n, a, piv })
    }

    fn solve<T: Linear>(&self, b: &[T]) -> Result<Vec<T>> {
        let n = self.n;
        let mut x = b.to_vec();
        if x.len() != n {
            return Err(bad("a right-hand side of the wrong size"));
        }
        for (k, &p) in self.piv.iter().enumerate() {
            swap_at(&mut x, k, p)?;
        }
        let get = |x: &[T], i: usize| {
            x.get(i)
                .copied()
                .ok_or_else(|| bad("a vector index past its size"))
        };
        for r in 0..n {
            let mut acc = get(&x, r)?;
            for c in 0..r {
                acc = acc.plus(get(&x, c)?.times(-at(&self.a, r * n + c)?));
            }
            if let Some(v) = x.get_mut(r) {
                *v = acc;
            }
        }
        for r in (0..n).rev() {
            let mut acc = get(&x, r)?;
            for c in r + 1..n {
                acc = acc.plus(get(&x, c)?.times(-at(&self.a, r * n + c)?));
            }
            let d = at(&self.a, r * n + r)?;
            if let Some(v) = x.get_mut(r) {
                *v = acc.times(1.0 / d);
            }
        }
        Ok(x)
    }
}

/// The control values in `to` of the spline with control values `ctrl` in `from`, which `to`
/// contains: the same domain, a degree at least as high, and every knot of `from` among those of
/// `to` (with a polynomial `from` when the degree rises). Exact: Bézier degree elevation (NURBS
/// Book §5.5) to the target degree, then knot insertion of the knots `to` adds
/// ([`Curve::refine`]).
///
/// # Errors
///
/// `InvalidInput` for control values that do not match `from`, other domains, a lower target
/// degree, a raised degree of a spline with interior knots, or a knot of `from` missing from
/// `to`; those of the knot insertion.
pub fn embed<T: Linear>(from: &Space, ctrl: &[T], to: &Space) -> Result<Vec<T>> {
    if ctrl.len() != from.count() {
        return Err(bad("control values that do not match the space"));
    }
    let ([a0, b0], [a1, b1]) = (from.domain(), to.domain());
    if a0 != a1 || b0 != b1 {
        return Err(bad("the spaces' domains differ"));
    }
    let mut p = from.degree();
    let mut knots = from.knots().to_vec();
    let mut pts: Vec<T> = ctrl.to_vec();
    if p > to.degree() {
        return Err(bad("the target space's degree is lower"));
    }
    if p < to.degree() {
        if from.count() != p + 1 {
            return Err(bad("raising the degree of a spline with interior knots"));
        }
        while p < to.degree() {
            pts = elevate_bezier(&pts);
            p += 1;
        }
        knots = Vec::new();
        knots.extend(std::iter::repeat_n(a0, p + 1));
        knots.extend(std::iter::repeat_n(b0, p + 1));
    }
    // The knots `to` adds: a merge of the two sorted vectors.
    let target = to.knots();
    let mut missing = Vec::new();
    let mut j = 0;
    for &x in target {
        match knots.get(j) {
            Some(&k) if k == x => j += 1,
            Some(&k) if k < x => {
                return Err(bad("a knot of the spline is not in the target space"))
            }
            _ => missing.push(x),
        }
    }
    if j != knots.len() {
        return Err(bad("a knot of the spline is not in the target space"));
    }
    if missing.is_empty() {
        return Ok(pts);
    }
    let curve = Curve::new(pts.iter().map(|x| x.to_cpoint()).collect(), p, knots)?;
    let refined = curve.refine(&missing)?;
    if refined.knots() != target {
        return Err(bad("knot insertion did not reach the target space"));
    }
    Ok(refined.cpts().iter().copied().map(T::from_cpoint).collect())
}

/// A Bézier piece's control values one degree higher, the same polynomial (NURBS Book eq.
/// 5.36): `Q_i = (i / (p + 1)) P_(i-1) + (1 - i / (p + 1)) P_i`.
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

/// A monotone piecewise cubic Hermite function through `(x_k, y_k)`, both strictly increasing
/// (Fritsch and Carlson): slopes are the weighted harmonic means of the neighbouring secants
/// (Fritsch and Butland), the secant at the ends. Its slope is positive everywhere, and through
/// two points it is the straight line.
#[derive(Clone, Debug, PartialEq)]
pub struct Monotone {
    x: Vec<f64>,
    y: Vec<f64>,
    m: Vec<f64>,
}

impl Monotone {
    /// The monotone cubic through `(x, y)`.
    ///
    /// # Errors
    ///
    /// `InvalidInput` for fewer than two points, counts that differ, or values that are not
    /// finite or do not increase strictly.
    pub fn new(x: Vec<f64>, y: Vec<f64>) -> Result<Monotone> {
        let n = x.len();
        if n < 2 || y.len() != n {
            return Err(bad("a monotone cubic needs two points or more"));
        }
        let increasing = |v: &[f64]| {
            v.iter().all(|t| t.is_finite()) && v.windows(2).all(|w| matches!(w, [a, b] if a < b))
        };
        if !increasing(&x) || !increasing(&y) {
            return Err(bad("the points of a monotone cubic must increase"));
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
        Ok(Monotone { x, y, m })
    }

    /// The value and the first two derivatives at `t` (clamped to the points' range).
    pub fn eval(&self, t: f64) -> [f64; 3] {
        let n = self.x.len();
        let (Some(&lo), Some(&hi)) = (self.x.first(), self.x.last()) else {
            return [0.0; 3];
        };
        let t = hold(t, lo, hi);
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
        [value, d1, d2]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-10
    }

    /// Hermite interpolation reproduces a cubic from its values and end derivatives, and the
    /// lowest-degree interpolant through two values is the straight line.
    #[test]
    fn interpolation_meets_values_and_derivatives() {
        let f = |t: f64| 1.0 + 2.0 * t - 3.0 * t * t + 0.5 * t * t * t;
        let df = |t: f64| 2.0 - 6.0 * t + 1.5 * t * t;
        let d2f = |t: f64| -6.0 + 3.0 * t;
        let conds = vec![
            Cond { t: 0.0, der: 0 },
            Cond { t: 0.0, der: 1 },
            Cond { t: 0.0, der: 2 },
            Cond { t: 2.0, der: 0 },
        ];
        let it = Interpolant::lowest(conds, 0.0, 2.0).unwrap();
        let c = it.fit(&[f(0.0), df(0.0), d2f(0.0), f(2.0)]).unwrap();
        for k in 0..=10 {
            let t = f64::from(k) * 0.2;
            assert!(close(it.space().eval(&c, t, 0).unwrap(), f(t)), "{t}");
        }
        let line = Interpolant::lowest(
            vec![Cond { t: 0.0, der: 0 }, Cond { t: 1.0, der: 0 }],
            0.0,
            1.0,
        )
        .unwrap();
        let c = line.fit(&[2.0, 5.0]).unwrap();
        assert!(close(line.space().eval(&c, 0.25, 0).unwrap(), 2.75));
        let constant = Interpolant::lowest(vec![Cond { t: 0.3, der: 0 }], 0.0, 1.0).unwrap();
        let c = constant.fit(&[4.0, 0.0]).unwrap();
        assert!(close(constant.space().eval(&c, 0.9, 0).unwrap(), 4.0));
    }

    /// Many conditions: a cubic spline with averaged knots through samples of a smooth function
    /// with derivative conditions at both ends (values exact at the samples).
    #[test]
    fn spline_interpolation_with_end_derivatives() {
        let f = |t: f64| (2.0 * t).sin();
        let df = |t: f64| 2.0 * (2.0 * t).cos();
        let ts: Vec<f64> = (0..=8).map(|k| f64::from(k) / 8.0).collect();
        let mut conds: Vec<Cond> = ts.iter().map(|&t| Cond { t, der: 0 }).collect();
        conds.push(Cond { t: 0.0, der: 1 });
        conds.push(Cond { t: 1.0, der: 1 });
        let it = Interpolant::lowest(conds, 0.0, 1.0).unwrap();
        let mut data: Vec<f64> = ts.iter().map(|&t| f(t)).collect();
        data.push(df(0.0));
        data.push(df(1.0));
        let c = it.fit(&data).unwrap();
        for &t in &ts {
            assert!(close(it.space().eval(&c, t, 0).unwrap(), f(t)));
        }
        assert!(close(it.space().eval(&c, 0.0, 1).unwrap(), df(0.0)));
        assert!(close(it.space().eval(&c, 1.0, 1).unwrap(), df(1.0)));
        assert!((it.space().eval(&c, 0.53, 0).unwrap() - f(0.53)).abs() < 1e-4);
    }

    /// Embedding is exact: a quadratic polynomial raised to a cubic with knots inserted, and a
    /// cubic spline refined, evaluate the same everywhere; a space that does not contain the
    /// spline is refused.
    #[test]
    fn embedding_keeps_the_spline() {
        let from = Space::polynomial(2, 0.0, 1.0).unwrap();
        let ctrl = [
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(1.0, 2.0, 0.0),
            Vec3::new(3.0, -1.0, 1.0),
        ];
        let to = Space::with_breaks(3, &[0.0, 0.2, 0.5, 0.7, 1.0]).unwrap();
        let out = embed(&from, &ctrl, &to).unwrap();
        let spline = Space::with_breaks(3, &[0.0, 0.5, 1.0]).unwrap();
        let sctrl: Vec<f64> = (0..spline.count())
            .map(|i| (i as f64 * 1.7).sin())
            .collect();
        let finer = spline.refined(&[0.25, 0.5, 0.8]).unwrap();
        let sout = embed(&spline, &sctrl, &finer).unwrap();
        for k in 0..=20 {
            let t = f64::from(k) / 20.0;
            let off = from.eval(&ctrl, t, 0).unwrap() - to.eval(&out, t, 0).unwrap();
            assert!(off.length() < 1e-12);
            assert!(close(
                spline.eval(&sctrl, t, 0).unwrap(),
                finer.eval(&sout, t, 0).unwrap()
            ));
        }
        assert!(embed(&finer, &sout, &spline).is_err(), "a coarser space");
        assert!(
            embed(
                &spline,
                &sctrl,
                &Space::with_breaks(3, &[0.0, 0.4, 1.0]).unwrap()
            )
            .is_err(),
            "a knot missing"
        );
        assert!(
            embed(
                &spline,
                &sctrl,
                &Space::with_breaks(3, &[0.0, 0.5, 2.0]).unwrap()
            )
            .is_err(),
            "another domain"
        );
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
        assert!(close(m.eval(0.3)[0], 0.05) && close(m.eval(0.5)[0], 0.9));
        let line = Monotone::new(vec![0.0, 1.0], vec![2.0, 4.0]).unwrap();
        assert!(
            close(line.eval(0.25)[0], 2.5)
                && close(line.eval(0.7)[1], 2.0)
                && close(line.eval(0.7)[2], 0.0)
        );
        assert!(Monotone::new(vec![0.0, 0.0], vec![0.0, 1.0]).is_err());
        assert!(Monotone::new(vec![0.0, 1.0], vec![1.0, 0.0]).is_err());
        assert!(Monotone::new(vec![0.0, f64::NAN], vec![0.0, 1.0]).is_err());
    }

    #[test]
    fn hostile_spaces_are_refused() {
        assert!(Space::new(3, vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0]).is_ok());
        assert!(
            Space::new(3, vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0]).is_err(),
            "too few knots"
        );
        assert!(
            Space::new(3, vec![0.0, 0.0, 0.0, 0.1, 1.0, 1.0, 1.0, 1.0]).is_err(),
            "not clamped"
        );
        assert!(
            Space::new(1, vec![0.0, 0.0, 0.5, 0.5, 1.0, 1.0]).is_err(),
            "a discontinuous space"
        );
        assert!(Space::new(0, vec![0.0, 1.0]).is_err());
        assert!(Space::with_breaks(3, &[0.0, 0.5, 0.5, 1.0]).is_err());
        assert!(Space::with_breaks(3, &[0.0, f64::NAN, 1.0]).is_err());
        let s = Space::with_breaks(3, &[0.0, 1.0]).unwrap();
        assert!(s.eval(&[1.0, 2.0], 0.5, 0).is_err(), "wrong control count");
        assert!(s.basis(f64::NAN, 0).is_err());
        // Repeated conditions do not determine a spline.
        assert!(Interpolant::new(s.clone(), vec![Cond { t: 0.5, der: 0 }; 4]).is_err());
        assert!(Interpolant::lowest(vec![Cond { t: 2.0, der: 0 }], 0.0, 1.0).is_err());
    }
}
