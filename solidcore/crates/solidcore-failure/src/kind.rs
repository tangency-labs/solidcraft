//! The stable kind of a solidcore failure: [`ErrorKind`], its code and name, and how a caller
//! responds to it ([`ErrorKind::response`]).
//!
//! Upstream: none (solidcore's own stable error codes; the kind of a bare SMLib status is the
//! kernel's `error::kind_of_status`).
//!
//! | Rust | Upstream |
//! |---|---|
//! | [`ErrorKind`], [`ErrorKind::code`], [`ErrorKind::name`] | none: solidcore's stable error codes |
//! | [`ErrorKind::response`], [`ErrorKind::is_defect`], [`ErrorKind::is_refusal`], [`ErrorKind::sized`] | none: the class of a kind |

use crate::Response;

/// A stable solidcore code for the kind of an error, from `SolidError::kind` in solidcore: match
/// on it (or on its [`ErrorKind::code`] or [`ErrorKind::name`]) instead of message
/// text. Codes and names never change meaning once released; new kinds are added as
/// subsystems describe their failures. General kinds are numbered from 1, solidcore's
/// own (no upstream status) from 90, blend kinds from 100 and offset kinds from 200. Every
/// code has its row in the kinds registry (`kinds.txt`).
///
/// Each kind has a response, [`ErrorKind::response`], and with it a class:
/// [`ErrorKind::is_defect`] (the kernel's fault: report it), [`ErrorKind::is_refusal`] (a fact
/// of the geometry: change the input) and [`ErrorKind::sized`] (a size that builds is the way
/// out).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[non_exhaustive]
#[repr(u16)]
pub enum ErrorKind {
    /// An argument was out of range, malformed or inconsistent.
    InvalidInput = 1,
    /// A typed id did not refer to a live entity.
    NotFound = 2,
    /// Geometry was degenerate where it may not be.
    Degenerate = 3,
    /// An iterative solve did not converge.
    NotConverged = 4,
    /// The inputs are a combination the operation does not support.
    Unsupported = 5,
    /// The operation failed, and the error does not describe how yet (a generic
    /// status of a subsystem not converted yet, or a stage's generic failure whose
    /// cause says more).
    Failed = 6,
    /// A required entity, geometry or value was missing.
    Missing = 7,
    /// A parameter was outside its domain.
    OutsideDomain = 8,
    /// A result was not within tolerance.
    NotWithinTolerance = 9,
    /// A port-side invariant or adapter failure (no upstream status).
    PortInvariant = 90,
    /// A call into a part of the kernel not ported yet.
    Unported = 91,
    /// The caller cancelled the operation.
    Cancelled = 92,
    /// A read-only solve needs its caller to prepare geometry first.
    PreparationRequired = 93,
    /// A face's trims could not be used while its B-rep is edited.
    FaceTrimsUnavailable = 94,
    /// The operation spent the fuel (work budget) its caller gave it.
    OutOfFuel = 95,
    /// A fillet or chamfer is too large to build; the error names the largest size
    /// that builds.
    FilletTooLarge = 100,
    // The blend's classes, 101 to 133 (the classes of the typed blend failure record,
    // `error::blend`), in their order: the record's numbers less 200, then the classes added
    // after them.
    /// The rolling ball does not fit a face it rolls on.
    BallDoesNotFit = 101,
    /// A contact line leaves the face it rolls on, and the kernel does not build over the cliff beyond.
    RailLeavesFace = 102,
    /// The blends take the whole of a face they roll on.
    FaceConsumed = 103,
    /// One blend's contact line runs inside the band another takes off a face they share.
    BandsOverlap = 104,
    /// The balls fold over one another along the edge.
    BallsFold = 105,
    /// A face curves tighter than a chamfer's offset along it: the blend's counterpart of the
    /// offset's [`ErrorKind::OffsetFolds`] (200), the same geometric event with a different way
    /// out (a smaller chamfer, not a thinner wall).
    ChamferOffsetFolds = 106,
    /// The blend would take all of the part between its contact lines and cut it in pieces.
    CutsThePart = 107,
    /// The blend's section would break through a wall into the hollow behind it.
    BreaksThrough = 108,
    /// The ball is as wide as a face it rolls on, so its centre stays put: the blend's
    /// counterpart of the offset's [`ErrorKind::OffsetCollapses`] (204), the same geometric
    /// event with a different way out (a smaller ball, not a shorter distance).
    BallOffsetCollapses = 109,
    /// The blend's corners take the whole of its edge.
    CornersTakeWholeEdge = 110,
    /// A blend past its faces runs off a face into the material.
    RunsIntoMaterial = 111,
    /// A blend whose contact line leaves its face while other blends, or a rollover, decide the overflow against it.
    CliffOverflowRefused = 112,
    /// A blend that overflows its face ends on a face that is not planar.
    CliffEndFaceNotPlanar = 113,
    /// A blend that overflows its face in a shape the kernel does not decide.
    CliffOverflowShape = 114,
    /// Removing the overflow left no manifold solid: a defect.
    CliffSubtractionLeavesNoSolid = 115,
    /// A blend past its faces creases a face that runs on tangentially.
    CreaseAcrossTangentEdge = 116,
    /// A rail would end within the part's resolution of its start without closing.
    RailBelowResolution = 117,
    /// A rail would lie on the far side of an arc's axis from its edge.
    RailPastAxis = 118,
    /// Two blends running on into each other with different offsets.
    JoinOffsetsDiffer = 119,
    /// The blend would leave a strip of the body thinner than the part resolves.
    StripBelowResolution = 120,
    /// An End's rail runs past its side edge's far end, onto the faces beyond.
    EndPastSideEdge = 121,
    /// An End of mixed convexity whose rail misses the side edge of the other convexity.
    EndOverflowsSideEdge = 122,
    /// An End's rail rolls over its face's tangent edge where the round ends at a smooth vertex.
    EndRollsIntoSmoothEnd = 123,
    /// A round's edge runs on across a seam's vertex into an edge that is not blended.
    EndAtSeamVertex = 124,
    /// The solve of the ball's position at a station of the blend did not converge: a defect.
    StationDidNotConverge = 125,
    /// The faces the blend's rails enclose reach past its rails: a defect.
    TrimLeaks = 126,
    /// A stage failed with no reason the kernel names: a defect. The blend's class 127, also
    /// the class of the other areas' stage failures (`CurveFailure::StageFailed`, ...); the
    /// failure's operation says which stage.
    StageFailed = 127,
    /// A round that ends where its edge runs on tangentially into an edge that is not
    /// blended, in a shape the kernel does not build. Not a matter of size: the way out is to
    /// blend the edge it runs on into with it
    /// (`error::blend::BlendRefusal::ContinuesInto`).
    TangentContinuationEnd = 128,
    /// A blend past its faces keeps no length of its edge, no corner taking any of it: the
    /// trim takes the whole of it.
    OverflowKeepsNothing = 129,
    /// Removing a fillet would continue a face or an edge past its geometry, which only a
    /// plane or a line continues exactly (for example a face that would grow past its
    /// surface's domain): the removal refuses rather than build an approximate face. Not a
    /// matter of size (`error::blend::RemovalRefusal`).
    RemovalNotExact = 130,
    /// The face asked to be removed is not a fillet the removal recognises: its edges, the
    /// faces across them or their surfaces are not those of a fillet between two faces. Not a
    /// matter of size (`error::blend::RemovalRefusal`).
    NotARemovableFillet = 131,
    /// A side edge of the body has a degenerate parametrization where a blend's end meets it:
    /// its curve's derivative there has no length, so the end has no direction to leave the
    /// edge along. Not a matter of size: the way out is a side edge whose curve is not
    /// degenerate there (`error::blend::BlendFailure::SideEdgeTangentVanishes`).
    SideEdgeDegenerate = 132,
    /// A four-face bevel's split end lies on a curved support face and an end of its side
    /// edge lies off that face: the split end is cut by the face's own surface, which holds
    /// the side curve only where both of the edge's ends lie on the face. Not a matter of
    /// size: no radius moves the edge's end onto the face, so the way out is a planar
    /// support, or a side edge that stays on the curved face
    /// (`error::blend::BlendFailure::SplitEndSupportNotPlanar`).
    SplitEndNotPlanar = 133,
    /// The edges of a fillet's corner could not be computed: the corner step of the fillet
    /// executive found no edges where the rounds meeting at a corner cross ("Fillet Corner
    /// Error: Corner Edge Computation Failure"), where the round's rows meet the corner's
    /// faces or where a closed round's end row misses its start at its join (#3459). The
    /// executive's step failing, named apart from its other steps so a caller can tell it from
    /// them by its kind (`error::blend::BlendFailure::CornerEdgesNotComputed`):
    /// neither a defect nor a refusal on its own, as [`ErrorKind::Failed`] is not, so the
    /// kept cause decides.
    CornerEdgesNotComputed = 134,
    /// A setback asked at a corner is too short for the corner to build
    /// ([`crate::error::blend::BlendRefusal::SetbackTooShort`]): the least setback the
    /// refusing test takes is the way out.
    SetbackTooShort = 135,
    /// An offset face's offset folds: the wall is thicker than a radius of curvature.
    OffsetFolds = 200,
    /// Loops of an offset face touch without crossing: the offset walls would meet.
    OffsetWallsTouch = 201,
    /// Loops of an offset face cross in a way the offset does not resolve.
    OffsetLoopsCross = 202,
    /// An offset would move a vertex to or past the other end of its edge.
    OffsetEdgeVanishes = 203,
    /// An offset face's offset collapses onto a line or point: the distance is a radius
    /// of curvature of the face on that side (a round inset by its radius).
    OffsetCollapses = 204,
}

