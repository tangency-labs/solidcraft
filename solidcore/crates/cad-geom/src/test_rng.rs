//! A fixed-seed generator for the crate's fuzz tests (xorshift64*), so a failing case replays
//! exactly, with no dependency: values spread from tiny to huge, and points about the origin.

use cad_values::Vec2;

/// The generator; [`Rng::new`] with a test's own seed.
pub(crate) struct Rng(u64);

impl Rng {
    pub(crate) fn new(seed: u64) -> Rng {
        Rng(seed.max(1))
    }

    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    /// A number spread evenly over `lo..hi`.
    pub(crate) fn range(&mut self, lo: f64, hi: f64) -> f64 {
        let unit = f64::from(u32::try_from(self.next() >> 32).unwrap_or(0)) / 4_294_967_296.0;
        lo + (hi - lo) * unit
    }

    /// One of `n` choices.
    pub(crate) fn pick(&mut self, n: usize) -> usize {
        usize::try_from(self.next() % u64::try_from(n.max(1)).unwrap_or(1)).unwrap_or(0)
    }

    /// A positive size from a millionth to a million, about as often in each decade.
    pub(crate) fn wide(&mut self) -> f64 {
        const DECADES: [f64; 13] = [
            1e-6, 1e-5, 1e-4, 1e-3, 1e-2, 1e-1, 1.0, 1e1, 1e2, 1e3, 1e4, 1e5, 1e6,
        ];
        DECADES[self.pick(DECADES.len())] * self.range(1.0, 10.0)
    }

    /// A point with each coordinate in `-r..r`.
    pub(crate) fn point(&mut self, r: f64) -> Vec2 {
        Vec2::new(self.range(-r, r), self.range(-r, r))
    }
}
