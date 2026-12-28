//! An expression worked out over a whole range of a variable at once: interval arithmetic over
//! the same grammar as [`super::Value`]. Every value the expression takes while the variable is
//! in its range lies in the answer, which may be wider than it has to be and gets tight as the
//! range shrinks. A sampled check can step over a narrow bump; this cannot (#10404).

use cad_geom::det::DetMath;
use cad_geom::interval::Interval;
use std::f64::consts::{FRAC_PI_2, PI};

use super::{Defaults, Dims, Number, Value, call, scale_bare};
use crate::DocError;

type Result<T> = std::result::Result<T, DocError>;

/// The values an expression can take: from `lo` to `hi`, both of the same unit. Without bounds
/// where it may be infinite.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spread {
    pub lo: Value,
    pub hi: Value,
    /// The expression may be undefined somewhere in the range (the root of a number that may be
    /// below 0). The bounds hold for its values where it is defined.
    pub gaps: bool,
}

impl From<Value> for Spread {
    fn from(v: Value) -> Self {
        Spread { lo: v, hi: v, gaps: false }
    }
}

impl Spread {
    /// The values between `a` and `b`, which have the same unit.
    pub fn between(a: Value, b: Value) -> Self {
        Self::of(a.v.min(b.v), a.v.max(b.v), a.dims())
    }

    /// One value, not a range.
    fn point(self) -> Option<Value> {
        (self.lo.v == self.hi.v && !self.gaps).then_some(self.lo)
    }

    fn dims(self) -> Dims {
        self.lo.dims()
    }

    fn finite(self) -> bool {
        self.lo.v.is_finite() && self.hi.v.is_finite()
    }

    fn holds(self, x: f64) -> bool {
        self.lo.v <= x && x <= self.hi.v
    }

    /// What nothing is known of but its unit: where a divisor may be 0, say.
    fn no_bounds(dims: Dims) -> Self {
        Self::of(f64::NEG_INFINITY, f64::INFINITY, dims).with_gaps(true)
    }

    fn with_gaps(self, gaps: bool) -> Self {
        Spread { gaps: self.gaps || gaps, ..self }
    }

    fn interval((lo, hi): (f64, f64)) -> Interval {
        Interval { lo, hi }
    }

    fn from_interval(i: Interval, dims: Dims) -> Self {
        if i.is_finite() { Self::of(i.lo, i.hi, dims) } else { Self::no_bounds(dims) }
    }

    fn of(lo: f64, hi: f64, dims: Dims) -> Self {
        Spread { lo: Value::with_dims(lo, dims), hi: Value::with_dims(hi, dims), gaps: false }
    }

    /// The range that holds all of `xs`, a hair wider than the rounding of the arithmetic.
    fn hull(xs: &[f64], dims: Dims) -> Self {
        if xs.is_empty() || xs.iter().any(|x| x.is_nan()) {
            return Self::no_bounds(dims);
        }
        let (lo, hi) = xs.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), x| (lo.min(*x), hi.max(*x)));
        let hair = |x: f64| if x.is_finite() { x.abs() * 1e-14 } else { 0.0 };
        Self::of(lo - hair(lo), hi + hair(hi), dims)
    }

    /// Both ends in the unit of `dims`, as [`scale_bare`] reads a bare number beside it.
    fn beside(self, dims: Dims, d: Defaults) -> Result<(f64, f64)> {
        let end = |v: Value| if v.v.is_finite() { scale_bare(v, dims, d) } else { Ok(v.v) };
        Ok((end(self.lo)?, end(self.hi)?))
    }

    /// `f` at both ends, for a function that only rises or only falls between them. `dims`: the
    /// unit of its result, for an argument without bounds.
    fn ends(self, f: &str, d: Defaults) -> Result<Self> {
        let (a, b) = (call(f, &[self.lo], d)?, call(f, &[self.hi], d)?);
        Ok(Self::hull(&[a.v, b.v], a.dims()).with_gaps(self.gaps))
    }

    /// The part of the range from `lo` to `hi`, where a function is defined: with gaps when there
    /// is another.
    fn clamped(self, lo: f64, hi: f64) -> Self {
        Self::of(self.lo.v.clamp(lo, hi), self.hi.v.clamp(lo, hi), self.dims()).with_gaps(self.lo.v < lo || self.hi.v > hi)
    }

    /// Does the range hold `at` plus a whole number of `period`s?
    fn holds_every(lo: f64, hi: f64, at: f64, period: f64) -> bool {
        // A hair to either side counts too: a wider answer is never wrong.
        let hair = 1e-12 * (1.0 + lo.abs().max(hi.abs()));
        ((hi + hair - at) / period).floor() >= ((lo - hair - at) / period).ceil()
    }

    /// The sine of an angle in radians.
    fn sine(lo: f64, hi: f64) -> Self {
        if !(lo.is_finite() && hi.is_finite()) || hi - lo >= 2.0 * PI || lo.abs().max(hi.abs()) > 1e9 {
            return Self::of(-1.0, 1.0, [0; 3]);
        }
        let mut out = Self::hull(&[lo.det_sin(), hi.det_sin()], [0; 3]);
        // An angle a rounding off a half turn is one ([`super::quarter_turns`]), and its sine 0.
        if Self::holds_every(lo, hi, 0.0, PI) {
            (out.lo.v, out.hi.v) = (out.lo.v.min(0.0), out.hi.v.max(0.0));
        }
        if Self::holds_every(lo, hi, FRAC_PI_2, 2.0 * PI) {
            out.hi.v = 1.0;
        }
        if Self::holds_every(lo, hi, -FRAC_PI_2, 2.0 * PI) {
            out.lo.v = -1.0;
        }
        out
    }
}

