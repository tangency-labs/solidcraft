//! An exact fraction, the Rust form of Python's `fractions.Fraction` as the rule modules use it
//! (`rule_isopipe.py`, `rule_uspipe.py`): a rule is worked in exact fractions (a pitch of 1/11.5 in is 2/23 in) and
//! rounded once, at the end, to the places the standard prints.
//!
//! The pipe family works its tapers and straight threads in it, and the hose family builds on the NPT basic
//! dimensions in the same arithmetic (`rule_uspipe.hose_rules` rounds the unrounded E1 to four places). Every
//! operation is checked: `None` where an `i128` numerator or denominator would overflow, which only absurd inputs
//! reach.

use core::cmp::Ordering;
use core::fmt;

/// How a tie is rounded.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Tie {
    /// A tie goes to the even digit (`rule_uspipe.rnd`, the default of both rule modules' American tables).
    Even,
    /// A tie goes away from zero (`ROUND_HALF_UP`, the convention of ISO 7-1 and ISO 228-1 in `rule_isopipe.rnd`).
    Up,
}

/// An exact fraction `numerator / denominator`, always reduced, the denominator positive.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Ratio {
    num: i128,
    den: i128,
}

/// The greatest common divisor of two magnitudes: `b` when `a` is 0, `a` when `b` is 0.
fn gcd_u128(mut a: u128, mut b: u128) -> u128 {
    // At most about 180 steps for 128-bit numbers (Euclid's algorithm halves every two steps).
    for _ in 0..400 {
        // `None` once b is 0, when a is the greatest common divisor.
        let Some(t) = a.checked_rem(b) else { break };
        a = b;
        b = t;
    }
    a
}

fn gcd(a: i128, b: i128) -> i128 {
    // Every caller passes a denominator, above zero, so the divisor is no larger than it and fits.
    i128::try_from(gcd_u128(a.unsigned_abs(), b.unsigned_abs())).unwrap_or(1)
}

impl Ratio {
    /// Zero.
    pub const ZERO: Ratio = Ratio { num: 0, den: 1 };

    /// `numerator / denominator`, reduced on the magnitudes of the two, so that `i128::MIN` reduces as any other
    /// value does: 0/`i128::MIN` is 0/1 and `i128::MIN`/`i128::MIN` is 1/1. `None` for a zero denominator or where a
    /// reduced part does not fit (1/`i128::MIN`, whose positive denominator would be 2^127, and `i128::MIN`/-1).
    pub fn new(numerator: i128, denominator: i128) -> Option<Ratio> {
        if denominator == 0 {
            return None;
        }
        let (n, d) = (numerator.unsigned_abs(), denominator.unsigned_abs());
        let g = gcd_u128(n, d); // at least 1, as d is not 0
        let (n, d) = (n.checked_div(g)?, d.checked_div(g)?);
        let num = if (numerator < 0) == (denominator < 0) {
            i128::try_from(n).ok()?
        } else {
            0i128.checked_sub_unsigned(n)?
        };
        Some(Ratio {
            num,
            den: i128::try_from(d).ok()?,
        })
    }

    /// A whole number.
    pub fn int(n: i64) -> Ratio {
        Ratio {
            num: i128::from(n),
            den: 1,
        }
    }

    /// The numerator (reduced).
    pub fn numerator(self) -> i128 {
        self.num
    }

    /// The denominator (reduced, positive).
    pub fn denominator(self) -> i128 {
        self.den
    }

    /// Reads a decimal (`0.640327`, `-1.5`), a fraction (`3/8`), or a whole number and a fraction (`1 1/4`), as
    /// `fractions.Fraction` and the rule modules' `tf` read them. `None` for anything else or beyond 30 digits: the
    /// whole number of a mixed number is digits only (`1/2 1/4` and `1.5 1/4` are `None`).
    pub fn parse(text: &str) -> Option<Ratio> {
        let t = text.trim();
        if let Some((whole, frac)) = t.split_once(' ') {
            let w = parse_digits(whole, false)?;
            let f = Ratio::parse_plain(frac.trim())?;
            if !frac.contains('/') || f.num < 0 {
                return None;
            }
            return Ratio { num: w, den: 1 }.checked_add(f);
        }
        Ratio::parse_plain(t)
    }

