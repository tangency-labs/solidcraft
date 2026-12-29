//! The topology of the blend corner's Mitre turn that ends on an end face: two rounds of
//! one convexity next to each other round a vertex of four edges, sharing the face T, their
//! other faces W and C separated by the face F between the two side edges
//! ([`crate::blend::blend_corner::end_face_mitre`]).
//!
//! Upstream: none (`SmFilletNx2Corner::MakeCornerTopology` and the fork's
//! `SmBlendCorner::MakeCornerTopology` refuse two blended edges next to each other round a
//! vertex of four edges).
//!
//! | Rust | Upstream |
//! |------|----------|
//! | `FilletCorner::make_end_face_mitre_topology` (crate) | none |
//!
//! Deviations: none (solidcore's own). The ring read here is kept on the corner
//! ([`FilletCorner::end_face_mitre`]) for the later steps, which know the corner by it,
//! never by its counts of vertices or edges. There is no recursion.

use super::{defect, missing_defect, new_corner_vertex, Nx2TopologyEnv, NO_PRIMARY_EU, OP_NX2};
use crate::blend::blend_corner::end_face_mitre::{
    classify, end_face_ring, refused, run_on_past_wall, EndFaceMitre, OP_CLASSIFY,
};
use crate::blend::fillet_corner::p3::FilletCorner;
use crate::blend::fillet_geom::p1::{
    CornerLookup, FilStatus, FilletCornerId, FilletEdgeType, FilletVertexType,
};
use crate::error::{EntityRef, Result};
use crate::intersect::point_class::PointClassType;
use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
use crate::topology::edgeuse::p1 as eu1;