impl ErrorKind {
    /// The kind's stable number.
    #[must_use]
    pub const fn code(self) -> u16 {
        self as u16
    }

    /// True for a solidcore-side failure, not a failure of the operation on its input: a
    /// port invariant that did not hold, a call into a part not ported yet, a solve that
    /// needs its caller to prepare geometry, or trims unavailable while editing. A caller
    /// that skips an entity where the operation fails on it must not skip on these
    /// (#1452). A cancellation is the caller's own and is not one.
    #[must_use]
    pub const fn is_port_failure(self) -> bool {
        matches!(
            self,
            Self::PortInvariant
                | Self::Unported
                | Self::PreparationRequired
                | Self::FaceTrimsUnavailable
        )
    }

    /// How a caller responds to a failure of this kind. One arm per response, every kind named
    /// and no wildcard, so a new kind does not compile until someone classes it.
    #[must_use]
    pub const fn response(self) -> Response {
        match self {
            // the blend's defect classes, a stage that failed with no reason the kernel names
            // (in every area), and a port invariant that did not hold
            Self::CliffSubtractionLeavesNoSolid
            | Self::StationDidNotConverge
            | Self::TrimLeaks
            | Self::StageFailed
            | Self::PortInvariant => Response::Defect,
            // refusals a size that builds is the way out of: the blend's sized classes, a
            // fillet too large, and the offset's that the size of its wall decides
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
            | Self::SetbackTooShort
            | Self::OffsetFolds
            | Self::OffsetCollapses => Response::Sized,
            // refusals no size is the way out of: a contact line that leaves its face, a round
            // that ends where its edge runs on tangentially, a fillet removal's refusals, a
            // degenerate side edge, a split end off its support, and the offset's that the
            // size of its wall does not decide
            Self::RailLeavesFace
            | Self::TangentContinuationEnd
            | Self::RemovalNotExact
            | Self::NotARemovableFillet
            | Self::SideEdgeDegenerate
            | Self::SplitEndNotPlanar
            | Self::OffsetWallsTouch
            | Self::OffsetLoopsCross
            | Self::OffsetEdgeVanishes => Response::Refusal,
            // the caller's own stop: a cancellation, or the work budget it gave spent
            Self::Cancelled | Self::OutOfFuel => Response::Stopped,
            // not classed yet: the general kinds, a status the kernel has no kind for, the
            // port's own failures that are not invariants, and a corner step of the fillet
            // executive whose kept cause decides
            Self::InvalidInput
            | Self::NotFound
            | Self::Degenerate
            | Self::NotConverged
            | Self::Unsupported
            | Self::Failed
            | Self::Missing
            | Self::OutsideDomain
            | Self::NotWithinTolerance
            | Self::Unported
            | Self::PreparationRequired
            | Self::FaceTrimsUnavailable
            | Self::CornerEdgesNotComputed => Response::Unclassed,
        }
    }

