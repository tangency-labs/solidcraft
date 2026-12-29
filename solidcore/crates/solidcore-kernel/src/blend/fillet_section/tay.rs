//! Truncated Taylor series in one variable, and the equal area thumbweight's area
//! integral and its implicit function along the blend: the series a station's thumbweight
//! and its s-derivatives are solved in, and the certificate's interval series of them.
//!
//! Fork: `sm_Tay`, `sm_TayOf`, its `operator+ - * /`, `sm_Wide`, `sm_Acos`, `sm_SinCos`,
//! `sm_TaySqrt`, `sm_TaySinCos`, `sm_PowN`, `sm_GnAreaIntegrand`, `sm_GnAreaSum`,
//! `sm_GnWedgeCos`, `sm_GnHalfAngle`, `sm_GnTarget`, `sm_GnInvert` and `sm_GnAreaCells` in
//! `source/SMLib/src/SmFilletSection.cpp` (tangency-labs/smlib@7102bc5; the cells' sums
//! off the grid and at points kept once each, f9b133a, smlib#109); see [`super`] for the
//! table.

use crate::math::det;
use core::ops::{Add, Div, Mul, Sub};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};

use super::form::Crossing;
use super::interval::Ivl;
use super::series::{GnScalar, VSer};
use crate::kernel::Kernel;
use crate::surface::procedural_blend::count_area_sum;

/// `SM_GN_TAY`: the order the series are truncated at.
pub const TAY: usize = 4;

/// `SM_GN_AREA_N`: the composite Simpson rule's number of intervals.
pub const AREA_N: i32 = 2048;

/// The ring `Z` of the fork's templates: `double`, `sm_Ivl` and series over either.
pub trait Ring:
    Copy + Add<Output = Self> + Sub<Output = Self> + Mul<Output = Self> + Div<Output = Self>
{
    /// `Z(double)`.
    fn lift(d: f64) -> Self;
}

impl Ring for f64 {
    fn lift(d: f64) -> Self {
        d
    }
}

impl Ring for Ivl {
    fn lift(d: f64) -> Self {
        Ivl::from(d)
    }
}

/// The scalars a series' functions are taken in (`double`, `sm_Ivl`).
pub trait TayScalar: Ring {
    /// `sm_Sqrt`.
    #[must_use]
    fn sqrt_s(self) -> Self;
    /// `sm_Acos`.
    #[must_use]
    fn acos_s(self) -> Self;
    /// `sm_SinCos`: `(sin, cos)`.
    fn sin_cos_s(self) -> (Self, Self);
}

/// `smos_Min(a, b)`: `(a < b) ? a : b`.
#[inline]
fn smin(a: f64, b: f64) -> f64 {
    if a < b {
        a
    } else {
        b
    }
}

/// `smos_Max(a, b)`: `(a > b) ? a : b`.
#[inline]
fn smax(a: f64, b: f64) -> f64 {
    if a > b {
        a
    } else {
        b
    }
}

/// `sm_Acos(double)`: the arc cosine of x clamped to [-1, 1].
#[must_use]
pub fn acos_clamped(x: f64) -> f64 {
    det::acos(smax(-1.0, smin(1.0, x)))
}

impl TayScalar for f64 {
    fn sqrt_s(self) -> Self {
        crate::geom::vector3d::sqrt(self)
    }
    fn acos_s(self) -> Self {
        acos_clamped(self)
    }
    fn sin_cos_s(self) -> (Self, Self) {
        (det::sin(self), det::cos(self))
    }
}

/// `sm_Wide`: `[a, b]` widened by `1e-15` relative (the C library's `acos`, `sin` and
/// `cos` are within an ulp or two), or the whole line if either is NaN.
#[must_use]
pub fn wide(a: f64, b: f64) -> Ivl {
    if a.is_nan() || b.is_nan() {
        return Ivl::whole();
    }
    Ivl::new(
        a - (a.abs() * 1.0e-15 + 1.0e-300),
        b + (b.abs() * 1.0e-15 + 1.0e-300),
    )
}

impl TayScalar for Ivl {
    fn sqrt_s(self) -> Self {
        self.sqrt()
    }
    fn acos_s(self) -> Self {
        let inside = self.lo >= -1.0 && self.hi <= 1.0;
        if !inside {
            return Ivl::whole();
        }
        wide(det::acos(self.hi), det::acos(self.lo))
    }
    /// On `[0, pi/2]` (the double below pi/2 its top), where sin rises and cos falls; the
    /// whole line elsewhere.
    fn sin_cos_s(self) -> (Self, Self) {
        let inside = self.lo >= 0.0 && self.hi <= core::f64::consts::FRAC_PI_2;
        if !inside {
            return (Ivl::whole(), Ivl::whole());
        }
        (
            wide(det::sin(self.lo), det::sin(self.hi)),
            wide(det::cos(self.hi), det::cos(self.lo)),
        )
    }
}

/// `sm_Tay`: a series holding `N` coefficients, `c[i]` the coefficient of `x^i`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TayN<S, const N: usize> {
    /// The coefficients.
    pub c: [S; N],
}

impl<S: Ring, const N: usize> TayN<S, N> {
    /// `sm_Tay()`: zero.
    #[must_use]
    pub fn zero() -> Self {
        Self {
            c: [S::lift(0.0); N],
        }
    }

    /// `sm_TayOf(x0, x1)`: `x0 + x1 x`.
    #[must_use]
    pub fn of_terms(x0: S, x1: S) -> Self {
        let mut r = Self::zero();
        r.set(0, x0);
        r.set(1, x1);
        r
    }

    /// The coefficient of `x^i` (0 past the truncation).
    #[must_use]
    pub fn at(&self, i: usize) -> S {
        self.c.get(i).copied().unwrap_or_else(|| S::lift(0.0))
    }

    /// Sets the coefficient of `x^i` (none past the truncation).
    pub fn set(&mut self, i: usize, v: S) {
        if let Some(x) = self.c.get_mut(i) {
            *x = v;
        }
    }
}

impl<S: Ring, const N: usize> Ring for TayN<S, N> {
    /// `sm_Tay(double d)`: the constant d.
    fn lift(d: f64) -> Self {
        let mut r = Self::zero();
        r.set(0, S::lift(d));
        r
    }
}

impl<S: Ring, const N: usize> Add for TayN<S, N> {
    type Output = Self;
    fn add(self, b: Self) -> Self {
        let mut r = Self::zero();
        for (ri, (&ai, &bi)) in r.c.iter_mut().zip(self.c.iter().zip(&b.c)) {
            *ri = ai + bi;
        }
        r
    }
}

