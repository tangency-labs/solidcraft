//! A lone round ends on the body's outline, keeping the edges past a wall it is bigger than
//! (not upstream; solidcore #2541, solidcraft #30466): before its trace, a lone round's
//! solver rolls its ball on the surfaces tangent to it along the rims it touches
//! ([`crate::blend::fillet_outline::outline_supports`]).
//!
//! | Rust                                  | Upstream |
//! |---------------------------------------|----------|
//! | `FilletSession::end_round_on_outline` | none     |
//!
//! Deviations: none of upstream's; there is no recursion.

use super::{is_lone_round, FilletObject, FilletSession, SolverObject};
use crate::blend::fillet_custom_solver::OffsetSurface;
use crate::blend::fillet_outline::{outline_supports, RoundEnd};
use crate::blend::fillet_solver::p1::{
    FilletSurfaceGenerator, FilletSurfaceGeneratorType, OffsetSurfaceSlot,
};
use crate::blend::fillet_solver::p5::is_concave_edge;
use crate::error::{Result, SolidError};
use crate::kernel::Kernel;
use crate::surface::offset_surface::SS_UNKNOWN;
use crate::topology::edgeuse::p1 as eu1;

const OP: &str = "blend::fillet_executive::session::outline_rims";

impl FilletSession<'_> {
    /// With the exact round classes it builds on, a lone constant round of circular section
    /// whose ball would take material past a rim of its face rolls on the surfaces that make
    /// it end on the body's outline: each solver offset surface whose face it leaves is
    /// replaced by one of the same offset on the surface tangent to the ball along the rim
    /// ([`outline_supports`]), in the solver and in its fillet geometries. A round built
    /// together with others meets them in corners, which this construction does not make,
    /// so only a round on its own ends on the outline. One that takes material past a rim all
    /// the same is noted ([`Self::rolled_past_a_rim`]).
    ///
    /// # Errors
    /// Those of the topology queries and of [`outline_supports`].
    pub(super) fn end_round_on_outline(&mut self, k: &Kernel) -> Result<()> {
        let lone = self.executive.keep_edges
            && k.fixes.fillet_exact_round_classes
            && is_lone_round(self.executive.solvers.len());
        if !lone {
            return Ok(());
        }
        let Some(&FilletObject::Solver(id)) = self.executive.solvers.first() else {
            return Ok(());
        };
        // a constant round of circular section: its ball is one ball all along
        let object = self.objects.solver(id)?;
        let base = object.base();
        let circular = base
            .fsg
            .as_ref()
            .map(FilletSurfaceGenerator::fillet_surface_generator_type)
            == Some(FilletSurfaceGeneratorType::Circular);
        if !matches!(object, SolverObject::ConstantRadius(_)) || !circular {
            return Ok(());
        }
        let tangency = base.tangency_tolerance;
        let uses = base.edgeuses;
        let mut offsets = [0.0; 2];
        for (offset, rail) in offsets.iter_mut().zip(0..2) {
            *offset = base
                .surface(rail)?
                .ok_or_else(|| SolidError::blend_null_defect(OP, "a round's solver has an offset surface on each side: the solver is set up with one, and a support replaces one, never removes it"))?
                .surface
                .offset_distance();
        }
        let geoms = base.fillet_geoms();
        let target = &mut *self.objects.target;
        let [Some(u0), Some(u1)] = uses else {
            return Ok(());
        };
        let Some(edge) = eu1::edge(target, u0)? else {
            return Ok(());
        };
        // a convex round of a solid, which takes material (a concave one past its wall
        // stays refused)
        if !crate::topology::brep::p2::is_manifold_solid(target)?
            || is_concave_edge(k, target, edge)?
        {
            return Ok(());
        }
        let mut faces = Vec::with_capacity(2);
        for u in [u0, u1] {
            let face = eu1::faceuse(target, u)?
                .map(|fu| eu1::faceuse_face(target, fu))
                .transpose()?
                .flatten()
                .ok_or_else(|| {
                    SolidError::blend_null_defect(
                        OP,
                        "an edge use of a solid's edge lies on a face use of a face",
                    )
                })?;
            faces.push(face);
        }
        let faces = <[_; 2]>::try_from(faces).map_err(|_| {
            SolidError::blend_null_defect(
                OP,
                "a round's edge has a face on each side, one for each of its two edge uses",
            )
        })?;
        // an error here is one that a round rolling past does not meet
        self.executive.kept_an_edge = true;
        let supports = match outline_supports(k, target, edge, faces, offsets, tangency)? {
            RoundEnd::WithinRims => {
                self.executive.kept_an_edge = false;
                return Ok(());
            }
            RoundEnd::PastRim => {
                self.executive.kept_an_edge = false;
                self.executive.rolled_past_a_rim = true;
                return Ok(());
            }
            RoundEnd::OnOutline(supports) => *supports,
        };
        for (rail, support) in supports.into_iter().enumerate() {
            let Some(support) = support else {
                continue;
            };
            let solver = self.objects.solver_mut(id)?.base_mut();
            let old = solver
                .surface(rail)?
                .ok_or_else(|| SolidError::blend_null_defect(OP, "a round's solver has an offset surface on each side: the solver is set up with one, and a support replaces one, never removes it"))?;
            // the same offset of the face (its distance, extension and face identity) on the
            // support, a new object: a fresh key, so a saved offset restores the face's own
            let (distance, base_id, extends) = (
                old.surface.offset_distance(),
                old.surface.base_id,
                old.surface.surface.allow_extension(),
            );
            let original = old.clone();
            if let Some(orig_slot) = solver.outline_original_surfaces.get_mut(rail) {
                *orig_slot = Some(original);
            }
            let key = solver
                .surfaces
                .iter()
                .flatten()
                .chain(solver.detached.iter())
                .map(|s| s.key)
                .max()
                .unwrap_or(0)
                .checked_add(1)
                .ok_or_else(|| SolidError::invalid_input(OP, "offset identity exhausted"))?;
            let mut surface = OffsetSurface::new(
                k,
                distance,
                support.clone_for_evaluation()?,
                base_id,
                SS_UNKNOWN,
            )?;
            surface.surface.set_allow_extension(extends);
            solver.set_surface(rail, Some(OffsetSurfaceSlot { key, surface }))?;
            // each geometry's copy: its own offset and extension, on the support
            for &g in &geoms {
                let Some(slot) = self.objects.pseudo.geom_mut(g)?.off_surfs.get_mut(rail) else {
                    continue;
                };
                let Some(own) = slot.as_ref() else {
                    continue;
                };
                let (distance, base_id, extends) = (
                    own.surface.offset_distance(),
                    own.base_id,
                    own.surface.allow_extension(),
                );
                let mut copy = OffsetSurface::new(
                    k,
                    distance,
                    support.clone_for_evaluation()?,
                    base_id,
                    SS_UNKNOWN,
                )?;
                copy.surface.set_allow_extension(extends);
                *slot = Some(copy);
            }
        }
        Ok(())
    }
}
