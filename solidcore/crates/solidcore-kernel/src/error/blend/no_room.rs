//! The class of a blend larger than its faces allow, by its reason.
//!
//! Upstream: none. One of the modules of the blend failure causes, re-exported from
//! [`super`].

use crate::error::ErrorKind;

/// The class of a blend larger than its faces allow, for `reason`:
/// [`ErrorKind::FilletTooLarge`] (100) for a weld bead larger than its faces take, one of
/// the blend's refusal classes 101 to 124 (the cliff overflow's own refusals grouped by
/// what decides them), [`ErrorKind::TangentContinuationEnd`] (128) or
/// [`ErrorKind::OverflowKeepsNothing`] (129).
/// [`ErrorKind::CliffSubtractionLeavesNoSolid`] is the one defect among them.
#[must_use]
#[allow(
    clippy::match_same_arms,
    reason = "one arm per variant, sorted by name, so causes added in parallel touch disjoint lines"
)]
pub const fn no_room_class(reason: NoRoomReason) -> ErrorKind {
    use NoRoomReason as R;
    match reason {
        // a Join's: the round's ball does not fit its face where its contact line must cross
        // the edge between the rounds' faces
        R::BallDoesNotFit => ErrorKind::BallDoesNotFit,
        R::BallsFold => ErrorKind::BallsFold,
        R::BandsOverlap => ErrorKind::BandsOverlap,
        // a weld bead larger than its faces take: the error names the size that builds
        R::BeadCutsFace => ErrorKind::FilletTooLarge,
        R::BreaksThrough => ErrorKind::BreaksThrough,
        R::CliffBoundaryBranches => ErrorKind::CliffOverflowShape,
        R::CliffBoundaryClosed => ErrorKind::CliffOverflowShape,
        R::CliffBoundaryLeavesAlongNoSideEdge => ErrorKind::CliffOverflowShape,
        R::CliffBoundaryOnTwoFaces => ErrorKind::CliffOverflowShape,
        R::CliffClosingFaceUnbounded => ErrorKind::CliffOverflowShape,
        R::CliffEndFaceNotPlanar => ErrorKind::CliffEndFaceNotPlanar,
        R::CliffEndNotCut => ErrorKind::CliffOverflowShape,
        R::CliffLawNotHeld => ErrorKind::CliffOverflowShape,
        R::CliffSubtractionLeavesNoSolid => ErrorKind::CliffSubtractionLeavesNoSolid,
        R::ConcaveOverflow => ErrorKind::RailLeavesFace,
        R::CornersTakeWholeEdge => ErrorKind::CornersTakeWholeEdge,
        R::CreaseAcrossTangentEdge => ErrorKind::CreaseAcrossTangentEdge,
        R::CutsThePart => ErrorKind::CutsThePart,
        R::EndAtSeamVertex => ErrorKind::EndAtSeamVertex,
        // an End the round overflows: past its side edge, or over its end face whole
        R::EndOverflowsSideEdge => ErrorKind::EndOverflowsSideEdge,
        // an End the round overflows: past its side edge, or over its end face whole
        R::EndPassesOverEndFace => ErrorKind::EndOverflowsSideEdge,
        R::EndPastSideEdge => ErrorKind::EndPastSideEdge,
        R::EndRollsIntoSmoothEnd => ErrorKind::EndRollsIntoSmoothEnd,
        R::FaceConsumed => ErrorKind::FaceConsumed,
        R::JoinOffsetsDiffer => ErrorKind::JoinOffsetsDiffer,
        // a Join's: the round's ball does not fit its face where its contact line must cross
        // the edge between the rounds' faces
        R::JoinRailMissesSideEdge => ErrorKind::BallDoesNotFit,
        // a weld bead larger than its faces take: the error names the size that builds
        R::LegPastFace => ErrorKind::FilletTooLarge,
        // a weld bead larger than its faces take: the error names the size that builds
        R::NoToeAtLeg => ErrorKind::FilletTooLarge,
        R::OffsetCollapses => ErrorKind::BallOffsetCollapses,
        R::OffsetFolds => ErrorKind::ChamferOffsetFolds,
        R::OverflowKeepsNothing => ErrorKind::OverflowKeepsNothing,
        R::OverflowWithConcaveBlend => ErrorKind::CliffOverflowRefused,
        R::OverflowWithGlobalMerge => ErrorKind::CliffOverflowRefused,
        R::OverflowWithRollover => ErrorKind::CliffOverflowRefused,
        R::RailBelowResolution => ErrorKind::RailBelowResolution,
        R::RailLeavesFace => ErrorKind::RailLeavesFace,
        R::RailPastAxis => ErrorKind::RailPastAxis,
        R::RailRunsPastFaceIntoMaterial => ErrorKind::RunsIntoMaterial,
        R::RoundIntoMaterial => ErrorKind::RunsIntoMaterial,
        // a chamfer of setbacks too large where its foot's section touches the setback's circle
        R::SetbackFootTangent => ErrorKind::BallDoesNotFit,
        R::SetbacksChordIntoSupport => ErrorKind::RunsIntoMaterial,
        R::SetbacksCross => ErrorKind::BallsFold,
        R::StripBelowResolution => ErrorKind::StripBelowResolution,
        R::TangentContinuationEndUnsupported => ErrorKind::TangentContinuationEnd,
    }
}

