//! Why a datum construction refuses, in solidcore's terms: two planes that do not meet in a
//! line, three points that span no plane, an edge whose curve is not straight.
//!
//! Upstream: none. The datum constructions ([`crate::geom::datum`]) are solidcore's own;
//! SMLib has no counterpart, so no failure stands for an upstream status.
//!
//! | Rust                         | Status difftest compares   |
//! |------------------------------|----------------------------|
//! | [`DatumFailure`] of the wrong kind or out of range | `SM_ERR_INVALID_INPUT` |
//! | [`DatumFailure`] of a degenerate datum | `SM_ERR` |
//!
//! Deviations: not upstream. Every refusal is decided from the model's tolerances
//! ([`crate::geom::datum::Tolerances`]); none names an entity (the caller knows which edge or
//! face it passed).

use super::{ErrorKind, Failure, Reason, SM_ERR, SM_ERR_INVALID_INPUT};

/// Why a datum construction refuses. Exhaustive on purpose: a caller that maps each refusal to
/// its own (ops' `DatumRefusal`) fails to compile when one is added, so none drifts to a status.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum DatumFailure {
    /// Two planes are parallel: they meet in no line (or in every point, when they coincide).
    ParallelPlanes,
    /// Two lines are parallel: they have no one pair of closest points (or a third plane is
    /// parallel to the line two others meet in).
    ParallelLines,
    /// A line is parallel to a plane: it meets it nowhere, or lies in it.
    LineParallelToPlane,
    /// A line is square to a plane: every plane through the line is square to it, so none is
    /// singled out.
    LineSquareToPlane,
    /// Two points coincide.
    CoincidentPoints,
    /// Three points lie on one line: every plane through the line holds them.
    CollinearPoints,
    /// A point lies on an axis (or at a centre) where the construction has no one answer: every
    /// plane through the axis holds it, or every point of a ring is as near.
    PointOnAxis,
    /// Two lines are skew: no plane holds both.
    NotCoplanar,
    /// The curve is not straight within the linear tolerance.
    NotStraight,
    /// The curve is not a circle or an arc of one within the linear tolerance.
    NotCircular,
    /// The surface has no axis: it is not a cylinder, cone or torus (a sphere, turned about no
    /// axis, refuses so too).
    NoAxis,
    /// The surface has no centre: it is not a sphere or a torus.
    NoCentre,
    /// The surface is not one of the analytic kinds (plane, cylinder, cone, sphere, torus).
    NotAnalytic,
    /// A fraction of the way along a curve outside 0 (its start) to 1 (its end).
    PastEnd {
        /// The fraction asked.
        fraction: f64,
    },
    /// A reference direction is parallel to the surface's axis: it picks out no direction
    /// round the axis.
    ReferenceAlongAxis,
    /// The axes of two cylinders are not parallel: no one rule picks a plane that touches both.
    AxesNotParallel,
    /// No plane touches both cylinders: one lies inside the other, or they share an axis.
    NoSharedTangent,
    /// A point lies behind a cone's apex, on the axis's far side from the cone: the cone has no
    /// surface at its height.
    BehindApex,
    /// The tolerance asks for a length narrower than the curve's certified length can be: the
    /// brackets of [`crate::curve::curve::Curve::length_bound`] are no narrower than `floor`
    /// (the pieces' rounding, summed, which halving does not narrow), and the point a fraction
    /// along the curve needs them `asked` wide.
    LengthBelowFloor {
        /// The width of bracket the tolerance needs.
        asked: f64,
        /// The narrowest bracket the curve's certified length reaches.
        floor: f64,
    },
    /// An arc-length solve did not converge, so no parameter is enclosed at the length asked.
    ArcLengthNotSolved,
    /// A direction has no length.
    NoDirection,
    /// There are no points to choose from (the nearest of none).
    NoPoints,
    /// A chain of curves is not connected head to tail: piece `after` does not end within the
    /// linear tolerance of where piece `after + 1` starts.
    ChainNotConnected {
        /// The piece whose end is apart from the next piece's start.
        after: usize,
    },
}

impl DatumFailure {
    /// The status the failure is compared with (a comparison detail; there is no upstream
    /// counterpart): `SM_ERR_INVALID_INPUT` for input of the wrong kind or out of range, `SM_ERR`
    /// for input whose datum is degenerate.
    pub(crate) const fn comparison_status(&self) -> i32 {
        match self.kind() {
            ErrorKind::InvalidInput | ErrorKind::OutsideDomain => SM_ERR_INVALID_INPUT,
            _ => SM_ERR,
        }
    }