impl Number for Spread {
    fn dims(&self) -> Dims {
        self.lo.dims()
    }

    fn neg(self) -> Self {
        Self::of(-self.hi.v, -self.lo.v, self.dims()).with_gaps(self.gaps)
    }

    fn plus_inches(self, inches: Self) -> Self {
        Self::of(self.lo.v + inches.lo.v, self.hi.v + inches.hi.v, self.dims()).with_gaps(self.gaps || inches.gaps)
    }

    fn add(self, b: Self, sub: bool, d: Defaults) -> Result<Self> {
        // The unit of the sum, and the refusal of two units that do not add up.
        let unit = super::add(Value { v: 1.0, ..self.lo }, Value { v: 1.0, ..b.lo }, sub, d)?.dims();
        if let (Some(a), Some(b)) = (self.point(), b.point()) {
            return Ok(super::add(a, b, sub, d)?.into());
        }
        let gaps = self.gaps || b.gaps;
        let (a, b) = (self.beside(unit, d)?, b.beside(unit, d)?);
        let (a, b) = (Self::interval(a), Self::interval(b));
        Ok(Self::from_interval(if sub { a.sub(b) } else { a.add(b) }, unit).with_gaps(gaps))
    }

    fn mul(self, b: Self, div: bool) -> Result<Self> {
        if let (Some(a), Some(b)) = (self.point(), b.point()) {
            return Ok(super::mul(a, b, div)?.into());
        }
        let unit = super::mul(Value { v: 1.0, ..self.lo }, Value { v: 1.0, ..b.lo }, div)?.dims();
        let (x, y) = (Self::interval((self.lo.v, self.hi.v)), Self::interval((b.lo.v, b.hi.v)));
        // Without bounds when the divisor may be 0.
        Ok(Self::from_interval(if div { x.div(y) } else { x.mul(y) }, unit).with_gaps(self.gaps || b.gaps))
    }

    fn modulo(self, b: Self, d: Defaults) -> Result<Self> {
        if let (Some(a), Some(b)) = (self.point(), b.point()) {
            return Ok(super::modulo(a, b, d)?.into());
        }
        let unit = super::modulo(Value { v: 1.0, ..self.lo }, Value { v: 1.0, ..b.lo }, d)?.dims();
        let ((lo, hi), by) = (self.beside(unit, d)?, b.beside(unit, d)?);
        if b.holds(0.0) {
            return Ok(Self::no_bounds(unit));
        }
        let gaps = self.gaps || b.gaps;
        let most = by.0.abs().max(by.1.abs());
        if by.0 == by.1 && most > 0.0 {
            let (first, last) = ((lo / most).floor(), (hi / most).floor());
            let hair = 1e-12 * (1.0 + (lo / most).abs().max((hi / most).abs()));
            if first == last && lo / most - first > hair && last + 1.0 - hi / most > hair {
                return Ok(Self::hull(&[lo.rem_euclid(most), hi.rem_euclid(most)], unit).with_gaps(gaps));
            }
        }
        // A remainder is never negative and never past what it is a remainder of.
        Ok(Self::of(0.0, most, unit).with_gaps(gaps))
    }