impl<S: Ring, const N: usize> Sub for TayN<S, N> {
    type Output = Self;
    fn sub(self, b: Self) -> Self {
        let mut r = Self::zero();
        for (ri, (&ai, &bi)) in r.c.iter_mut().zip(self.c.iter().zip(&b.c)) {
            *ri = ai - bi;
        }
        r
    }
}

impl<S: Ring, const N: usize> Mul for TayN<S, N> {
    type Output = Self;
    fn mul(self, b: Self) -> Self {
        let mut r = Self::zero();
        for i in 0..N {
            let mut sum = S::lift(0.0);
            for k in 0..=i {
                sum = sum + self.at(k) * b.at(i - k);
            }
            r.set(i, sum);
        }
        r
    }
}

impl<S: Ring, const N: usize> Div for TayN<S, N> {
    type Output = Self;
    /// `q_i = (a_i - sum_{k=1..i} b_k q_(i-k)) / b_0` (an interval `b_0` holding 0 gives
    /// the whole line).
    fn div(self, b: Self) -> Self {
        let mut r = Self::zero();
        for i in 0..N {
            let mut sum = self.at(i);
            for k in 1..=i {
                sum = sum - b.at(k) * r.at(i - k);
            }
            r.set(i, sum / b.at(0));
        }
        r
    }
}

/// `sm_TaySqrt`: `r_0 = sqrt(y_0)`, `r_i = (y_i - sum_{k=1..i-1} r_k r_(i-k)) / (2 r_0)`.
#[must_use]
pub fn tay_sqrt<S: TayScalar, const N: usize>(y: &TayN<S, N>) -> TayN<S, N> {
    let mut r = TayN::zero();
    r.set(0, y.at(0).sqrt_s());
    for i in 1..N {
        let mut sum = y.at(i);
        for k in 1..i {
            sum = sum - r.at(k) * r.at(i - k);
        }
        r.set(i, sum / (S::lift(2.0) * r.at(0)));
    }
    r
}

/// A series with the certificate's usual truncation.
pub type Tay<S> = TayN<S, { TAY + 1 }>;

/// `sm_TaySinCos`: `sin u` and `cos u`, coefficient by coefficient from
/// `(sin u)' = cos u u'`, `(cos u)' = -sin u u'`.
#[must_use]
pub fn tay_sin_cos<S: TayScalar>(u: &Tay<S>) -> (Tay<S>, Tay<S>) {
    let mut rs = Tay::zero();
    let mut rc = Tay::zero();
    let (s0, c0) = u.at(0).sin_cos_s();
    rs.set(0, s0);
    rc.set(0, c0);
    for i in 1..=TAY {
        let mut a = S::lift(0.0);
        let mut b = S::lift(0.0);
        for k in 1..=i {
            a = a + S::lift(k as f64) * u.at(k) * rc.at(i - k);
            b = b + S::lift(k as f64) * u.at(k) * rs.at(i - k);
        }
        rs.set(i, a / S::lift(i as f64));
        rc.set(i, (S::lift(0.0) - b) / S::lift(i as f64));
    }
    (rs, rc)
}

/// `sm_PowN`: `a^n`, multiplied up from 1.
#[must_use]
pub fn pow_n<Z: Ring>(a: Z, n: usize) -> Z {
    let mut r = Z::lift(1.0);
    for _ in 0..n {
        r = r * a;
    }
    r
}

/// `sm_GnAreaIntegrand`: `a b' - a' b` of the order-n section between two planes at t,
/// `(1 - w)^2 t^(n+1) (1 - t)^(n+1) ((n + 2) d1 d2 + t (1 - t) w (2 - w)) / (D^2 d1^2 d2^2)`,
/// `D = (1 - t)^(n+1) + t^(n+1)`, `d1 = 1 - w + w t`, `d2 = 1 - w t`.
#[must_use]
pub fn gn_area_integrand<Z: Ring>(n: usize, t: f64, w: Z) -> Z {
    let one = Z::lift(1.0);
    let t = Z::lift(t);
    let u = one - t;
    let tn = pow_n(t, n + 1);
    let un = pow_n(u, n + 1);
    let d = un + tn;
    let d1 = one - w + w * t;
    let d2 = one - w * t;
    let v = one - w;
    let num =
        v * v * tn * un * (Z::lift((n + 2) as f64) * d1 * d2 + t * u * w * (Z::lift(2.0) - w));
    num / (d * d * d1 * d1 * d2 * d2)
}

/// `sm_GnAreaSum`: the area integral `I(w)` of the order-n section (twice the area it
/// takes off between two planes, over `|e1 x e2|`), by composite Simpson on
/// [`AREA_N`] intervals; a series in w gives its w-derivatives.
#[must_use]
pub fn gn_area_sum<Z: Ring>(n: usize, w: Z) -> Z {
    let mut sum = Z::lift(0.0);
    for i in 0..=AREA_N {
        sum = sum + area_term(n, i, w);
    }
    sum / Z::lift(3.0 * f64::from(AREA_N))
}

/// Term `i` of [`gn_area_sum`]: the integrand at node `i` times its Simpson weight.
fn area_term<Z: Ring>(n: usize, i: i32, w: Z) -> Z {
    let c = if i == 0 || i == AREA_N {
        1.0
    } else if i % 2 != 0 {
        4.0
    } else {
        2.0
    };
    Z::lift(c) * gn_area_integrand(n, f64::from(i) / f64::from(AREA_N), w)
}

/// Node `i`'s factors of [`gn_area_integrand`] that do not depend on w, each formed as the
/// integrand forms it (`Z::lift(t)`, `u = 1 - t`, `t^(n+1)`, `u^(n+1)`, `t u`, `D^2`), so
/// [`area_term_at`] over them is [`area_term`], bit for bit.
#[derive(Clone, Copy, Debug)]
struct AreaNode<Z> {
    /// The Simpson weight, lifted.
    c: Z,
    /// t, lifted.
    t: Z,
    /// `t^(n+1)`.
    tn: Z,
    /// `(1 - t)^(n+1)`.
    un: Z,
    /// `t (1 - t)`.
    tu: Z,
    /// `D^2`, `D = (1 - t)^(n+1) + t^(n+1)`.
    dd: Z,
}

impl<Z: Ring> AreaNode<Z> {
    /// Node `i` of the order-n sum.
    fn new(n: usize, i: i32) -> Self {
        let c = if i == 0 || i == AREA_N {
            1.0
        } else if i % 2 != 0 {
            4.0
        } else {
            2.0
        };
        let one = Z::lift(1.0);
        let t = Z::lift(f64::from(i) / f64::from(AREA_N));
        let u = one - t;
        let tn = pow_n(t, n + 1);
        let un = pow_n(u, n + 1);
        let d = un + tn;
        Self {
            c: Z::lift(c),
            t,
            tn,
            un,
            tu: t * u,
            dd: d * d,
        }
    }
}

