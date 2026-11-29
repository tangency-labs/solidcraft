//! Rounded interval arithmetic for the G^n section's certificate: every result widened
//! outward past its rounding error, so it holds the exact result of the operation on any
//! numbers in the operands. An empty or undefined result (a division by an interval holding
//! 0, a NaN) is the whole line, which no test passes.
//!
//! Fork: `sm_Ivl` and its helpers in `source/SMLib/src/SmFilletSection.cpp`
//! (tangency-labs/smlib@11ea2d9); see [`super`] for the table.
//!
//! Deviations: the widening and the products whose result is subnormal are computed in
//! integers where the floating operation would be subnormal, bit for bit the same values
//! (an Intel core's microcode assist on every subnormal result made them 17 to 25 times
//! slower; [`round_up`], `product`).

use core::ops::{Add, Div, Mul, Sub};

use crate::geom::certified::next_up;

/// `std::min(a, b)`: `(b < a) ? b : a` (a NaN `a` is kept).
#[inline]
pub(crate) fn cmin(a: f64, b: f64) -> f64 {
    if b < a {
        b
    } else {
        a
    }
}

/// `std::max(a, b)`: `(a < b) ? b : a` (a NaN `a` is kept).
#[inline]
pub(crate) fn cmax(a: f64, b: f64) -> f64 {
    if a < b {
        b
    } else {
        a
    }
}

/// `sm_Dn`: moved down by twice the rounding error of an operation that gave `x`
/// (`|x| 2^-53`, or `2^-1075` below the normal range).
#[inline]
#[must_use]
pub fn round_down(x: f64) -> f64 {
    x - widening(x)
}

/// `sm_Up`: moved up by twice the rounding error of an operation that gave `x`.
#[inline]
#[must_use]
pub fn round_up(x: f64) -> f64 {
    x + widening(x)
}

/// The relative part of [`widening`].
const WIDEN_REL: f64 = 2.3e-16;
/// The absolute part of [`widening`].
const WIDEN_ABS: f64 = 1.0e-300;
/// Below this, `|x| WIDEN_REL` is under the normal range (`9e-293 * 2.3e-16 = 2.07e-308`,
/// less than `f64::MIN_POSITIVE`, 2.2250738585072014e-308).
const WIDEN_TINY: f64 = 9.0e-293;

/// `|x| * 2.3e-16 + 1.0e-300`, bit for bit, the amount [`round_down`] and [`round_up`]
/// move `x` by (not the fork's, which writes the expression; the value is the same).
///
/// For `0 < |x| <` [`WIDEN_TINY`] (every end of an interval that holds 0 is about 1e-300
/// from it) the product `|x| * 2.3e-16` is subnormal, and an Intel core takes a microcode
/// assist for every subnormal result: 28 ns against 1.6 ns for a normal one, which was
/// most of a G^n certificate's time. There it is computed in integers as the floating
/// operations round it: the product rounded once to the subnormal grid (`2^-1074`, ties
/// to even), then the sum with 1e-300 rounded to 1e-300's grid (ties to an even
/// significand). Every other `x` (0, a normal product, infinities, NaN) takes the
/// expression itself.
#[inline]
fn widening(x: f64) -> f64 {
    let a = x.abs();
    if a > 0.0 && a < WIDEN_TINY {
        if let Some(w) = widening_tiny(a) {
            return w;
        }
    }
    a * WIDEN_REL + WIDEN_ABS
}

/// The integer significand and the exponent of a positive finite `x`:
/// `x = m 2^(e - 1075)` (a subnormal `x` has no hidden bit and `e = 1`).
fn significand_exponent(x: f64) -> (u64, u64) {
    let bits = x.to_bits();
    let e = (bits >> 52) & 0x7ff;
    let f = bits & ((1 << 52) - 1);
    if e == 0 {
        (f, 1)
    } else {
        (f | (1 << 52), e)
    }
}

/// `a * b`, bit for bit (not the fork's, which writes the product). Where the product is
/// subnormal, an Intel core takes a microcode assist (41 ns against 2 ns; a G^n
/// certificate meets one wherever an end about 1e-300 from 0 meets a number under about
/// 2e-8): there it is the product of the significands in integers, rounded once to the
/// subnormal grid `2^-1074` (ties to even). Every other product is the floating one.
#[inline]
fn product(a: f64, b: f64) -> f64 {
    let (ba, bb) = (a.to_bits(), b.to_bits());
    let (ea, eb) = ((ba >> 52) & 0x7ff, (bb >> 52) & 0x7ff);
    // |a b| < 2^(ea + eb - 2044): under 2^-1075 (rounds to 0, no assist) for ea + eb <= 969;
    // at least 2^-1022 (normal) for ea + eb >= 1024; subnormal inputs (e = 0) and
    // infinities or NaNs (e = 0x7ff) take the floating product
    if ea == 0 || eb == 0 || ea == 0x7ff || eb == 0x7ff || ea + eb <= 969 || ea + eb >= 1024 {
        return a * b;
    }
    product_subnormal(a, b).unwrap_or(a * b)
}

