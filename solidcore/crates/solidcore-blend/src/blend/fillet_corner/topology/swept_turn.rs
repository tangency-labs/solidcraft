//! The blend corner's Swept turn topology: two rounds of one radius that turn at a sharp
//! straight side edge end on their own sections, and a third face, the end section
//! revolved about the side edge, closes the corner.
//! At a smooth chamfer foot the two sections instead span a bilinear face.
//!
//! Upstream: none (pinned SMLib has no Swept turn). The fork's
//! `source/SMLib/src/SmBlendCorner.cpp` (tangency-labs/smlib e647dac, unchanged to
//! 5e8c9c1; smlib#79 step 4b).
//!
//! | Rust | Fork |
//! |------|------|
//! | `FilletCorner::make_swept_topology` (crate) | `SmBlendCorner::MakeSweptTopology` |
//!
//! Deviations: the side edge use (`m_pSideEU`) is kept in
//! [`FilletCorner::swept`](crate::blend::fillet_corner::p3::FilletCorner::swept). The
//! solvers of the two rounds are resolved by the caller (`GetFilletSolverOfEdgeuse`).
//! With the session's swept turns (`FilletSession::set_swept_turns`; WR-697). There is no
//! recursion.

use super::{
    defect, find_side_edgeuse, missing_defect, new_corner_vertex, radial, Nx2TopologyEnv,
    NO_PRIMARY_EU, OP_NX2,
};
use crate::blend::blend_corner::swept::SweptTurn;
use crate::blend::fillet_corner::p1::face_by_two_edgeuses;
use crate::blend::fillet_corner::p3::FilletCorner;
use crate::blend::fillet_geom::p1::{
    CornerLookup, FilletCornerId, FilletEdgeType, FilletVertexType,
};
use crate::error::{EntityRef, Result};
use crate::intersect::point_class::PointClassType;
use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
use crate::topology::edgeuse::p1 as eu1;

/// Why a missing edge use or face the swept turn's classification found is the kernel's fault.
const CLASSIFIED: &str = "the swept turn's unblended edge use, side edge use or common face is \
     not found, though the swept classification makes a swept turn only where the same \
     lookups find all three";

impl FilletCorner {
    /// At a smooth foot the two equal-setback chamfers can have disjoint
    /// intersections with each other. End each on its own section at the
    /// straight seam. Their feet on the plate and on the seam are joined
    /// by straight segments, so a bilinear patch carries all four sides.
    pub(super) fn chamfer_bridge(
        &self,
        k: &crate::kernel::Kernel,
        target: &mut crate::Brep,
        [first, second]: [&super::FilletSolver; 2],
    ) -> Result<bool> {
        use crate::blend::fillet_solver::p5::is_concave_edge;
        let (Some(d), Some(other)) = (first.station_setback(), second.station_setback()) else {
            return Ok(false);
        };
        if self.pinch
            || self.end_face_mitre.is_some()
            || d != other
            || !self
                .blend
                .is_some_and(|b| b.is_mitre_turn(self.all_eus.as_deref()))
        {
            return Ok(false);
        }
        let (Some(v), Some(all @ [_, _, _]), Some(&[a, b])) = (
            self.vertex,
            self.all_eus.as_deref(),
            self.solver_eus.as_deref(),
        ) else {
            return Ok(false);
        };
        let Some(&side) = all.iter().find(|&&eu| eu != a && eu != b) else {
            return Ok(false);
        };
        let (Some(e), Some(f), Some(seam), Some(face)) = (
            eu1::edge(target, a)?,
            eu1::edge(target, b)?,
            eu1::edge(target, side)?,
            face_by_two_edgeuses(target, Some(a), Some(b), Some(side))?,
        ) else {
            return Ok(false);
        };
        let (smooth, _) = super::test_g1_continuity(
            k,
            target,
            Some(v),
            Some(e),
            Some(f),
            crate::math::rad_to_deg(crate::geom::tol::eff_zero_ang_rad()),
        )?;
        if !smooth || !is_concave_edge(k, target, e)? || !is_concave_edge(k, target, f)? {
            return Ok(false);
        }
        let (Some(curve), Some(plate)) = (
            super::edge::curve(target, seam)?,
            target.face(face)?.surface.as_ref(),
        ) else {
            return Ok(false);
        };
        Ok(curve.is_line(k, 10, self.approx_tol_3d)?.is_some()
            && plate.is_planar(k, self.approx_tol_3d)?.is_planar)
    }

