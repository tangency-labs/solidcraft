//! A blend refused on one of its edges or corners, with what an application words it with.
//!
//! Upstream: none. One of the modules of the blend failure causes, re-exported from
//! [`super`].

use solidcore_failure::ErrorKind;

use crate::topology::edge::NotBlendable;
use crate::topology::{EdgeId, VertexId};
use crate::{EntityRef, SolidError};

/// Why a blend is refused on one of its edges or corners. Each carries the entities and
/// sizes an application words it with.
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub enum BlendRefusal {
    /// A chamfer's angle to its first face that runs out past the other face instead of
    /// meeting it: the chamfer's line and the other face meet only at an angle less than
    /// pi less the wedge between the faces. Radians, at the wedge the edge's chamfer is
    /// measured at ([`crate::surface::procedural_blend::chamfer`]).
    ChamferAngleTooLarge {
        /// The edge.
        edge: EdgeId,
        /// The angle asked.
        angle: f64,
        /// The bound below which an angle meets the other face: pi less the wedge.
        largest: f64,
    },
    /// A chamfer held at every station that comes out another size than asked along the whole of
    /// `edge`, beside a face that bends across it: its sizes are read on the faces' tangents at
    /// its own feet, which meet off the edge there. No chamfer that holds the size asked beside
    /// that face and meets the chain's other chamfers is built.
    ChamferHeldOffSize {
        /// The edge.
        edge: EdgeId,
        /// How much of the section the sizes ask for is missing, in percent of it (negative
        /// where the chamfer comes out larger).
        percent_small: f64,
    },
    /// A blend that cannot end at `vertex`, where its edge runs on tangentially into
    /// `continues_into`, an edge of its convexity that is not blended
    /// ([`crate::error::blend::NoRoomReason::TangentContinuationEndUnsupported`]):
    /// blending `continues_into` with it ([`tangent_chain`]) runs the blend on.
    ContinuesInto {
        /// The blended edge.
        edge: EdgeId,
        /// Where the blend would end.
        vertex: VertexId,
        /// The edge it runs on into.
        continues_into: EdgeId,
    },
    /// The edge has no blend: it has no blend edge use
    /// ([`edge::blend_edgeuse_or_why`]).
    EdgeNotBlendable {
        /// The edge.
        edge: EdgeId,
        /// Why.
        reason: NotBlendable,
    },
    /// A variable round of a closed edge whose law has a corner where the edge closes: its
    /// slope along the edge at the edge's start differs from its slope at the edge's end
    /// (as a law through points rising from its start and falling back to it does), as
    /// [`crate::blend::fillet_law::FilletLaw::corner_parameters`] tells a corner inside the
    /// edge. The round's two ends there are two touch circles of the one ball at the
    /// edge's vertex, and a round closing on itself is joined there in one section, which
    /// builds only where they nearly coincide (`blend_refusal::law_corner_where_it_closes`); on a
    /// circular rim the vertex is moved off the corner first (`blend::closed_rim`).
    LawCornerWhereItCloses {
        /// The closed edge.
        edge: EdgeId,
        /// The law's radius per unit length along the edge at its start.
        start_slope: f64,
        /// The law's radius per unit length along the edge at its end.
        end_slope: f64,
    },
    /// A variable round of a closed edge whose law ends at another radius than it starts at,
    /// by more than the body's intersection tolerance: the edge's two ends are one vertex,
    /// and the round's balls there, one of each radius, are not one ball within `tolerance`,
    /// so no round has both (`blend_refusal::law_ends_apart`).
    LawEndsApart {
        /// The closed edge.
        edge: EdgeId,
        /// The law's radius at the edge's start.
        start_radius: f64,
        /// The law's radius at the edge's end.
        end_radius: f64,
        /// The body's intersection tolerance the two balls are compared within.
        tolerance: f64,
    },
    /// A round too small to change the part or for the kernel to build ([`round_too_small`]):
    /// its faces turn by `turn` across the edge (radians, the least at the kernel's
    /// stations), so a round of the radius asked lies within `tolerance` of the edge, or is
    /// narrower across its faces than the blend takes (eight times the body's tolerance,
    /// [`is_radius_supported`]). `smallest_radius` is the least radius the refusal lets
    /// through, the larger of `tolerance / (sec(turn / 2) - 1)` and
    /// `8 tol / (2 sin(turn / 2))` (raised by one part in a million, as the kernel fails
    /// at that width exactly at some turns). It rounded the edge at the turns measured (90,
    /// 120 and 135 degrees); across a sharper edge (60, 45) the kernel can still fail above it.
    RoundTooSmall {
        /// The edge.
        edge: EdgeId,
        /// The least turn of the faces' normals across it, radians.
        turn: f64,
        /// The edge's tolerance (at least the body's).
        tolerance: f64,
        /// The least radius the refusal lets through.
        smallest_radius: f64,
    },
    /// A setback asked at `vertex` that does not fit on the corner's edges, or on its rounds
    /// where a far corner cuts them: one below `largest` fits. `why` says which test
    /// refused it.
    SetbackTooLong {
        /// The corner's vertex.
        vertex: VertexId,
        /// The size the refusing test names ([`SetbackTooLongWhy`] says which and how).
        largest: f64,
        /// Which test refused it.
        why: SetbackTooLongWhy,
    },
    /// A setback asked at `vertex` too short for the corner: `least` is the least setback the
    /// refusing test takes, and `why` says which test refused it and whether a setback of
    /// `least` builds the corner by it.
    SetbackTooShort {
        /// The corner's vertex.
        vertex: VertexId,
        /// The least setback the refusing test takes ([`SetbackTooShortWhy`] says which and
        /// how).
        least: f64,
        /// Which test refused it.
        why: SetbackTooShortWhy,
    },
    /// A Setback corner at `vertex` that no setback the kernel tries is certified to build, asked
    /// for or not. No size is named, as none is known: `why` says which setbacks were tried and
    /// which test refused them. It does not prove that no other setback builds.
    SetbackUncertified {
        /// The corner's vertex.
        vertex: VertexId,
        /// Which test refused it.
        why: SetbackUncertifiedWhy,
    },
    /// At a Setback corner whose setbacks grow during fill construction (beside a curved
    /// face, or unequal planar G1 rounds on real rails), growth along an edge was stopped by
    /// where a far corner cuts one of its round's rails (less the fit margin and ease), and
    /// no fill up to the rails' reach certifies. `reach` is the least such bound among the
    /// stopped edges, less the ease, and never below the setback that edge grows from:
    /// unlike [`Self::SetbackTooLong`], no setback up to `reach` is certified to build.
    SetbackUncertifiedWithinRails {
        /// The corner's vertex.
        vertex: VertexId,
        /// The certified rail-reach bound, less the ease, that stopped the growth.
        reach: f64,
    },
    /// A Swept turn at `vertex` that no radius of its rounds builds: its side edge is sharp
    /// and of the rounds' convexity, so their ball cannot circle it
    /// ([`crate::blend::blend_corner::swept::classify_swept`]). The ball passes a side edge
    /// rounded first at a radius of at least `least_radius`, the rounds' radius (the larger
    /// where they differ within the tolerance; `docs/generic-blend.md`, Turn: R >= r). The
    /// side edge's other tests for a Swept turn (not tangent, straight and square to both
    /// rounded edges on a plane) are not made before this refusal.
    SweptTurnPastSharpEdge {
        /// The corner's vertex.
        vertex: VertexId,
        /// The sharp side edge between the rounds.
        side_edge: EdgeId,
        /// The least radius `side_edge` is rounded at for the ball to pass it.
        least_radius: f64,
    },
}