    fn parse_plain(t: &str) -> Option<Ratio> {
        if let Some((a, b)) = t.split_once('/') {
            let n = parse_digits(a, true)?;
            let d = parse_digits(b, false)?;
            return Ratio::new(n, d);
        }
        let (negative, body) = match t.strip_prefix('-') {
            Some(rest) => (true, rest),
            None => (false, t),
        };
        let (int_part, frac_part) = body.split_once('.').unwrap_or((body, ""));
        if int_part.is_empty() && frac_part.is_empty() {
            return None;
        }
        if !int_part.bytes().all(|c| c.is_ascii_digit())
            || !frac_part.bytes().all(|c| c.is_ascii_digit())
        {
            return None;
        }
        if int_part.len() + frac_part.len() > 30 {
            return None;
        }
        let mut n: i128 = 0;
        for c in int_part.bytes().chain(frac_part.bytes()) {
            n = n.checked_mul(10)?.checked_add(i128::from(c - b'0'))?;
        }
        let d = pow10(u32::try_from(frac_part.len()).ok()?)?;
        Ratio::new(if negative { n.checked_neg()? } else { n }, d)
    }

    /// The fraction a float's shortest text stands for (Python's `Fraction(repr(x))`, as the rule modules read a
    /// stored number): `0.1` is 1/10, not the binary value. The text is the one Python's `repr` writes, as for
    /// `Decimal::from_f64_repr`: of two shortest texts as near to the float, the one whose last digit is even.
    /// `None` for a non-finite value or one whose text has more than 30 digits (about 1e30 and up, or tiny values).
    pub fn from_f64_repr(x: f64) -> Option<Ratio> {
        Ratio::parse(&super::repr_text(x)?)
    }

    /// The sum, `None` on overflow.
    pub fn checked_add(self, o: Ratio) -> Option<Ratio> {
        let g = gcd(self.den, o.den);
        let a = self.num.checked_mul(o.den.checked_div(g)?)?;
        let b = o.num.checked_mul(self.den.checked_div(g)?)?;
        Ratio::new(
            a.checked_add(b)?,
            self.den.checked_div(g)?.checked_mul(o.den)?,
        )
    }

    /// The difference, `None` on overflow.
    pub fn checked_sub(self, o: Ratio) -> Option<Ratio> {
        self.checked_add(Ratio {
            num: o.num.checked_neg()?,
            den: o.den,
        })
    }

    /// The product, `None` on overflow.
    pub fn checked_mul(self, o: Ratio) -> Option<Ratio> {
        let g1 = gcd(self.num, o.den).max(1);
        let g2 = gcd(o.num, self.den).max(1);
        let n = self
            .num
            .checked_div(g1)?
            .checked_mul(o.num.checked_div(g2)?)?;
        let d = self
            .den
            .checked_div(g2)?
            .checked_mul(o.den.checked_div(g1)?)?;
        Ratio::new(n, d)
    }

    /// The quotient, `None` for a zero divisor or on overflow.
    pub fn checked_div(self, o: Ratio) -> Option<Ratio> {
        if o.num == 0 {
            return None;
        }
        self.checked_mul(Ratio::new(o.den, o.num)?)
    }

    /// Rounded to `places` decimals, a tie as `tie` says (`rule_uspipe.rnd` and `rule_isopipe.rnd`). `None` on
    /// overflow or for more than 30 places.
    pub fn round(self, places: u32, tie: Tie) -> Option<Ratio> {
        let k = pow10(places)?;
        let q = self.checked_mul(Ratio::new(k, 1)?)?;
        let floor = q.num.checked_div_euclid(q.den)?;
        let rem = q.num.checked_sub(floor.checked_mul(q.den)?)?; // 0 <= rem < den
        let twice = rem.checked_mul(2)?;
        let up = match twice.cmp(&q.den) {
            Ordering::Greater => true,
            Ordering::Less => false,
            Ordering::Equal => match tie {
                Tie::Even => floor.rem_euclid(2) == 1,
                // Away from zero: for a negative value the floor is the larger magnitude already.
                Tie::Up => floor >= 0,
            },
        };
        let n = if up { floor.checked_add(1)? } else { floor };
        Ratio::new(n, k)
    }