/// [`area_term`] from the node's factors that do not depend on w: the same operations on
/// the same operands, in the same order ([`gn_area_integrand`]'s `w t` and `1 - w`, each
/// formed twice there, are formed once).
fn area_term_at<Z: Ring>(n: usize, node: &AreaNode<Z>, w: Z) -> Z {
    let one = Z::lift(1.0);
    let wt = w * node.t;
    let v = one - w;
    let d1 = v + wt;
    let d2 = one - wt;
    let num = v
        * v
        * node.tn
        * node.un
        * (Z::lift((n + 2) as f64) * d1 * d2 + node.tu * w * (Z::lift(2.0) - w));
    node.c * (num / (node.dd * d1 * d1 * d2 * d2))
}

/// The orders whose nodes [`area_nodes`] keeps for the process.
const KEPT_ORDERS: usize = 8;

/// The nodes of the order-n sum of series ([`AreaNode`]), formed once for the process for
/// an order below [`KEPT_ORDERS`] (about 1 MB an order), else for this call.
fn area_nodes(n: usize) -> std::borrow::Cow<'static, [AreaNode<Tay<Ivl>>]> {
    static KEPT: [OnceLock<Vec<AreaNode<Tay<Ivl>>>>; KEPT_ORDERS] =
        [const { OnceLock::new() }; KEPT_ORDERS];
    let form = || {
        (0..=AREA_N)
            .map(|i| AreaNode::new(n, i))
            .collect::<Vec<_>>()
    };
    match KEPT.get(n) {
        Some(kept) => std::borrow::Cow::Borrowed(kept.get_or_init(form).as_slice()),
        None => std::borrow::Cow::Owned(form()),
    }
}

/// The nodes of one item of [`gn_area_sum_shared`].
const AREA_NODES_PER_ITEM: usize = 128;

/// The most threads [`gn_area_sum_shared`] shares one sum over.
const AREA_MOST_THREADS: usize = 8;

/// [`gn_area_sum`] of a series in w, its terms worked out from the nodes' factors that do
/// not depend on w ([`area_nodes`], kept) on threads beside each other
/// ([`solidcore_par::map`], [`AREA_NODES_PER_ITEM`] nodes an item), then added up on the
/// calling thread in node order, as [`gn_area_sum`] adds them: the same sum, bit for bit.
/// Not upstream: a sum of series over a cell of w took about 10 ms on one thread, and a
/// G^n section certificate's root finding waits for them one after another
/// ([`GnAreaCells`]). The threads are started for the call and the caller only waits for
/// them: it may hold a cell's `OnceLock` while it fills it, so it must not take up other
/// work meanwhile.
#[must_use]
pub fn gn_area_sum_shared(n: usize, w: Tay<Ivl>) -> Tay<Ivl> {
    let nodes = area_nodes(n);
    // each item's first node
    let mut items = Vec::new();
    let mut first = 0;
    while first < nodes.len() {
        items.push(first);
        first += AREA_NODES_PER_ITEM;
    }
    let terms = solidcore_par::map("solidcore-area", &items, AREA_MOST_THREADS, |&first| {
        let end = nodes.len().min(first + AREA_NODES_PER_ITEM);
        nodes
            .get(first..end)
            .unwrap_or_default()
            .iter()
            .map(|node| area_term_at(n, node, w))
            .collect::<Vec<_>>()
    });
    if terms.iter().any(Option::is_none) {
        // an item panicked: the sum on this thread, which panics as it did
        return gn_area_sum(n, w);
    }
    let mut sum = Tay::lift(0.0);
    for term in terms.into_iter().flatten().flatten() {
        sum = sum + term;
    }
    sum / Tay::lift(3.0 * f64::from(AREA_N))
}

/// `sm_GnWedgeCos`: the cosine of the angle between the ball's radii to its contacts,
/// `x = (F1 - V).(F2 - V) / (r1 r2)`, as a series in s from the feet's and V's
/// s-coefficients to `order` (their eps order 0).
#[must_use]
pub fn gn_wedge_cos<S: Ring + GnScalar>(
    f: &[VSer<S>; 2],
    v: &VSer<S>,
    rr: f64,
    order: usize,
) -> Tay<S> {
    let mut x = Tay::zero();
    for c in 0..3 {
        let mut a = [Tay::<S>::zero(); 2];
        for (af, ff) in a.iter_mut().zip(f) {
            let (Some(fc), Some(vc)) = (ff.a.get(c), v.a.get(c)) else {
                continue;
            };
            let mut i = 0;
            while i <= order && i <= TAY {
                af.set(i, fc.at(i, 0) - vc.at(i, 0));
                i += 1;
            }
        }
        let [a0, a1] = a;
        x = x + a0 * a1;
    }
    let inv = S::lift(1.0) / S::lift(rr);
    for xi in &mut x.c {
        *xi = *xi * inv;
    }
    x
}

/// `sm_GnHalfAngle`: `u = acos(x) / 2`, `u' = -x' / (2 sqrt(1 - x^2))`.
#[must_use]
pub fn gn_half_angle<S: TayScalar>(x: &Tay<S>) -> Tay<S> {
    let q = tay_sqrt(&(Tay::lift(1.0) - *x * *x));
    let mut dx = Tay::zero();
    for i in 0..TAY {
        dx.set(i, x.at(i + 1) * S::lift((i + 1) as f64));
    }
    let v = dx / q;
    let mut u = Tay::zero();
    u.set(0, x.at(0).acos_s() * S::lift(0.5));
    for i in 1..=TAY {
        u.set(i, (S::lift(0.0) - v.at(i - 1)) / S::lift(2.0 * i as f64));
    }
    u
}

/// `sm_GnTarget`: the area integral the ball's circle takes off for half the angle u
/// between its radii, `(sin u - u cos u) / sin^3 u`.
#[must_use]
pub fn gn_target<S: TayScalar>(u: &Tay<S>) -> Tay<S> {
    let (s, c) = tay_sin_cos(u);
    (s - *u * c) / (s * s * s)
}

/// The rule a G^n section's thumbweight is resolved by at every station, from the wedge the
/// ball sits in there (not upstream but for the equal area one): w is the root of
/// `measure(w) = target(u)`, u half the angle between the ball's radii to its contacts. Each
/// measure falls as w rises over the whole of `w < 1`, so the root is the only one, and both
/// sides are written over any [`Ring`], so the root, its s-derivatives and their enclosures
/// come from one form.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum WedgeRule {
    /// The section takes off the area the ball's circle does ([`gn_area_sum`], [`gn_target`]).
    #[default]
    EqualArea,
    /// The section passes through the middle of the circular round of the ball's radius over
    /// `lead_in` ([`gn_middle_reach`]): it leaves the faces `lead_in` times as far out as that
    /// round does and touches it halfway, its curvature climbing from the faces' own to one peak
    /// there. Not upstream.
    SharedMiddle {
        /// The ball's radius over the circular round's, above 1.
        lead_in: f64,
    },
}

