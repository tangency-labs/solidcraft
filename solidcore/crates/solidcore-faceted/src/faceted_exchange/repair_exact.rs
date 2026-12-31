//! Exact signs of the small determinants [`super::by_nesting`] reads, over any finite
//! coordinates: for where an expansion cannot be made (a product below the range of exact
//! floating-point arithmetic, as with a subnormal coordinate). Every finite double is a whole
//! multiple of `2^-1074`, so each coordinate is taken as that whole number, and the
//! determinant is summed in integers as wide as it needs: slow, and only asked where the
//! floating-point expansions cannot answer.

use std::cmp::Ordering;

/// A whole number of any size: its sign and its magnitude in 64-bit limbs, least first, with
/// no top limb 0 (so 0 has none, and is not negative).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Wide {
    negative: bool,
    limbs: Vec<u64>,
}

impl Wide {
    /// `x` times `2^1074`, exactly; `None` where `x` is not finite.
    fn of(x: f64) -> Option<Self> {
        if !x.is_finite() {
            return None;
        }
        let bits = x.to_bits();
        let negative = bits >> 63 == 1;
        let exponent = (bits >> 52) & 0x7ff;
        let fraction = bits & ((1u64 << 52) - 1);
        // A subnormal is `fraction 2^-1074`; a normal number `(2^52 + fraction) 2^(e - 1075)`,
        // so `(2^52 + fraction) 2^(e - 1)` once times `2^1074`.
        let (mantissa, shift) = if exponent == 0 {
            (fraction, 0)
        } else {
            (fraction | (1u64 << 52), exponent.saturating_sub(1))
        };
        let at = usize::try_from(shift >> 6).ok()?;
        let low = shift & 63;
        let mut limbs = vec![0u64; at.saturating_add(2)];
        if let Some(slot) = limbs.get_mut(at) {
            *slot = mantissa << low;
        }
        if low > 0 {
            if let Some(slot) = limbs.get_mut(at.saturating_add(1)) {
                *slot = mantissa >> (64 - low);
            }
        }
        Some(Self { negative, limbs }.trimmed())
    }

    /// The power of two `x` is a whole multiple of, counted from `2^-1074`: the largest one.
    /// `None` for 0, which is a multiple of any, and where `x` is not finite.
    pub(crate) fn step(x: f64) -> Option<u64> {
        let (mantissa, shift) = parts(x)?;
        (mantissa != 0).then(|| shift.saturating_add(u64::from(mantissa.trailing_zeros())))
    }

    /// `x` as a multiple of the power of two `step` stands for, exactly. `step` is no more than
    /// `x`'s own [`Wide::step`].
    pub(crate) fn in_steps(x: f64, step: u64) -> Option<Self> {
        let (mantissa, shift) = parts(x)?;
        if mantissa == 0 {
            return Some(Self {
                negative: false,
                limbs: Vec::new(),
            });
        }
        let zeros = mantissa.trailing_zeros();
        let mantissa = mantissa >> zeros;
        let shift = shift.saturating_add(u64::from(zeros)).checked_sub(step)?;
        let low = shift & 63;
        let mut limbs = vec![0u64; usize::try_from(shift >> 6).ok()?];
        limbs.push(mantissa << low);
        if low > 0 {
            limbs.push(mantissa >> (64 - low));
        }
        let negative = x < 0.0;
        Some(Self { negative, limbs }.trimmed())
    }

    /// 1.
    pub(crate) fn one() -> Self {
        Self {
            negative: false,
            limbs: vec![1],
        }
    }

    /// The number without its sign.
    pub(crate) fn size(&self) -> Self {
        Self {
            negative: false,
            limbs: self.limbs.clone(),
        }
    }

    /// `self / over` steps as a double, off by a few of its last digits at most; `None` where
    /// that is not a finite number.
    pub(crate) fn over(&self, over: &Self, step: u64) -> Option<f64> {
        if self.limbs.is_empty() {
            return Some(0.0);
        }
        let ((a, i), (b, j)) = (self.leading()?, over.leading()?);
        let mut power = i - j + i64::try_from(step).ok()? - 1074;
        let mut value = if self.negative { -(a / b) } else { a / b };
        while power != 0 {
            let part = power.clamp(-1000, 1000);
            value *= f64::from_bits(u64::try_from(part + 1023).ok()? << 52);
            power -= part;
        }
        value.is_finite().then_some(value)
    }

    /// The top 64 bits, and the power of two they count.
    fn leading(&self) -> Option<(f64, i64)> {
        let top = *self.limbs.last()?;
        let next = self.limbs.iter().rev().nth(1).copied().unwrap_or(0);
        let gap = top.leading_zeros();
        let bits = if gap == 0 {
            top
        } else {
            (top << gap) | (next >> (64 - gap))
        };
        let limbs = i64::try_from(self.limbs.len()).ok()?;
        Some((bits as f64, (limbs - 1) * 64 - i64::from(gap)))
    }

    /// The same number with no top limb 0.
    fn trimmed(mut self) -> Self {
        while self.limbs.last() == Some(&0) {
            self.limbs.pop();
        }
        if self.limbs.is_empty() {
            self.negative = false;
        }
        self
    }

    /// `1`, `-1` or `0`.
    pub(crate) fn sign(&self) -> i32 {
        if self.limbs.is_empty() {
            0
        } else if self.negative {
            -1
        } else {
            1
        }
    }

