//! Fillet corners, part 2: the concave edge uses of a corner, the topology adjustments
//! of the `Nx2` (concave) and convex / concave `NxN` corners, the
//! analytic and variable-radius corner surfaces and the corner's error report.
//!
//! Upstream: `source/SMLib/src/SmFilletCorner.cpp`, `source/SMLib/inc/SmFilletCorner.h`.
//!
//! | Rust                                              | Upstream                                         |
//! |---------------------------------------------------|--------------------------------------------------|
//! | [`find_concave_edgeuses`]                         | `sm_FindConcaveEdgeuses`                         |
//! | [`FilletCorner::adjust_concave_corner_topology`]  | `SmFilletNx2Corner::AdjustConcaveCornerTopology` |
//! | [`FilletCorner::adjust_topology_convex_nxn`], [`FilletCorner::adjust_topology_convex_nxn_with`] | `SmFilletConvexNxNCorner::AdjustTopology` |
//! | [`FilletCorner::make_analytic_corner_surface`], [`FilletCorner::make_analytic_corner_surface_with`] | `SmFilletCorner::MakeAnalyticCornerSurface` |
//! | [`FilletCorner::make_variable_radius_fillet`], [`FilletCorner::make_variable_radius_fillet_with`] | `SmFilletCorner::MakeVariableRadiusFillet` |
//! | [`FilletCorner::record_fillet_error`]             | `SmFilletCorner::RecordFilletError`              |
//! | [`FilletCorner::update_split_face`]               | `SmFilletCorner::UpdateSplitFace`                |
//! | [`FilletCorner::tangent_fillet_solver_nx2`]       | `SmFilletNx2Corner::GetTangentFilletSolver`      |
//!
//! The constructors of the derived classes this unit owns are CO-PORTED in
//! `blend.fillet_corner_p3` as `FilletCorner::new`.
//!
//! Deviations:
//! - **Out-param.** The concave edge uses (`rConcaveEUs`, appended to) are returned, as
//!   is the variable-radius fillet's surface (`rpSurface`); the `iDebugLevel` arguments
//!   (graphics only) are dropped.
//! - **Undefined input.** Upstream reads `(*pAllEUs)[GetSize() - 1]` unchecked, past the
//!   array when it is empty; an empty `all_eus` is [`SolidError::InvalidInput`]. Its
//!   callers pass a corner's `m_pAllEUs`, which `SmFilletCorner::Create` never leaves
//!   empty. `SmFilletConvexNxNCorner::AdjustTopology` writes past its two-element
//!   `sVec` when a corner vertex has more than two cross sections, and indexes
//!   `m_vEdges` / inserts at `9999` when no corner edge starts at the chosen vertex:
//!   both are [`SolidError::InvalidInput`].
//! - **Corner methods** are methods of `blend.fillet_corner_p3`'s [`FilletCorner`] taking
//!   its [`CornerEnv`] (that module's docs). Where upstream dereferences `NULL` or casts a
//!   classification object blindly, the port returns [`SolidError::InvalidInput`];
//!   `NER` is `SM_ERR_NULL_POINTER` and `SER` propagates. Evaluations whose status
//!   upstream ignores leave [`Point3::UNDEF`] / [`Vec3::UNDEF`] (the `SmVector3d`
//!   member initialisers); `SER(v.Unitize())` of a zero vector is the
//!   `SM_ERR_INVALID_INPUT` status, an ignored `Unitize` gives `(0, 0, 1)`. The new
//!   fillet vertices are created with their point (upstream `SetPoint`s them later; no
//!   vertex use is attached in between).
//! - **`MakeAnalyticCornerSurface`** returns `SmBoolean` but exits through `SER` / `NER`:
//!   the status it returns there is non-zero, which its caller reads as `TRUE` (an
//!   analytic surface was made, though none was added, and skips the Coons patch). The
//!   port returns `Ok(false)` for those exits, so the caller builds the Coons patch
//!   (`WR-254`);
//!   an exit that carries no upstream status propagates. Its fits that fail softly upstream
//!   (`if (SM_SUCCESS != fit(..)) return FALSE;`) are `false`; only
//!   [`SolidError::Unported`] and [`SolidError::InvalidInput`] propagate from them.
//!   The fillet solvers are the base [`FilletSolver`]s of [`CornerEnv::solvers`]; a
//!   solver's `GetSolverType` (virtual upstream) is the store's
//!   [`CornerSolverStore::solver_type`](crate::blend::fillet_corner::p3::CornerSolverStore::solver_type), the concrete solver's in a live session (a
//!   variable-radius solver's `SM_FS_VARIABLE_RADIUS` makes the corner not analytic).
//! - **`MakeVariableRadiusFillet`** builds its temporary `SmVariableRadiusFS`
//!   ([`VariableRadiusFs::from_surfaces`]) with the identity one past
//!   [`CornerEnv::solvers`]; the original surface is identified by its face, the
//!   opposite fillet's surface by its fillet geometry. Upstream deletes the solver (and
//!   with it the solver's fillet geometry, but not its fillet surface, which is
//!   returned) on return; here the solver is dropped and its geometry stays unreferenced
//!   in the pseudo B-rep's geometry table, as do the two rail edges whose curves were
//!   moved (upstream leaves those too). The `SmFilletLaw` is
//!   [`FilletLaw::bspline_elliptical`].
//! - **`RecordFilletError`** writes to the executive passed in (`GetFilletExecutive()`)
//!   with the caller's identities of the filleted vertex, surfaces and fillet vertices.
//!   Its callers in `blend.fillet_geom_p3` / `_p5` hold only a corner id, so they still
//!   return [`SolidError::Unported`].
//! - **`UpdateSplitFace`** reads `m_vVertices` / `m_vEdges` directly (the inline
//!   `GetFilletVertices` / `GetFilletEdges` of unit `blend.fillet_corner_p1` append
//!   them). Its callees always return `SM_SUCCESS` upstream (ignored); their ports'
//!   errors (lookups, and the `NULL` dereferences of `SmFilletEdge::ShouldSwapFaces` and
//!   face classification) propagate. The faces are ids (upstream compares and
//!   dereferences the pointers); a fillet edge's corner is resolved in the caller's
//!   `corners` (upstream's `GetFilletCorner()` pointer).
//! - **`GetTangentFilletSolver`** overrides take the executive's edge-use-to-solver map
//!   ([`FilletExecutiveData`]) and the B-rep being filleted (for `sm_TestG1Continuity`)
//!   explicitly; `SM_ASSERT_ERR` (a debug assertion) is not reproduced, the `NULL` it
//!   returns is `None`.
//! - **The closed Nx1 corner** (`SmFilletNx1ClosedCorner`) is not built: a closed edge
//!   meeting itself is the blend corner's Join when G1 (the fork's smlib#113 caa67d0;
//!   WR-697) and its closed Turn at an angle (#2349), neither of which is tangent to
//!   another blend.
//! - **`MakeConstantRadiusFillet`** is unit `blend.fillet_corner_p1`'s
//!   [`FilletCorner::make_constant_radius_fillet`].
//!
//! Every loop runs over a given list once; there is no recursion.

use crate::blend::edge_support::CURVE_TOL;
use crate::blend::fillet_corner::p1::{
    check_face_complimentary_corner_concavity, test_g1_continuity,
};
use crate::blend::fillet_corner::p1::{
    create_cone_over_curve, create_planar_surface, create_srf_of_revolution, fillet_radius,
};
use crate::blend::fillet_corner::p3::{
    move_vertexuse, primary_eu, set_vertex_point, CornerEnv, CornerPatchEnv, FilletCorner,
    FilletExecutiveData,
};
use crate::blend::fillet_corner::topology::{corner_input, no_original_face, set_up};
use crate::blend::fillet_custom_solver::SurfaceId;
use crate::blend::fillet_executive::p3::{ErrorInfo, FilletExecutive};
use crate::blend::fillet_geom::p1::{
    FilStatus, FilletBrep, FilletCornerId, FilletCornerType, FilletEdgeType, FilletGeomId,
    FilletGeomType, FilletSolverId, FilletVertex, FilletVertexType,
};
use crate::blend::fillet_geom::p1::{FilletErrorType, SplitHints};
use crate::blend::fillet_geom::p2::{srf_srf_intersection, SrfSrfOptions};
use crate::blend::fillet_geom::p4::set_edge_curve;
use crate::blend::fillet_geom::p5::FilletEdgeContext;
use crate::blend::fillet_section::section::{GnSectionFsg, GN_DEFAULT_THUMBWEIGHT};
use crate::blend::fillet_solver::p1::{
    FilletExecutiveRef, FilletSolver, FilletSolverType, FilletSurfaceGenerator,
    FilletSurfaceGeneratorType,
};
use crate::blend::fillet_standard_solver::p1::{FilletLaw, VariableRadiusFs};
use crate::curve::curve::p1::GlobalPointSolveOptions;
use crate::curve::curve::{Curve, CurveKind};
use crate::error::blend::{BlendFailure, CornerInput, CornerPatchMiss, FilletSetUp, SolverFailure};
use crate::error::{ignored, EntityRef, Failure, Result, SolidError, SM_ERR, SM_ERR_NULL_POINTER};
use crate::geom::global_solver::{SolutionRequested, SolverOperation};
use crate::geom::solution_array::SolutionObject;
use crate::geom::vector2d::Point2;
use crate::intersect::point_class::ClassObject;
use crate::intersect::point_class::PointClassType;
use crate::intersect::surface_intersector::p1::{SrfIndex, TsectPnt};
use crate::kernel::Kernel;
use crate::math::{rad_to_deg, Point3, Vec3, BIG_DOUBLE, EFF_ZERO, PI};
use crate::nurbs::b_spline_surface::BSplineSurface;
use crate::nurbs::knots::Side;
use crate::surface::surface::p4::NoObject;
use crate::surface::surface::p5::DropPointOptions;
use crate::surface::surface::Surface;
use crate::topology::edgeuse::p1 as eu1;
use crate::topology::face::p2 as face_p2;
use crate::topology::ObjectHandle;
use crate::topology::{edge, vertex, Brep, EdgeId, EdgeuseId, FaceId, VertexId, VertexuseId};
use std::collections::BTreeMap;

const OP_CONCAVE: &str = "blend::fillet_corner::p2::find_concave_edgeuses";
const OP_CONVEX_TOPO: &str = "blend::fillet_corner::p2::adjust_topology_convex_nxn";
const OP_ANALYTIC: &str = "blend::fillet_corner::p2::make_analytic_corner_surface";
const OP_VAR_RAD: &str = "blend::fillet_corner::p2::make_variable_radius_fillet";

/// `SM_BIG_DOUBLE`.
const SM_BIG_DOUBLE: f64 = BIG_DOUBLE;
const OP_CONCAVE_TOPO: &str = "blend::fillet_corner::p2::adjust_concave_corner_topology";
const OP_TANGENT_SOLVER: &str = "blend::fillet_corner::p2::tangent_fillet_solver";

/// `sm_FindConcaveEdgeuses`: the first pair of consecutive edge uses of `all_eus`
/// (cyclically, starting with the last and the first) that bound a concave face corner
/// at `vertex` (`sm_CheckFaceComplimentaryCornerConcavity` without a reference edge use),
/// as `[previous, current]`; empty when no pair does.
///
/// # Errors
///
/// [`SolidError::InvalidInput`] for an empty `all_eus` (upstream indexes past the
/// array); those of [`check_face_complimentary_corner_concavity`].
pub fn find_concave_edgeuses(
    k: &Kernel,
    b: &mut Brep,
    vertex: VertexId,
    all_eus: &[EdgeuseId],
) -> Result<Vec<EdgeuseId>> {
    let Some(&last) = all_eus.last() else {
        return Err(SolidError::invalid_input(
            OP_CONCAVE,
            "no edge uses (upstream indexes past the array)",
        ));
    };
    let mut concave = Vec::new();
    let mut prev = last;
    for &curr in all_eus {
        if check_face_complimentary_corner_concavity(k, b, vertex, prev, curr, None)? {
            concave.push(prev);
            concave.push(curr);
            return Ok(concave);
        }
        prev = curr;
    }
    Ok(concave)
}

impl FilletCorner {
    /// `SmFilletNx2Corner::GetTangentFilletSolver(pFS)`: when the corner's two filleted
    /// edges meet with G1 continuity at the corner vertex, the solver of the other one
    /// than `fs`; `None` otherwise (`SM_ASSERT_ERR` when the corner does not have
    /// exactly two filleted edge uses or `fs` is neither solver).
    ///
    /// # Errors
    ///
    /// [`SolidError::InvalidInput`] for an unset `m_pSolverEUs` (upstream dereferences
    /// it); those of [`test_g1_continuity`].
    pub fn tangent_fillet_solver_nx2(
        &self,
        k: &Kernel,
        b: &Brep,
        exec: &FilletExecutiveData,
        fs: FilletSolverId,
    ) -> Result<Option<FilletSolverId>> {
        self.tangent_fillet_solver_nx2_with_lookup(k, b, fs, |eu| exec.fillet_solver_of_edgeuse(eu))
    }

    /// Borrowed-lookup form of [`FilletCorner::tangent_fillet_solver_nx2`] for live
    /// executive adapters whose solver identities are generic handles.
    ///
    /// # Errors
    ///
    /// [`SolidError::InvalidInput`] for an unset `m_pSolverEUs`; those of
    /// [`test_g1_continuity`].
    pub fn tangent_fillet_solver_nx2_with_lookup<S: Copy + Eq>(
        &self,
        k: &Kernel,
        b: &Brep,
        fs: S,
        mut solver_of: impl FnMut(EdgeuseId) -> Option<S>,
    ) -> Result<Option<S>> {
        let solver_eus = self
            .solver_eus
            .as_deref()
            .ok_or_else(|| SolidError::invalid_input(OP_TANGENT_SOLVER, "m_pSolverEUs is NULL"))?;
        let [eu0, eu1_] = solver_eus else {
            return Ok(None); // SM_ASSERT_ERR
        };

        // We have to test its continuity.
        let edge0 = eu1::edge(b, *eu0)?;
        let edge1 = eu1::edge(b, *eu1_)?;

        let tangency_tol_deg = rad_to_deg(self.tangency_tol_radians);
        if !test_g1_continuity(k, b, self.vertex, edge0, edge1, tangency_tol_deg)?.0 {
            return Ok(None); // not an error.
        }

        let fs0 = solver_of(*eu0);
        let fs1 = solver_of(*eu1_);

        if fs0 == Some(fs) {
            return Ok(fs1);
        }
        if fs1 == Some(fs) {
            return Ok(fs0);
        }

        Ok(None) // SM_ASSERT_ERR
    }

    /// `SmFilletCorner::UpdateSplitFace`: the target face `orig_face` was split, making
    /// `split_face`; every fillet vertex of the corner (then every fillet edge) moves to
    /// the face it now lies in. `corners` resolves the fillet corner of a fillet edge
    /// (upstream's `SmFilletEdge::GetFilletCorner()` pointer), as
    /// [`FilletBrep::should_swap_faces`] does.
    ///
    /// # Errors
    ///
    /// Those of [`FilletBrep::update_split_face`] and
    /// [`FilletBrep::update_edge_split_face`].
    pub fn update_split_face(
        &self,
        env: &mut CornerEnv<'_>,
        orig_face: FaceId,
        split_face: FaceId,
        corners: &[FilletCorner],
    ) -> Result<()> {
        self.update_split_face_with_breps(
            env.k, env.pseudo, env.target, orig_face, split_face, corners,
        )
    }

    /// Shared split-face update with the actual topology borrows, without a solver table.
    /// # Errors
    /// Those of the existing vertex and edge split-face updates.
    pub fn update_split_face_with_breps(
        &self,
        k: &Kernel,
        pseudo: &mut FilletBrep,
        target: &mut Brep,
        orig_face: FaceId,
        split_face: FaceId,
        corners: &[FilletCorner],
    ) -> Result<()> {
        self.update_split_face_with_breps_apart_from(
            k,
            pseudo,
            target,
            orig_face,
            split_face,
            corners,
            SplitHints::default(),
        )
    }

    /// [`Self::update_split_face_with_breps`] with a proved box holding the split-off
    /// face: a vertex or edge apart from it stays on its face without classifying a
    /// point. A saving only; not upstream (#2811).
    pub(crate) fn update_split_face_with_breps_apart_from(
        &self,
        k: &Kernel,
        pseudo: &mut FilletBrep,
        target: &mut Brep,
        orig_face: FaceId,
        split_face: FaceId,
        corners: &[FilletCorner],
        split: SplitHints<'_>,
    ) -> Result<()> {
        for &v in &self.vertices {
            pseudo.update_split_face_apart_from(k, v, target, orig_face, split_face, split)?;
        }
        // (the rib's pieces past the end face's corner lie on the side face too)
        for &e in self.edges.iter().chain(&self.foot_ribs) {
            pseudo.update_edge_split_face_apart_from(
                k,
                e,
                Some(orig_face),
                Some(split_face),
                target,
                corners,
                split,
            )?;
        }
        Ok(())
    }

    /// `SmFilletNx2Corner::AdjustConcaveCornerTopology`: for a mixed-convexity corner
    /// whose two fillets do not meet on the side edge (their rails hit it more than
    /// `m_dThisApproxTol3d` apart), splits the `SM_FV_RAIL_X_EDGEUSE` vertex: two new
    /// such vertices where the rails hit the side edge, the old one becomes
    /// `SM_FV_FILLET_X_FILLET`, and three new fillet edges fill the gap on the extended
    /// side face.
    ///
    /// # Errors
    ///
    /// Everything it reads and every step that can fail (the side face's extension, the
    /// fillet geometry of each cross section at the vertex) comes before the first change,
    /// so a refusal leaves the pseudo-B-rep and the corner as they came in. Not upstream,
    /// which makes the new vertices and edges first and stops at a `NULL` dereference with
    /// the corner half made.
    ///
    /// # Errors
    ///
    /// Invalid input ([`BlendFailure::CornerInputInvalid`] with
    /// [`CornerInput::NoRailXEdgeUseVertex`] at the corner's vertex, `SM_ERR_NULL_POINTER`)
    /// when no `SM_FV_RAIL_X_EDGEUSE` vertex has two fillet geometries; [`SolidError::InvalidInput`] where upstream dereferences `NULL` or casts
    /// a classification object that is not an edge use, and for a cross section at the
    /// vertex with no fillet geometry on either of its edge uses; those of the side
    /// surface's extension; [`SolidError::Unported`] (module docs).
    pub fn adjust_concave_corner_topology(&mut self, env: &mut CornerEnv<'_>) -> Result<()> {
        self.adjust_concave_corner_topology_with(
            env.k,
            env.target,
            env.pseudo,
            env.corner,
            &mut env.exec.extended_surfaces_map,
        )
    }

