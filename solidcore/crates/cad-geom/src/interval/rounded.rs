//! Rounded interval arithmetic for certified bounds (the G^n section's certificate, the kernel's
//! proofs and an application's, such as a shaft spline's tooth bounds): every result widened
//! outward past its rounding error, so it holds the exact result of the operation on any
//! numbers in the operands. An empty or undefined result (a division by an interval holding
//! 0, a NaN) is the whole line, which no test passes.
//!
//! Fork: `sm_Ivl` and its helpers in `source/SMLib/src/SmFilletSection.cpp`
//! (tangency-labs/smlib@11ea2d9); solidcore's `blend::fillet_section` lists it in its table.
//!
//! Deviations: the widening and the products whose result is subnormal are computed where
//! the floating operation would be subnormal on numbers scaled into the normal range, bit
//! for bit the same values (an Intel core's microcode assist on every subnormal result made
//! them 17 to 25 times slower; [`round_up`], `product`).

use core::ops::{Add, Div, Mul, Sub};

use solidcore_numerics::next_up;

/// The unit roundoff of `f64`, `2^-53` (half [`f64::EPSILON`]), for rounding to nearest.
pub const UNIT: f64 = f64::EPSILON * 0.5;

/// `gamma_n = n u / (1 - n u)` with `u` = [`UNIT`]: the relative error bound of a chain of `n`
/// correctly rounded floating operations.
#[must_use]
pub fn gamma(n: usize) -> f64 {
    #[allow(clippy::cast_precision_loss)]
    let nu = n as f64 * UNIT;
    nu / (1.0 - nu)
}

/// `std::min(a, b)`: `(b < a) ? b : a` (a NaN `a` is kept).
#[inline]
pub fn cmin(a: f64, b: f64) -> f64 {
    if b < a { b } else { a }
}

