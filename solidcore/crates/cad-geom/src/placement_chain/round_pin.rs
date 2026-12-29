//! Translation of one round pin after seating on a plane.
//!
//! The pin and bore axes are normal to the plane. The pin centre can occupy a disk
//! of radius (bore diameter − pin diameter) / 2 about the bore centre. On any one
//! in-plane axis both extremes are attained with zero transverse offset. This
//! range can supply one [shift](super::Link::Shift) in a placement chain. Two
//! projections of the same disk cannot be varied independently.
//!
//! Deviations: none (no upstream counterpart). No recursion.

use crate::det::two_sum;
use crate::interval::{Ivl, next_down, next_up};

/// How the pin is located along the measured axis.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Seating {
    /// Leave the position open, with no assumed distribution.
    Free,
    /// Align the two centres.
    Centered,
    /// Push along the positive axis until the pin touches the bore.
    PositiveStop,
    /// Push along the negative axis until the pin touches the bore.
    NegativeStop,
}

/// A signed offset from the bore centre and its check against the given limits.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Offset {
    /// The smallest enclosing interval in mm, for a range or a single position.
    pub range: Ivl,
    /// Every offset in this result meets both limits, including equality.
    pub within_limits: bool,
}

/// Whether the parts assemble and where the pin can lie.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Location {
    /// The pin is larger than the bore. No seating rule can place it.
    Interference,
    /// The pin fits, possibly with zero clearance.
    Fits {
        /// All attainable offsets, independent of the seating rule.
        travel: Offset,
        /// The position selected by the rule, absent for [`Seating::Free`].
        seated: Option<Offset>,
    },
}

/// An invalid input to [`locate`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// Either diameter is nonpositive or nonfinite.
    Diameter,
    /// The limits are reversed or contain NaN.
    Limits,
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Diameter => "the pin and bore diameters must be finite and positive",
            Self::Limits => "the offset limits must be numbers in ascending order",
        })
    }
}

impl std::error::Error for Refusal {}

/// Check the full travel and the chosen position against signed limits in mm.
/// Dimensions are realised diameters in mm. An infinite limit leaves that side open.
///
/// # Errors
/// [`Refusal`] for invalid diameters or limits. Interference is a physical result.
pub fn locate(
    pin_diameter: f64,
    bore_diameter: f64,
    seating: Seating,
    limits: Ivl,
) -> Result<Location, Refusal> {
    if ![pin_diameter, bore_diameter]
        .into_iter()
        .all(|d| d.is_finite() && d > 0.0)
    {
        return Err(Refusal::Diameter);
    }
    if limits.lo.is_nan() || limits.hi.is_nan() || limits.lo > limits.hi {
        return Err(Refusal::Limits);
    }
    if pin_diameter > bore_diameter {
        return Ok(Location::Interference);
    }

    // Keep an exactly representable stop exact, including a zero-clearance fit.
    // TwoSum retains the subtraction error. Halving can round only at the
    // subnormal boundary, where doubling the result recovers that error's sign.
    let (gap, error) = two_sum(bore_diameter, -pin_diameter);
    let radius = gap * 0.5;
    let residual = (gap - 2.0 * radius) + error;
    let stop = if residual > 0.0 {
        Ivl::new(radius, next_up(radius))
    } else if residual < 0.0 {
        Ivl::new(next_down(radius), radius)
    } else {
        Ivl::from(radius)
    };
    // Adjacent floats leave no representable limit between the enclosed ends.
    let check = |range: Ivl| Offset {
        within_limits: limits.lo <= range.lo && range.hi <= limits.hi,
        range,
    };
    let seated = match seating {
        Seating::Free => None,
        Seating::Centered => Some(check(Ivl::from(0.0))),
        Seating::PositiveStop => Some(check(stop)),
        Seating::NegativeStop => Some(check(Ivl::new(-stop.hi, -stop.lo))),
    };
    Ok(Location::Fits {
        travel: check(Ivl::new(-stop.hi, stop.hi)),
        seated,
    })
}