    /// True for a failure that is the kernel's fault, not a fact of the geometry: report it
    /// ([`Response::Defect`]). The blend's defect classes, and a port invariant that did not
    /// hold. [`ErrorKind::StageFailed`] is one, in every area: a stage failed with no reason the
    /// kernel names.
    #[must_use]
    pub const fn is_defect(self) -> bool {
        matches!(self.response(), Response::Defect)
    }

    /// True for a refusal: the operation does not build on this input, a fact of the
    /// geometry, so the way out is a different input ([`Response::Refusal`] or
    /// [`Response::Sized`]). The blend's refusal classes, a fillet too large, and the offset's
    /// refusals.
    #[must_use]
    pub const fn is_refusal(self) -> bool {
        matches!(self.response(), Response::Refusal | Response::Sized)
    }

    /// True for a refusal a size that builds is the way out of ([`Response::Sized`]; false for
    /// a missing construction and for a defect): every refusal class but a contact line that
    /// leaves its face, a round that ends where its edge runs on tangentially, a fillet
    /// removal's refusals, and the offset's that the size of its wall does not decide.
    #[must_use]
    pub const fn sized(self) -> bool {
        matches!(self.response(), Response::Sized)
    }

    /// The kind's stable name (`snake_case`).
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::InvalidInput => "invalid_input",
            Self::NotFound => "not_found",
            Self::Degenerate => "degenerate",
            Self::NotConverged => "not_converged",
            Self::Unsupported => "unsupported",
            Self::Failed => "failed",
            Self::Missing => "missing",
            Self::OutsideDomain => "outside_domain",
            Self::NotWithinTolerance => "not_within_tolerance",
            Self::PortInvariant => "port_invariant",
            Self::Unported => "unported",
            Self::Cancelled => "cancelled",
            Self::PreparationRequired => "preparation_required",
            Self::FaceTrimsUnavailable => "face_trims_unavailable",
            Self::OutOfFuel => "out_of_fuel",
            Self::FilletTooLarge => "fillet_too_large",
            Self::BallDoesNotFit => "ball_does_not_fit",
            Self::RailLeavesFace => "rail_leaves_face",
            Self::FaceConsumed => "face_consumed",
            Self::BandsOverlap => "bands_overlap",
            Self::BallsFold => "balls_fold",
            Self::ChamferOffsetFolds => "chamfer_offset_folds",
            Self::CutsThePart => "cuts_the_part",
            Self::BreaksThrough => "breaks_through",
            Self::BallOffsetCollapses => "ball_offset_collapses",
            Self::CornersTakeWholeEdge => "corners_take_whole_edge",
            Self::RunsIntoMaterial => "runs_into_material",
            Self::CliffOverflowRefused => "cliff_overflow_refused",
            Self::CliffEndFaceNotPlanar => "cliff_end_face_not_planar",
            Self::CliffOverflowShape => "cliff_overflow_shape",
            Self::CliffSubtractionLeavesNoSolid => "cliff_subtraction_leaves_no_solid",
            Self::CreaseAcrossTangentEdge => "crease_across_tangent_edge",
            Self::RailBelowResolution => "rail_below_resolution",
            Self::RailPastAxis => "rail_past_axis",
            Self::JoinOffsetsDiffer => "join_offsets_differ",
            Self::StripBelowResolution => "strip_below_resolution",
            Self::EndPastSideEdge => "end_past_side_edge",
            Self::EndOverflowsSideEdge => "end_overflows_side_edge",
            Self::EndRollsIntoSmoothEnd => "end_rolls_into_smooth_end",
            Self::EndAtSeamVertex => "end_at_seam_vertex",
            Self::StationDidNotConverge => "station_did_not_converge",
            Self::TrimLeaks => "trim_leaks",
            Self::StageFailed => "stage_failed",
            Self::TangentContinuationEnd => "tangent_continuation_end",
            Self::OverflowKeepsNothing => "overflow_keeps_nothing",
            Self::RemovalNotExact => "removal_not_exact",
            Self::NotARemovableFillet => "not_a_removable_fillet",
            Self::SideEdgeDegenerate => "side_edge_degenerate",
            Self::SplitEndNotPlanar => "split_end_not_planar",
            Self::CornerEdgesNotComputed => "corner_edges_not_computed",
            Self::SetbackTooShort => "setback_too_short",
            Self::OffsetFolds => "offset_folds",
            Self::OffsetWallsTouch => "offset_walls_touch",
            Self::OffsetLoopsCross => "offset_loops_cross",
            Self::OffsetEdgeVanishes => "offset_edge_vanishes",
            Self::OffsetCollapses => "offset_collapses",
        }
    }
}

