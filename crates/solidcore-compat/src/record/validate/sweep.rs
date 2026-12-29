// Written for solidcorex. Apache-2.0.
//! Why a sweep definition is not well formed: the pin's `SweepDefinition::validate` rules, one
//! cause each (the knots, points, weights and numbers of its profile share the body's causes).

use core::fmt;

/// Why a sweep definition is not well formed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum SweepWhy {
    /// The profile is not a spline or a rational spline.
    Profile,
    /// The axis is not a unit vector within 1e-9.
    Axis,
    /// The screw's pitch is zero.
    Pitch,
    /// A radial law has no angles, more than the pin's `MAX_LAW`, or not one offset per angle.
    LawCounts,
    /// A radial law's angles do not ascend strictly.
    LawAngles,
    /// A radial law's direction is not a unit vector square to the axis, within 1e-9.
    LawDirection,
    /// Fewer than two stations, or more than the pin's `MAX_STATIONS`.
    Stations,
    /// Not one half angle per span of the stations.
    HalfAngleCount,
    /// The stations do not ascend strictly.
    StationOrder,
    /// A half angle not above zero or past an eighth of a turn's span.
    HalfAngle,
    /// The bound is not finite, or outside 0 to 1000 mm.
    Bound,
    /// The map has a zero scale.
    MapScale,
}

impl fmt::Display for SweepWhy {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Profile => "a sweep's profile is a spline",
            Self::Axis => "a sweep's axis is a unit vector",
            Self::Pitch => "a screw's pitch is not zero",
            Self::LawCounts => "a radial law has an offset at each of its angles",
            Self::LawAngles => "a radial law's angles ascend strictly",
            Self::LawDirection => "a radial law's direction is a unit vector square to the axis",
            Self::Stations => "a sweep has two to 12001 stations",
            Self::HalfAngleCount => "a sweep has one half angle per span",
            Self::StationOrder => "a sweep's stations ascend strictly",
            Self::HalfAngle => {
                "a sweep's spans turn more than nothing and at most an eighth of a turn"
            }
            Self::Bound => "a sweep's bound is finite, 0 to 1000 mm",
            Self::MapScale => "a sweep's map has non-zero scales",
        })
    }
}