    /// The nearest `f64`. Exact decimals of up to 15 digits (every rounded value of the rules) give the same float
    /// as Python's `float()` of their text, because the division of two exactly held whole numbers is correctly
    /// rounded. `None` where the numerator or denominator is beyond 2^53 (not an exactly held decimal).
    pub fn to_f64(self) -> Option<f64> {
        const LIMIT: i128 = 1 << 53;
        if self.num.unsigned_abs() > LIMIT.unsigned_abs() || self.den > LIMIT {
            return None;
        }
        // Both are whole numbers below 2^53, so the conversions are exact.
        #[allow(clippy::cast_precision_loss)]
        let v = self.num as f64 / self.den as f64;
        Some(v)
    }

    /// Whether the value is below zero.
    pub fn is_negative(self) -> bool {
        self.num < 0
    }
}

impl PartialOrd for Ratio {
    fn partial_cmp(&self, other: &Ratio) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Ratio {
    /// By value, exactly, for every pair, so that two values compare equal only when they are equal.
    fn cmp(&self, other: &Ratio) -> Ordering {
        // a/b against c/d with b, d > 0: a*d against c*b where both products fit; otherwise (only absurd values) by
        // the sign and then the magnitudes.
        if let (Some(l), Some(r)) = (
            self.num.checked_mul(other.den),
            other.num.checked_mul(self.den),
        ) {
            return l.cmp(&r);
        }
        let magnitudes = |x: &Ratio, y: &Ratio| {
            cmp_magnitudes(
                x.num.unsigned_abs(),
                x.den.unsigned_abs(),
                y.num.unsigned_abs(),
                y.den.unsigned_abs(),
            )
        };
        match (self.num < 0, other.num < 0) {
            (true, false) => Ordering::Less,
            (false, true) => Ordering::Greater,
            (false, false) => magnitudes(self, other),
            // Both below zero: the larger magnitude is the smaller value.
            (true, true) => magnitudes(other, self),
        }
    }
}

/// `a/b` against `c/d` for magnitudes with `b` and `d` above zero, exactly and without a product: the whole parts
/// first, then the remainders `r/b` against `s/d` (both between 0 and 1) as their reciprocals the other way round,
/// `d/s` against `b/r`. Each round is a step of Euclid's algorithm on both fractions (the terms of their continued
/// fractions), so a zero remainder ends it within about 190 rounds on 128-bit numbers.
fn cmp_magnitudes(mut a: u128, mut b: u128, mut c: u128, mut d: u128) -> Ordering {
    for _ in 0..400 {
        // `None` only for a zero denominator, which no round makes: a zero remainder ends the comparison first.
        let (Some(p), Some(r), Some(q), Some(s)) = (
            a.checked_div(b),
            a.checked_rem(b),
            c.checked_div(d),
            c.checked_rem(d),
        ) else {
            break;
        };
        if p != q {
            return p.cmp(&q);
        }
        match (r == 0, s == 0) {
            (true, true) => return Ordering::Equal,
            (true, false) => return Ordering::Less,
            (false, true) => return Ordering::Greater,
            (false, false) => {}
        }
        (a, b, c, d) = (d, s, b, r);
    }
    // Not reached (see above).
    Ordering::Equal
}

impl fmt::Display for Ratio {
    /// `n/d`, or `n` for a whole number.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.den == 1 {
            write!(f, "{}", self.num)
        } else {
            write!(f, "{}/{}", self.num, self.den)
        }
    }
}

