//! Sines and cosines of quarter turns, enclosed with their rounding and truncation errors.
//!
//! An angle is given as `t` quarter turns (`t pi / 2` radians). It is reduced to `k + r` with
//! `k` the integer nearest `t`, so `|r| <= 1/2` and `|r pi / 2| <= pi / 4`. The sine and cosine of
//! `r pi / 2` are their Taylor polynomials through degree 20, evaluated in rounded intervals with
//! coefficients enclosed the same way, plus the remainder. Every derivative of a sine or cosine is at
//! most 1, so Lagrange's form bounds the remainder by the first term left out (`|x|^21 / 21! < 1e-21`
//! for the sine here). A quarter
//! turn `k` then swaps and negates them. No platform maths library is called, so the enclosure is
//! the same on every machine.

use solidcraft_math::interval::{Ivl, round_down, round_up};

/// Terms of each series.
const TERMS: usize = 10;

/// The largest `|t|` reduced: the integer part of a larger `t` would leave `r` with few bits.
pub(crate) const LARGEST_TURNS: f64 = 1_099_511_627_776.0;

/// The enclosed series coefficients: `1/(2n+1)!` for the sine and `1/(2n)!` for the cosine.
#[derive(Clone, Debug)]
pub(crate) struct Series {
    sine: [Ivl; TERMS],
    cosine: [Ivl; TERMS],
    half_pi: Ivl,
}

impl Series {
    pub(crate) fn new() -> Self {
        let mut sine = [Ivl::from(1.0); TERMS];
        let mut cosine = [Ivl::from(1.0); TERMS];
        let (mut s, mut c) = (Ivl::from(1.0), Ivl::from(1.0));
        for n in 1..TERMS {
            #[allow(clippy::cast_precision_loss)]
            let m = (2 * n) as f64;
            c = c / Ivl::from((m - 1.0) * m);
            s = s / Ivl::from(m * (m + 1.0));
            if let (Some(sn), Some(cn)) = (sine.get_mut(n), cosine.get_mut(n)) {
                *sn = s;
                *cn = c;
            }
        }
        // FRAC_PI_2 is the double nearest pi / 2, so one rounding step either way holds it.
        let half_pi = Ivl::new(round_down(std::f64::consts::FRAC_PI_2), round_up(std::f64::consts::FRAC_PI_2));
        Self { sine, cosine, half_pi }
    }

    /// The sine and cosine of `t` quarter turns, `t` an enclosure of the angle. `None` when `t` is
    /// not finite or larger than [`LARGEST_TURNS`].
    pub(crate) fn sin_cos(&self, t: Ivl) -> Option<(Ivl, Ivl)> {
        if !(t.is_finite() && t.mag() <= LARGEST_TURNS) {
            return None;
        }
        let k = t.mid().round();
        let x = (t - Ivl::from(k)) * self.half_pi;
        let x2 = x * x;
        let tail = |degree: i32, coefficient: Ivl| {
            // |x|^degree times the next coefficient bounds the truncation.
            let m = Ivl::new(0.0, x.mag());
            let mut power = Ivl::from(1.0);
            for _ in 0..degree {
                power = power * m;
            }
            let bound = (power * coefficient).hi;
            Ivl::new(-bound, bound)
        };
        let mut s = Ivl::from(0.0);
        let mut c = Ivl::from(0.0);
        for n in (0..TERMS).rev() {
            let sign = if n % 2 == 0 { 1.0 } else { -1.0 };
            let (sn, cn) = (self.sine.get(n).copied()?, self.cosine.get(n).copied()?);
            s = s * x2 + sn * Ivl::from(sign);
            c = c * x2 + cn * Ivl::from(sign);
        }
        let s_last = self.sine.get(TERMS - 1).copied()?;
        let c_last = self.cosine.get(TERMS - 1).copied()?;
        // The next coefficients: 1/(2N+1)! = s_last / ((2N)(2N+1)), 1/(2N)! = c_last / ((2N-1)(2N)).
        #[allow(clippy::cast_precision_loss)]
        let m = (2 * TERMS) as f64;
        let s_next = s_last / Ivl::from(m * (m + 1.0));
        let c_next = c_last / Ivl::from((m - 1.0) * m);
        #[allow(clippy::cast_possible_truncation)]
        let degree = (2 * TERMS) as i32;
        let sin = s * x + tail(degree + 1, s_next);
        let cos = c + tail(degree, c_next);
        let neg = |v: Ivl| Ivl::new(-v.hi, -v.lo);
        // |k| <= LARGEST_TURNS + 1, well inside an i64.
        #[allow(clippy::cast_possible_truncation)]
        let k = k as i64;
        Some(match k.rem_euclid(4) {
            0 => (sin, cos),
            1 => (cos, neg(sin)),
            2 => (neg(sin), neg(cos)),
            _ => (neg(cos), sin),
        })
    }

    /// The exact sine and cosine of `k` quarter turns.
    pub(crate) fn quarter(k: i64) -> (f64, f64) {
        match k.rem_euclid(4) {
            0 => (0.0, 1.0),
            1 => (1.0, 0.0),
            2 => (0.0, -1.0),
            _ => (-1.0, 0.0),
        }
    }
}