impl core::fmt::Display for ErrorKind {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(self.name())
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    /// Every kind's code and name, pinned: a code or name never changes meaning once
    /// released. A new kind adds its row here and in the registry (`kinds.txt`):
    /// `the_registry_lists_every_kind` reads the enum as written and fails without both.
    const PINNED: &[(ErrorKind, u16, &str)] = &[
        (ErrorKind::InvalidInput, 1, "invalid_input"),
        (ErrorKind::NotFound, 2, "not_found"),
        (ErrorKind::Degenerate, 3, "degenerate"),
        (ErrorKind::NotConverged, 4, "not_converged"),
        (ErrorKind::Unsupported, 5, "unsupported"),
        (ErrorKind::Failed, 6, "failed"),
        (ErrorKind::Missing, 7, "missing"),
        (ErrorKind::OutsideDomain, 8, "outside_domain"),
        (ErrorKind::NotWithinTolerance, 9, "not_within_tolerance"),
        (ErrorKind::PortInvariant, 90, "port_invariant"),
        (ErrorKind::Unported, 91, "unported"),
        (ErrorKind::Cancelled, 92, "cancelled"),
        (ErrorKind::PreparationRequired, 93, "preparation_required"),
        (
            ErrorKind::FaceTrimsUnavailable,
            94,
            "face_trims_unavailable",
        ),
        (ErrorKind::OutOfFuel, 95, "out_of_fuel"),
        (ErrorKind::FilletTooLarge, 100, "fillet_too_large"),
        (ErrorKind::BallDoesNotFit, 101, "ball_does_not_fit"),
        (ErrorKind::RailLeavesFace, 102, "rail_leaves_face"),
        (ErrorKind::FaceConsumed, 103, "face_consumed"),
        (ErrorKind::BandsOverlap, 104, "bands_overlap"),
        (ErrorKind::BallsFold, 105, "balls_fold"),
        (ErrorKind::ChamferOffsetFolds, 106, "chamfer_offset_folds"),
        (ErrorKind::CutsThePart, 107, "cuts_the_part"),
        (ErrorKind::BreaksThrough, 108, "breaks_through"),
        (ErrorKind::BallOffsetCollapses, 109, "ball_offset_collapses"),
        (
            ErrorKind::CornersTakeWholeEdge,
            110,
            "corners_take_whole_edge",
        ),
        (ErrorKind::RunsIntoMaterial, 111, "runs_into_material"),
        (
            ErrorKind::CliffOverflowRefused,
            112,
            "cliff_overflow_refused",
        ),
        (
            ErrorKind::CliffEndFaceNotPlanar,
            113,
            "cliff_end_face_not_planar",
        ),
        (ErrorKind::CliffOverflowShape, 114, "cliff_overflow_shape"),
        (
            ErrorKind::CliffSubtractionLeavesNoSolid,
            115,
            "cliff_subtraction_leaves_no_solid",
        ),
        (
            ErrorKind::CreaseAcrossTangentEdge,
            116,
            "crease_across_tangent_edge",
        ),
        (ErrorKind::RailBelowResolution, 117, "rail_below_resolution"),
        (ErrorKind::RailPastAxis, 118, "rail_past_axis"),
        (ErrorKind::JoinOffsetsDiffer, 119, "join_offsets_differ"),
        (
            ErrorKind::StripBelowResolution,
            120,
            "strip_below_resolution",
        ),
        (ErrorKind::EndPastSideEdge, 121, "end_past_side_edge"),
        (
            ErrorKind::EndOverflowsSideEdge,
            122,
            "end_overflows_side_edge",
        ),
        (
            ErrorKind::EndRollsIntoSmoothEnd,
            123,
            "end_rolls_into_smooth_end",
        ),
        (ErrorKind::EndAtSeamVertex, 124, "end_at_seam_vertex"),
        (
            ErrorKind::StationDidNotConverge,
            125,
            "station_did_not_converge",
        ),
        (ErrorKind::TrimLeaks, 126, "trim_leaks"),
        (ErrorKind::StageFailed, 127, "stage_failed"),
        (
            ErrorKind::TangentContinuationEnd,
            128,
            "tangent_continuation_end",
        ),
        (
            ErrorKind::OverflowKeepsNothing,
            129,
            "overflow_keeps_nothing",
        ),
        (ErrorKind::RemovalNotExact, 130, "removal_not_exact"),
        (
            ErrorKind::NotARemovableFillet,
            131,
            "not_a_removable_fillet",
        ),
        (ErrorKind::SideEdgeDegenerate, 132, "side_edge_degenerate"),
        (ErrorKind::SplitEndNotPlanar, 133, "split_end_not_planar"),
        (
            ErrorKind::CornerEdgesNotComputed,
            134,
            "corner_edges_not_computed",
        ),
        (ErrorKind::SetbackTooShort, 135, "setback_too_short"),
        (ErrorKind::OffsetFolds, 200, "offset_folds"),
        (ErrorKind::OffsetWallsTouch, 201, "offset_walls_touch"),
        (ErrorKind::OffsetLoopsCross, 202, "offset_loops_cross"),
        (ErrorKind::OffsetEdgeVanishes, 203, "offset_edge_vanishes"),
        (ErrorKind::OffsetCollapses, 204, "offset_collapses"),
    ];

