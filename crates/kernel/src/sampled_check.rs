//! Words for the proofs a body still owes ([`crate::Body::sampled_not_proved`]).
//!
//! scx names each kind of check it sampled rather than proved ([`scx_num::cert::Owed`], some two
//! hundred names such as `WallsFold`). A user reads what was sampled instead: several kinds share
//! one [`SampledCheck`], in the short way the Surface Types panel names things. `inspect` keeps
//! scx's names, for scripts and reports.

use scx_num::cert::Owed;

/// What a kind of check looked at, for the user.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SampledCheck {
    /// Path of a round.
    RoundPath,
    /// Shape of a round.
    RoundShape,
    /// Whether a round fits.
    RoundSize,
    /// Corner where rounds meet.
    RoundCorner,
    /// End of a round.
    RoundEnd,
    /// Width of a chamfer.
    Chamfer,
    /// Weld bead.
    WeldBead,
    /// Where faces cross.
    FacesCross,
    /// Where curves cross.
    CurvesCross,
    /// Where faces touch.
    FacesTouch,
    /// Faces or edges that coincide.
    Coincide,
    /// How closely edges lie on their faces.
    EdgeOnFace,
    /// Smoothness of a surface.
    SurfaceQuality,
    /// Recognised shape.
    KnownShape,
    /// Folds in the walls of a loft.
    LoftWalls,
    /// How a loft joins the faces beside it.
    LoftJoin,
    /// Shape of a sweep.
    SweepShape,
    /// Offset of a face.
    OffsetFace,
    /// Thickened sheet.
    Thickened,
    /// Shape of a patch.
    PatchShape,
    /// Extension of a face.
    Extension,
    /// Projected curve.
    Projected,
    /// Reshaped face.
    Reshaped,
    /// Which side is inside.
    Inside,
    /// How faces meet at an edge.
    FacesMeet,
    /// Faces that may cross each other.
    SelfCrossing,
    /// Distance between faces.
    Distance,
    /// Wall thickness or clearance.
    WallSize,
    /// Outline of a profile.
    Profile,
    /// Seam of an imported face.
    ImportedSeam,
    /// Exported face.
    ExportedFace,
    /// Lines of a drawing.
    Drawing,
    /// Display of a face.
    Display,
    /// Result of a second method.
    SecondWay,
}

impl SampledCheck {
    /// Every one, in the order of the type.
    pub const ALL: &[SampledCheck] = &[
        Self::RoundPath,
        Self::RoundShape,
        Self::RoundSize,
        Self::RoundCorner,
        Self::RoundEnd,
        Self::Chamfer,
        Self::WeldBead,
        Self::FacesCross,
        Self::CurvesCross,
        Self::FacesTouch,
        Self::Coincide,
        Self::EdgeOnFace,
        Self::SurfaceQuality,
        Self::KnownShape,
        Self::LoftWalls,
        Self::LoftJoin,
        Self::SweepShape,
        Self::OffsetFace,
        Self::Thickened,
        Self::PatchShape,
        Self::Extension,
        Self::Projected,
        Self::Reshaped,
        Self::Inside,
        Self::FacesMeet,
        Self::SelfCrossing,
        Self::Distance,
        Self::WallSize,
        Self::Profile,
        Self::ImportedSeam,
        Self::ExportedFace,
        Self::Drawing,
        Self::Display,
        Self::SecondWay,
    ];