    /// The fork's `SmBlendCorner::MakeSweptTopology` (WR-697): the Swept turn's side
    /// vertex S (both rounds' rails on their other faces meet the side edge there), the
    /// plate vertices A and B (S's mates on each round's rail on the common face) and the
    /// corner edges S-A and B-S (the rounds' end sections, `SM_FE_CROSS_SECTION`) and A-B
    /// (where the corner's face meets the common face, `SM_FE_PRECOMPUTED` on it). The
    /// vertices are S, A, B in that order. A chamfer bridge uses the
    /// same two mate pairs with separate seam contacts S and T. Its
    /// loop is S-A-B-T-S, with T-S on the original side edge.
    ///
    /// # Errors
    ///
    /// Reviewed `Defect`s: `SM_ERR` for a corner that is not a Swept turn of two solver
    /// edge uses among three, or a round whose side rail is its common-face rail;
    /// `SM_ERR_NULL_POINTER` where the fork dereferences missing topology (`NER`);
    /// those of the solver and pseudo-topology operations.
    pub(crate) fn make_swept_topology(
        &mut self,
        env: Nx2TopologyEnv<'_>,
        split: bool,
    ) -> Result<()> {
        fn lookup(corner: FilletCornerId, this: &FilletCorner) -> CornerLookup<'_> {
            CornerLookup {
                this: Some((Some(corner), this)),
                ..Default::default()
            }
        }
        let Nx2TopologyEnv {
            k,
            target,
            pseudo,
            corner,
            solvers,
        } = env;
        let nul = |why: &'static str| missing_defect(OP_NX2, why);
        let all =
            self.all_eus.clone().ok_or_else(|| {
                nul("the swept turn has no ring of edge uses, though the corner's create walks the \
                 ring before it classifies the corner")
            })?;
        let (eu_a, eu_b) =
            match self.solver_eus.as_deref() {
                Some(&[a, b])
                    if all.len() == 3
                        && (split
                            || self.blend.is_some_and(
                                crate::blend::blend_corner::BlendCorner::is_swept,
                            )) =>
                {
                    (a, b)
                }
                _ => return Err(defect(
                    OP_NX2,
                    "the corner is not a swept turn of two rounds and a third edge, though the \
                     swept classification makes a swept turn only of three edges, two blended",
                )),
            };
        let mut ring = None;
        for &eu in &all {
            if eu != eu_a && eu != eu_b {
                ring = Some(eu);
            }
        }
        let ring = ring.ok_or_else(|| nul(CLASSIFIED))?;
        let side_eu = find_side_edgeuse(target, eu_a, ring)?.ok_or_else(|| nul(CLASSIFIED))?;
        self.swept = Some(SweptTurn::new(side_eu));
        let common = face_by_two_edgeuses(target, Some(eu_a), Some(eu_b), Some(side_eu))?
            .ok_or_else(|| nul(CLASSIFIED))?;

        let side_eus = [side_eu, radial(target, side_eu)?];
        let mut geoms = Vec::with_capacity(2);
        let mut side_rails = Vec::with_capacity(2);
        let mut face_rails = Vec::with_capacity(2);
        for (fs, side) in solvers.iter().zip(side_eus) {
            geoms.push(fs.first_fillet_geom()?);
            let s = fs.find_index_of_rail_x_side_edgeuse(target, side)?;
            let f = fs.find_index_of_rail_on_face(target, Some(common))?;
            if s == f {
                return Err(defect(
                    OP_NX2,
                    "a round's rails on the side and on the common face are the same rail, \
                     though the side edge leaves the vertex on the round's other face, which \
                     its other rail is on",
                ));
            }
            side_rails.push(s);
            face_rails.push(f);
        }