    /// Every kind's code and name, pinned: a code or name never changes meaning once
    /// released. A new kind adds its row here (the match below does not compile without it).
    #[test]
    fn every_kind_keeps_its_code_and_name() {
        let row = |k: ErrorKind| -> usize {
            match k {
                ErrorKind::InvalidInput => 0,
                ErrorKind::NotFound => 1,
                ErrorKind::Degenerate => 2,
                ErrorKind::NotConverged => 3,
                ErrorKind::Unsupported => 4,
                ErrorKind::Failed => 5,
                ErrorKind::Missing => 6,
                ErrorKind::OutsideDomain => 7,
                ErrorKind::NotWithinTolerance => 8,
                ErrorKind::PortInvariant => 9,
                ErrorKind::Unported => 10,
                ErrorKind::Cancelled => 11,
                ErrorKind::PreparationRequired => 12,
                ErrorKind::FaceTrimsUnavailable => 13,
                ErrorKind::OutOfFuel => 14,
                ErrorKind::FilletTooLarge => 15,
                ErrorKind::BallDoesNotFit => 16,
                ErrorKind::RailLeavesFace => 17,
                ErrorKind::FaceConsumed => 18,
                ErrorKind::BandsOverlap => 19,
                ErrorKind::BallsFold => 20,
                ErrorKind::ChamferOffsetFolds => 21,
                ErrorKind::CutsThePart => 22,
                ErrorKind::BreaksThrough => 23,
                ErrorKind::BallOffsetCollapses => 24,
                ErrorKind::CornersTakeWholeEdge => 25,
                ErrorKind::RunsIntoMaterial => 26,
                ErrorKind::CliffOverflowRefused => 27,
                ErrorKind::CliffEndFaceNotPlanar => 28,
                ErrorKind::CliffOverflowShape => 29,
                ErrorKind::CliffSubtractionLeavesNoSolid => 30,
                ErrorKind::CreaseAcrossTangentEdge => 31,
                ErrorKind::RailBelowResolution => 32,
                ErrorKind::RailPastAxis => 33,
                ErrorKind::JoinOffsetsDiffer => 34,
                ErrorKind::StripBelowResolution => 35,
                ErrorKind::EndPastSideEdge => 36,
                ErrorKind::EndOverflowsSideEdge => 37,
                ErrorKind::EndRollsIntoSmoothEnd => 38,
                ErrorKind::EndAtSeamVertex => 39,
                ErrorKind::StationDidNotConverge => 40,
                ErrorKind::TrimLeaks => 41,
                ErrorKind::StageFailed => 42,
                ErrorKind::TangentContinuationEnd => 43,
                ErrorKind::OverflowKeepsNothing => 44,
                ErrorKind::RemovalNotExact => 45,
                ErrorKind::NotARemovableFillet => 46,
                ErrorKind::SideEdgeDegenerate => 47,
                ErrorKind::SplitEndNotPlanar => 48,
                ErrorKind::CornerEdgesNotComputed => 49,
                ErrorKind::SetbackTooShort => 50,
                ErrorKind::OffsetFolds => 51,
                ErrorKind::OffsetWallsTouch => 52,
                ErrorKind::OffsetLoopsCross => 53,
                ErrorKind::OffsetEdgeVanishes => 54,
                ErrorKind::OffsetCollapses => 55,
            }
        };
        for (i, &(kind, code, name)) in PINNED.iter().enumerate() {
            assert_eq!(row(kind), i, "{kind:?} is listed once, in order");
            assert_eq!(kind.code(), code, "{kind:?}");
            assert_eq!(kind.name(), name, "{kind:?}");
            assert_eq!(kind.to_string(), name);
        }
        assert!(
            PINNED.windows(2).all(|w| w[0].1 < w[1].1),
            "codes are unique and ascending"
        );
        // the blend's classes: 101 to 127 are the record's numbers less 200, with no gap; 128
        // to 135 follow them
        let blend: Vec<u16> = PINNED
            .iter()
            .map(|r| r.1)
            .filter(|c| (101..200).contains(c))
            .collect();
        assert_eq!(blend, (101..=135).collect::<Vec<u16>>());
        // 134, a step of the executive that failed at a corner's edges, classes nothing, as the
        // executive's other steps (Failed) do not: the cause it keeps decides
        let corner = ErrorKind::CornerEdgesNotComputed;
        assert!(
            !corner.is_defect()
                && !corner.is_refusal()
                && !corner.sized()
                && !corner.is_port_failure()
        );
        // defects, refusals and the sized ones
        let defects = [115, 125, 126, 127];
        let unsized_refusals = [102, 128, 130, 131, 132, 133];
        for &(kind, code, _) in PINNED
            .iter()
            .filter(|r| (101..=133).contains(&r.1) || r.1 == 135)
        {
            assert_eq!(kind.is_defect(), defects.contains(&code), "{kind:?}");
            assert_eq!(kind.is_refusal(), !defects.contains(&code), "{kind:?}");
            assert_eq!(
                kind.sized(),
                !defects.contains(&code) && !unsized_refusals.contains(&code),
                "{kind:?}"
            );
            assert!(!kind.is_port_failure(), "{kind:?}");
        }
        // 128, a round that ends where its edge runs on tangentially, is refused whatever its
        // size (the way out is to blend the edge it runs on into with it): it is not sized (the
        // kernel's `a_tangent_continuation_end_offers_no_size` checks its failure offers no size)
        let tangent = ErrorKind::TangentContinuationEnd;
        assert_eq!(tangent.code(), 128);
        assert!(tangent.is_refusal() && !tangent.sized());
        assert!(ErrorKind::OffsetFolds.sized() && ErrorKind::OffsetCollapses.sized());
        assert!(ErrorKind::FilletTooLarge.sized());
        assert!(ErrorKind::PortInvariant.is_defect());
        for kind in [
            ErrorKind::Failed,
            ErrorKind::Missing,
            ErrorKind::Unported,
            ErrorKind::Cancelled,
            ErrorKind::OutOfFuel,
        ] {
            assert!(
                !kind.is_defect() && !kind.is_refusal() && !kind.sized(),
                "{kind:?}"
            );
        }
    }

