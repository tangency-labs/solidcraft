//! Not upstream: which face's own rail a tangent edge takes in a local operation.
//!
//! `ExtendTrimEdges` lifts the edge from one edge use's old UV curve, on that face's new surface,
//! and drops it onto the other face's. That holds while the edge stays where it was on the face
//! it is lifted from. A wall moved beside a round that also rests on another edge does not keep
//! it: the round is made again, and its line of contact runs along the wall. Lifted from the
//! wall, the edge is at the old contact, off the new round. The round's own rail is still its
//! side, so lifted from the round the edge is on both.

use super::{
    curve_of, smos_max, surface_of, ClassObject, Curve, OffsetBrep, OffsetExecutive,
    OffsetGeometryCreation, SolutionObject,
};
use crate::error::Result;
use crate::kernel::Kernel;
use crate::math::{Point2, Point3, EFF_ZERO};
use crate::surface::recognise::analytic_of;
use crate::surface::surface::Surface;

impl OffsetGeometryCreation {
    /// Whether a local operation's tangent edge is to be lifted from the edge use the choice by
    /// UV curves did not take (`chosen_radial`): lifted from the chosen use, the middle of the
    /// edge is off the other face's new surface, and lifted from the other use it is on both.
    /// `false` where the two middles are one point, and where a surface is of no known kind, so
    /// nothing is known of it past its own domain.
    ///
    /// # Errors
    ///
    /// Those of the topology queries, and a cancelled or unported call.
    pub(super) fn moved_rail_is_the_other_uses<O: ClassObject + SolutionObject>(
        &self,
        k: &Kernel,
        brep: &impl OffsetBrep<O>,
        executive: &impl OffsetExecutive<O>,
        uv_curves: [O; 2],
        offsets: [Option<O>; 2],
        chosen_radial: bool,
    ) -> Result<bool> {
        let ([Some(first), Some(second)], true) = (offsets, executive.is_local_operation()) else {
            return Ok(false);
        };
        let Some(edge) = brep.edgeuse_edge(first)? else {
            return Ok(false);
        };
        let tolerance = brep.edge_tolerance(edge)?;
        // (the limit the drop is held to)
        let limit = 10.0 * smos_max(tolerance, self.this_approx_tol_3d());
        let mut sides = Vec::new();
        for (uv_curve, offset) in uv_curves.into_iter().zip([first, second]) {
            let Some(face) = brep.edgeuse_face(offset)? else {
                return Ok(false);
            };
            let Some(surface) = brep.face_surface(face)? else {
                return Ok(false);
            };
            sides.push((curve_of(brep, uv_curve)?, surface_of(brep, surface)?));
        }
        if chosen_radial {
            sides.reverse();
        }
        let [(chosen_uv, chosen_surface), (other_uv, other_surface)] = sides.as_slice() else {
            return Ok(false);
        };
        let middle = |uv: &Curve, surface: &Surface| -> Result<Point3> {
            let at = uv.evaluate_point(k, uv.natural_interval().evaluate(0.5))?;
            surface.evaluate_point(k, Point2::new(at.x, at.y))
        };
        // A tangent face's own surface is still near the old line of contact: beside an exact
        // surface, a gap past rounding tells it from the new one.
        let off = |surface: &Surface, point: Point3| -> Result<Option<(f64, bool)>> {
            Ok(analytic_of(k, surface, tolerance)?
                .map(|found| (found.implicit.distance(point), found.exact)))
        };
        let proof = || -> Result<bool> {
            let chosen = middle(chosen_uv, chosen_surface)?;
            let other = middle(other_uv, other_surface)?;
            if (chosen - other).length() <= limit {
                return Ok(false);
            }
            let (Some((chosen_gap, chosen_exact)), Some((other_gap, other_exact))) =
                (off(other_surface, chosen)?, off(chosen_surface, other)?)
            else {
                return Ok(false);
            };
            let rounding = 16.0 * EFF_ZERO * (1.0 + chosen.length());
            let parts = |allowed: f64| chosen_gap > allowed && other_gap <= allowed;
            Ok(parts(limit) || (chosen_exact && other_exact && parts(rounding)))
        };
        match proof() {
            Err(e) if !e.is_unported_or_cancelled() => Ok(false),
            answer => answer,
        }
    }
}
