//! Bounded exact dyadic-rational arithmetic (`(-1)^neg * (num / den) * 2^exp2`) for exact
//! algebraic certification of rational B-spline identities, peel lines, and collinearity.
//!
//! Every finite IEEE-754 `f64` converts losslessly into an `ExactRat` (including extreme gauges
//! such as `2^600` and `2^-600`, which stay single-limb because powers of 2 live in `exp2`).
//! Any intermediate exceeding `MAX_LIMBS` (`16,384` bits) returns `None` (`Unknown`), ensuring
//! bounded runtime and zero false positives.

use core::cmp::Ordering;

use super::try_vec;

/// A Bernstein cubic above a lower bound, including exact contact.
/// With x = t/(1-t), its difference from the bound has the sign of
/// a + 3bx + 3cx² + dx³ on x >= 0. For a,d positive and a negative
/// inner coefficient it dips below zero iff it has three distinct real
/// roots: their product is negative, but three negative roots would
/// give all positive coefficients. Check the discriminant without
/// rounding. A double root just touches. With a zero end and positive
/// neighbour the same test reduces to the remaining quadratic.
pub(crate) fn cubic_at_least([a, b, c, d]: [f64; 4], bound: f64) -> bool {
    if !(a >= bound && d >= bound) {
        return false;
    }
    if b >= bound && c >= bound {
        return true;
    }
    // An end on the limit with a negative first nonzero coefficient.
    if (a == bound && b <= bound) || (d == bound && c <= bound) {
        return false;
    }
    let check = || {
        let limit = ExactRat::from_f64(bound)?;
        let diff = |x| ExactRat::from_f64(x)?.sub(&limit);
        let (a, b, c, d) = (diff(a)?, diff(b)?, diff(c)?, diff(d)?);
        // Minus the discriminant divided by 27.
        let mid = a.mul(&d)?.sub(&b.mul(&c)?)?;
        let left = a.mul(&c)?.sub(&b.mul(&b)?)?;
        let right = b.mul(&d)?.sub(&c.mul(&c)?)?;
        let rhs = left.mul(&right)?.mul(&ExactRat::from_u128(4))?;
        Some(mid.mul(&mid)?.sub(&rhs)?.signum() >= 0)
    };
    check() == Some(true)
}

/// Maximum `u32` limbs per `BigUint` (`512 * 32 = 16,384` bits).
const MAX_LIMBS: usize = 512;

/// Unsigned arbitrary-precision integer in little-endian base-`2^32` limbs (no trailing zero limb).
#[derive(Clone, Debug, PartialEq, Eq)]
struct BigUint {
    limbs: Vec<u32>,
}

impl BigUint {
    const fn zero() -> Self {
        Self { limbs: Vec::new() }
    }

    fn one() -> Self {
        Self { limbs: vec![1] }
    }

    fn from_u64(v: u64) -> Self {
        if v == 0 {
            return Self::zero();
        }
        let lo = (v & 0xffff_ffff) as u32;
        let hi = (v >> 32) as u32;
        if hi == 0 {
            Self { limbs: vec![lo] }
        } else {
            Self {
                limbs: vec![lo, hi],
            }
        }
    }

    fn from_u128(mut v: u128) -> Self {
        let mut limbs = Vec::new();
        while v != 0 {
            limbs.push((v & 0xffff_ffff) as u32);
            v >>= 32;
        }
        Self { limbs }
    }

    /// Stack-width value, lossless when there are at most four 32-bit limbs.
    fn as_u128(&self) -> Option<u128> {
        if self.limbs.len() > 4 {
            return None;
        }
        Some(
            self.limbs
                .iter()
                .rev()
                .fold(0, |v, &limb| (v << 32) | u128::from(limb)),
        )
    }

    fn trim(&mut self) {
        while self.limbs.last().is_some_and(|&w| w == 0) {
            self.limbs.pop();
        }
    }

    fn is_zero(&self) -> bool {
        self.limbs.is_empty()
    }