/// [`product`] in integers, for normal `a`, `b` with `969 < ea + eb < 1024`; `None` where
/// the product is not under the normal range after all.
fn product_subnormal(a: f64, b: f64) -> Option<f64> {
    let (ma, ea) = significand_exponent(a.abs());
    let (mb, eb) = significand_exponent(b.abs());
    // |a b| = ma mb 2^(ea + eb - 2150): in units of 2^-1074, ma mb 2^(ea + eb - 1076)
    let sh = 1076_u64.checked_sub(ea + eb)?;
    if !(1..128).contains(&sh) {
        return None;
    }
    let p = u128::from(ma) * u128::from(mb);
    if (p >> sh) >= 1 << 52 {
        return None; // normal
    }
    let n = u64::try_from(shift_rounded(p, sh, |q| q & 1 == 1)).ok()?;
    let sign = (a.to_bits() ^ b.to_bits()) & (1 << 63);
    Some(f64::from_bits(sign | n))
}

/// `q >> sh` rounded to nearest, a tie to the side `odd` does not call odd.
fn shift_rounded(q: u128, sh: u64, odd: impl Fn(u128) -> bool) -> u128 {
    let lo = q >> sh;
    let rest = q & ((1 << sh) - 1);
    let half = 1 << (sh - 1);
    if rest > half || (rest == half && odd(lo)) {
        lo + 1
    } else {
        lo
    }
}

/// [`widening`] for a positive finite `a` under [`WIDEN_TINY`], in integers; `None` where the
/// exponents leave the cases worked out (never for these constants).
fn widening_tiny(a: f64) -> Option<f64> {
    let (ma, ea) = significand_exponent(a);
    let (mc, ec) = significand_exponent(WIDEN_REL);
    let (mf, ef) = significand_exponent(WIDEN_ABS);
    // a * WIDEN_REL = ma mc 2^(ea + ec - 2150), in units of the subnormal grid 2^-1074:
    // ma mc 2^(ea + ec - 1076), rounded once (ties to even)
    let sh = 1076_u64.checked_sub(ea + ec)?;
    if !(1..128).contains(&sh) {
        return None;
    }
    let n = shift_rounded(u128::from(ma) * u128::from(mc), sh, |q| q & 1 == 1);
    // t = n 2^-1074; WIDEN_ABS = mf 2^(ef - 1075), its grid 2^(ef - 1075): t is n 2^(1 - ef)
    // of those, and the sum mf + that is rounded to an integer (ties to an even
    // significand), staying in WIDEN_ABS's binade
    let sh2 = ef.checked_sub(1)?;
    if !(1..64).contains(&sh2) {
        return None;
    }
    let mf = u128::from(mf);
    if (n >> sh2) + mf >= 1 << 53 {
        return None;
    }
    let k = shift_rounded(n, sh2, |q| (mf + q) & 1 == 1);
    let k = u64::try_from(k).ok()?;
    Some(f64::from_bits(WIDEN_ABS.to_bits() + k))
}

/// `sm_Ivl`: the closed interval `[lo, hi]`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Ivl {
    /// The lower end.
    pub lo: f64,
    /// The upper end.
    pub hi: f64,
}

impl From<f64> for Ivl {
    /// `sm_Ivl(double d)`: the point interval `[d, d]`.
    fn from(d: f64) -> Self {
        Self { lo: d, hi: d }
    }
}

/// Absolute rounding error of each linear B-spline basis quotient on one span.
/// `basis_eval_into` computes L=t-k0, R=k1-t, D=L+R, then L/D and R/D.
/// For t in [k0,k1], nonnegative operands give
/// `E_D <= gamma_2*width+4*eta` and `E_numerator <= UNIT*width+eta`,
/// where eta is the smallest subnormal (including propagated underflow).
/// The quotient perturbation and its final rounding give the returned bound.
/// A denominator not proved finite, normal and positive returns the whole line.
pub(crate) fn linear_basis_quotient_rounding(width: Ivl) -> Ivl {
    use crate::nurbs::math::{gamma, UNIT};

    if width.lo <= 0.0 || !width.lo.is_finite() || !width.hi.is_finite() {
        return Ivl::whole();
    }
    let tiny = Ivl::from(f64::from_bits(1));
    let unit = Ivl::from(UNIT);
    // For n=2 the shared gamma's numerator and denominator are exact; enclose
    // its single rounded division before using it in interval arithmetic.
    let g = gamma(2);
    let edelta = Ivl::checked(g, g) * width + Ivl::from(4.0) * tiny;
    let numerator = unit * width + tiny;
    let delta = width - edelta;
    if delta.lo < f64::MIN_POSITIVE || !(width + edelta).hi.is_finite() {
        return Ivl::whole();
    }
    (numerator + edelta) / delta + unit * (width + numerator) / delta + tiny
}

/// The reciprocals [`Ivl`] division multiplies by for the Taylor steps of
/// [`sin_cos_local`], `k = 2n (2n + 1)` for the sine and `(2n - 1) 2n` for the cosine,
/// `n = 1..=20`: each `Ivl::checked(1 / k, 1 / k)`, the very interval `x / [k, k]` forms
/// (a point divisor excludes 0), kept once rather than formed at every step. A pure
/// function of constants, so the kept values are the ones formed afresh.
fn taylor_steps() -> &'static [[Ivl; 20]; 2] {
    static STEPS: std::sync::OnceLock<[[Ivl; 20]; 2]> = std::sync::OnceLock::new();
    STEPS.get_or_init(|| {
        let step = |k: u32| {
            let k = f64::from(k);
            Ivl::checked(1.0 / k, 1.0 / k)
        };
        // index i is the step n = i + 1
        let n = |i: usize| u32::try_from(i + 1).unwrap_or(u32::MAX);
        [
            std::array::from_fn(|i| step(2 * n(i) * (2 * n(i) + 1))),
            std::array::from_fn(|i| step((2 * n(i) - 1) * 2 * n(i))),
        ]
    })
}