        // S on the side edge. A chamfer has a second contact T there.
        let s = new_corner_vertex(k, pseudo, corner)?;
        {
            let fv = pseudo.fillet_vertex_mut(s)?;
            fv.set_point_class(PointClassType::Edgeuse, Some(EntityRef::Edgeuse(side_eu)));
            fv.set_fillet_vertex_type(FilletVertexType::RailXEdgeuse);
        }
        self.vertices.push(s);
        let t = if split {
            let t = new_corner_vertex(k, pseudo, corner)?;
            let fv = pseudo.fillet_vertex_mut(t)?;
            fv.set_point_class(
                PointClassType::Edgeuse,
                Some(EntityRef::Edgeuse(radial(target, side_eu)?)),
            );
            fv.set_fillet_vertex_type(FilletVertexType::RailXEdgeuse);
            self.vertices.push(t);
            t
        } else {
            s
        };
        for (((&g, &rail), &fs), s) in geoms.iter().zip(&side_rails).zip(&solvers).zip([s, t]) {
            pseudo.make_rail_edgeuse_on(
                g,
                rail,
                Some(s),
                OrientType::Unknown,
                None,
                lookup(corner, self),
                fs,
                target,
            )?;
        }

        // A and B, on each round's rail on the common face, straight across its end
        // section from S: S's mates, which SmFilletVertex::CalcRailIntEdgeuse places with
        // S, each on its own round
        let mut plates = Vec::with_capacity(2);
        for (ii, ((&g, &rail), &fs)) in geoms.iter().zip(&face_rails).zip(&solvers).enumerate() {
            let s = if ii == 0 { s } else { t };
            let plate = new_corner_vertex(k, pseudo, corner)?;
            {
                let fv = pseudo.fillet_vertex_mut(plate)?;
                fv.set_point_class(PointClassType::Face, Some(EntityRef::Face(common)));
                fv.set_fillet_vertex_type(FilletVertexType::Mate);
                fv.set_mate(0, Some(s));
            }
            pseudo
                .fillet_vertex_mut(s)?
                .set_mate(if split { 0 } else { ii }, Some(plate));
            self.vertices.push(plate);
            plates.push(plate);
            pseudo.make_rail_edgeuse_on(
                g,
                rail,
                Some(plate),
                OrientType::Unknown,
                None,
                lookup(corner, self),
                fs,
                target,
            )?;
        }

        // each round ends on its own section; the corner's face is a patch of its own
        self.blending = true;
        self.bevel = false;

        // the corner's edges in its face's loop order: S-A, A-B, B-S
        let (&[a, b], &[geom_a, geom_b]) = (plates.as_slice(), geoms.as_slice()) else {
            return Err(nul(
                "the swept turn's plate vertices or round geometries are not two each, though \
                 the loops above make one plate and take one geometry for each of its two rounds",
            ));
        };
        for (from, to, own) in [(s, a, Some(geom_a)), (a, b, None), (b, t, Some(geom_b))] {
            let e = pseudo.make_fillet_edge(Some(from), Some(to), Some(corner))?;
            let primary =
                eu1::primary_edgeuse(pseudo.brep(), e)?.ok_or_else(|| nul(NO_PRIMARY_EU))?;
            pseudo.set_edgeuse_fillet_geom(primary, own)?;
            let edge = pseudo.fillet_edge_mut(e)?;
            if own.is_some() {
                edge.set_fillet_edge_type(FilletEdgeType::CrossSection);
            } else {
                edge.set_fillet_edge_type(FilletEdgeType::Precomputed);
                edge.set_original_face(Some(common));
            }
            self.edges.push(e);
        }
        Ok(())
    }
}