/// Which test refused a setback as too short ([`BlendRefusal::SetbackTooShort`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum SetbackTooShortWhy {
    /// At a Setback corner beside a curved face, its fill is not certified no more concave
    /// than its faces at it. `least` is the setback at the least scale of it, on a grid of
    /// thousandths, at which it is (or the rails' reach less the ease where that certifies
    /// and the largest grid step below it does not); with its ease it lies within the
    /// corner's rooms and the rounds' rail reaches.
    ConcaveFill,
    /// At a Setback corner, its G1 fill is not certified convex at it. `least` is the setback
    /// at the least scale of it, on a grid of thousandths, at which the fill is certified
    /// convex; with its ease it lies within the corner's rooms.
    ConvexFill,
    /// It does not reach past where the rails of the rounds beside one of the corner's edges
    /// cross the edge ([`crate::blend::blend_setback::distances`]; between planar faces one
    /// at the crossing, to a millionth of it, is refused too: the rails would cross at their
    /// ends). `least` is the farthest they cross it from the vertex, which a setback must be
    /// more than. One just past it ([`crate::blend::blend_setback::past_crossing`]) passes
    /// this test only: the corner's later tests may still refuse it.
    RailsCross,
}

/// Which test refused a setback as too long ([`BlendRefusal::SetbackTooLong`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum SetbackTooLongWhy {
    /// With its ease it leaves an edge at its corner no length past the far end's claim (that
    /// end's fill's setback and ease, or the setback set on its corner; 0 where it has none):
    /// an open bound. Decided before the blends are traced, but at the Setback on an edge
    /// whose far end makes no claim once the far corners are placed, refused as
    /// [`SetbackTooLongWhy::PastRails`] instead where a far corner cuts a round's rail nearer
    /// (#13649). `largest` is the least of
    /// `length - ease - far` less the fit margin, a thousand of the edge's tolerances, and a
    /// setback above it is refused.
    Overlap,
    /// At a Setback corner, with its ease it reaches along an edge as far as a far corner
    /// cuts one of the edge's round's rails, less the fit margin. `largest` is that reach
    /// less the ease.
    PastRails,
    /// At a Setback corner beside a curved face, the piece it takes out of a face (bounded by
    /// the face's spring curve, the end sections' traces on the face and its two edges from
    /// the vertex to their setbacks) holds another edge or loop of the face, or is not shown
    /// not to (solidcore#2343 (d), condition 2). `largest` is the largest scale of the asked
    /// setbacks at which every spring curve stays on its face and no piece holds another edge
    /// of its face, times the setback.
    PieceHoldsEdge,
    /// At a Setback corner, with its ease it does not lie below an edge's room by the
    /// tolerance: `setback + ease >= length - claim - tol`, the far end's claim its fill's
    /// setback and ease (0 where the far end has no fill: a far N x N corner's set setback is
    /// claimed by [`SetbackTooLongWhy::Overlap`] only). `largest` is the least of
    /// `room - ease`.
    Room,
    /// At a Setback corner, it takes a spring curve off its face: the curve comes within the
    /// tolerances of another edge of the face, or is not shown not to (solidcore#2343 (d)).
    /// `largest` is the largest scale of the asked setbacks that keeps every spring curve on
    /// its face, times the setback.
    SpringLeaves,
}