fn parse_digits(t: &str, signed: bool) -> Option<i128> {
    let (negative, body) = match t.strip_prefix('-') {
        Some(rest) if signed => (true, rest),
        _ => (false, t),
    };
    if body.is_empty() || body.len() > 30 || !body.bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let mut n: i128 = 0;
    for c in body.bytes() {
        n = n.checked_mul(10)?.checked_add(i128::from(c - b'0'))?;
    }
    if negative {
        n.checked_neg()
    } else {
        Some(n)
    }
}

fn pow10(n: u32) -> Option<i128> {
    if n > 30 {
        return None;
    }
    10i128.checked_pow(n)
}

/// A fraction that carries an overflow through a chain of operations, so that a rule reads like its formula:
/// `d - (q(5, 100) * d + q(11, 10)) / n`, and `?` is applied once at the end with [`Q::get`].
///
/// It is `pub` in this private module only because the operators on the public [`Ratio`] return it; outside the
/// crate it cannot be named, and [`Q::get`] gives the result (`None` on overflow). Inside the crate it is
/// `crate::threads::num::Q`, made by the crate-wide checked constructor `crate::threads::num::q`.
#[derive(Clone, Copy, Debug)]
pub struct Q(pub(crate) Option<Ratio>);

/// `n / d` as a [`Q`]: the crate-wide checked constructor of a fraction in a chain of operations (a zero
/// denominator carries through as an overflow does, and [`Q::get`] gives `None`).
pub(crate) fn q(n: i128, d: i128) -> Q {
    Q(Ratio::new(n, d))
}

impl Q {
    /// The result, `None` where an operation overflowed or divided by zero.
    pub fn get(self) -> Option<Ratio> {
        self.0
    }

    /// Rounded as [`Ratio::round`].
    pub fn round(self, places: u32, tie: Tie) -> Q {
        Q(self.0.and_then(|r| r.round(places, tie)))
    }
}

impl From<Ratio> for Q {
    fn from(r: Ratio) -> Q {
        Q(Some(r))
    }
}

macro_rules! q_op {
    ($tr:ident, $f:ident, $m:ident) => {
        impl core::ops::$tr<Q> for Q {
            type Output = Q;
            fn $f(self, o: Q) -> Q {
                Q(match (self.0, o.0) {
                    (Some(a), Some(b)) => a.$m(b),
                    _ => None,
                })
            }
        }
        impl core::ops::$tr<Ratio> for Q {
            type Output = Q;
            fn $f(self, o: Ratio) -> Q {
                core::ops::$tr::$f(self, Q(Some(o)))
            }
        }
        impl core::ops::$tr<Q> for Ratio {
            type Output = Q;
            fn $f(self, o: Q) -> Q {
                core::ops::$tr::$f(Q(Some(self)), o)
            }
        }
        impl core::ops::$tr<Ratio> for Ratio {
            type Output = Q;
            fn $f(self, o: Ratio) -> Q {
                core::ops::$tr::$f(Q(Some(self)), Q(Some(o)))
            }
        }
    };
}

