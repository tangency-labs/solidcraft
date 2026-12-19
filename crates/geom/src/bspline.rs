//! The spline types: `solidcore_nurbs::spline` (tensor NURBS surfaces, NURBS curves, knot
//! insertion, Bézier extraction), moved there from here so the applications and the kernel share
//! one spline implementation. Re-exported under this path so callers keep compiling while they
//! move to `solidcore_nurbs::spline` area by area.
pub use solidcore_nurbs::spline::*;

#[cfg(test)]
pub(crate) mod tests {
    /// A small deterministic generator for test data (a copy of solidcore-nurbs' test one, for
    /// geom's own tests).
    pub(crate) struct Lcg(pub(crate) u64);
    impl Lcg {
        pub(crate) fn unit(&mut self) -> f64 {
            self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (self.0 >> 11) as f64 / (1u64 << 53) as f64
        }
    }
}
