//! A blend corner's event: the corner, its ends and turns, as the definition check reads them.

use crate::topology::{EdgeId, EdgeuseId, FaceId};

/// `SmBlendCornerEvent`: the corner events the blend corner builds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BlendCornerEvent {
    /// `SM_BCE_NONE`: not an event of the blend corner (yet).
    #[default]
    None,
    /// `SM_BCE_TURN`: two blends turn at the unblended side edge(s) between their faces.
    Turn,
    /// `SM_BCE_JOIN`: two blends whose edges continue each other (G1) at the vertex.
    Join,
    /// The section continues across a tangent rim. The two pieces of the rim
    /// and their cliff bound the material added by this blend.
    CliffJoin {
        /// The two pieces of the original rim that meet at this contact (one closed
        /// rim edge twice).
        rim: [EdgeId; 2],
        /// The cliff face beside each piece of the rim, in `rim`'s order: one face, or
        /// two faces of one surface split at the contact.
        cliff: [FaceId; 2],
    },
    /// `SM_BCE_BALL` (the fork's 79d4763): three rounds of one radius and convexity, the
    /// common ball's sphere between them ([`ball`]).
    Ball,
    /// `SM_BCE_END` (the fork's 53c47b8): one blend ends at the vertex, its side faces there
    /// not blended ([`BlendEnd`]).
    End,
    /// `SM_BCE_SETBACK` (the fork's 61547af): three or more blends, every edge there
    /// blended, each set back and the hole filled by the setback split ([`setback`]).
    Setback,
    /// `SM_BCE_MIXED` (the fork's 6fd0411, smlib#82): a convex and a concave blend
    /// continuing each other G1 across a tangent seam ([`mixed`]).
    Mixed,
    /// Not the fork's (WR-716, #2345): chamfers meeting at a vertex where every edge is
    /// chamfered, closed by their planes ([`chamfer`]).
    Chamfer,
    /// Not the fork's (#19089): three equal convex rounds at a vertex of four faces whose
    /// fourth edge is a tangent seam from a plane into a cylinder, the ball rolling on across
    /// the seam onto the cylinder until it touches the third face: a torus and the corner
    /// ball's sphere ([`support_ball`]).
    SupportBall,
    /// Not the fork's (#17346 / solidcore#2546): a Join flanking a tighter same-convexity
    /// vertical corner cylinder (`r < R`) between two planar walls square to the base plane,
    /// bridged by an exact `TightCorner` rational biquadratic patch ([`tight_corner`]), or for a
    /// chamfer (#12127) by that patch's chord surface, the exact cone from the arc to `P`.
    TightCornerJoin,
}

/// `SmBlendEnd` (the fork's 53c47b8): how an End ends, chosen when the corner is made.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BlendEnd {
    /// `SM_BEND_ON_END_FACE`: on the end face(s) between its side edges (an end rib), capped
    /// at a mixed convexity (the pinned Nx1 corner's construction).
    #[default]
    OnEndFace,
    /// `SM_BEND_OPEN`: at a lamina edge (a sheet), its end section (the pinned open
    /// corner's).
    Open,
    /// `SM_BEND_RUNS_OUT`: its side faces continue each other through the vertex, its rails
    /// meet there (the pinned degenerate corner's).
    RunsOut,
    /// `SM_BEND_AT_SMOOTH` (smlib 41a39ec): its edge runs on tangentially into an edge not
    /// blended, cut square to the edge there ([`end`]).
    AtSmooth,
    /// Not the fork's: an End on its end face whose rail on one
    /// face never reaches that face's side edge (the side edge dips towards the round and
    /// turns back short of the rail, so the round run on past the vertex would never leave
    /// the part through the end face). Cut square to its edge at the vertex, with the cap
    /// of `AtSmooth` ([`end::cap_end_whose_rail_misses_side_edge`]).
    Capped,
    /// Not the fork's (#32020): as `Capped`, but the End of the same blend at the side edge's
    /// other end misses that edge too, and the two blends meet where the cap would be: no cap,
    /// each blend ends on the other ([`end::cap_end_whose_rail_misses_side_edge`]).
    Met,
}

/// `SmBlendTurn`: a Turn's two modes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BlendTurn {
    /// `SM_BT_MITRE`: each blend run on to their intersection (the default; G0).
    #[default]
    Mitre,
    /// `SM_BT_SWEPT`: the blends' section revolved about the side edge (G1).
    Swept,
}

/// The blend corner's own members (`m_eEvent`, `m_eTurn`, `m_eEnd`) on a corner built as
/// one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct BlendCorner {
    /// `m_eEvent`.
    pub event: BlendCornerEvent,
    /// `m_eTurn`.
    pub turn: BlendTurn,
    /// `m_eEnd`: an End's kind (`SM_BEND_ON_END_FACE` unless set, as the fork's
    /// constructor).
    pub end: BlendEnd,
}