    fn is_one(&self) -> bool {
        self.limbs.as_slice() == [1]
    }

    fn bit_len(&self) -> usize {
        let Some(&top) = self.limbs.last() else {
            return 0;
        };
        (self.limbs.len() - 1) * 32 + (32 - top.leading_zeros() as usize)
    }

    fn trailing_zeros(&self) -> usize {
        let mut total = 0usize;
        for &w in &self.limbs {
            if w == 0 {
                total += 32;
            } else {
                total += w.trailing_zeros() as usize;
                break;
            }
        }
        total
    }

    fn set_bit(&mut self, bit: usize) -> Option<()> {
        let word = bit / 32;
        let shift = bit % 32;
        if word >= MAX_LIMBS {
            return None;
        }
        if self.limbs.len() <= word {
            self.limbs.resize(word + 1, 0);
        }
        let slot = self.limbs.get_mut(word)?;
        *slot |= 1u32 << shift;
        Some(())
    }

    fn shl_bits(&self, bits: usize) -> Option<Self> {
        if self.is_zero() || bits == 0 {
            return Some(self.clone());
        }
        let word_shift = bits / 32;
        let bit_shift = bits % 32;
        let out_len = self
            .limbs
            .len()
            .checked_add(word_shift)?
            .checked_add(usize::from(bit_shift > 0))?;
        if out_len > MAX_LIMBS {
            return None;
        }
        let mut limbs = vec![0u32; out_len];
        if bit_shift == 0 {
            for (i, &w) in self.limbs.iter().enumerate() {
                *limbs.get_mut(i + word_shift)? = w;
            }
        } else {
            let mut carry = 0u32;
            let inv = 32 - bit_shift;
            for (i, &w) in self.limbs.iter().enumerate() {
                *limbs.get_mut(i + word_shift)? = (w << bit_shift) | carry;
                carry = w >> inv;
            }
            if carry != 0 {
                *limbs.get_mut(self.limbs.len() + word_shift)? = carry;
            }
        }
        let mut out = Self { limbs };
        out.trim();
        (out.limbs.len() <= MAX_LIMBS).then_some(out)
    }

    fn shr_bits(&self, bits: usize) -> Self {
        if self.is_zero() || bits == 0 {
            return self.clone();
        }
        let word_shift = bits / 32;
        let bit_shift = bits % 32;
        if word_shift >= self.limbs.len() {
            return Self::zero();
        }
        let rem = self.limbs.len() - word_shift;
        let mut limbs = vec![0u32; rem];
        if bit_shift == 0 {
            for (dst, &src) in limbs.iter_mut().zip(self.limbs.iter().skip(word_shift)) {
                *dst = src;
            }
        } else {
            let inv = 32 - bit_shift;
            for (i, dst) in limbs.iter_mut().enumerate() {
                let lo = self.limbs.get(i + word_shift).copied().unwrap_or(0);
                let hi = self.limbs.get(i + word_shift + 1).copied().unwrap_or(0);
                *dst = (lo >> bit_shift) | (hi << inv);
            }
        }
        let mut out = Self { limbs };
        out.trim();
        out
    }

    fn cmp_val(&self, other: &Self) -> Ordering {
        match self.limbs.len().cmp(&other.limbs.len()) {
            Ordering::Equal => {
                for (&a, &b) in self.limbs.iter().rev().zip(other.limbs.iter().rev()) {
                    let ord = a.cmp(&b);
                    if ord != Ordering::Equal {
                        return ord;
                    }
                }
                Ordering::Equal
            }
            ord => ord,
        }
    }

    fn add(&self, other: &Self) -> Option<Self> {
        let n = self.limbs.len().max(other.limbs.len());
        if n > MAX_LIMBS {
            return None;
        }
        let mut limbs = try_vec(n.checked_add(1)?)?;
        let mut carry = 0u64;
        for i in 0..n {
            let a = u64::from(self.limbs.get(i).copied().unwrap_or(0));
            let b = u64::from(other.limbs.get(i).copied().unwrap_or(0));
            let sum = a + b + carry;
            limbs.push((sum & 0xffff_ffff) as u32);
            carry = sum >> 32;
        }
        if carry != 0 {
            if limbs.len() >= MAX_LIMBS {
                return None;
            }
            limbs.push(carry as u32);
        }
        let mut out = Self { limbs };
        out.trim();
        Some(out)
    }