    /// `is_defect`'s list as it stood before `response`, copied unchanged.
    const DEFECTS: &[ErrorKind] = &[
        ErrorKind::CliffSubtractionLeavesNoSolid,
        ErrorKind::StationDidNotConverge,
        ErrorKind::TrimLeaks,
        ErrorKind::StageFailed,
        ErrorKind::PortInvariant,
    ];

    /// `is_refusal`'s list as it stood before `response`, copied unchanged.
    const REFUSALS: &[ErrorKind] = &[
        ErrorKind::FilletTooLarge,
        ErrorKind::BallDoesNotFit,
        ErrorKind::RailLeavesFace,
        ErrorKind::FaceConsumed,
        ErrorKind::BandsOverlap,
        ErrorKind::BallsFold,
        ErrorKind::ChamferOffsetFolds,
        ErrorKind::CutsThePart,
        ErrorKind::BreaksThrough,
        ErrorKind::BallOffsetCollapses,
        ErrorKind::CornersTakeWholeEdge,
        ErrorKind::RunsIntoMaterial,
        ErrorKind::CliffOverflowRefused,
        ErrorKind::CliffEndFaceNotPlanar,
        ErrorKind::CliffOverflowShape,
        ErrorKind::CreaseAcrossTangentEdge,
        ErrorKind::RailBelowResolution,
        ErrorKind::RailPastAxis,
        ErrorKind::JoinOffsetsDiffer,
        ErrorKind::StripBelowResolution,
        ErrorKind::EndPastSideEdge,
        ErrorKind::EndOverflowsSideEdge,
        ErrorKind::EndRollsIntoSmoothEnd,
        ErrorKind::EndAtSeamVertex,
        ErrorKind::TangentContinuationEnd,
        ErrorKind::OverflowKeepsNothing,
        ErrorKind::RemovalNotExact,
        ErrorKind::NotARemovableFillet,
        ErrorKind::SideEdgeDegenerate,
        ErrorKind::SplitEndNotPlanar,
        ErrorKind::SetbackTooShort,
        ErrorKind::OffsetFolds,
        ErrorKind::OffsetWallsTouch,
        ErrorKind::OffsetLoopsCross,
        ErrorKind::OffsetEdgeVanishes,
        ErrorKind::OffsetCollapses,
    ];