    /// [`FilletCorner::adjust_concave_corner_topology`] against explicit objects: the
    /// executive's kernel, target and pseudo-B-rep, this corner's identity and the
    /// executive's extended-surface map (the legacy [`CornerEnv`] or a live session).
    ///
    /// # Errors
    ///
    /// As [`FilletCorner::adjust_concave_corner_topology`].
    #[allow(clippy::too_many_lines)] // one upstream routine
    pub fn adjust_concave_corner_topology_with(
        &mut self,
        k: &Kernel,
        target: &Brep,
        pseudo: &mut FilletBrep,
        corner: Option<FilletCornerId>,
        extended_surfaces: &mut BTreeMap<FaceId, Surface>,
    ) -> Result<()> {
        // Find the fillet vertex to be adjusted, pAdjustVert.
        // It's the only SM_FV_RAIL_X_EDGEUSE.
        let mut found = None;
        for &v in &self.vertices {
            if pseudo.fillet_vertex(v)?.fillet_vertex_type() != FilletVertexType::RailXEdgeuse {
                continue;
            }
            if let [g1, g2] = pseudo.vertex_fillet_geoms(v)?[..] {
                found = Some((v, g1, g2));
                break;
            }
        }
        let (adjust_vert, fillet_geom1, fillet_geom2) = found.ok_or_else(|| {
            corner_input(
                OP_CONCAVE_TOPO,
                CornerInput::NoRailXEdgeUseVertex,
                self.vertex.map(EntityRef::Vertex),
                SM_ERR_NULL_POINTER,
            )
        })?;

        let Some(EntityRef::Edgeuse(side_eu1)) =
            pseudo.fillet_vertex(adjust_vert)?.point_class_object()
        else {
            return Err(null_deref("classification object is not an edge use"));
        };
        let vu1 = pseudo
            .vu_at_rail_end(adjust_vert, Some(fillet_geom1), None, None)?
            .ok_or_else(|| null_deref("no rail vertex use"))?;
        let vu2 = pseudo
            .vu_at_rail_end(adjust_vert, Some(fillet_geom2), Some(vu1), None)?
            .ok_or_else(|| null_deref("no rail vertex use"))?;
        let edge_param1 = pseudo.fillet_vertexuse(vu1)?.tsect_pnt().curve_parameter;
        let edge_param2 = pseudo.fillet_vertexuse(vu2)?.tsect_pnt().curve_parameter;
        let side_edge =
            eu1::edge(target, side_eu1)?.ok_or_else(|| null_deref("side edge use without edge"))?;
        let (side_eu_for_1, step1) = pseudo
            .fillet_vertexuse(vu1)?
            .side_edgeuse()
            .unwrap_or((side_eu1, 0));
        let (side_eu_for_2, step2) = match pseudo.fillet_vertexuse(vu2)?.side_edgeuse() {
            Some(pair) => pair,
            None => (side_eu1, 0),
        };
        let side_edge1 = eu1::edge(target, side_eu_for_1)?
            .ok_or_else(|| null_deref("side edge use without edge"))?;
        let side_edge2 = eu1::edge(target, side_eu_for_2)?
            .ok_or_else(|| null_deref("side edge use without edge"))?;
        let side_edge_curve1 = target
            .edge(side_edge1)?
            .curve
            .as_ref()
            .ok_or_else(|| null_deref("side edge without curve"))?;
        let side_edge_curve2 = target
            .edge(side_edge2)?
            .curve
            .as_ref()
            .ok_or_else(|| null_deref("side edge without curve"))?;
        // fork 66b02de passes these on (SER)
        let pnt1 = side_edge_curve1.evaluate_point(k, edge_param1)?;
        let pnt2 = side_edge_curve2.evaluate_point(k, edge_param2)?;

        // See if we have coincident geometry, i.e. two rails intersect at this vertex.
        let gap_dist = pnt1.distance(pnt2);
        if gap_dist < self.approx_tol_3d {
            // No adjustments are needed
            return Ok(());
        }

        // See which of the two rail-side edge intersections is closer to the filleted
        // vertex, to decide Large/Small (read before the new vertices are made: nothing
        // here depends on them).
        let vert_pnt = target
            .vertex(
                self.vertex
                    .ok_or_else(|| null_deref("m_cpVertex is NULL"))?,
            )?
            .point;
        let near1 = if step1 == step2 {
            pnt1.distance(vert_pnt) < pnt2.distance(vert_pnt)
        } else {
            step1 < step2
        };
        let (pnt_l, t_l, eu_l, pnt_s, t_s, eu_s) = if near1 {
            (
                pnt2,
                edge_param2,
                (side_edge2 != side_edge).then_some(side_eu_for_2),
                pnt1,
                edge_param1,
                (side_edge1 != side_edge).then_some(side_eu_for_1),
            )
        } else {
            (
                pnt1,
                edge_param1,
                (side_edge1 != side_edge).then_some(side_eu_for_1),
                pnt2,
                edge_param2,
                (side_edge2 != side_edge).then_some(side_eu_for_2),
            )
        };
        let (large_fg, small_fg, vu_on_large_fg, vu_on_small_fg) = if near1 {
            (fillet_geom2, fillet_geom1, vu2, vu1)
        } else {
            (fillet_geom1, fillet_geom2, vu1, vu2)
        };
        let side_face = if near1 {
            eu1::face(target, side_eu_for_1)?
        } else {
            let eu2_on_face = if pseudo.fillet_vertexuse(vu2)?.side_edgeuse().is_some() {
                side_eu_for_2
            } else {
                eu1::radial(target, side_eu1)?
                    .ok_or_else(|| null_deref("side edge use without radial partner"))?
            };
            eu1::face(target, eu2_on_face)?
        };

        // Need to extend the side surface (made here, before anything changes, so that its
        // failure leaves the corner as it came in)
        let side_face_id = side_face.ok_or_else(|| null_deref("no side face"))?;
        let side_surface = target
            .face(side_face_id)?
            .surface
            .as_ref()
            .ok_or_else(|| null_deref("side face without surface"))?;
        // Take the side surface as its analytic kind first so planar B-spline nets widen
        // as planes by any distance. When that produces (or starts from) an open surface
        // of revolution whose generator is not a circle arc, `extended_sides` leaves the
        // sides around the axis untouched (`SideExtension::AroundAxis`), so widen its
        // angular sweep around the axis before extending along the generator.
        let new_analytic_surface =
            extend_concave_side_surface(k, side_surface, [pnt_l, pnt_s], 10.0 * gap_dist)?;

        // pAdjustVert comes in with two mates, in the common face: the other ends of its
        // SM_FE_CROSS_SECTION FilletEdges. Each cross section's fillet geometry (its edge
        // use's, else its mate's) is read now; one with none on either side is refused
        // here (upstream stops on it after the new vertices and edges are made).
        let mut cross_sections = Vec::new();
        for vu in pseudo.brep().vertex(adjust_vert)?.vertexuses.clone() {
            if vu == vu_on_large_fg || vu == vu_on_small_fg {
                continue; // moved to the new vertices below
            }
            let eu = eu1::vertexuse_edgeuse(pseudo.brep(), vu)?
                .ok_or_else(|| null_deref("vertex use without edge use"))?;
            let fillet_e = pseudo
                .brep()
                .edgeuse(eu)?
                .edge
                .ok_or_else(|| null_deref("edge use without edge"))?;
            if pseudo.fillet_edge(fillet_e)?.fillet_edge_type() != FilletEdgeType::CrossSection {
                continue;
            }
            let other_vert = edge::other_vertex(pseudo.brep(), fillet_e, Some(adjust_vert))?;
            let fg = if let Some(fg) = pseudo.fillet_edgeuse(eu)?.fillet_geom() {
                fg
            } else {
                let mate = eu1::mate(pseudo.brep(), eu)?
                    .ok_or_else(|| null_deref("edge use without mate"))?;
                pseudo.fillet_edgeuse(mate)?.fillet_geom().ok_or_else(|| {
                    null_deref("a cross section at the corner has no fillet geometry")
                })?
            };
            cross_sections.push((other_vert, fg));
        }

        // Create two new FilletVertices where each rail hits the side edge.
        let new_vert_l = new_rail_x_edgeuse_vertex_in(k, pseudo, corner, pnt_l, t_l)?; // "Large"
        let new_vert_s = new_rail_x_edgeuse_vertex_in(k, pseudo, corner, pnt_s, t_s)?; // "Small"
        if let Some(eu) = eu_l {
            pseudo
                .fillet_vertex_mut(new_vert_l)?
                .set_point_class(PointClassType::Edgeuse, Some(EntityRef::Edgeuse(eu)));
        }
        if let Some(eu) = eu_s {
            pseudo
                .fillet_vertex_mut(new_vert_s)?
                .set_point_class(PointClassType::Edgeuse, Some(EntityRef::Edgeuse(eu)));
        }
        self.vertices.push(new_vert_l);
        self.vertices.push(new_vert_s);

        let fv = pseudo.fillet_vertex_mut(adjust_vert)?;
        fv.set_fillet_vertex_type(FilletVertexType::FilletXFillet);
        fv.set_status(FilStatus::Unprocessed);

        move_vertexuse(pseudo, vu_on_large_fg, adjust_vert, new_vert_l)?;
        move_vertexuse(pseudo, vu_on_small_fg, adjust_vert, new_vert_s)?;

        let new_edge = pseudo.make_fillet_edge(Some(adjust_vert), Some(new_vert_l), corner)?;
        let fe = pseudo.fillet_edge_mut(new_edge)?;
        fe.set_fillet_edge_type(FilletEdgeType::FilletXSideFace);
        fe.set_original_face(side_face);
        let prim_eu = primary_eu(pseudo, new_edge, OP_CONCAVE_TOPO)?;
        pseudo.set_edgeuse_fillet_geom(prim_eu, Some(large_fg))?;

        Self::add_extended_original_surface_with_map(
            extended_surfaces,
            side_face_id,
            new_analytic_surface,
        );

        let new_edge1 = pseudo.make_fillet_edge(Some(new_vert_l), Some(new_vert_s), corner)?;
        let fe1 = pseudo.fillet_edge_mut(new_edge1)?;
        fe1.set_fillet_edge_type(FilletEdgeType::OnEdge);
        fe1.set_original_edge(Some(side_edge));
        fe1.set_original_face(side_face);

        let new_edge2 = pseudo.make_fillet_edge(Some(new_vert_s), Some(adjust_vert), corner)?;
        let fe2 = pseudo.fillet_edge_mut(new_edge2)?;
        fe2.set_fillet_edge_type(FilletEdgeType::RailExtension);
        fe2.set_original_face(side_face);
        let prim_eu2 = primary_eu(pseudo, new_edge2, OP_CONCAVE_TOPO)?;
        pseudo.set_edgeuse_fillet_geom(prim_eu2, Some(small_fg))?;

        self.edges.push(new_edge);
        self.edges.push(new_edge1);
        self.edges.push(new_edge2);

        // reset the cross sections' other ends as mates of the two new FilletVertices
        for (other_vert, fg) in cross_sections {
            // pOtherVert->GetMate(0) is read only when the geometry matches
            let has_mate = |pseudo: &FilletBrep| -> Result<bool> {
                let other =
                    other_vert.ok_or_else(|| null_deref("cross section without other vertex"))?;
                Ok(pseudo.fillet_vertex(other)?.mate(0).is_some())
            };
            let new_v = if fg == small_fg && has_mate(pseudo)? {
                Some(new_vert_s)
            } else if fg == large_fg && has_mate(pseudo)? {
                Some(new_vert_l)
            } else {
                None
            };
            if let (Some(new_v), Some(other)) = (new_v, other_vert) {
                pseudo.fillet_vertex_mut(new_v)?.set_mate(0, Some(other));
                pseudo.fillet_vertex_mut(other)?.set_mate(0, Some(new_v));
            }
        }
        let fv = pseudo.fillet_vertex_mut(adjust_vert)?;
        fv.set_mate(0, None);
        fv.set_mate(1, None);

        // Allow fillets to be extended at the corner
        self.blending = false;

        self.topology_adjusted = true;

        Ok(())
    }

    /// Not upstream (tangency-labs/solidcraft#39736): the side face of a mitre's gap
    /// ([`FilletCorner::bevel_gap_patch`]) continued straight along its end tangents
    /// ([`Continuity::Ruled`](crate::surface::extend::Continuity::Ruled)), and that face, for
    /// the side cut `cut`, where the gap lies on it and not on the surface `context` holds.
    ///
    /// The rounds are traced on offsets of the faces, and an offset surface carries a
    /// free-form base on straight ([`crate::surface::offset_surface`]). The mitre's end, where
    /// the smaller round's rail meets the larger round past the side edge, lies on that
    /// continuation. [`FilletCorner::adjust_concave_corner_topology`] mirrors the face instead
    /// (`Continuity::Tangent`), which leaves the straight one with the square of the distance:
    /// at the foot of a curved, leaning blade the end stood 1.6e-4 off it at a radius of 0.3,
    /// and the cut had no curve through its ends.
    ///
    /// The rule is where the mitre's end lies: the straight surface is taken when the end is
    /// farther than the corner's tolerance from the held one and within it of the straight one.
    /// `None`, and the held surface stays, otherwise, for any other edge or corner, for an end
    /// not placed yet, for a face that both continue alike (a cylinder, cone, sphere, torus or
    /// revolved circle, as itself), and for one that cannot be continued straight.
    ///
    /// Rounds only: chamfers that meet on one face can get one offset for the whole edge, so one
    /// let through here could come out the wrong size (tangency-labs/solidcraft#41144). Chamfers
    /// that need this surface stay refused; those that build without it are not touched.
    ///
    /// # Errors
    /// Those of the topology reads, of the drops and of the extension.
    pub(crate) fn straight_gap_side(
        &self,
        k: &Kernel,
        target: &Brep,
        pseudo: &FilletBrep,
        cut: EdgeId,
        context: &impl FilletEdgeContext,
    ) -> Result<Option<(FaceId, Surface)>> {
        if !self.bevel_gap_patch
            || pseudo.fillet_edge(cut)?.fillet_edge_type() != FilletEdgeType::FilletXSideFace
            || !cuts_a_round(pseudo, cut, context)?
        {
            return Ok(None);
        }
        let Some(face) = pseudo.fillet_edge(cut)?.original_face() else {
            return Ok(None);
        };
        let (Some(mirrored), Some(own)) = (
            context.extended_surface(self, face)?,
            target.face(face)?.surface.as_ref(),
        ) else {
            return Ok(None);
        };
        // the mitre's end, and the gap along the side edge between the two rails
        let mut mitre_end = None;
        for v in edge_ends(pseudo, cut)?.into_iter().flatten() {
            let record = pseudo.fillet_vertex(v)?;
            if record.fillet_vertex_type() == FilletVertexType::FilletXFillet
                && record.is_processed()
            {
                mitre_end = Some(pseudo.vertex_point(v)?);
            }
        }
        let mut gap = None;
        for &e in &self.edges {
            if pseudo.fillet_edge(e)?.fillet_edge_type() == FilletEdgeType::OnEdge {
                if let [Some(a), Some(b)] = edge_ends(pseudo, e)? {
                    gap = Some(pseudo.vertex_point(a)?.distance(pseudo.vertex_point(b)?));
                }
            }
        }
        let (Some(end), Some(gap)) = (mitre_end, gap) else {
            return Ok(None);
        };
        let holds_end = |surface: &Surface| -> Result<bool> {
            let domain = surface.natural_uv_domain_with_nurb(k)?;
            let foot =
                surface.drop_point::<NoObject>(k, end, &domain, &DropPointOptions::default())?;
            Ok(foot.success
                && surface.evaluate_point(k, foot.result_uv)?.distance(end) <= self.approx_tol_3d)
        };
        let own = own.copy_and_add_analytics(k)?;
        if crate::surface::offset_surface::closed_turn(k, &own)?.is_some() || holds_end(mirrored)? {
            return Ok(None);
        }
        let straight = match own.extended_sides(
            k,
            &crate::surface::side::BoxSide::ALL,
            crate::surface::extend::Continuity::Ruled,
            GAP_SIDE_REACH * gap,
        ) {
            Err(SolidError::ExtendRefused { .. }) => return Ok(None),
            extended => extended?.surface,
        };
        Ok(holds_end(&straight)?.then_some((face, straight)))
    }
}

/// How far [`FilletCorner::straight_gap_side`] extends the side face past its sides, in lengths
/// of the gap between the two rails on the side edge: as far as
/// [`FilletCorner::adjust_concave_corner_topology`] does.
const GAP_SIDE_REACH: f64 = 10.0;

/// Whether every blend that fillet edge `e` bounds is a round: not a chamfer, nor any other
/// blend sized by a chamfer's setbacks.
fn cuts_a_round(pseudo: &FilletBrep, e: EdgeId, context: &impl FilletEdgeContext) -> Result<bool> {
    let mut round = false;
    for eu in edge::edgeuses(pseudo.brep(), e, None, None)? {
        let Some(geom) = pseudo.fillet_edgeuse(eu)?.fillet_geom() else {
            continue;
        };
        let Some(solver) = pseudo.geom(geom)?.fillet_solver() else {
            continue;
        };
        let solver = context.solver(solver)?;
        let linear = solver.fillet_surface_generator().is_none_or(|g| {
            g.fillet_surface_generator_type() == FilletSurfaceGeneratorType::Linear
        });
        if linear || solver.chamfer.is_some() {
            return Ok(false);
        }
        round = true;
    }
    Ok(round)
}

/// The start and end vertices of fillet edge `e`.
fn edge_ends(pseudo: &FilletBrep, e: EdgeId) -> Result<[Option<VertexId>; 2]> {
    let (start, end) = edge::start_end_vertices(pseudo.brep(), e)?;
    Ok([start, end])
}