    /// Computes `self - other`; returns `None` if `self < other`.
    fn sub(&self, other: &Self) -> Option<Self> {
        if self.cmp_val(other) == Ordering::Less {
            return None;
        }
        let mut limbs = try_vec(self.limbs.len())?;
        let mut borrow = 0i64;
        for (i, &a) in self.limbs.iter().enumerate() {
            let b = i64::from(other.limbs.get(i).copied().unwrap_or(0));
            let mut diff = i64::from(a) - b - borrow;
            if diff < 0 {
                diff += 1i64 << 32;
                borrow = 1;
            } else {
                borrow = 0;
            }
            limbs.push(diff as u32);
        }
        if borrow != 0 {
            return None;
        }
        let mut out = Self { limbs };
        out.trim();
        Some(out)
    }

    fn mul(&self, other: &Self) -> Option<Self> {
        if self.is_zero() || other.is_zero() {
            return Some(Self::zero());
        }
        if self.is_one() {
            return Some(other.clone());
        }
        if other.is_one() {
            return Some(self.clone());
        }
        let out_len = self.limbs.len().checked_add(other.limbs.len())?;
        if out_len > MAX_LIMBS + 1 {
            return None;
        }
        let mut limbs = vec![0u32; out_len];
        for (i, &a) in self.limbs.iter().enumerate() {
            if a == 0 {
                continue;
            }
            let a64 = u64::from(a);
            let mut carry = 0u64;
            for (j, &b) in other.limbs.iter().enumerate() {
                let slot = limbs.get_mut(i + j)?;
                let prod = a64 * u64::from(b) + u64::from(*slot) + carry;
                *slot = (prod & 0xffff_ffff) as u32;
                carry = prod >> 32;
            }
            let mut k = i + other.limbs.len();
            while carry != 0 {
                let slot = limbs.get_mut(k)?;
                let sum = u64::from(*slot) + carry;
                *slot = (sum & 0xffff_ffff) as u32;
                carry = sum >> 32;
                k += 1;
            }
        }
        let mut out = Self { limbs };
        out.trim();
        (out.limbs.len() <= MAX_LIMBS).then_some(out)
    }

    /// Exact integer division `self / divisor`; returns `None` if `divisor == 0` or remainder != 0.
    fn div_exact(&self, divisor: &Self) -> Option<Self> {
        if divisor.is_zero() {
            return None;
        }
        if self.is_zero() {
            return Some(Self::zero());
        }
        if divisor.is_one() {
            return Some(self.clone());
        }
        if let (Some(a), Some(b)) = (self.as_u128(), divisor.as_u128()) {
            return if a.checked_rem(b)? == 0 {
                Some(Self::from_u128(a.checked_div(b)?))
            } else {
                None
            };
        }
        let max_steps = self.bit_len() + 2;
        let mut rem = self.clone();
        let mut q = Self::zero();
        for _ in 0..max_steps {
            if rem.is_zero() {
                return Some(q);
            }
            if rem.cmp_val(divisor) == Ordering::Less {
                return None;
            }
            let mut shift = rem.bit_len().saturating_sub(divisor.bit_len());
            let mut cand = divisor.shl_bits(shift)?;
            if cand.cmp_val(&rem) == Ordering::Greater {
                shift = shift.checked_sub(1)?;
                cand = divisor.shl_bits(shift)?;
            }
            rem = rem.sub(&cand)?;
            q.set_bit(shift)?;
        }
        None
    }