    /// The refusals `sized` left out before `response`, copied unchanged.
    const NOT_SIZED: &[ErrorKind] = &[
        ErrorKind::RailLeavesFace,
        ErrorKind::TangentContinuationEnd,
        ErrorKind::RemovalNotExact,
        ErrorKind::NotARemovableFillet,
        ErrorKind::SideEdgeDegenerate,
        ErrorKind::SplitEndNotPlanar,
        ErrorKind::OffsetWallsTouch,
        ErrorKind::OffsetLoopsCross,
        ErrorKind::OffsetEdgeVanishes,
    ];

    /// `response` gives every kind the answers `is_defect`, `is_refusal` and `sized` gave
    /// before it (the three lists above, copied as they stood), and its two new answers only to
    /// the kinds that were in none of them: `Stopped` to a cancellation and a spent work budget,
    /// `Unclassed` to the rest.
    #[test]
    fn response_keeps_the_three_lists() {
        for &(kind, _, _) in PINNED {
            let defect = DEFECTS.contains(&kind);
            let refusal = REFUSALS.contains(&kind);
            let sized = refusal && !NOT_SIZED.contains(&kind);
            assert_eq!(kind.is_defect(), defect, "{kind:?}");
            assert_eq!(kind.is_refusal(), refusal, "{kind:?}");
            assert_eq!(kind.sized(), sized, "{kind:?}");
            let response = if defect {
                Response::Defect
            } else if sized {
                Response::Sized
            } else if refusal {
                Response::Refusal
            } else if matches!(kind, ErrorKind::Cancelled | ErrorKind::OutOfFuel) {
                Response::Stopped
            } else {
                Response::Unclassed
            };
            assert_eq!(kind.response(), response, "{kind:?}");
        }
        assert!(
            DEFECTS.iter().all(|k| !REFUSALS.contains(k)),
            "no kind was both"
        );
        assert!(NOT_SIZED.iter().all(|k| REFUSALS.contains(k)));
    }