impl WedgeRule {
    /// The rule a definition's thumbweight names: 2 the equal area
    /// ([`super::section::GN_THUMBWEIGHT_EQUAL_AREA`]), above 2 the shared middle at a lead-in of
    /// half of it (exact in floating point, so the stored number gives back the lead-in it was
    /// made of); `None` for a thumbweight that is itself w.
    #[must_use]
    pub fn of(thumbweight: f64) -> Option<Self> {
        if thumbweight == super::section::GN_THUMBWEIGHT_EQUAL_AREA {
            return Some(Self::EqualArea);
        }
        let lead_in = 0.5 * thumbweight;
        (lead_in > 1.0 && lead_in <= super::section::GN_MAX_LEAD_IN)
            .then_some(Self::SharedMiddle { lead_in })
    }

    /// The thumbweight that names the rule ([`Self::of`]).
    #[must_use]
    pub fn thumbweight(self) -> f64 {
        match self {
            Self::EqualArea => super::section::GN_THUMBWEIGHT_EQUAL_AREA,
            Self::SharedMiddle { lead_in } => 2.0 * lead_in,
        }
    }

    /// How its section crosses from one face to the other: a lead-in's as softly as its length
    /// asks ([`cad_geom::lead_in::softness`]), one number for the whole blend, whatever its wedges.
    /// Neither measure changes with it: the area is the equal area rule's, whose crossing is plain,
    /// and f is 1/2 in the middle of either.
    #[must_use]
    pub fn crossing(self) -> Crossing {
        match self {
            Self::EqualArea => Crossing::Plain,
            Self::SharedMiddle { lead_in } => {
                let e = cad_geom::lead_in::softness(lead_in);
                if e > 1.0 {
                    Crossing::Soft(e)
                } else {
                    Crossing::Plain
                }
            }
        }
    }

    /// The crossing of a section under `rule`; of a thumbweight given as it is, the plain one.
    #[must_use]
    pub fn crossing_of(rule: Option<Self>) -> Crossing {
        rule.map_or(Crossing::Plain, Self::crossing)
    }

    /// What the rule reads off the order-n section at the thumbweight `w`; a series in w
    /// gives its w-derivatives.
    #[must_use]
    pub fn measure<Z: Ring>(self, n: usize, w: Z) -> Z {
        match self {
            Self::EqualArea => gn_area_sum(n, w),
            Self::SharedMiddle { .. } => gn_middle_reach(w),
        }
    }

    /// [`Self::measure`] of a series over an interval of w, the area's sum shared between
    /// threads ([`gn_area_sum_shared`]).
    fn measure_over(self, n: usize, w: Tay<Ivl>) -> Tay<Ivl> {
        match self {
            Self::EqualArea => gn_area_sum_shared(n, w),
            Self::SharedMiddle { .. } => gn_middle_reach(w),
        }
    }

    /// The measure the rule asks for, for half the angle u between the ball's radii.
    #[must_use]
    pub fn target<S: TayScalar>(self, u: &Tay<S>) -> Tay<S> {
        match self {
            Self::EqualArea => gn_target(u),
            Self::SharedMiddle { lead_in } => {
                let (_, c) = tay_sin_cos(u);
                Tay::lift(1.0) / (Tay::lift(lead_in) * (Tay::lift(1.0) + c))
            }
        }
    }
}

/// How far from the edge the middle (t = 1/2) of a section between two planes lies, over
/// `R sin^2 u / cos u`: R the ball's radius, u half the angle between its radii to its contacts.
/// Not upstream.
///
/// With `e1`, `e2` the rails' points from the edge, both `d = R cot(alpha / 2)` long and `alpha`
/// apart, `S(t) = f (1 - p1) e1 + (1 - f) p2 e2`. At the middle f is 1/2 and `p1 = 1 - p2 =
/// 1 / (2 - w)` whatever the order, so S lies on the bisector at `d cos(alpha/2) (1 - w) / (2 - w)`,
/// and `sin(alpha/2) = cos u`. The circular round of radius r has its middle at
/// `r / sin(alpha/2) - r = r (1 - cos u) / cos u`: the two are one point where
///
/// ```text
/// (1 - w) / (2 - w) = r (1 - cos u) / (R sin^2 u) = r / (R (1 + cos u)).
/// ```
///
/// Written `1 - 1 / (2 - w)`, which reads an interval of w once. It falls from 1 to 0 over
/// `w < 1`, and the right side lies between 0 and 1 for every R > r.
#[must_use]
pub fn gn_middle_reach<Z: Ring>(w: Z) -> Z {
    let one = Z::lift(1.0);
    one - one / (Z::lift(2.0) - w)
}

/// `sm_GnInvert`: `w(s)` from `I(w(s)) = Tg(s)`, `w(s)` in `w0`: `Tg_i` is the coefficient
/// of `sigma^i` in `sum_m d_m dw^m`, `d_m = I^(m)(w(s)) / m!` (held by `d` over `w0`), in
/// which `w_i` enters only through `d_1 w_i`.
#[must_use]
pub fn gn_invert<S: Ring>(tg: &Tay<S>, d: &Tay<S>, w0: S) -> Tay<S> {
    let mut dw = Tay::zero();
    for i in 1..=TAY {
        let mut p = S::lift(0.0);
        let mut pow = dw;
        for m in 2..=i {
            pow = pow * dw;
            p = p + d.at(m) * pow.at(i);
        }
        dw.set(i, (tg.at(i) - p) / d.at(1));
    }
    dw.set(0, w0);
    dw
}

/// `sm_GnAreaCells`: enclosures of I's Taylor coefficients in w over intervals of w, on a
/// grid of cells over an edge's thumbweights, each computed once: cell k's series holds
/// `I^(m)(w) / m!` for every w in it, and the hull of the cells an interval meets holds
/// them over that interval. An interval off the grid is taken on its own, and I at a
/// point of w (the root's guess) too: each once, kept by its ends' bits (the same w, the
/// same sum; f9b133a, smlib#109), an interval's ends first widened to a grid matched to
/// its width ([`snap_out`], #13383).
#[derive(Clone, Debug, Default)]
pub struct GnAreaCells {
    /// `lOrder`: n.
    pub order: usize,
    /// Not upstream: the rule whose measure of w the cells enclose, in place of I alone.
    pub rule: WedgeRule,
    /// `sE`: the cells' ends.
    pub ends: Vec<f64>,
    /// `sHave`, `sI`, `sOff`, `sAt`: the enclosures, one store shared by this one's copies
    /// (not upstream: the section build's spans certified beside each other read and add to
    /// one store, [`super::section`]'s `SpanAhead`). Each is worked out once, by the first
    /// copy that asks for it, from its cell, its interval or its point alone, so which copy
    /// that was changes no bit of it; a copy asking while another works it out waits for it.
    memo: Arc<Mutex<AreaMemo>>,
}

