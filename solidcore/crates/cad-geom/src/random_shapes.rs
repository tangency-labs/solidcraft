//! Seeded random primitives for robustness checks (`solidcraft-cli fuzz`, docs/robustness.md): a
//! small random generator ([`Rng`]) and the primitives the boolean check places on a coarse grid
//! ([`Shape`], [`boolean_shapes`]), so coincident faces and tangencies come up often. Plain
//! numbers, so any build (with or without a kernel) draws the same shapes for a seed; building them
//! and running the booleans are the kernel's.

use serde::Serialize;

/// xorshift64*: small, fast, and the same everywhere (wasm included).
#[derive(Clone, Debug)]
pub struct Rng(u64);

impl Rng {
    /// The generator for `seed` (nearby seeds spread apart, never zero).
    #[must_use]
    pub fn new(seed: u64) -> Rng {
        // Spread nearby seeds apart (splitmix64), never zero.
        let mut z = seed.wrapping_add(0x9E37_79B9_7F4A_7C15);
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        Rng((z ^ (z >> 31)) | 1)
    }

    /// The next 64 random bits.
    pub fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    /// 0…n−1 (0 when n is 0).
    pub fn below(&mut self, n: usize) -> usize {
        if n == 0 {
            0
        } else {
            (self.next_u64() % n as u64) as usize
        }
    }

    /// In [0, 1).
    pub fn unit(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 / (1u64 << 53) as f64
    }

    /// True with probability `p`.
    pub fn chance(&mut self, p: f64) -> bool {
        self.unit() < p
    }

    /// One of `xs` (none when it is empty).
    pub fn pick<T: Copy>(&mut self, xs: &[T]) -> Option<T> {
        xs.get(self.below(xs.len())).copied()
    }

    /// A multiple of `step` in [lo, hi].
    pub fn grid(&mut self, lo: f64, hi: f64, step: f64) -> f64 {
        let n = ((hi - lo) / step).floor().max(0.0) as usize;
        lo + step * self.below(n + 1) as f64
    }
}

/// A primitive used by the boolean checks, as plain data (so a failure can be written down).
#[derive(Clone, Debug, Serialize)]
pub enum Shape {
    /// A box between corners `a` and `b`.
    Box {
        /// One corner.
        a: [f64; 3],
        /// The opposite corner.
        b: [f64; 3],
    },
    /// A cylinder on `base` along the unit `axis`.
    Cylinder {
        /// The centre of its base.
        base: [f64; 3],
        /// Its unit axis.
        axis: [f64; 3],
        /// Its radius.
        radius: f64,
        /// Its height along the axis.
        height: f64,
    },
    /// A sphere.
    Sphere {
        /// Its centre.
        center: [f64; 3],
        /// Its radius.
        radius: f64,
    },
    /// A torus about the z axis through `center`.
    Torus {
        /// Its centre.
        center: [f64; 3],
        /// Its major radius.
        major: f64,
        /// Its minor radius.
        minor: f64,
    },
}

impl Shape {
    /// A random primitive on a 2.5 mm grid in a 30 mm cube. The draws are made in a fixed order,
    /// so a seed gives the same shape in every build.
    fn random(r: &mut Rng) -> Shape {
        let g = 2.5;
        let mut p = || {
            [
                r.grid(0.0, 30.0, g),
                r.grid(0.0, 30.0, g),
                r.grid(0.0, 30.0, g),
            ]
        };
        let at = p();
        match r.below(10) {
            0..=4 => {
                let size = [
                    r.grid(5.0, 30.0, g),
                    r.grid(5.0, 30.0, g),
                    r.grid(5.0, 30.0, g),
                ];
                Shape::Box {
                    a: at,
                    b: [at[0] + size[0], at[1] + size[1], at[2] + size[2]],
                }
            }
            5..=7 => {
                let axis = r
                    .pick(&[[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]])
                    .unwrap_or([0.0, 0.0, 1.0]);
                Shape::Cylinder {
                    base: at,
                    axis,
                    radius: r.grid(2.5, 10.0, g),
                    height: r.grid(5.0, 30.0, g),
                }
            }
            8 => Shape::Sphere {
                center: at,
                radius: r.grid(2.5, 12.5, g),
            },
            _ => {
                let minor = r.grid(2.5, 5.0, g);
                Shape::Torus {
                    center: at,
                    major: minor + r.grid(2.5, 10.0, g),
                    minor,
                }
            }
        }
    }
}

/// The two primitives the boolean check uses for a seed.
#[must_use]
pub fn boolean_shapes(seed: u64) -> (Shape, Shape) {
    let mut r = Rng::new(seed);
    (Shape::random(&mut r), Shape::random(&mut r))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A seed's shapes are fixed: a saved failure names its seed, so the draws and their order
    /// must not change. Pinned for seeds 1 and 7 (a cylinder, a box, a torus) as the boolean check
    /// drew them before the sampler moved here from kernel-api.
    #[test]
    fn a_seed_draws_the_same_shapes() {
        let (a, b) = boolean_shapes(1);
        assert!(
            matches!(
                a,
                Shape::Cylinder {
                    base: [15.0, 25.0, 22.5],
                    axis: [0.0, 0.0, 1.0],
                    radius: 7.5,
                    height: 22.5
                }
            ),
            "{a:?}"
        );
        assert!(
            matches!(
                b,
                Shape::Box {
                    a: [22.5, 22.5, 30.0],
                    b: [27.5, 50.0, 45.0]
                }
            ),
            "{b:?}"
        );
        let (a, b) = boolean_shapes(7);
        assert!(
            matches!(
                a,
                Shape::Cylinder {
                    base: [7.5, 0.0, 15.0],
                    axis: [1.0, 0.0, 0.0],
                    radius: 2.5,
                    height: 30.0
                }
            ),
            "{a:?}"
        );
        assert!(
            matches!(
                b,
                Shape::Torus {
                    center: [10.0, 17.5, 25.0],
                    major: 7.5,
                    minor: 5.0
                }
            ),
            "{b:?}"
        );
    }
}