    /// The kinds registry (`kinds.txt`) and the enum agree both ways. Every kind has its row,
    /// with its code, name and response; every row in use is a kind; an allotted or retired
    /// code is no kind. Codes are unique and ascending, and each is in its allotter's range:
    /// block 0 is upstream's, and in each block from 100 up upstream allots x00 to x89 and a
    /// downstream kernel x90 to x99.
    #[test]
    fn the_registry_lists_every_kind() {
        let mut lines = include_str!("../kinds.txt")
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty() && !l.starts_with('#'))
            .map(|l| l.split_whitespace().collect::<Vec<_>>());
        assert_eq!(
            lines.next(),
            Some(vec![
                "code", "name", "response", "allotter", "since", "status"
            ])
        );
        let mut last = None;
        let mut in_use = 0;
        for row in lines {
            let [code, name, response, allotter, since, status] = row[..] else {
                panic!("{row:?}: six columns");
            };
            let code: u16 = code.parse().expect("the code is a number");
            assert!(last < Some(code), "{code}: codes are unique and ascending");
            last = Some(code);
            let downstream = code >= 100 && code % 100 >= 90;
            assert_eq!(
                allotter,
                if downstream { "downstream" } else { "upstream" },
                "{code}"
            );
            let kind = PINNED.iter().find(|r| r.1 == code);
            match status {
                "in_use" => {
                    let &(kind, _, pinned) = kind.expect("a code in use is a kind");
                    assert_eq!(name, pinned, "{code}");
                    assert_eq!(response, kind.response().name(), "{code}");
                    assert!(
                        since == "unreleased" || since.split('.').count() == 3,
                        "{code}: since {since}"
                    );
                    in_use += 1;
                }
                "allotted" | "retired" => assert!(kind.is_none(), "{code} is {status}"),
                _ => panic!("{code}: status {status}"),
            }
        }
        assert_eq!(in_use, PINNED.len(), "every kind has its row");
        // the enum as written, so a kind left out of the pinned table (and so out of the
        // registry) fails too; read by lines, so a CRLF checkout reads the same
        let written: Vec<(&str, u16)> = include_str!("kind.rs")
            .lines()
            .skip_while(|l| l.trim_end() != "pub enum ErrorKind {")
            .skip(1)
            .take_while(|l| l.trim_end() != "}")
            .map(str::trim)
            .filter(|l| !l.starts_with("//"))
            .filter_map(|l| l.strip_suffix(',')?.split_once(" = "))
            .map(|(name, code)| (name, code.parse().expect("the code is a number")))
            .collect();
        let pinned: Vec<(String, u16)> = PINNED
            .iter()
            .map(|&(kind, code, _)| (format!("{kind:?}"), code))
            .collect();
        assert_eq!(
            written.len(),
            pinned.len(),
            "every kind of the enum is pinned"
        );
        for (w, p) in written.iter().zip(&pinned) {
            assert_eq!(
                (w.0, w.1),
                (p.0.as_str(), p.1),
                "the enum and the table, in order"
            );
        }
    }
}
