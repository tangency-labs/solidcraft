//! What to do about a failure: [`Remedy`], a function of the failure's kind and its fit
//! ([`ErrorKind::remedy`]), with the part of the input to change where that is the way out
//! ([`InputChange`]).
//!
//! Upstream: none (solidcore's own; SMLib's statuses carry no remedy).
//!
//! The remedy is derived, never stored: every value it holds is the kind's fixed remedy or the
//! fit the refusing check computed, both of which the failure already carries.

use crate::{ErrorKind, Fit};

/// What to do about a failure, for the edge `E` of the caller's body a part of it names (the
/// kernel's `error::Remedy` is this with its `TargetEdge`; this crate names no topology).
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub enum Remedy<E> {
    /// Ask a different size. `fit` is the size that meets the refusing check, with which way
    /// a size must move to it and whether that size itself meets the check; `None` when the
    /// refusal is one a size is the way out of but the failure names no size.
    Resize {
        /// The size the refusing check computed, when it computed one.
        fit: Option<Fit<E>>,
    },
    /// Change this part of the input.
    ChangeInput {
        /// What to change.
        what: InputChange<E>,
    },
    /// This kernel does not build it, at any size. The failure's cause says what.
    Unsupported,
    /// Run again with a larger work budget.
    MoreFuel,
    /// The kernel is at fault. Report it with the input and the failure's kind.
    Report,
}

/// The part of the input to change ([`Remedy::ChangeInput`]), for the edge `E` of the
/// caller's body.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum InputChange<E> {
    /// Blend the edge the blend's edge runs on into tangentially too, so the blend does not
    /// end there ([`ErrorKind::TangentContinuationEnd`]). `edge` is that edge, when the
    /// failure names it.
    AlsoBlend {
        /// The edge to blend too.
        edge: Option<E>,
    },
    /// Give the blend's split end a planar support face ([`ErrorKind::SplitEndNotPlanar`]).
    PlanarSplitEndSupport,
    /// Give the side edge a curve that is regular where the blend ends on it
    /// ([`ErrorKind::SideEdgeDegenerate`]).
    RegularSideEdge,
    /// An argument or a supplied body is invalid; the failure's cause says which
    /// ([`ErrorKind::InvalidInput`]).
    Argument,
}

