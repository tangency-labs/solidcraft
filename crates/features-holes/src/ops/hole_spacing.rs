//! The spacing of round items that share one axis direction: holes along a row or round a
//! bolt circle, by their centres and axes ([`crate::hole_spacing::spacing`]), measured to the
//! kernel's zone tolerance for a model of the pattern's size.

use solidcraft_kernel_api::Probes;

pub use crate::hole_spacing::{MAX_ITEMS, Pattern, PitchCircle, Refused, Spacing};

/// The spacing of round items, each its centre and its axis direction: the pattern their
/// centres make in the plane square to the axis, their order along or round it, each
/// neighbouring pair's centre-to-centre gap, the span, and the pitch where the gaps are even.
///
/// # Errors
/// [`Refused`] for fewer than two or more than [`MAX_ITEMS`] items, a value that is not finite,
/// axes that are not parallel, and two items that share one centre.
pub fn spacing<K: Probes>(kernel: &K, items: &[([f64; 3], [f64; 3])]) -> Result<Spacing, Refused> {
    crate::hole_spacing::spacing(items, |size| kernel.zone_tolerance_for_size(size))
}