/// Rigorous sine/cosine intervals from Taylor's alternating remainder on |x|<=1.5.
/// Twenty terms are evaluated with outward arithmetic and widened by the next
/// term. This primitive makes no assumption about a platform libm error bound.
fn sin_cos_local(x: Ivl) -> (Ivl, Ivl) {
    if !x.lo.is_finite() || !x.hi.is_finite() || x.lo > x.hi || x.mag() > 1.5 {
        return (Ivl::whole(), Ivl::whole());
    }
    let square = x * x;
    let mut sine = x;
    let mut cosine = Ivl::from(1.0);
    let mut st = x;
    let mut ct = Ivl::from(1.0);
    let [sine_steps, cosine_steps] = taylor_steps();
    for (n, (s_step, c_step)) in (1..=20_u32).zip(sine_steps.iter().zip(cosine_steps)) {
        // `st * square / k` is `st * square * [1/k]`, its divisor's reciprocal kept
        st = st * square * *s_step;
        ct = ct * square * *c_step;
        if n % 2 == 0 {
            sine = sine + st;
            cosine = cosine + ct;
        } else {
            sine = sine - st;
            cosine = cosine - ct;
        }
    }
    let sr = (st * square / Ivl::from(42.0 * 43.0)).mag();
    let cr = (ct * square / Ivl::from(41.0 * 42.0)).mag();
    (sine + Ivl::new(-sr, sr), cosine + Ivl::new(-cr, cr))
}

/// Sine/cosine with interval-enclosed quadrant reduction. The selected quadrant
/// is an exactly representable integer; the remainder must fit the local Taylor
/// interval. Unproved argument reduction returns the whole line in both outputs.
pub(crate) fn sin_cos_certified(angle: Ivl) -> (Ivl, Ivl) {
    let quadrant = (angle.mid() / std::f64::consts::FRAC_PI_2).round();
    // Binary64 represents every integer through 2^52 exactly. This also keeps
    // the conversion to i64 and subsequent modulo operation in their ranges.
    if !quadrant.is_finite() || quadrant.abs() > 4_503_599_627_370_496.0 {
        return (Ivl::whole(), Ivl::whole());
    }
    let tau = std::f64::consts::TAU;
    let reduced = angle - Ivl::from(quadrant) * (Ivl::checked(tau, tau) / Ivl::from(4.0));
    let (s, c) = sin_cos_local(reduced);
    let negative = |x: Ivl| Ivl::from(0.0) - x;
    // `& 3` is the Euclidean remainder by 4 in two's complement.
    match (quadrant as i64) & 3 {
        0 => (s, c),
        1 => (c, negative(s)),
        2 => (negative(s), negative(c)),
        _ => (negative(c), s),
    }
}

/// The term [`sin_cos_point_certified`] stops at: a tail under it moves neither
/// enclosure by more than `2^-70` (about `1e-21`).
const POINT_SERIES_REST: f64 = 8.470_329_472_543_003e-22;

/// [`sin_cos_local`] stopped at the first step whose terms are both under
/// [`POINT_SERIES_REST`]: those terms are left out and widen the sums instead, as the
/// twenty-first terms do there.
///
/// Soundness: on `|x| <= 1.5` the terms of both series fall from the first
/// (`x^2 / (2n (2n + 1)) <= 2.25 / 6 < 1`), so each alternating tail is bounded by its
/// first term left out, whichever step the sum stops at; [`sin_cos_local`] takes the
/// same bound after twenty steps.
fn sin_cos_local_stopped(x: Ivl) -> (Ivl, Ivl) {
    if !x.lo.is_finite() || !x.hi.is_finite() || x.lo > x.hi || x.mag() > 1.5 {
        return (Ivl::whole(), Ivl::whole());
    }
    let square = x * x;
    let mut sine = x;
    let mut cosine = Ivl::from(1.0);
    let mut st = x;
    let mut ct = Ivl::from(1.0);
    let [sine_steps, cosine_steps] = taylor_steps();
    for (n, (s_step, c_step)) in (1..=20_u32).zip(sine_steps.iter().zip(cosine_steps)) {
        st = st * square * *s_step;
        ct = ct * square * *c_step;
        if st.mag() <= POINT_SERIES_REST && ct.mag() <= POINT_SERIES_REST {
            let (sr, cr) = (st.mag(), ct.mag());
            return (sine + Ivl::new(-sr, sr), cosine + Ivl::new(-cr, cr));
        }
        if n % 2 == 0 {
            sine = sine + st;
            cosine = cosine + ct;
        } else {
            sine = sine - st;
            cosine = cosine - ct;
        }
    }
    let sr = (st * square / Ivl::from(42.0 * 43.0)).mag();
    let cr = (ct * square / Ivl::from(41.0 * 42.0)).mag();
    (sine + Ivl::new(-sr, sr), cosine + Ivl::new(-cr, cr))
}