    fn pow(self, e: Self) -> Result<Self> {
        let Some(n) = e.point() else {
            // An exponent that changes: the logarithm's way, for a positive base.
            let unit = super::pow(Value { v: 1.0, ..self.lo }, Value { v: 0.5, ..e.lo })?.dims();
            if !(self.lo.v > 0.0 && self.finite() && e.finite()) {
                return Ok(Self::no_bounds(unit));
            }
            let of = |a: Value, b: Value| a.v.det_powf(b.v);
            return Ok(Self::hull(&[of(self.lo, e.lo), of(self.lo, e.hi), of(self.hi, e.lo), of(self.hi, e.hi)], unit).with_gaps(self.gaps || e.gaps));
        };
        if let Some(base) = self.point() {
            return Ok(super::pow(base, n)?.into());
        }
        let unit = super::pow(Value { v: 1.0, ..self.lo }, n)?.dims();
        let whole = n.v == n.v.round();
        if !self.finite() || (n.v < 0.0 && self.holds(0.0)) || (!whole && self.hi.v < 0.0) {
            return Ok(Self::no_bounds(unit));
        }
        // A power that is not whole is defined from 0 up only.
        let lo = if whole { self.lo.v } else { self.lo.v.max(0.0) };
        let mut out = Self::hull(&[lo.det_powf(n.v), self.hi.v.det_powf(n.v)], unit);
        if self.holds(0.0) && n.v > 0.0 {
            out = Self::of(out.lo.v.min(0.0), out.hi.v.max(0.0), unit);
        }
        Ok(out.with_gaps(self.gaps || (!whole && self.lo.v < 0.0)))
    }