impl FilletCorner {
    /// The Mitre turn that ends on the end face F between its side edges: vertices P (the
    /// rails' crossing on T, `SM_FV_RAIL_X_RAIL`, with both rounds' rails on T), A and B
    /// (where each round's rail on its other face meets its side edge,
    /// `SM_FV_RAIL_X_EDGEUSE`, with that one rail) and Q (where the crease meets F, placed
    /// by [`crate::blend::blend_corner::end_face_mitre::place_crease_end`] once both rounds
    /// are traced); edges P-Q (the mitre, `SM_FE_FILLET_X_FILLET` between the two rounds),
    /// Q-A and Q-B (each round's end rib on F, `SM_FE_FILLET_X_SIDE_FACE`, imprinted on F),
    /// in that order: the ribs are built between placed ends, so after the mitre's Q. The
    /// rounds run on past the vertex and there is no corner face: a bevel, not blending.
    ///
    /// Where the crease leaves one round before F ([`run_on_past_wall`]), the other round runs
    /// on alone: that round's rail end (A or B) is X, inside its other face, where the crease
    /// ends, and Q is on the side edge between that face and F. The edges are then P-X (the
    /// mitre) and the other round's two ribs, X-Q on the face left and Q to its own rail end
    /// on F. X is placed by
    /// [`crate::blend::blend_corner::end_face_mitre::place_run_on`], once P is.
    ///
    /// The corner is refused, before anything is made, where it is not this mitre
    /// ([`classify`]): a side edge of the other convexity, or rails that do not cross
    /// beside the vertex.
    ///
    /// # Errors
    ///
    /// [`crate::error::blend::BlendFailure::CornerUnbuildable`] with the step
    /// [`classify`] refuses the corner at; reviewed `Defect`s for a corner without its
    /// vertex or edge uses, a ring that is not one of two blended edges next to each other
    /// among four, or a round whose rails on T and on its other face are one; those of the
    /// classification, the solver and the pseudo-topology operations.
    pub(crate) fn make_end_face_mitre_topology(&mut self, env: Nx2TopologyEnv<'_>) -> Result<()> {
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
        let solver_eus = self.solver_eus.clone().ok_or_else(|| {
            nul("the corner has no blended edge uses, though the corner is made with them")
        })?;
        let all = self.all_eus.clone().ok_or_else(|| {
            nul(
                "the corner has no ring of edge uses, though the corner's create walks the \
                 ring before it classifies the corner",
            )
        })?;
        let vertex = self.vertex.ok_or_else(|| {
            nul("the corner has no vertex, though every corner is made at its vertex")
        })?;
        let ring = end_face_ring(target, &solver_eus, &all)?.ok_or_else(|| {
            defect(
                OP_NX2,
                "the corner is not one of two blended edges next to each other among four or \
                 five, though the Nx2 topology sends only such a corner here",
            )
        })?;
        let tangency_tol_deg = crate::math::rad_to_deg(self.tangency_tol_radians);
        if let Some(step) = classify(k, target, vertex, &ring, solvers, tangency_tol_deg)? {
            return Err(refused(OP_CLASSIFY, step));
        }
        let [fs0, fs1] = solvers;
        let geoms = [fs0.first_fillet_geom()?, fs1.first_fillet_geom()?];
        let on_common = [
            fs0.find_index_of_rail_on_face(target, Some(ring.common))?,
            fs1.find_index_of_rail_on_face(target, Some(ring.common))?,
        ];
        let [side0, side1] = ring.sides;
        let on_wall = [
            fs0.find_index_of_rail_x_side_edgeuse(target, side0)?,
            fs1.find_index_of_rail_x_side_edgeuse(target, side1)?,
        ];
        if on_common[0] == on_wall[0] || on_common[1] == on_wall[1] {
            return Err(defect(
                OP_NX2,
                "a round's rails on the common face and on its other face are the same rail, \
                 though the side edge leaves the vertex on the round's other face, which its \
                 other rail is on",
            ));
        }
        let run_on = run_on_past_wall(k, target, vertex, &ring, solvers, self.approx_tol_3d)?;
        self.end_face_mitre = Some(EndFaceMitre {
            ring,
            wall_rails: on_wall,
            run_on,
        });

        // both rounds run on past the vertex to their crease and to F: no corner face
        self.bevel = true;
        self.blending = false;
        self.mitre = false;

        // vertices: P, A, B, Q
        let p = new_corner_vertex(k, pseudo, corner)?;
        {
            let fv = pseudo.fillet_vertex_mut(p)?;
            fv.set_point_class(PointClassType::Face, Some(EntityRef::Face(ring.common)));
            fv.set_fillet_vertex_type(FilletVertexType::RailXRail);
        }
        self.vertices.push(p);
        let mut rail_ends = [p, p];
        for (i, ((slot, side), wall)) in rail_ends
            .iter_mut()
            .zip(ring.sides)
            .zip(ring.walls)
            .enumerate()
        {
            let fv = new_corner_vertex(k, pseudo, corner)?;
            {
                let vertex = pseudo.fillet_vertex_mut(fv)?;
                if run_on.is_some_and(|run_on| run_on.left == i) {
                    vertex.set_point_class(PointClassType::Face, Some(EntityRef::Face(wall)));
                    vertex.set_fillet_vertex_type(FilletVertexType::Precomputed);
                } else {
                    vertex.set_point_class(PointClassType::Edgeuse, Some(EntityRef::Edgeuse(side)));
                    vertex.set_fillet_vertex_type(FilletVertexType::RailXEdgeuse);
                }
            }
            self.vertices.push(fv);
            *slot = fv;
        }
        let [a, b] = rail_ends;
        let q = new_corner_vertex(k, pseudo, corner)?;
        if let Some(run_on) = run_on {
            pseudo.set_vertex_point(q, run_on.on_side_edge)?;
            let side = if run_on.left == 0 { side0 } else { side1 };
            let fv = pseudo.fillet_vertex_mut(q)?;
            fv.set_point_class(PointClassType::Edgeuse, Some(EntityRef::Edgeuse(side)));
            fv.set_original_t_param(run_on.side_parameter);
            fv.set_fillet_vertex_type(FilletVertexType::Precomputed);
            fv.set_status(FilStatus::Processed);
        } else if let Some(mid_eu) = ring.mid {
            let fv = pseudo.fillet_vertex_mut(q)?;
            fv.set_point_class(PointClassType::Edgeuse, Some(EntityRef::Edgeuse(mid_eu)));
            fv.set_fillet_vertex_type(FilletVertexType::Precomputed);
        } else {
            let fv = pseudo.fillet_vertex_mut(q)?;
            fv.set_point_class(
                PointClassType::Face,
                Some(EntityRef::Face(ring.end_faces[0])),
            );
            fv.set_fillet_vertex_type(FilletVertexType::Precomputed);
        }
        self.vertices.push(q);
        let [g0, g1] = geoms;
        for (geom, solver, rail, fv) in [
            (g0, fs0, on_common[0], p),
            (g1, fs1, on_common[1], p),
            (g0, fs0, on_wall[0], a),
            (g1, fs1, on_wall[1], b),
        ] {
            pseudo.make_rail_edgeuse_on(
                geom,
                rail,
                Some(fv),
                OrientType::Unknown,
                None,
                lookup(corner, self),
                solver,
                target,
            )?;
        }

        // edges: the mitre P-Q, then each round's end rib on its end face (Q-A on F0, Q-B on F1;
        // F0 == F1 at four edges); or the mitre to X, where the crease leaves a round, and the
        // other round's ribs X-Q and Q to its rail end
        let [end0, end1] = ring.end_faces;
        let [wall0, wall1] = ring.walls;
        let (crease_end, ribs) = match run_on {
            None => (q, [(q, a, g0, Some(end0)), (q, b, g1, Some(end1))]),
            Some(run_on) if run_on.left == 0 => {
                (a, [(a, q, g1, Some(wall0)), (q, b, g1, Some(end1))])
            }
            Some(_) => (b, [(b, q, g0, Some(wall1)), (q, a, g0, Some(end0))]),
        };
        let mitre = pseudo.make_fillet_edge(Some(p), Some(crease_end), Some(corner))?;
        let primary =
            eu1::primary_edgeuse(pseudo.brep(), mitre)?.ok_or_else(|| nul(NO_PRIMARY_EU))?;
        let mate = eu1::mate(pseudo.brep(), primary)?.ok_or_else(|| nul(NO_PRIMARY_EU))?;
        pseudo.set_edgeuse_fillet_geom(primary, Some(g0))?;
        pseudo.set_edgeuse_fillet_geom(mate, Some(g1))?;
        pseudo
            .fillet_edge_mut(mitre)?
            .set_fillet_edge_type(FilletEdgeType::FilletXFillet);
        self.edges.push(mitre);
        for (from, to, geom, face) in ribs {
            let rib = pseudo.make_fillet_edge(Some(from), Some(to), Some(corner))?;
            let primary =
                eu1::primary_edgeuse(pseudo.brep(), rib)?.ok_or_else(|| nul(NO_PRIMARY_EU))?;
            pseudo.set_edgeuse_fillet_geom(primary, Some(geom))?;
            let edge = pseudo.fillet_edge_mut(rib)?;
            edge.set_fillet_edge_type(FilletEdgeType::FilletXSideFace);
            edge.set_original_face(face);
            self.edges.push(rib);
        }
        Ok(())
    }
}