/// Extends a concave corner's side surface past every side of its natural domain by
/// `distance`.
///
/// The surface is converted to its analytic kind first so planar B-spline nets widen as
/// planes by any distance. When that produces (or starts from) an open surface of
/// revolution whose generator is not a circle arc, [`Surface::extended_sides`] leaves the
/// sides around the axis unextended (`SideExtension::AroundAxis`). In that case, widen
/// the revolution's angular sweep around its axis by the angle corresponding to
/// `distance` at `corner_points` (capped at a quarter of the open turn on each side so the
/// widened sweep stays strictly below a full turn) before extending along the generator.
fn extend_concave_side_surface(
    k: &Kernel,
    side_surface: &Surface,
    corner_points: [Point3; 2],
    distance: f64,
) -> Result<Surface> {
    let analytic = side_surface.copy_and_add_analytics(k)?;
    let extended = analytic.extended_sides(
        k,
        &crate::surface::side::BoxSide::ALL,
        crate::surface::extend::Continuity::Tangent,
        distance,
    )?;
    if !extended
        .sides
        .contains(&crate::surface::extend::SideExtension::AroundAxis)
    {
        return Ok(extended.surface);
    }
    let Some(widened) = widen_revolution_sweep_around_axis(k, &analytic, corner_points, distance)?
    else {
        return Ok(extended.surface);
    };
    widened
        .extended_sides(
            k,
            &crate::surface::side::BoxSide::ALL,
            crate::surface::extend::Continuity::Tangent,
            distance,
        )?
        .surface
        .copy_and_add_analytics(k)
}

/// Widens an open [`crate::surface::surf_of_revolution::SurfOfRevolution`] (or offset
/// stack wrapping one) around its revolution axis on both sweep ends by the angle
/// corresponding to arc length `distance` at `corner_points`, capped at a quarter of the
/// remaining open turn on each side. Returns `Ok(None)` when the surface is not an open
/// surface of revolution or no positive widening applies.
fn widen_revolution_sweep_around_axis(
    k: &Kernel,
    surface: &Surface,
    corner_points: [Point3; 2],
    distance: f64,
) -> Result<Option<Surface>> {
    if !(distance.is_finite() && distance > 0.0) {
        return Ok(None);
    }
    let mut offsets = Vec::new();
    let mut carrier = surface;
    while let crate::surface::surface::SurfaceKind::OffsetSurface(o) = carrier.kind() {
        offsets.push(o.offset_distance());
        carrier = o.base_surface();
    }
    let crate::surface::surface::SurfaceKind::SurfOfRevolution(rev) = carrier.kind() else {
        return Ok(None);
    };
    let dom = rev.step_uv_domain();
    let u_min = dom.min().x;
    let u_max = dom.max().x;
    let open_deg = 360.0 - (u_max - u_min);
    if !(open_deg.is_finite() && open_deg > 0.0) {
        return Ok(None);
    }
    let pos = rev.position();
    let origin = pos.origin();
    let axis = pos.z_axis().unitize_or_z();
    let mut min_radius: Option<f64> = None;
    for p in corner_points {
        let v = p - origin;
        let rad = (v - axis * v.dot(axis)).length();
        if rad.is_finite() && rad > EFF_ZERO {
            min_radius = Some(match min_radius {
                Some(cur) => cur.min(rad),
                None => rad,
            });
        }
    }
    let Some(radius) = min_radius else {
        return Ok(None);
    };
    let delta_deg = rad_to_deg(distance / radius).min(0.25 * open_deg);
    if !(delta_deg.is_finite() && delta_deg > EFF_ZERO) {
        return Ok(None);
    }
    let mut widened = rev.clone_exact();
    let new_dom = crate::geom::extent2d::Extent2d::from_bounds(
        u_min - delta_deg,
        dom.min().y,
        u_max + delta_deg,
        dom.max().y,
    );
    widened.adjust_step_uv_domain(k, &new_dom)?;
    let mut out = Surface::from(widened);
    for &d in offsets.iter().rev() {
        out = Surface::from(crate::surface::offset_surface::OffsetSurface::new(
            k,
            d,
            out,
            true,
            crate::surface::offset_surface::SS_UNKNOWN,
        )?);
    }
    Ok(Some(out))
}

impl FilletCorner {
    /// `SmFilletConvexNxNCorner::AdjustTopology` (also `SmFilletConcaveNxNCorner`'s): a
    /// three-sided corner patch that is too tight is stretched into a four-sided one.
    /// The `SM_FV_RAIL_X_RAIL` vertex whose two cross-section iso edges (estimated on
    /// its original face) are farthest apart, without crossing and of comparable length,
    /// is replaced by a rail-rail-interpolating edge between itself and a new
    /// `SM_FV_MATE` vertex, when that distance is at least a fifth of the shortest
    /// corner edge.
    ///
    /// # Errors
    ///
    /// Invalid input, each at the entity it is about: [`BlendFailure::CornerInputInvalid`]
    /// with [`CornerInput::VertexNotRailXRail`] (`SM_ERR`) for a corner vertex that is not
    /// `SM_FV_RAIL_X_RAIL` or [`CornerInput::EdgeUseWithoutFilletGeometry`]
    /// (`SM_ERR_NULL_POINTER`) for a corner edge without fillet geometry;
    /// [`BlendFailure::FaceHasNoSurface`] (`SM_ERR_NULL_POINTER`) for a face without
    /// surface;
    /// [`BlendFailure::FilletSetUpInvalid`] (`SM_ERR_NULL_POINTER`) with
    /// [`FilletSetUp::PointClassFace`], [`FilletSetUp::CrossSectionGeom`] or
    /// [`FilletSetUp::RailEndVertexUse`] for a vertex without original face, a cross section
    /// without fillet geometry or a new vertex without rail vertex use;
    /// [`BlendFailure::EdgeWithoutCurve`] (`SM_ERR_NULL_POINTER`) for a filleted edge of the
    /// target body without curve; those of the evaluations;
    /// [`SolidError::InvalidInput`] where upstream dereferences `NULL` or indexes past
    /// an array (module docs).
    pub fn adjust_topology_convex_nxn(&mut self, env: &mut CornerEnv<'_>) -> Result<()> {
        let solvers = &*env.solvers;
        self.adjust_topology_convex_nxn_with(
            env.k,
            env.target,
            env.pseudo,
            env.corner,
            &|id: FilletSolverId| {
                usize::try_from(id.0)
                    .ok()
                    .and_then(|i| solvers.get(i))
                    .ok_or_else(|| {
                        invalid(OP_CONVEX_TOPO, "fillet solver id not in the solver table")
                    })
            },
        )
    }

    /// [`FilletCorner::adjust_topology_convex_nxn`] against explicit objects: the
    /// executive's kernel, target and pseudo-B-rep, this corner's identity and its
    /// solver store (the legacy [`CornerEnv`] or a live executive session).
    ///
    /// # Errors
    /// As [`FilletCorner::adjust_topology_convex_nxn`], plus the store's unresolved
    /// solver identities.
    #[allow(clippy::too_many_lines)]
    pub fn adjust_topology_convex_nxn_with<'s>(
        &mut self,
        k: &Kernel,
        target: &Brep,
        pseudo: &mut FilletBrep,
        corner: Option<FilletCornerId>,
        solver: &dyn Fn(FilletSolverId) -> Result<&'s FilletSolver>,
    ) -> Result<()> {
        const OP: &str = OP_CONVEX_TOPO;
        // Only non-chamfer & three-sided corners can be adjusted for now
        let total = self.vertices.len();
        if total > 3
        /* || m_bChamfer */
        {
            return Ok(());
        }

        let mut found_vert_index = None;
        let mut min_dist = SM_BIG_DOUBLE;
        let mut max_dist = 0.0;

        // Look for a vertex of the corner patch that can be 'stretched',
        // i.e. replacing the vertex by a rail-rail-interpolating edge
        for ii in 0..total {
            let curr_vert = vertex_at(&self.vertices, ii, OP)?;
            if pseudo.fillet_vertex(curr_vert)?.fillet_vertex_type() != FilletVertexType::RailXRail
            {
                // Unknown case
                return Err(corner_input(
                    OP,
                    CornerInput::VertexNotRailXRail,
                    Some(EntityRef::Vertex(curr_vert)),
                    SM_ERR,
                ));
            }
            let next_vert = vertex_at(&self.vertices, (ii + 1) % total, OP)?;

            let vert_pnt = pseudo.vertex_point(curr_vert)?;
            let dist_to_next_vert = vert_pnt.distance(pseudo.vertex_point(next_vert)?);
            if min_dist > dist_to_next_vert {
                min_dist = dist_to_next_vert;
            }

            // Get the original face which pCurrVert is on
            let orig_face = point_class_face(pseudo, curr_vert).ok_or_else(|| {
                set_up(
                    OP,
                    FilletSetUp::PointClassFace,
                    Some(EntityRef::Vertex(curr_vert)),
                    SM_ERR_NULL_POINTER,
                )
            })?;

            let mut is_candidate = true;
            let vertexuses = pseudo.brep().vertex(curr_vert)?.vertexuses.clone();
            let mut pnt = [Point3::UNDEF; 4];
            let mut vec = [Vec3::UNDEF; 2];
            let mut count = 0usize;
            // Try to determine the estimated distance between two adjacent fillets
            // if iso-edges are used in the stretched corner patch.
            for vu in vertexuses {
                let eu = eu1::vertexuse_edgeuse(pseudo.brep(), vu)?
                    .ok_or_else(|| invalid(OP, "vertex use without edge use"))?;
                let e = pseudo
                    .brep()
                    .edgeuse(eu)?
                    .edge
                    .ok_or_else(|| invalid(OP, "edge use without edge"))?;
                if pseudo.fillet_edge(e)?.fillet_edge_type() != FilletEdgeType::CrossSection {
                    continue;
                }
                let fillet_geom = edgeuse_or_mate_geom(pseudo, eu, OP)?
                    .ok_or_else(|| no_cross_section_geom(OP, eu, SM_ERR_NULL_POINTER))?;
                let fil_solver = geom_solver(pseudo, fillet_geom, OP)?;

                let other_v = edge::other_vertex(pseudo.brep(), e, Some(curr_vert))?
                    .ok_or_else(|| invalid(OP, "cross section without other vertex"))?;
                let rail_vu = pseudo
                    .vu_at_rail_end(other_v, Some(fillet_geom), None, None)?
                    .ok_or_else(|| invalid(OP, "no rail vertex use"))?;
                let rail_index =
                    solver(fil_solver)?.find_index_of_rail_on_face(target, Some(orig_face))?;
                let uv = pseudo
                    .fillet_vertexuse(rail_vu)?
                    .tsect_pnt()
                    .uv_pos(srf_index(rail_index));
                // (more than two cross sections: upstream writes past sVec)
                let (Some(p), true) = (pnt.get_mut(count), count < vec.len()) else {
                    return Err(invalid(
                        OP,
                        "more than two cross sections at a corner vertex",
                    ));
                };
                *p = face_surface(target, orig_face, OP)?.evaluate_point(k, uv)?;

                // The following is a simple way to determine if two iso-edges
                // are crossing each other.
                let v = *p - vert_pnt;
                if let Some(slot) = vec.get_mut(count) {
                    *slot = v;
                }
                let filleted_eu = solver(fil_solver)?
                    .edgeuse(0)?
                    .ok_or_else(|| invalid(OP, "fillet solver without edge use"))?;
                let filleted_edge = eu1::edge(target, filleted_eu)?
                    .ok_or_else(|| invalid(OP, "filleted edge use without edge"))?;
                let ivl = edge::interval(target, filleted_edge)?;
                let curve = target.edge(filleted_edge)?.curve.as_ref().ok_or_else(|| {
                    SolidError::blend_at(
                        OP,
                        BlendFailure::EdgeWithoutCurve,
                        EntityRef::Edge(filleted_edge),
                    )
                })?;
                let tangent = if edge::start_vertex(target, filleted_edge)? == self.vertex {
                    tangent_at(k, curve, ivl.min(), OP)?
                } else {
                    -tangent_at(k, curve, ivl.max(), OP)?
                };
                if tangent.dot(v) < -EFF_ZERO {
                    // Reject this vertex if crossing of the iso-edges happened
                    is_candidate = false;
                    break;
                }
                count += 1;
            }

            if !is_candidate {
                continue;
            }

            // SM_ASSERT(lCount == 2); (fewer leave sVec at its SM_UNDEF_DOUBLE members)
            let [vec0, vec1] = vec;
            let vec_len1 = vec0.length();
            let vec_len2 = vec1.length();
            if vec_len1 < 0.2 * vec_len2 || vec_len2 < 0.2 * vec_len1 {
                continue;
            }

            let [pnt0, pnt1, ..] = pnt;
            let dist = pnt0.distance(pnt1);
            if dist > max_dist {
                max_dist = dist;
                found_vert_index = Some(ii);
            }
        }

        // Determine if we have found a good candidate. Let's use
        // 1/5th of the shortest corner edge as the threshold
        let Some(found_vert_index) = found_vert_index else {
            // Do not adjust this corner
            return Ok(());
        };
        if max_dist < min_dist / 5.0 {
            // Do not adjust this corner
            return Ok(());
        }

        // Insert an interpolating edge to substitute the found vertex
        let adjust_vert = vertex_at(&self.vertices, found_vert_index, OP)?;
        // (a vertex without face: upstream calls GetSurface on NULL)
        let orig_face = point_class_face(pseudo, adjust_vert)
            .ok_or_else(|| invalid(OP, "corner vertex without original face"))?;
        let orig_surf = target
            .face(orig_face)?
            .surface
            .clone()
            .ok_or_else(|| no_surface(OP, orig_face))?;

        // Determine where to inset the new edge
        let mut found_edge_index = None;
        let mut next_e = None;
        let mut prev_e = *total
            .checked_sub(1)
            .and_then(|i| self.edges.get(i))
            .ok_or_else(|| invalid(OP, "fewer corner edges than vertices"))?;
        for ii in 0..total {
            let e = *self
                .edges
                .get(ii)
                .ok_or_else(|| invalid(OP, "fewer corner edges than vertices"))?;
            next_e = Some(e);
            if edge::vertex(pseudo.brep(), e)? == Some(adjust_vert) {
                found_edge_index = Some(ii);
                break;
            }
            prev_e = e;
        }
        // SM_ASSERT(lFoundEdgeIndex != 9999); (upstream inserts at 9999 otherwise)
        let found_edge_index =
            found_edge_index.ok_or_else(|| invalid(OP, "no corner edge starts at the vertex"))?;
        let next_e = next_e.ok_or_else(|| invalid(OP, "no corner edge"))?;

        // Set pAdjustVert as the SM_FV_MATE type and compute its geometry
        let prev_eu = primary_eu(pseudo, prev_e, OP)?;
        let prev_fg = pseudo
            .fillet_edgeuse(prev_eu)?
            .fillet_geom()
            .ok_or_else(|| no_fillet_geom(OP, prev_eu, SM_ERR_NULL_POINTER))?;
        let prev_v = vertex_at(&self.vertices, (found_vert_index + total - 1) % total, OP)?;
        let prev_vu = pseudo
            .vu_at_rail_end(prev_v, Some(prev_fg), None, None)?
            .ok_or_else(|| invalid(OP, "no rail vertex use"))?;
        let prev_fs = geom_solver(pseudo, prev_fg, OP)?;
        let rail_index1 = solver(prev_fs)?.find_index_of_rail_on_face(target, Some(orig_face))?;
        let tsect_pnt1 = pseudo.fillet_vertexuse(prev_vu)?.tsect_pnt().clone();
        let uv1 = tsect_pnt1.uv_pos(srf_index(rail_index1));
        let pnt1 = orig_surf.evaluate_point(k, uv1)?;
        pseudo.fillet_vertex_mut(adjust_vert)?.set_original_uv(uv1);
        set_vertex_point(pseudo, adjust_vert, pnt1)?;
        let fv = pseudo.fillet_vertex_mut(adjust_vert)?;
        fv.set_fillet_vertex_type(FilletVertexType::Mate);
        fv.set_mate(0, Some(prev_v));
        pseudo
            .fillet_vertex_mut(prev_v)?
            .set_mate(0, Some(adjust_vert));
        let vu1 = pseudo
            .vu_at_rail_end(adjust_vert, Some(prev_fg), None, None)?
            .ok_or_else(|| no_rail_end_use(OP, adjust_vert))?;
        copy_uv_pos(pseudo, vu1, &tsect_pnt1)?;

        // Make a new vertex
        // Compute its geometry
        let next_eu = primary_eu(pseudo, next_e, OP)?;
        let next_fg = pseudo
            .fillet_edgeuse(next_eu)?
            .fillet_geom()
            .ok_or_else(|| no_fillet_geom(OP, next_eu, SM_ERR_NULL_POINTER))?;
        let next_v = vertex_at(&self.vertices, (found_vert_index + 1) % total, OP)?;
        let next_vu = pseudo
            .vu_at_rail_end(next_v, Some(next_fg), None, None)?
            .ok_or_else(|| invalid(OP, "no rail vertex use"))?;
        let next_fs = geom_solver(pseudo, next_fg, OP)?;
        let rail_index2 = solver(next_fs)?.find_index_of_rail_on_face(target, Some(orig_face))?;
        let tsect_pnt2 = pseudo.fillet_vertexuse(next_vu)?.tsect_pnt().clone();
        let uv2 = tsect_pnt2.uv_pos(srf_index(rail_index2));
        let pnt2 = orig_surf.evaluate_point(k, uv2)?;
        let new_vert = pseudo.brep_mut().add_vertex(pnt2)?;
        let mut fv = FilletVertex::new(k, corner);
        fv.set_original_uv(uv2);
        fv.set_point_class(PointClassType::Face, Some(EntityRef::Face(orig_face)));
        fv.set_fillet_vertex_type(FilletVertexType::Mate);
        fv.set_mate(0, Some(next_v));
        fv.set_status(FilStatus::Processed);
        pseudo.insert_fillet_vertex(new_vert, fv);
        pseudo
            .fillet_vertex_mut(next_v)?
            .set_mate(0, Some(new_vert));
        let vu2 = pseudo
            .vu_at_rail_end(adjust_vert, Some(next_fg), None, None)?
            .ok_or_else(|| no_rail_end_use(OP, adjust_vert))?;
        copy_uv_pos(pseudo, vu2, &tsect_pnt2)?;

        // Move pVU2 from pAdjustVert to pNewVert
        move_vertexuse(pseudo, vu2, adjust_vert, new_vert)?;

        let mut vu3 = pseudo
            .brep()
            .edgeuse(next_eu)?
            .vertexuse
            .ok_or_else(|| invalid(OP, "edge use without vertex use"))?;
        if pseudo.brep().vertexuse(vu3)?.vertex != Some(adjust_vert) {
            let mate = eu1::mate(pseudo.brep(), next_eu)?
                .ok_or_else(|| invalid(OP, "edge use without mate"))?;
            vu3 = pseudo
                .brep()
                .edgeuse(mate)?
                .vertexuse
                .ok_or_else(|| invalid(OP, "edge use without vertex use"))?;
        }
        // Move pVU3 from pAdjustVert to pNewVert
        move_vertexuse(pseudo, vu3, adjust_vert, new_vert)?;

        self.vertices.insert(found_vert_index, new_vert);

        let new_edge = pseudo.make_fillet_edge(Some(adjust_vert), Some(new_vert), corner)?;
        let fe = pseudo.fillet_edge_mut(new_edge)?;
        fe.set_fillet_edge_type(FilletEdgeType::RailRailInterpolation);
        fe.set_original_face(Some(orig_face));

        self.edges.insert(found_edge_index, new_edge);

        self.topology_adjusted = true;

        Ok(())
    }
}

