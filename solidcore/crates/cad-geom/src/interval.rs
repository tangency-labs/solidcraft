//! Certified intervals: an outward enclosure of a real quantity, its arithmetic rounded outward
//! by one ulp at each step (`next_up` / `next_down`, `solidcore-numerics`' one copy), and the ray-box test
//! a mesh pick uses to skip triangles a ray cannot meet. It is solidcore's ray proof interval
//! (`solidcore_kernel::eval::ray_tensor::Interval`, which re-exports this one), moved here
//! unchanged so an application tests a ray against a mesh with the same arithmetic and no kernel.
//! solidcore's tests pin it bit for bit, outward rounding included, to the code it came from.
//!
//! [`Ivl`] is the other certified interval: its arithmetic widens each end by twice the rounding
//! error of the operation (`round_down` / `round_up`), and it is the one the kernel's proofs and
//! an application's certified bounds compute with (solidcore's `blend::fillet_section::interval`
//! re-exports it).

pub use rounded::{
    ATAN2_ERR, Ivl, UNIT, atan2_enclosed, cmax, cmin, gamma, norm3_upper, round_down, round_up,
    sin_cos_certified, tan_certified,
};
pub use solidcore_numerics::{next_down, next_up};

pub mod box3;
mod rounded;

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
    /// The whole line: the enclosure of a value nothing bounds.
    pub const WHOLE: Self = Self {
        lo: f64::NEG_INFINITY,
        hi: f64::INFINITY,
    };
    /// The closed unit interval.
    pub const UNIT: Self = Self { lo: 0.0, hi: 1.0 };
    /// The interval of half-widths about a midpoint, `[-0.5, 0.5]`.
    pub const CENTERED: Self = Self { lo: -0.5, hi: 0.5 };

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

    /// Whether both endpoints are exactly zero.
    pub fn is_zero(self) -> bool {
        self.lo == 0.0 && self.hi == 0.0
    }

    /// Whether zero lies within the closed interval.
    pub fn contains_zero(self) -> bool {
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
        if self.is_finite() && self.lo == self.hi && self.lo == other.lo && self.lo == other.hi {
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

type I = Interval;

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
    let (mut b, mut c) = (b.into_iter(), c.into_iter());
    let bounds = a.map(|a| {
        let (b, c) = (b.next().unwrap_or_default(), c.next().unwrap_or_default());
        I {
            lo: a.min(b).min(c),
            hi: a.max(b).max(c),
        }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rounded_box_length_encloses_a_component_crossing_zero() {
        let vector = [Ivl::new(-4.0, 2.0), Ivl::from(3.0), Ivl::from(0.0)];
        let squared = box3::norm_squared(vector);
        assert!(squared.lo > 8.9 && squared.lo <= 9.0);
        assert!(squared.hi >= 25.0 && squared.hi < 25.1);
        let length = box3::norm(vector);
        assert!(length.lo <= 3.0 && length.hi >= 5.0);
    }

    #[test]
    fn triangle_bounds_keep_tiny_crossings_and_reject_parallel_misses() {
        let vertices = [[0.0, 0.0, 1.0], [1e-12, 0.0, 1.0], [0.0, 1e-12, 1.0]];
        assert!(ray_meets_triangle_bounds(
            vertices,
            [1e-13, 1e-13, 0.0],
            [0.0, 0.0, 1.0]
        ));
        assert!(!ray_meets_triangle_bounds(
            vertices,
            [1e-11, 1e-13, 0.0],
            [0.0, 0.0, 1.0]
        ));
        assert!(!ray_meets_triangle_bounds(
            vertices,
            [1e-13, 1e-13, 2.0],
            [0.0, 0.0, 1.0]
        ));
    }
}
