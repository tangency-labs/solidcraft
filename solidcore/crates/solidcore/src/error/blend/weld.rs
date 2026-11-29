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
    /// Beads that meet at a vertex need a corner piece (#17916); the failure's site names the
    /// vertex.
    BeadsMeetAtVertex,
    /// A concave bead (sagitta below 0) on a face where the bound on its sagitta is not proved
    /// to keep the arc off the face between the toe and the edge: any face but a plane and the
    /// outside of a cylinder, a cone or a sphere
    /// (`crate::blend::foot_blend::FootBlend::station_bound`). The failure's site names the
    /// edge, the face and the toe.
    ConcaveNotProved,
    /// A convex bead (sagitta above 0), on a joint that is not a straight edge between two
    /// planes, on a face where the overhang bound on its sagitta is not proved to keep the
    /// arc off the face: any face but a plane and the outside of a cylinder, a cone or a
    /// sphere (`crate::blend::foot_blend::FootBlend::station_bound`). The failure's site
    /// names the edge, the face and the toe.
    ConvexNotProved,
    /// A joint that is not a straight edge between two planes for the exact planar bead
    /// ([`crate::blend::weld_bead::beads_apart`]); the bead on any joint is the foot blend's
    /// ([`crate::blend::weld_bead::bead_body`]). The failure's site names the edge.
    CurvedJoint,
    /// A tapered or rounded end of a flat bead (sagitta 0): the planar sweep that cuts those
    /// ends takes only a bead with a sagitta so far, even straight between two planes.
    EndShapeOfFlatBead,
    /// A tapered or rounded end of a bead on a joint that is not straight between two planes:
    /// only the planar sweep cuts those ends so far; the foot blend ends square.
    EndShapeOnCurvedJoint,
    /// A convex bead (sagitta above 0), on a joint that is not a straight edge between two
    /// planes, where another face of the part stands over the bead beyond a toe: it crosses
    /// the toe's normal within the arc's reach (an undercut lip, a dovetail, a hem;
    /// `crate::blend::foot_blend::FootBlend::toe_normals_clear`). The failure's site names
    /// the edge, that face and the point.
    FaceBeyondToe,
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