impl FilletCorner {
    /// `SmFilletCorner::MakeAnalyticCornerSurface`: when the corner's three or four
    /// fillet edge curves can be filled by an analytic surface, makes it and adds it to
    /// the corner's surfaces (`true`). Corners touching a blend-curve fillet, a cubic
    /// rail-rail interpolation or a variable-radius fillet get none. A chamfer corner
    /// gets a plane (three edges) or a bilinear patch (four), and its non-linear edges
    /// are recomputed as intersections with it; a corner with a rail-rail interpolating
    /// edge gets a surface of revolution about it, or else a variable-radius fillet
    /// ([`FilletCorner::make_variable_radius_fillet`]); any other gets a sphere through
    /// its arcs, or else a constant-radius fillet (`MakeConstantRadiusFillet`).
    ///
    /// Upstream returns `SmBoolean` but exits through `SER` / `NER`, whose non-zero
    /// status its caller reads as `TRUE` although no surface was added. Here a failing
    /// upstream status is `Ok(false)` (no surface is added), so the caller builds the
    /// Coons patch (WR-254).
    ///
    /// # Errors
    ///
    /// [`SolidError::InvalidInput`] where upstream dereferences `NULL` (a primary edge
    /// use, fillet solver, surface generator, start vertex or intersection curve);
    /// [`SolidError::Unported`] (`MakeConstantRadiusFillet`, unit
    /// `blend.fillet_corner_p1`); [`SolidError::Cancelled`],
    /// [`SolidError::PortInvariant`], a certificate past its work budget, and every
    /// error that carries no upstream status (such as [`SolidError::NotFound`] for an
    /// entity the corner names but the B-reps lack): none is read as a made surface.
    pub fn make_analytic_corner_surface(&mut self, env: &mut CornerEnv<'_>) -> Result<bool> {
        env.with_patch_env(|env| self.make_analytic_corner_surface_with(env))
    }

    /// [`FilletCorner::make_analytic_corner_surface`] against any [`CornerPatchEnv`].
    ///
    /// A failing upstream status is `Ok(false)` (WR-254); every other error is passed
    /// on.
    ///
    /// # Errors
    /// As [`FilletCorner::make_analytic_corner_surface`].
    pub fn make_analytic_corner_surface_with(
        &mut self,
        env: &mut CornerPatchEnv<'_, '_>,
    ) -> Result<bool> {
        // Not upstream (SolidCraft #42911): a corner closed by the cone over its sharp edge
        // has no other patch that is that cone, so every failure of its surface is passed on
        let cone_corner = matches!(self.cone_over_sharp_edge(env), Ok(Some(_)));
        match self.analytic_corner_surface(env) {
            Ok(made) => Ok(made),
            // `return sErr` / `return SM_ERR_NULL_POINTER` as an SmBoolean: no surface
            // was added, so they read as FALSE (upstream reads TRUE; WR-254). A
            // certificate past its work budget carries a status but is work given up.
            Err(e) if !cone_corner && e.upstream_status().is_some() && !e.is_not_certified() => {
                Ok(false)
            }
            // `Unported`, `Cancelled`, `InvalidInput`, `PortInvariant`, and every error
            // whose `upstream_status()` is `None` (`NotFound`, `Degenerate`, ...): no
            // surface was added either, and none of them is an upstream FALSE to patch
            // over, so they are passed on.
            Err(e) => Err(e),
        }
    }

    /// Not upstream (SolidCraft #42911): for the corner of two chamfers of opposite convexity
    /// whose edge left sharp is no line, the fillet edge along that edge (on its continuation,
    /// joined to it by the 3x2 patch), the corner's vertex off it (the rails' crossing, the
    /// cone's apex) and its curve, the cone's directrix: no plane through the corner's points
    /// holds that edge. `None` for any other corner.
    ///
    /// # Errors
    /// Those of the topology reads and of the line test; `InvalidInput` for a corner whose
    /// other edges have no vertex off that edge.
    fn cone_over_sharp_edge(
        &self,
        env: &CornerPatchEnv<'_, '_>,
    ) -> Result<Option<(EdgeId, Point3, Curve)>> {
        const OP: &str = OP_ANALYTIC;
        if !self.chamfer
            || self.kind != crate::blend::fillet_corner::p3::FilletCornerKind::ThreeByTwoMixed
            || self.edges.len() != 3
        {
            return Ok(None);
        }
        let b = env.pseudo.brep();
        let ends = |e: EdgeId| -> Result<[Option<VertexId>; 2]> {
            let start = edge::start_vertex(b, e)?;
            Ok([start, edge::other_vertex(b, e, start)?])
        };
        for &sharp in &self.edges {
            if env.pseudo.fillet_edge(sharp)?.fillet_edge_type() != FilletEdgeType::OnExtendEdge {
                continue;
            }
            let curve = b
                .edge(sharp)?
                .curve
                .as_ref()
                .ok_or_else(|| no_curve(OP, sharp, SM_ERR))?;
            if sharp_edge_takes_the_plane(env.k, curve)? {
                return Ok(None);
            }
            let on_sharp = ends(sharp)?;
            let mut apex = None;
            for &other in self.edges.iter().filter(|&&e| e != sharp) {
                for v in ends(other)?.into_iter().flatten() {
                    if !on_sharp.contains(&Some(v)) {
                        apex = Some(env.pseudo.vertex_point(v)?);
                    }
                }
            }
            let apex = apex.ok_or_else(|| invalid(OP, "cone corner without its apex"))?;
            return Ok(Some((sharp, apex, curve.clone())));
        }
        Ok(None)
    }

    /// [`FilletCorner::make_analytic_corner_surface`] with its `SER` / `NER` exits as
    /// errors.
    #[allow(clippy::too_many_lines)]
    fn analytic_corner_surface(&mut self, env: &mut CornerPatchEnv<'_, '_>) -> Result<bool> {
        const OP: &str = OP_ANALYTIC;
        // no work - Vertex does not have exactly 3 or 4 edges
        let total_edges = self.edges.len();
        if !(3..=4).contains(&total_edges) {
            return Ok(false);
        }

        // no work - quit if FilletVertex is connected to any BlendCurve FilletEdge
        for &fillet_edge in &self.edges {
            let prim_eu = primary_eu(env.pseudo, fillet_edge, OP)?;
            if let Some(fillet_geom) = env.pseudo.fillet_edgeuse(prim_eu)?.fillet_geom() {
                let fs = solver_ref(env, fillet_geom, OP)?;
                let fsg = fs
                    .fillet_surface_generator()
                    .ok_or_else(|| invalid(OP, "fillet solver without surface generator"))?;
                if fsg.fillet_surface_generator_type() == FilletSurfaceGeneratorType::BlendCurve {
                    // corner is not analytic when connected to a BlendCurve
                    return Ok(false);
                }
            }
        }

        let mut create_surf_of_revo = false;
        let mut curves: Vec<Curve> = Vec::new();
        let mut plane_pnts: Vec<Point3> = Vec::new();
        let mut major_arc_index = 0usize;

        let cone_over = self.cone_over_sharp_edge(env)?;

        // for every FilletEdge connected to this FilletVertex: check the FilletEdge
        // types, and gather the start points (chamfer), the major arc (rail-rail
        // interpolation) and the curves
        for (ii, &fillet_edge) in self.edges.iter().enumerate() {
            let fe = env.pseudo.fillet_edge(fillet_edge)?;
            if self.chamfer {
                // corner will be planar - depends on FilletEdges being given in CCW order
                // about Vertex - order sets the surface normal direction
                let start = edge::start_vertex(env.pseudo.brep(), fillet_edge)?
                    .ok_or_else(|| invalid(OP, "fillet edge without start vertex"))?;
                plane_pnts.push(env.pseudo.vertex_point(start)?);
            } else if fe.fillet_edge_type() == FilletEdgeType::RailRailInterpolation {
                // can't make analytics for CUBIC_RAIL_RAIL_INTERPOLATE case
                if fe.status() == FilStatus::CubicRailRailInterpolate {
                    return Ok(false); // Unable to create analytic
                }
                // otherwise - let the last FilletEdge seen by the Major Arc for a
                // SurfOfRevolution
                create_surf_of_revo = true;
                major_arc_index = ii;
            } else {
                // quit if any FilletEdge is a VariableRadius Fillet
                let prim_eu = primary_eu(env.pseudo, fillet_edge, OP)?;
                if let Some(fillet_geom) = edgeuse_or_mate_geom(env.pseudo, prim_eu, OP)? {
                    // fs->GetSolverType() is virtual: the concrete solver's type
                    let i = solver_of_geom(env, fillet_geom, OP)?;
                    let solver_type = env
                        .solvers
                        .solver_type(i)
                        .ok_or_else(|| invalid(OP, "fillet solver id not in the solver table"))??;
                    if solver_type == FilletSolverType::VariableRadius {
                        return Ok(false);
                    }
                }
            }

            // gather all connected FilletEdge->Curves - quit if any edge is not a
            // BSplineCurve
            let curve = env
                .pseudo
                .brep()
                .edge(fillet_edge)?
                .curve
                .as_ref()
                .ok_or_else(|| no_curve(OP, fillet_edge, SM_ERR))?;
            // Not Nurbs??
            if !is_b_spline_kind(curve) {
                return Err(SolidError::blend_at(
                    OP,
                    BlendFailure::CornerPatchNotMade(CornerPatchMiss::CurveNotBSpline {
                        kind: curve.kind().name(),
                    }),
                    EntityRef::Edge(fillet_edge),
                ));
            }
            curves.push(curve.clone());
        }

        let surface = if self.chamfer {
            // Create a 'planar' surface - SmPlane for 3pts, SmBSpline BilinearSurface
            // for 4 pts
            // (not upstream, #42911: the cone over a sharp edge that is no line)
            // (its failure is passed on, by `make_analytic_corner_surface_with` too: no other
            // patch is that cone)
            let made = match &cone_over {
                Some((_, apex, directrix)) => Some(create_cone_over_curve(
                    env.k,
                    *apex,
                    directrix,
                    &plane_pnts,
                )?),
                None => soft(create_planar_surface(
                    env.k,
                    &plane_pnts,
                    self.approx_tol_3d,
                ))?,
            };
            let Some(surface) = made else {
                return Ok(false);
            };

            // Re-compute geometry of each edge (the curves gathered above, one for each
            // edge in order: each edge's curve is still the one gathered when it is reached,
            // as the loop changes only the edge it is at)
            for (&fillet_edge, curve) in self.edges.iter().zip(&curves) {
                let prim_eu = primary_eu(env.pseudo, fillet_edge, OP)?;

                // skip FilletEdges which are linear (not upstream, #42911: and the sharp edge
                // a cone is made over, which lies on it)
                if cone_over.as_ref().is_some_and(|c| c.0 == fillet_edge)
                    || ignored(curve.is_line(env.k, 10, self.approx_tol_3d))?
                        .flatten()
                        .is_some()
                {
                    continue; // No need to recompute the edge
                }

                // Delete FilletEdge->Curve and UVTrimCurve
                set_edge_curve(env.pseudo.brep_mut(), fillet_edge, None)?;

                // Intersect FilletCorner->plane with FilletEdge->Surface
                let fe = env.pseudo.fillet_edge(fillet_edge)?;
                let (fillet_surface, approx_tol, ang_tol) = if fe.fillet_edge_type()
                    == FilletEdgeType::RailRailInterpolation
                {
                    // Get original face surface
                    // (NER on a fillet edge without its original face)
                    let orig_face = fe
                        .original_face()
                        .ok_or_else(|| no_original_face(OP, fillet_edge))?;
                    let s = env.target.face(orig_face)?.surface.clone();
                    (
                        s.ok_or_else(|| no_surface(OP, orig_face)),
                        face_p2::tolerance(env.target, orig_face)?,
                        30.0 * PI / 180.0,
                    )
                } else {
                    let fillet_geom = env
                        .pseudo
                        .fillet_edgeuse(prim_eu)?
                        .fillet_geom()
                        .ok_or_else(|| invalid(OP, "fillet edge use without fillet geometry"))?;
                    let fs = solver_ref(env, fillet_geom, OP)?;
                    (
                        env.pseudo
                            .geom(fillet_geom)?
                            .fillet_surface(None)?
                            .cloned()
                            .ok_or_else(|| no_fillet_surface(OP, fillet_geom, fillet_edge)),
                        fs.this_approx_tol_3d(),
                        fs.this_ang_tol_rad(),
                    )
                };
                let fillet_surface = fillet_surface?;

                let start_v = edge::start_vertex(env.pseudo.brep(), fillet_edge)?
                    .ok_or_else(|| invalid(OP, "fillet edge without start vertex"))?;
                let end_v = edge::other_vertex(env.pseudo.brep(), fillet_edge, Some(start_v))?
                    .ok_or_else(|| invalid(OP, "fillet edge without other vertex"))?;
                let start_pnt = env.pseudo.vertex_point(start_v)?;
                let end_pnt = env.pseudo.vertex_point(end_v)?;
                let mut dir = end_pnt - start_pnt;

                // intersect
                let r = srf_srf_intersection(
                    env.k,
                    Some(start_pnt),
                    Some(end_pnt),
                    Some(&mut dir),
                    None,
                    &fillet_surface,
                    &surface,
                    approx_tol,
                    ang_tol,
                    SrfSrfOptions {
                        skip_two_pnts_intersection: false,
                        ref_point: None,
                        closed_by_start_direction: false,
                        heading_side_only: false,
                    },
                )?;

                // (pUVCurve2 is deleted)
                let new_3d_curve = r
                    .curve_3d
                    .ok_or_else(|| invalid(OP, "intersection without curve"))?;
                set_edge_curve(env.pseudo.brep_mut(), fillet_edge, Some(new_3d_curve))?;
                env.pseudo
                    .set_edgeuse_uv_curve(prim_eu, r.uv_curve1, true, true)?;
            }
            surface
        } else if create_surf_of_revo {
            // create SurfOfRevolution to fill Loop of BoundaryEdges - if possible
            match soft(create_srf_of_revolution(
                env.k,
                &curves,
                major_arc_index,
                self.approx_tol_3d,
            ))? {
                Some(s) => s,
                None => {
                    // when SurfOfRevolution could not be found to fill Boundary Curves
                    // try to convert it to a variable-radius fillet to achive better G1
                    // continuity.
                    match soft(self.make_variable_radius_fillet_with(env))? {
                        Some(s) => s,
                        // when both tries fail - quit
                        None => return Ok(false),
                    }
                }
            }
        } else {
            // Try to create a sphere that fills boundary sCurves to within tolerance
            match soft(BSplineSurface::create_sphere_from_arcs(
                env.k,
                &curves,
                self.approx_tol_3d,
            ))? {
                Some(r) => Surface::from(r.sphere),
                None => {
                    // When a Sphere could not be found to fill Boundary Curves try to
                    // convert it to a constant-radius fillet.
                    match soft(self.make_constant_radius_fillet_with(env))? {
                        Some(s) => s,
                        // when both tries fail - quit
                        None => return Ok(false),
                    }
                }
            }
        };

        // save newSurface
        self.surfaces.push(surface);

        // all done
        Ok(true)
    }
}

impl FilletCorner {
    /// `SmFilletCorner::MakeVariableRadiusFillet`: a four-sided corner with one
    /// rail-rail interpolating edge, between two cross sections of the same surface
    /// generator, becomes a variable-radius fillet between the interpolating edge's
    /// original surface and the opposite fillet's surface: its radius runs from the
    /// cross sections' radii through the opposite fillet's (an elliptical B-spline law)
    /// along the reversed opposite edge curve. The new fillet's rails replace the curves
    /// of the interpolating and (reversed) opposite edges and their UV trim curves; its
    /// fillet surface is returned.
    ///
    /// The temporary solver (`SmObjDelete` upstream) is dropped on return; its fillet
    /// geometry stays in the pseudo B-rep's geometry table (upstream deletes it, but not
    /// its fillet surface), and so do the two rail edges, whose curves were moved.
    ///
    /// # Errors
    ///
    /// Unable to convert, the miss named ([`BlendFailure::CornerPatchNotMade`] with a
    /// variable-radius [`CornerPatchMiss`], its status): a corner that is not four-sided, has
    /// no rail-rail interpolating edge, mixes surface generators or blend scales, has a
    /// cross section without centre line or that is not a circular arc of it (or whose arc
    /// has no axis), an opposite edge that is not a cross section, no rail at the
    /// interpolating edge's vertex, end points that do not project once onto the
    /// centre line or the opposite fillet or onto an iso line, a vanished opposite normal,
    /// an opposite radius not larger than both cross-section radii, a linear opposite
    /// fillet, a failed recalculation (its error kept as the cause), a rail-rail curve the
    /// (concave `NxN`) corner intersects or a rail off the opposite fillet; invalid input,
    /// with the C++ status and at the entity it is about, for an interpolating edge
    /// without its original face ([`BlendFailure::FilletSetUpInvalid`]:
    /// [`FilletSetUp::OriginalFace`], `SM_ERR_NULL_POINTER`), for a missing fillet geometry
    /// or corner-edge curve ([`BlendFailure::CornerInputInvalid`]:
    /// [`CornerInput::EdgeUseWithoutFilletGeometry`], [`CornerInput::EdgeWithoutCurve`]),
    /// for a fillet geometry without its fillet surface ([`BlendFailure::Solver`]:
    /// [`SolverFailure::FilletGeomWithoutSurface`], `SM_ERR_NULL_POINTER`, at the edge), for a
    /// face without surface ([`BlendFailure::FaceHasNoSurface`], `SM_ERR_NULL_POINTER`) and
    /// for a cross section without fillet geometry or a rail without curve
    /// ([`BlendFailure::FilletSetUpInvalid`]: [`FilletSetUp::CrossSectionGeom`],
    /// [`FilletSetUp::RailCurve`]); those of the projections and evaluations;
    /// [`SolidError::InvalidInput`] where upstream dereferences `NULL` (a vertex,
    /// primary edge use, fillet solver, surface generator, vertex use or UV trim curve).
    pub fn make_variable_radius_fillet(&mut self, env: &mut CornerEnv<'_>) -> Result<Surface> {
        env.with_patch_env(|env| self.make_variable_radius_fillet_with(env))
    }