    /// Binary GCD (Stein's algorithm) for two nonzero odd integers.
    fn gcd_odd(a: &Self, b: &Self) -> Option<Self> {
        if a.is_zero() || b.is_zero() {
            return None;
        }
        if a.is_one() || b.is_one() {
            return Some(Self::one());
        }
        // Euclid on values that fit a machine-wide integer uses exactly the same
        // integer operations, without allocating limb vectors at each Euclidean step.
        if let (Some(mut u), Some(mut v)) = (a.as_u128(), b.as_u128()) {
            while v != 0 {
                let rem = u.checked_rem(v)?;
                u = v;
                v = rem;
            }
            return Some(Self::from_u128(u));
        }
        let mut u = a.clone();
        let mut v = b.clone();
        let max_iters = 2 * (u.bit_len() + v.bit_len() + 2);
        for _ in 0..max_iters {
            match u.cmp_val(&v) {
                Ordering::Equal => return Some(u),
                Ordering::Greater => {
                    u = u.sub(&v)?;
                    let tz = u.trailing_zeros();
                    u = u.shr_bits(tz);
                    if u.is_one() {
                        return Some(u);
                    }
                }
                Ordering::Less => {
                    v = v.sub(&u)?;
                    let tz = v.trailing_zeros();
                    v = v.shr_bits(tz);
                    if v.is_one() {
                        return Some(v);
                    }
                }
            }
        }
        None
    }

    /// Approximate conversion to `f64` using the top 64 bits and shift exponent.
    #[allow(clippy::cast_precision_loss)]
    fn to_f64_with_shift(&self) -> (f64, i32) {
        let bits = self.bit_len();
        if bits == 0 {
            return (0.0, 0);
        }
        if bits <= 64 {
            let lo = u64::from(self.limbs.first().copied().unwrap_or(0));
            let hi = u64::from(self.limbs.get(1).copied().unwrap_or(0));
            return ((lo | (hi << 32)) as f64, 0);
        }
        let shift = bits - 64;
        let top = self.shr_bits(shift);
        let lo = u64::from(top.limbs.first().copied().unwrap_or(0));
        let hi = u64::from(top.limbs.get(1).copied().unwrap_or(0));
        ((lo | (hi << 32)) as f64, shift as i32)
    }
}

/// Exact canonical dyadic rational `(-1)^neg * (num / den) * 2^exp2`.
///
/// Invariant:
/// - `0` is `neg = false, num = 0, den = 1, exp2 = 0`.
/// - Nonzero values have `num > 0` odd, `den > 0` odd, and `gcd(num, den) == 1`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct ExactRat {
    neg: bool,
    num: BigUint,
    den: BigUint,
    exp2: i32,
}

impl ExactRat {
    pub(super) fn zero() -> Self {
        Self {
            neg: false,
            num: BigUint::zero(),
            den: BigUint::one(),
            exp2: 0,
        }
    }

    pub(super) fn one() -> Self {
        Self {
            neg: false,
            num: BigUint::one(),
            den: BigUint::one(),
            exp2: 0,
        }
    }

    pub(super) fn from_u128(v: u128) -> Self {
        if v == 0 {
            return Self::zero();
        }
        let tz = v.trailing_zeros();
        let odd = v >> tz;
        Self {
            neg: false,
            num: BigUint::from_u128(odd),
            den: BigUint::one(),
            exp2: tz as i32,
        }
    }

    /// Exact lossless conversion from any finite IEEE-754 `f64` (including subnormals and
    /// extreme exponents such as `2^±600`). Returns `None` for `NaN` or `±Inf`.
    pub(super) fn from_f64(x: f64) -> Option<Self> {
        if !x.is_finite() {
            return None;
        }
        let bits = x.to_bits();
        if bits.trailing_zeros() >= 63 {
            return Some(Self::zero());
        }
        let neg = (bits >> 63) != 0;
        let biased = ((bits >> 52) & 0x7ff) as i32;
        let frac = bits & 0x000f_ffff_ffff_ffff;
        let (mut sig, mut exp2) = if biased == 0 {
            (frac, -1074_i32)
        } else {
            ((1u64 << 52) | frac, biased - 1075_i32)
        };
        let tz = sig.trailing_zeros();
        sig >>= tz;
        exp2 += tz as i32;
        Some(Self {
            neg,
            num: BigUint::from_u64(sig),
            den: BigUint::one(),
            exp2,
        })
    }