/// Which test left a Setback corner with no setback certified to build it
/// ([`BlendRefusal::SetbackUncertified`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum SetbackUncertifiedWhy {
    /// Beside a curved face, the fill is not certified no more concave than its faces at the
    /// corner's setbacks, nor at the largest its growth tries: twice them, or less where the
    /// rule's meet their edge's room or a larger one places no fill. Setbacks whose vertices
    /// are not placed count as not certified.
    ConcaveFill,
    /// Between planes, the G1 fill is not certified convex at the corner's setbacks, nor at the
    /// largest its growth tries: twice them, or less where the rule's meet their edge's room.
    /// Setbacks whose vertices are not placed count as not certified.
    ConvexFill,
    /// The fill is certified (between planes it may be the one on the corner's model rounds)
    /// only at a larger setback than the one asked, which with its ease does not fit on the
    /// corner's edges.
    PastRoom,
    /// Beside a curved face, the setbacks whose piece of each face is shown to hold no other
    /// edge or loop of it ([`SetbackTooLongWhy::PieceHoldsEdge`]) are none, or none at which
    /// the fill is certified. Where none is, this is the test the corner's own setbacks fail.
    PieceHoldsEdge,
    /// Beside a curved face, the setbacks that are shown to keep every spring curve on its face
    /// ([`SetbackTooLongWhy::SpringLeaves`]) are none, or none at which the fill is certified.
    /// Where none is, this is the test the corner's own setbacks fail.
    SpringLeaves,
}

