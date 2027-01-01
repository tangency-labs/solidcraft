//! Why a round kept round a feature standing in its band is not built.
//!
//! Upstream: none. One of the modules of the blend failure causes, re-exported from
//! [`super`].

#[cfg(doc)]
use super::BlendFailure;
use crate::error::ErrorKind;

/// Why a round kept round a feature is not built ([`BlendFailure::KeptFeatureNotBuilt`]),
/// each with its kind ([`KeepStop::class`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum KeepStop {
    /// A kept boss stands on a curved face and a round reaches its footprint: its walls are
    /// continued down only along a planar face's normal (#26006; [`ErrorKind::Unsupported`];
    /// noted `NotExact`).
    BossOnCurvedFace,
    /// The round kept round a tube would take out the tube, or a boss or a hole beside it
    /// ([`ErrorKind::NotFound`]; noted `BadMerge`).
    FeatureLost,
    /// The kept round's rails and creases enclose no part of the body, or all of it
    /// ([`ErrorKind::NotFound`]; noted `BadMerge`).
    RoundNotClosed,
    /// The kept round does not sew into the body as a manifold solid
    /// ([`ErrorKind::Failed`]; noted `BadMerge`).
    RoundNotSewn,
    /// A round's band reaches an opening of a sheet, whose rim bounds no material: it has no
    /// wall to carry to the round (#37539; [`ErrorKind::Unsupported`]; noted `NotExact`).
    SheetOpeningInBand,
    /// The taper of a kept boss's walls is not built down to the round
    /// ([`ErrorKind::Unsupported`]).
    TaperNotContinued,
    /// A kept boss's wall continued down meets no round ([`ErrorKind::NotFound`]; noted
    /// `BadMerge`).
    WallMeetsNoRound,
    /// The faces of a boss's walls swept down are not all copied into the sheet
    /// ([`ErrorKind::Failed`]).
    WallsNotAllCopied,
    /// The walls of a kept boss are not upright to the planar face it stands on: their
    /// continuation down is not built ([`ErrorKind::Unsupported`]; noted `NotExact`).
    WallsNotUpright,
}

impl KeepStop {
    /// The kind of the failure.
    #[must_use]
    #[allow(
        clippy::match_same_arms,
        reason = "one arm per variant, sorted by name, so causes added in parallel touch disjoint lines"
    )]
    pub const fn class(self) -> ErrorKind {
        match self {
            Self::BossOnCurvedFace => ErrorKind::Unsupported,
            Self::FeatureLost => ErrorKind::NotFound,
            Self::RoundNotClosed => ErrorKind::NotFound,
            Self::RoundNotSewn => ErrorKind::Failed,
            Self::SheetOpeningInBand => ErrorKind::Unsupported,
            Self::TaperNotContinued => ErrorKind::Unsupported,
            Self::WallMeetsNoRound => ErrorKind::NotFound,
            Self::WallsNotAllCopied => ErrorKind::Failed,
            Self::WallsNotUpright => ErrorKind::Unsupported,
        }
    }

    pub(super) const fn what(self) -> &'static str {
        match self {
            Self::BossOnCurvedFace => {
                "a round reaches a kept boss standing on a curved face, whose walls are not continued down a curved face"
            }
            Self::FeatureLost => {
                "a round kept round a tube would take out the tube, or a boss or a hole beside it"
            }
            Self::RoundNotClosed => "a round kept round a feature does not close on the body",
            Self::RoundNotSewn => "a round kept round a feature does not sew into the body",
            Self::SheetOpeningInBand => {
                "a round's band reaches a hole of a sheet, which has no wall to carry to the round"
            }
            Self::TaperNotContinued => {
                "the taper of a kept boss's walls is not continued down to the round"
            }
            Self::WallMeetsNoRound => "a kept boss's wall continued down meets no round",
            Self::WallsNotAllCopied => "not every face of a kept boss's walls continued is copied",
            Self::WallsNotUpright => {
                "a kept boss's walls are not upright to the planar face it stands on"
            }
        }
    }
}
