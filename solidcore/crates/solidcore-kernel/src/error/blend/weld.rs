//! The weld bead gaps a blend failure names not built yet.
//!
//! Upstream: none. One of the modules of the blend failure causes, re-exported from
//! [`super`].

#[cfg(doc)]
use super::BlendFailure;

/// What a weld bead the kernel does not build yet needs ([`BlendFailure::WeldNotBuilt`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum WeldGap {
    /// Beads that meet at a vertex in a way their corner is not built for yet (#17916): not two
    /// beads at an outside corner, faces not planar at the vertex, a wall not square to the face both beads lie on, or sections
    /// that differ at an outside corner; the failure's site names the vertex.
    BeadsMeetAtVertex,
    /// A concave bead (sagitta below 0) on a face where the bound on its sagitta is not proved
    /// to keep the arc off the face between the toe and the edge. It is on a plane and on the
    /// outside of a cylinder, a cone or a sphere, and on any other face whose section turns
    /// little enough round the toe and that does not fold back over the bead
    /// (`crate::blend::foot_blend::FootBlend::station_bound`); not yet for a bead's face in two
    /// halves there. The failure's site names the edge, the face and the toe.
    ConcaveNotProved,
    /// A convex bead (sagitta above 0), on a joint that is not a straight edge between two
    /// planes, on a face where the overhang bound on its sagitta is not proved to keep the
    /// arc off the face, as for [`WeldGap::ConcaveNotProved`]
    /// (`crate::blend::foot_blend::FootBlend::station_bound`). The failure's site names the
    /// edge, the face and the toe.
    ConvexNotProved,
    /// A joint that is not a straight edge between two planes for the exact planar bead
    /// (`solidcore_blend::blend::weld_bead::beads_apart`); the bead on any joint is the foot blend's
    /// (`solidcore_blend::blend::weld_bead::bead_body`). The failure's site names the edge.
    CurvedJoint,
    /// A convex bead (sagitta above 0), on a joint that is not a straight edge between two
    /// planes, where another face of the part stands over the bead beyond a toe: it crosses
    /// the toe's normal within the arc's reach (an undercut lip, a dovetail, a hem;
    /// `crate::blend::foot_blend::FootBlend::toe_normals_clear`). The failure's site names
    /// the edge, that face and the point.
    FaceBeyondToe,
    /// Two beads of two halves (`BeadFace::Halves`) mitred at an outside corner with different
    /// halves on a face both lie on: each half is its own face's (the face named first takes
    /// the first half), and the beads' faces are named in other orders, so the halves that
    /// would meet at the mitre differ. The failure's site names the corner.
    HalvesDifferAtCorner,
    /// A bead whose toe on one face is obtuse (its second leg at most its first times the
    /// cosine of the angle between the faces, or the other way round): the exact planar
    /// bead's surface is read through the chamfer's ball, which such legs fold. The failure's
    /// site names the edge.
    ObtuseToe,
    /// A bead between two bodies whose strip from the root to a toe was not proved on its
    /// face within the proof's budget (`crate::blend::foot_blend::FootBlend::toes_on_bodies`):
    /// neither proved on the face nor proved off it. The failure's site names the point where
    /// the proof stopped.
    StripNotProved,
}
