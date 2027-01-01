//! Conservative range checks for every intermediate. Split the declared
//! parameter box iteratively. Never treat exhaustion as a proof.

use super::{Error, Law, Reason, Value};
use crate::interval::Ivl as I;

/// A failed check with coordinates followed by parameters in input order.
#[derive(Debug)]
pub enum ValidationError {
    /// An actual point evaluation failed inside the requested ranges.
    Invalid(Error, Vec<f64>),
    /// The remaining box could not be enclosed within the work limit.
    Unresolved(Error, Vec<I>),
}

impl<const D: usize, const N: usize> Law<'_, D, N> {
    /// Enclose a subdomain with the current bindings. An inconclusive
    /// operation can be retried over smaller subdomains.
    pub fn bounds(&self, cell: [[f64; 2]; D]) -> Result<[I; N], Error> {
        for (i, ([a, b], [lo, hi])) in cell.into_iter().zip(self.domain).enumerate() {
            if !(lo <= a && a <= b && b <= hi) {
                return Err(Error::Domain(i));
            }
        }
        self.evaluate(
            cell.map(|[a, b]| I::new(a, b)),
            |i| self.parameters.get(i).map(|p| p.value.into()),
            false,
        )
    }

    /// Check real-valued expression domains over *all* permitted edits.
    /// This is a prerequisite for fitting, not a regularity or fit proof.
    /// At most 511 boxes and three witness probes per inconclusive box.
    pub fn validate_ranges(&self) -> Result<(), ValidationError> {
        self.validate_for(false)
    }

    pub(super) fn validate_for(&self, smooth: bool) -> Result<(), ValidationError> {
        let ranges: Vec<_> = self
            .domain
            .iter()
            .copied()
            .chain(self.parameters.iter().map(|p| p.bounds))
            .map(|[a, b]| I::new(a, b))
            .collect();
        let mut pending = vec![(ranges, 0)];
        let mut remaining = 511;
        while let Some((mut cell, depth)) = pending.pop() {
            let Some((axes, params)) = cell.split_first_chunk::<D>() else {
                return Err(ValidationError::Unresolved(Error::Dimension, cell));
            };
            let check = self.evaluate(*axes, |i| params.get(i).copied(), smooth);
            remaining -= 1;
            let Err(error) = check else { continue };
            // A point may disprove safety. Acceptance only uses interval checks.
            for pick in [lower, upper, middle] {
                if let Err(err) =
                    self.evaluate(axes.map(pick), |i| params.get(i).copied().map(pick), smooth)
                {
                    return Err(ValidationError::Invalid(
                        err,
                        cell.into_iter().map(pick).collect(),
                    ));
                }
            }
            if remaining < pending.len() + 2 || depth >= 24 {
                return Err(ValidationError::Unresolved(error, cell));
            }
            let split = cell
                .iter()
                .enumerate()
                .filter(|(_, x)| x.lo < middle(**x) && middle(**x) < x.hi)
                .max_by(|(_, a), (_, b)| (a.hi - a.lo).total_cmp(&(b.hi - b.lo)));
            let Some((index, &range)) = split else {
                return Err(ValidationError::Unresolved(error, cell));
            };
            let mut right = cell.clone();
            let (Some(a), Some(b)) = (cell.get_mut(index), right.get_mut(index)) else {
                return Err(ValidationError::Unresolved(error, cell));
            };
            a.hi = middle(range);
            b.lo = a.hi;
            pending.push((right, depth + 1));
            pending.push((cell, depth + 1));
        }
        Ok(())
    }
}
fn lower(x: I) -> f64 {
    x.lo
}
fn upper(x: I) -> f64 {
    x.hi
}
fn middle(x: I) -> f64 {
    x.lo.midpoint(x.hi)
}

impl Value for I {
    fn valid(self) -> bool {
        self.is_finite()
    }
    fn ln_value(self) -> Result<Self, Reason> {
        if self.hi <= 0. {
            return Err(Reason::LogDomain);
        }
        if self.lo <= 0. {
            return Err(Reason::Unresolved);
        }
        Ok(I::new(log_endpoint(self.lo).lo, log_endpoint(self.hi).hi))
    }
    fn sqrt_value(self, smooth: bool) -> Result<Self, Reason> {
        // sqrt_ulp encloses only the nonnegative part. Never silently
        // discard a possibly negative part of the declared domain.
        if self.hi < 0. || (smooth && self.hi == 0.) {
            return Err(Reason::SqrtDomain);
        }
        if self.lo < 0. || (smooth && self.lo == 0.) {
            return Err(Reason::Unresolved);
        }
        Ok(self.sqrt_ulp())
    }
    fn exp_value(self) -> Result<Self, Reason> {
        let y = I::new(exp_endpoint(self.lo)?.lo, exp_endpoint(self.hi)?.hi);
        if !y.is_positive() || !y.is_finite() {
            return Err(Reason::Unresolved);
        }
        Ok(y)
    }
}

// frexp extracts an exact binary mantissa and power even for subnormals.
// For 1 <= m <= 2, z = (m-1)/(m+1) is in [0,1/3]. The tail after z^39 in
// 2 atanh(z) is at most 2*(1/3)^41 / (41*(1-1/9)) < 2e-21.
fn log_endpoint(x: f64) -> I {
    fn reduced(m: f64) -> I {
        let m = I::from(m);
        let one = I::from(1.);
        let z = (m - one) / (m + one);
        let z2 = z.square();
        let sum = (0..20).rev().fold(I::from(0.), |s, k| {
            s * z2 + one / I::from(f64::from(2 * k + 1))
        });
        I::from(2.) * z * sum + I::new(0., 2e-21)
    }
    if x == 1. {
        return I::from(0.);
    }
    let (m, e) = libm::frexp(x);
    reduced(2. * m) + I::from(f64::from(e - 1)) * reduced(2.)
}

// Halving by exact powers of two reduces |x| below one. Taylor's
// remainder through degree 20 is at most e / 21! < 6e-20 there.
// Repeated interval squaring encloses undoing the range reduction.
fn exp_endpoint(x: f64) -> Result<I, Reason> {
    if x.abs() > 1024. {
        return Err(Reason::Numeric);
    }
    if x == 0. {
        return Ok(I::from(1.));
    }
    let mut a = I::from(x);
    let mut halves = 0;
    while a.mag() > 1. {
        a = a * I::from(0.5);
        halves += 1;
    }
    let one = I::from(1.);
    let mut y = (1..=20)
        .rev()
        .fold(one, |s, k| one + a * s / I::from(f64::from(k)))
        + I::new(-6e-20, 6e-20);
    for _ in 0..halves {
        y = y.square();
    }
    Ok(y)
}
