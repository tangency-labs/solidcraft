//! The interval `cad-geom` holds is the one this module had, bit for bit: every operation of
//! [`Interval`], outward rounding included, and the ray-box tests, against the old code kept
//! verbatim below as the oracle, over seeded inputs and the edge values (signed zeros,
//! subnormals, the extremes, infinities and NaN, unordered endpoints).

use super::{ray_bounds, ray_meets_triangle_bounds, Interval};

/// The kernel's interval and ray-box tests as they were before the move, verbatim (only the four
/// items `cad-geom` made public are opened to the tests here too).
#[allow(dead_code, clippy::all)]
mod oracle {
    use crate::geom::certified::{next_down, next_up};

    pub(super) fn zip<A, B, C, const N: usize>(
        a: [A; N],
        b: [B; N],
        mut combine: impl FnMut(A, B) -> C,
    ) -> [C; N]
    where
        B: Default,
    {
        let mut b = b.into_iter();
        a.map(|a| combine(a, b.next().unwrap_or_default()))
    }

    type I = Interval;

    /// An outward enclosure of a scalar quantity.
    #[derive(Clone, Copy, Debug, Default)]
    #[must_use]
    pub struct Interval {
        /// Lower enclosure endpoint.
        pub lo: f64,
        /// Upper enclosure endpoint.
        pub hi: f64,
    }

    impl Interval {
        /// Exactly zero.
        pub const ZERO: Self = Self::point(0.0);
        pub(super) const WHOLE: Self = Self {
            lo: f64::NEG_INFINITY,
            hi: f64::INFINITY,
        };
        /// The closed unit interval.
        pub const UNIT: Self = Self { lo: 0.0, hi: 1.0 };
        pub(super) const CENTERED: Self = Self { lo: -0.5, hi: 0.5 };

        /// A singleton with the supplied value as both endpoints.
        pub const fn point(value: f64) -> Self {
            Self {
                lo: value,
                hi: value,
            }
        }

        fn rounded(lo: f64, hi: f64) -> Self {
            if lo.is_finite() && hi.is_finite() && lo <= hi {
                Self {
                    lo: -next_up(-lo),
                    hi: next_up(hi),
                }
            } else {
                Self::WHOLE
            }
        }

        /// Whether both endpoints are finite and ordered.
        pub fn is_finite(self) -> bool {
            self.lo.is_finite() && self.hi.is_finite() && self.lo <= self.hi
        }

        /// The range of the square, retaining its zero lower bound across the origin.
        pub fn square(self) -> Self {
            if !self.is_finite() {
                return Self::WHOLE;
            }
            let low = if self.lo <= 0.0 && self.hi >= 0.0 {
                0.0
            } else {
                self.lo.abs().min(self.hi.abs())
            };
            let high = self.lo.abs().max(self.hi.abs());
            Self {
                lo: next_down(low * low).max(0.0),
                hi: next_up(high * high),
            }
        }
        /// The positive square root of a nonnegative finite interval.
        pub fn sqrt(self) -> Self {
            if !self.is_finite() || self.lo < 0.0 {
                Self::WHOLE
            } else {
                Self {
                    lo: next_down(self.lo.sqrt()).max(0.0),
                    hi: next_up(self.hi.sqrt()),
                }
            }
        }

        pub(super) fn is_zero(self) -> bool {
            self.lo == 0.0 && self.hi == 0.0
        }

        pub(super) fn contains_zero(self) -> bool {
            self.lo <= 0.0 && self.hi >= 0.0
        }

        /// An enclosure of all sums.
        #[allow(clippy::should_implement_trait)]
        pub fn add(self, other: Self) -> Self {
            if self.is_zero() {
                other
            } else if other.is_zero() {
                self
            } else {
                Self::rounded(self.lo + other.lo, self.hi + other.hi)
            }
        }

        fn neg(self) -> Self {
            Self {
                lo: -self.hi,
                hi: -self.lo,
            }
        }

        /// An enclosure of all differences.
        #[allow(clippy::should_implement_trait)]
        pub fn sub(self, other: Self) -> Self {
            if self.is_finite() && self.lo == self.hi && self.lo == other.lo && self.lo == other.hi
            {
                Self::ZERO
            } else {
                self.add(other.neg())
            }
        }

        fn products(values: [f64; 4]) -> Self {
            if values.iter().any(|value| !value.is_finite()) {
                return Self::WHOLE;
            }
            Self::rounded(
                values.into_iter().fold(f64::INFINITY, f64::min),
                values.into_iter().fold(f64::NEG_INFINITY, f64::max),
            )
        }

        /// An enclosure of all products.
        #[allow(clippy::should_implement_trait)]
        pub fn mul(self, other: Self) -> Self {
            if !self.is_finite() || !other.is_finite() {
                Self::WHOLE
            } else if self.is_zero() || other.is_zero() {
                Self::ZERO
            } else {
                Self::products([
                    self.lo * other.lo,
                    self.lo * other.hi,
                    self.hi * other.lo,
                    self.hi * other.hi,
                ])
            }
        }

