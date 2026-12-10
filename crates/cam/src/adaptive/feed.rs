//! Feed modulation from the measured engagement of each segment.
//!
//! `f = feeds.cut / (2 sqrt(x (1 − x)))` with `x = ae / D` boosts the feed on a light cut, where
//! `ae` is the radial depth the segment's own measured arc stands for. The expression is
//! symmetric in `x`, so on its own it would boost the heaviest cut — a full slot — as much as the
//! lightest; the boost is therefore applied only below half a diameter, and at and above `D/2`
//! the operation's own feed stands. No move ever runs above the cap.

/// The feed of a cutting move, from the radial depth `ae` its measured arc stands for.
///
/// A cut so light there is no chip to thin (`ae → 0`) runs at the cap; a cut so heavy the
/// relation has no meaning (at or above half a diameter) runs at the operation's feed; the cap
/// binds either way.
pub(crate) fn chip_thinning(base: f64, ae: f64, diameter: f64, max_feed: f64) -> f64 {
    let x = if diameter > 0.0 { ae / diameter } else { 0.5 };
    if !(x < 0.5) {
        return base.min(max_feed);
    }
    let x = x.clamp(1e-9, 0.5 - 1e-9);
    let k = 2.0 * (x * (1.0 - x)).sqrt();
    let feed = if k > 1e-9 { base / k } else { max_feed };
    if feed.is_finite() { feed.clamp(1e-6, max_feed) } else { max_feed }
}