/// One enclosure of [`GnAreaCells`]: empty until the first copy that asks works it out.
type Slot<T> = Arc<OnceLock<T>>;

/// [`GnAreaCells`]' enclosures, each a slot taken out under the store's lock and filled
/// outside it.
#[derive(Debug, Default)]
struct AreaMemo {
    /// `sHave`, `sI`: the cells' series.
    series: Vec<Slot<Tay<Ivl>>>,
    /// `sOff`: the intervals off the grid, by their ends' bits.
    off: BTreeMap<(u64, u64), Slot<Tay<Ivl>>>,
    /// `sAt`: I at points of w, by their bits.
    at: BTreeMap<u64, Slot<Ivl>>,
}

/// The enclosures a store holds: the cells' series (each or none) and those off the grid
/// and at points, by their keys.
type AreaValues = (
    Vec<Option<Tay<Ivl>>>,
    BTreeMap<(u64, u64), Tay<Ivl>>,
    BTreeMap<u64, Ivl>,
);

impl AreaMemo {
    /// The enclosures worked out so far.
    fn values(&self) -> AreaValues {
        (
            self.series.iter().map(|s| s.get().copied()).collect(),
            self.off
                .iter()
                .filter_map(|(key, s)| s.get().map(|v| (*key, *v)))
                .collect(),
            self.at
                .iter()
                .filter_map(|(key, s)| s.get().map(|v| (*key, *v)))
                .collect(),
        )
    }
}

impl PartialEq for GnAreaCells {
    /// The same grid and the same enclosures worked out (one store, or two that hold the
    /// same).
    fn eq(&self, other: &Self) -> bool {
        if self.order != other.order || self.rule != other.rule || self.ends != other.ends {
            return false;
        }
        if Arc::ptr_eq(&self.memo, &other.memo) {
            return true;
        }
        let mine = self.memo().values();
        mine == other.memo().values()
    }
}

impl GnAreaCells {
    /// The store, also after a panic on another thread that held it (its lock is only held
    /// to take out or add a slot).
    fn memo(&self) -> MutexGuard<'_, AreaMemo> {
        self.memo.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// `Init`: `cells` cells over `[lo, hi]`, with a store of its own (copies taken before
    /// keep the one they share).
    pub fn init(&mut self, n: usize, lo: f64, hi: f64, cells: u16) {
        self.order = n;
        self.ends.clear();
        for k in 0..=cells {
            self.ends
                .push(lo + (hi - lo) * f64::from(k) / f64::from(cells));
        }
        self.memo = Arc::new(Mutex::new(AreaMemo {
            series: (0..cells).map(|_| Slot::default()).collect(),
            ..AreaMemo::default()
        }));
    }

    /// Takes in the enclosures `other`, cells on the same grid, worked out and this one has
    /// not (nothing where they share this one's store). Each is worked out from its cell,
    /// its interval or its point alone, so either one's is the other's: what this one holds
    /// afterwards only saves work. Another grid's are left out. Not upstream.
    pub fn absorb(&mut self, other: &GnAreaCells) {
        if Arc::ptr_eq(&self.memo, &other.memo)
            || self.order != other.order
            || self.rule != other.rule
            || self.ends != other.ends
        {
            return;
        }
        let (series, off, at) = other.memo().values();
        let mut mine = self.memo();
        for (slot, theirs) in mine.series.iter().zip(series) {
            if let Some(v) = theirs {
                let _ = slot.set(v);
            }
        }
        for (key, v) in off {
            let _ = mine.off.entry(key).or_default().set(v);
        }
        for (key, v) in at {
            let _ = mine.at.entry(key).or_default().set(v);
        }
    }

    /// How many cells, intervals off the grid and points have their enclosures worked out.
    #[cfg(test)]
    fn kept(&self) -> (usize, usize, usize) {
        let (series, off, at) = self.memo().values();
        (series.iter().flatten().count(), off.len(), at.len())
    }

    /// `At`: I at `w`, an enclosure.
    pub fn at(&mut self, k: &Kernel, w: f64) -> Ivl {
        let (order, rule) = (self.order, self.rule);
        let slot = Arc::clone(self.memo().at.entry(w.to_bits()).or_default());
        *slot.get_or_init(|| {
            count_area_sum(k);
            rule.measure::<Ivl>(order, Ivl::from(w))
        })
    }

    /// `Over`'s interval off the grid, taken on its own once, and the interval it is summed
    /// over: `w` widened by [`snap_out`], or `w` itself where the widened interval would
    /// reach w = 1 and `w` does not (I's integrand divides by `1 - w + w t` and `1 - w t`,
    /// which vanish there; the sum over `w` stays finite).
    fn off_grid(&mut self, k: &Kernel, w: Ivl) -> (Tay<Ivl>, Ivl) {
        let (order, rule) = (self.order, self.rule);
        let wide = snap_out(w);
        let w = if wide.hi >= 1.0 && w.hi < 1.0 {
            w
        } else {
            wide
        };
        let key = (w.lo.to_bits(), w.hi.to_bits());
        let slot = Arc::clone(self.memo().off.entry(key).or_default());
        let series = *slot.get_or_init(|| {
            count_area_sum(k);
            rule.measure_over(order, Tay::of_terms(w, Ivl::from(1.0)))
        });
        (series, w)
    }

    /// `Over`: the series of I in w over the interval `w`.
    pub fn over(&mut self, k: &Kernel, w: Ivl) -> Tay<Ivl> {
        self.over_held(k, w).0
    }

    /// [`Self::over`], and an interval that holds `w` over all of which the series holds
    /// I's coefficients: off the grid the interval it was summed over (#13383), on the
    /// grid `w` itself (the cells' hull holds more; the fork's Newton test takes `w`).
    pub fn over_held(&mut self, k: &Kernel, w: Ivl) -> (Tay<Ivl>, Ivl) {
        let cells = self.ends.len().saturating_sub(1);
        let (Some(&front), Some(&back)) = (self.ends.first(), self.ends.last()) else {
            return self.off_grid(k, w);
        };
        if cells < 1 || !(w.lo >= front && w.hi <= back) {
            return self.off_grid(k, w);
        }
        // std::upper_bound / std::lower_bound, less one, clamped to the cells
        let ub = self.ends.partition_point(|&e| e <= w.lo);
        let lb = self.ends.partition_point(|&e| e < w.hi);
        let top = cells - 1;
        let k0 = ub.saturating_sub(1).min(top);
        let k1 = lb.saturating_sub(1).min(top).max(k0);
        let mut r = Tay::<Ivl>::zero();
        for k in k0..=k1 {
            let (Some(&e0), Some(&e1)) = (self.ends.get(k), self.ends.get(k + 1)) else {
                continue;
            };
            let (order, rule) = (self.order, self.rule);
            let Some(slot) = self.memo().series.get(k).map(Arc::clone) else {
                continue;
            };
            let sk = *slot.get_or_init(|| {
                rule.measure_over(order, Tay::of_terms(Ivl::new(e0, e1), Ivl::from(1.0)))
            });
            for (rm, &sm) in r.c.iter_mut().zip(&sk.c) {
                *rm = if k == k0 { sm } else { rm.hull(sm) };
            }
        }
        (r, w)
    }
}