    /// The stable id, as the interface's texts are named by (`ui.sampled_check_<id>`).
    #[must_use]
    pub fn id(self) -> &'static str {
        match self {
            Self::RoundPath => "round_path",
            Self::RoundShape => "round_shape",
            Self::RoundSize => "round_size",
            Self::RoundCorner => "round_corner",
            Self::RoundEnd => "round_end",
            Self::Chamfer => "chamfer",
            Self::WeldBead => "weld_bead",
            Self::FacesCross => "faces_cross",
            Self::CurvesCross => "curves_cross",
            Self::FacesTouch => "faces_touch",
            Self::Coincide => "coincide",
            Self::EdgeOnFace => "edge_on_face",
            Self::SurfaceQuality => "surface_quality",
            Self::KnownShape => "known_shape",
            Self::LoftWalls => "loft_walls",
            Self::LoftJoin => "loft_join",
            Self::SweepShape => "sweep_shape",
            Self::OffsetFace => "offset_face",
            Self::Thickened => "thickened",
            Self::PatchShape => "patch_shape",
            Self::Extension => "extension",
            Self::Projected => "projected",
            Self::Reshaped => "reshaped",
            Self::Inside => "inside",
            Self::FacesMeet => "faces_meet",
            Self::SelfCrossing => "self_crossing",
            Self::Distance => "distance",
            Self::WallSize => "wall_size",
            Self::Profile => "profile",
            Self::ImportedSeam => "imported_seam",
            Self::ExportedFace => "exported_face",
            Self::Drawing => "drawing",
            Self::Display => "display",
            Self::SecondWay => "second_way",
        }
    }

    /// The English words, as they follow "sampled, not proved: ".
    #[must_use]
    pub fn words(self) -> &'static str {
        match self {
            Self::RoundPath => "path of a round",
            Self::RoundShape => "shape of a round",
            Self::RoundSize => "whether a round fits",
            Self::RoundCorner => "corner where rounds meet",
            Self::RoundEnd => "end of a round",
            Self::Chamfer => "width of a chamfer",
            Self::WeldBead => "weld bead",
            Self::FacesCross => "where faces cross",
            Self::CurvesCross => "where curves cross",
            Self::FacesTouch => "where faces touch",
            Self::Coincide => "faces or edges that coincide",
            Self::EdgeOnFace => "how closely edges lie on their faces",
            Self::SurfaceQuality => "smoothness of a surface",
            Self::KnownShape => "recognised shape",
            Self::LoftWalls => "folds in the walls of a loft",
            Self::LoftJoin => "how a loft joins the faces beside it",
            Self::SweepShape => "shape of a sweep",
            Self::OffsetFace => "offset of a face",
            Self::Thickened => "thickened sheet",
            Self::PatchShape => "shape of a patch",
            Self::Extension => "extension of a face",
            Self::Projected => "projected curve",
            Self::Reshaped => "reshaped face",
            Self::Inside => "which side is inside",
            Self::FacesMeet => "how faces meet at an edge",
            Self::SelfCrossing => "faces that may cross each other",
            Self::Distance => "distance between faces",
            Self::WallSize => "wall thickness or clearance",
            Self::Profile => "outline of a profile",
            Self::ImportedSeam => "seam of an imported face",
            Self::ExportedFace => "exported face",
            Self::Drawing => "lines of a drawing",
            Self::Display => "display of a face",
            Self::SecondWay => "result of a second method",
        }
    }

    /// What `owed` looked at. The match names every kind, so a kind scx adds does not build
    /// until it has words.
    #[must_use]
    pub fn of(owed: Owed) -> Self {
        match owed {
            Owed::RibTrace
            | Owed::TraceAtSeam
            | Owed::RibTangentEnd
            | Owed::TraceContraction
            | Owed::RailMeetings
            | Owed::FilletRibs
            | Owed::TraceOnRound
            | Owed::RollSections
            | Owed::RailBand
            | Owed::SampledTrace
            | Owed::LeaveCross
            | Owed::ExitSamples
            | Owed::ExitPastEnd
            | Owed::TraceAlongKnot
            | Owed::RibOnSurfaces
            | Owed::EndReads
            | Owed::WallColumnOrder => Self::RoundPath,
            Owed::OverflowNotLine
            | Owed::FarNetSpan
            | Owed::RailsCross
            | Owed::VanishingNet
            | Owed::NetSpanFloor
            | Owed::FocalSampled
            | Owed::BallsFold
            | Owed::BallsCover
            | Owed::BallNotEnclosed
            | Owed::BlendNet
            | Owed::RidgeWingNet
            | Owed::FoldUnproved
            | Owed::OffChainOverflowJudged
            | Owed::CreaseTrim
            | Owed::LawArcLength
            | Owed::MovedRound
            | Owed::WallFoot
            | Owed::ContactHeightSampled
            | Owed::NetOwnPlane
            | Owed::NetPlaneUntold
            | Owed::NetOverTolerance
            | Owed::BlendFaceFold
            | Owed::MovedRoundBeside
            | Owed::BendRolled => Self::RoundShape,
            Owed::FitSize | Owed::FitFoot | Owed::FitSheet | Owed::CrossingUndecided | Owed::BandCutSections | Owed::BandSectionSolve | Owed::RoomCross | Owed::RimsApart | Owed::StallFit => {
                Self::RoundSize
            }
            Owed::SetbackNotPlanar
            | Owed::MixedCorner
            | Owed::ThreeTwoRib
            | Owed::ConvexFill
            | Owed::TurnNet
            | Owed::MitreTrace
            | Owed::StepRailMeet
            | Owed::MitreTwoPointTrace
            | Owed::SideCutTwoPoint
            | Owed::SideFaceTurn
            | Owed::TwoPointDirect
            | Owed::CrossingNewton => Self::RoundCorner,
            Owed::CrestMarch | Owed::RailEnd | Owed::OpenEndLift | Owed::PartEnd | Owed::EndBallGrown => Self::RoundEnd,
            Owed::ChamferAlong | Owed::HeldRevolutionFit | Owed::WedgeKept | Owed::RimBetween | Owed::WallBeside | Owed::ChamferWall | Owed::FeetOnRim => Self::Chamfer,
            Owed::FootNet | Owed::FacesJoint | Owed::FootRamp | Owed::JointStretchSampled | Owed::CarriedRoundSampled => Self::WeldBead,
            Owed::TracedSpan
            | Owed::BoundaryCurve
            | Owed::InteriorStart
            | Owed::FittedForm
            | Owed::BoundaryPlaneMeetings
            | Owed::SectionSettled
            | Owed::SaddleReach
            | Owed::BandNode
            | Owed::KnotRayStrand
            | Owed::NetGap
            | Owed::RimStripWidth
            | Owed::MarchCert
            | Owed::SampledNode
            | Owed::TraceMargin
            | Owed::FoundCurveEnd
            | Owed::ScrewCylinderSampled
            | Owed::NodeRunSampled
            | Owed::RimSidesSeeded
            | Owed::TraceOnFoundCurve
            | Owed::NodeNotCrossing
            | Owed::CurveSurfaceSeeds
            | Owed::SplitMeetingsUnproved
            | Owed::NodeArmRead
            | Owed::SphereEdgeMeetings
            | Owed::CornerPass
            | Owed::StartUnheld
            | Owed::NodeArmUnread
            | Owed::LineBesideTouch
            | Owed::SharedCut => Self::FacesCross,
            Owed::ChordTouch | Owed::MeetingsSeeded | Owed::CrossPairSeeded | Owed::LongOverlapSampled => Self::CurvesCross,
            Owed::TangentContact
            | Owed::TangentTrace
            | Owed::TacnodeSpan
            | Owed::LensBound
            | Owed::BesideTangent
            | Owed::RimCornerLeave
            | Owed::RimParting
            | Owed::OneTouchHeld
            | Owed::RingRodSide
            | Owed::RingRodNet => Self::FacesTouch,
            Owed::SurfaceCover
            | Owed::CoincidentRange
            | Owed::CoincidentPatches
            | Owed::MeetingOverlapSampled
            | Owed::RunAlongSampled
            | Owed::CoincidenceCheck
            | Owed::WallsOrder
            | Owed::OverlapReadSampled
            | Owed::EdgeCoincidenceSampled
            | Owed::CoincideBudget
            | Owed::BridgeGap
            | Owed::SurfaceFoot
            | Owed::FilmReadApart
            | Owed::FilmLocal
            | Owed::LegacyRemoved => Self::Coincide,
            Owed::CurveOnSurface
            | Owed::PcurveEdgeGap
            | Owed::EdgeFaceGap
            | Owed::PcurveTrimSampled
            | Owed::GapSamples
            | Owed::StepEdgeGap
            | Owed::NurbsEdgeFoot
            | Owed::JoinedGap
            | Owed::TrimShape
            | Owed::FitWithin
            | Owed::DropTrace
            | Owed::FitPastProof
            | Owed::StripArea
            // A turn of an edge's line on its face the integration did not find (PF8596).
            | Owed::MissedRun
            | Owed::OtherWallGap => Self::EdgeOnFace,
            Owed::SurfaceHealth | Owed::SurfaceClosure | Owed::SizeSamples | Owed::PoleNormalMean | Owed::SampledCurveMinimum => Self::SurfaceQuality,
            Owed::ShapeSamples | Owed::SurfaceShapeSamples | Owed::SingularPiece | Owed::UnreadSpan | Owed::RoundedPole => Self::KnownShape,
            Owed::WallsFold | Owed::FlatWallFold | Owed::HeightSlices | Owed::ApexCrossing | Owed::KeptSpan | Owed::LoftNeck | Owed::StationAxis => {
                Self::LoftWalls
            }
            Owed::BoundaryContinuity | Owed::MatchSeam => Self::LoftJoin,
            Owed::HelixTilt | Owed::PathSkin | Owed::SpineFrame | Owed::PathStations | Owed::HelixFit | Owed::SeamWallSpeed | Owed::LeanFold => {
                Self::SweepShape
            }
            Owed::GeodesicOffset
            | Owed::FoldWall
            | Owed::OffsetFit
            | Owed::PartedSampled
            | Owed::FitNetRead
            | Owed::GateLiftSampled
            | Owed::OffsetLength
            | Owed::CutInSampled
            | Owed::FoldPast
            | Owed::LegacyPole => Self::OffsetFace,
            Owed::CreaseStations | Owed::PartingSamples | Owed::ThickenSweep => Self::Thickened,
            Owed::CoonsFold | Owed::GuidedFit | Owed::MatchedFill | Owed::HeightFieldRoute | Owed::IsoOrderJump | Owed::ChannelFill => {
                Self::PatchShape
            }
            Owed::ReachSampled | Owed::ExtensionSide | Owed::RuledFarCurve | Owed::RuledCorner | Owed::RunsBack => Self::Extension,
            Owed::ProjectTrim | Owed::ProjectFit => Self::Projected,
            Owed::MorphFit | Owed::EditPairs | Owed::SectorSampled => Self::Reshaped,
            Owed::VolumeSign | Owed::NoVolumeArea | Owed::PointClass | Owed::SampledRoots | Owed::SolidFacesOut | Owed::ShellFacing => Self::Inside,
            Owed::SeamRatesSampled | Owed::CreaseTurns | Owed::TangentSampled | Owed::RadialOrderAtPoint | Owed::LensBends | Owed::JoinMatch => {
                Self::FacesMeet
            }
            Owed::CrossPairs | Owed::OwnEdgeCross | Owed::RuledStripClear => Self::SelfCrossing,
            Owed::SeededNearest | Owed::ColumnRise => Self::Distance,
            Owed::WallReading | Owed::InradiusGrid => Self::WallSize,
            Owed::ChordArrangement => Self::Profile,
            Owed::SeamWinding | Owed::SplinePoleSampled => Self::ImportedSeam,
            Owed::ExportNetGap | Owed::FigureGaps => Self::ExportedFace,
            Owed::PaperGaps | Owed::SplineChords | Owed::TorusChords | Owed::OutlineSampled => Self::Drawing,
            Owed::LenientFill
            | Owed::DisplayNet
            | Owed::SampledDisplayMesh
            | Owed::UvGridStart
            | Owed::SampledEdgeChord
            | Owed::RelaxedAngle
            | Owed::ThinnedGrid
            | Owed::SampledSideMiddle
            | Owed::SampledDisplayFold => Self::Display,
            Owed::PinRetry | Owed::ScxRetry => Self::SecondWay,
        }
    }

    /// What the check scx names `name` looked at (one of [`crate::Body::sampled_not_proved`]);
    /// `None` for a name scx does not have.
    #[must_use]
    pub fn named(name: &str) -> Option<Self> {
        Owed::ALL.into_iter().find(|o| format!("{o:?}") == name).map(Self::of)
    }
}