    /// [`FilletCorner::make_variable_radius_fillet`] against any [`CornerPatchEnv`].
    ///
    /// # Errors
    /// As [`FilletCorner::make_variable_radius_fillet`].
    #[allow(clippy::too_many_lines)]
    pub fn make_variable_radius_fillet_with(
        &mut self,
        env: &mut CornerPatchEnv<'_, '_>,
    ) -> Result<Surface> {
        const OP: &str = OP_VAR_RAD;
        // Unable to convert: each exit names its miss
        let miss = |m: CornerPatchMiss| patch_miss(OP, m);

        // no work - corner does not have exactly 4 sides
        let total_edges = self.edges.len();
        if total_edges != 4 {
            return Err(miss(CornerPatchMiss::VariableRadiusNotFourSides));
        }

        // Find surfaces of blend
        let mut found_index = None;
        for (ii, &e) in self.edges.iter().enumerate() {
            if env.pseudo.fillet_edge(e)?.fillet_edge_type()
                == FilletEdgeType::RailRailInterpolation
            {
                found_index = Some(ii);
                break;
            }
        }
        // no work - can't find a corner bounding edge of type
        // SM_FE_RAIL_RAIL_INTERPOLATION
        let found_index =
            found_index.ok_or_else(|| miss(CornerPatchMiss::VariableRadiusWithoutInterpolation))?;

        let edge_at = |i: usize| -> Result<EdgeId> {
            self.edges
                .get(i % total_edges)
                .copied()
                .ok_or_else(|| invalid(OP, "edge index"))
        };
        let interpolate_edge = edge_at(found_index)?;
        let opposite_edge = edge_at(found_index + 2)?;
        let cross_edges = [
            edge_at(found_index + total_edges - 1)?,
            edge_at(found_index + 1)?,
        ];
        let brep = env.pseudo.brep();
        let vertex_of = |e: EdgeId| -> Result<VertexId> {
            edge::vertex(brep, e)?.ok_or_else(|| invalid(OP, "fillet edge without vertex"))
        };
        let other_of = |e: EdgeId, v: VertexId| -> Result<VertexId> {
            edge::other_vertex(brep, e, Some(v))?
                .ok_or_else(|| invalid(OP, "fillet edge without other vertex"))
        };
        // (the interpolating edge's vertices are dereferenced only later)
        let interpolate_edge_start_v = edge::vertex(brep, interpolate_edge)?;
        let interpolate_edge_end_v =
            edge::other_vertex(brep, interpolate_edge, interpolate_edge_start_v)?;
        let opposite_edge_start_v = vertex_of(opposite_edge)?;
        let opposite_edge_end_v = other_of(opposite_edge, opposite_edge_start_v)?;
        let opposite_start = env.pseudo.vertex_point(opposite_edge_start_v)?;
        let opposite_end = env.pseudo.vertex_point(opposite_edge_end_v)?;

        let tol = self.approx_tol_3d;
        let mut start_rad = 0.0;
        let mut end_rad = 0.0;
        let mut fsg_type = FilletSurfaceGeneratorType::Unknown;
        let mut max_continuity = 0u32;
        // a blend-curve generator is the fork's SmGnSectionFSG (WR-685): its
        // thumbweight, and its order as the continuity
        let mut thumbweight = GN_DEFAULT_THUMBWEIGHT;
        let mut start_axis = Vec3::UNDEF;
        let mut end_axis = Vec3::UNDEF;
        let mut start_arc_center = Point3::UNDEF;
        let mut end_arc_center = Point3::UNDEF;
        let approx_arcs = false;
        let approx_arc_tol = 1.0e-3;

        for (ii, &e) in cross_edges.iter().enumerate() {
            if env.pseudo.fillet_edge(e)?.fillet_edge_type() != FilletEdgeType::CrossSection {
                // Unknown cases.
                return Err(miss(CornerPatchMiss::VariableRadiusSideNotCrossSection));
            }

            let prim_eu = primary_eu(env.pseudo, e, OP)?;
            let fg = env
                .pseudo
                .fillet_edgeuse(prim_eu)?
                .fillet_geom()
                .ok_or_else(|| no_cross_section_geom(OP, prim_eu, SM_ERR_NULL_POINTER))?;
            let fsg = solver_ref(env, fg, OP)?
                .fillet_surface_generator()
                .ok_or_else(|| invalid(OP, "fillet solver without surface generator"))?;

            if ii == 0 {
                fsg_type = fsg.fillet_surface_generator_type();
                if fsg_type == FilletSurfaceGeneratorType::BlendCurve {
                    thumbweight = fsg.thumbweight().unwrap_or(thumbweight);
                    let continuity = fsg.continuity().unwrap_or(0);
                    if continuity > max_continuity {
                        max_continuity = continuity;
                    }
                }
            } else if fsg_type != fsg.fillet_surface_generator_type() {
                // Unable to convert - two different types
                return Err(miss(CornerPatchMiss::VariableRadiusGeneratorsDiffer));
            } else if fsg_type == FilletSurfaceGeneratorType::BlendCurve
                && ((thumbweight - fsg.thumbweight().unwrap_or(f64::NAN)).abs() > EFF_ZERO
                    || fsg.continuity() != Some(max_continuity))
            {
                // Unable to convert
                return Err(miss(CornerPatchMiss::VariableRadiusBlendCurvesDiffer));
            }

            // Drop pE's end points to center line to compute radius, axis & origin of
            // cross section
            let center_line = env
                .pseudo
                .geom(fg)?
                .center_line_geometry()
                .cloned()
                .ok_or_else(|| miss(CornerPatchMiss::CrossSectionWithoutCentreLine))?;
            let center_line_ivl = center_line.natural_interval();
            let v = vertex_of(e)?;
            let start_pnt = env.pseudo.vertex_point(v)?;
            let end_pnt = env.pseudo.vertex_point(other_of(e, v)?)?;
            let arc_center = |p: Point3| -> Result<Point3> {
                let sols = center_line.global_point_solve(
                    env.k,
                    &center_line_ivl,
                    SolverOperation::Minimize,
                    p,
                    tol,
                    SolutionRequested::Single,
                    &GlobalPointSolveOptions::<ObjectHandle>::default(),
                )?;
                let [sol] = sols.as_slice() else {
                    return Err(miss(CornerPatchMiss::CentreLineFootNotUnique));
                };
                center_line.evaluate_point(env.k, sol.start.param(0)?)
            };
            let start_center = arc_center(start_pnt)?;
            let vec = start_pnt - start_center;
            let rad = vec.length();
            let end_center = arc_center(end_pnt)?;
            let vec1 = end_pnt - end_center;
            let rad1 = vec1.length();

            if (rad - rad1).abs() > rad * 1.0e-8 {
                return Err(miss(CornerPatchMiss::CrossSectionRadiusVaries));
            }

            // SER(Unitize()): a zero vector is SM_ERR_INVALID_INPUT
            let axis = vec
                .cross(vec1)
                .unitize()
                .map_err(|_| miss(CornerPatchMiss::CrossSectionEndsAligned))?;

            if ii == 0 {
                start_rad = rad;
                start_arc_center = end_center;
                start_axis = axis;
            } else {
                end_rad = rad;
                end_arc_center = end_center;
                end_axis = axis;
            }
        }

        // Find base surfaces for filleting
        // (NER on the interpolating edge without its original face)
        let face = env
            .pseudo
            .fillet_edge(interpolate_edge)?
            .original_face()
            .ok_or_else(|| no_original_face(OP, interpolate_edge))?;
        let orig_surface = env
            .target
            .face(face)?
            .surface
            .clone()
            .ok_or_else(|| no_surface(OP, face))?;

        if env.pseudo.fillet_edge(opposite_edge)?.fillet_edge_type() != FilletEdgeType::CrossSection
        {
            // Unable to convert
            return Err(miss(CornerPatchMiss::OppositeEdgeNotCrossSection));
        }

        let opposite_prim_eu = primary_eu(env.pseudo, opposite_edge, OP)?;
        let opposite_fg = env
            .pseudo
            .fillet_edgeuse(opposite_prim_eu)?
            .fillet_geom()
            // Unable to convert (SM_ERR)
            .ok_or_else(|| no_cross_section_geom(OP, opposite_prim_eu, SM_ERR))?;
        let opposite_fillet = env
            .pseudo
            .geom(opposite_fg)?
            .fillet_surface(None)?
            .cloned()
            .ok_or_else(|| no_fillet_surface(OP, opposite_fg, opposite_edge))?;
        let opposite_fs = solver_of_geom(env, opposite_fg, OP)?;

        // Now determine the orientation of pSurface (original surface where
        // pInterpolateEdge is on)
        let mut offset_orientation = 1.0;
        let mut found_rail = false;
        let interpolate_edge_start_v = interpolate_edge_start_v
            .ok_or_else(|| invalid(OP, "rail-rail interpolating edge without vertex"))?;
        for e in vertex::edges(env.pseudo.brep(), interpolate_edge_start_v, None)? {
            if env.pseudo.fillet_edge(e)?.fillet_edge_type() != FilletEdgeType::Rail {
                continue;
            }
            let eu = primary_eu(env.pseudo, e, OP)?;
            let fg = env
                .pseudo
                .fillet_edgeuse(eu)?
                .fillet_geom()
                .ok_or_else(|| no_fillet_geom(OP, eu, SM_ERR_NULL_POINTER))?;
            let fs = solver_ref(env, fg, OP)?;
            let geom = env.pseudo.geom(fg)?;
            offset_orientation = if geom.rail(0) == Some(e) {
                fs.orientation(0)?
            } else if geom.rail(1) == Some(e) {
                fs.orientation(1)?
            } else {
                return Err(miss(CornerPatchMiss::RailNotNamedByItsGeometry));
            };
            found_rail = true;
            break;
        }

        if !found_rail {
            return Err(miss(CornerPatchMiss::NoRailAtInterpolationStart));
        }

        // Then determine the orientation of pFilletSurface. But first, drop two end
        // points of pOppositeEdge onto pOppositeFillet
        let mut offset_orientation2 = 1.0;
        let uv_domain = opposite_fillet.natural_uv_domain_with_nurb(env.k)?;
        let drop_uv = |p: Point3| -> Result<Point2> {
            let sols = opposite_fillet.global_point_solve::<ObjectHandle>(
                env.k,
                None,
                &uv_domain,
                SolverOperation::Intersect,
                p,
                tol,
                None,
                SolutionRequested::All,
            )?;
            let [sol] = sols.as_slice() else {
                return Err(miss(CornerPatchMiss::OppositeFootNotUnique));
            };
            Ok(Point2::new(sol.start.param(0)?, sol.start.param(1)?))
        };
        let uv = drop_uv(opposite_start)?;
        let other_uv = drop_uv(opposite_end)?;

        // Now, derive dOffsetOrientation2 (Unitize's status is ignored)
        let surf_normal = opposite_fillet
            .evaluate_normal(env.k, uv, Side::Left, Side::Left)?
            .unitize_or_z();
        let offset_vec = end_arc_center - opposite_start;
        if surf_normal.dot(offset_vec) < -EFF_ZERO {
            offset_orientation2 = -1.0;
        }

        // Make a variable radius fillet solver
        // Determine the fillet radius of pOppositeFillet
        let mut uv2 = other_uv;
        let size = uv_domain.size();

        // note: fillets failed here: but test maybe too demanding (1.0e-12), so
        // modified 9/16/04
        if ((uv.y - other_uv.y).abs() - size.y).abs() < 100.0 * EFF_ZERO {
            uv2.x = uv.x;
        } else if ((uv.x - other_uv.x).abs() - size.x).abs() < 100.0 * EFF_ZERO {
            uv2.y = uv.y;
        } else {
            return Err(miss(CornerPatchMiss::OppositeEndsNotAcrossFillet));
        }

        let surf_pnt2 = opposite_fillet.evaluate_point(env.k, uv2)?;
        // SER(Unitize()): a zero vector is SM_ERR_INVALID_INPUT
        let surf_normal2 = opposite_fillet
            .evaluate_normal(env.k, uv2, Side::Left, Side::Left)?
            .unitize()
            .map_err(|_| miss(CornerPatchMiss::OppositeNormalVanished))?;

        // Use sOppositeStart, sSurfNormal, sSurfPnt2 & sSurfNormal2 to derive radius
        let (opposite_rad, angle_span) = fillet_radius(
            opposite_start,
            surf_normal,
            surf_pnt2,
            surf_normal2,
            offset_orientation2,
        )?;

        // Create a temorary center curve
        let mut center_curve = env
            .pseudo
            .brep()
            .edge(opposite_edge)?
            .curve
            .clone()
            .ok_or_else(|| no_curve(OP, opposite_edge, SM_ERR_NULL_POINTER))?;

        // Reverse the curve so it goes along what the fillet goes
        let ivl = center_curve.natural_interval();
        let ivl = center_curve.reverse_parameterization(env.k, &ivl)?;

        // Make sure sStartAxis & sEndAxis follow the curve orientaion (`SER(Unitize())` of
        // the unit axes made above, one by each of the two cross sections: never zero, so
        // the status-ignoring form gives the same vectors)
        start_axis = start_axis.unitize_or_z();
        end_axis = end_axis.unitize_or_z();
        let tangent = |t: f64| -> Result<Vec3> {
            center_curve
                .evaluate(env.k, t, 1, true, true)?
                .get(1)
                .copied()
                .ok_or_else(|| invalid(OP, "evaluation without derivative"))
        };
        if start_axis.dot(tangent(ivl.min())?) < -EFF_ZERO {
            start_axis = -start_axis;
        }
        if end_axis.dot(tangent(ivl.max())?) < -EFF_ZERO {
            end_axis = -end_axis;
        }

        let opposite_fsg_type = env
            .solvers
            .get(opposite_fs)
            .ok_or_else(|| invalid(OP, "fillet solver id not in the solver table"))?
            .fillet_surface_generator()
            .ok_or_else(|| invalid(OP, "fillet solver without surface generator"))?
            .fillet_surface_generator_type();
        let law = if opposite_fsg_type == FilletSurfaceGeneratorType::Linear {
            return Err(miss(CornerPatchMiss::LinearOppositeFillet)); // Not yet handled
        } else {
            corner_fillet_law(start_rad, end_rad, opposite_rad, angle_span)?
        };

        // the temporary solver's identity: past the solver table
        let new_fs_id = FilletSolverId(
            u32::try_from(env.solvers.len()).map_err(|_| invalid(OP, "solver table size"))?,
        );
        let mut new_fs = VariableRadiusFs::from_surfaces(
            env.k,
            env.pseudo,
            new_fs_id,
            tol,
            30.0 * PI / 180.0,
            2.0 * PI / 180.0,
            [
                (orig_surface, SurfaceId::Face(face)),
                (opposite_fillet.clone(), SurfaceId::Free(opposite_fg.0)),
            ],
            [offset_orientation, offset_orientation2],
            center_curve.clone(),
            law,
            false,
        )?;

        new_fs
            .curve_based
            .solver
            .set_fillet_executive(Some(FilletExecutiveRef));
        crate::blend::fillet_solver::curve_blend_sih::inherit_executive_handler(
            &mut new_fs.curve_based.solver,
            env.solvers,
        );
        let fsg = match fsg_type {
            FilletSurfaceGeneratorType::Circular => Some(FilletSurfaceGenerator::circular(
                approx_arcs,
                approx_arc_tol,
                false,
                false,
            )),
            FilletSurfaceGeneratorType::Linear => Some(FilletSurfaceGenerator::Linear),
            FilletSurfaceGeneratorType::BlendCurve => {
                Some(FilletSurfaceGenerator::GnSection(GnSectionFsg::new(
                    if max_continuity > 1 {
                        max_continuity as usize
                    } else {
                        2
                    },
                    thumbweight,
                )))
            }
            FilletSurfaceGeneratorType::Unknown | FilletSurfaceGeneratorType::Conic => None,
        };
        if fsg.is_some() {
            new_fs.curve_based.solver.set_fillet_surface_generator(fsg);
        }

        let new_fg = new_fs.curve_based.solver.first_fillet_geom()?;

        // Create two rails, one is along the pInterpolateEdge, the other one is along
        // the pOppositeFillet but reversed
        let rail0 = env.pseudo.make_fillet_edge(
            Some(interpolate_edge_start_v),
            interpolate_edge_end_v,
            None,
        )?;
        env.pseudo.geom_mut(new_fg)?.set_rail(0, Some(rail0));
        let rail1 = env.pseudo.make_fillet_edge(
            Some(opposite_edge_end_v),
            Some(opposite_edge_start_v),
            None,
        )?;
        env.pseudo.geom_mut(new_fg)?.set_rail(1, Some(rail1));

        // Prepare for computing the fillet
        let interpolate_start_uv = env
            .pseudo
            .fillet_vertex(interpolate_edge_start_v)?
            .original_uv();
        let interpolate_end_uv =
            env.pseudo
                .fillet_vertex(interpolate_edge_end_v.ok_or_else(|| {
                    invalid(OP, "rail-rail interpolating edge without end vertex")
                })?)?
                .original_uv();
        let mut eu0 = primary_eu(env.pseudo, rail0, OP)?;
        let mut eu1 = primary_eu(env.pseudo, rail1, OP)?;
        let ends = [
            (
                interpolate_start_uv,
                other_uv,
                ivl.min(),
                start_arc_center,
                start_axis,
            ),
            (interpolate_end_uv, uv, ivl.max(), end_arc_center, end_axis),
        ];
        for (end, (uv0, uv1, t, center, axis)) in ends.into_iter().enumerate() {
            if end == 1 {
                eu0 = eu1::mate(env.pseudo.brep(), eu0)?
                    .ok_or_else(|| invalid(OP, "rail edge use without mate"))?;
                eu1 = eu1::mate(env.pseudo.brep(), eu1)?
                    .ok_or_else(|| invalid(OP, "rail edge use without mate"))?;
            }
            for eu in [eu0, eu1] {
                let vu = env
                    .pseudo
                    .brep()
                    .edgeuse(eu)?
                    .vertexuse
                    .ok_or_else(|| invalid(OP, "rail edge use without vertex use"))?;
                let tp = env.pseudo.fillet_vertexuse_mut(vu)?.tsect_pnt_mut();
                *tp.uv_pos_mut(SrfIndex::First) = uv0;
                *tp.uv_pos_mut(SrfIndex::Second) = uv1;
                if let Some(d) = tp.user_doubles.first_mut() {
                    *d = t;
                }
                tp.curve_parameter = t;
                *tp.crv_pos_mut() = center;
                *tp.crv_deriv_mut() = axis;
            }
        }

        env.pseudo
            .geom_mut(new_fg)?
            .set_fillet_geom_type(FilletGeomType::CornerFillet);

        // Compute marching direction for solver
        let march_dir = tangent(ivl.min())?;
        // Unable to convert when the re-solve fails (its error is kept as the cause)
        super::p1::re_solved(
            new_fs.re_calc_fillet_geom(
                env.k,
                env.pseudo,
                false,
                Some(march_dir),
                Some(&center_curve),
            ),
            || miss(CornerPatchMiss::VariableRadiusReSolveFailed),
        )?;

        if self.corner_type() == FilletCornerType::NByNConcave {
            // Test if the fillet intersect the corner
            let new_rail_rail_int_crv = env
                .pseudo
                .brep()
                .edge(rail0)?
                .curve
                .clone()
                .ok_or_else(|| invalid(OP, "rail without curve"))?;
            if self.test_rail_rail_interpolation_curve(env.k, env.target, &new_rail_rail_int_crv)? {
                // This curve intersect eith the corner and we may not use the new fillet
                // as the corner surface
                env.pseudo.delete_fillet_edge(rail0)?;
                env.pseudo.delete_fillet_edge(rail1)?;
                // Unable to convert
                return Err(miss(CornerPatchMiss::RailRailCurveCrossesCorner));
            }
        }

        // Not upstream (WR-645):
        // rail 1 replaces the opposite edge, which also bounds the opposite fillet's
        // face, so it must stay on that fillet's surface as the edge did. Refused as
        // the crossing rail-rail curve is above: the corner gets the patch instead. (The
        // opposite fillet's surface is the one read above: nothing since changed the
        // opposite geometry, the re-solve made only its own.)
        let rail1_curve = env
            .pseudo
            .brep()
            .edge(rail1)?
            .curve
            .clone()
            .ok_or_else(|| no_rail_curve(OP, rail1))?;
        if !rail_on_surface(
            env.k,
            &rail1_curve,
            &opposite_fillet,
            &uv_domain,
            10.0 * tol,
        )? {
            env.pseudo.delete_fillet_edge(rail0)?;
            env.pseudo.delete_fillet_edge(rail1)?;
            // Unable to convert
            return Err(miss(CornerPatchMiss::RailLeavesOppositeFillet));
        }

        // Reset all geometry of corresponding edges: retrieve 3d & uv curves from rails,
        // delete them and replace them by new ones
        let interpolate_mate_eu = eu1::mate(
            env.pseudo.brep(),
            primary_eu(env.pseudo, interpolate_edge, OP)?,
        )?
        .ok_or_else(|| invalid(OP, "edge use without mate"))?;

        // save all the UVTrimCurve pointers
        let eu0_uv_trim_curve = env.pseudo.brep().edgeuse(eu0)?.uv_trim_curve.clone();
        let eu1_uv_trim_curve = env.pseudo.brep().edgeuse(eu1)?.uv_trim_curve.clone();

        // clear references to the UVTrimCurve pointers
        for eu in [interpolate_mate_eu, opposite_prim_eu, eu0, eu1] {
            env.pseudo.set_edgeuse_uv_curve(eu, None, false, false)?;
        }

        // Move Rail0->Curve to pInterpolateEdge->Curve (delete pInterpolateEdge->Curve)
        let rail0_curve = env
            .pseudo
            .brep()
            .edge(rail0)?
            .curve
            .clone()
            .ok_or_else(|| no_rail_curve(OP, rail0))?;
        let crv_ivl = rail0_curve.natural_interval();
        set_edge_curve(env.pseudo.brep_mut(), rail0, None)?;
        set_edge_curve(env.pseudo.brep_mut(), interpolate_edge, Some(rail0_curve))?;
        edge::set_interval(env.pseudo.brep_mut(), interpolate_edge, &crv_ivl)?;

        // Move Rail1->Curve to pOppositeEdge->Curve - remember to reverse Curve for
        // Opposite Edge (the curve read above: only rail 0's and the interpolating edge's
        // curves changed since)
        let mut rail1_curve = rail1_curve;
        set_edge_curve(env.pseudo.brep_mut(), rail1, None)?;
        // Similarily, reverse 3d curve
        let crv_ivl = rail1_curve.natural_interval();
        let crv_ivl = rail1_curve.reverse_parameterization(env.k, &crv_ivl)?;
        set_edge_curve(env.pseudo.brep_mut(), opposite_edge, Some(rail1_curve))?;
        edge::set_interval(env.pseudo.brep_mut(), opposite_edge, &crv_ivl)?;

        // move pEU0->UVTrimCurve to pInterpolatedMateEU
        env.pseudo.set_edgeuse_uv_curve(eu0, None, false, false)?;
        env.pseudo
            .set_edgeuse_uv_curve(interpolate_mate_eu, eu0_uv_trim_curve, true, true)?;

        // move pEU1->UVTrimCurve to pOppositePrimEU - remember to reverse UVTrimCurve for
        // Opposite EU
        let mut eu1_uv_trim_curve =
            eu1_uv_trim_curve.ok_or_else(|| invalid(OP, "rail edge use without UV trim curve"))?;
        let uv_crv_ivl = eu1_uv_trim_curve.natural_interval();
        eu1_uv_trim_curve.reverse_parameterization(env.k, &uv_crv_ivl)?;
        env.pseudo.set_edgeuse_uv_curve(eu1, None, false, false)?;
        env.pseudo
            .set_edgeuse_uv_curve(opposite_prim_eu, Some(eu1_uv_trim_curve), true, true)?;

        // set output
        env.pseudo
            .geom(new_fg)?
            .fillet_surface(None)?
            .cloned()
            .ok_or_else(|| invalid(OP, "new fillet geometry without fillet surface"))
    }
}