    /// The failure's stable [`ErrorKind`]: [`ErrorKind::OutsideDomain`] for
    /// [`DatumFailure::PastEnd`]; [`ErrorKind::InvalidInput`] for a curve or surface that is
    /// not of the kind asked ([`DatumFailure::NotStraight`], [`DatumFailure::NotCircular`],
    /// [`DatumFailure::NoAxis`], [`DatumFailure::NoCentre`], [`DatumFailure::NotAnalytic`]) and
    /// for [`DatumFailure::NoPoints`] and [`DatumFailure::ChainNotConnected`];
    /// [`ErrorKind::Degenerate`] for the rest, input whose datum is not one.
    #[must_use]
    pub const fn kind(&self) -> ErrorKind {
        match self {
            Self::PastEnd { .. } => ErrorKind::OutsideDomain,
            Self::NotStraight
            | Self::NotCircular
            | Self::NoAxis
            | Self::NoCentre
            | Self::NotAnalytic
            | Self::NoPoints
            | Self::ChainNotConnected { .. } => ErrorKind::InvalidInput,
            Self::ParallelPlanes
            | Self::ParallelLines
            | Self::LineParallelToPlane
            | Self::LineSquareToPlane
            | Self::CoincidentPoints
            | Self::CollinearPoints
            | Self::PointOnAxis
            | Self::NotCoplanar
            | Self::ReferenceAlongAxis
            | Self::AxesNotParallel
            | Self::NoSharedTangent
            | Self::BehindApex
            | Self::ArcLengthNotSolved
            | Self::LengthBelowFloor { .. }
            | Self::NoDirection => ErrorKind::Degenerate,
        }
    }
}

impl core::fmt::Display for DatumFailure {
    #[cold]
    #[inline(never)]
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::ParallelPlanes => f.write_str("the planes are parallel"),
            Self::ParallelLines => f.write_str("the lines are parallel"),
            Self::LineParallelToPlane => f.write_str("the line is parallel to the plane"),
            Self::LineSquareToPlane => f.write_str("the line is square to the plane"),
            Self::CoincidentPoints => f.write_str("the points coincide"),
            Self::CollinearPoints => f.write_str("the points are on one line"),
            Self::PointOnAxis => f.write_str("the point is on the axis"),
            Self::NotCoplanar => f.write_str("the lines are not in one plane"),
            Self::NotStraight => f.write_str("the curve is not straight"),
            Self::NotCircular => f.write_str("the curve is not circular"),
            Self::NoAxis => f.write_str("the surface is not a cylinder, cone or torus"),
            Self::NoCentre => f.write_str("the surface is not a sphere or torus"),
            Self::NotAnalytic => {
                f.write_str("the surface is not a plane, cylinder, cone, sphere or torus")
            }
            Self::PastEnd { fraction } => write!(
                f,
                "the fraction {fraction} is outside 0 (the start) to 1 (the end)"
            ),
            Self::ReferenceAlongAxis => {
                f.write_str("the reference direction is parallel to the axis")
            }
            Self::AxesNotParallel => f.write_str("the cylinders' axes are not parallel"),
            Self::NoSharedTangent => {
                f.write_str("no plane touches both cylinders: one lies inside the other")
            }
            Self::BehindApex => f.write_str("the point is behind the cone's apex"),
            Self::ArcLengthNotSolved => f.write_str("the arc-length solve did not converge"),
            Self::LengthBelowFloor { asked, floor } => write!(
                f,
                "the tolerance needs the length to {asked}, but it is certified no closer than {floor}"
            ),
            Self::NoDirection => f.write_str("the direction has no length"),
            Self::NoPoints => f.write_str("there are no points to choose from"),
            Self::ChainNotConnected { after } => write!(
                f,
                "the curve {after} of the chain does not end where the next one starts"
            ),
        }
    }
}

impl crate::SolidError {
    /// [`crate::SolidError::Failed`] for a datum construction that refuses with `failure`.
    #[must_use]
    #[cold]
    #[inline(never)]
    pub fn datum(operation: &'static str, failure: DatumFailure) -> Self {
        Failure::new(operation, failure).into_error()
    }

    /// The datum refusal behind this error, for a [`crate::SolidError::Failed`] with a
    /// [`Reason::Datum`].
    #[must_use]
    pub fn datum_failure(&self) -> Option<&DatumFailure> {
        match self {
            Self::Failed(f) => match &f.reason {
                Reason::Datum(d) => Some(d),
                _ => None,
            },
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::SolidError;

    #[test]
    fn a_datum_failure_reads_back_with_its_kind() {
        let e = SolidError::datum("geom::datum::test", DatumFailure::ParallelPlanes);
        assert_eq!(e.datum_failure(), Some(&DatumFailure::ParallelPlanes));
        assert_eq!(e.kind(), ErrorKind::Degenerate);
        let past = SolidError::datum("geom::datum::test", DatumFailure::PastEnd { fraction: 1.5 });
        assert_eq!(past.kind(), ErrorKind::OutsideDomain);
        assert_eq!(
            SolidError::datum("geom::datum::test", DatumFailure::NotStraight).kind(),
            ErrorKind::InvalidInput
        );
    }

    #[test]
    fn a_reference_along_the_axis_a_point_behind_the_apex_and_an_unsolved_length_are_degenerate() {
        for failure in [
            DatumFailure::ReferenceAlongAxis,
            DatumFailure::BehindApex,
            DatumFailure::AxesNotParallel,
            DatumFailure::NoSharedTangent,
            DatumFailure::ArcLengthNotSolved,
        ] {
            let e = SolidError::datum("geom::datum::test", failure);
            assert_eq!(e.datum_failure(), Some(&failure));
            assert_eq!(e.kind(), ErrorKind::Degenerate);
            assert_eq!(failure.comparison_status(), SM_ERR);
        }
    }
}