/// `names` (as [`crate::Body::sampled_not_proved`] lists them) put by `word` into words, each
/// once, in the order they first come. A name scx does not have stands as it is.
pub fn in_words<'a>(names: impl IntoIterator<Item = &'a str>, word: impl Fn(SampledCheck) -> &'static str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for name in names {
        let said: &str = match SampledCheck::named(name) {
            Some(check) => word(check),
            None => name,
        };
        if !out.iter().any(|o| o == said) {
            out.push(said.to_owned());
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// No kind of check scx can leave unproved is without words, none of the words are scx's own
    /// name, and no two entries say the same.
    #[test]
    fn every_mark_of_scx_has_words() {
        for owed in Owed::ALL {
            let name = format!("{owed:?}");
            let check = SampledCheck::named(&name).unwrap_or_else(|| panic!("{name} has no words"));
            assert_eq!(check, SampledCheck::of(owed));
            let words = check.words();
            assert!(!words.is_empty() && words != name && words != owed.name() && !words.contains('_'), "{name}: {words}");
        }
        for (k, &a) in SampledCheck::ALL.iter().enumerate() {
            assert!(Owed::ALL.into_iter().any(|o| SampledCheck::of(o) == a), "{a:?} stands for no mark");
            assert!(SampledCheck::ALL[k + 1..].iter().all(|b| a != *b && a.id() != b.id() && a.words() != b.words()), "{a:?} twice");
        }
    }

    /// Marks that share words are said once, in the order they come, and an unknown name is kept.
    #[test]
    fn marks_that_share_words_are_said_once() {
        let names = ["WallsFold", "SurfaceHealth", "HeightSlices", "NotAMark"];
        assert_eq!(in_words(names, SampledCheck::words), ["folds in the walls of a loft", "smoothness of a surface", "NotAMark"]);
        assert!(in_words([], SampledCheck::words).is_empty());
    }
}
