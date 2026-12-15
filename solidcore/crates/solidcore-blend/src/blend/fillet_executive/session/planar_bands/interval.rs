//! Exact retained intervals for the parallel planar-band minimizing family.
//!
//! Upstream: none. Quadratic strip boundaries are stored as real algebraic
//! numbers, each with its place on the binary64 lattice of [0, 1]: at a binary64,
//! or strictly between two neighbours. A binary search of the lattice finds the
//! place from the exact signs of the strip and of its slope at binary64
//! parameters (Horner's rule scales the coefficients by the parameter, so placing
//! a root squares no expansion). Roots in different places are ordered by their
//! places; only two in the same open step are compared exactly, by sign
//! comparisons that eliminate radicals. Subtracting the strips' closed intervals constructs the
//! complement of their union, without approximate roots, tolerance padding, or
//! witness retries.
//!
//! Deviations: expansion overflow or underflow, and a real surviving component
//! containing no binary64 parameter, return a typed arithmetic-range error.
//! No recursion; placing a root takes at most 1075 bisection steps.

use std::cmp::Ordering;

use crate::error::{Result, SolidError};
use crate::geom::expansion as exact;

const OP: &str = "blend::fillet_executive::session::planar_bands::interval";

/// An exact dyadic value as a nonoverlapping expansion, least significant first.
pub(super) type Scalar = Vec<f64>;

fn arithmetic_range() -> SolidError {
    SolidError::invalid_input(OP, "retained band interval outside exact arithmetic range")
}

fn compact(value: Scalar) -> Result<Scalar> {
    if !value.iter().all(|x| x.is_finite()) {
        return Err(arithmetic_range());
    }
    Ok(value.into_iter().filter(|x| *x != 0.0).collect())
}

fn negate(value: &[f64]) -> Scalar {
    value.iter().map(|x| -*x).collect()
}

/// Exact addition with finite components and zero elimination.
pub(super) fn add(a: &[f64], b: &[f64]) -> Result<Scalar> {
    compact(exact::add(a, b))
}

/// Exact subtraction with finite components and zero elimination.
pub(super) fn sub(a: &[f64], b: &[f64]) -> Result<Scalar> {
    compact(exact::sub(a, b))
}

/// Exact multiplication with finite components and zero elimination.
pub(super) fn mul(a: &[f64], b: &[f64]) -> Result<Scalar> {
    if !a.iter().chain(b).all(|x| x.is_finite()) {
        return Err(arithmetic_range());
    }
    let mut product = Vec::new();
    for &factor in b {
        product = add(&product, &scale(a, factor)?)?;
    }
    Ok(product)
}

/// Exact scalar multiplication with finite components and zero elimination.
pub(super) fn scale(a: &[f64], factor: f64) -> Result<Scalar> {
    if !factor.is_finite() || !a.iter().all(|x| x.is_finite()) {
        return Err(arithmetic_range());
    }
    compact(exact::scale(a, factor).ok_or_else(arithmetic_range)?)
}

/// An exact quotient whose denominator is strictly positive.
pub(super) struct Ratio {
    /// The numerator's exact expansion.
    pub numerator: Scalar,
    /// The denominator's exact positive expansion.
    pub denominator: Scalar,
}

/// Compare exact quotients by their positive-denominator cross products.
pub(super) fn compare_ratios(a: &Ratio, b: &Ratio) -> Result<Ordering> {
    if exact::sign(&a.denominator) <= 0 || exact::sign(&b.denominator) <= 0 {
        return Err(arithmetic_range());
    }
    Ok(ordering(exact::sign(&sub(
        &mul(&a.numerator, &b.denominator)?,
        &mul(&b.numerator, &a.denominator)?,
    )?)))
}

fn ordering(sign: i32) -> Ordering {
    sign.cmp(&0)
}

/// The sign of a + b sqrt(d), eliminating the radical only across opposite signs.
fn one_radical(a: &[f64], b: &[f64], d: &[f64]) -> Result<i32> {
    let (sa, sb, sd) = (exact::sign(a), exact::sign(b), exact::sign(d));
    if sd < 0 {
        return Err(arithmetic_range());
    }
    if sb == 0 || sd == 0 {
        return Ok(sa);
    }
    if sa == 0 {
        return Ok(sb);
    }
    if sa == sb {
        return Ok(sa);
    }
    let difference = sub(&mul(a, a)?, &mul(&mul(b, b)?, d)?)?;
    Ok(sa * exact::sign(&difference))
}