impl FilletCorner {
    /// `SmFilletCorner::RecordFilletError(eErrorType, pFilletSurface1, pFilletSurface2,
    /// pStartFV, pEndFV, cComment)` into a standalone [`ErrorInfo`] (`NoteFilletError`
    /// -> `GetFilletErrorInfo()->NoteError`).
    pub fn record_fillet_error_in<O: Copy + PartialEq>(
        &self,
        error: &mut ErrorInfo<O>,
        error_type: FilletErrorType,
        filleted_vertex: Option<O>,
        surfaces: [Option<O>; 2],
        fillet_vertices: [Option<O>; 2],
        comment: Option<&str>,
    ) {
        error.note_corner_error(
            error_type,
            self.corner_type(),
            self.status,
            Some(self.kind.name()),
            filleted_vertex,
            surfaces,
            fillet_vertices,
            comment,
        );
    }

    /// `SmFilletCorner::RecordFilletError(eErrorType, pFilletSurface1, pFilletSurface2,
    /// pStartFV, pEndFV, cComment)`: tells the fillet executive about a corner error
    /// (`NoteFilletError` with this corner's type, status and name and its filleted
    /// vertex). The objects are the executive's identities: `filleted_vertex` is the
    /// caller's identity of `m_cpVertex` ([`FilletCorner::vertex`]), `surfaces` and
    /// `fillet_vertices` those of the two fillet surfaces and fillet vertices.
    pub fn record_fillet_error<O: ClassObject + SolutionObject + Ord>(
        &self,
        executive: &mut FilletExecutive<O>,
        error_type: FilletErrorType,
        filleted_vertex: Option<O>,
        surfaces: [Option<O>; 2],
        fillet_vertices: [Option<O>; 2],
        comment: Option<&str>,
    ) {
        // Pass the call along to the FilletExectutive
        self.record_fillet_error_in(
            &mut executive.error,
            error_type,
            filleted_vertex,
            surfaces,
            fillet_vertices,
            comment,
        );
    }
}

/// A miss of the corner's surface step at `op` ([`BlendFailure::CornerPatchNotMade`]), with
/// the miss's status.
#[track_caller]
/// Not upstream (SolidCraft #23136, #35737, #42911): whether the edge left sharp at a corner of
/// two chamfers of opposite convexity is a line, so that the plane through the corner's points
/// holds it; else the corner takes the cone over it. The whole curve is tested
/// ([`Curve::is_linear`], its control points too), not its samples alone, which a narrow bend
/// between them passes: such a bend would lie off the plane. The tolerance is the blend's
/// [`CURVE_TOL`], the one the condition this replaces tested the sharp edge with, so every corner
/// that took the plane before takes it still.
///
/// # Errors
/// Those of the line test.
fn sharp_edge_takes_the_plane(k: &Kernel, curve: &Curve) -> Result<bool> {
    Ok(curve.is_linear(k, CURVE_TOL, false)?.linear)
}

pub(super) fn patch_miss(op: &'static str, miss: CornerPatchMiss) -> SolidError {
    SolidError::blend(op, BlendFailure::CornerPatchNotMade(miss))
}

/// An edge use `eu` of a corner edge or rail without its fillet geometry
/// ([`CornerInput::EdgeUseWithoutFilletGeometry`]), status `status` (the site's).
pub(super) fn no_fillet_geom(op: &'static str, eu: EdgeuseId, status: i32) -> SolidError {
    corner_input(
        op,
        CornerInput::EdgeUseWithoutFilletGeometry,
        Some(EntityRef::Edgeuse(eu)),
        status,
    )
}

/// A cross-section's edge use `eu` spanning no fillet geometry
/// ([`FilletSetUp::CrossSectionGeom`]), status `status` (the site's).
pub(super) fn no_cross_section_geom(op: &'static str, eu: EdgeuseId, status: i32) -> SolidError {
    set_up(
        op,
        FilletSetUp::CrossSectionGeom,
        Some(EntityRef::Edgeuse(eu)),
        status,
    )
}

/// A rail `rail` without its curve ([`FilletSetUp::RailCurve`], `SM_ERR_NULL_POINTER`).
pub(super) fn no_rail_curve(op: &'static str, rail: EdgeId) -> SolidError {
    set_up(
        op,
        FilletSetUp::RailCurve,
        Some(EntityRef::Edge(rail)),
        SM_ERR_NULL_POINTER,
    )
}

/// A corner edge `e` of the pseudo-B-rep without its curve
/// ([`CornerInput::EdgeWithoutCurve`]), status `status` (the site's).
pub(super) fn no_curve(op: &'static str, e: EdgeId, status: i32) -> SolidError {
    corner_input(
        op,
        CornerInput::EdgeWithoutCurve,
        Some(EntityRef::Edge(e)),
        status,
    )
}

/// A face `face` a rail or the corner lies on without its surface
/// ([`BlendFailure::FaceHasNoSurface`] at the face, `SM_ERR_NULL_POINTER`: upstream `NER`).
pub(super) fn no_surface(op: &'static str, face: FaceId) -> SolidError {
    Failure::new(op, BlendFailure::FaceHasNoSurface)
        .with_status(SM_ERR_NULL_POINTER)
        .at(EntityRef::Face(face))
        .into_error()
}

/// The corner vertex `v` without its use at a rail's end
/// ([`FilletSetUp::RailEndVertexUse`], `SM_ERR_NULL_POINTER`).
fn no_rail_end_use(op: &'static str, v: VertexId) -> SolidError {
    set_up(
        op,
        FilletSetUp::RailEndVertexUse,
        Some(EntityRef::Vertex(v)),
        SM_ERR_NULL_POINTER,
    )
}

/// The fillet geometry `fillet_geom` of the edge `e` without its fillet surface
/// ([`BlendFailure::Solver`]: [`SolverFailure::FilletGeomWithoutSurface`] at the edge,
/// `SM_ERR_NULL_POINTER`: upstream `NER`).
pub(super) fn no_fillet_surface(
    op: &'static str,
    fillet_geom: FilletGeomId,
    e: EdgeId,
) -> SolidError {
    Failure::new(
        op,
        BlendFailure::Solver(SolverFailure::FilletGeomWithoutSurface { fillet_geom }),
    )
    .at(EntityRef::Edge(e))
    .into_error()
}

/// A call whose failing status upstream turns into a soft `FALSE` / `SM_ERR` return
/// (`if (SM_SUCCESS != f(..)) return FALSE;`): `None` on failure;
/// [`SolidError::Unported`] and [`SolidError::InvalidInput`] (undefined upstream) still
/// propagate.
fn soft<T>(r: Result<T>) -> Result<Option<T>> {
    match r {
        Ok(v) => Ok(Some(v)),
        Err(e)
            if matches!(
                e,
                SolidError::Unported { .. }
                    | SolidError::Cancelled { .. }
                    | SolidError::OutOfFuel { .. }
                    | SolidError::InvalidInput { .. }
                    | SolidError::PortInvariant { .. }
            ) || e.is_not_certified() =>
        {
            Err(e)
        }
        Err(_) => Ok(None),
    }
}

/// `SM_CAST_PTR(SmBSplineCurve, pCurve)` succeeds: a B-spline or one of the analytic
/// curves derived from it.
pub(super) const fn is_b_spline_kind(c: &Curve) -> bool {
    matches!(
        c.kind(),
        CurveKind::BSpline(_)
            | CurveKind::Line(_)
            | CurveKind::Ellipse(_)
            | CurveKind::Hyperbola(_)
            | CurveKind::Parabola(_)
    )
}

/// `pFilletGeom->GetFilletSolver()` in [`CornerPatchEnv::solvers`] (dereferenced).
fn solver_ref<'e>(
    env: &'e CornerPatchEnv<'_, '_>,
    g: FilletGeomId,
    op: &'static str,
) -> Result<&'e FilletSolver> {
    let i = solver_of_geom(env, g, op)?;
    env.solvers
        .get(i)
        .ok_or_else(|| invalid(op, "fillet solver id not in the solver table"))
}

fn solver_of_geom(
    env: &CornerPatchEnv<'_, '_>,
    g: FilletGeomId,
    op: &'static str,
) -> Result<usize> {
    let si = env
        .pseudo
        .geom(g)?
        .fillet_solver()
        .ok_or_else(|| SolidError::invalid_input(op, "fillet geometry without solver"))?;
    usize::try_from(si.0).map_err(|_| SolidError::invalid_input(op, "fillet solver id"))
}

fn invalid(op: &'static str, reason: &'static str) -> SolidError {
    SolidError::invalid_input(op, reason)
}

/// Not upstream (WR-645): whether `rail` lies on `surface` within `domain`, every one of
/// 9 evenly spaced points of it dropped there within `tol`. A drop that fails counts as
/// off the surface.
///
/// # Errors
///
/// [`SolidError::Unported`] from the evaluations and drops.
fn rail_on_surface(
    k: &Kernel,
    rail: &Curve,
    surface: &Surface,
    domain: &crate::geom::extent2d::Extent2d,
    tol: f64,
) -> Result<bool> {
    use crate::surface::surface::p4::NoObject;
    use crate::surface::surface::p5::DropPointOptions;
    let ivl = rail.natural_interval();
    for i in 0..=8u8 {
        let t = ivl.min() + f64::from(i) / 8.0 * (ivl.max() - ivl.min());
        let gap = rail.evaluate_point(k, t).and_then(|p| {
            surface.drop_point::<NoObject>(k, p, domain, &DropPointOptions::default())
        });
        match gap {
            Ok(drop) if drop.success && drop.gap <= tol => {}
            Err(e) if e.is_unported_or_cancelled() => return Err(e),
            _ => return Ok(false),
        }
    }
    Ok(true)
}

/// `m_vVertices[i]`.
fn vertex_at(vertices: &[VertexId], i: usize, op: &'static str) -> Result<VertexId> {
    vertices
        .get(i)
        .copied()
        .ok_or_else(|| SolidError::invalid_input(op, "vertex index"))
}

/// `SM_CAST_PTR(SmFace, pV->GetPointClassObject())`: the face a fillet vertex is
/// classified on, `None` for another kind or none.
fn point_class_face(pseudo: &FilletBrep, v: VertexId) -> Option<FaceId> {
    match pseudo.fillet_vertex(v).ok()?.point_class_object() {
        Some(EntityRef::Face(f)) => Some(f),
        _ => None,
    }
}

/// The surface of a face of the B-rep being filleted (`GetSurface()`, dereferenced).
fn face_surface<'b>(b: &'b Brep, f: FaceId, op: &'static str) -> Result<&'b Surface> {
    b.face(f)?
        .surface
        .as_ref()
        .ok_or_else(|| SolidError::invalid_input(op, "face without surface"))
}

/// `pEU->GetFilletGeom()`, or its mate's when it has none.
fn edgeuse_or_mate_geom(
    pseudo: &FilletBrep,
    eu: EdgeuseId,
    op: &'static str,
) -> Result<Option<FilletGeomId>> {
    let fg = pseudo.fillet_edgeuse(eu)?.fillet_geom();
    if fg.is_some() {
        return Ok(fg);
    }
    let mate = eu1::mate(pseudo.brep(), eu)?
        .ok_or_else(|| SolidError::invalid_input(op, "edge use without mate"))?;
    Ok(pseudo.fillet_edgeuse(mate)?.fillet_geom())
}

/// `pFilletGeom->GetFilletSolver()` of a fillet geometry (dereferenced).
fn geom_solver(pseudo: &FilletBrep, g: FilletGeomId, op: &'static str) -> Result<FilletSolverId> {
    pseudo
        .geom(g)?
        .fillet_solver()
        .ok_or_else(|| SolidError::invalid_input(op, "fillet geometry without solver"))
}

/// The surface of a rail index (`UVPos(lRailIndex)`).
const fn srf_index(rail_index: usize) -> SrfIndex {
    if rail_index == 0 {
        SrfIndex::First
    } else {
        SrfIndex::Second
    }
}