impl BlendCorner {
    /// `IsBall`: the Ball (the fork's 79d4763).
    #[must_use]
    pub fn is_ball(self) -> bool {
        self.event == BlendCornerEvent::Ball
    }

    /// `m_eEvent == SM_BCE_JOIN` (the fork's 543d25a): the Join, built on its shared
    /// section ([`FilletCorner::make_join_topology`]).
    #[must_use]
    pub fn is_join(self) -> bool {
        self.event == BlendCornerEvent::Join || self.is_cliff_join() || self.is_tight_corner_join()
    }

    /// Whether this Join flanks a tight-corner bridge ([`tight_corner`]; #17346 / solidcore#2546).
    #[must_use]
    pub fn is_tight_corner_join(self) -> bool {
        self.event == BlendCornerEvent::TightCornerJoin
    }

    /// Whether the shared section lies on the continued supports at a tangent cliff.
    #[must_use]
    pub fn is_cliff_join(self) -> bool {
        matches!(self.event, BlendCornerEvent::CliffJoin { .. })
    }

    /// `m_eEvent == SM_BCE_END` (the fork's 53c47b8): the End ([`BlendEnd`]).
    #[must_use]
    pub fn is_end(self) -> bool {
        self.event == BlendCornerEvent::End
    }

    /// `IsEndOnEndFace` (the fork's 53c47b8): an End on its end face(s).
    #[must_use]
    pub fn is_end_on_end_face(self) -> bool {
        self.event == BlendCornerEvent::End && self.end == BlendEnd::OnEndFace
    }

    /// An End cut by a plane through its vertex, whose patch is that cap
    /// ([`FilletCorner::end_cap`](crate::blend::fillet_corner::p3::FilletCorner::end_cap)):
    /// at a smooth vertex, or where a rail never reaches its side edge ([`BlendEnd::Capped`]).
    #[must_use]
    pub fn has_end_cap(self) -> bool {
        self.event == BlendCornerEvent::End
            && matches!(self.end, BlendEnd::AtSmooth | BlendEnd::Capped)
    }

    /// An End that ends on the blend facing it ([`BlendEnd::Met`]): it has no patch.
    #[must_use]
    pub fn is_met_end(self) -> bool {
        self.event == BlendCornerEvent::End && self.end == BlendEnd::Met
    }

    /// `IsClosedJoin` (the fork's 543d25a): a Join of one closed blended edge meeting
    /// itself (`solver_eus`, the corner's `m_pSolverEUs`).
    #[must_use]
    pub fn is_closed_join(self, solver_eus: Option<&[EdgeuseId]>) -> bool {
        self.is_join() && solver_eus.is_some_and(|eus| eus.len() == 1)
    }

    /// Not the fork's (#2349): a Turn of one closed blended edge meeting itself at an
    /// angle (`solver_eus`, the corner's `m_pSolverEUs`), Mitred: the round's two ends
    /// meet on the mitre as two blends turning at a side edge do
    /// ([`FilletCorner::make_closed_turn_topology`]).
    #[must_use]
    pub fn is_closed_turn(self, solver_eus: Option<&[EdgeuseId]>) -> bool {
        self.event == BlendCornerEvent::Turn && solver_eus.is_some_and(|eus| eus.len() == 1)
    }

    /// `IsSetBack`: the Setback (the fork's 61547af).
    #[must_use]
    pub fn is_setback(self) -> bool {
        self.event == BlendCornerEvent::Setback
    }

    /// `IsMixed`: the Mixed corner (the fork's 6fd0411).
    #[must_use]
    pub fn is_mixed(self) -> bool {
        self.event == BlendCornerEvent::Mixed
    }

    /// The support change ([`support_ball`]; #19089).
    #[must_use]
    pub fn is_support_ball(self) -> bool {
        self.event == BlendCornerEvent::SupportBall
    }

    /// The chamfer event ([`chamfer`]; WR-716).
    #[must_use]
    pub fn is_chamfer(self) -> bool {
        self.event == BlendCornerEvent::Chamfer
    }

    /// `IsSwept`: a Turn, Swept.
    #[must_use]
    pub fn is_swept(self) -> bool {
        self.event == BlendCornerEvent::Turn && self.turn == BlendTurn::Swept
    }

    /// `IsMitreTurn`: a Turn, Mitred, at a corner of three edges (`all_eus`, the corner's
    /// `m_pAllEUs`).
    #[must_use]
    pub fn is_mitre_turn(self, all_eus: Option<&[EdgeuseId]>) -> bool {
        self.event == BlendCornerEvent::Turn
            && self.turn == BlendTurn::Mitre
            && all_eus.is_some_and(|all| all.len() == 3)
    }
}