/// The sign of a + b sqrt(d) + c sqrt(e), by at most two squarings.
fn two_radicals(a: &[f64], b: &[f64], d: &[f64], c: &[f64], e: &[f64]) -> Result<i32> {
    let sx = one_radical(a, b, d)?;
    let (sc, se) = (exact::sign(c), exact::sign(e));
    if se < 0 {
        return Err(arithmetic_range());
    }
    if sc == 0 || se == 0 {
        return Ok(sx);
    }
    if sx == 0 {
        return Ok(sc);
    }
    if sx == sc {
        return Ok(sx);
    }
    let constant = sub(
        &add(&mul(a, a)?, &mul(&mul(b, b)?, d)?)?,
        &mul(&mul(c, c)?, e)?,
    )?;
    let radical = scale(&mul(a, b)?, 2.0)?;
    Ok(sx * one_radical(&constant, &radical, d)?)
}

/// One strip polynomial c + b t + a t^2, its components compacted.
struct Strip<'a> {
    c: &'a [f64],
    b: &'a [f64],
    a: &'a [f64],
}

impl Strip<'_> {
    /// The exact sign of c + t (b + t a) at binary64 `t`. Horner's rule only scales the
    /// coefficients by `t`, so no expansion is squared.
    fn sign_at(&self, t: f64) -> Result<i32> {
        let inner = add(self.b, &scale(self.a, t)?)?;
        Ok(exact::sign(&add(self.c, &scale(&inner, t)?)?))
    }

    /// The exact sign of the slope b + 2 a t at binary64 `t`.
    fn slope_at(&self, t: f64) -> Result<i32> {
        Ok(exact::sign(&add(self.b, &scale(self.a, 2.0 * t)?)?))
    }
}

/// Which root of its strip a `Root` is: of a convex strip (a > 0, real roots) the lower or
/// the upper, or a line's (a = 0, b != 0) one root.
#[derive(Clone, Copy)]
enum Which {
    Lower,
    Upper,
    Line,
}

/// Where a real number lies against the binary64 lattice of [0, 1]: below 0, at the binary64
/// with this bit key, strictly between it and the next one, or above 1.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Place {
    Below,
    At(u64),
    After(u64),
    Above,
}

impl Place {
    /// The order of two places, `None` when both lie in the same open step (or both outside
    /// [0, 1]) and only the numbers themselves can tell.
    fn order(self, other: Self) -> Option<Ordering> {
        // Each place as a key: a binary64 first, then whether the number is past it.
        let key = |p: Self| match p {
            Self::Below => (0, 0, 0),
            Self::At(k) => (1, k, 0),
            Self::After(k) => (1, k, 1),
            Self::Above => (2, 0, 0),
        };
        let (x, y) = (key(self), key(other));
        if x != y {
            return Some(x.cmp(&y));
        }
        // The same binary64 is equal; the same step, or both outside [0, 1], is undecided.
        matches!(self, Self::At(_)).then_some(Ordering::Equal)
    }
}