/// The sine and cosine of the double `angle`, enclosed with the quadrant reduction of
/// [`sin_cos_certified`] and the series stopped once its tail is negligible
/// ([`sin_cos_local_stopped`]): as sound, at most about `1e-21` wider, about half the
/// steps for a reduced angle under `pi / 4`.
pub(crate) fn sin_cos_point_certified(angle: f64) -> (Ivl, Ivl) {
    let angle = Ivl::from(angle);
    let quadrant = (angle.mid() / std::f64::consts::FRAC_PI_2).round();
    if !quadrant.is_finite() || quadrant.abs() > 4_503_599_627_370_496.0 {
        return (Ivl::whole(), Ivl::whole());
    }
    let tau = std::f64::consts::TAU;
    let reduced = angle - Ivl::from(quadrant) * (Ivl::checked(tau, tau) / Ivl::from(4.0));
    let (s, c) = sin_cos_local_stopped(reduced);
    let negative = |x: Ivl| Ivl::from(0.0) - x;
    match (quadrant as i64) & 3 {
        0 => (s, c),
        1 => (c, negative(s)),
        2 => (negative(s), negative(c)),
        _ => (negative(c), s),
    }
}

/// Tangent on an interval inside [-1.5,1.5]. Monotonic endpoint evaluation uses
/// the same Taylor primitive as sine/cosine and proves the denominator positive.
/// An unproved finite tangent returns the whole line.
pub(crate) fn tan_certified(x: Ivl) -> Ivl {
    let endpoint = |x: f64| {
        let (s, c) = sin_cos_local(Ivl::from(x));
        if c.lo <= 0.0 {
            Ivl::whole()
        } else {
            s / c
        }
    };
    if x.lo > x.hi {
        return Ivl::whole();
    }
    Ivl::new(endpoint(x.lo).lo, endpoint(x.hi).hi)
}

impl Ivl {
    /// `sm_Ivl(double a, double b)`.
    #[must_use]
    pub const fn new(lo: f64, hi: f64) -> Self {
        Self { lo, hi }
    }

    /// `sm_Whole`: the whole line.
    #[must_use]
    pub const fn whole() -> Self {
        Self::new(f64::NEG_INFINITY, f64::INFINITY)
    }

    /// `sm_Checked`: `[a, b]` rounded outward, or the whole line if either is NaN.
    #[inline]
    #[must_use]
    pub fn checked(a: f64, b: f64) -> Self {
        if a.is_nan() || b.is_nan() {
            Self::whole()
        } else {
            Self::new(round_down(a), round_up(b))
        }
    }

    /// `sm_Positive(const sm_Ivl &)`: every number in it is positive.
    #[must_use]
    pub fn is_positive(self) -> bool {
        self.lo > 0.0
    }

    /// `sm_Sqrt(const sm_Ivl &)`: the square roots of its non-negative part (the whole line
    /// if it has none).
    #[must_use]
    pub fn sqrt(self) -> Self {
        // !(x.hi >= 0.0): a NaN end fails it too
        let has_non_negative = self.hi >= 0.0;
        if !has_non_negative {
            return Self::whole();
        }
        Self::checked(
            crate::geom::vector3d::sqrt(cmax(self.lo, 0.0)),
            crate::geom::vector3d::sqrt(self.hi),
        )
    }

    /// `sm_Mag`: the largest magnitude in it.
    #[must_use]
    pub fn mag(self) -> f64 {
        cmax(self.lo.abs(), self.hi.abs())
    }

    /// `sm_Mig`: the least magnitude in it, 0 where it holds 0.
    #[must_use]
    pub fn mig(self) -> f64 {
        if self.lo > 0.0 {
            self.lo
        } else if self.hi < 0.0 {
            -self.hi
        } else {
            0.0
        }
    }

    /// `sm_Mid`: its middle.
    #[must_use]
    pub fn mid(self) -> f64 {
        0.5 * (self.lo + self.hi)
    }

    /// `sm_Hull`: the smallest interval holding both.
    #[must_use]
    pub fn hull(self, b: Self) -> Self {
        Self::new(cmin(self.lo, b.lo), cmax(self.hi, b.hi))
    }

    /// Both ends are finite and in order.
    #[must_use]
    pub fn is_finite(self) -> bool {
        self.lo.is_finite() && self.hi.is_finite() && self.lo <= self.hi
    }

    /// `[lo, hi]` moved outward by one ulp at each end, or the whole line unless both
    /// ends are finite and in order.
    ///
    /// Soundness: one ulp outward covers round-to-nearest for + - * /. A correctly
    /// rounded operation returns the double nearest its exact result, so the exact
    /// result lies between that double's neighbours (an overflow past the largest
    /// double moves the end to infinity, and the result is the whole line).
    ///
    /// This is the tighter sibling of [`Ivl::checked`], whose relative `2.3e-16 |x|`
    /// step can reach two ulps and widens exact zeros by `1e-300`. Proofs that must
    /// close at an exactly attained bound use the `*_ulp` operations built on it.
    #[must_use]
    pub fn outward_ulp(lo: f64, hi: f64) -> Self {
        if lo.is_finite() && hi.is_finite() && lo <= hi {
            Self::new(-next_up(-lo), next_up(hi))
        } else {
            Self::whole()
        }
    }