    pub(super) fn is_zero(&self) -> bool {
        self.num.is_zero()
    }

    pub(super) fn signum(&self) -> i8 {
        if self.is_zero() {
            0
        } else if self.neg {
            -1
        } else {
            1
        }
    }

    pub(super) fn neg(&self) -> Self {
        if self.is_zero() {
            Self::zero()
        } else {
            Self {
                neg: !self.neg,
                num: self.num.clone(),
                den: self.den.clone(),
                exp2: self.exp2,
            }
        }
    }

    pub(super) fn abs(&self) -> Self {
        if self.neg {
            self.neg()
        } else {
            self.clone()
        }
    }

    fn canonicalize(neg: bool, mut num: BigUint, mut den: BigUint, mut exp2: i32) -> Option<Self> {
        if den.is_zero() {
            return None;
        }
        if num.is_zero() {
            return Some(Self::zero());
        }
        let tz_n = num.trailing_zeros();
        if tz_n > 0 {
            num = num.shr_bits(tz_n);
            exp2 = exp2.checked_add(i32::try_from(tz_n).ok()?)?;
        }
        let tz_d = den.trailing_zeros();
        if tz_d > 0 {
            den = den.shr_bits(tz_d);
            exp2 = exp2.checked_sub(i32::try_from(tz_d).ok()?)?;
        }
        let g = BigUint::gcd_odd(&num, &den)?;
        if !g.is_one() {
            num = num.div_exact(&g)?;
            den = den.div_exact(&g)?;
        }
        Some(Self {
            neg,
            num,
            den,
            exp2,
        })
    }

    pub(super) fn mul(&self, other: &Self) -> Option<Self> {
        if self.is_zero() || other.is_zero() {
            return Some(Self::zero());
        }
        let neg = self.neg ^ other.neg;
        let exp2 = self.exp2.checked_add(other.exp2)?;
        if self.num.is_one() && self.den.is_one() {
            return Some(Self {
                neg,
                num: other.num.clone(),
                den: other.den.clone(),
                exp2,
            });
        }
        if other.num.is_one() && other.den.is_one() {
            return Some(Self {
                neg,
                num: self.num.clone(),
                den: self.den.clone(),
                exp2,
            });
        }
        let g1 = BigUint::gcd_odd(&self.num, &other.den)?;
        let g2 = BigUint::gcd_odd(&other.num, &self.den)?;
        let n1 = if g1.is_one() {
            self.num.clone()
        } else {
            self.num.div_exact(&g1)?
        };
        let d2 = if g1.is_one() {
            other.den.clone()
        } else {
            other.den.div_exact(&g1)?
        };
        let n2 = if g2.is_one() {
            other.num.clone()
        } else {
            other.num.div_exact(&g2)?
        };
        let d1 = if g2.is_one() {
            self.den.clone()
        } else {
            self.den.div_exact(&g2)?
        };
        let num = n1.mul(&n2)?;
        let den = d1.mul(&d2)?;
        Some(Self {
            neg,
            num,
            den,
            exp2,
        })
    }

    pub(super) fn div(&self, other: &Self) -> Option<Self> {
        if other.is_zero() {
            return None;
        }
        if self.is_zero() {
            return Some(Self::zero());
        }
        let recip = Self {
            neg: other.neg,
            num: other.den.clone(),
            den: other.num.clone(),
            exp2: other.exp2.checked_neg()?,
        };
        self.mul(&recip)
    }