/// Which of the port's blend-too-large refusals noted [`FilletErrorType::NoRoom`] (not
/// upstream). The fork's `SM_FILERR_NO_ROOM` is one code for all of them, told apart only by
/// the error info's comment; this names the refusal so a caller need not match the comment
/// (tangency-labs/solidcore#960). Read it with [`ErrorInfo::no_room_reason`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum NoRoomReason {
    /// A rolling ball does not fit a face it rolls on, whose rail would turn back on itself
    /// (WR-462): `BallIsRegular`'s station where a face does not enclose the ball (the
    /// fork's 410dfe1, WR-696).
    BallDoesNotFit,
    /// A variable round's balls fold over one another: its radius changes faster than a
    /// rolling ball can follow (the fork's `sm_BallsFold` in its circular section, WR-685),
    /// since the fork's tangency-labs/smlib#79 (410dfe1, WR-696) `BallIsRegular`'s
    /// regressive station: a round's balls, or a constant ball, folding over themselves
    /// along the edge.
    BallsFold,
    /// A blend's rail runs inside the band another blend takes off a face they share (the
    /// fork's `BandsClearOtherRails`; WR-542).
    BandsOverlap,
    /// A weld bead's arc would cut into a face at a station (#15129): its sagitta is past the
    /// open bound `(c / 2) tan(min(beta_i) / 2)` there (concave; convex `(c / 2) tan((pi -
    /// max(beta_i)) / 2)`), `c` the chord and `beta_i` the angles at which it leaves the faces.
    /// The fit is the least of those bounds over the stations checked.
    BeadCutsFace,
    /// A convex blend's section would leave the part between its rails and come back into
    /// it through an inner face: the blend would break through a wall into the hollow
    /// behind (a round on a wall thinner than it reaches; not the fork's, WR-707, #2299).
    BreaksThrough,
    /// A cliff overflow's fillet boundary branches on a face (WR-631).
    CliffBoundaryBranches,
    /// A cliff overflow's fillet boundary closes on one face (WR-631).
    CliffBoundaryClosed,
    /// A cliff overflow's fillet boundary leaves a face along no side edge of the filleted
    /// edges (WR-631).
    CliffBoundaryLeavesAlongNoSideEdge,
    /// A cliff overflow's fillet boundary lies on the surfaces of two faces (WR-631).
    CliffBoundaryOnTwoFaces,
    /// A cliff overflow's closing face meets two filleted edges at a vertex, or is not
    /// bounded by filleted edges between its side edges (WR-631).
    CliffClosingFaceUnbounded,
    /// A cliff overflow runs past a fillet end whose end face is not planar (WR-631).
    CliffEndFaceNotPlanar,
    /// The end face's plane does not cut a fillet that overflows its end in two, or does
    /// not part it from its middle (WR-631).
    CliffEndNotCut,
    /// A variable round of a cliff overflow, traced on its faces' continuations, does not
    /// hold its radius law (the fork's `sm_HoldsItsLaw`, WR-631).
    CliffLawNotHeld,
    /// Subtracting a cliff overflow's removal region from a manifold solid left no manifold
    /// solid (an empty or open body; not the fork's, WR-631 addendum).
    CliffSubtractionLeavesNoSolid,
    /// A concave blend (one that adds material) whose rail leaves its face (the fork's cliff
    /// overflow choice; WR-631).
    ConcaveOverflow,
    /// A blend past its faces keeps no length of its edge: its corners take the whole of it
    /// (the fork's `TrimAtCreases`, tangency-labs/smlib@8832ead; WR-695).
    CornersTakeWholeEdge,
    /// A blend past its faces creases a face that runs on tangentially from a face it rolls
    /// on: the rail would roll over onto it, no cliff (the fork's `TrimAtCreases`,
    /// tangency-labs/smlib@bacd0bb; WR-695).
    CreaseAcrossTangentEdge,
    /// A convex blend (one that removes material) would take all of the part between its
    /// rails somewhere along its edge and cut it into pieces (the fork's `BandCutsThePart`,
    /// tangency-labs/smlib#79 862971f, e568e45 and aac4288; WR-696).
    CutsThePart,
    /// A round's edge runs on across a seam's vertex into an edge that is not blended. Named
    /// for the typed failure record ([`crate::error::ErrorKind::EndAtSeamVertex`]); its refusal
    /// notes it once it moves onto the record.
    EndAtSeamVertex,
    /// An End of mixed convexity whose rail misses the side edge of the other convexity.
    /// Named for the typed failure record ([`crate::error::ErrorKind::EndOverflowsSideEdge`]);
    /// its refusal notes it once it moves onto the record.
    EndOverflowsSideEdge,
    /// An End on its end face whose rail passes over that face: the face falls away under
    /// the round (a ridge between the round's other face and it), so the rail on a face of
    /// the blended edge never reaches its surface and no section of it ends the round. Noted
    /// only after the End's vertices or edges failed. The fit is the largest ball whose rail
    /// still ends on the end face, less the fit margin, on the blended edge (not the fork's,
    /// SolidCraft #19454).
    EndPassesOverEndFace,
    /// An End's rail runs past its side edge's far end, onto the faces beyond (the fork's
    /// `RefuseEndPastSideEdge`). Named for the typed failure record
    /// ([`crate::error::ErrorKind::EndPastSideEdge`]); its refusal notes it once it moves onto
    /// the record.
    EndPastSideEdge,
    /// An End's rail rolls over its face's tangent edge where the round ends at a smooth
    /// vertex. Named for the typed failure record
    /// ([`crate::error::ErrorKind::EndRollsIntoSmoothEnd`]); its refusal notes it once it moves
    /// onto the record.
    EndRollsIntoSmoothEnd,
    /// The blends take the whole of a face they roll on, some at an angle to it (the fork's
    /// `FacesOutlastTheirBlends`; WR-320).
    FaceConsumed,
    /// Two blends running on into each other at a smooth vertex with different offsets:
    /// each is built on its own offsets, so their rails do not reach the shared section the
    /// Join ends them on. The fit is the smaller offset, on the edge of the larger (not the
    /// fork's, #2905).
    JoinOffsetsDiffer,
    /// Two rounds running on into each other across an edge between their faces, tangent
    /// along it, end on the section where their contact lines cross that edge, and a
    /// constant round's contact line never reaches it: the largest ball touching the round's
    /// face on that edge and its other face is smaller than the round, so no ball of its
    /// radius fits there. Noted only after the Join's vertex geometry failed. The fit is that
    /// largest ball, less the fit margin, on the first round's edge (not the fork's, #17224).
    JoinRailMissesSideEdge,
    /// A weld bead's toe at its leg lies off its face (#15129, the foot blend,
    /// [`crate::blend::foot_blend`]): the face ends nearer the joint line than the leg. The fit
    /// is the largest leg on that side whose toe stays on the face at the stations checked.
    LegPastFace,
    /// A weld bead's face has no point at the leg's distance from the joint line on its side
    /// in a station's plane (#15129): the face turns away or back within the leg, so no toe
    /// leaves the joint line along it. The fit, where there is one, is a leg on that side at
    /// which its feet are proved over the weld; where none is proved no size is named.
    NoToeAtLeg,
    /// A constant ball as wide as a face it rolls on (a cylinder or sphere of its radius,
    /// the ball inside): its offset of that face collapses onto the axis or the centre, so
    /// its centre does not move along the edge, and the zone it sweeps has no section of the
    /// ball at an end of the edge, so no round ends there (not the fork's, #2401). Also a
    /// constant ball as wide as a face it rolls on by the face's definition (a cylinder,
    /// sphere, torus or round of its radius), whose regularity judges no station along the
    /// edge (#16768).
    OffsetCollapses,
    /// Two unequal offsets (a chamfer of two distances) where a face curves tighter than
    /// the offset along it, which folds there (the fork's `BallIsRegular`, 410dfe1;
    /// WR-696).
    OffsetFolds,
    /// A blend past its faces keeps no length of its edge and no corner takes any of it: the
    /// trim takes the whole of it, as a knife edge's chamfer wider than the body does (not
    /// the fork's, #15250). The fit, where the kernel computes one, is the size beyond which
    /// the blend keeps nothing (a knife edge's chamfer between a plane and a cylinder tangent
    /// to it) or where its rails stay on their faces, less the fit margin.
    OverflowKeepsNothing,
    /// A rail leaves its face while another blend adds material (WR-631).
    OverflowWithConcaveBlend,
    /// A rail leaves its face and the fillet ends on more than one face (the global merge,
    /// WR-631).
    OverflowWithGlobalMerge,
    /// A rail leaves its face while a rail rolls over a tangent edge (WR-631).
    OverflowWithRollover,
    /// A rail of a constant ball's round or chamfer along an arc would have its ends
    /// within the part's resolution of each other (two vertex tolerances) without closing
    /// to a point: a chamfer just short of the corner rounds it runs round, its corner
    /// arcs on the bottom face shorter than the part resolves (not the fork's, #2546,
    /// WR-739).
    RailBelowResolution,
    /// A rail leaves the face it rolls on between its ends (the fork's
    /// `RailsFitTheirFaces`; WR-302) where no cliff cuts the face off: a closed rail that
    /// leaves past one end of the filleted edge and comes back past the other, off its face
    /// across the whole span between the ends (`RailsFit::wraps_past_both_ends`,
    /// tangency-labs/solidcore#2175; a run wholly past the ends is trimmed there, #17646). A rail that leaves
    /// across a cliff is built as a cliff overflow or refused with the overflow's own reason
    /// ([`Self::ConcaveOverflow`] and the others).
    RailLeavesFace,
    /// A rail of a constant ball's round or chamfer along an arc would lie on the far side
    /// of the arc's axis from the edge: its section runs through the axis (a chamfer wider
    /// than the round it runs round). The size at which the rail closes to a point on the
    /// axis builds (not the fork's, #2546, WR-739).
    RailPastAxis,
    /// A kept rail of a blend past its faces runs off a face into the material where the
    /// face cannot be carried on to it (the fork's `sm_Extend`, tangency-labs/smlib@99e57b8,
    /// 2d4b154 and bc8c44d; WR-695); the error's comment names which case.
    RailRunsPastFaceIntoMaterial,
    /// A round or curvature-continuous blend whose rail leaves its face into the body's
    /// material, beyond a wall (WR-631).
    RoundIntoMaterial,
    /// A chamfer of setbacks held at every station whose foot's system is singular: the
    /// support's section touches the circle of the setback about the edge point (#13710,
    /// `blend::fillet_section::setback_station`'s foot), so the foot does not move
    /// regularly with the edge and the asked chamfer does not fit there.
    SetbackFootTangent,
    /// A chamfer of setbacks held at every station whose section's chord runs into a support
    /// at its foot (#13710, `SetbackFs::check_chord_leaves_supports`): across a convex support
    /// past where the chord is tangent to it, so the chamfer would gouge that support.
    SetbacksChordIntoSupport,
    /// A chamfer of setbacks held at every station whose stations cross: a foot past the
    /// edge's polar line, `1/κ` from it along its principal normal (#13710,
    /// `blend::fillet_section::setback_station`), so neighbouring stations' planes meet
    /// inside the chamfer.
    SetbacksCross,
    /// A blend past its faces would leave a strip of the body, along an edge of the body,
    /// thinner than the part resolves: the edge lies off the blend by less than the trim's
    /// tolerance and the body's together, within which the strip's vertices are one. The
    /// fit is the blend's size less the fit margin (not the fork's, #2404).
    StripBelowResolution,
    /// A round that ends where its edge runs on tangentially is built only alone, with both
    /// its ends such ends, and with its faces' sections at the ends straight (not the fork's,
    /// WR-674).
    TangentContinuationEndUnsupported,
}

/// What a refusal's fit sizes (the fork's `SM_FIT_RADIUS`, `SM_FIT_SCALE`, `SM_FIT_CHORD`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FitKind {
    /// `SM_FIT_CHORD`: a chord width.
    Chord = 2,
    /// `SM_FIT_RADIUS`: a constant ball's radius (a round's radius, an equal chamfer's
    /// solver radius).
    #[default]
    Radius = 0,
    /// `SM_FIT_SCALE`: the factor on two unequal offsets (a chamfer of two distances).
    Scale = 1,
}

/// The largest size that builds a refused blend (the fork's `GetFitRadius`, `GetFitEdge`,
/// `GetFitKind`; [`FilletExecutive::fit_size`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FitSize<O> {
    /// The size: `> 0`, or `0` when no size builds.
    pub size: f64,
    /// The blended edge it is for.
    pub edge: Option<O>,
    /// What it sizes.
    pub kind: FitKind,
}