/// The exponent bits of an f64: of a positive normal `d` (sign bit clear), they alone are
/// `2^floor(log2 d)`.
const EXP_MASK: u64 = 0x7ff0_0000_0000_0000;

/// An interval of w widened outward to a power-of-two grid matched to its width, so the
/// near-equal intervals the root's Newton steps and the pieces of one span ask about
/// (#13383: an edge whose thumbweight hardly varies) share one area sum. The step is
/// `2^floor(log2 d) / 4`, `d` the width as rounded (`w.hi - w.lo` in f64): a power of two
/// in `(d / 8, d / 4]`. Each end moves out by less than a step, so the interval grows by
/// less than half its width (at most 1.5 times as wide), and dividing by the step,
/// flooring and multiplying back are exact: the result holds `w`, and a sum over it holds
/// the sums over `w`. The grids of different widths are nested (powers of two), so where
/// both are widened, an interval inside another widens to one inside the other's widened
/// interval. A point, an interval with a NaN or infinite end or width, one too narrow for
/// a normal step, or one whose snapped ends do not hold it is kept as it is.
fn snap_out(w: Ivl) -> Ivl {
    let d = w.hi - w.lo;
    if !(d.is_normal() && d > 0.0 && w.lo.is_finite() && w.hi.is_finite()) {
        return w;
    }
    // 2^floor(log2 d), from the exponent bits (d > 0 and normal), over 4
    let step = f64::from_bits(d.to_bits() & EXP_MASK) * 0.25;
    if !step.is_normal() {
        return w;
    }
    let lo = (w.lo / step).floor() * step;
    let hi = (w.hi / step).ceil() * step;
    if lo <= w.lo && hi >= w.hi && lo.is_finite() && hi.is_finite() {
        Ivl::new(lo, hi)
    } else {
        w
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn series_ring_and_functions() {
        // (1 + x)^2 / (1 + x) = 1 + x
        let a = Tay::of_terms(1.0, 1.0);
        let q = (a * a) / a;
        assert!((q.c[0] - 1.0).abs() < 1e-15 && (q.c[1] - 1.0).abs() < 1e-15);
        assert!(q.c[2..].iter().all(|c| c.abs() < 1e-15));
        // sqrt(1 + x): 1, 1/2, -1/8, 1/16, -5/128
        let r = tay_sqrt(&a);
        for (c, e) in r.c.iter().zip([1.0, 0.5, -0.125, 0.0625, -5.0 / 128.0]) {
            assert!((c - e).abs() < 1e-15, "{c} {e}");
        }
        // sin x, cos x at 0
        let (s, c) = tay_sin_cos(&Tay::of_terms(0.0, 1.0));
        for (x, e) in s.c.iter().zip([0.0, 1.0, 0.0, -1.0 / 6.0, 0.0]) {
            assert!((x - e).abs() < 1e-15);
        }
        for (x, e) in c.c.iter().zip([1.0, 0.0, -0.5, 0.0, 1.0 / 24.0]) {
            assert!((x - e).abs() < 1e-15);
        }
    }

    /// The right angle's target, u = pi/4: (sin u - u cos u) / sin^3 u, against the old
    /// cot form (cot(a/2) - (pi - a)/2) / (cot(a/2) cos^2(a/2)) at a = pi/2.
    #[test]
    fn target_is_the_cot_form() {
        for a in [0.3_f64, 1.0, core::f64::consts::FRAC_PI_2, 2.5] {
            let u = 0.5 * (core::f64::consts::PI - a);
            let t = gn_target(&Tay::<f64>::lift(u)).c[0];
            let h = 0.5 * a;
            let cot = det::cos(h) / det::sin(h);
            let e = (cot - 0.5 * (core::f64::consts::PI - a)) / (cot * det::cos(h) * det::cos(h));
            assert!((t - e).abs() < 1e-13 * e.abs(), "{a} {t} {e}");
        }
    }

    /// The closed-form integrand sums to the integral of `a b' - a' b`: w = 0 is the
    /// section with no thumbweight; the derivative series agrees with a difference.
    #[test]
    fn area_sum_and_its_derivative() {
        for n in 2..=4 {
            let i0 = gn_area_sum(n, -0.3_f64);
            let s = gn_area_sum(n, Tay::of_terms(-0.3_f64, 1.0));
            assert!((s.c[0] - i0).abs() < 1e-15);
            let h = 1e-6;
            let fd = (gn_area_sum(n, -0.3 + h) - gn_area_sum(n, -0.3 - h)) / (2.0 * h);
            assert!((s.c[1] - fd).abs() < 1e-7, "{n} {} {fd}", s.c[1]);
            assert!(s.c[1] < 0.0);
            // the interval sum holds the double one
            let iv = gn_area_sum(n, Ivl::from(-0.3));
            assert!(iv.lo <= i0 && i0 <= iv.hi && iv.hi - iv.lo < 1e-9);
        }
    }

    /// [`gn_middle_reach`] is `(1 - w) / (2 - w)`, falls from 1 to 0 over the whole of w < 1, its
    /// series' first coefficient is its slope, `-1 / (2 - w)^2`, and its interval series holds it
    /// and its slope over the interval.
    #[test]
    fn the_middle_s_reach_falls_and_its_series_hold_it() {
        let mut last = 1.0;
        for i in 0..=400 {
            // from -99 to 1 - 1e-6
            let w = 1.0 - 100.0 * f64::from(400 - i) / 400.0 - 1e-6;
            let at = gn_middle_reach::<f64>(w);
            assert!(at > 0.0 && at < last, "w {w}: {at} after {last}");
            assert!((at - (1.0 - w) / (2.0 - w)).abs() < 1e-15, "w {w}: {at}");
            last = at;
        }
        for w in [-20.0, -1.0, 0.0, 0.33, 0.9] {
            let series = gn_middle_reach(Tay::of_terms(w, 1.0));
            let slope = -1.0 / ((2.0 - w) * (2.0 - w));
            assert!((series.at(1) - slope).abs() < 1e-14, "w {w}");
            let over = gn_middle_reach(Tay::of_terms(Ivl::new(w - 1e-3, w + 1e-3), Ivl::from(1.0)));
            for x in [w - 1e-3, w, w + 1e-3] {
                let s = gn_middle_reach(Tay::of_terms(x, 1.0));
                for m in 0..=1 {
                    let (o, v) = (over.at(m), s.at(m));
                    assert!(o.lo <= v && v <= o.hi, "w {x} order {m}: {v} in {o:?}");
                }
            }
            assert!(over.at(1).hi < 0.0, "w {w}: its slope is proved to fall");
        }
    }

    /// The sum shared over threads from the kept node factors ([`gn_area_sum_shared`]) is
    /// the serial sum, bit for bit: as series over points and intervals of w (a cell's sum,
    /// an interval's off the grid), for orders whose nodes are kept and one whose are not;
    /// and each node's term from its factors is the integrand's term.
    #[test]
    fn shared_area_sum_is_the_serial_sum_bit_for_bit() {
        let bits = |v: Ivl| (v.lo.to_bits(), v.hi.to_bits());
        for n in [2, 3, 4, KEPT_ORDERS] {
            for (lo, hi) in [(-0.3, -0.3), (-0.31, -0.29), (-1.0, 0.5), (0.6, 0.7)] {
                let series = Tay::of_terms(Ivl::new(lo, hi), Ivl::from(1.0));
                let serial = gn_area_sum(n, series);
                let shared = gn_area_sum_shared(n, series);
                for (a, b) in serial.c.iter().zip(&shared.c) {
                    assert_eq!(bits(*a), bits(*b), "{n} [{lo}, {hi}]");
                }
            }
        }
        let w = Tay::of_terms(Ivl::new(-0.31, -0.29), Ivl::from(1.0));
        for i in [0, 1, 2, AREA_N / 2 + 1, AREA_N - 1, AREA_N] {
            let a = area_term(3, i, w);
            let b = area_term_at(3, &AreaNode::new(3, i), w);
            for (x, y) in a.c.iter().zip(&b.c) {
                assert_eq!(bits(*x), bits(*y), "node {i}");
            }
        }
    }

    #[test]
    fn cells_hold_the_series_over_their_cells() {
        let k = Kernel::default();
        let mut cells = GnAreaCells::default();
        cells.init(2, -1.0, 0.5, 8);
        let w = Ivl::new(-0.3, -0.2);
        let r = cells.over(&k, w);
        let at = gn_area_sum(2, Tay::of_terms(-0.25_f64, 1.0));
        for (ri, ai) in r.c.iter().zip(&at.c) {
            assert!(ri.lo <= *ai && *ai <= ri.hi);
        }
        assert!(cells.kept().0 >= 1);
        // off the grid: taken on its own
        let off = cells.over(&k, Ivl::new(0.6, 0.7));
        assert!(off.c[0].lo <= gn_area_sum(2, 0.65) && gn_area_sum(2, 0.65) <= off.c[0].hi);
    }

    /// Copies of the cells share what any of them computed (the section build's spans
    /// certified beside each other): a sum one copy computed is the other's, bit for bit,
    /// and not computed again. Cells set up apart on the same grid take in each other's
    /// ([`GnAreaCells::absorb`]); another grid's are left out; `init` starts a store of its
    /// own, and the copies taken before keep theirs.
    #[test]
    fn copies_of_the_cells_share_what_either_computed() {
        let k = Kernel::default();
        let bits = |t: &Tay<Ivl>| t.c.map(|c| (c.lo.to_bits(), c.hi.to_bits()));
        let mut a = GnAreaCells::default();
        a.init(3, -1.0, 0.5, 8);
        let mut b = a.clone();
        let off = a.over(&k, Ivl::new(0.6, 0.7));
        let at = b.at(&k, -0.4);
        let cell = b.over(&k, Ivl::new(0.15, 0.3));
        assert_eq!(k.blend_counts.get().area_sums, 2);
        assert_eq!(bits(&b.over(&k, Ivl::new(0.6, 0.7))), bits(&off));
        assert_eq!(a.at(&k, -0.4).lo.to_bits(), at.lo.to_bits());
        assert_eq!(bits(&a.over(&k, Ivl::new(0.15, 0.3))), bits(&cell));
        assert_eq!(k.blend_counts.get().area_sums, 2);
        assert_eq!(a, b);
        assert_eq!(a.kept(), (1, 1, 1));
        // set up apart on the same grid: taken in, the same sums, not computed again
        let mut c = GnAreaCells::default();
        c.init(3, -1.0, 0.5, 8);
        let at_c = c.at(&k, -0.6);
        let off_c = c.over(&k, Ivl::new(0.75, 0.8));
        a.absorb(&c);
        let counted = k.blend_counts.get().area_sums;
        assert_eq!(a.at(&k, -0.6).hi.to_bits(), at_c.hi.to_bits());
        assert_eq!(bits(&b.over(&k, Ivl::new(0.75, 0.8))), bits(&off_c));
        assert_eq!(k.blend_counts.get().area_sums, counted);
        assert_eq!(b.kept(), (1, 2, 2));
        // another grid's are left out
        let mut other = GnAreaCells::default();
        other.init(3, -1.0, 0.25, 8);
        let _ = other.at(&k, -0.7);
        a.absorb(&other);
        assert_eq!(a.kept(), (1, 2, 2));
        // a store of its own after init; the copy keeps the one it shared
        a.init(3, -1.0, 0.5, 8);
        assert_eq!(a.kept(), (0, 0, 0));
        assert_eq!(b.kept(), (1, 2, 2));
        assert_ne!(a, b);
    }

    /// f9b133a (smlib#109): an interval off the grid and a point of w are each summed once,
    /// and a kept sum is the one a fresh sum gives, bit for bit; `Init` forgets them. Since
    /// #13383 an interval is kept by its ends widened to a grid matched to its width
    /// ([`snap_out`]): the fresh sum is the widened interval's.
    #[test]
    fn sums_off_the_cells_are_kept_by_their_bits() {
        let k = Kernel::default();
        let mut cells = GnAreaCells::default();
        cells.init(3, -1.0, 0.5, 8);
        let off = Ivl::new(0.6, 0.7);
        // width 0.1: a step of 2^-6, so [38, 45] steps
        let wide = snap_out(off);
        assert_eq!((wide.lo, wide.hi), (38.0 / 64.0, 45.0 / 64.0));
        let fresh_off = gn_area_sum(3, Tay::of_terms(wide, Ivl::from(1.0)));
        let fresh_at = gn_area_sum::<Ivl>(3, Ivl::from(-0.25));
        for _ in 0..3 {
            assert_eq!(cells.over(&k, off), fresh_off);
            assert_eq!(cells.at(&k, -0.25), fresh_at);
        }
        assert_eq!(k.blend_counts.get().area_sums, 2);
        // inside the grid: the cells', not counted
        let _ = cells.over(&k, Ivl::new(-0.3, -0.2));
        assert_eq!(k.blend_counts.get().area_sums, 2);
        // another point is another sum; the next ulp of the same interval's end widens to
        // the same interval and shares its sum, one past the grid's next step does not
        let _ = cells.at(&k, -0.24);
        let _ = cells.over(&k, Ivl::new(0.6, f64::from_bits(0.7_f64.to_bits() + 1)));
        assert_eq!(k.blend_counts.get().area_sums, 3);
        let _ = cells.over(&k, Ivl::new(0.6, 0.71));
        assert_eq!(k.blend_counts.get().area_sums, 4);
        cells.init(3, -1.0, 0.5, 8);
        assert_eq!((cells.kept().1, cells.kept().2), (0, 0));
        let _ = cells.at(&k, -0.25);
        assert_eq!(k.blend_counts.get().area_sums, 5);
    }

    /// #13383: the widened interval holds the interval, grows by at most half its width,
    /// and keeps a point or an interval with an infinite end as they are; nearby
    /// intervals of about the same width widen to the same one.
    #[test]
    fn snap_out_holds_the_interval_and_shares_nearby_ones() {
        let cases = [
            (0.6, 0.7),
            (-0.5252124045875581, -0.5252124045875555),
            (-1.0e-300, 1.0e-300),
            (1.0e10, 1.0e10 + 3.0),
            (-0.3, -0.2999999),
        ];
        for (lo, hi) in cases {
            let s = snap_out(Ivl::new(lo, hi));
            assert!(
                s.lo <= lo && s.hi >= hi,
                "[{lo}, {hi}] -> [{}, {}]",
                s.lo,
                s.hi
            );
            assert!(
                (s.hi - s.lo) <= 1.5 * (hi - lo),
                "[{lo}, {hi}] grew past half"
            );
        }
        for (lo, hi) in [(0.5, 0.5), (0.0, f64::INFINITY), (f64::NEG_INFINITY, 0.0)] {
            let s = snap_out(Ivl::new(lo, hi));
            assert_eq!(
                (s.lo.to_bits(), s.hi.to_bits()),
                (lo.to_bits(), hi.to_bits())
            );
        }
        // a few ulps apart, the same width's grid: one interval
        let a = snap_out(Ivl::new(0.25 + 1.0e-9, 0.25 + 9.0e-9));
        let b = snap_out(Ivl::new(0.25 + 1.0e-9 + 2.0e-16, 0.25 + 9.0e-9 - 3.0e-16));
        assert_eq!(
            (a.lo.to_bits(), a.hi.to_bits()),
            (b.lo.to_bits(), b.hi.to_bits())
        );
    }

    /// #13383: the cases [`snap_out`]'s proof turns on. Kept as they are: a NaN end, a
    /// width that overflows (`d = inf`), a subnormal width. On its grid already: the same
    /// interval. The worst growth: a width just over four steps whose low end is just under
    /// a grid line and high end just over one, six steps wide after (`1.5 d` less a hair).
    /// Nested: an interval inside another widens inside the other's widened interval.
    #[test]
    fn snap_out_keeps_what_it_cannot_widen_and_nests() {
        let same = |lo: f64, hi: f64| {
            let s = snap_out(Ivl::new(lo, hi));
            assert_eq!(
                (s.lo.to_bits(), s.hi.to_bits()),
                (lo.to_bits(), hi.to_bits()),
                "[{lo}, {hi}] -> [{}, {}]",
                s.lo,
                s.hi
            );
        };
        same(f64::NAN, 0.5);
        same(0.5, f64::NAN);
        same(-1.0e308, 1.0e308);
        same(0.0, 4.0 * f64::from_bits(1));
        same(0.5, 0.75);
        // step 2^-5: lo 2^-5 - 2^-20 floors to 0, hi 5 * 2^-5 + 2^-20 ceils to 6 * 2^-5
        let nudge = 9.5367431640625e-7; // 2^-20
        let lo = 0.03125 - nudge;
        let hi = 0.15625 + nudge;
        let s = snap_out(Ivl::new(lo, hi));
        assert_eq!((s.lo, s.hi), (0.0, 0.1875));
        let grown = (s.hi - s.lo) / (hi - lo);
        assert!(grown > 1.4999 && grown < 1.5, "{grown}");
        let nested = [
            ((0.6, 0.7), (0.61, 0.69)),
            ((0.6, 0.7), (0.6, 0.6000001)),
            ((-0.53, -0.52), (-0.5252124045875581, -0.5252124045875555)),
            (
                (0.25 + 1.0e-9, 0.25 + 9.0e-9),
                (0.25 + 2.0e-9, 0.25 + 3.0e-9),
            ),
        ];
        for ((olo, ohi), (ilo, ihi)) in nested {
            let (o, i) = (snap_out(Ivl::new(olo, ohi)), snap_out(Ivl::new(ilo, ihi)));
            assert!(
                o.lo <= i.lo && i.hi <= o.hi,
                "[{ilo}, {ihi}] -> [{}, {}] not in [{}, {}]",
                i.lo,
                i.hi,
                o.lo,
                o.hi
            );
        }
    }

    /// #13383: off the cells' grid, an interval whose widened interval would reach w = 1
    /// (where I's integrand divides by 0) is summed as it is: `[0.82, 0.98]`, width 0.16,
    /// step 2^-5, would widen to `[0.8125, 1]`. The series is finite, and the interval it
    /// holds is the one asked. One whose widened interval stays under 1 is widened.
    #[test]
    fn sums_off_the_cells_stay_below_one() {
        let k = Kernel::default();
        let mut cells = GnAreaCells::default();
        cells.init(2, -0.6, -0.5, 8);
        let w = Ivl::new(0.82, 0.98);
        assert_eq!(snap_out(w).hi, 1.0);
        let (series, held) = cells.over_held(&k, w);
        assert_eq!((held.lo, held.hi), (0.82, 0.98));
        assert!(
            series
                .c
                .iter()
                .all(|c| c.lo.is_finite() && c.hi.is_finite()),
            "{series:?}"
        );
        let (_, held) = cells.over_held(&k, Ivl::new(0.6, 0.7));
        assert_eq!((held.lo, held.hi), (38.0 / 64.0, 45.0 / 64.0));
        // on the grid: the interval asked
        let on = Ivl::new(-0.58, -0.52);
        let (_, held) = cells.over_held(&k, on);
        assert_eq!((held.lo, held.hi), (on.lo, on.hi));
    }
}