/// `pCurve->Evaluate(t, 1, TRUE, sPV)` (`SER`): the first derivative.
fn tangent_at(k: &Kernel, curve: &Curve, t: f64, op: &'static str) -> Result<Vec3> {
    curve
        .evaluate(k, t, 1, true, true)?
        .get(1)
        .copied()
        .ok_or_else(|| SolidError::invalid_input(op, "evaluation without derivative"))
}

/// `rTsectPnt.UVPos(0) = rFrom.UVPos(0); rTsectPnt.UVPos(1) = rFrom.UVPos(1)` on the
/// intersection point of vertex use `vu`.
fn copy_uv_pos(pseudo: &mut FilletBrep, vu: VertexuseId, from: &TsectPnt) -> Result<()> {
    let t = pseudo.fillet_vertexuse_mut(vu)?.tsect_pnt_mut();
    *t.uv_pos_mut(SrfIndex::First) = from.uv_pos(SrfIndex::First);
    *t.uv_pos_mut(SrfIndex::Second) = from.uv_pos(SrfIndex::Second);
    Ok(())
}

fn null_deref(reason: &'static str) -> SolidError {
    SolidError::invalid_input(OP_CONCAVE_TOPO, reason)
}

/// `new (m_pPseudoBrep) SmFilletVertex(this)` of type `SM_FV_RAIL_X_EDGEUSE` with its
/// point, original curve parameter and `SM_FIL_PROCESSED` status.
fn new_rail_x_edgeuse_vertex_in(
    k: &Kernel,
    pseudo: &mut FilletBrep,
    corner: Option<FilletCornerId>,
    point: Point3,
    t: f64,
) -> Result<VertexId> {
    let v = pseudo.brep_mut().add_vertex(point)?;
    let mut fv = FilletVertex::new(k, corner);
    fv.set_fillet_vertex_type(FilletVertexType::RailXEdgeuse);
    fv.set_original_t_param(t);
    fv.set_status(FilStatus::Processed);
    pseudo.insert_fillet_vertex(v, fv);
    Ok(v)
}