    pub(super) fn add(&self, other: &Self) -> Option<Self> {
        if self.is_zero() {
            return Some(other.clone());
        }
        if other.is_zero() {
            return Some(self.clone());
        }
        let min_exp = self.exp2.min(other.exp2);
        let shift_a = usize::try_from(i64::from(self.exp2) - i64::from(min_exp)).ok()?;
        let shift_b = usize::try_from(i64::from(other.exp2) - i64::from(min_exp)).ok()?;
        let g_den = BigUint::gcd_odd(&self.den, &other.den)?;
        let d1_red = if g_den.is_one() {
            self.den.clone()
        } else {
            self.den.div_exact(&g_den)?
        };
        let d2_red = if g_den.is_one() {
            other.den.clone()
        } else {
            other.den.div_exact(&g_den)?
        };
        let t1 = self.num.mul(&d2_red)?.shl_bits(shift_a)?;
        let t2 = other.num.mul(&d1_red)?.shl_bits(shift_b)?;
        let common_den = self.den.mul(&d2_red)?;
        let (neg, sum) = if self.neg == other.neg {
            (self.neg, t1.add(&t2)?)
        } else {
            match t1.cmp_val(&t2) {
                Ordering::Equal => return Some(Self::zero()),
                Ordering::Greater => (self.neg, t1.sub(&t2)?),
                Ordering::Less => (other.neg, t2.sub(&t1)?),
            }
        };
        Self::canonicalize(neg, sum, common_den, min_exp)
    }

    pub(super) fn sub(&self, other: &Self) -> Option<Self> {
        self.add(&other.neg())
    }

    /// Exact total ordering between two rationals; returns `None` only if limb cap is hit.
    pub(super) fn cmp_val(&self, other: &Self) -> Option<Ordering> {
        match self.signum().cmp(&other.signum()) {
            Ordering::Equal => {}
            ord => return Some(ord),
        }
        if self.is_zero() {
            return Some(Ordering::Equal);
        }
        let lhs = self.num.mul(&other.den)?;
        let rhs = other.num.mul(&self.den)?;
        let lhs_top = i64::try_from(lhs.bit_len()).ok()? + i64::from(self.exp2);
        let rhs_top = i64::try_from(rhs.bit_len()).ok()? + i64::from(other.exp2);
        let mag_ord = match lhs_top.cmp(&rhs_top) {
            Ordering::Equal => {
                let min_exp = self.exp2.min(other.exp2);
                let sa = usize::try_from(i64::from(self.exp2) - i64::from(min_exp)).ok()?;
                let sb = usize::try_from(i64::from(other.exp2) - i64::from(min_exp)).ok()?;
                lhs.shl_bits(sa)?.cmp_val(&rhs.shl_bits(sb)?)
            }
            ord => ord,
        };
        Some(if self.neg { mag_ord.reverse() } else { mag_ord })
    }

    /// Nearest-ish `f64` representation (for emitting `u_grid: Vec<f64>` coordinates after exact
    /// certification; never used inside exact predicates).
    pub(super) fn to_f64_approx(&self) -> f64 {
        if self.is_zero() {
            return 0.0;
        }
        let (nf, ns) = self.num.to_f64_with_shift();
        let (df, ds) = self.den.to_f64_with_shift();
        let ratio = nf / df;
        let total_exp = i64::from(self.exp2) + i64::from(ns) - i64::from(ds);
        let scaled = scale_by_pow2(ratio, total_exp);
        if self.neg {
            -scaled
        } else {
            scaled
        }
    }

    /// Rigorous finite `f64` upper bound `u >= |self|` verified directly inside `ExactRat`
    /// (never underflows to `0.0` for non-zero subnormal rationals, returns `None` on overflow).
    pub(super) fn to_f64_upper_mag(&self) -> Option<f64> {
        if self.is_zero() {
            return Some(0.0);
        }
        let abs_self = self.abs();
        let approx = abs_self.to_f64_approx();
        if !approx.is_finite() {
            return None;
        }
        let mut cand = if approx == 0.0 {
            f64::MIN_POSITIVE
        } else {
            approx
        };
        for _ in 0..8 {
            if !cand.is_finite() {
                return None;
            }
            let r_cand = Self::from_f64(cand)?;
            if abs_self.cmp_val(&r_cand)? != Ordering::Greater {
                return Some(cand);
            }
            cand = if cand < f64::MIN_POSITIVE {
                f64::MIN_POSITIVE
            } else {
                let bumped = cand * (1.0 + 4.0 * f64::EPSILON);
                if bumped > cand {
                    bumped
                } else {
                    cand + f64::MIN_POSITIVE
                }
            };
        }
        None
    }
}