impl BlendRefusal {
    /// The stable [`ErrorKind`] of this refusal.
    #[must_use]
    #[allow(clippy::match_same_arms, reason = "one arm per cause")]
    pub const fn kind(&self) -> ErrorKind {
        match *self {
            Self::ChamferAngleTooLarge { .. } => ErrorKind::FilletTooLarge,
            Self::ChamferHeldOffSize { .. } => ErrorKind::Unsupported,
            Self::ContinuesInto { .. } => ErrorKind::TangentContinuationEnd,
            Self::EdgeNotBlendable { .. } => ErrorKind::InvalidInput,
            Self::LawCornerWhereItCloses { .. } => ErrorKind::InvalidInput,
            Self::LawEndsApart { .. } => ErrorKind::InvalidInput,
            Self::RoundTooSmall { .. } => ErrorKind::StripBelowResolution,
            Self::SetbackTooLong { .. } => ErrorKind::CornersTakeWholeEdge,
            Self::SetbackTooShort { .. } => ErrorKind::SetbackTooShort,
            Self::SetbackUncertified { .. } => ErrorKind::Failed,
            Self::SetbackUncertifiedWithinRails { .. } => ErrorKind::CornersTakeWholeEdge,
            Self::SweptTurnPastSharpEdge { .. } => ErrorKind::FilletTooLarge,
        }
    }

    /// [`crate::SolidError::BlendRefused`] with this refusal, the status `code`.
    #[must_use]
    pub const fn error(self, operation: &'static str, code: i32) -> SolidError {
        SolidError::BlendRefused {
            operation,
            code,
            refusal: self,
        }
    }

    /// The entity refused: the edge, or the corner's vertex.
    #[must_use]
    #[allow(clippy::match_same_arms, reason = "one arm per cause, sorted by name")]
    pub const fn entity(&self) -> EntityRef {
        match *self {
            Self::ChamferAngleTooLarge { edge, .. } => EntityRef::Edge(edge),
            Self::ChamferHeldOffSize { edge, .. } => EntityRef::Edge(edge),
            Self::ContinuesInto { edge, .. } => EntityRef::Edge(edge),
            Self::EdgeNotBlendable { edge, .. } => EntityRef::Edge(edge),
            Self::LawCornerWhereItCloses { edge, .. } => EntityRef::Edge(edge),
            Self::LawEndsApart { edge, .. } => EntityRef::Edge(edge),
            Self::RoundTooSmall { edge, .. } => EntityRef::Edge(edge),
            Self::SetbackTooLong { vertex, .. } => EntityRef::Vertex(vertex),
            Self::SetbackTooShort { vertex, .. } => EntityRef::Vertex(vertex),
            Self::SetbackUncertified { vertex, .. } => EntityRef::Vertex(vertex),
            Self::SetbackUncertifiedWithinRails { vertex, .. } => EntityRef::Vertex(vertex),
            Self::SweptTurnPastSharpEdge { vertex, .. } => EntityRef::Vertex(vertex),
        }
    }
}