q_op!(Add, add, checked_add);
q_op!(Sub, sub, checked_sub);
q_op!(Mul, mul, checked_mul);
q_op!(Div, div, checked_div);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_and_rounds_as_the_rules_do() {
        assert_eq!(Ratio::parse("1 1/4"), Ratio::new(5, 4));
        assert_eq!(Ratio::parse("0.640327"), Ratio::new(640_327, 1_000_000));
        assert_eq!(Ratio::parse("3/8"), Ratio::new(3, 8));
        assert_eq!(Ratio::parse("1/0"), None);
        assert_eq!(Ratio::parse("1 -1/2"), None);
        // 3.340625 to five places: the tie goes to the even digit (E0 of the 3 in NPT size).
        let e0 = Ratio::parse("3.340625").unwrap();
        assert_eq!(e0.round(5, Tie::Even), Ratio::parse("3.34062"));
        assert_eq!(e0.round(5, Tie::Up), Ratio::parse("3.34063"));
        assert_eq!(
            Ratio::parse("-0.5").unwrap().round(0, Tie::Up),
            Ratio::new(-1, 1)
        );
        assert_eq!(
            Ratio::parse("-2.5").unwrap().round(0, Tie::Even),
            Ratio::new(-2, 1)
        );
        assert_eq!(Ratio::parse("0.0071").unwrap().to_f64(), Some(0.0071));
        assert_eq!(Ratio::from_f64_repr(0.1), Ratio::new(1, 10));
        assert!(Ratio::new(i128::MAX, 1)
            .unwrap()
            .checked_add(Ratio::int(1))
            .is_none());
        assert!(Ratio::new(i128::MIN, -1).is_none());
        let x = (q(1, 3) + q(1, 6)).get().unwrap();
        assert_eq!(x, Ratio::new(1, 2).unwrap());
        assert!((q(1, 1) / q(0, 1)).get().is_none());
    }

    /// The edges of reading text: a whole number and a fraction must both be at least zero (a zero whole number
    /// or fraction adds nothing), the whole number is written in digits, and a decimal may have up to 30 digits.
    #[test]
    fn parse_at_its_edges() {
        assert_eq!(Ratio::parse("0 1/2"), Ratio::new(1, 2));
        assert_eq!(Ratio::parse("1 0/4"), Ratio::new(1, 1));
        assert_eq!(Ratio::parse("-1 1/2"), None);
        assert_eq!(Ratio::parse("1 -1/2"), None);
        assert_eq!(Ratio::parse("1 2"), None);
        assert_eq!(Ratio::parse("1/2 1/4"), None);
        assert_eq!(Ratio::parse("1.5 1/4"), None);
        assert_eq!(Ratio::parse("1. 1/4"), None);
        assert_eq!(Ratio::parse("12 3/4"), Ratio::new(51, 4));
        let thirty = "123456789012345678901234567890";
        assert_eq!(
            Ratio::parse(thirty),
            Ratio::new(123_456_789_012_345_678_901_234_567_890, 1)
        );
        assert_eq!(Ratio::parse(&format!("{thirty}1")), None);
        assert_eq!(
            Ratio::parse("12345678901234567890.1234567890"),
            Ratio::new(123_456_789_012_345_678_901_234_567_890, 10_000_000_000)
        );
        assert_eq!(Ratio::parse("12345678901234567890.12345678901"), None);
    }

    /// The edges of the value: zero is 0/1 and not below zero, a float is given up to 2^53 in numerator and
    /// denominator and refused beyond, and a tie upward rounds a positive half away from zero.
    #[test]
    fn value_at_its_edges() {
        assert_eq!(Ratio::ZERO, Ratio::new(0, 7).unwrap());
        assert_eq!((Ratio::ZERO.numerator(), Ratio::ZERO.denominator()), (0, 1));
        assert!(
            !Ratio::ZERO.is_negative()
                && !Ratio::int(1).is_negative()
                && Ratio::int(-1).is_negative()
        );
        let limit: i128 = 1 << 53;
        assert_eq!(
            Ratio::new(limit, 1).unwrap().to_f64(),
            Some(9_007_199_254_740_992.0)
        );
        assert_eq!(
            Ratio::new(-limit, 1).unwrap().to_f64(),
            Some(-9_007_199_254_740_992.0)
        );
        assert_eq!(
            Ratio::new(1, limit).unwrap().to_f64(),
            Some(1.0 / 9_007_199_254_740_992.0)
        );
        assert_eq!(Ratio::new(limit + 1, 1).unwrap().to_f64(), None);
        assert_eq!(Ratio::new(-limit - 1, 1).unwrap().to_f64(), None);
        assert_eq!(Ratio::new(1, limit + 1).unwrap().to_f64(), None);
        assert_eq!(
            Ratio::parse("0.5").unwrap().round(0, Tie::Up),
            Ratio::new(1, 1)
        );
        assert_eq!(
            Ratio::parse("0.25").unwrap().round(1, Tie::Up),
            Ratio::new(3, 10)
        );
        assert_eq!(
            Ratio::parse("0.25").unwrap().round(1, Tie::Even),
            Ratio::new(1, 5)
        );
    }

    /// A fraction is reduced on the magnitudes of its parts, so `i128::MIN` reduces as any other value does; a
    /// reduced part that leaves `i128` is refused (1/`i128::MIN` would need the denominator 2^127).
    #[test]
    fn reduces_at_the_minimum() {
        let parts = |r: Option<Ratio>| r.map(|r| (r.numerator(), r.denominator()));
        assert_eq!(Ratio::new(0, i128::MIN), Some(Ratio::ZERO));
        assert_eq!(Ratio::new(i128::MIN, i128::MIN), Some(Ratio::int(1)));
        assert_eq!(parts(Ratio::new(i128::MIN, 1)), Some((i128::MIN, 1)));
        assert_eq!(parts(Ratio::new(i128::MIN, 4)), Some((i128::MIN / 4, 1)));
        assert_eq!(parts(Ratio::new(2, i128::MIN)), Some((-1, 1 << 126)));
        assert_eq!(parts(Ratio::new(-6, -4)), Some((3, 2)));
        assert_eq!(parts(Ratio::new(6, -4)), Some((-3, 2)));
        assert_eq!(parts(Ratio::new(0, -5)), Some((0, 1)));
        assert_eq!(Ratio::new(1, i128::MIN), None);
        assert_eq!(Ratio::new(i128::MIN, -1), None);
        assert_eq!(Ratio::new(i128::MIN, 0), None);
    }

    /// Where the cross products leave `i128`, two values still compare exactly, so the order agrees with `==`:
    /// for n = 10^20, (n + 1)/n is above (n + 2)/(n + 1), though both are 1.0 as floats.
    #[test]
    fn compares_exactly_beyond_the_cross_products() {
        let n = 10i128.pow(20);
        let a = Ratio::new(n + 1, n).unwrap();
        let b = Ratio::new(n + 2, n + 1).unwrap();
        assert!(a.numerator().checked_mul(b.denominator()).is_none());
        assert_ne!(a, b);
        assert_eq!(a.cmp(&b), Ordering::Greater);
        assert_eq!(b.cmp(&a), Ordering::Less);
        assert_eq!(a.cmp(&a), Ordering::Equal);
        let minus = |r: Ratio| Ratio::new(-r.numerator(), r.denominator()).unwrap();
        assert!(minus(a) < minus(b) && minus(a) < b && minus(b) < a);
        let set = std::collections::BTreeSet::from([a, b, minus(a), minus(b)]);
        assert_eq!(set.len(), 4);
        // At the ends of i128: MAX/(MAX - 1) is below (MAX - 1)/(MAX - 2), MIN/3 below (MIN + 1)/3.
        let m = i128::MAX;
        let xs = [
            a,
            b,
            minus(a),
            minus(b),
            Ratio::new(m, m - 1).unwrap(),
            Ratio::new(m - 1, m - 2).unwrap(),
            Ratio::new(i128::MIN, 3).unwrap(),
            Ratio::new(i128::MIN + 1, 3).unwrap(),
            Ratio::new(i128::MIN, 1).unwrap(),
            Ratio::new(m, 1).unwrap(),
            Ratio::new(1, m).unwrap(),
            Ratio::ZERO,
        ];
        assert!(xs[4] < xs[5] && xs[6] < xs[7]);
        // Every pair agrees with `==` both ways round, and the order is transitive.
        for x in xs {
            for y in xs {
                assert_eq!(x.cmp(&y) == Ordering::Equal, x == y, "{x} {y}");
                assert_eq!(x.cmp(&y), y.cmp(&x).reverse(), "{x} {y}");
                for z in xs {
                    if x < y && y < z {
                        assert!(x < z, "{x} {y} {z}");
                    }
                }
            }
        }
    }
}