/// The place of the real number r where `at_or_below(t)` (t <= r) holds for every binary64 t
/// up to r and fails past it, and `equal(t)` tells t = r. A root exactly at 0 or 1 is found
/// before any search, so the search never probes towards a root at 0.
fn place(
    at_or_below: impl Fn(f64) -> Result<bool>,
    equal: impl Fn(f64) -> Result<bool>,
) -> Result<Place> {
    if !at_or_below(0.0)? {
        return Ok(Place::Below);
    }
    if equal(0.0)? {
        return Ok(Place::At(0.0_f64.to_bits()));
    }
    if at_or_below(1.0)? {
        return Ok(if equal(1.0)? {
            Place::At(1.0_f64.to_bits())
        } else {
            Place::Above
        });
    }
    let (mut lo, mut hi) = (0.0_f64, 1.0_f64);
    // Arithmetic bisection stays near the root. Bisecting bit keys would first probe about
    // 1e-154, whose irrelevant squared values can leave expansion arithmetic's range even for
    // an ordinary root. There are 1074 binary exponents from 1 to the least positive double;
    // one further halving finds adjacent doubles.
    for _ in 0..1075 {
        let mid = lo + (hi - lo) * 0.5;
        if mid == lo || mid == hi {
            return Ok(if equal(lo)? {
                Place::At(lo.to_bits())
            } else {
                Place::After(lo.to_bits())
            });
        }
        if at_or_below(mid)? {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    Err(arithmetic_range())
}

/// (a + b sqrt(d)) / q, with q > 0 and d >= 0, and its place on the binary64 lattice.
#[derive(Clone)]
struct Root {
    a: Scalar,
    b: Scalar,
    d: Scalar,
    q: Scalar,
    place: Place,
}

impl Root {
    fn rational(value: f64) -> Self {
        Self {
            a: vec![value],
            b: Vec::new(),
            d: Vec::new(),
            q: vec![1.0],
            place: if value < 0.0 {
                Place::Below
            } else if value > 1.0 {
                Place::Above
            } else {
                Place::At(value.to_bits())
            },
        }
    }

    /// Root `which` of `strip`, placed on the lattice by the strip's exact signs: t is at or
    /// below the lower root of a convex strip where it is not negative and not rising, at or
    /// below the upper one where it is not positive or not rising, and at or below a line's
    /// root on the side where the line is not past zero.
    fn of(strip: &Strip, which: Which, discriminant: &[f64]) -> Result<Self> {
        let sb = exact::sign(strip.b);
        let (a, b, d, q) = match which {
            Which::Lower | Which::Upper => (
                negate(strip.b),
                vec![if matches!(which, Which::Lower) {
                    -1.0
                } else {
                    1.0
                }],
                discriminant.to_vec(),
                scale(strip.a, 2.0)?,
            ),
            Which::Line => (
                if sb > 0 {
                    negate(strip.c)
                } else {
                    strip.c.to_vec()
                },
                Vec::new(),
                Vec::new(),
                if sb > 0 {
                    strip.b.to_vec()
                } else {
                    negate(strip.b)
                },
            ),
        };
        let place = match which {
            Which::Lower => place(
                |t| Ok(strip.sign_at(t)? >= 0 && strip.slope_at(t)? <= 0),
                |t| Ok(strip.sign_at(t)? == 0 && strip.slope_at(t)? <= 0),
            )?,
            Which::Upper => place(
                |t| Ok(strip.slope_at(t)? <= 0 || strip.sign_at(t)? <= 0),
                |t| Ok(strip.sign_at(t)? == 0 && strip.slope_at(t)? >= 0),
            )?,
            Which::Line => place(
                |t| Ok(sb * strip.sign_at(t)? <= 0),
                |t| Ok(strip.sign_at(t)? == 0),
            )?,
        };
        Ok(Self { a, b, d, q, place })
    }

    /// The order of two roots: by their places, and only two in the same open lattice step by
    /// their exact values.
    fn compare(&self, other: &Self) -> Result<Ordering> {
        if let Some(order) = self.place.order(other.place) {
            return Ok(order);
        }
        let a = sub(&mul(&self.a, &other.q)?, &mul(&other.a, &self.q)?)?;
        let b = mul(&self.b, &other.q)?;
        let c = negate(&mul(&other.b, &self.q)?);
        Ok(ordering(two_radicals(&a, &b, &self.d, &c, &other.d)?))
    }

    /// Greatest binary64 not above this root, which is known to lie in [0, 1].
    fn floor_bits(&self) -> Result<u64> {
        match self.place {
            Place::At(k) | Place::After(k) => Ok(k),
            Place::Below | Place::Above => Err(arithmetic_range()),
        }
    }
}

struct Interval {
    lo: Root,
    hi: Root,
}

impl Interval {
    /// Select an interior binary64 using exactly directed endpoint rounding.
    fn parameter(&self) -> Result<Option<f64>> {
        let lo = self
            .lo
            .floor_bits()?
            .checked_add(1)
            .ok_or_else(arithmetic_range)?;
        let floor_hi = self.hi.floor_bits()?;
        let hi = if self.hi.compare(&Root::rational(f64::from_bits(floor_hi)))? == Ordering::Equal {
            floor_hi.checked_sub(1).ok_or_else(arithmetic_range)?
        } else {
            floor_hi
        };
        if lo > hi {
            return Ok(None);
        }
        let lower = f64::from_bits(lo);
        let upper = f64::from_bits(hi);
        // Rounding the arithmetic midpoint can reach a component's algebraic
        // boundary. Clamp its bit key to the already certified interior lattice.
        let middle = (lower + (upper - lower) * 0.5).to_bits();
        let span = hi.checked_sub(lo).ok_or_else(arithmetic_range)?;
        let offset = middle.saturating_sub(lo).min(span);
        let bounded = lo.checked_add(offset).ok_or_else(arithmetic_range)?;
        Ok(Some(f64::from_bits(bounded)))
    }
}

/// Retain a parameter where every exact quadratic [C, B, A] is strictly positive.
/// Each A is nonnegative; linear inequalities and constants are included.
/// Closed forbidden intervals are subtracted from (0, 1), preserving all gaps.
pub(super) fn retained_parameter(polynomials: &[[Scalar; 3]]) -> Result<Option<f64>> {
    // A covering early polynomial must not hide malformed later input.
    for [c, b, a] in polynomials {
        if !a.iter().chain(b).chain(c).all(|x| x.is_finite()) || exact::sign(a) < 0 {
            return Err(SolidError::invalid_input(
                OP,
                "invalid squared-affine strip polynomial",
            ));
        }
    }
    let mut kept = vec![Interval {
        lo: Root::rational(0.0),
        hi: Root::rational(1.0),
    }];
    for [c, b, a] in polynomials {
        let (a, b, c) = (
            compact(a.clone())?,
            compact(b.clone())?,
            compact(c.clone())?,
        );
        let sa = exact::sign(&a);
        if sa < 0 {
            return Err(SolidError::invalid_input(
                OP,
                "invalid squared-affine strip polynomial",
            ));
        }
        let blocked = if sa == 0 {
            let sb = exact::sign(&b);
            if sb == 0 {
                if exact::sign(&c) <= 0 {
                    return Ok(None);
                }
                continue;
            }
            let strip = Strip {
                c: &c,
                b: &b,
                a: &a,
            };
            let root = Root::of(&strip, Which::Line, &[])?;
            if sb > 0 {
                Interval {
                    lo: Root::rational(0.0),
                    hi: root,
                }
            } else {
                Interval {
                    lo: root,
                    hi: Root::rational(1.0),
                }
            }
        } else {
            let discriminant = sub(&mul(&b, &b)?, &scale(&mul(&a, &c)?, 4.0)?)?;
            if exact::sign(&discriminant) < 0 {
                continue;
            }
            let strip = Strip {
                c: &c,
                b: &b,
                a: &a,
            };
            Interval {
                lo: Root::of(&strip, Which::Lower, &discriminant)?,
                hi: Root::of(&strip, Which::Upper, &discriminant)?,
            }
        };
        let mut remainder = Vec::new();
        for interval in kept {
            if blocked.lo.compare(&interval.hi)? != Ordering::Less
                || blocked.hi.compare(&interval.lo)? != Ordering::Greater
            {
                remainder.push(interval);
                continue;
            }
            if interval.lo.compare(&blocked.lo)? == Ordering::Less {
                remainder.push(Interval {
                    lo: interval.lo.clone(),
                    hi: blocked.lo.clone(),
                });
            }
            if blocked.hi.compare(&interval.hi)? == Ordering::Less {
                remainder.push(Interval {
                    lo: blocked.hi.clone(),
                    hi: interval.hi,
                });
            }
        }
        kept = remainder;
        if kept.is_empty() {
            return Ok(None);
        }
    }
    let midpoint = Root::rational(0.5);
    for interval in &kept {
        if interval.lo.compare(&midpoint)? == Ordering::Less
            && midpoint.compare(&interval.hi)? == Ordering::Less
        {
            return Ok(Some(0.5));
        }
    }
    for interval in &kept {
        if let Some(parameter) = interval.parameter()? {
            return Ok(Some(parameter));
        }
    }
    Err(SolidError::invalid_input(
        OP,
        "retained band interval has no representable interior parameter",
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Whether every strip [c, b, a] is strictly positive at `t`, exactly.
    fn retained_at(polynomials: &[[Scalar; 3]], t: f64) -> bool {
        polynomials.iter().all(|[c, b, a]| {
            let strip = Strip { c, b, a };
            strip.sign_at(t).unwrap() > 0
        })
    }

    /// #15984: strips whose coefficients carry components 200 orders below the rest, as the
    /// feet of parallel chamfer bands do, were ordered by squaring twice, which took those
    /// components below the least exact product ("outside exact arithmetic range"). Each root
    /// is placed on the binary64 lattice by the strips' own signs, and two roots in different
    /// lattice steps need nothing more. t^2 - t + 3/16 excludes about [1/4, 3/4] and
    /// t^2 - 3/5 t + 2/25 about [1/5, 2/5], so (0, 1/5) is the lowest retained run. Their tails
    /// differ, so they do not cancel in the comparison of the two lower roots.
    #[test]
    fn strips_with_far_apart_components_are_ordered_on_the_lattice() {
        let tail = 1e-200;
        let polynomials = [
            [vec![tail, 0.1875], vec![-1.0], vec![1.0]],
            [vec![3.0 * tail, 0.08], vec![-0.6], vec![1.0]],
        ];
        let t = retained_parameter(&polynomials).unwrap().unwrap();
        assert!(t > 0.0 && t < 0.2, "{t}");
        assert!(retained_at(&polynomials, t), "{t}");
    }

    /// A strip whose upper root is exactly 0 (t^2, or the line 7 t) excludes only t = 0, which
    /// is never retained: the rest of (0, 1) stays, with no search towards 0. (t - 1/4)(t - 3/4)
    /// leaves (0, 1/4) as the lowest run, whose lattice midpoint is about 1/8.
    #[test]
    fn a_root_exactly_at_zero_excludes_nothing_inside() {
        let middle = [vec![0.1875], vec![-1.0], vec![1.0]];
        for at_zero in [[vec![], vec![], vec![1.0]], [vec![], vec![7.0], vec![]]] {
            let polynomials = [at_zero, middle.clone()];
            let t = retained_parameter(&polynomials).unwrap().unwrap();
            assert!((t - 0.125).abs() < 1e-15, "{t}");
            assert!(retained_at(&polynomials, t), "{t}");
        }
    }

    /// Two lines that meet at 1/3, between two binary64 parameters, exclude t <= 1/3 and
    /// t >= 1/3: nothing is retained. Both roots fall in the same lattice step, where their
    /// exact values decide that they are equal.
    #[test]
    fn two_strips_meeting_between_binary64_parameters_retain_nothing() {
        let polynomials = [
            [vec![-1.0], vec![3.0], vec![]],
            [vec![1.0], vec![-3.0], vec![]],
        ];
        assert_eq!(retained_parameter(&polynomials).unwrap(), None);
    }

    /// A root's place: at a binary64, strictly between two neighbours, or outside [0, 1].
    #[test]
    fn roots_are_placed_on_the_binary64_lattice() {
        let (c, b, a) = (vec![-1.0], vec![3.0], Vec::new());
        let third = Root::of(
            &Strip {
                c: &c,
                b: &b,
                a: &a,
            },
            Which::Line,
            &[],
        )
        .unwrap();
        assert_eq!(third.place, Place::After((1.0_f64 / 3.0).to_bits()));
        let (c, b) = (vec![-0.5], vec![1.0]);
        let half = Root::of(
            &Strip {
                c: &c,
                b: &b,
                a: &a,
            },
            Which::Line,
            &[],
        )
        .unwrap();
        assert_eq!(half.place, Place::At(0.5_f64.to_bits()));
        // (t + 1)(t - 2) has its roots outside [0, 1].
        let (c, b, a) = (vec![-2.0], vec![-1.0], vec![1.0]);
        let strip = Strip {
            c: &c,
            b: &b,
            a: &a,
        };
        let disc = vec![9.0];
        assert_eq!(
            Root::of(&strip, Which::Lower, &disc).unwrap().place,
            Place::Below
        );
        assert_eq!(
            Root::of(&strip, Which::Upper, &disc).unwrap().place,
            Place::Above
        );
        assert_eq!(third.compare(&half).unwrap(), Ordering::Less);
    }
}