    fn call(f: &str, args: &[Self], d: Defaults) -> Result<Self> {
        let points: Option<Vec<Value>> = args.iter().map(|a| a.point()).collect();
        if let Some(points) = points {
            return Ok(call(f, &points, d)?.into());
        }
        // What `f` gives for arguments of these units, and its refusals: 1 is in the domain of
        // every function but `atanh`, whose result has no unit.
        let unit = if f == "atanh" { [0; 3] } else { call(f, &args.iter().map(|a| Value { v: 1.0, ..a.lo }).collect::<Vec<_>>(), d)?.dims() };
        let bounded = args.iter().all(|a| a.finite());
        let ends = |a: &Self| if bounded { a.ends(f, d) } else { Ok(Self::no_bounds(unit)) };
        let radians = |a: &Self| if a.lo.unitless() { (a.lo.v * d.ang, a.hi.v * d.ang) } else { (a.lo.v, a.hi.v) };
        let out = match (f, args) {
            ("sin", [a]) => {
                let (lo, hi) = radians(a);
                Self::sine(lo, hi)
            }
            ("cos", [a]) => {
                let (lo, hi) = radians(a);
                Self::sine(lo + FRAC_PI_2, hi + FRAC_PI_2)
            }
            ("tan", [a]) => {
                let (lo, hi) = radians(a);
                if !bounded || lo.abs().max(hi.abs()) > 1e9 || Self::holds_every(lo, hi, FRAC_PI_2, PI) { Self::no_bounds(unit) } else { ends(a)? }
            }
            ("asin" | "acos", [a]) if a.lo.v <= 1.0 && a.hi.v >= -1.0 => a.clamped(-1.0, 1.0).ends(f, d)?,
            ("acosh", [a]) if a.hi.v >= 1.0 && bounded => a.clamped(1.0, f64::MAX).ends(f, d)?,
            ("atanh", [a]) if a.lo.v > -1.0 && a.hi.v < 1.0 => a.ends(f, d)?,
            ("ln" | "log" | "log10", [a]) if a.lo.v > 0.0 => ends(a)?,
            ("sqrt", [a]) if a.hi.v >= 0.0 && bounded => a.clamped(0.0, f64::MAX).ends(f, d)?,
            ("atan" | "sinh" | "tanh" | "asinh" | "exp" | "sign" | "floor" | "ceil" | "round" | "trunc", [a]) => ends(a)?,
            // Even functions, least at 0.
            ("abs" | "cosh", [a]) => {
                let mut out = ends(a)?;
                if a.holds(0.0) && bounded {
                    out.lo.v = if f == "abs" { 0.0 } else { 1.0 };
                }
                out
            }
            ("hypot", [a, b]) if bounded => {
                let size = |a: (f64, f64)| {
                    let near = if a.0 <= 0.0 && a.1 >= 0.0 { 0.0 } else { a.0.abs().min(a.1.abs()) };
                    (near, a.0.abs().max(a.1.abs()))
                };
                let (a, b) = (size(a.beside(unit, d)?), size(b.beside(unit, d)?));
                Self::hull(&[a.0.det_hypot(b.0), a.1.det_hypot(b.1)], unit)
            }
            ("atan2", [y, x]) if bounded => {
                let common = super::add(Value { v: 1.0, ..y.lo }, Value { v: 1.0, ..x.lo }, false, d)?.dims();
                let (y, x) = (y.beside(common, d)?, x.beside(common, d)?);
                // Without the origin and the cut along the negative x axis, the angle is extreme
                // at the corners of the box.
                if x.0 > 0.0 || y.0 > 0.0 || y.1 < 0.0 {
                    Self::hull(&[y.0.det_atan2(x.0), y.0.det_atan2(x.1), y.1.det_atan2(x.0), y.1.det_atan2(x.1)], unit)
                } else {
                    Self::of(-PI, PI, unit)
                }
            }
            ("pow", [a, b]) => a.pow(*b)?,
            ("mod", [a, b]) => a.modulo(*b, d)?,
            ("min" | "max", [first, rest @ ..]) => {
                let mut acc = first.beside(unit, d)?;
                for a in rest {
                    let a = a.beside(unit, d)?;
                    acc = if f == "min" { (acc.0.min(a.0), acc.1.min(a.1)) } else { (acc.0.max(a.0), acc.1.max(a.1)) };
                }
                Self::of(acc.0, acc.1, unit)
            }
            ("if", [c, then, otherwise]) => {
                let (x, y) = (then.beside(unit, d)?, otherwise.beside(unit, d)?);
                match c.point() {
                    Some(c) if c.v == 0.0 => Self::of(y.0, y.1, unit),
                    _ if !c.holds(0.0) => Self::of(x.0, x.1, unit),
                    _ => Self::of(x.0.min(y.0), x.1.max(y.1), unit),
                }
            }
            // Each holds or not wherever it is asked; it is one of the two for sure when its
            // answer is the same with the sides as near and as far apart as they get.
            ("lt" | "le" | "gt" | "ge", [a, b]) if bounded => {
                let (p, q) = (call(f, &[a.lo, b.hi], d)?.v, call(f, &[a.hi, b.lo], d)?.v);
                Self::of(p.min(q), p.max(q), unit)
            }
            ("lt" | "le" | "gt" | "ge" | "eq" | "ne", _) => Self::of(0.0, 1.0, unit),
            _ => Self::no_bounds(unit),
        };
        // Every argument is worked out, also the one an `if` leaves.
        Ok(out.with_gaps(args.iter().any(|a| a.gaps)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::expr::{eval_spread, eval_with_defaults};

    /// Everything a formula takes over a range is in its spread: 40 places in each of many
    /// ranges, wide and narrow, for every function and operator, with units and without.
    #[test]
    fn a_spread_holds_every_value_of_its_range() {
        let d = Defaults::default();
        let formulas = [
            "x",
            "-x",
            "x + 2",
            "3 - x",
            "x * x",
            "x * (x - 3)",
            "x / 4",
            "4 / x",
            "1 / (x - 0.7)",
            "x % 3",
            "7 % x",
            "x ^ 2",
            "x ^ 3",
            "x ^ -1",
            "x ^ -2",
            "x ^ 0.5",
            "2 ^ x",
            "x ^ x",
            "sin(x)",
            "cos(40 * x)",
            "tan(9 * x)",
            "sin(x rad)",
            "cos(7 * x rad)",
            "tan(x rad)",
            "asin(x)",
            "acos(x / 3)",
            "atan(x)",
            "atan2(x, 1)",
            "atan2(x, x - 2)",
            "atan2(1 - x, -2)",
            "sqrt(x)",
            "sqrt(4 - x ^ 2)",
            "abs(x)",
            "sign(x - 1)",
            "floor(x)",
            "ceil(x * 2)",
            "round(x)",
            "trunc(x)",
            "exp(-(x * 3) ^ 2)",
            "sinh(x)",
            "cosh(x - 1)",
            "tanh(x)",
            "asinh(x)",
            "acosh(x)",
            "atanh(x / 5)",
            "ln(x)",
            "log(x + 1)",
            "hypot(x, 2)",
            "hypot(x - 1, x + 1)",
            "pow(x, 2)",
            "mod(x, 0.7)",
            "if(lt(x, 1), x, 5 - x)",
            "if(x, 1, 2)",
            "if(ge(x, 0.5), 3, x)",
            "min(x, 1, x ^ 2)",
            "max(x, 1 - x)",
            "eq(x, 1)",
            "ne(x, 1)",
            "gt(x, 2 - x)",
            "le(x, 0)",
            "x * 1 mm + 2",
            "(x * 1 in) ^ 2 / (3 mm)",
            "hypot(x mm, 1)",
            "min(x * 1 mm, 2)",
            "if(gt(x, 1), 1 mm, x)",
            "floor(x * 1 in)",
            "5' 3\" * x",
            "sin(x * 30 deg) * 2 mm",
            "2 1/2 in - x mm",
        ];
        let mut asked = 0;
        for f in formulas {
            for (centre, half) in
                [-3.0, -1.0, -0.2, 0.0, 0.3, 0.7, 1.0, 1.9, 4.0, 11.0].into_iter().flat_map(|c| [2.5, 0.4, 0.03, 1e-4].map(|h| (c, h)))
            {
                let (a, b) = (centre - half, centre + half);
                let range = Spread::between(Value::num(a), Value::num(b));
                let Ok(s) = eval_spread(f, &|_| Ok(range), d) else {
                    // Refused over a range only where it is refused at every place in it.
                    for k in 0..=40 {
                        let x = Value::num(a + (b - a) * (k as f64 / 40.0));
                        assert!(eval_with_defaults(f, &|_| Ok(x), d).is_err(), "{f} on {a}..{b}");
                    }
                    continue;
                };
                for k in 0..=40 {
                    let x = Value::num(a + (b - a) * (k as f64 / 40.0));
                    let Ok(v) = eval_with_defaults(f, &|_| Ok(x), d) else {
                        assert!(s.gaps, "{f} is undefined at {}, and {s:?} says it is not ({a}..{b})", x.v);
                        continue;
                    };
                    asked += 1;
                    assert!(s.holds(v.v) && s.dims() == v.dims(), "{f} at {}: {v:?} is not in {s:?} ({a}..{b})", x.v);
                }
            }
        }
        assert!(asked > 80_000, "{asked}");
    }

    /// A spread gets as narrow as its range: a smooth formula's over 1e-6 is no wider than a few
    /// times 1e-6, so a bump has nowhere to hide once the ranges are short.
    #[test]
    fn a_spread_closes_in_on_the_value() {
        let d = Defaults::default();
        for f in ["x ^ 2", "sin(x rad)", "exp(-x) * 3", "sqrt(x + 1)", "x / (x + 2)", "hypot(x, 1)", "atan2(x, 1)", "ln(x)", "x % 5"] {
            let s = eval_spread(f, &|_| Ok(Spread::between(Value::num(1.3), Value::num(1.300_001))), d).unwrap();
            assert!(s.hi.v - s.lo.v < 5e-6, "{f}: {s:?}");
        }
        let gap = eval_spread("1 / x", &|_| Ok(Spread::between(Value::num(-1.0), Value::num(1.0))), d).unwrap();
        assert_eq!((gap.lo.v, gap.hi.v), (f64::NEG_INFINITY, f64::INFINITY));
    }

    /// A formula undefined in part of its range says so, however the gap is used after that, and
    /// one that is defined all over does not. A half turn's sine is 0 also a rounding beside it.
    #[test]
    fn a_spread_says_where_its_formula_may_be_undefined() {
        let d = Defaults::default();
        let over = |f: &str, a: f64, b: f64| eval_spread(f, &|_| Ok(Spread::between(Value::num(a), Value::num(b))), d).unwrap();
        for f in
            ["sqrt(x * x - 0.04)", "1 % x", "x ^ 0.5", "asin(x * 2)", "acosh(x + 1)", "ln(x)", "1 / x", "if(1, 2, sqrt(x))", "max(0 * sqrt(x), 3)"]
        {
            assert!(over(f, -1.0, 1.0).gaps, "{f}");
        }
        for f in ["sqrt(x + 1.1)", "7 % (x + 2)", "(x + 2) ^ 0.5", "asin(x)", "acosh(x + 2.1)", "ln(x + 1.1)", "x ^ 3 / 5"] {
            assert!(!over(f, -1.0, 1.0).gaps, "{f}");
        }
        assert!(over("sin(x rad)", PI + 1e-15, PI + 2e-15).holds(0.0));
        assert!(over("cos(x rad)", FRAC_PI_2 + 1e-15, FRAC_PI_2 + 2e-15).holds(0.0));
    }
}