/// Radius law for [`FilletCorner::make_variable_radius_fillet_with`].
///
/// Not upstream (#30530): `start_rad`, `end_rad` and `opposite_rad` are computed numerically
/// from curve/surface drops (`~1e-14` rounding). When both flanking cross-sections share the
/// same radius `r` within the `1e-8` relative tolerance already used to check each cross
/// section's circularity, [`FilletLaw::bspline_elliptical`] collapses identically to the
/// constant radius `r` for every `outer_radius > r`; returning a constant [`FilletLaw::linear`]
/// whenever `opposite_rad` reaches `r` within `rad_tol` avoids `0 / 0` cancellation and stops
/// rounding at `opposite_rad == r` from flipping mirror-symmetric corners between variable-radius
/// and Coons patches. When the flanking radii differ, `opposite_rad` must clear both by `rad_tol`
/// so both semi-axes of the elliptical law remain non-degenerate.
fn corner_fillet_law(
    start_rad: f64,
    end_rad: f64,
    opposite_rad: f64,
    angle_span: f64,
) -> Result<FilletLaw> {
    let miss = || patch_miss(OP_VAR_RAD, CornerPatchMiss::OppositeRadiusNotLarger);
    if !start_rad.is_finite()
        || !end_rad.is_finite()
        || !opposite_rad.is_finite()
        || start_rad <= 0.0
        || end_rad <= 0.0
    {
        return Err(miss());
    }
    let max_flank = start_rad.max(end_rad);
    let rad_tol = max_flank * 1.0e-8;
    if (start_rad - end_rad).abs() <= rad_tol {
        if opposite_rad + rad_tol < max_flank {
            return Err(miss());
        }
        let r = 0.5 * (start_rad + end_rad);
        Ok(FilletLaw::linear(r, r, None))
    } else {
        if opposite_rad <= max_flank + rad_tol {
            return Err(miss());
        }
        FilletLaw::bspline_elliptical(start_rad, end_rad, opposite_rad, angle_span, 0.0, 0.0, None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::det;

    /// A G^n section certificate that spent its work budget inside a corner's surface
    /// (`make_{variable,constant}_radius_fillet_with`, the analytic corner) is passed on,
    /// never read as a soft FALSE that makes the corner another way.
    #[test]
    fn a_certificate_past_its_budget_passes_the_corner_s_soft_statuses() {
        let e = SolidError::blend(
            "t",
            BlendFailure::NotCertified {
                halvings: 1,
                stations: 2,
            },
        );
        assert_eq!(soft::<()>(Err(e.clone())), Err(e.clone()));
        assert_eq!(soft(Ok(2)), Ok(Some(2)));
        assert_eq!(soft::<()>(Err(SolidError::sm_err("t"))), Ok(None));
    }

    /// A rail's or the corner's face without its surface (the corner sites through
    /// `no_surface`) is the body's [`BlendFailure::FaceHasNoSurface`] at that face, class
    /// invalid input, with the C++ `NER` status `SM_ERR_NULL_POINTER`.
    #[test]
    fn a_corner_face_without_surface_is_face_has_no_surface_at_the_face() {
        let face = FaceId::from_index(4);
        let e = no_surface("blend::fillet_corner::p2", face);
        assert_eq!(e.blend_failure(), Some(&BlendFailure::FaceHasNoSurface));
        assert_eq!(e.kind(), crate::error::ErrorKind::InvalidInput);
        assert_eq!(e.upstream_status(), Some(SM_ERR_NULL_POINTER));
        assert_eq!(e.entity(), Some(EntityRef::Face(face)));
        assert!(!e.is_defect());
    }

    /// A fillet geometry without its fillet surface (the variable-radius corner's primary
    /// and opposite fillets, through `no_fillet_surface`) is the solver's
    /// [`SolverFailure::FilletGeomWithoutSurface`] naming that geometry, at the corner's
    /// edge, class invalid input, with the C++ `NER` status `SM_ERR_NULL_POINTER`.
    #[test]
    fn a_corner_fillet_geometry_without_surface_is_the_solver_failure() {
        let fillet_geom = FilletGeomId(7);
        let edge = EdgeId::from_index(2);
        let e = no_fillet_surface("blend::fillet_corner::p2", fillet_geom, edge);
        assert_eq!(
            e.blend_failure(),
            Some(&BlendFailure::Solver(
                SolverFailure::FilletGeomWithoutSurface { fillet_geom }
            ))
        );
        assert_eq!(e.kind(), crate::error::ErrorKind::InvalidInput);
        assert_eq!(e.upstream_status(), Some(SM_ERR_NULL_POINTER));
        assert_eq!(e.entity(), Some(EntityRef::Edge(edge)));
        assert!(!e.is_defect());
        assert!(e.to_string().contains("has no fillet surface"), "{e}");
    }
    use crate::blend::fillet_corner::p3::FilletCornerKind;
    use crate::curve::line::Line;
    use crate::primitive::api_curves::create_analytic_circle;
    use crate::surface::surface::SurfaceKind;
    use crate::topology::Edgeuse;

    /// A pseudo B-rep with `n` fillet vertices on a circle and `n` curveless fillet edges
    /// joining them in a loop, and a corner of `kind` over them.
    fn loop_corner(kind: FilletCornerKind, n: usize) -> (FilletBrep, FilletCorner) {
        let k = Kernel::default();
        let mut pseudo = FilletBrep::new();
        let mut verts = Vec::new();
        for i in 0..n {
            let a = std::f64::consts::TAU * (i as f64) / (n as f64);
            let v = pseudo
                .brep_mut()
                .add_vertex(Point3::new(det::cos(a), det::sin(a), 0.0))
                .unwrap();
            let mut fv = FilletVertex::new(&k, None);
            fv.set_fillet_vertex_type(FilletVertexType::RailXRail);
            pseudo.insert_fillet_vertex(v, fv);
            verts.push(v);
        }
        let mut c = FilletCorner::new(kind, None, None, None, 1e-3, 0.1);
        for i in 0..n {
            let e = pseudo
                .make_fillet_edge(Some(verts[i]), Some(verts[(i + 1) % n]), None)
                .unwrap();
            c.edges.push(e);
        }
        c.vertices = verts;
        (pseudo, c)
    }

    fn with_env<T>(pseudo: &mut FilletBrep, run: impl FnOnce(&mut CornerEnv<'_>) -> T) -> T {
        let mut k = Kernel::default();
        let mut target = Brep::new();
        let mut exec = FilletExecutiveData::default();
        let mut env = CornerEnv {
            k: &mut k,
            target: &mut target,
            pseudo,
            exec: &mut exec,
            corner: None,
            solvers: &mut [],
            fillet: None,
        };
        run(&mut env)
    }

    /// The corner members `MakeAnalyticCornerSurface` may edit: its vertex and edge
    /// counts, and each fillet edge's type, status and curve (`None`: no curve,
    /// `Some(true)`: a line, `Some(false)`: another kind).
    #[derive(Debug, PartialEq, Eq)]
    struct CornerState {
        vertices: usize,
        edges: usize,
        per_edge: Vec<(FilletEdgeType, FilStatus, Option<bool>)>,
    }

    fn corner_state(pseudo: &FilletBrep, c: &FilletCorner) -> CornerState {
        CornerState {
            vertices: c.vertices.len(),
            edges: c.edges.len(),
            per_edge: c
                .edges
                .iter()
                .map(|&e| {
                    let fe = pseudo.fillet_edge(e).unwrap();
                    let line = pseudo
                        .brep()
                        .edge(e)
                        .unwrap()
                        .curve
                        .as_ref()
                        .map(|c| matches!(c.kind(), CurveKind::Line(_)));
                    (fe.fillet_edge_type(), fe.status(), line)
                })
                .collect(),
        }
    }

    /// The [`loop_corner`] model as a chamfer whose edges are the real lines between
    /// consecutive vertices (three of them make a plane).
    fn line_chamfer_corner(n: usize) -> (FilletBrep, FilletCorner) {
        let (mut pseudo, mut c) = loop_corner(FilletCornerKind::ConvexNByN, n);
        c.chamfer = true;
        for i in 0..n {
            let start = pseudo.vertex_point(c.vertices[i]).unwrap();
            let end = pseudo.vertex_point(c.vertices[(i + 1) % n]).unwrap();
            let curve = Curve::from(Line::from_points(start, end, 3));
            pseudo.brep_mut().edge_mut(c.edges[i]).unwrap().curve = Some(curve);
        }
        (pseudo, c)
    }

    /// The three-line [`line_chamfer_corner`] whose first edge is a rail-rail
    /// interpolating arc (a unit circle) with `original_face`.
    fn arc_chamfer_corner(original_face: Option<FaceId>) -> (FilletBrep, FilletCorner) {
        let k = Kernel::default();
        let (mut pseudo, c) = line_chamfer_corner(3);
        let e = c.edges[0];
        let circle = Curve::from(create_analytic_circle(&k, Point3::ZERO, 1.0).unwrap());
        pseudo.brep_mut().edge_mut(e).unwrap().curve = Some(circle);
        let fe = pseudo.fillet_edge_mut(e).unwrap();
        fe.set_fillet_edge_type(FilletEdgeType::RailRailInterpolation);
        fe.set_original_face(original_face);
        (pseudo, c)
    }

    /// A degree-1 spline along x from 0 to 1 with a narrow bend, up 0.2 at x = 0.5, between the
    /// samples of the sampled line test (at ninths of its parameter): those find a line.
    fn a_line_with_a_narrow_bend() -> Curve {
        use crate::nurbs::b_spline_curve::BSplineCurve;
        use crate::nurbs::math::CPoint;
        let net = [[0.0, 0.0], [0.47, 0.0], [0.5, 0.2], [0.53, 0.0], [1.0, 0.0]]
            .map(|[x, y]| CPoint::from_point(Point3::new(x, y, 0.0)));
        let knots = [0.0, 0.0, 0.47, 0.5, 0.53, 1.0, 1.0];
        Curve::from(BSplineCurve::from_data(3, 4, 6, 1, &net, &knots).unwrap())
    }

    /// #42911: a sharp edge with a narrow bend between the samples takes the cone, not the plane
    /// the samples alone would give it.
    #[test]
    fn a_sharp_edge_bent_between_the_samples_takes_the_cone() {
        let k = Kernel::default();
        let bent = a_line_with_a_narrow_bend();
        assert!(ignored(bent.is_line(&k, 10, 1e-6))
            .unwrap()
            .flatten()
            .is_some());
        assert!(!sharp_edge_takes_the_plane(&k, &bent).unwrap());

        let (mut pseudo, mut c) = loop_corner(FilletCornerKind::ThreeByTwoMixed, 3);
        c.chamfer = true;
        let sharp = c.edges[0];
        pseudo.brep_mut().edge_mut(sharp).unwrap().curve = Some(bent);
        let fe = pseudo.fillet_edge_mut(sharp).unwrap();
        fe.set_fillet_edge_type(FilletEdgeType::OnExtendEdge);
        let apex = pseudo.vertex_point(c.vertices[2]).unwrap();
        let cone = with_env(&mut pseudo, |env| {
            env.with_patch_env(|env| c.cone_over_sharp_edge(env))
        })
        .unwrap()
        .unwrap();
        assert_eq!((cone.0, cone.1), (sharp, apex));
    }

    /// #42911: where a cone corner's surface fails with an upstream status, the failure is
    /// passed on, not read as `FALSE`: that would build the Coons patch, which is not the cone.
    /// The corner's other edges have no curve (`SM_ERR`).
    #[test]
    fn a_cone_corner_s_failure_with_a_status_is_passed_on() {
        let k = Kernel::default();
        let (mut pseudo, mut c) = loop_corner(FilletCornerKind::ThreeByTwoMixed, 3);
        c.chamfer = true;
        let sharp = c.edges[0];
        let circle = Curve::from(create_analytic_circle(&k, Point3::ZERO, 1.0).unwrap());
        pseudo.brep_mut().edge_mut(sharp).unwrap().curve = Some(circle);
        pseudo
            .fillet_edge_mut(sharp)
            .unwrap()
            .set_fillet_edge_type(FilletEdgeType::OnExtendEdge);
        let e = with_env(&mut pseudo, |env| c.make_analytic_corner_surface(env)).unwrap_err();
        assert_eq!(e.upstream_status(), Some(SM_ERR), "{e:?}");
        assert!(c.surfaces.is_empty());

        // the same corner as a round's is read as FALSE, as before
        let (mut pseudo, mut c) = loop_corner(FilletCornerKind::ThreeByTwoMixed, 3);
        let r = with_env(&mut pseudo, |env| c.make_analytic_corner_surface(env));
        assert!(!r.unwrap());
    }

    #[test]
    fn analytic_corner_surface_needs_three_or_four_edges() {
        for n in [2, 5] {
            let (mut pseudo, mut c) = loop_corner(FilletCornerKind::ConvexNByN, n);
            let r = with_env(&mut pseudo, |env| c.make_analytic_corner_surface(env));
            assert!(!r.unwrap());
            assert!(c.surfaces.is_empty());
        }
    }

    /// An edge without curve exits through `SER(SM_ERR)`: no surface is made, so the
    /// result is `FALSE` (upstream reads the status as `TRUE` and skips the Coons
    /// patch) and the corner's state is unchanged (WR-254).
    #[test]
    fn analytic_corner_surface_reads_a_failing_status_as_false() {
        let (mut pseudo, mut c) = loop_corner(FilletCornerKind::ConvexNByN, 3);
        let before = corner_state(&pseudo, &c);
        let r = with_env(&mut pseudo, |env| c.make_analytic_corner_surface(env));
        assert!(!r.unwrap());
        assert!(c.surfaces.is_empty());
        assert_eq!(corner_state(&pseudo, &c), before);

        // the FALSE comes from the SER arm: the inner exit is an upstream status
        let (mut pseudo, mut c) = loop_corner(FilletCornerKind::ConvexNByN, 3);
        let inner = with_env(&mut pseudo, |env| {
            env.with_patch_env(|env| c.analytic_corner_surface(env))
        });
        let e = inner.unwrap_err();
        assert_eq!(e.upstream_status(), Some(SM_ERR), "{e:?}");
        assert!(c.surfaces.is_empty());
    }

    /// A corner edge whose curve has no B-spline form (a composite) is a corner the
    /// analytic surface does not make: the miss names the curve's kind and the failure
    /// names the edge.
    #[test]
    fn analytic_corner_surface_names_the_edge_of_a_curve_without_b_spline_form() {
        use crate::curve::composite_curve::CompositeCurve;
        let (mut pseudo, mut c) = loop_corner(FilletCornerKind::ConvexNByN, 3);
        let edge = c.edges[0];
        pseudo.brep_mut().edge_mut(edge).unwrap().curve = Some(Curve::from(CompositeCurve::new(3)));
        let e = with_env(&mut pseudo, |env| {
            env.with_patch_env(|env| c.analytic_corner_surface(env))
        })
        .unwrap_err();
        assert_eq!(
            e.blend_failure(),
            Some(&BlendFailure::CornerPatchNotMade(
                CornerPatchMiss::CurveNotBSpline { kind: "composite" }
            )),
            "{e:?}"
        );
        assert_eq!(e.entity(), Some(EntityRef::Edge(edge)), "{e:?}");
        assert_eq!(e.upstream_status(), Some(SM_ERR), "{e:?}");
        assert!(c.surfaces.is_empty());
    }

    /// The 3x2 corner patch reads a corner and a pseudo-B-rep a caller builds (pub
    /// `FilletCorner::edges`, `FilletBrep::make_fillet_edge`, `set_fillet_edge_type`), so
    /// four edges without its on-edge or on-extended-edge edge, or with the two not
    /// meeting at an on-vertex vertex, are the caller's invalid input, with the statuses
    /// upstream gives them (`SM_ERR_NULL_POINTER`; `SM_ERR`).
    #[test]
    fn corner_patch_3x2_refuses_a_caller_s_four_edges_as_invalid_input() {
        use crate::error::ErrorKind;
        let types = |ends: [FilletEdgeType; 4]| {
            let (mut pseudo, mut c) = loop_corner(FilletCornerKind::ThreeByTwoMixed, 4);
            for (&e, t) in c.edges.iter().zip(ends) {
                pseudo.fillet_edge_mut(e).unwrap().set_fillet_edge_type(t);
            }
            let r = with_env(&mut pseudo, |env| c.create_corner_patch_3x2(env));
            (r.unwrap_err(), c)
        };
        let ext = FilletEdgeType::RailExtension;
        for (ends, input, status) in [
            (
                [ext; 4],
                CornerInput::MixedCornerWithoutOnEdgeEdge,
                SM_ERR_NULL_POINTER,
            ),
            (
                [FilletEdgeType::OnEdge, ext, ext, ext],
                CornerInput::MixedCornerWithoutOnExtendedEdgeEdge,
                SM_ERR_NULL_POINTER,
            ),
        ] {
            let (e, _) = types(ends);
            assert_eq!(
                e.blend_failure(),
                Some(&BlendFailure::CornerInputInvalid {
                    input,
                    entity: None
                }),
                "{e:?}"
            );
            assert_eq!(e.kind(), ErrorKind::InvalidInput, "{e:?}");
            assert!(!e.is_defect(), "{e:?}");
            assert_eq!(e.upstream_status(), Some(status), "{e:?}");
        }
        // both edges there, but the on-edge edge starts at a rail-cross-rail vertex, not
        // an on-vertex one
        let (e, c) = types([
            FilletEdgeType::OnEdge,
            ext,
            FilletEdgeType::OnExtendEdge,
            ext,
        ]);
        let at = EntityRef::Vertex(c.vertices[0]);
        assert_eq!(
            e.blend_failure(),
            Some(&BlendFailure::CornerInputInvalid {
                input: CornerInput::MixedCornerEdgesDoNotMeet,
                entity: Some(at),
            }),
            "{e:?}"
        );
        assert_eq!(e.entity(), Some(at));
        assert_eq!(e.kind(), ErrorKind::InvalidInput, "{e:?}");
        assert_eq!(e.upstream_status(), Some(SM_ERR), "{e:?}");
    }

    /// After a failing analytic exit, `CreateCornerPatch` goes on to the Coons patch
    /// (WR-254), which needs every side's 3D curve. The exits here leave a side
    /// without one (an edge with no curve; a chamfer's arc whose curve was deleted to be
    /// recomputed), so the patch refuses with `SM_ERR_NULL_POINTER` where upstream
    /// reported success with no surface and no face.
    #[test]
    fn corner_patch_after_a_failing_analytic_exit_refuses_without_a_boundary_curve() {
        use crate::error::blend::BlendFailure;
        let arc_chamfer = || arc_chamfer_corner(None);

        // the chamfer's exit: NER on the missing original face, after the arc's curve
        // was deleted
        let (mut pseudo, mut c) = arc_chamfer();
        let inner = with_env(&mut pseudo, |env| {
            env.with_patch_env(|env| c.analytic_corner_surface(env))
        });
        let e = inner.unwrap_err();
        assert_eq!(
            e.blend_failure(),
            Some(&BlendFailure::FilletSetUpInvalid(FilletSetUp::OriginalFace)),
            "{e:?}"
        );
        assert_eq!(e.entity(), Some(EntityRef::Edge(c.edges[0])), "{e:?}");
        assert_eq!(e.kind(), crate::error::ErrorKind::InvalidInput, "{e:?}");
        assert_eq!(e.upstream_status(), Some(SM_ERR_NULL_POINTER));
        assert!(pseudo.brep().edge(c.edges[0]).unwrap().curve.is_none());

        for (name, (mut pseudo, mut c)) in [
            ("curveless", loop_corner(FilletCornerKind::ConvexNByN, 3)),
            ("arc chamfer", arc_chamfer()),
        ] {
            c.extended_surface_patch = false;
            let r = with_env(&mut pseudo, |env| c.create_corner_patch_default(env));
            let e = r.unwrap_err();
            assert!(
                matches!(
                    e.blend_failure(),
                    Some(BlendFailure::CornerInputInvalid {
                        input: CornerInput::EdgeWithoutCurve,
                        entity: Some(EntityRef::Edge(_)),
                    })
                ),
                "{name}: {e:?}"
            );
            assert_eq!(e.kind(), crate::error::ErrorKind::InvalidInput, "{name}");
            assert!(!e.is_defect(), "{name}");
            assert_eq!(e.upstream_status(), Some(SM_ERR_NULL_POINTER), "{name}");
            assert!(c.surfaces.is_empty(), "{name}");
            assert!(c.surface_faces.is_empty(), "{name}");
        }
    }

    #[test]
    fn analytic_corner_surface_skips_cubic_rail_rail_interpolation() {
        // (the first edge: an edge without curve before it would exit through SER)
        let (mut pseudo, mut c) = loop_corner(FilletCornerKind::ConvexNByN, 4);
        let e = c.edges[0];
        let fe = pseudo.fillet_edge_mut(e).unwrap();
        fe.set_fillet_edge_type(FilletEdgeType::RailRailInterpolation);
        fe.set_status(FilStatus::CubicRailRailInterpolate);
        let r = with_env(&mut pseudo, |env| c.make_analytic_corner_surface(env));
        assert!(!r.unwrap());
    }

    /// The corner's genuine `FALSE` controls (two or five edges, a cubic rail-rail
    /// interpolation) stay `FALSE`, with no surface and the corner's state unchanged.
    #[test]
    fn analytic_corner_surface_keeps_the_false_controls() {
        for n in [2, 5] {
            let (mut pseudo, mut c) = loop_corner(FilletCornerKind::ConvexNByN, n);
            let before = corner_state(&pseudo, &c);
            let r = with_env(&mut pseudo, |env| c.make_analytic_corner_surface(env));
            assert!(!r.unwrap(), "{n} edges");
            assert!(c.surfaces.is_empty());
            assert_eq!(corner_state(&pseudo, &c), before);
        }

        let (mut pseudo, mut c) = loop_corner(FilletCornerKind::ConvexNByN, 4);
        let e = c.edges[0];
        let fe = pseudo.fillet_edge_mut(e).unwrap();
        fe.set_fillet_edge_type(FilletEdgeType::RailRailInterpolation);
        fe.set_status(FilStatus::CubicRailRailInterpolate);
        let r = with_env(&mut pseudo, |env| c.make_analytic_corner_surface(env));
        assert!(!r.unwrap(), "cubic rail-rail");
        assert!(c.surfaces.is_empty());
    }

    /// Only the upstream-status exits read as `FALSE`: a non-linear chamfer edge
    /// without fillet geometry still reaches the port's null-dereference
    /// `InvalidInput`.
    #[test]
    fn analytic_corner_surface_keeps_invalid_input() {
        let k = Kernel::default();
        let (mut pseudo, mut c) = line_chamfer_corner(3);
        let e = c.edges[0];
        let circle = Curve::from(create_analytic_circle(&k, Point3::ZERO, 1.0).unwrap());
        pseudo.brep_mut().edge_mut(e).unwrap().curve = Some(circle);
        let r = with_env(&mut pseudo, |env| c.make_analytic_corner_surface(env));
        assert!(matches!(r, Err(SolidError::InvalidInput { .. })), "{r:?}");
    }

    /// An exit no upstream status stands for is passed on, never read as a made
    /// surface: here the chamfer's arc names an original face the target does not have
    /// (`NotFound`), after its curve was deleted to be recomputed. Read as `TRUE`, the
    /// corner skipped the Coons patch and reported success with no surface and no face.
    #[test]
    fn analytic_corner_surface_passes_on_an_exit_without_upstream_status() {
        let missing_face = FaceId::from_index(u32::MAX);
        let is_missing_face = |e: &SolidError| match e {
            SolidError::NotFound { entity, .. } => *entity == EntityRef::Face(missing_face),
            _ => false,
        };

        let (mut pseudo, mut c) = arc_chamfer_corner(Some(missing_face));
        let r = with_env(&mut pseudo, |env| c.make_analytic_corner_surface(env));
        let e = r.unwrap_err();
        assert!(is_missing_face(&e), "{e:?}");
        assert_eq!(e.upstream_status(), None, "{e:?}");
        assert!(c.surfaces.is_empty());
        assert!(pseudo.brep().edge(c.edges[0]).unwrap().curve.is_none());

        // the corner patch passes it on too, with no surface and no face
        let (mut pseudo, mut c) = arc_chamfer_corner(Some(missing_face));
        c.extended_surface_patch = false;
        let r = with_env(&mut pseudo, |env| c.create_corner_patch_default(env));
        let e = r.unwrap_err();
        assert!(is_missing_face(&e), "{e:?}");
        assert!(c.surfaces.is_empty());
        assert!(c.surface_faces.is_empty());
    }

    /// A chamfer of three real lines makes one surface, reported `TRUE`, that lies in
    /// the plane through the corner's three vertices (closed form: the signed distance
    /// of each evaluated point from that plane), with the corner's state unchanged.
    #[test]
    fn analytic_corner_surface_makes_the_chamfer_plane() {
        let (mut pseudo, mut c) = line_chamfer_corner(3);
        let before = corner_state(&pseudo, &c);
        let p: Vec<Point3> = (0..3)
            .map(|i| pseudo.vertex_point(c.vertices[i]).unwrap())
            .collect();
        let r = with_env(&mut pseudo, |env| c.make_analytic_corner_surface(env));
        assert!(r.unwrap());
        assert_eq!(c.surfaces.len(), 1);
        assert_eq!(corner_state(&pseudo, &c), before);

        let s = &c.surfaces[0];
        assert!(matches!(s.kind(), SurfaceKind::Plane(_)), "{:?}", s.kind());
        let n = (p[1] - p[0]).cross(p[2] - p[0]);
        let n_len = n.length();
        assert!(n_len > 0.0);
        let scale = p
            .iter()
            .map(|q| (*q - Point3::ZERO).length())
            .fold(1.0, f64::max);
        let k = Kernel::default();
        for uv in [
            Point2::new(0.0, 0.0),
            Point2::new(0.3, 0.7),
            Point2::new(-0.4, 0.2),
        ] {
            let q = s.evaluate_point(&k, uv).unwrap();
            let dist = (q - p[0]).dot(n) / n_len;
            assert!(
                dist.abs() <= 1e-12 * scale,
                "{uv:?}: {q:?} is {dist} off the plane"
            );
        }
    }

    #[test]
    fn variable_radius_fillet_needs_four_edges_and_an_interpolation() {
        let (mut pseudo, mut c) = loop_corner(FilletCornerKind::ConvexNByN, 3);
        let e = with_env(&mut pseudo, |env| c.make_variable_radius_fillet(env)).unwrap_err();
        assert_eq!(
            e.blend_failure(),
            Some(&BlendFailure::CornerPatchNotMade(
                CornerPatchMiss::VariableRadiusNotFourSides
            )),
            "{e:?}"
        );
        assert_eq!(e.upstream_status(), Some(SM_ERR));
        assert_eq!(e.kind(), crate::error::ErrorKind::Unsupported, "{e:?}");
        // four edges, none a rail-rail interpolation
        let (mut pseudo, mut c) = loop_corner(FilletCornerKind::ConvexNByN, 4);
        let e = with_env(&mut pseudo, |env| c.make_variable_radius_fillet(env)).unwrap_err();
        assert_eq!(
            e.blend_failure(),
            Some(&BlendFailure::CornerPatchNotMade(
                CornerPatchMiss::VariableRadiusWithoutInterpolation
            )),
            "{e:?}"
        );
        assert_eq!(e.upstream_status(), Some(SM_ERR));
    }

    /// A variable-radius conversion whose re-solve fails is reported as the failure
    /// `unable` builds (here the conversion's named miss: operation, cause, status), keeping
    /// the re-solve's error as its cause, which decides whether it is a defect or a refusal
    /// (#13790).
    #[test]
    fn a_failed_variable_radius_re_solve_keeps_its_error() {
        use crate::blend::fillet_executive::NoRoomReason;
        let miss = BlendFailure::CornerPatchNotMade(CornerPatchMiss::VariableRadiusReSolveFailed);
        for cause in [
            SolidError::blend(
                "re-solve",
                BlendFailure::NoRoom(NoRoomReason::BallDoesNotFit),
            ),
            SolidError::blend("re-solve", BlendFailure::StageFailed),
            SolidError::sm_err("re-solve"),
        ] {
            let unable = || patch_miss(OP_VAR_RAD, CornerPatchMiss::VariableRadiusReSolveFailed);
            let e = super::super::p1::re_solved(Err(cause.clone()), unable).unwrap_err();
            assert_eq!(e.operation(), OP_VAR_RAD, "{e:?}");
            assert_eq!(e.blend_failure(), Some(&miss), "{e:?}");
            assert_eq!(e.sm_status(), Some(SM_ERR), "{e:?}");
            assert_eq!(e.kind(), crate::error::ErrorKind::Failed, "{e:?}");
            assert_eq!(e.cause(), Some(&cause), "{e:?}");
            assert_eq!(
                e.to_string(),
                format!("{OP_VAR_RAD}: failed: VariableRadiusReSolveFailed; caused by {cause}")
            );
            assert_eq!(e.is_defect(), cause.is_defect(), "{e:?}");
            assert_eq!(e.is_refusal(), cause.is_refusal(), "{e:?}");
        }
    }

    #[test]
    fn convex_nxn_topology_leaves_larger_corners_and_rejects_other_vertices() {
        let (mut pseudo, mut c) = loop_corner(FilletCornerKind::ConvexNByN, 4);
        with_env(&mut pseudo, |env| c.adjust_topology_convex_nxn(env)).unwrap();
        assert_eq!((c.vertices.len(), c.edges.len()), (4, 4));
        assert!(!c.topology_adjusted);

        let (mut pseudo, mut c) = loop_corner(FilletCornerKind::ConvexNByN, 3);
        pseudo
            .fillet_vertex_mut(c.vertices[1])
            .unwrap()
            .set_fillet_vertex_type(FilletVertexType::Mate);
        let e = with_env(&mut pseudo, |env| c.adjust_topology_convex_nxn(env)).unwrap_err();
        // the first vertex is rail-rail but the caller set it on no face
        assert_eq!(
            e.blend_failure(),
            Some(&BlendFailure::FilletSetUpInvalid(
                FilletSetUp::PointClassFace
            )),
            "{e:?}"
        );
        assert_eq!(e.entity(), Some(EntityRef::Vertex(c.vertices[0])));
        assert_eq!(e.kind(), crate::error::ErrorKind::InvalidInput, "{e:?}");
        assert!(!e.is_defect(), "{e:?}");
        assert_eq!(e.upstream_status(), Some(SM_ERR_NULL_POINTER));
    }

    /// Three `SM_FV_RAIL_X_RAIL` vertices on faces with no cross sections: no candidate
    /// (the `SM_UNDEF_DOUBLE` iso-edge estimates have equal lengths and no distance).
    #[test]
    fn convex_nxn_topology_without_cross_sections_is_unchanged() {
        let (mut pseudo, mut c) = loop_corner(FilletCornerKind::ConcaveNByN, 3);
        for &v in &c.vertices {
            pseudo.fillet_vertex_mut(v).unwrap().set_point_class(
                PointClassType::Face,
                Some(EntityRef::Face(FaceId::from_index(0))),
            );
        }
        with_env(&mut pseudo, |env| c.adjust_topology_convex_nxn(env)).unwrap();
        assert_eq!((c.vertices.len(), c.edges.len()), (3, 3));
        assert!(!c.topology_adjusted);
    }

    #[test]
    fn empty_edge_use_list_is_invalid_input() {
        let k = Kernel::default();
        let mut b = Brep::new();
        let v = VertexId::from_index(0);
        let r = find_concave_edgeuses(&k, &mut b, v, &[]);
        assert!(matches!(r, Err(SolidError::InvalidInput { .. })));
    }

    /// The difftest refusal arm: a pair edge use without edge (so without radial) is the
    /// `InvalidInput` of a null dereference upstream, which the runner reports as `refused`.
    #[test]
    fn edge_use_without_edge_is_invalid_input() {
        let k = Kernel::default();
        let mut b = Brep::new();
        let eu = b.add_edgeuse_record(Edgeuse::default()).unwrap();
        let v = VertexId::from_index(0);
        let r = find_concave_edgeuses(&k, &mut b, v, &[eu]);
        assert!(matches!(r, Err(SolidError::InvalidInput { .. })), "{r:?}");
    }

    /// #30530: when both flanking cross-sections share radius `r` and `opposite_rad` matches `r`
    /// within floating-point rounding (`±1e-14`), `corner_fillet_law` returns a constant `r`
    /// linear law regardless of sign of `opposite_rad - r`; when `opposite_rad` is genuinely
    /// smaller, or when flanking radii differ and `opposite_rad` sits at `max(start, end)`,
    /// it returns `OppositeRadiusNotLarger`.
    #[test]
    fn corner_fillet_law_handles_equal_radii_without_rounding_flip() {
        use crate::geom::extent1d::Extent1d;
        let r = 0.9_f64;
        let ivl = Extent1d::from_min_max(0.0, 1.0);
        for opp in [r - 6.66e-16, r, r + 1.99e-14, 1.5] {
            let mut law = corner_fillet_law(r, r, opp, PI / 2.0).unwrap();
            for t in [0.0, 0.25, 0.5, 0.75, 1.0] {
                let v = law.evaluate(t, &ivl, false).unwrap();
                assert!((v[0] - r).abs() < 1e-12, "opp={opp} t={t}: got {}", v[0]);
            }
        }
        // Genuinely smaller opposite radius is refused.
        let err = corner_fillet_law(r, r, 0.5, PI / 2.0).unwrap_err();
        assert_eq!(
            err.blend_failure(),
            Some(&BlendFailure::CornerPatchNotMade(
                CornerPatchMiss::OppositeRadiusNotLarger
            ))
        );
        // Unequal flanking radii with opposite_rad sitting at max(start, end) ± rounding is refused
        // instead of producing a degenerate zero-axis ellipse.
        for opp in [0.9 - 1e-14, 0.9, 0.9 + 1e-14] {
            let err = corner_fillet_law(0.5, 0.9, opp, PI / 2.0).unwrap_err();
            assert_eq!(
                err.blend_failure(),
                Some(&BlendFailure::CornerPatchNotMade(
                    CornerPatchMiss::OppositeRadiusNotLarger
                ))
            );
        }
        // Unequal flanking radii with strictly larger opposite radius uses the elliptical blend.
        let mut law = corner_fillet_law(0.5, 0.9, 1.5, PI / 2.0).unwrap();
        let v0 = law.evaluate(0.0, &ivl, false).unwrap();
        let v1 = law.evaluate(1.0, &ivl, false).unwrap();
        assert!((v0[0] - 0.5).abs() < 1e-6, "start {}", v0[0]);
        assert!((v1[0] - 0.9).abs() < 1e-6, "end {}", v1[0]);
    }
}