    pub(crate) fn plus(&self, other: &Self) -> Self {
        if self.negative == other.negative {
            return Self {
                negative: self.negative,
                limbs: add(&self.limbs, &other.limbs),
            }
            .trimmed();
        }
        match compare(&self.limbs, &other.limbs) {
            Ordering::Less => Self {
                negative: other.negative,
                limbs: subtract(&other.limbs, &self.limbs),
            },
            _ => Self {
                negative: self.negative,
                limbs: subtract(&self.limbs, &other.limbs),
            },
        }
        .trimmed()
    }

    pub(crate) fn minus(&self, other: &Self) -> Self {
        let mut negated = other.clone();
        if !negated.limbs.is_empty() {
            negated.negative = !negated.negative;
        }
        self.plus(&negated)
    }

    pub(crate) fn times(&self, other: &Self) -> Self {
        Self {
            negative: self.negative != other.negative,
            limbs: multiply(&self.limbs, &other.limbs),
        }
        .trimmed()
    }
}

/// `x` without its sign as a mantissa and the power of two it counts, from `2^-1074`.
fn parts(x: f64) -> Option<(u64, u64)> {
    let exponent = (x.to_bits() >> 52) & 0x7ff;
    let fraction = x.to_bits() & ((1u64 << 52) - 1);
    x.is_finite().then_some(if exponent == 0 {
        (fraction, 0)
    } else {
        (fraction | (1u64 << 52), exponent.saturating_sub(1))
    })
}

/// `a + b`, magnitudes.
fn add(a: &[u64], b: &[u64]) -> Vec<u64> {
    let mut out = Vec::new();
    let mut carry = 0u128;
    for i in 0..a.len().max(b.len()) {
        let sum = u128::from(a.get(i).copied().unwrap_or(0))
            + u128::from(b.get(i).copied().unwrap_or(0))
            + carry;
        out.push(sum as u64);
        carry = sum >> 64;
    }
    if carry > 0 {
        out.push(carry as u64);
    }
    out
}

/// `a - b`, magnitudes, `a` no smaller than `b`.
fn subtract(a: &[u64], b: &[u64]) -> Vec<u64> {
    let mut out = Vec::new();
    let mut borrow = 0i128;
    for (i, x) in a.iter().enumerate() {
        let mut d = i128::from(*x) - i128::from(b.get(i).copied().unwrap_or(0)) - borrow;
        borrow = 0;
        if d < 0 {
            d += 1i128 << 64;
            borrow = 1;
        }
        out.push(d as u64);
    }
    out
}

/// `a b`, magnitudes.
fn multiply(a: &[u64], b: &[u64]) -> Vec<u64> {
    let mut out = vec![0u64; a.len().saturating_add(b.len())];
    for (i, x) in a.iter().enumerate() {
        let mut carry = 0u128;
        for (j, y) in b.iter().enumerate() {
            if let Some(slot) = out.get_mut(i.saturating_add(j)) {
                let t = u128::from(*slot) + u128::from(*x) * u128::from(*y) + carry;
                *slot = t as u64;
                carry = t >> 64;
            }
        }
        let mut k = i.saturating_add(b.len());
        while carry > 0 {
            let Some(slot) = out.get_mut(k) else {
                break;
            };
            let t = u128::from(*slot) + carry;
            *slot = t as u64;
            carry = t >> 64;
            k = k.saturating_add(1);
        }
    }
    out
}

/// Which magnitude is larger (neither with a top limb 0).
fn compare(a: &[u64], b: &[u64]) -> Ordering {
    a.len()
        .cmp(&b.len())
        .then_with(|| a.iter().rev().cmp(b.iter().rev()))
}

/// The sign of `(a - c) × (b - c)`, the turn from `a` to `b` to `c`, exactly; `None` where a
/// coordinate is not finite.
pub(super) fn turn(a: [f64; 2], b: [f64; 2], c: [f64; 2]) -> Option<i32> {
    let [ax, ay, bx, by, cx, cy] = [a[0], a[1], b[0], b[1], c[0], c[1]].map(Wide::of);
    let (ax, ay, bx, by, cx, cy) = (ax?, ay?, bx?, by?, cx?, cy?);
    let (ux, uy, vx, vy) = (ax.minus(&cx), ay.minus(&cy), bx.minus(&cx), by.minus(&cy));
    Some(ux.times(&vy).minus(&uy.times(&vx)).sign())
}

/// The sign of `det(a - d, b - d, c - d)`, exactly; `None` where a coordinate is not finite.
pub(super) fn volume(a: [f64; 3], b: [f64; 3], c: [f64; 3], d: [f64; 3]) -> Option<i32> {
    let wide = |p: [f64; 3]| -> Option<[Wide; 3]> {
        let [x, y, z] = p.map(Wide::of);
        Some([x?, y?, z?])
    };
    let [dx, dy, dz] = wide(d)?;
    let less = |p: [f64; 3]| -> Option<[Wide; 3]> {
        let [x, y, z] = wide(p)?;
        Some([x.minus(&dx), y.minus(&dy), z.minus(&dz)])
    };
    let ([ux, uy, uz], [vx, vy, vz], [wx, wy, wz]) = (less(a)?, less(b)?, less(c)?);
    let first = ux.times(&vy.times(&wz).minus(&vz.times(&wy)));
    let second = uy.times(&vx.times(&wz).minus(&vz.times(&wx)));
    let third = uz.times(&vx.times(&wy).minus(&vy.times(&wx)));
    Some(first.minus(&second).plus(&third).sign())
}