/// Exact power-of-2 scaling in `f64` without `libm::ldexp` (deterministic across targets).
fn scale_by_pow2(mut x: f64, mut exp: i64) -> f64 {
    if x == 0.0 || !x.is_finite() {
        return x;
    }
    while exp > 1023 {
        x *= f64::from_bits(0x7fe0_0000_0000_0000); // 2^1023
        exp -= 1023;
        if !x.is_finite() {
            return x;
        }
    }
    while exp < -1022 {
        x *= f64::from_bits(0x0010_0000_0000_0000); // 2^-1022
        exp += 1022;
        if x == 0.0 {
            return x;
        }
    }
    let factor = f64::from_bits(((exp + 1023) as u64) << 52);
    x * factor
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn bernstein_contact_includes_a_zero_endpoint_and_resists_rescaling() {
        // With the bound subtracted the numerator is 3x(x-1)².
        // Moving the negative coefficient one representable step crosses it.
        for power in [-600, 0, 600] {
            let scale = crate::math::det::powi(2., power);
            let below = f64::from_bits((-scale).to_bits() + 1);
            for (middle, inside) in [(-scale, true), (below, false)] {
                let (a, b, c, d) = (scale, 2. * scale, middle, 4. * scale);
                assert_eq!(cubic_at_least([a, b, c, d], scale), inside);
                assert_eq!(cubic_at_least([d, c, b, a], scale), inside);
            }
        }
        assert!(!cubic_at_least([0., 0., -1., 1.], 0.));
        assert!(!cubic_at_least([1., -1., 0., 0.], 0.));
    }

    #[test]
    fn exact_rat_handles_extreme_gauges_and_tiny_shifts() {
        let big = ExactRat::from_f64(crate::math::det::powi(2.0, 600)).unwrap();
        let small = ExactRat::from_f64(crate::math::det::powi(2.0, -600)).unwrap();
        assert_eq!(big.mul(&small).unwrap(), ExactRat::one());
        assert!(big.sub(&big).unwrap().is_zero());

        let a = ExactRat::from_f64(1000.0).unwrap();
        let shift = crate::math::det::powi(2.0, -38);
        let b = ExactRat::from_f64(1000.0 + shift).unwrap();
        let diff = b.sub(&a).unwrap();
        assert!(!diff.is_zero());
        assert_eq!(diff, ExactRat::from_f64(shift).unwrap());
    }

    #[test]
    fn exact_rat_matches_i128_arithmetic() {
        let vals = [
            0.0,
            1.0,
            -1.0,
            0.5,
            -0.375,
            16384.0,
            1e-10,
            1e10,
            0.3,
            1.0 / 3.0,
        ];
        for &a in &vals {
            let ra = ExactRat::from_f64(a).unwrap();
            assert!((ra.to_f64_approx() - a).abs() <= 1e-15 * a.abs().max(1.0));
            for &b in &vals {
                let rb = ExactRat::from_f64(b).unwrap();
                let sum = ra.add(&rb).unwrap();
                assert_eq!(sum.sub(&rb).unwrap(), ra);
                assert_eq!(ra.add(&rb).unwrap(), rb.add(&ra).unwrap());
                assert_eq!(ra.mul(&rb).unwrap(), rb.mul(&ra).unwrap());
                if !rb.is_zero() {
                    assert_eq!(ra.mul(&rb).unwrap().div(&rb).unwrap(), ra);
                }
                assert_eq!(ra.cmp_val(&rb).unwrap(), a.total_cmp(&b));
            }
        }
    }
}