    /// `self + b` rounded one ulp outward ([`Ivl::outward_ulp`]). Adding an exact 0 is
    /// exact in IEEE arithmetic and is returned unwidened. Not finite: the whole line.
    #[must_use]
    pub fn add_ulp(self, b: Self) -> Self {
        if !self.is_finite() || !b.is_finite() {
            Self::whole()
        } else if self == Self::from(0.0) {
            b
        } else if b == Self::from(0.0) {
            self
        } else {
            Self::outward_ulp(self.lo + b.lo, self.hi + b.hi)
        }
    }

    /// `self - b` rounded one ulp outward. Subtracting an exact 0 is exact, and a point
    /// interval `[x, x]` holds only the double `x`, so `[x, x] - [x, x]` is exactly 0
    /// (IEEE `x - x == 0` for finite `x`). Not finite: the whole line.
    #[must_use]
    pub fn sub_ulp(self, b: Self) -> Self {
        if !self.is_finite() || !b.is_finite() {
            Self::whole()
        } else if self.lo == self.hi && self == b {
            Self::from(0.0)
        } else if b == Self::from(0.0) {
            self
        } else {
            Self::outward_ulp(self.lo - b.hi, self.hi - b.lo)
        }
    }

    /// `self * b` rounded one ulp outward. A product with an exact 0 or 1 is exact and
    /// is returned unwidened. Not finite: the whole line.
    #[must_use]
    pub fn mul_ulp(self, b: Self) -> Self {
        if !self.is_finite() || !b.is_finite() {
            return Self::whole();
        }
        if self == Self::from(0.0) || b == Self::from(0.0) {
            return Self::from(0.0);
        }
        if self == Self::from(1.0) {
            return b;
        }
        if b == Self::from(1.0) {
            return self;
        }
        // Finite operands: a product overflows to infinity but is never NaN.
        let products = [
            self.lo * b.lo,
            self.lo * b.hi,
            self.hi * b.lo,
            self.hi * b.hi,
        ];
        Self::outward_ulp(
            products.into_iter().fold(f64::INFINITY, f64::min),
            products.into_iter().fold(f64::NEG_INFINITY, f64::max),
        )
    }

    /// `self / b` rounded one ulp outward, for a divisor that excludes 0 (otherwise the
    /// whole line). Dividing by an exact 1, dividing an exact 0, and `[x, x] / [x, x]`
    /// are exact and are returned unwidened. Not finite: the whole line.
    #[must_use]
    pub fn div_ulp(self, b: Self) -> Self {
        let excludes_zero = b.lo > 0.0 || b.hi < 0.0;
        if !self.is_finite() || !b.is_finite() || !excludes_zero {
            return Self::whole();
        }
        if self == Self::from(0.0) || b == Self::from(1.0) {
            return self;
        }
        if self.lo == self.hi && self == b {
            return Self::from(1.0);
        }
        let quotients = [
            self.lo / b.lo,
            self.lo / b.hi,
            self.hi / b.lo,
            self.hi / b.hi,
        ];
        Self::outward_ulp(
            quotients.into_iter().fold(f64::INFINITY, f64::min),
            quotients.into_iter().fold(f64::NEG_INFINITY, f64::max),
        )
    }
}

impl Add for Ivl {
    type Output = Self;
    #[inline]
    fn add(self, b: Self) -> Self {
        Self::checked(self.lo + b.lo, self.hi + b.hi)
    }
}

impl Sub for Ivl {
    type Output = Self;
    #[inline]
    fn sub(self, b: Self) -> Self {
        Self::checked(self.lo - b.hi, self.hi - b.lo)
    }
}

/// The least and the greatest of the four end products of finite, ordered `a` and `b`,
/// from the two products their signs single out (`None` where both hold 0 inside, which
/// needs all four).
///
/// Soundness: rounding to nearest is monotone and odd, so for a fixed `x >= 0` the
/// rounded `x * y` does not fall as `y` rises, and for `x <= 0` it does not rise; with
/// `lo <= hi` at each operand that orders the four rounded products in every sign case
/// below, so the two named are the least and the greatest of them as values (finite
/// operands overflow to infinities, never to NaN). Two of the four can be equal only
/// as values, and the one double with two encodings is zero, whose ends `Ivl::checked`
/// widens to the same bits whatever its sign, so the interval is the four-product one
/// bit for bit.
#[inline]
fn sign_case_ends(a: Ivl, b: Ivl) -> Option<(f64, f64)> {
    let (a0, a1, b0, b1) = (a.lo, a.hi, b.lo, b.hi);
    if a0 == a1 && b0 == b1 {
        let p = product(a0, b0);
        return Some((p, p));
    }
    Some(if a0 >= 0.0 {
        if b0 >= 0.0 {
            (product(a0, b0), product(a1, b1))
        } else if b1 <= 0.0 {
            (product(a1, b0), product(a0, b1))
        } else {
            (product(a1, b0), product(a1, b1))
        }
    } else if a1 <= 0.0 {
        if b0 >= 0.0 {
            (product(a0, b1), product(a1, b0))
        } else if b1 <= 0.0 {
            (product(a1, b1), product(a0, b0))
        } else {
            (product(a0, b1), product(a0, b0))
        }
    } else if b0 >= 0.0 {
        (product(a0, b1), product(a1, b1))
    } else if b1 <= 0.0 {
        (product(a1, b0), product(a0, b0))
    } else {
        return None;
    })
}