/// `std::max(a, b)`: `(a < b) ? b : a` (a NaN `a` is kept).
#[inline]
pub fn cmax(a: f64, b: f64) -> f64 {
    if a < b { b } else { a }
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
/// Below this, `|x| * WIDEN_REL` is strictly under half an ulp of [`WIDEN_ABS`]
/// (`2^-1050 ~= 8.29e-317`; `1.7e-301 * 2.3e-16 = 3.91e-317`), so
/// `|x| * WIDEN_REL + WIDEN_ABS == WIDEN_ABS` bit for bit.
const WIDEN_ABS_FLOOR: f64 = 1.7e-301;
/// Exact bit pattern of [`widening_tiny`] at [`WIDEN_ABS`] (`1.0e-300`), the most frequent
/// tiny interval endpoint (produced by `round_down(0.0)` / `round_up(0.0)`).
const WIDEN_AT_ABS: f64 = f64::from_bits(0x01a5_6e1f_c2f8_f35a);
/// Exact bit pattern of [`widening_tiny`] at `2.0 * WIDEN_ABS`.
const WIDEN_AT_2ABS: f64 = f64::from_bits(0x01a5_6e1f_c2f8_f35c);
/// Normal-range product fast-path threshold: `1.5e-154 * 1.5e-154 = 2.25e-308 > f64::MIN_POSITIVE`,
/// so two finite factors with magnitudes `>= PRODUCT_NORMAL_FLOOR` never produce a subnormal.
const PRODUCT_NORMAL_FLOOR: f64 = 1.5e-154;

/// `|x| * 2.3e-16 + 1.0e-300`, bit for bit, the amount [`round_down`] and [`round_up`]
/// move `x` by (not the fork's, which writes the expression; the value is the same).
///
/// For `0 < |x| <` [`WIDEN_TINY`] (every end of an interval that holds 0 is about 1e-300
/// from it) the product `|x| * 2.3e-16` is subnormal, and an Intel core takes a microcode
/// assist for every subnormal result: 28 ns against 1.6 ns for a normal one, which was
/// most of a G^n certificate's time. There it is computed on numbers scaled into the
/// normal range, as the floating operations round it ([`widening_tiny`]). Every other `x`
/// (0, a normal product, infinities, NaN) takes the expression itself.
#[inline]
fn widening(x: f64) -> f64 {
    let a = x.abs();
    if a >= WIDEN_TINY {
        return a * WIDEN_REL + WIDEN_ABS;
    }
    if a <= WIDEN_ABS_FLOOR {
        return WIDEN_ABS;
    }
    if a == WIDEN_ABS {
        return WIDEN_AT_ABS;
    }
    if a == 2.0 * WIDEN_ABS {
        return WIDEN_AT_2ABS;
    }
    if a < WIDEN_TINY {
        return widening_tiny(a);
    }
    // NaN (neither `>= WIDEN_TINY` nor `< WIDEN_TINY`)
    a * WIDEN_REL + WIDEN_ABS
}

/// `2^n` for `-1022 <= n <= 1023`, exactly.
const fn pow2(n: i64) -> f64 {
    #[allow(clippy::cast_sign_loss)]
    f64::from_bits(((1023 + n) as u64) << 52)
}

/// Veltkamp's splitter for `f64`, `2^27 + 1`.
const SPLITTER: f64 = 134_217_729.0;

/// `x` as a high part of 26 bits and the rest, `x = hi + lo` exactly (Veltkamp), for `|x|`
/// under `2^995`.
#[inline]
fn split(x: f64) -> (f64, f64) {
    let t = SPLITTER * x;
    let hi = t - (t - x);
    (hi, x - hi)
}

/// `x y` as its rounded product and that product's error, `x y = p + e` exactly (Dekker),
/// for `|x|`, `|y|` under `2^995` with `|x y|` at least `2^-900`: every partial product is
/// then 0 or at least about `2^-106 |x y|`, a normal number, so none is rounded.
#[inline]
fn two_product(x: f64, y: f64) -> (f64, f64) {
    let p = x * y;
    let (xh, xl) = split(x);
    let (yh, yl) = split(y);
    (p, ((xh * yh - p) + xh * yl + xl * yh) + xl * yl)
}

/// `a * b`, bit for bit (not the fork's, which writes the product). Where the product is
/// subnormal, an Intel core takes a microcode assist (41 ns against 2 ns; a G^n
/// certificate meets one wherever an end about 1e-300 from 0 meets a number under about
/// 2e-8): there it is the product of the factors scaled into the normal range, rounded once
/// to the subnormal grid `2^-1074` scaled alike (ties to even; [`product_subnormal`]). Every
/// other product is the floating one.
#[inline]
fn product(a: f64, b: f64) -> f64 {
    // Pure FP fast path avoids XMM->GPR `to_bits()` stalls for normal non-subnormal products
    // and exact zeros (NaN fails `>=` and `==` and falls through to `a * b`).
    if (a.abs() >= PRODUCT_NORMAL_FLOOR && b.abs() >= PRODUCT_NORMAL_FLOOR) || a == 0.0 || b == 0.0
    {
        return a * b;
    }
    let (ba, bb) = (a.to_bits(), b.to_bits());
    let (ea, eb) = ((ba >> 52) & 0x7ff, (bb >> 52) & 0x7ff);
    // |a b| < 2^(ea + eb - 2044): under 2^-1075 (rounds to 0, no assist) for ea + eb <= 969;
    // at least 2^-1022 (normal) for ea + eb >= 1024; subnormal inputs (e = 0) and
    // infinities or NaNs (e = 0x7ff, so ea + eb >= 2047) take the floating product.
    if (ea + eb).wrapping_sub(970) >= 54 || ea == 0 || eb == 0 {
        return a * b;
    }
    product_subnormal(a, b).unwrap_or(a * b)
}

/// `x y`, positive, whose exact value is under `2^52` units of the grid it is scaled to,
/// rounded to that grid's nearest integer, ties to even: `p` is the rounded product scaled
/// to the grid (`x y 2^s` for a power of two `2^s`, so exactly the rounded `x y 2^s`) and
/// `e` the sign of the product's error. The grid's half units are `f64`s where `p` lies
/// (`p < 2^52`), so rounding the exact product to 53 bits never passes one: the two round
/// alike except where `p` is a half unit itself and the exact product lies off it, to the
/// side `e` says.
#[inline]
fn grid_rounded(p: f64, e: f64) -> f64 {
    // 2^52: adding it rounds a number in [0, 2^52) to an integer, ties to even
    const INTEGER: f64 = 4_503_599_627_370_496.0;
    let n = (p + INTEGER) - INTEGER;
    if e != 0.0 && (p - n).abs() == 0.5 {
        if e > 0.0 { p + 0.5 } else { p - 0.5 }
    } else {
        n
    }
}

/// [`product`] where it may be subnormal, for normal `a`, `b` with `969 < ea + eb < 1024`;
/// `None` where the product is not under the normal range after all (the caller's floating
/// product is then normal). Both factors are scaled by `2^300`, so the product, its error
/// and the grid `2^-1074` (now `2^-474`) are normal numbers, rounded once to that grid as
/// the floating product is (ties to even). Dekker's `two_product` error term is only needed
/// when `units` lands on an exact half-integer tie.
#[cold]
#[inline(never)]
fn product_subnormal(a: f64, b: f64) -> Option<f64> {
    const INTEGER: f64 = 4_503_599_627_370_496.0;
    let sa = a.abs() * pow2(300);
    let sb = b.abs() * pow2(300);
    let p = sa * sb;
    let units = p * pow2(474);
    if units >= pow2(52) {
        return None;
    }
    let rounded = (units + INTEGER) - INTEGER;
    let n = if (units - rounded).abs() == 0.5 {
        let (_, e) = two_product(sa, sb);
        grid_rounded(units, e)
    } else {
        rounded
    };
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let n = n as u64;
    let sign = (a.to_bits() ^ b.to_bits()) & (1 << 63);
    Some(f64::from_bits(sign | n))
}

/// [`widening`] for a positive finite `a` under [`WIDEN_TINY`]: `a WIDEN_REL` rounded once
/// to the subnormal grid `2^-1074` (ties to even), then its sum with [`WIDEN_ABS`] rounded,
/// as the floating operations round them. Everything is scaled by `2^600`, so no operation
/// meets a subnormal number. Dekker's `two_product` error term is only evaluated on the rare
/// exact half-unit tie `(units - rounded).abs() == 0.5`.
#[cold]
#[inline(never)]
fn widening_tiny(a: f64) -> f64 {
    const INTEGER: f64 = 4_503_599_627_370_496.0;
    const WIDEN_ABS_SCALED: f64 = WIDEN_ABS * pow2(600);
    let sa = a * pow2(600);
    let p = sa * WIDEN_REL;
    let units = p * pow2(474);
    let rounded = (units + INTEGER) - INTEGER;
    let n = if (units - rounded).abs() == 0.5 {
        widening_tiny_tie(sa, units)
    } else {
        rounded
    };
    let t = n * pow2(-474);
    (t + WIDEN_ABS_SCALED) * pow2(-600)
}

#[cold]
#[inline(never)]
fn widening_tiny_tie(sa: f64, units: f64) -> f64 {
    let (_, e) = two_product(sa, WIDEN_REL);
    grid_rounded(units, e)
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
    #[inline]
    fn from(d: f64) -> Self {
        Self { lo: d, hi: d }
    }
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
    #[must_use]
    #[inline]
    pub fn checked(a: f64, b: f64) -> Self {
        if a.is_nan() || b.is_nan() {
            Self::whole()
        } else {
            Self::new(round_down(a), round_up(b))
        }
    }

    /// `self * Ivl::from(s)`, returning exact `[0.0, 0.0]` when `s == 0.0` and `self` is
    /// finite (avoids `1e-300` widening on exact zero factors).
    #[must_use]
    #[inline]
    pub fn mul_f64(self, s: f64) -> Self {
        if s == 0.0 && self.lo.is_finite() && self.hi.is_finite() {
            return Self::new(0.0, 0.0);
        }
        let p0 = product(self.lo, s);
        let p1 = product(self.hi, s);
        if p0.is_nan() || p1.is_nan() {
            return Self::whole();
        }
        Self::checked(cmin(p0, p1), cmax(p0, p1))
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
            crate::vector::non_negative_sqrt(cmax(self.lo, 0.0)),
            crate::vector::non_negative_sqrt(self.hi),
        )
    }

    /// The range of the square, with zero as its lower bound where the interval spans zero.
    #[must_use]
    #[inline]
    pub fn square(self) -> Self {
        if !self.is_finite() {
            return Self::whole();
        }
        let lower = Self::from(self.mig()) * Self::from(self.mig());
        let upper = Self::from(self.mag()) * Self::from(self.mag());
        Self::new(lower.lo.max(0.0), upper.hi)
    }

    /// `sm_Mag`: the largest magnitude in it.
    #[must_use]
    #[inline]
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
    #[inline]
    pub fn mid(self) -> f64 {
        0.5 * (self.lo + self.hi)
    }

    /// `sm_Hull`: the smallest interval holding both.
    #[must_use]
    #[inline]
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

    /// Square roots of the non-negative part, one ulp outward, without the absolute
    /// widening floor of [`Ivl::sqrt`]. An exact zero stays zero.
    #[must_use]
    pub fn sqrt_ulp(self) -> Self {
        if !self.is_finite() || self.hi < 0.0 {
            return Self::whole();
        }
        if self.hi == 0.0 {
            return Self::from(0.0);
        }
        let root = Self::outward_ulp(
            crate::vector::non_negative_sqrt(self.lo),
            crate::vector::non_negative_sqrt(self.hi),
        );
        Self::new(root.lo.max(0.0), root.hi)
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

/// Upper bound on a three-vector's Euclidean length, or infinity if no finite
/// bound is obtained. Scaling before squaring keeps extreme lengths
/// in range; directed operations enclose positive results that round to zero.
#[must_use]
pub fn norm3_upper(v: [f64; 3]) -> f64 {
    if !v.iter().all(|x| x.is_finite()) {
        return f64::INFINITY;
    }
    let m = v[0].abs().max(v[1].abs()).max(v[2].abs());
    if m == 0.0 {
        return 0.0;
    }
    let scale = Ivl::from(m);
    let squared = |x: f64| {
        let t = Ivl::from(x.abs()).div_ulp(scale);
        t.mul_ulp(t)
    };
    squared(v[0])
        .add_ulp(squared(v[1]))
        .add_ulp(squared(v[2]))
        .sqrt_ulp()
        .mul_ulp(scale)
        .hi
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

impl Mul for Ivl {
    type Output = Self;
    #[inline]
    fn mul(self, b: Self) -> Self {
        // Select the two endpoint pairs `(x0, y0)` and `(x1, y1)` whose products give the
        // exact four-product `[lo, hi]` whenever either operand is a point or both are finite
        // and at least one does not strictly straddle zero. Sharing a single `product` +
        // `checked` tail keeps the code tiny enough to inline cleanly into hot loops.
        if b.lo == b.hi {
            let p0 = product(self.lo, b.lo);
            let p1 = product(self.hi, b.lo);
            if p0.is_nan() || p1.is_nan() {
                return Self::whole();
            }
            return Self::checked(cmin(p0, p1), cmax(p0, p1));
        }
        if self.lo == self.hi {
            let p0 = product(self.lo, b.lo);
            let p1 = product(self.lo, b.hi);
            if p0.is_nan() || p1.is_nan() {
                return Self::whole();
            }
            return Self::checked(cmin(p0, p1), cmax(p0, p1));
        }
        if self.lo <= self.hi
            && b.lo <= b.hi
            && self.lo > f64::NEG_INFINITY
            && self.hi < f64::INFINITY
            && b.lo > f64::NEG_INFINITY
            && b.hi < f64::INFINITY
        {
            let pair = if self.lo >= 0.0 {
                if b.lo >= 0.0 {
                    Some((self.lo, b.lo, self.hi, b.hi))
                } else if b.hi <= 0.0 {
                    Some((self.hi, b.lo, self.lo, b.hi))
                } else {
                    Some((self.hi, b.lo, self.hi, b.hi))
                }
            } else if self.hi <= 0.0 {
                if b.hi <= 0.0 {
                    Some((self.hi, b.hi, self.lo, b.lo))
                } else if b.lo >= 0.0 {
                    Some((self.lo, b.hi, self.hi, b.lo))
                } else {
                    Some((self.lo, b.hi, self.lo, b.lo))
                }
            } else if b.lo >= 0.0 {
                Some((self.lo, b.hi, self.hi, b.hi))
            } else if b.hi <= 0.0 {
                Some((self.hi, b.lo, self.lo, b.lo))
            } else {
                None
            };
            if let Some((x0, y0, x1, y1)) = pair {
                return Self::checked(product(x0, y0), product(x1, y1));
            }
        }
        Self::mul_four(self, b)
    }
}

impl Ivl {
    #[cold]
    #[inline(never)]
    fn mul_four(self, b: Self) -> Self {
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

/// The reciprocals [`Ivl`] division multiplies by for the Taylor steps of
/// [`sin_cos_local`], `k = 2n (2n + 1)` for the sine and `(2n - 1) 2n` for the cosine,
/// `n = 1..=20`: each `Ivl::checked(1 / k, 1 / k)`, the very interval `x / [k, k]` forms
/// (a point divisor excludes 0). A pure function of constants, formed per call (forty
/// divisions, no kept state).
fn taylor_steps() -> [[Ivl; 20]; 2] {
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
    for (n, (s_step, c_step)) in (1..=20_u32).zip(sine_steps.iter().zip(&cosine_steps)) {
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
pub fn sin_cos_certified(angle: Ivl) -> (Ivl, Ivl) {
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

/// Tangent on an interval inside [-1.5, 1.5]. Monotonic endpoint evaluation uses
/// the local Taylor enclosures for sine and cosine. If the interval exceeds the
/// local range or a positive cosine cannot be proved, return the whole line.
#[must_use]
pub fn tan_certified(x: Ivl) -> Ivl {
    if !x.is_finite() || x.mag() > 1.5 {
        return Ivl::whole();
    }
    let endpoint = |x: f64| {
        let (s, c) = sin_cos_local(Ivl::from(x));
        (c.lo > 0.0).then(|| s / c)
    };
    match (endpoint(x.lo), endpoint(x.hi)) {
        (Some(lo), Some(hi)) => Ivl::new(lo.lo, hi.hi),
        _ => Ivl::whole(),
    }
}

/// The bound [`atan2_enclosed`] is within: `64 u`.
pub const ATAN2_ERR: f64 = 64.0 * UNIT;

/// `tan(π/8)` (rounded): [`atan2_enclosed`] reduces a ratio above it about `π/4`.
const TAN_PI_8: f64 = 0.414_213_562_373_095_03;

/// `atan2(y, x)` within [`ATAN2_ERR`] (`64 u`) of the true angle, in
/// `[-π, π]` with `atan2`'s signs, computed from basic operations only (each correctly
/// rounded, IEEE 754), so the bound does not rest on the platform's libm, whose accuracy
/// Rust does not specify. `None` when either is not finite or both are zero.
///
/// **Method.** With `z = min / max` of `|x|`, `|y|` in `[0, 1]`, `atan z` is
/// `π/4 + atan w`, `w = (z - 1) / (z + 1)`, when `z > tan(π/8)`, else `atan w`, `w = z`; so
/// `|w| ≤ tan(π/8) < 0.4143`. `atan w` is its Taylor series `Σ (-1)^k w^(2k+1) / (2k+1)`
/// to `k = 21` (Horner in `w²`); then `π/2 -` for `|y| > |x|`, `π -` for `x < 0`, and `y`'s
/// sign.
///
/// **Bound** (`u` the unit roundoff; atan is 1-Lipschitz): the ratio `z` rounded, `u`
/// (plus `2^-1074` should it be subnormal); `w` in three roundings, `γ3 |w| ≤ 1.25 u`; the
/// series' remainder, alternating and decreasing, below its first omitted term
/// `0.4143^45 / 45 < 0.01 u`; Horner over 22 coefficients (each rounded) at `w² ≤ 0.1717`,
/// `γ_46 Σ|c_k| w^2k ≤ 46.1 u · 1.21` plus `0.25 u` for `w²`'s own rounding, times
/// `|w|` and that product's rounding, `≤ 24 u`; `π/4`, `π/2`, `π` as doubles, `0.5 u`,
/// `u`, `2 u`; the three additions, each below `u` times its result (at most `3π/8`,
/// `π/2`, `π`), `≤ 5.9 u`. In all below `37 u`, counted as `64 u`.
#[must_use]
pub fn atan2_enclosed(y: f64, x: f64) -> Option<f64> {
    use core::f64::consts::{FRAC_PI_2, FRAC_PI_4, PI};
    if !(x.is_finite() && y.is_finite()) || (x == 0.0 && y == 0.0) {
        return None;
    }
    let (ax, ay) = (x.abs(), y.abs());
    let swap = ay > ax;
    let z = if swap { ax / ay } else { ay / ax };
    let (base, w) = if z > TAN_PI_8 {
        (FRAC_PI_4, (z - 1.0) / (z + 1.0))
    } else {
        (0.0, z)
    };
    // the bound's premise, checked (it holds for every `z` in `[0, 1]`; a NaN refuses)
    if w.abs().partial_cmp(&0.4143) != Some(core::cmp::Ordering::Less) {
        return None;
    }
    let w2 = w * w;
    let mut p = 0.0_f64;
    for k in (0..22_u32).rev() {
        let c = 1.0 / f64::from(2 * k + 1);
        p = p * w2 + if k % 2 == 0 { c } else { -c };
    }
    let a = base + w * p;
    let a = if swap { FRAC_PI_2 - a } else { a };
    let a = if x < 0.0 { PI - a } else { a };
    Some(if y.is_sign_negative() { -a } else { a })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rounding_bounds_keep_the_previous_bits() {
        assert_eq!(UNIT.to_bits(), (f64::EPSILON / 2.0).to_bits());
        let powers = (0..usize::BITS).flat_map(|bit| {
            let n = 1usize << bit;
            [n - 1, n, n + 1]
        });
        for n in (0..=4096).chain(powers).chain([usize::MAX]) {
            #[allow(clippy::cast_precision_loss)]
            let nu = n as f64 * f64::EPSILON / 2.0;
            assert_eq!(gamma(n).to_bits(), (nu / (1.0 - nu)).to_bits());
        }
    }

    /// The four end products of `a * b`, as the product took them before the point
    /// shortcut: the reference the shortcut must match bit for bit.
    fn four_products(a: Ivl, b: Ivl) -> Ivl {
        let p0 = product(a.lo, b.lo);
        let rest = [
            product(a.lo, b.hi),
            product(a.hi, b.lo),
            product(a.hi, b.hi),
        ];
        let (mut lo, mut hi) = (p0, p0);
        for pi in rest {
            if pi.is_nan() {
                return Ivl::whole();
            }
            lo = cmin(lo, pi);
            hi = cmax(hi, pi);
        }
        Ivl::checked(lo, hi)
    }

    /// A product with a point operand (either side) is the four-product one bit for bit,
    /// signed zeros, infinities, NaN and subnormal products included.
    #[test]
    fn a_point_operand_gives_the_four_product_ends_bit_for_bit() {
        let mut seed = 0x2545_f491_4f6c_dd1d_u64;
        let mut next = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        let specials = [
            0.0,
            -0.0,
            1.0,
            -1.0,
            1e-300,
            -1e-300,
            2e-8,
            f64::MIN_POSITIVE,
            f64::INFINITY,
            f64::NEG_INFINITY,
            f64::NAN,
            1e300,
        ];
        let mut values: Vec<f64> = specials.to_vec();
        for _ in 0..400 {
            let x = f64::from_bits(next());
            if x.is_finite() {
                values.push(x);
            }
        }
        let same =
            |x: Ivl, y: Ivl| x.lo.to_bits() == y.lo.to_bits() && x.hi.to_bits() == y.hi.to_bits();
        for &p in &values {
            let point = Ivl::from(p);
            for &a in &values {
                for &b in specials.iter().chain(values.iter().take(40)) {
                    let other = Ivl::new(a.min(b), a.max(b));
                    let (x, y) = (other * point, four_products(other, point));
                    assert!(same(x, y), "{other:?} * {point:?}: {x:?} against {y:?}");
                    let (x, y) = (point * other, four_products(point, other));
                    assert!(same(x, y), "{point:?} * {other:?}: {x:?} against {y:?}");
                }
            }
        }
    }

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

    /// The significand and the biased exponent of a positive finite `x`: `x = m 2^(e - 1075)`.
    fn significand_exponent(x: f64) -> (u64, u64) {
        let bits = x.to_bits();
        let e = (bits >> 52) & 0x7ff;
        let f = bits & ((1 << 52) - 1);
        if e == 0 { (f, 1) } else { (f | (1 << 52), e) }
    }

    /// The inverse of an odd `m` modulo `2^64` (Newton's iteration, each step doubling the
    /// bits that are right, from 3).
    fn inverse_odd(m: u64) -> u64 {
        let mut x = m;
        for _ in 0..6 {
            x = x.wrapping_mul(2_u64.wrapping_sub(m.wrapping_mul(x)));
        }
        x
    }

    fn xorshift(seed: &mut u64) -> u64 {
        *seed ^= *seed << 13;
        *seed ^= *seed >> 7;
        *seed ^= *seed << 17;
        *seed
    }

    /// The widening is the expression bit for bit where its rounding is hardest: products
    /// `a WIDEN_REL` that lie on a half unit of the subnormal grid, or a few units of their
    /// last place beside one, and subnormal products whose sum with `WIDEN_ABS` lies on a
    /// half unit of its last place, or beside one.
    #[test]
    fn the_widening_rounds_its_ties_as_the_expression_does() {
        let expr = |x: f64| x * WIDEN_REL + WIDEN_ABS;
        let mut seed = 0x51f1_5eed_0bad_cafe_u64;
        let (mc, ec) = significand_exponent(WIDEN_REL);
        let twos = mc.trailing_zeros();
        let inv = inverse_odd(mc >> twos);
        let mut met = 0;
        // first rounding: a ma mc 2^(ea + ec - 1076) units, a tie where the last
        // sh = 1076 - ea - ec bits of ma mc are 1 then 0s (ma below 2^53 reaches sh <= 52)
        for ea in 1_u64..60 {
            let Some(sh) = 1076_u64
                .checked_sub(ea + ec)
                .filter(|&s| s > u64::from(twos) + 1 && s <= 52)
            else {
                continue;
            };
            let sh_odd = sh - u64::from(twos);
            for delta in [-2_i64, -1, 0, 1, 2] {
                for _ in 0..200 {
                    let half = 1_u64 << (sh - 1);
                    let want = half.wrapping_add_signed(delta << twos) >> twos;
                    let low = want.wrapping_mul(inv) & ((1 << sh_odd) - 1);
                    let high = xorshift(&mut seed) & ((1 << 52) - 1) & !((1 << sh_odd) - 1);
                    let ma = (1 << 52) | high | low;
                    let a = f64::from_bits((ea << 52) | (ma & ((1 << 52) - 1)));
                    if (u128::from(ma) * u128::from(mc)) & ((1 << sh) - 1) == u128::from(half) {
                        met += 1;
                    }
                    let (w, e) = (widening(a), expr(a));
                    assert_eq!(w.to_bits(), e.to_bits(), "{a:e}: {w:e} against {e:e}");
                }
            }
        }
        assert!(met > 0, "no product met a tie of the first rounding");
        // second rounding: n units of 2^-1074 against WIDEN_ABS's last place, 2^(ef - 1075),
        // a tie where the last ef - 1 bits of n are 1 then 0s
        let (_, ef) = significand_exponent(WIDEN_ABS);
        let sh2 = ef - 1;
        let mut met = 0;
        for delta in [-1_i64, 0, 1] {
            for _ in 0..2_000 {
                let above = xorshift(&mut seed) % (1 << (51 - sh2));
                let n = ((above << sh2) | (1 << (sh2 - 1))).wrapping_add_signed(delta);
                // a with a WIDEN_REL closest to n units, worked out on scaled numbers
                #[allow(clippy::cast_precision_loss)]
                let a = (n as f64 * pow2(-474) / WIDEN_REL) * pow2(-600);
                for a in [
                    a,
                    f64::from_bits(a.to_bits() + 1),
                    f64::from_bits(a.to_bits() - 1),
                ] {
                    if (a * WIDEN_REL).to_bits() & ((1 << sh2) - 1) == 1 << (sh2 - 1) {
                        met += 1;
                    }
                    let (w, e) = (widening(a), expr(a));
                    assert_eq!(w.to_bits(), e.to_bits(), "{a:e}: {w:e} against {e:e}");
                }
            }
        }
        assert!(met > 0, "no product met a tie of the second rounding");
    }

    /// The product is the floating one bit for bit where its rounding to the subnormal grid
    /// is hardest: exact products on a half unit of the grid, and the nearest products on
    /// either side of one that the factors' significands can make, with every sign.
    #[test]
    fn the_product_rounds_its_ties_as_the_floating_one_does() {
        let mut seed = 0x7e57_ab1e_d00d_f00d_u64;
        let mut met = 0;
        // ma mb 2^(ea + eb - 1076) units of 2^-1074: sh = 1076 - ea - eb from 53 (ea + eb =
        // 1023) up; ma = 2^v oa with v = sh - 50 so that mb's last 50 bits are solved for
        for sh in 53_u64..=101 {
            let v = sh - 50;
            for delta in [-1_i64, 0, 1] {
                for _ in 0..100 {
                    let above_v = xorshift(&mut seed) & ((1 << 52) - 1) & !((1 << (v + 1)) - 1);
                    let ma = (1 << 52) | above_v | (1 << v);
                    let oa = ma >> v;
                    let half = 1_u128 << (sh - 1);
                    let want = (half as i128 + i128::from(delta) * (1_i128 << v)) as u128;
                    let want = u64::try_from((want >> v) & ((1 << 50) - 1)).unwrap_or(0);
                    let low = want.wrapping_mul(inverse_odd(oa)) & ((1 << 50) - 1);
                    let high = xorshift(&mut seed) & ((1 << 52) - 1) & !((1 << 50) - 1);
                    let mb = (1 << 52) | high | low;
                    if (u128::from(ma) * u128::from(mb)) & ((1 << sh) - 1) == half {
                        met += 1;
                    }
                    let sum = 1076 - sh;
                    let ea = 1 + xorshift(&mut seed) % (sum - 1);
                    let eb = sum - ea;
                    for signs in 0..4_u64 {
                        let a = f64::from_bits(
                            ((signs & 1) << 63) | (ea << 52) | (ma & ((1 << 52) - 1)),
                        );
                        let b = f64::from_bits(
                            ((signs >> 1) << 63) | (eb << 52) | (mb & ((1 << 52) - 1)),
                        );
                        let (p, e) = (product(a, b), a * b);
                        assert_eq!(
                            p.to_bits(),
                            e.to_bits(),
                            "{a:e} * {b:e}: {p:e} against {e:e}"
                        );
                    }
                }
            }
        }
        assert!(met > 0, "no product met a tie");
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
    fn certified_tangent_refuses_intervals_outside_its_local_range() {
        assert_eq!(tan_certified(Ivl::new(0.0, 2.0)), Ivl::whole());
        let zero = tan_certified(Ivl::from(0.0));
        assert!(zero.is_finite() && zero.lo <= 0.0 && zero.hi >= 0.0);
    }

    #[test]
    fn square_leaves_undefined_bounds_unbounded() {
        assert_eq!(Ivl::new(1.0, f64::NAN).square(), Ivl::whole());
        assert_eq!(Ivl::new(2.0, 1.0).square(), Ivl::whole());
    }

    #[test]
    fn tight_root_and_norm_keep_extreme_magnitudes() {
        assert_eq!(Ivl::from(0.0).sqrt_ulp(), Ivl::from(0.0));
        assert_eq!(Ivl::new(-2.0, -1.0).sqrt_ulp(), Ivl::whole());
        let min = f64::from_bits(1);
        let root = Ivl::from(min).sqrt_ulp();
        let exact = f64::from_bits(486_u64 << 52); // 2^-537
        assert!(root.lo <= exact && exact <= root.hi);
        for e in [423_u64, 1023, 1623] {
            let x = f64::from_bits(e << 52);
            let len = norm3_upper([3.0 * x, 4.0 * x, 0.0]);
            assert!(5.0 * x <= len && len < (5.0 + 1.0e-13) * x);
        }
        assert!(norm3_upper([min, 0.0, 0.0]) >= min);
        assert_eq!(norm3_upper([0.0; 3]), 0.0);
        assert_eq!(norm3_upper([f64::NAN, 1.0, 1.0]), f64::INFINITY);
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

    /// Fast paths in [`widening`], [`product`], and [`Ivl::mul`] match the unoptimized
    /// four-product / `widening_tiny` reference bit for bit across all sign quadrants,
    /// signed zeros, tiny/subnormal thresholds, infinities, NaNs, and reversed intervals.
    #[test]
    fn optimized_interval_ops_match_reference_bit_for_bit() {
        fn ref_widening(x: f64) -> f64 {
            let a = x.abs();
            if a > 0.0 && a < WIDEN_TINY {
                return widening_tiny(a);
            }
            a * WIDEN_REL + WIDEN_ABS
        }
        fn ref_product(a: f64, b: f64) -> f64 {
            let (ba, bb) = (a.to_bits(), b.to_bits());
            let (ea, eb) = ((ba >> 52) & 0x7ff, (bb >> 52) & 0x7ff);
            if (ea + eb).wrapping_sub(970) >= 54 || ea == 0 || eb == 0 {
                return a * b;
            }
            product_subnormal(a, b).unwrap_or(a * b)
        }
        fn ref_mul(a: Ivl, b: Ivl) -> Ivl {
            let p0 = ref_product(a.lo, b.lo);
            let rest = [
                ref_product(a.lo, b.hi),
                ref_product(a.hi, b.lo),
                ref_product(a.hi, b.hi),
            ];
            let mut lo = p0;
            let mut hi = p0;
            for pi in rest {
                if pi.is_nan() {
                    return Ivl::whole();
                }
                lo = cmin(lo, pi);
                hi = cmax(hi, pi);
            }
            if lo.is_nan() || hi.is_nan() {
                Ivl::whole()
            } else {
                Ivl::new(lo - ref_widening(lo), hi + ref_widening(hi))
            }
        }

        assert_eq!(WIDEN_AT_ABS.to_bits(), widening_tiny(WIDEN_ABS).to_bits());
        assert_eq!(
            WIDEN_AT_2ABS.to_bits(),
            widening_tiny(2.0 * WIDEN_ABS).to_bits()
        );
        let vals = [
            f64::NEG_INFINITY,
            -1.0e200,
            -3.5,
            -1.5e-154,
            -1.0e-154,
            -1.0e-200,
            -9.0e-293,
            -2.0e-300,
            -1.0e-300,
            -1.7e-301,
            -1.0e-310,
            -f64::MIN_POSITIVE,
            -f64::from_bits(1),
            -0.0,
            0.0,
            f64::from_bits(1),
            f64::MIN_POSITIVE,
            1.0e-310,
            1.7e-301,
            1.0e-300,
            2.0e-300,
            3.0e-300,
            9.0e-293,
            1.0e-200,
            1.0e-154,
            1.5e-154,
            2.25,
            1.0e200,
            f64::INFINITY,
            f64::NAN,
        ];
        for &x in &vals {
            let got = widening(x);
            let want = ref_widening(x);
            if want.is_nan() {
                assert!(got.is_nan(), "widening({x:?})");
            } else {
                assert_eq!(got.to_bits(), want.to_bits(), "widening({x:?})");
            }
        }
        for &a in &vals {
            for &b in &vals {
                let got = product(a, b);
                let want = ref_product(a, b);
                if want.is_nan() {
                    assert!(got.is_nan(), "product({a:?}, {b:?})");
                } else {
                    assert_eq!(got.to_bits(), want.to_bits(), "product({a:?}, {b:?})");
                }
            }
        }
        let ivls = [
            Ivl::new(0.0, 0.0),
            Ivl::new(-0.0, 0.0),
            Ivl::new(-0.0, -0.0),
            Ivl::new(0.0, 2.5),
            Ivl::new(-2.5, 0.0),
            Ivl::new(1.0, 3.0),
            Ivl::new(-3.0, -1.0),
            Ivl::new(-2.0, 3.0),
            Ivl::new(-1.0e-300, 1.0e-300),
            Ivl::new(0.0, 1.0e-300),
            Ivl::new(1.0e-300, 1.0e-154),
            Ivl::new(-1.0e-154, 1.0e-300),
            Ivl::new(f64::NEG_INFINITY, -1.0),
            Ivl::new(0.0, f64::INFINITY),
            Ivl::new(f64::NEG_INFINITY, 0.0),
            Ivl::new(1.0, f64::INFINITY),
            Ivl::whole(),
            Ivl::new(3.0, 1.0),
            Ivl::new(f64::NAN, 1.0),
            Ivl::new(1.0, f64::NAN),
            Ivl::from(2.5),
            Ivl::from(-1.0e-300),
            Ivl::from(0.0),
            Ivl::from(f64::INFINITY),
        ];
        for &a in &ivls {
            for &b in &ivls {
                let got = a * b;
                let want = ref_mul(a, b);
                assert_eq!(
                    [got.lo.to_bits(), got.hi.to_bits()],
                    [want.lo.to_bits(), want.hi.to_bits()],
                    "mul({a:?}, {b:?}): got={got:?} want={want:?}"
                );
            }
        }
    }
}