impl ErrorKind {
    /// What to do about a failure of this kind whose refusing check computed `fit`. One arm
    /// per remedy, every kind named and no wildcard, so a new kind does not compile until
    /// someone gives it one.
    ///
    /// - A defect is reported, and a spent work budget is run again with more, whatever size
    ///   a check computed. A cancellation has no remedy: the caller stopped the work.
    /// - Otherwise a fit that names a size (finite and positive) is the remedy:
    ///   [`Remedy::Resize`] with it, whatever the kind.
    /// - A kind a size is the way out of ([`ErrorKind::sized`]) with no fit is a resize with
    ///   no size named. With a fit of `0` ("no size builds") it has no remedy: no size builds,
    ///   and the kind names nothing else to change.
    /// - Every other kind has its own: a change of the input it names, [`Remedy::Unsupported`]
    ///   for a refusal no size and no named change is the way out of, or none for a kind that
    ///   gives no guidance ([`crate::Response::Unclassed`]).
    #[must_use]
    pub fn remedy<E: Copy>(self, fit: Option<Fit<E>>) -> Option<Remedy<E>> {
        let asked = fit.is_some();
        let sized = fit.filter(|f| f.size.is_finite() && f.size > 0.0);
        // the kind's own remedy, unless a fit names a size
        let own = |remedy: Option<Remedy<E>>| match sized {
            Some(fit) => Some(Remedy::Resize { fit: Some(fit) }),
            None => remedy,
        };
        let change = |what| own(Some(Remedy::ChangeInput { what }));
        match self {
            // the kernel's fault: the blend's defect classes, a stage that failed with no
            // reason the kernel names, a port invariant that did not hold
            Self::CliffSubtractionLeavesNoSolid
            | Self::StationDidNotConverge
            | Self::TrimLeaks
            | Self::StageFailed
            | Self::PortInvariant => Some(Remedy::Report),
            // the caller's own stop
            Self::Cancelled => None,
            Self::OutOfFuel => Some(Remedy::MoreFuel),
            // refusals a size that builds is the way out of
            Self::FilletTooLarge
            | Self::BallDoesNotFit
            | Self::FaceConsumed
            | Self::BandsOverlap
            | Self::BallsFold
            | Self::ChamferOffsetFolds
            | Self::CutsThePart
            | Self::BreaksThrough
            | Self::BallOffsetCollapses
            | Self::CornersTakeWholeEdge
            | Self::RunsIntoMaterial
            | Self::CliffOverflowRefused
            | Self::CliffEndFaceNotPlanar
            | Self::CliffOverflowShape
            | Self::CreaseAcrossTangentEdge
            | Self::RailBelowResolution
            | Self::RailPastAxis
            | Self::JoinOffsetsDiffer
            | Self::StripBelowResolution
            | Self::EndPastSideEdge
            | Self::EndOverflowsSideEdge
            | Self::EndRollsIntoSmoothEnd
            | Self::EndAtSeamVertex
            | Self::OverflowKeepsNothing
            | Self::OffsetFolds
            | Self::OffsetCollapses => own((!asked).then_some(Remedy::Resize { fit: None })),
            // refusals whose way out is a named change of the input
            Self::TangentContinuationEnd => change(InputChange::AlsoBlend { edge: None }),
            Self::SplitEndNotPlanar => change(InputChange::PlanarSplitEndSupport),
            Self::SideEdgeDegenerate => change(InputChange::RegularSideEdge),
            Self::InvalidInput => change(InputChange::Argument),
            // what this kernel does not build: a contact line over a cliff, a removal that
            // would continue a face past its geometry or of a face it does not take for a
            // fillet, offset loops that touch or cross, an edge an offset would remove, and a
            // combination it does not support or has not ported
            Self::RailLeavesFace
            | Self::RemovalNotExact
            | Self::NotARemovableFillet
            | Self::OffsetWallsTouch
            | Self::OffsetLoopsCross
            | Self::OffsetEdgeVanishes
            | Self::Unsupported
            | Self::Unported => own(Some(Remedy::Unsupported)),
            // kinds that give no guidance: the caller shows the message
            Self::NotFound
            | Self::Degenerate
            | Self::NotConverged
            | Self::Failed
            | Self::Missing
            | Self::OutsideDomain
            | Self::NotWithinTolerance
            | Self::PreparationRequired
            | Self::FaceTrimsUnavailable
            | Self::CornerEdgesNotComputed => own(None),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Bound, FitMeasure, Response};

    fn fit(size: f64) -> Fit<u32> {
        Fit::closed(size, FitMeasure::Radius, Bound::AtMost, Some(3))
    }

    /// Every kind's remedy with no fit, one row per kind, in the order of the enum.
    const NO_FIT: &[(ErrorKind, Option<Remedy<u32>>)] = {
        use ErrorKind as K;
        use InputChange as C;
        const RESIZE: Option<Remedy<u32>> = Some(Remedy::Resize { fit: None });
        const UNSUPPORTED: Option<Remedy<u32>> = Some(Remedy::Unsupported);
        const REPORT: Option<Remedy<u32>> = Some(Remedy::Report);
        &[
            (
                K::InvalidInput,
                Some(Remedy::ChangeInput { what: C::Argument }),
            ),
            (K::NotFound, None),
            (K::Degenerate, None),
            (K::NotConverged, None),
            (K::Unsupported, UNSUPPORTED),
            (K::Failed, None),
            (K::Missing, None),
            (K::OutsideDomain, None),
            (K::NotWithinTolerance, None),
            (K::PortInvariant, REPORT),
            (K::Unported, UNSUPPORTED),
            (K::Cancelled, None),
            (K::PreparationRequired, None),
            (K::FaceTrimsUnavailable, None),
            (K::OutOfFuel, Some(Remedy::MoreFuel)),
            (K::FilletTooLarge, RESIZE),
            (K::BallDoesNotFit, RESIZE),
            (K::RailLeavesFace, UNSUPPORTED),
            (K::FaceConsumed, RESIZE),
            (K::BandsOverlap, RESIZE),
            (K::BallsFold, RESIZE),
            (K::ChamferOffsetFolds, RESIZE),
            (K::CutsThePart, RESIZE),
            (K::BreaksThrough, RESIZE),
            (K::BallOffsetCollapses, RESIZE),
            (K::CornersTakeWholeEdge, RESIZE),
            (K::RunsIntoMaterial, RESIZE),
            (K::CliffOverflowRefused, RESIZE),
            (K::CliffEndFaceNotPlanar, RESIZE),
            (K::CliffOverflowShape, RESIZE),
            (K::CliffSubtractionLeavesNoSolid, REPORT),
            (K::CreaseAcrossTangentEdge, RESIZE),
            (K::RailBelowResolution, RESIZE),
            (K::RailPastAxis, RESIZE),
            (K::JoinOffsetsDiffer, RESIZE),
            (K::StripBelowResolution, RESIZE),
            (K::EndPastSideEdge, RESIZE),
            (K::EndOverflowsSideEdge, RESIZE),
            (K::EndRollsIntoSmoothEnd, RESIZE),
            (K::EndAtSeamVertex, RESIZE),
            (K::StationDidNotConverge, REPORT),
            (K::TrimLeaks, REPORT),
            (K::StageFailed, REPORT),
            (
                K::TangentContinuationEnd,
                Some(Remedy::ChangeInput {
                    what: C::AlsoBlend { edge: None },
                }),
            ),
            (K::OverflowKeepsNothing, RESIZE),
            (K::RemovalNotExact, UNSUPPORTED),
            (K::NotARemovableFillet, UNSUPPORTED),
            (
                K::SideEdgeDegenerate,
                Some(Remedy::ChangeInput {
                    what: C::RegularSideEdge,
                }),
            ),
            (
                K::SplitEndNotPlanar,
                Some(Remedy::ChangeInput {
                    what: C::PlanarSplitEndSupport,
                }),
            ),
            (K::CornerEdgesNotComputed, None),
            (K::OffsetFolds, RESIZE),
            (K::OffsetWallsTouch, UNSUPPORTED),
            (K::OffsetLoopsCross, UNSUPPORTED),
            (K::OffsetEdgeVanishes, UNSUPPORTED),
            (K::OffsetCollapses, RESIZE),
        ]
    };

    /// One remedy per kind, as the table above names it, for a failure with no fit; the table
    /// names every kind once. A resize is the remedy of exactly the sized kinds, a report of
    /// exactly the defects, and a kind that gives no guidance has no remedy except the three
    /// whose name is their way out (an invalid argument, and what the kernel does not build).
    #[test]
    fn every_kind_has_one_remedy() {
        for &(kind, remedy) in NO_FIT {
            assert_eq!(kind.remedy::<u32>(None), remedy, "{kind:?}");
            let resize = matches!(remedy, Some(Remedy::Resize { .. }));
            assert_eq!(resize, kind.sized(), "{kind:?}");
            assert_eq!(remedy == Some(Remedy::Report), kind.is_defect(), "{kind:?}");
            if kind.response() == Response::Unclassed {
                let named = matches!(
                    kind,
                    ErrorKind::InvalidInput | ErrorKind::Unsupported | ErrorKind::Unported
                );
                assert_eq!(remedy.is_some(), named, "{kind:?}");
            }
        }
        let mut codes: Vec<u16> = NO_FIT.iter().map(|r| r.0.code()).collect();
        codes.dedup();
        assert_eq!(codes.len(), NO_FIT.len(), "each kind once");
        assert!(codes.windows(2).all(|w| w[0] < w[1]), "in the enum's order");
        // the registry has a row in use for every kind (`kind::tests` checks it both ways)
        let kinds = include_str!("../kinds.txt")
            .lines()
            .filter(|l| l.split_whitespace().last() == Some("in_use"))
            .count();
        assert_eq!(codes.len(), kinds, "every kind");
    }

    /// A fit that names a size is the remedy of every kind but a defect and a stop, and it is
    /// carried whole (its bound, whether it builds, its edge). A fit of 0 ("no size builds")
    /// leaves a sized kind with no remedy and every other kind with its own.
    #[test]
    fn a_fit_that_names_a_size_is_the_remedy() {
        let open = Fit::open(2.0, FitMeasure::Setback, Bound::AtLeast, Some(5_u32));
        for &(kind, no_fit) in NO_FIT {
            let stays = kind.is_defect() || kind.response() == Response::Stopped;
            for f in [fit(1.5), open] {
                let resize = Some(Remedy::Resize { fit: Some(f) });
                let want = if stays { no_fit } else { resize };
                assert_eq!(kind.remedy(Some(f)), want, "{kind:?} {f:?}");
            }
            let zero = if kind.sized() { None } else { no_fit };
            for size in [0.0, -1.0, f64::NAN, f64::INFINITY] {
                assert_eq!(kind.remedy(Some(fit(size))), zero, "{kind:?} {size}");
            }
        }
    }
}