impl Mul for Ivl {
    type Output = Self;
    #[inline]
    fn mul(self, b: Self) -> Self {
        // finite ordered operands: the two products the signs name ([`sign_case_ends`])
        if self.lo.is_finite()
            && self.hi.is_finite()
            && b.lo.is_finite()
            && b.hi.is_finite()
            && self.lo <= self.hi
            && b.lo <= b.hi
        {
            if let Some((lo, hi)) = sign_case_ends(self, b) {
                return Self::checked(lo, hi);
            }
        }
        let p0 = product(self.lo, b.lo);
        let rest = [
            product(self.lo, b.hi),
            product(self.hi, b.lo),
            product(self.hi, b.hi),
        ];
        let mut lo = p0;
        let mut hi = p0;
        for pi in rest {
            if pi.is_nan() {
                return Self::whole();
            }
            lo = cmin(lo, pi);
            hi = cmax(hi, pi);
        }
        Self::checked(lo, hi)
    }
}

impl Div for Ivl {
    type Output = Self;
    #[inline]
    fn div(self, b: Self) -> Self {
        let excludes_zero = b.lo > 0.0 || b.hi < 0.0;
        if !excludes_zero {
            return Self::whole();
        }
        self * Self::checked(1.0 / b.hi, 1.0 / b.lo)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The integer product is the floating one bit for bit, over every pair of binades
    /// whose product can be subnormal (random significands and signs, a fixed seed), on
    /// both sides of that window, and on the special values.
    #[test]
    fn the_product_is_the_floating_one_bit_for_bit() {
        let same = |a: f64, b: f64| {
            let (p, e) = (product(a, b), a * b);
            assert!(
                p.to_bits() == e.to_bits() || (p.is_nan() && e.is_nan()),
                "{a:e} * {b:e}: {p:e} against {e:e}"
            );
        };
        let mut seed = 0x9e37_79b9_7f4a_7c15_u64;
        let mut next = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        for ea in (1_u64..1030).step_by(7) {
            for d in 960_u64..1030 {
                let Some(eb) = d.checked_sub(ea).filter(|&e| (1..0x7ff).contains(&e)) else {
                    continue;
                };
                for _ in 0..40 {
                    let a = f64::from_bits((next() & (1 << 63)) | (ea << 52) | (next() >> 12));
                    let b = f64::from_bits((next() & (1 << 63)) | (eb << 52) | (next() >> 12));
                    same(a, b);
                }
                // exact powers of two and all-ones significands: the ties and the edges
                same(f64::from_bits(ea << 52), f64::from_bits(eb << 52));
                same(
                    f64::from_bits((ea << 52) | ((1 << 52) - 1)),
                    f64::from_bits((eb << 52) | ((1 << 52) - 1)),
                );
                same(
                    f64::from_bits((ea << 52) | (1 << 51)),
                    f64::from_bits((eb << 52) | 1),
                );
            }
        }
        for (a, b) in [
            (0.0, 1.0e-300),
            (-0.0, 3.0),
            (f64::MIN_POSITIVE, 0.5),
            (f64::MIN_POSITIVE / 8.0, 3.0),
            (1.0e-300, 1.0e-10),
            (-1.0e-300, 1.0e-300),
            (f64::INFINITY, 1.0e-300),
            (f64::NAN, 1.0),
            (1.0e-160, 1.0e-160),
        ] {
            same(a, b);
            same(b, a);
        }
    }

    /// The integer widening is the floating expression bit for bit: over every binade
    /// from the least normal number to past the threshold (random significands, a fixed
    /// seed), at the ends, and on the special values.
    #[test]
    fn the_widening_is_the_expression_bit_for_bit() {
        let expr = |x: f64| x.abs() * WIDEN_REL + WIDEN_ABS;
        let same = |x: f64| {
            let (w, e) = (widening(x), expr(x));
            assert!(
                w.to_bits() == e.to_bits() || (w.is_nan() && e.is_nan()),
                "{x:e}: {w:e} against {e:e}"
            );
        };
        let mut seed = 0x2545_f491_4f6c_dd1d_u64;
        // biased exponents 1 (the least normal binade) to 60 (about 1e-290)
        for e in 1_u64..=60 {
            for _ in 0..20_000 {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                let x = f64::from_bits((e << 52) | (seed & ((1 << 52) - 1)));
                same(x);
                same(-x);
            }
            same(f64::from_bits(e << 52));
            same(f64::from_bits((e << 52) | ((1 << 52) - 1)));
        }
        for x in [
            0.0,
            -0.0,
            f64::MIN_POSITIVE,
            f64::MIN_POSITIVE / 4.0,
            f64::from_bits(1),
            f64::from_bits((1 << 52) - 1),
            1.0e-310,
            -3.0e-320,
            WIDEN_TINY,
            f64::from_bits(WIDEN_TINY.to_bits() - 1),
            1.0e-300,
            -1.0e-300,
            1.0,
            f64::INFINITY,
            f64::NAN,
        ] {
            same(x);
        }
    }

    /// The product from the two end products the signs name is the four-product one bit
    /// for bit: every sign case, points, signed zeros, subnormal and overflowing products,
    /// and random ends (a fixed seed).
    #[test]
    fn the_sign_case_product_is_the_four_product_one_bit_for_bit() {
        fn four(a: Ivl, b: Ivl) -> Ivl {
            let p0 = product(a.lo, b.lo);
            let mut lo = p0;
            let mut hi = p0;
            for pi in [
                product(a.lo, b.hi),
                product(a.hi, b.lo),
                product(a.hi, b.hi),
            ] {
                if pi.is_nan() {
                    return Ivl::whole();
                }
                lo = cmin(lo, pi);
                hi = cmax(hi, pi);
            }
            Ivl::checked(lo, hi)
        }
        let same = |a: Ivl, b: Ivl| {
            let (p, e) = (a * b, four(a, b));
            assert!(
                p.lo.to_bits() == e.lo.to_bits() && p.hi.to_bits() == e.hi.to_bits(),
                "{a:?} * {b:?}: {p:?} against {e:?}"
            );
        };
        let ends = [
            0.0,
            -0.0,
            1.0,
            -1.0,
            0.5,
            -2.5,
            1.0e-300,
            -1.0e-300,
            1.0e-160,
            -3.0e-170,
            f64::MIN_POSITIVE,
            f64::from_bits(1),
            1.0e300,
            -1.0e300,
            f64::MAX,
            -f64::MAX,
            f64::INFINITY,
            f64::NEG_INFINITY,
            f64::NAN,
        ];
        let mut intervals = Vec::new();
        for &x in &ends {
            for &y in &ends {
                intervals.push(Ivl::new(x, y));
            }
        }
        let mut seed = 0x51_7cc1_b727_220a_u64;
        let mut next = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        for _ in 0..4000 {
            // random signs, exponents across the whole range, ordered or not
            let mut end = || {
                let e = next() % 0x7ff;
                f64::from_bits((next() & (1 << 63)) | (e << 52) | (next() >> 12))
            };
            let (x, y) = (end(), end());
            intervals.push(Ivl::new(x.min(y), x.max(y)));
            intervals.push(Ivl::from(x));
        }
        for i in 0..2000 {
            // nearby magnitudes, where products cross between binades
            let x = f64::from(i) * 0.37 - 300.0;
            intervals.push(Ivl::new(x, x + 0.25));
        }
        for (i, &a) in intervals.iter().enumerate() {
            // every pair among the edge cases, a sample of the rest
            let step = if i < ends.len() * ends.len() { 1 } else { 97 };
            for &b in intervals.iter().step_by(step) {
                same(a, b);
            }
        }
    }

    /// The Taylor steps by kept reciprocals are the steps by division, bit for bit, at
    /// points and on intervals across the local range.
    #[test]
    fn kept_taylor_steps_are_the_divisions() {
        fn divided(x: Ivl) -> (Ivl, Ivl) {
            let square = x * x;
            let (mut sine, mut cosine, mut st, mut ct) = (x, Ivl::from(1.0), x, Ivl::from(1.0));
            for n in 1..=20_u32 {
                st = st * square / Ivl::from(f64::from(2 * n * (2 * n + 1)));
                ct = ct * square / Ivl::from(f64::from((2 * n - 1) * 2 * n));
                if n % 2 == 0 {
                    sine = sine + st;
                    cosine = cosine + ct;
                } else {
                    sine = sine - st;
                    cosine = cosine - ct;
                }
            }
            let sr = (st * square / Ivl::from(42.0 * 43.0)).mag();
            let cr = (ct * square / Ivl::from(41.0 * 42.0)).mag();
            (sine + Ivl::new(-sr, sr), cosine + Ivl::new(-cr, cr))
        }
        let bits = |(s, c): (Ivl, Ivl)| [s.lo, s.hi, c.lo, c.hi].map(f64::to_bits);
        for i in -1500..=1500 {
            let x = f64::from(i) * 1.0e-3 + 1.0e-7;
            for x in [Ivl::from(x), Ivl::new(x, x + 1.0e-9), Ivl::new(x - 0.2, x)] {
                if x.mag() <= 1.5 {
                    assert_eq!(bits(sin_cos_local(x)), bits(divided(x)), "{x:?}");
                }
            }
        }
        for x in [0.0, -0.0, 1.0e-300, -1.0e-200, 1.5, -1.5] {
            assert_eq!(
                bits(sin_cos_local(Ivl::from(x))),
                bits(divided(Ivl::from(x)))
            );
        }
    }

    /// The stopped point series meets the twenty-step one and is no wider than it past
    /// its stopping term and a few roundings (it takes fewer).
    #[test]
    fn the_stopped_point_series_meets_the_full_one() {
        let close = |p: Ivl, f: Ivl| {
            let slack = 4.0 * POINT_SERIES_REST + 1.0e-15 * f.mag();
            p.lo <= f.hi && f.lo <= p.hi && p.lo >= f.lo - slack && p.hi <= f.hi + slack
        };
        for i in -4000..=4000 {
            for x in [
                f64::from(i) * 2.5e-3,
                f64::from(i) * 0.7 + 1.0e-3,
                f64::from(i) * 1.0e-9,
            ] {
                let (ps, pc) = sin_cos_point_certified(x);
                let sine = crate::math::det::sin(x);
                let cosine = crate::math::det::cos(x);
                let (fs, fc) = sin_cos_certified(Ivl::from(x));
                assert!(
                    close(ps, fs) && close(pc, fc),
                    "{x}: {ps:?} {fs:?} {pc:?} {fc:?}"
                );
                assert!(ps.lo <= sine + 1.0e-15 && sine - 1.0e-15 <= ps.hi, "{x}");
                assert!(
                    pc.lo <= cosine + 1.0e-15 && cosine - 1.0e-15 <= pc.hi,
                    "{x}"
                );
            }
        }
        assert_eq!(sin_cos_point_certified(f64::NAN).0, Ivl::whole());
        assert_eq!(sin_cos_point_certified(1.0e300).1, Ivl::whole());
    }

    #[test]
    fn operations_enclose_their_exact_results() {
        let a = Ivl::new(1.0, 2.0);
        let b = Ivl::new(-3.0, 0.5);
        let s = a + b;
        assert!(s.lo < -2.0 && s.hi > 2.5);
        let d = a - b;
        assert!(d.lo < 0.5 && d.hi > 5.0);
        let m = a * b;
        assert!(m.lo < -6.0 && m.hi > 1.0);
        assert!(m.lo > -6.0 - 1e-14 && m.hi < 1.0 + 1e-14);
        // 1 / 3 is not a double: the quotient's interval straddles it
        let q = Ivl::from(1.0) / Ivl::from(3.0);
        assert!(q.lo < 1.0 / 3.0 && q.hi > 1.0 / 3.0);
        assert!(q.is_positive());
    }

    #[test]
    fn undefined_results_are_the_whole_line() {
        assert_eq!(Ivl::from(1.0) / Ivl::new(-1.0, 1.0), Ivl::whole());
        assert_eq!(Ivl::new(-2.0, -1.0).sqrt(), Ivl::whole());
        assert_eq!(Ivl::whole() * Ivl::from(0.0), Ivl::whole());
        assert_eq!(Ivl::from(f64::NAN) + Ivl::from(1.0), Ivl::whole());
        // a NaN in the first product is kept by std::min and caught by sm_Checked
        assert_eq!(Ivl::new(f64::NAN, 1.0) * Ivl::from(2.0), Ivl::whole());
    }

    #[test]
    fn ulp_operations_enclose_one_ulp_outward_and_keep_exact_identities() {
        // 0.1 + 0.2 rounds to 0.30000000000000004; the exact sum of the two doubles is
        // within one ulp of it
        let s = Ivl::from(0.1).add_ulp(Ivl::from(0.2));
        let r: f64 = 0.1 + 0.2;
        assert_eq!(s.hi, f64::from_bits(r.to_bits() + 1));
        assert_eq!(s.lo, f64::from_bits(r.to_bits() - 1));
        let q = Ivl::from(1.0).div_ulp(Ivl::from(3.0));
        assert!(q.lo < 1.0 / 3.0 && q.hi > 1.0 / 3.0);
        assert_eq!(Ivl::from(1.0).div_ulp(Ivl::new(-1.0, 1.0)), Ivl::whole());
        let m = Ivl::new(1.0, 2.0).mul_ulp(Ivl::new(-3.0, 0.5));
        assert!(m.lo < -6.0 && m.hi > 1.0 && m.lo > -6.0 - 1e-14 && m.hi < 1.0 + 1e-14);
        // exact identities stay exact
        let x = Ivl::new(0.3, 0.7);
        assert_eq!(x.add_ulp(Ivl::from(0.0)), x);
        assert_eq!(x.mul_ulp(Ivl::from(1.0)), x);
        assert_eq!(x.mul_ulp(Ivl::from(0.0)), Ivl::from(0.0));
        assert_eq!(x.div_ulp(Ivl::from(1.0)), x);
        assert_eq!(Ivl::from(0.3).sub_ulp(Ivl::from(0.3)), Ivl::from(0.0));
        assert_eq!(Ivl::from(0.3).div_ulp(Ivl::from(0.3)), Ivl::from(1.0));
        // a wide interval minus itself holds every difference of its numbers
        let d = x.sub_ulp(x);
        assert!(d.lo < 0.3 - 0.7 && d.hi > 0.7 - 0.3);
        // not finite: the whole line, even times an exact 0
        assert_eq!(Ivl::whole().mul_ulp(Ivl::from(0.0)), Ivl::whole());
        assert_eq!(
            Ivl::from(f64::MAX).add_ulp(Ivl::from(f64::MAX)),
            Ivl::whole()
        );
        assert_eq!(next_up(-0.0), f64::from_bits(1));
        assert_eq!(next_up(-f64::from_bits(1)), -0.0);
        assert_eq!(next_up(f64::MAX), f64::INFINITY);
    }

    #[test]
    fn sqrt_mag_mid_hull() {
        let r = Ivl::new(-1.0, 4.0).sqrt();
        assert!(r.lo < 0.0 && r.lo > -1e-299 && r.hi > 2.0 && r.hi < 2.0 + 1e-15);
        assert_eq!(Ivl::new(-3.0, 2.0).mag(), 3.0);
        assert_eq!(Ivl::new(-3.0, 2.0).mid(), -0.5);
        assert_eq!(
            Ivl::new(0.0, 1.0).hull(Ivl::new(-1.0, 0.5)),
            Ivl::new(-1.0, 1.0)
        );
    }
}