        /// An enclosure after multiplication by a scalar.
        pub fn scale(self, factor: f64) -> Self {
            if factor == 1.0 {
                self
            } else if factor == -1.0 {
                self.neg()
            } else {
                self.mul(Self::point(factor))
            }
        }

        /// An enclosure of all quotients, unbounded when the divisor contains zero.
        #[allow(clippy::should_implement_trait)]
        pub fn div(self, other: Self) -> Self {
            if !self.is_finite() || !other.is_finite() || other.contains_zero() {
                Self::WHOLE
            } else if other.lo == 1.0 && other.hi == 1.0 {
                self
            } else if other.lo == -1.0 && other.hi == -1.0 {
                self.neg()
            } else if self.is_zero() {
                Self::ZERO
            } else {
                Self::products([
                    self.lo / other.lo,
                    self.lo / other.hi,
                    self.hi / other.lo,
                    self.hi / other.hi,
                ])
            }
        }

        /// The smallest interval covering both enclosures.
        pub fn hull(self, other: Self) -> Self {
            Self {
                lo: self.lo.min(other.lo),
                hi: self.hi.max(other.hi),
            }
        }

        /// The overlap, when the intervals have a point in common.
        pub fn intersect(self, other: Self) -> Option<Self> {
            let result = Self {
                lo: self.lo.max(other.lo),
                hi: self.hi.min(other.hi),
            };
            (result.lo <= result.hi).then_some(result)
        }

        /// The midpoint, calculated without overflow for finite endpoints.
        pub fn midpoint(self) -> f64 {
            self.lo * 0.5 + self.hi * 0.5
        }

        /// The endpoints, from low to high.
        pub fn pair(self) -> [f64; 2] {
            [self.lo, self.hi]
        }
    }

    /// Intersect an enclosed box with a ray's parameter range using outward intervals.
    pub fn ray_bounds(
        bounds: [I; 3],
        origin: [f64; 3],
        direction: [f64; 3],
        mut depth: I,
    ) -> Option<I> {
        for ((bound, origin), direction) in bounds.into_iter().zip(origin).zip(direction) {
            if direction == 0.0 {
                if origin < bound.lo || bound.hi < origin {
                    return None;
                }
            } else {
                let slab = bound.sub(I::point(origin)).div(I::point(direction));
                depth = depth.intersect(slab)?;
            }
        }
        Some(depth)
    }

    /// Whether the forward ray can meet the coordinate bounds of a triangle.
    pub fn ray_meets_triangle_bounds(
        [a, b, c]: [[f64; 3]; 3],
        origin: [f64; 3],
        direction: [f64; 3],
    ) -> bool {
        let bounds = zip(zip(a, b, |a, b| [a, b]), c, |[a, b], c| I {
            lo: a.min(b).min(c),
            hi: a.max(b).max(c),
        });
        ray_bounds(
            bounds,
            origin,
            direction,
            I {
                lo: 0.0,
                hi: f64::INFINITY,
            },
        )
        .is_some()
    }
}

fn bits(i: Interval) -> [u64; 2] {
    [i.lo.to_bits(), i.hi.to_bits()]
}

fn old_bits(i: oracle::Interval) -> [u64; 2] {
    [i.lo.to_bits(), i.hi.to_bits()]
}

fn old(i: Interval) -> oracle::Interval {
    oracle::Interval { lo: i.lo, hi: i.hi }
}

const EDGES: [f64; 22] = [
    0.0,
    -0.0,
    1.0,
    -1.0,
    0.5,
    -0.5,
    2.0,
    1e-300,
    -1e-300,
    f64::MIN_POSITIVE,
    -f64::MIN_POSITIVE,
    5e-324,
    -5e-324,
    f64::MAX,
    f64::MIN,
    f64::EPSILON,
    1.0 + f64::EPSILON,
    1e300,
    -1e300,
    f64::INFINITY,
    f64::NEG_INFINITY,
    f64::NAN,
];

struct Seeded(u64);

impl Seeded {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    /// A value from the edge list, a unit-range value or one of any finite magnitude.
    fn value(&mut self) -> f64 {
        let pick = self.next();
        match pick % 8 {
            0 => EDGES[(pick >> 8) as usize % EDGES.len()],
            1..=3 => (self.next() >> 11) as f64 / (1u64 << 53) as f64 * 4.0 - 2.0,
            4 => (self.next() >> 11) as f64 / (1u64 << 53) as f64 * 2e-12 - 1e-12,
            _ => {
                let mantissa = (self.next() >> 11) as f64 / (1u64 << 53) as f64 + 1.0;
                // 2^-600 ..= 2^599, built from its biased exponent (600 below to 599 above 1023).
                let power = f64::from_bits((self.next() % 1200 + 423) << 52);
                let sign = if self.next() & 1 == 0 { 1.0 } else { -1.0 };
                sign * mantissa * power
            }
        }
    }

    /// Mostly ordered intervals, some points, some unordered or non-finite.
    fn interval(&mut self) -> Interval {
        let [a, b] = [self.value(), self.value()];
        match self.next() % 6 {
            0 => Interval::point(a),
            1 => Interval { lo: a, hi: b },
            _ => Interval {
                lo: a.min(b),
                hi: a.max(b),
            },
        }
    }
}

#[test]
fn the_moved_interval_is_the_old_one_bit_for_bit() {
    assert_eq!(bits(Interval::ZERO), old_bits(oracle::Interval::ZERO));
    assert_eq!(bits(Interval::UNIT), old_bits(oracle::Interval::UNIT));
    assert_eq!(bits(Interval::WHOLE), old_bits(oracle::Interval::WHOLE));
    assert_eq!(
        bits(Interval::CENTERED),
        old_bits(oracle::Interval::CENTERED)
    );
    assert_eq!(
        bits(Interval::default()),
        old_bits(oracle::Interval::default())
    );
    let mut seed = Seeded(0x2b99_2ddf_a232_49d6);
    let mut cases = 0usize;
    let mut pairs: Vec<[Interval; 2]> = Vec::new();
    for &a in &EDGES {
        for &b in &EDGES {
            pairs.push([
                Interval {
                    lo: a.min(b),
                    hi: a.max(b),
                },
                Interval { lo: b, hi: a },
            ]);
        }
    }
    for _ in 0..40_000 {
        pairs.push([seed.interval(), seed.interval()]);
    }
    for [a, b] in pairs {
        let (oa, ob) = (old(a), old(b));
        let f = seed.value();
        assert_eq!(
            bits(Interval::point(a.lo)),
            old_bits(oracle::Interval::point(a.lo))
        );
        assert_eq!(a.is_finite(), oa.is_finite(), "{a:?}");
        assert_eq!(a.is_zero(), oa.is_zero(), "{a:?}");
        assert_eq!(a.contains_zero(), oa.contains_zero(), "{a:?}");
        assert_eq!(bits(a.square()), old_bits(oa.square()), "square {a:?}");
        assert_eq!(bits(a.sqrt()), old_bits(oa.sqrt()), "sqrt {a:?}");
        assert_eq!(bits(a.add(b)), old_bits(oa.add(ob)), "{a:?} + {b:?}");
        assert_eq!(bits(a.sub(b)), old_bits(oa.sub(ob)), "{a:?} - {b:?}");
        assert_eq!(bits(a.mul(b)), old_bits(oa.mul(ob)), "{a:?} * {b:?}");
        assert_eq!(bits(a.div(b)), old_bits(oa.div(ob)), "{a:?} / {b:?}");
        for factor in [f, 1.0, -1.0, 0.0] {
            assert_eq!(
                bits(a.scale(factor)),
                old_bits(oa.scale(factor)),
                "{a:?} x {factor:e}"
            );
        }
        assert_eq!(bits(a.hull(b)), old_bits(oa.hull(ob)), "hull {a:?} {b:?}");
        assert_eq!(
            a.intersect(b).map(bits),
            oa.intersect(ob).map(old_bits),
            "intersect {a:?} {b:?}"
        );
        assert_eq!(a.midpoint().to_bits(), oa.midpoint().to_bits(), "{a:?}");
        assert_eq!(a.pair().map(f64::to_bits), oa.pair().map(f64::to_bits));
        cases += 1;
    }
    assert!(cases > 40_000);
}

#[test]
fn the_moved_ray_box_tests_are_the_old_ones_bit_for_bit() {
    let mut seed = Seeded(0x7f4a_7c15_9e37_79b9);
    let mut met = [0usize; 2];
    for case in 0..20_000 {
        // Small coordinates so that rays often meet the boxes; every fourth case takes any value.
        let value = |seed: &mut Seeded| {
            if case % 4 == 0 {
                seed.value()
            } else {
                ((seed.next() >> 11) as f64 / (1u64 << 53) as f64 * 4.0 - 2.0)
                    * if seed.next() % 7 == 0 { 0.0 } else { 1.0 }
            }
        };
        let triangle: [[f64; 3]; 3] =
            core::array::from_fn(|_| core::array::from_fn(|_| value(&mut seed)));
        let origin: [f64; 3] = core::array::from_fn(|_| value(&mut seed));
        let direction: [f64; 3] = core::array::from_fn(|_| value(&mut seed));
        let new = ray_meets_triangle_bounds(triangle, origin, direction);
        assert_eq!(
            new,
            oracle::ray_meets_triangle_bounds(triangle, origin, direction),
            "{triangle:?} {origin:?} {direction:?}"
        );
        met[usize::from(new)] += 1;
        let bounds: [Interval; 3] = core::array::from_fn(|_| seed.interval());
        let depth = seed.interval();
        assert_eq!(
            ray_bounds(bounds, origin, direction, depth).map(bits),
            oracle::ray_bounds(bounds.map(old), origin, direction, old(depth)).map(old_bits),
            "{bounds:?} {origin:?} {direction:?} {depth:?}"
        );
    }
    assert!(
        met[0] > 1_000 && met[1] > 1_000,
        "both answers covered: {met:?}"
    );
}
