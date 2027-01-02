//! Fillet geometry, part 1: the fillet vertex use, fillet vertex, fillet edge use,
//! fillet edge, fillet geometry and pseudo B-rep records with their accessors, and the
//! static helpers of `SmFilletGeom.cpp` (surface point drops, two-point surface/surface
//! intersection, seam handling, end-point/tangent interpolation, capping, rail/B-rep
//! edge matching, fillet-surface boundary repair).
//!
//! Upstream: `source/SMLib/inc/SmFilletGeom.h`, `source/SMLib/src/SmFilletGeom.cpp`.
//!
//! | Rust                                            | Upstream                                   |
//! |-------------------------------------------------|--------------------------------------------|
//! | [`FilletErrorType`], [`FilletCornerType`], [`FilStatus`], [`FilletVertexType`], [`BoundaryTrimmingType`], [`FilletEdgeType`], [`FilletGeomType`] | the enums of `SmFilletGeom.h` |
//! | [`FilletBrep`]                                  | `SmFilletBrep` (`SmFilletBrep()` CO-PORTED from `blend.fillet_geom_p6`; `~SmFilletBrep` is `Drop`) |
//! | [`FilletBrep::add_edge`], [`FilletBrep::remove_edge`] | `SmFilletBrep::AddEdge`, `RemoveEdge`  |
//! | [`CornerLookup`]                                | a vertex's / edge's `GetFilletCorner()` dereferenced (the executive's `m_vFilletCorners`, or the running corner's `this`) and the executive's `m_vExtendedSurfacesMap` |
//! | [`FilletVertexuse`], [`FilletVertexuse::new`]   | `SmFilletVertexuse` members, `SmFilletVertexuse()` (`~SmFilletVertexuse` is `Drop`) |
//! | [`FilletVertexuse::tsect_pnt`], [`FilletVertexuse::tsect_pnt_mut`], [`FilletVertexuse::uv_point`], [`FilletVertexuse::set_uv_point`], [`FilletVertexuse::set_tsect_pnt`] | `GetTsectPnt`, `GetUVPoint`, `SetUVPoint`, `SetTsectPnt` |
//! | [`FilletBrep::set_vertexuse_property`]          | `SmFilletVertexuse::SetProperty`           |
//! | [`fillet_vertexuse_is_kind_of`], [`FILLET_VERTEXUSE_TYPE`], [`FILLET_VERTEXUSE_CLASS_STRING`], [`FILLET_VERTEXUSE_TYPE_STRING`] | `SmFilletVertexuse::IsKindOf`, `GetType`, `GetClassString`, `GetTypeString` |
//! | [`FilletVertex`], [`FilletVertex::new`]         | `SmFilletVertex` members, `SmFilletVertex(SmFilletCorner*)` (CO-PORTED from `blend.fillet_geom_p2`) |
//! | [`FilletBrep::delete_fillet_vertex`]            | `SmFilletVertex::~SmFilletVertex`          |
//! | [`FilletVertex::copy_point_class`], [`FilletVertex::mate`], [`FilletVertex::status`], [`FilletVertex::point_classification`], [`FilletVertex::point_classification_mut`], [`FilletVertex::original_t_param`], [`FilletVertex::original_uv`], [`FilletVertex::point_class`], [`FilletVertex::point_class_object`], [`FilletVertex::fillet_corner`], [`FilletVertex::fillet_vertex_type`], [`FilletVertex::is_processed`] | `CopyPointClass`, `GetMate`, `GetStatus`, `GetPointClassification`, `GetOriginalTParam`, `GetOriginalUV`, `GetPointClass`, `GetPointClassObject`, `GetFilletCorner`, `GetFilletVertexType`, `IsProcessed` |
//! | [`FilletBrep::vertex_point`]                    | `SmFilletVertex::GetPoint`                 |
//! | [`FilletVertex::set_mate`], [`FilletVertex::set_status`], [`FilletVertex::set_fillet_corner`], [`FilletVertex::set_fillet_vertex_type`], [`FilletVertex::set_original_t_param`], [`FilletVertex::set_original_uv`], [`FilletVertex::set_point_class`] | `SetMate`, `SetStatus`, `SetFilletCorner`, `SetFilletVertexType`, `SetOriginalTParam`, `SetOriginalUV`, `SetPointClass` |
//! | [`FilletBrep::calc_vert_on_vert`]               | `SmFilletVertex::CalcVertOnVert`           |
//! | [`FilletBrep::calc_cliff_rail_int_edge`]        | `SmFilletVertex::CalcCliffRailIntEdge`     |
//! | [`FilletBrep::update_split_face`]               | `SmFilletVertex::UpdateSplitFace`          |
//! | [`FilletBrep::vertex_fillet_geoms`]             | `SmFilletVertex::GetFilletGeoms`           |
//! | [`FilletBrep::vu_at_rail_end`]                  | `SmFilletVertex::GetVUAtRailEnd`           |
//! | [`fillet_vertex_is_kind_of`], [`FILLET_VERTEX_TYPE`], [`FILLET_VERTEX_CLASS_STRING`], [`FILLET_VERTEX_TYPE_STRING`] | `SmFilletVertex::IsKindOf`, `GetType`, `GetClassString`, `GetTypeString` |
//! | [`FilletEdgeuse`], [`FilletBrep::new_fillet_edgeuse`] | `SmFilletEdgeuse` members, `SmFilletEdgeuse(SmFilletBrep*)` (`~SmFilletEdgeuse` is `Drop`) |
//! | [`FilletEdgeuse::fillet_geom`], [`FilletBrep::set_edgeuse_fillet_geom`], [`FilletBrep::set_edgeuse_fillet_vertexuse`], [`FilletBrep::set_edgeuse_uv_curve`] | `GetFilletGeom`, `SetFilletGeom`, `SetFilletVertexuse`, `SetUVCurve` |
//! | [`fillet_edgeuse_is_kind_of`], [`FILLET_EDGEUSE_TYPE`], [`FILLET_EDGEUSE_CLASS_STRING`], [`FILLET_EDGEUSE_TYPE_STRING`] | `SmFilletEdgeuse::IsKindOf`, `GetType`, `GetClassString`, `GetTypeString` |
//! | [`FilletEdge`], [`FilletBrep::new_fillet_edge`] | `SmFilletEdge` members, `SmFilletEdge(SmFilletBrep*, SmFilletCorner*)` (CO-PORTED from `blend.fillet_geom_p2`) |
//! | [`FilletBrep::delete_fillet_edge`]              | `SmFilletEdge::~SmFilletEdge`              |
//! | [`FilletEdge::curve_class`], [`FilletEdge::fillet_brep_edge`], [`FilletEdge::fillet_brep_edges`], [`FilletEdge::fillet_corner`], [`FilletEdge::fillet_edge_type`], [`FilletEdge::name`], [`FilletEdge::original_edge`], [`FilletEdge::original_face`], [`FilletEdge::split_faces`], [`FilletEdge::status`] | `GetCurveClass`, `GetFilletBrepEdge`, `GetFilletBrepEdges`, `GetFilletCorner`, `GetFilletEdgeType`, `GetName`, `GetOriginalEdge`, `GetOriginalFace`, `GetSplitFaces`, `GetStatus` |
//! | [`FilletBrep::original_uv_curve`]               | `SmFilletEdge::GetOriginalUVCurve`         |
//! | [`FilletEdge::set_curve_class`], [`FilletEdge::set_fillet_edge_type`], [`FilletEdge::set_fillet_corner`], [`FilletEdge::set_original_edge`], [`FilletEdge::set_original_face`], [`FilletEdge::add_split_face`], [`FilletEdge::set_status`] | `SetCurveClass`, `SetFilletEdgeType`, `SetFilletCorner`, `SetOriginalEdge`, `SetOriginalFace`, `AddSplitFace`, `SetStatus` |
//! | [`FilletEdge::clear_fillet_brep_edges`]         | `SmFilletEdge::ClearFilletBrepEdges`       |
//! | [`FilletBrep::find_fillet_brep_edge`]           | `SmFilletEdge::FindFilletBrepEdge`         |
//! | [`fillet_edge_is_kind_of`], [`FILLET_EDGE_TYPE`], [`FILLET_EDGE_CLASS_STRING`], [`FILLET_EDGE_TYPE_STRING`] | `SmFilletEdge::IsKindOf`, `GetType`, `GetClassString`, `GetTypeString` |
//! | [`FilletGeom`], [`FilletGeom::new`]             | `SmFilletGeom` members, `SmFilletGeom(SmFilletSolver*, SmFilletGeomType)` (CO-PORTED from `blend.fillet_geom_p5`) |
//! | [`FilletGeom::add_referenced_fillet_edgeuse`], [`FilletGeom::add_side_fillet_edgeuse`] | `AddReferencedFilletEdgeuse`, `AddSideFilletEdgeuse` |
//! | [`FilletGeom::fillet_geom_type`], [`FilletGeom::fillet_solver`], [`FilletGeom::status`], [`FilletGeom::split_flag`], [`FilletGeom::fillet_edges`], [`FilletGeom::center_line_curve`], [`FilletGeom::center_line_geometry`], [`FilletGeom::fillet_surface`], [`FilletGeom::rail`] | `GetFilletGeomType`, `GetFilletSolver`, `GetStatus`, `GetSplitFlag`, `GetFilletEdges`, `GetCenterLineCurve`, `GetFilletSurface`, `GetRail` |
//! | [`FilletGeom::offset_surface`], [`FilletGeom::set_offset_surface`] | `GetOffsetSurface`, `SetOffsetSurface` |
//! | [`FilletSurfaceOwner`], [`FilletSurfaceStorage`] | the B-rep owning `m_pFilletSurface` once `MakeFaceBrep` transferred it to a face |
//! | [`FilletBrep::rail_vertexuse`]                  | `SmFilletGeom::GetRailVertexuse`           |
//! | [`FilletGeom::set_fillet_surface`], [`FilletGeom::set_fillet_geom_type`], [`FilletGeom::set_rail`] | `SetFilletSurface`, `SetFilletGeomType`, `SetRail` |
//! | [`FilletBrep::trim_geom`]                       | `SmFilletGeom::Trim`                       |
//! | [`evaluate_mate`]                               | `sm_EvaluateMate`                          |
//! | [`surface_drop_point`]                          | `sm_SurfaceDropPoint`                      |
//! | [`two_pnts_intersection`]                       | `sm_TwoPntsIntersection`                   |
//! | [`SurfaceHandle`] (private `CliffHandle` for `CalcCliffRailIntEdge`) | the surface object `SmSolution` names in a surface point solve |
//! | [`find_stepoff_uv`]                             | `sm_FindStepoffUV`                         |
//! | [`classify_face_point`]                         | `sm_ClassifyFacePoint`                     |
//! | [`interpolate_endpts_and_tangents`]             | `sm_InterpolateEndptsAndTangents`          |
//! | [`adjust_uv_on_seam`]                           | `sm_AdjustUVOnSeam`                        |
//! | [`create_cubic_rail_rail_interpolant`]          | `sm_CreateCubicRailRailInterpolant`        |
//! | [`cleanup_noise`], [`clean_up_noise`]           | `sm_CleanupNoise`, `smos_CleanUpNoise` (`SmMath.cpp`, no owning unit) |
//! | [`examine_n_fix_fillet_geoms`], [`examine_n_fix_fillet_geoms_with_solvers`] | `sm_ExamineNFixFilletGeoms` |
//! | [`join_verts_by_capping`]                       | `JoinVertsByCapping`                       |
//! | [`check_seam_out`], [`check_seam_on`]           | `sm_CheckSeamOut`, `sm_CheckSeamOn`        |
//! | [`is_order_correct`]                            | `sm_IsOrderCorrect`                        |
//! | [`set_surface_closure`]                         | `sm_SetSurfaceClosure`                     |
//!
//! Deviations:
//! - **Failures (#15034).** A step that fails here through the kernel's fault (an
//!   object or record the kernel built that is not there, a closest-point solve over a
//!   bounded domain that found nothing, two adjacent fillet surfaces that both need
//!   adjusting) is a [`BlendFailure::Defect`] whose reason (one of the named `const`s at
//!   the end of the file) says why, built where it happens (its origin is that file and
//!   line) and keeping upstream's status for the goldens: `SM_ERR_NULL_POINTER` for a
//!   `NER`, `SM_ERR` otherwise. A surface cache the point drop cannot build keeps the
//!   cache's error as its cause. A search that can find nothing on valid geometry is a
//!   named cause: a fillet surface that does not cross the cliff edge's curve
//!   ([`BlendFailure::CliffSurfaceMissesEdge`]), a fillet edge that matches no edge of the
//!   fillet B-rep ([`BlendFailure::FilletEdgeMatchesNoBrepEdge`]), two rails whose crossing
//!   the local solve did not find ([`BlendFailure::RailCrossingNotConverged`]). A mate's
//!   face whose surface is not of a B-spline class is an unsupported kind
//!   ([`BlendFailure::MateFaceSurfaceNotBSpline`]). The surface drop's miss (upstream's
//!   `SM_ERR` "Unable to drop point") is control flow, not a failure: every caller takes
//!   it as "no curve through these points", so [`surface_drop_point`] and
//!   [`two_pnts_intersection`] answer it with `None`.
//! - **A rail the fillet B-rep splits** (WR-19502, not upstream).
//!   [`FilletBrep::fillet_brep_pieces_along`] finds the edges of the stitched fillet B-rep
//!   that cover a rail end to end where none matches it whole, so that the edge map can
//!   split the rail there.
//! - **Object model.** Upstream's `SmFilletVertexuse`, `SmFilletVertex`,
//!   `SmFilletEdgeuse` and `SmFilletEdge` derive from the topology classes and live in
//!   the pseudo B-rep `SmFilletBrep` (an `SmBrep`). Here [`FilletBrep`] owns a
//!   [`topology::Brep`](crate::topology::Brep) holding the topology records of the pseudo B-rep and keeps the
//!   fillet-specific members in side tables keyed by the topology ids
//!   ([`FilletBrep::fillet_vertex`], ...); every pseudo-B-rep vertex, edge, edge use and
//!   vertex use made by the fillet code has an entry. `m_pEdgeListHead` is
//!   [`FilletBrep::edge_list`]. The `SmFilletGeom` objects referenced from the pseudo
//!   B-rep's edge uses (upstream: owned by the fillet solvers) are stored in the
//!   [`FilletBrep`] as well and addressed by [`FilletGeomId`]. `SmFilletSolver*`,
//!   `SmFilletCorner*` and `SmFilletGeom*` pointers are the opaque [`FilletSolverId`],
//!   [`FilletCornerId`] and [`FilletGeomId`] (identity only, never dereferenced here).
//!   `m_pOrigEdge`, `m_pOrigFace` and `m_apSplitFaces` are ids into the *target*
//!   B-rep, `m_pFilletBrepEdge1/2` ids into the *fillet* B-rep; callers pass those
//!   B-reps explicitly.
//! - **Destructors.** The topology arenas are append-only, so `~SmFilletVertex` and
//!   `~SmFilletEdge` ([`FilletBrep::delete_fillet_vertex`],
//!   [`FilletBrep::delete_fillet_edge`]) unlink the deleted uses from their owners'
//!   lists (`SmTopology::~SmTopology`) and from every fillet geometry's referenced and
//!   side edge uses (not upstream, #16936), drop the fillet side-table entries, and for an
//!   edge drop its curve and remove it from [`FilletBrep::edge_list`]; the unlinked
//!   topology records stay in the arenas, unreferenced. As upstream, a deleted vertex's
//!   edge uses keep their (dangling) vertex use id.
//! - **Constructors.** `SmFilletEdgeuse(SmFilletBrep*)` needs the pseudo B-rep's
//!   infinite region and its first shell (`SmBrep::GetInfiniteRegion`,
//!   `SmBrep::MakeShellVertexTopology`, `SmRegion::GetShells`): `GetShells` is
//!   `topology.shell`'s, with no attribute filter as upstream's default;
//!   `GetInfiniteRegion` is `topology.brep_p1`'s accessor. `SmFilletBrep()` runs
//!   `SmBrep()`, which creates that region: [`FilletBrep::new`] makes it as
//!   `topology.brep_p3`'s constructor does ([`Brep::new_with_infinite_region`]).
//!   It has no kernel, so the rest of `SmBrep()` (the context's zone tolerance and size
//!   settings, and the `SM_NO_CONSTRUCTION` notification) is not applied to the pseudo
//!   B-rep; it keeps `Brep::new`'s tolerance. `MakeShellVertexTopology` is
//!   `topology.brep_p2`'s; the rest of the edge use constructor (the shell-owned edge
//!   use with no fillet geometry) is ported behind them. `SmFilletGeom(pFilletSolver, eType)` copies the
//!   solver's offset surfaces with `SmOffsetSurface::Copy` (the kernel stands for the
//!   solver's creation context; its status is ignored upstream, so a failed copy leaves
//!   `NULL`, and only [`SolidError::Unported`] propagates). That constructor leaves `m_dOrientations` and `m_bCapped`
//!   uninitialised; they start as `0.0` and `false` here.
//! - **Transferred fillet surface.** After `MakeFaceBrep` the surface belongs to a face of
//!   the intermediate fillet B-rep and upstream's `GetFilletSurface()` keeps returning the
//!   pointer. [`FilletGeom::fillet_surface`] / [`FilletGeom::fillet_surface_mut`] take
//!   that B-rep ([`FilletSurfaceOwner`]) and resolve the face's surface in it; callers
//!   that run before any face is made pass `None`, and a transferred surface without
//!   (or with another) owner is refused with `InvalidInput`.
//! - **Trim failures (#483, WR-604).** `trim_geom` returns curve/surface trim and
//!   interval-intersection errors, as the fork does; upstream drops them and installs
//!   unset intersections. Earlier successful edits and parameter snapping remain;
//!   the operation is not transactional.
//! - **The cubic round a rail crossing (solidcore-native, #29150).**
//!   `sm_CreateCubicRailRailInterpolant`'s curve is [`cubic_rail_rail_curve`]: a cubic
//!   whose handles lie on the two tangent lines, the bulge factor of the way to the rails'
//!   crossing, the same from either end. Upstream builds it with degree 2 over a cubic's
//!   knots (one handle is then dropped, by which rail comes first) and scales the handles
//!   by the lengths of the derivative vectors it is given: at one end of a rib's tip the
//!   curve left the face and the corner did not return, at the mirror end it doubled back
//!   and the corner was refused.
//! - **Arguments.** Out-params become return values; `SmContext` arguments are the
//!   [`Kernel`]; `int iDebugLevel` arguments and debug drawing are dropped.
//!   `sm_TwoPntsIntersection` takes the start and end *points* of its `SmVertex`
//!   arguments. The `SmFilletSolver` of `sm_FindStepoffUV` is the co-ported
//!   [`ConstantRadiusAssistedFs`] (its edge uses and `GetThisApproxTol3d`);
//!   [`FilletGeom::new`] and [`FilletGeom::offset_surface`] take the solver base
//!   ([`FilletSolver`]) they copy from or fall back to explicitly.
//!   `SmSurfParamType` closures are [`SurfParamType`]. `sm_IsOrderCorrect` indexes a
//!   slice of [`TsectPnt`] values (upstream: an array of pointers) and fails on an index
//!   out of range.
//!   `sm_ExamineNFixFilletGeoms` takes the two geometries' solvers (upstream:
//!   `GetFilletSolver()`, an opaque id here) as co-ported [`ConstantRadiusAssistedFs`]
//!   values; a geometry whose adjusting path needs a solver it does not have is a
//!   null-pointer error (upstream dereferences it). Upstream's `pAdjustFS` is any
//!   `SmFilletSolver` and only base members are read (`GetSurface(k)`, `m_pSurfaces`);
//!   the signature commits to the one solver kind; it could take the
//!   [`crate::blend::fillet_solver::p1::FilletSolver`] base that every solver of
//!   `blend.fillet_standard_solver_p1` and `blend.fillet_custom_solver` now holds.
//! - **Surface cache flags.** `sm_SurfaceDropPoint` and `sm_FindStepoffUV` temporarily
//!   turn off the surface cache's point test (`m_bPointTestEnabled`) and turn on its
//!   boundary-curve processing around `GlobalPointSolve`, so every solution is kept
//!   unclassified. The port solves with
//!   [`Surface::global_point_solve_point_test_off`] (the same switch for this solve,
//!   so a face-owned surface's solutions are not classified against the trim
//!   boundaries); `m_bProcessBoundaryCurves` defaults to `TRUE`, so its switch changes
//!   nothing. `sm_SurfaceDropPoint`'s
//!   own cache fetch (`smsurf_GetSurfaceCache` + `NER`) is ported: a surface whose
//!   cache cannot be built (its Bezier decomposition fails, as for UB-166's u direction)
//!   returns `SM_ERR_NULL_POINTER` before any solve; the solve then fetches the cache
//!   again (there is no cache manager yet), which costs time, not results.
//! - **Statuses.** Ignored upstream statuses (`Unitize` in
//!   `sm_InterpolateEndptsAndTangents`, `Trim` and `Intersect` in `SmFilletGeom::Trim`)
//!   are ignored here too (`Unitize` of a zero vector yields `(0, 0, 1)`, a failed
//!   interval intersection the "inside out" interval), except that an
//!   [`SolidError::Unported`] is always propagated. Null dereferences upstream
//!   (missing rails, curves, uses) are blend failures with
//!   `SM_ERR_NULL_POINTER`; a point classification object of the wrong kind where
//!   upstream casts blindly is [`SolidError::InvalidInput`].
//! - **Record writes.** `SmVertex::SetPoint` (in `CalcVertOnVert`,
//!   `CalcCliffRailIntEdge`) and `pRail->SetCurve(pIsoCrv, TRUE)` (in
//!   `sm_ExamineNFixFilletGeoms`) notify `SM_NO_CHANGE_GEOMETRY`; the pseudo B-rep has
//!   no notification environment, so the port applies the resets that notification
//!   performs directly: the cached gaps of the vertex's uses, and for the edge the UV
//!   trim curve, drop-curve record and cached edge/face gap of each edge use (its
//!   mate's gap too) and the cached gaps of their vertex uses. The examine routine
//!   then drops the new rail onto the solver's offset surface with its offset distance
//!   at `0` over its `GetNaturalUVDomain`: `SmSurface::DropCurve`
//!   (`intersect.surface_drop_lib_p3`, the general drop on a copy of the offset surface)
//!   then runs; a failed drop skips the rail and a single UV curve becomes the mate
//!   edge use's UV curve through `SetUVCurve` with its defaults.
//! - **Difftest coverage.** The shim builds plain `SmBSplineSurface` / `SmBSplineCurve`
//!   geometry, except for [`evaluate_mate`], which is also compared on a real `SmPlane`
//!   (with and without its NURB) and a canonical `SmSurfOfRevolution` of a line (an
//!   `SmCylinder` / `SmCone` cannot be a [`Surface`] yet: the cone kind's dispatch gap
//!   in `surface.cone_p1`); analytic-kind paths inside the other surface callees are
//!   never compared.
//! - **Tolerance classes.** A `double` handed to an `SmZoneTol3d` / `SmApproxTol3d`
//!   parameter is converted exactly there ([`zone_tol3d`], [`approx_tol3d`]:
//!   `USE_DEFAULT` substitution, then `fabs`): `sm_SurfaceDropPoint` and
//!   `sm_FindStepoffUV` (`GlobalPointSolve`), `sm_ClassifyFacePoint` (the face
//!   tolerance returned as an `SmZoneTol3d`), `JoinVertsByCapping` (`LiftCurve`) and the
//!   examine path (`DropCurve`). `sm_TwoPntsIntersection` hands its tolerance to
//!   `PointBasedSurfaceIntersect` through `SM_CAST_APPROXTOL3D_PTR` (a pointer cast, no
//!   conversion), so it stays raw there.
//! - **Unported callees.** `SmSurface::GlobalCurveIntersect` (in
//!   [`FilletBrep::calc_cliff_rail_int_edge`]) stops at the unwired
//!   `SmSurfaceDropCurve::DoTrace` call of `intersect.surface_drop_lib_p1` (its stub
//!   carries the label `intersect.surface_drop_curve`);
//!   `SmFace::CreateUVTrimCurves` (`topology.face_p3`, reached through the wired
//!   `SmFace::CalculateUVDomainFromUVTrimCurves` of `topology.face_p1`) and the
//!   unported callees of `SmFace::Point3DClassify` (wired to `query::face::p1`) in
//!   `sm_ClassifyFacePoint`;
//!   `SmTemporaryRadiusChange` (`blend.fillet_executive_p2`) inside the wired
//!   `SmFilletSolver::RailRailIntersect` of `sm_CreateCubicRailRailInterpolant` (the
//!   cubic built from its result is ported behind it; the solvers are `SmFilletSolver*`
//!   upstream, here `&mut` [`FilletSolver`]s because its virtual callees may change
//!   them). Every stub replaces only its call.
//! - **Bounds.** `sm_ExamineNFixFilletGeoms` copies at most the smaller control net
//!   row; indices are checked. No input-driven recursion.

use crate::math::det;
use std::collections::BTreeMap;

use crate::blend::fillet_classification::FilletClassObject;
use crate::blend::fillet_corner::p3::{FilletCorner, FilletExecutiveData};
use crate::blend::fillet_custom_solver::{ConstantRadiusAssistedFs, OffsetSurface};
use crate::blend::fillet_solver::p1::{FilletSolver, FilletSolverOps};
use crate::blend::shared_section;
use crate::curve::curve::p1::GlobalPointSolveOptions;
use crate::curve::curve::Curve;
use crate::curve::hermite_curve::HermiteCurve;
use crate::error::blend::{BlendFailure, FilletSetUp};
use crate::error::{EntityRef, Failure, Result, SolidError, SM_ERR_NULL_POINTER};
use crate::geom::extent1d::Extent1d;
use crate::geom::extent2d::Extent2d;
use crate::geom::extent3d::Extent3d;
use crate::geom::geom_utility::p1::line_line_closest_point;
use crate::geom::global_solver::{SolutionRequested, SolverOperation};
use crate::geom::solution_array::{ObjectKind, SolutionArray, SolutionObject};
use crate::geom::tol::{approx_tol3d, zone_tol3d, USE_DEFAULT};
use crate::geom::vector2d::{Point2, Vec2};
use crate::intersect::curve_class::p1::CurveClassification;
use crate::intersect::point_class::{PointClassType, PointClassification};
use crate::intersect::surface_intersector::p1::{SrfIndex, TsectPnt};
use crate::kernel::Kernel;
use crate::math::{Point3, Vec3, BIG_DOUBLE, EFF_ZERO, EFF_ZERO_SQRT, PI};
use crate::nurbs::b_spline_curve::p1::{BSplineCurveForm, CanonicalData, KnotType};
use crate::nurbs::b_spline_curve::BSplineCurve;
use crate::nurbs::b_spline_curve_n_lib::TrimMode;
use crate::nurbs::b_spline_surface::p1::SurfParamType;
use crate::nurbs::b_spline_surface::BSplineSurface;
use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
use crate::nurbs::knots::Side;
use crate::nurbs::math::CPoint;
use crate::surface::surface::p1::{cache_tolerances, make_surface_cache};
use crate::surface::surface::p2::PointIntersection;
use crate::surface::surface::p4::NoObject;
use crate::surface::surface::p5::DropPointOptions;
use crate::surface::surface::p7::drop_vectors_at;
use crate::surface::surface::{Surface, SurfaceKind};
use crate::topology::edge::{self as edge_unit, set_interval};
use crate::topology::edgeuse::p1::{self as eu1, face as edgeuse_face, mate, primary_edgeuse};
use crate::topology::edgeuse::p2::{evaluate_binormal_step_off, StepOffOptions};
use crate::topology::face::p1::calculate_uv_domain_from_uv_trim_curves;
use crate::topology::face::p2 as face2;
use crate::topology::vertex::vertexuses;
use crate::topology::vertexuse as vertexuse_unit;
use crate::topology::{
    Brep, Edge, EdgeId, Edgeuse, EdgeuseId, EdgeuseOwner, FaceId, RegionId, ShellId, VertexId,
    VertexuseId, VertexuseOwner,
};

const OP_EVALUATE_MATE: &str = "blend::fillet_geom::p1::evaluate_mate";
const OP_SURFACE_DROP_POINT: &str = "blend::fillet_geom::p1::surface_drop_point";
const OP_TWO_PNTS: &str = "blend::fillet_geom::p1::two_pnts_intersection";
const OP_STEPOFF: &str = "blend::fillet_geom::p1::find_stepoff_uv";
const OP_CLASSIFY: &str = "blend::fillet_geom::p1::classify_face_point";
const OP_EXAMINE: &str = "blend::fillet_geom::p1::examine_n_fix_fillet_geoms";
const OP_ORDER: &str = "blend::fillet_geom::p1::is_order_correct";
const OP_VERTEX: &str = "blend::fillet_geom::p1::FilletBrep::fillet_vertex";
const OP_EDGE: &str = "blend::fillet_geom::p1::FilletBrep::fillet_edge";
const OP_EDGEUSE: &str = "blend::fillet_geom::p1::FilletBrep::fillet_edgeuse";
const OP_VERTEXUSE: &str = "blend::fillet_geom::p1::FilletBrep::fillet_vertexuse";
const OP_GEOM: &str = "blend::fillet_geom::p1::FilletBrep::geom";
const OP_VERT_ON_VERT: &str = "blend::fillet_geom::p1::FilletBrep::calc_vert_on_vert";
const OP_CLIFF: &str = "blend::fillet_geom::p1::FilletBrep::calc_cliff_rail_int_edge";
const OP_FIND_EDGE: &str = "blend::fillet_geom::p1::FilletBrep::find_fillet_brep_edge";
const OP_RAIL_VU: &str = "blend::fillet_geom::p1::FilletBrep::rail_vertexuse";
const OP_TRIM: &str = "blend::fillet_geom::p1::FilletBrep::trim_geom";
const OP_OFFSET: &str = "blend::fillet_geom::p1::FilletGeom::offset_surface";
const OP_SET_OFFSET: &str = "blend::fillet_geom::p1::FilletGeom::set_offset_surface";

pub use crate::blend::ids::{
    FilStatus, FilletCornerType, FilletErrorType, FilletGeomId, FilletVertexType,
};
/// `SM_ERR_BAD_INTERSECTIONS`.
pub use crate::error::SM_ERR_BAD_INTERSECTIONS;

/// `SM_DEG2RAD`.
fn deg2rad(deg: f64) -> f64 {
    deg * (PI / 180.0)
}

// ---- enums --------------------------------------------------------------------------

/// How a fillet surface is trimmed (`SmBoundaryTrimmingType`); discriminants are the
/// upstream values. `blend.fillet_standard_solver_p1` (PR #168) re-exports it at
/// `blend::fillet_standard_solver::p1::BoundaryTrimmingType`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum BoundaryTrimmingType {
    /// `SM_BT_NONE`.
    #[default]
    None = 0,
    /// `SM_BT_MINIMAL`.
    Minimal = 1,
    /// `SM_BT_MAXIMAL`.
    Maximal = 2,
    /// `SM_BT_BEVEL`.
    Bevel = 3,
    /// `SM_BT_BLEND`.
    Blend = 4,
}

/// `SmFilletEdgeType`: what a fillet edge is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FilletEdgeType {
    /// `SM_FE_BLENDING_RAIL`.
    BlendingRail = 0,
    /// `SM_FE_CROSS_SECTION`.
    CrossSection = 1,
    /// `SM_FE_CLIFF_RAIL`.
    CliffRail = 2,
    /// `SM_FE_FILLET_END`.
    FilletEnd = 3,
    /// `SM_FE_FILLET_X_FILLET`.
    FilletXFillet = 4,
    /// `SM_FE_FILLET_X_SIDE_FACE`.
    FilletXSideFace = 5,
    /// `SM_FE_ON_EDGE`.
    OnEdge = 6,
    /// `SM_FE_ON_EXTEND_EDGE`.
    OnExtendEdge = 7,
    /// `SM_FE_PRECOMPUTED`.
    Precomputed = 8,
    /// `SM_FE_RAIL`.
    Rail = 9,
    /// `SM_FE_RAIL_EXTENSION`.
    RailExtension = 10,
    /// `SM_FE_RAIL_RAIL_INTERPOLATION`.
    RailRailInterpolation = 11,
    /// `SM_FE_SETBACK_RAIL`.
    SetbackRail = 12,
    /// `SM_FE_SPLIT_FACE`.
    SplitFace = 13,
    /// `SM_FE_UNKNOWN`.
    #[default]
    Unknown = 14,
}

impl FilletEdgeType {
    /// The type with upstream's enum value `code`, if any.
    #[must_use]
    pub const fn from_code(code: i64) -> Option<Self> {
        Some(match code {
            0 => Self::BlendingRail,
            1 => Self::CrossSection,
            2 => Self::CliffRail,
            3 => Self::FilletEnd,
            4 => Self::FilletXFillet,
            5 => Self::FilletXSideFace,
            6 => Self::OnEdge,
            7 => Self::OnExtendEdge,
            8 => Self::Precomputed,
            9 => Self::Rail,
            10 => Self::RailExtension,
            11 => Self::RailRailInterpolation,
            12 => Self::SetbackRail,
            13 => Self::SplitFace,
            14 => Self::Unknown,
            _ => return None,
        })
    }
}

/// `SmFilletGeomType`: what a fillet geometry is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FilletGeomType {
    /// `SM_FG_DEFAULT`.
    #[default]
    Default = 0,
    /// `SM_FG_BLENDS`.
    Blends = 1,
    /// `SM_FG_CLIFF_ROLLOVER`.
    CliffRollover = 2,
    /// `SM_FG_TANGENT_ROLLOVER`.
    TangentRollover = 3,
    /// `SM_FG_CLIFF_SIDE_PATCH`.
    CliffSidePatch = 4,
    /// `SM_FG_GAP_FILLER`.
    GapFiller = 5,
    /// `SM_FG_CORNER_FILLET`.
    CornerFillet = 6,
}

impl FilletGeomType {
    /// The type with upstream's enum value `code`, if any.
    #[must_use]
    pub const fn from_code(code: i64) -> Option<Self> {
        Some(match code {
            0 => Self::Default,
            1 => Self::Blends,
            2 => Self::CliffRollover,
            3 => Self::TangentRollover,
            4 => Self::CliffSidePatch,
            5 => Self::GapFiller,
            6 => Self::CornerFillet,
            _ => return None,
        })
    }
}

// ---- opaque identities ---------------------------------------------------------------

/// The identity of an `SmFilletSolver*` (unit `blend.fillet_solver_p1`): a back
/// pointer that is never dereferenced here.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct FilletSolverId(pub u32);

/// The identity of an `SmFilletCorner*` (unit `blend.fillet_corner_p1`): a back
/// pointer that is never dereferenced here.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct FilletCornerId(pub u32);

const OP_CORNER: &str = "blend::fillet_geom::p1::CornerLookup::corner";

/// How the fillet geometry calculators reach the `SmFilletCorner` a [`FilletCornerId`]
/// names (upstream's `GetFilletCorner()` pointer, dereferenced) and the executive
/// members a corner reads (`GetExtendedSurface`).
///
/// [`CornerLookup::default`] is a caller without an executive (a standalone entry
/// point): an empty corner table and an empty extended-surface map.
#[derive(Debug, Clone, Copy, Default)]
pub struct CornerLookup<'c> {
    /// The executive's corner table (`m_vFilletCorners`), indexed by the id (`id.0`);
    /// `None`: the caller has none.
    pub table: Option<&'c [FilletCorner]>,
    /// The corner whose method is running and its id (`SmFilletCorner::CalcCornerVertGeom`
    /// / `CalcCornerEdgeGeom` on its own vertices and edges, while it is borrowed out of
    /// any table): an id equal to it resolves to it before the table.
    pub this: Option<(Option<FilletCornerId>, &'c FilletCorner)>,
    /// The executive's members the corners read; `None`: the caller has none.
    pub exec: Option<&'c FilletExecutiveData>,
}

impl<'c> CornerLookup<'c> {
    /// The executive's corner table `corners`, without executive data.
    #[must_use]
    pub const fn table(corners: &'c [FilletCorner]) -> Self {
        Self {
            table: Some(corners),
            this: None,
            exec: None,
        }
    }

    /// Only the running corner `corner` (with its id `id`) and the executive data it
    /// reads: another corner's id is `SM_ERR_NULL_POINTER` (upstream's corner methods
    /// only reach their own vertices and edges).
    #[must_use]
    pub const fn of_corner(
        id: Option<FilletCornerId>,
        corner: &'c FilletCorner,
        exec: &'c FilletExecutiveData,
    ) -> Self {
        Self {
            table: None,
            this: Some((id, corner)),
            exec: Some(exec),
        }
    }

    /// Lookup backed by [`FilletExecutiveData::corners`] (`SmFilletExecutive` routines).
    #[must_use]
    pub const fn of_executive(exec: &'c FilletExecutiveData) -> Self {
        Self {
            table: None,
            this: None,
            exec: Some(exec),
        }
    }

    /// Not upstream (#32020): whether one of the table's corners is an End at `vertex`.
    #[must_use]
    pub fn end_at(&self, vertex: VertexId) -> bool {
        self.table.is_some_and(|corners| {
            corners.iter().any(|c| {
                c.vertex == Some(vertex)
                    && c.blend
                        .is_some_and(crate::blend::blend_corner::BlendCorner::is_end)
            })
        })
    }

    /// The corner `id` (`GetFilletCorner()`, dereferenced).
    ///
    /// # Errors
    ///
    /// `SM_ERR_NULL_POINTER` for an id neither the running corner nor in the table (a
    /// caller without a corner store holds an empty table).
    pub fn corner(&self, id: FilletCornerId) -> Result<&'c FilletCorner> {
        if let Some((this_id, this)) = self.this {
            if this_id == Some(id) {
                return Ok(this);
            }
        }
        if let Some(exec) = self.exec {
            if let Some(c) = exec.corners.get(&id) {
                return Ok(c);
            }
        }
        // upstream dereferences the corner pointer; one this caller cannot resolve is
        // the NULL its NER would return for
        self.table
            .and_then(|table| usize::try_from(id.0).ok().and_then(|i| table.get(i)))
            .ok_or_else(|| broken_link(OP_CORNER, CORNER_NOT_RECORDED))
    }

    /// `pCorner->GetExtendedSurface(pOriginalFace)`
    /// ([`FilletCorner::extended_surface`]): the extended surface the executive holds
    /// for `face`, `None` when it has none.
    ///
    /// # Errors
    ///
    /// None: a caller without executive data holds an empty map (`None` for every
    /// face).
    pub fn extended_surface(
        &self,
        corner: &FilletCorner,
        face: FaceId,
    ) -> Result<Option<&'c Surface>> {
        match self.exec {
            Some(exec) => Ok(corner.extended_surface(exec, face)),
            // a caller without an executive holds an empty m_vExtendedSurfacesMap
            None => Ok(None),
        }
    }
}

// ---- type codes ----------------------------------------------------------------------

/// `SmFilletEdgeuse_TYPE` (`TOPO_BASE_TYPE + 31`).
pub const FILLET_EDGEUSE_TYPE: i64 = 16031;
/// `SmFilletVertexuse_TYPE` (`TOPO_BASE_TYPE + 32`).
pub const FILLET_VERTEXUSE_TYPE: i64 = 16032;
/// `SmFilletEdge_TYPE` (`TOPO_BASE_TYPE + 33`).
pub const FILLET_EDGE_TYPE: i64 = 16033;
/// `SmFilletVertex_TYPE` (`TOPO_BASE_TYPE + 34`).
pub const FILLET_VERTEX_TYPE: i64 = 16034;
/// `SmFilletGeom_TYPE` (`TOPO_BASE_TYPE + 35`).
pub const FILLET_GEOM_TYPE: i64 = 16035;
/// `SmFilletBrep_TYPE` (`CONT_BASE_TYPE + 94`).
pub const FILLET_BREP_TYPE: i64 = 12094;

/// `SmFilletEdgeuse::GetClassString`.
pub const FILLET_EDGEUSE_CLASS_STRING: &str = "SmFilletEdgeuse";
/// `SmFilletEdgeuse::GetTypeString`.
pub const FILLET_EDGEUSE_TYPE_STRING: &str = "SmFilletEdgeuse_TYPE";
/// `SmFilletVertexuse::GetClassString`.
pub const FILLET_VERTEXUSE_CLASS_STRING: &str = "SmFilletVertexuse";
/// `SmFilletVertexuse::GetTypeString`.
pub const FILLET_VERTEXUSE_TYPE_STRING: &str = "SmFilletVertexuse_TYPE";
/// `SmFilletEdge::GetClassString`.
pub const FILLET_EDGE_CLASS_STRING: &str = "SmFilletEdge";
/// `SmFilletEdge::GetTypeString`.
pub const FILLET_EDGE_TYPE_STRING: &str = "SmFilletEdge_TYPE";
/// `SmFilletVertex::GetClassString`.
pub const FILLET_VERTEX_CLASS_STRING: &str = "SmFilletVertex";
/// `SmFilletVertex::GetTypeString`.
pub const FILLET_VERTEX_TYPE_STRING: &str = "SmFilletVertex_TYPE";

/// `SmFilletVertexuse::IsKindOf`: [`FILLET_VERTEXUSE_TYPE`], then the `SmVertexuse`
/// chain.
#[must_use]
pub const fn fillet_vertexuse_is_kind_of(t: i64) -> bool {
    t == FILLET_VERTEXUSE_TYPE || crate::topology::vertexuse::is_kind_of(t)
}

/// `SmFilletVertex::IsKindOf`: [`FILLET_VERTEX_TYPE`], then the `SmVertex` chain.
#[must_use]
pub const fn fillet_vertex_is_kind_of(t: i64) -> bool {
    t == FILLET_VERTEX_TYPE || crate::topology::vertex::is_kind_of(t)
}

/// `SmFilletEdgeuse::IsKindOf`: [`FILLET_EDGEUSE_TYPE`], then the `SmEdgeuse` chain.
#[must_use]
pub const fn fillet_edgeuse_is_kind_of(t: i64) -> bool {
    t == FILLET_EDGEUSE_TYPE || eu1::is_kind_of(t)
}

/// `SmFilletEdge::IsKindOf`: [`FILLET_EDGE_TYPE`], then the `SmEdge` chain.
#[must_use]
pub const fn fillet_edge_is_kind_of(t: i64) -> bool {
    t == FILLET_EDGE_TYPE || edge_unit::is_kind_of(t)
}

// ---- records -------------------------------------------------------------------------

/// The fillet members of a pseudo-B-rep vertex use (`SmFilletVertexuse`): the UV
/// parameter of the use on the fillet surface and the fillet solver's result.
#[derive(Debug, Clone, PartialEq)]
pub struct FilletVertexuse {
    /// `m_vUVPoint`: the UV parameter on the fillet surface.
    pub uv_point: Point2,
    /// `m_vTsectPnt`: the computed result of the fillet solver.
    pub tsect_pnt: TsectPnt,
    /// Not upstream (#36241): on a `RailXEdgeuse` vertex with two rails where the side
    /// edge is split by a seam's vertex (`side_edgeuse_across_seam_vertex`), the side
    /// edge use (and chain step from the corner's vertex) that this rail's
    /// `tsect_pnt.curve_parameter` lies on; `None` otherwise.
    pub side_edgeuse: Option<(EdgeuseId, usize)>,
}

impl Default for FilletVertexuse {
    fn default() -> Self {
        Self::new()
    }
}

impl FilletVertexuse {
    /// `SmFilletVertexuse()`: both surfaces' UV positions and derivatives of the
    /// intersection point set to `(-SM_BIG_DOUBLE, -SM_BIG_DOUBLE)`; the UV point is
    /// `SmPoint2d()`'s `(SM_UNDEF_DOUBLE, SM_UNDEF_DOUBLE)`.
    #[must_use]
    pub fn new() -> Self {
        let mut tsect_pnt = TsectPnt::new();
        for srf in [SrfIndex::First, SrfIndex::Second] {
            *tsect_pnt.uv_pos_mut(srf) = Point2::new(-BIG_DOUBLE, -BIG_DOUBLE);
            *tsect_pnt.uv_deriv_mut(srf) = Vec2::new(-BIG_DOUBLE, -BIG_DOUBLE);
        }
        Self {
            uv_point: Point2::UNDEF,
            tsect_pnt,
            side_edgeuse: None,
        }
    }

    /// `GetTsectPnt`.
    #[must_use]
    pub const fn tsect_pnt(&self) -> &TsectPnt {
        &self.tsect_pnt
    }

    /// `GetTsectPnt` (the reference upstream returns, for writing).
    pub fn tsect_pnt_mut(&mut self) -> &mut TsectPnt {
        &mut self.tsect_pnt
    }

    /// `GetUVPoint`.
    #[must_use]
    pub const fn uv_point(&self) -> Point2 {
        self.uv_point
    }

    /// `SetUVPoint`.
    pub fn set_uv_point(&mut self, uv_point: Point2) {
        self.uv_point = uv_point;
    }

    /// `SetTsectPnt`.
    pub fn set_tsect_pnt(&mut self, tsect_pnt: &TsectPnt) {
        self.tsect_pnt = tsect_pnt.clone();
    }

    /// Not upstream (#36241): the side edge use (and seam-chain step from the corner's
    /// vertex) this rail's `tsect_pnt.curve_parameter` was solved on, if recorded.
    #[must_use]
    pub const fn side_edgeuse(&self) -> Option<(EdgeuseId, usize)> {
        self.side_edgeuse
    }

    /// Not upstream (#36241): records the side edge use (and seam-chain step) this
    /// rail's `tsect_pnt.curve_parameter` was solved on.
    pub fn set_side_edgeuse(&mut self, side_edgeuse: Option<(EdgeuseId, usize)>) {
        self.side_edgeuse = side_edgeuse;
    }
}

/// The fillet members of a pseudo-B-rep vertex (`SmFilletVertex`).
#[derive(Debug, Clone, PartialEq)]
pub struct FilletVertex {
    /// `m_eType`.
    pub vertex_type: FilletVertexType,
    /// `m_vPointClass`: the map to the original (target) B-rep.
    pub point_class: PointClassification<EntityRef>,
    /// `m_pMate[2]`: the matching vertices on the other rail curves.
    pub mates: [Option<VertexId>; 2],
    /// `m_eStatus`.
    pub status: FilStatus,
    /// `m_cpCorner`: the corner this vertex belongs to.
    pub corner: Option<FilletCornerId>,
    /// `m_bTangentEnd` (the fork's tangency-labs/smlib@856b54e, WR-600): a rail's tangent
    /// end, where it crosses a tangent seam into the end face.
    pub tangent_end: bool,
    /// Not upstream (#23834): the edge use N the rail's search took past its side edge's far
    /// end, where the end face runs on tangentially into a face H
    /// (`side_edgeuse_across_end_face_run_on`, or `side_edgeuse_across_both_faces` where the
    /// rail's face runs on there too); `None` where it took no such step. The End sends a rail
    /// end on N to the global merge.
    pub end_face_run_on: Option<EdgeuseId>,
    /// Not upstream (#32020): the vertex at the far end of the side edge (or of the last of its
    /// pieces, split by seams) the rail's search found no meeting on, where another End of the
    /// blend stands: the two Ends face each other along that edge. `None` otherwise.
    pub facing_end: Option<VertexId>,
    /// Not upstream: the point is a rail's traced end standing in until the rails' rollover
    /// solves this end. Every [`FilletVertex::set_status`] clears it.
    pub stands_in: bool,
    /// Not upstream (SolidCraft #42941): the end of the side edge the point is classified to
    /// where the rail comes onto it, when that is not the corner's vertex: the rail rolled over
    /// an edge that ends there, between this side edge and the corner's own. The search for the
    /// rail's end starts from it. Every [`FilletVertex::set_point_class`] clears it.
    pub side_edge_near: Option<VertexId>,
}

impl FilletVertex {
    /// `SmFilletVertex(SmFilletCorner*)` (CO-PORTED from `blend.fillet_geom_p2`): type
    /// unknown, an empty classification with the system zone tolerance
    /// (`SmTol::GetZoneTol3d()`), no mates, unprocessed.
    #[must_use]
    pub fn new(k: &Kernel, corner: Option<FilletCornerId>) -> Self {
        Self {
            vertex_type: FilletVertexType::Unknown,
            point_class: PointClassification::new(zone_tol3d(k, USE_DEFAULT)),
            mates: [None, None],
            status: FilStatus::Unprocessed,
            corner,
            tangent_end: false,
            end_face_run_on: None,
            facing_end: None,
            stands_in: false,
            side_edge_near: None,
        }
    }

    /// `IsTangentEnd` (the fork's tangency-labs/smlib@856b54e).
    #[must_use]
    pub const fn is_tangent_end(&self) -> bool {
        self.tangent_end
    }

    /// `SetTangentEnd` (the fork's tangency-labs/smlib@856b54e).
    pub fn set_tangent_end(&mut self, tangent_end: bool) {
        self.tangent_end = tangent_end;
    }

    /// Not upstream (#23834): the edge use the rail's search took across an end face's
    /// run-on ([`FilletVertex::end_face_run_on`]).
    #[must_use]
    pub const fn end_face_run_on(&self) -> Option<EdgeuseId> {
        self.end_face_run_on
    }

    /// Not upstream (#23834): records the edge use the rail's search took across an end
    /// face's run-on, or `None`.
    pub fn set_end_face_run_on(&mut self, eu: Option<EdgeuseId>) {
        self.end_face_run_on = eu;
    }

    /// `CopyPointClass`.
    pub fn copy_point_class(&mut self, pc: &PointClassification<EntityRef>) {
        self.point_class = *pc;
        self.side_edge_near = None;
    }

    /// `GetMate(lIndex)`; `None` for an index past the two mates (upstream reads out
    /// of bounds).
    #[must_use]
    pub fn mate(&self, index: usize) -> Option<VertexId> {
        self.mates.get(index).copied().flatten()
    }

    /// `GetStatus`.
    #[must_use]
    pub const fn status(&self) -> FilStatus {
        self.status
    }

    /// `GetPointClassification`.
    #[must_use]
    pub const fn point_classification(&self) -> &PointClassification<EntityRef> {
        &self.point_class
    }

    /// `GetPointClassification` (the reference upstream returns, for writing).
    pub fn point_classification_mut(&mut self) -> &mut PointClassification<EntityRef> {
        &mut self.point_class
    }

    /// `GetOriginalTParam`.
    #[must_use]
    pub const fn original_t_param(&self) -> f64 {
        self.point_class.t_param()
    }

    /// `GetOriginalUV`.
    #[must_use]
    pub const fn original_uv(&self) -> Point2 {
        self.point_class.uv_param()
    }

    /// `GetPointClass`.
    #[must_use]
    pub const fn point_class(&self) -> PointClassType {
        self.point_class.point_class()
    }

    /// `GetPointClassObject`: the target B-rep object the classification maps to.
    #[must_use]
    pub const fn point_class_object(&self) -> Option<EntityRef> {
        self.point_class.object()
    }

    /// `GetFilletCorner`.
    #[must_use]
    pub const fn fillet_corner(&self) -> Option<FilletCornerId> {
        self.corner
    }

    /// `GetFilletVertexType`.
    #[must_use]
    pub const fn fillet_vertex_type(&self) -> FilletVertexType {
        self.vertex_type
    }

    /// `IsProcessed`.
    #[must_use]
    pub fn is_processed(&self) -> bool {
        self.status == FilStatus::Processed
    }

    /// `SetMate(lIndex, pMate)`; an index past the two mates is ignored (upstream
    /// writes out of bounds).
    pub fn set_mate(&mut self, index: usize, mate: Option<VertexId>) {
        if let Some(slot) = self.mates.get_mut(index) {
            *slot = mate;
        }
    }

    /// `SetStatus`.
    pub fn set_status(&mut self, status: FilStatus) {
        self.status = status;
        self.stands_in = false;
    }

    /// Not upstream: marks the point as a stand-in ([`FilletVertex::stands_in`]).
    pub fn set_stands_in(&mut self) {
        self.stands_in = true;
    }

    /// `SetFilletCorner`.
    pub fn set_fillet_corner(&mut self, corner: Option<FilletCornerId>) {
        self.corner = corner;
    }

    /// `SetFilletVertexType`.
    pub fn set_fillet_vertex_type(&mut self, vertex_type: FilletVertexType) {
        self.vertex_type = vertex_type;
    }

    /// `SetOriginalTParam` (`SetTParam(dT)` without snapping).
    pub fn set_original_t_param(&mut self, t: f64) {
        self.point_class.set_t_param(t, false);
    }

    /// `SetOriginalUV`.
    pub fn set_original_uv(&mut self, uv: Point2) {
        self.point_class.set_uv_param(uv);
    }

    /// `SetPointClass`.
    pub fn set_point_class(&mut self, point_class: PointClassType, object: Option<EntityRef>) {
        self.point_class.set_class_object(point_class, object);
        self.side_edge_near = None;
    }
}

/// The fillet members of a pseudo-B-rep edge use (`SmFilletEdgeuse`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct FilletEdgeuse {
    /// `m_pFilletGeom`: the fillet geometry owning this use.
    pub fillet_geom: Option<FilletGeomId>,
}

impl FilletEdgeuse {
    /// `GetFilletGeom`.
    #[must_use]
    pub const fn fillet_geom(&self) -> Option<FilletGeomId> {
        self.fillet_geom
    }
}

/// The fillet members of a pseudo-B-rep edge (`SmFilletEdge`).
#[derive(Debug, Clone, PartialEq)]
pub struct FilletEdge {
    /// `m_eType`.
    pub edge_type: FilletEdgeType,
    /// `m_dDeviation`: deviation of the curve.
    pub deviation: f64,
    /// `m_pOrigEdge`: the target B-rep edge this curve is on.
    pub orig_edge: Option<EdgeId>,
    /// `m_pOrigFace`: the target B-rep face this curve attaches to.
    pub orig_face: Option<FaceId>,
    /// `m_apSplitFaces`: the new target B-rep faces when `orig_face` was split by this
    /// edge.
    pub split_faces: Vec<FaceId>,
    /// `m_pCurveClass`: the classification of the rail.
    pub curve_class: Option<CurveClassification<FilletClassObject>>,
    /// `m_cpCorner`: the fillet corner that made this edge.
    pub corner: Option<FilletCornerId>,
    /// `m_eStatus`.
    pub status: FilStatus,
    /// `m_pFilletBrepEdge1`: the fillet B-rep edge matching this edge geometrically.
    pub fillet_brep_edge1: Option<EdgeId>,
    /// `m_pFilletBrepEdge2`: a second fillet B-rep edge, when this edge was split.
    pub fillet_brep_edge2: Option<EdgeId>,
    /// Not upstream: a rail link that lies on its original face's surface continued, off
    /// the face (a planned End's rail on its fixed face, beyond the edge it ends on). It
    /// bounds the round's sheet and is never put on the body.
    pub off_face: bool,
}

impl FilletEdge {
    /// The members `SmFilletEdge(SmFilletBrep*, SmFilletCorner*)` initialises
    /// (CO-PORTED from `blend.fillet_geom_p2`); the constructor itself is
    /// [`FilletBrep::new_fillet_edge`].
    #[must_use]
    pub const fn with_corner(corner: Option<FilletCornerId>) -> Self {
        Self {
            edge_type: FilletEdgeType::Unknown,
            deviation: 0.0,
            orig_edge: None,
            orig_face: None,
            split_faces: Vec::new(),
            curve_class: None,
            corner,
            status: FilStatus::Unprocessed,
            fillet_brep_edge1: None,
            fillet_brep_edge2: None,
            off_face: false,
        }
    }

    /// `GetCurveClass`.
    #[must_use]
    pub const fn curve_class(&self) -> Option<&CurveClassification<FilletClassObject>> {
        self.curve_class.as_ref()
    }

    /// `GetFilletBrepEdge`.
    #[must_use]
    pub const fn fillet_brep_edge(&self) -> Option<EdgeId> {
        self.fillet_brep_edge1
    }

    /// `GetFilletBrepEdges`: the non-null fillet B-rep edges, first then second.
    #[must_use]
    pub fn fillet_brep_edges(&self) -> Vec<EdgeId> {
        let mut edges = Vec::new();
        if let Some(e) = self.fillet_brep_edge1 {
            edges.push(e);
        }
        if let Some(e) = self.fillet_brep_edge2 {
            edges.push(e);
        }
        edges
    }

    /// `GetFilletCorner`.
    #[must_use]
    pub const fn fillet_corner(&self) -> Option<FilletCornerId> {
        self.corner
    }

    /// `GetFilletEdgeType`.
    #[must_use]
    pub const fn fillet_edge_type(&self) -> FilletEdgeType {
        self.edge_type
    }

    /// `GetName`: the type's name, or `None` for the types `GetName` leaves the buffer
    /// untouched for.
    #[must_use]
    pub const fn name(&self) -> Option<&'static str> {
        Some(match self.edge_type {
            FilletEdgeType::CrossSection => "SM_FE_CROSS_SECTION",
            FilletEdgeType::FilletXFillet => "SM_FE_FILLET_X_FILLET",
            FilletEdgeType::FilletXSideFace => "SM_FE_FILLET_X_SIDE_FACE",
            FilletEdgeType::RailRailInterpolation => "SM_FE_RAIL_RAIL_INTERPOLATION",
            FilletEdgeType::OnEdge => "SM_FE_ON_EDGE",
            FilletEdgeType::OnExtendEdge => "SM_FE_ON_EXTEND_EDGE",
            FilletEdgeType::FilletEnd => "SM_FE_FILLET_END",
            FilletEdgeType::SetbackRail => "SM_FE_SETBACK_RAIL",
            FilletEdgeType::RailExtension => "SM_FE_RAIL_EXTENSION",
            FilletEdgeType::Rail => "SM_FE_RAIL",
            _ => return None,
        })
    }

    /// `GetOriginalEdge`.
    #[must_use]
    pub const fn original_edge(&self) -> Option<EdgeId> {
        self.orig_edge
    }

    /// `GetOriginalFace`.
    #[must_use]
    pub const fn original_face(&self) -> Option<FaceId> {
        self.orig_face
    }

    /// `GetSplitFaces`.
    #[must_use]
    pub fn split_faces(&self) -> &[FaceId] {
        &self.split_faces
    }

    /// `GetStatus`.
    #[must_use]
    pub const fn status(&self) -> FilStatus {
        self.status
    }

    /// `SetCurveClass`.
    pub fn set_curve_class(&mut self, curve_class: Option<CurveClassification<FilletClassObject>>) {
        self.curve_class = curve_class;
    }

    /// Install an indexed classification with its explicit legacy namespace.
    ///
    /// # Errors
    /// Handle-conversion errors; no existing record is replaced on failure.
    pub fn set_indexed_curve_class(
        &mut self,
        class: Option<&CurveClassification<EntityRef>>,
    ) -> Result<()> {
        self.curve_class = class
            .map(|class| class.map_objects(&mut |o| Ok(FilletClassObject::Legacy(o))))
            .transpose()?;
        Ok(())
    }

    /// `SetFilletEdgeType`.
    pub fn set_fillet_edge_type(&mut self, edge_type: FilletEdgeType) {
        self.edge_type = edge_type;
    }

    /// `SetFilletCorner`.
    pub fn set_fillet_corner(&mut self, corner: Option<FilletCornerId>) {
        self.corner = corner;
    }

    /// `SetOriginalEdge`.
    pub fn set_original_edge(&mut self, edge: Option<EdgeId>) {
        self.orig_edge = edge;
    }

    /// `SetOriginalFace`.
    pub fn set_original_face(&mut self, face: Option<FaceId>) {
        self.orig_face = face;
    }

    /// `AddSplitFace` (`AddUnique`).
    pub fn add_split_face(&mut self, face: FaceId) {
        if !self.split_faces.contains(&face) {
            self.split_faces.push(face);
        }
    }

    /// `SetStatus`.
    pub fn set_status(&mut self, status: FilStatus) {
        self.status = status;
    }

    /// `ClearFilletBrepEdges`: clears each fillet B-rep edge pointer that is in
    /// `edges` (called when those edges were deleted).
    pub fn clear_fillet_brep_edges(&mut self, edges: &[EdgeId]) {
        for &e in edges {
            if self.fillet_brep_edge1 == Some(e) {
                self.fillet_brep_edge1 = None;
            }
            if self.fillet_brep_edge2 == Some(e) {
                self.fillet_brep_edge2 = None;
            }
        }
    }
}

/// The one physical storage location of a fillet surface.
#[derive(Debug, Clone)]
pub enum FilletSurfaceStorage {
    /// The geometry still owns the original surface before face installation.
    Owned(Box<Surface>),
    /// The actual face owns the original surface after installation.
    ManagedFace {
        /// The issued identity of the owning body (not an arena-offset namespace).
        body: crate::geom::object::ObjectRef,
        /// The face containing the actual surface, including a failed partial face.
        face: FaceId,
    },
}

/// The intermediate fillet B-rep that owns a transferred fillet surface, with the
/// identity `MakeFaceBrep` recorded for it in [`FilletSurfaceStorage::ManagedFace`]
/// (upstream reaches the face's surface through the retained pointer).
#[derive(Debug, Clone, Copy)]
pub struct FilletSurfaceOwner<B> {
    /// The issued identity of `body` (`key_of(EntityRef::Brep(..))` at installation).
    pub identity: crate::geom::object::ObjectRef,
    /// The body (`&Brep` or `&mut Brep`).
    pub body: B,
}

const OP_FILLET_SURFACE: &str = "blend::fillet_geom::fillet_surface";

/// The owning body of a transferred surface recorded as `body`, or an error when the
/// caller passed none or another body.
fn managed_owner<B>(
    owner: Option<FilletSurfaceOwner<B>>,
    body: crate::geom::object::ObjectRef,
) -> Result<B> {
    let owner = owner.ok_or_else(|| {
        SolidError::invalid_input(
            OP_FILLET_SURFACE,
            "transferred fillet surface needs its owning body",
        )
    })?;
    if owner.identity != body {
        return Err(SolidError::invalid_input(
            OP_FILLET_SURFACE,
            "fillet surface names a foreign managed body",
        ));
    }
    Ok(owner.body)
}

/// The geometry of one fillet surface (`SmFilletGeom`): two rails, the optional centre
/// line, the fillet surface and the records of the topology built on it.
#[derive(Debug, Clone)]
pub struct FilletGeom {
    /// `m_eType`.
    pub geom_type: FilletGeomType,
    /// `m_pFilletSolver`: the solver defining the implicit geometry.
    pub solver: Option<FilletSolverId>,
    /// `m_vRails[2]`: the 3D rails (pseudo-B-rep edges).
    pub rails: [Option<EdgeId>; 2],
    /// `m_vOtherRails1`: rail edges appended to rail 0.
    pub other_rails1: Vec<EdgeId>,
    /// `m_vOtherRails2`: rail edges appended to rail 1.
    pub other_rails2: Vec<EdgeId>,
    /// `m_pCenterLineCurve`.
    pub center_line_curve: Option<Curve>,
    /// `m_pFilletSurface` (`SM_FILLETSURF_TYPE` is `SmSurface`).
    pub fillet_surface: Option<FilletSurfaceStorage>,
    /// `m_pOffSurfs[2]`: this geometry's own offset surfaces (may differ from the
    /// solver's).
    pub off_surfs: [Option<OffsetSurface>; 2],
    /// `m_dOrientations[2]`: offset directions, `+-1.0`.
    pub orientations: [f64; 2],
    /// `m_dDeviations[2]`: deviation of each 3D rail from its surface.
    pub deviations: [f64; 2],
    /// `m_bCapped[2]`: whether each end required capping.
    pub capped: [bool; 2],
    /// Not upstream: the face of the body that cuts this geometry in the merge, where it is
    /// a piece of a planned End that the end face crosses before the last piece.
    pub end_cut: Option<FaceId>,
    /// `m_bNeedSplit`.
    pub need_split: bool,
    /// `m_eStatus`.
    pub status: FilStatus,
    /// `m_vEdges`: the edges this geometry owns (other than rails).
    pub edges: Vec<EdgeId>,
    /// `m_vVertices`: the vertices this geometry owns.
    pub vertices: Vec<VertexId>,
    /// `m_vRefEUs`: every referenced edge use.
    pub ref_eus: Vec<EdgeuseId>,
    /// `m_vSideEUs`: the side curves' edge uses (excluding rails).
    pub side_eus: Vec<EdgeuseId>,
    /// Not upstream (tangency-labs/solidcore#2489): the surface was built by the round's
    /// exact class ([`crate::blend::fillet_exact::calc_exact_fillet_geom`]), not traced.
    /// Read only by the check that every blend face is a definition
    /// ([`crate::blend::definition_check`]).
    pub exact_class: bool,
}

impl FilletGeom {
    /// `SmFilletGeom(pFilletSolver, eType)` (CO-PORTED from `blend.fillet_geom_p5`):
    /// no rails, curves or surface, unprocessed; with a solver, copies of its offset
    /// surfaces. The solver is its `SmFilletSolver` base (the constructor reads only
    /// `GetSurface(i)`), so any solver class passes its base.
    ///
    /// # Errors
    ///
    /// [`SolidError::Unported`] from copying a solver offset surface
    /// (`SmOffsetSurface::Copy`); any other failed copy leaves that slot `None`.
    pub fn new(
        k: &Kernel,
        solver: Option<(FilletSolverId, &FilletSolver)>,
        geom_type: FilletGeomType,
    ) -> Result<Self> {
        let mut off_surfs = [None, None];
        for (slot, i) in off_surfs.iter_mut().zip(0..2usize) {
            if let Some((_, fs)) = solver {
                *slot = match fs.surface(i)?.map(|slot| &slot.surface) {
                    // SmOffsetSurface::Copy() returns an SmSurface*, not SmOffsetSurface*;
                    // its status is ignored, so a failed copy leaves NULL
                    Some(off_srf) => match offset_surface_copy(k, off_srf) {
                        Ok(new_surf) => Some(new_surf),
                        Err(e) if e.is_unported_or_cancelled() => return Err(e),
                        Err(_) => None,
                    },
                    None => None,
                };
            }
        }
        Ok(Self {
            geom_type,
            solver: solver.map(|(id, _)| id),
            rails: [None, None],
            other_rails1: Vec::new(),
            other_rails2: Vec::new(),
            center_line_curve: None,
            fillet_surface: None,
            off_surfs,
            orientations: [0.0, 0.0],
            deviations: [0.0, 0.0],
            capped: [false, false],
            end_cut: None,
            need_split: false,
            status: FilStatus::Unprocessed,
            edges: Vec::new(),
            vertices: Vec::new(),
            ref_eus: Vec::new(),
            side_eus: Vec::new(),
            exact_class: false,
        })
    }

    /// `AddReferencedFilletEdgeuse` (`AddUnique`).
    pub fn add_referenced_fillet_edgeuse(&mut self, eu: EdgeuseId) {
        if !self.ref_eus.contains(&eu) {
            self.ref_eus.push(eu);
        }
    }

    /// `AddSideFilletEdgeuse` (`AddUnique`).
    pub fn add_side_fillet_edgeuse(&mut self, eu: EdgeuseId) {
        if !self.side_eus.contains(&eu) {
            self.side_eus.push(eu);
        }
    }

    /// `GetFilletGeomType`.
    #[must_use]
    pub const fn fillet_geom_type(&self) -> FilletGeomType {
        self.geom_type
    }

    /// `GetFilletSolver`.
    #[must_use]
    pub const fn fillet_solver(&self) -> Option<FilletSolverId> {
        self.solver
    }

    /// `GetStatus`.
    #[must_use]
    pub const fn status(&self) -> FilStatus {
        self.status
    }

    /// `GetSplitFlag`.
    #[must_use]
    pub const fn split_flag(&self) -> bool {
        self.need_split
    }

    /// `GetFilletEdges`: appends the owned edges to `edges`.
    pub fn fillet_edges(&self, edges: &mut Vec<EdgeId>) {
        edges.extend_from_slice(&self.edges);
    }

    /// The B-spline base of the actual retained centerline, for base-only callers.
    /// Virtual operations must use [`Self::center_line_geometry`] to retain analytic state.
    #[must_use]
    pub fn center_line_curve(&self) -> Option<&BSplineCurve> {
        use crate::curve::curve::CurveKind;
        match self.center_line_curve.as_ref()?.kind() {
            CurveKind::BSpline(curve) => Some(curve),
            CurveKind::Line(curve) => Some(curve.base()),
            CurveKind::Ellipse(curve) => Some(curve.base()),
            CurveKind::Hyperbola(curve) => Some(curve.base()),
            CurveKind::Parabola(curve) => Some(curve.base()),
            _ => None,
        }
    }

    /// `GetCenterLineCurve`: the actual object, including its analytic derived type.
    #[must_use]
    pub const fn center_line_geometry(&self) -> Option<&Curve> {
        self.center_line_curve.as_ref()
    }

    /// `GetFilletSurface() != NULL`: whether the geometry has a fillet surface, owned
    /// here or already transferred into a face (the pointer upstream keeps either way).
    #[must_use]
    pub const fn has_fillet_surface(&self) -> bool {
        self.fillet_surface.is_some()
    }

    /// `GetFilletSurface()`: the fillet surface, owned here or, after `MakeFaceBrep`
    /// transferred it, the surface of its face in the intermediate fillet B-rep.
    ///
    /// `owner` is that B-rep with the identity `MakeFaceBrep` recorded for it. Callers
    /// that run before any face is made pass `None` (no owning body exists yet).
    ///
    /// # Errors
    /// [`SolidError::InvalidInput`] for a transferred surface when `owner` is `None` or
    /// names another body; the face's own lookup errors, and
    /// [`BlendFailure::BoundSurfaceRemoved`] at the face (`SM_ERR_NULL_POINTER`) when the
    /// caller's `owner` body no longer has a surface on that face.
    pub fn fillet_surface<'a>(
        &'a self,
        owner: Option<FilletSurfaceOwner<&'a Brep>>,
    ) -> Result<Option<&'a Surface>> {
        match self.fillet_surface.as_ref() {
            None => Ok(None),
            Some(FilletSurfaceStorage::Owned(surface)) => Ok(Some(surface)),
            Some(FilletSurfaceStorage::ManagedFace { body, face }) => {
                let owner = managed_owner(owner, *body)?;
                Ok(Some(
                    owner
                        .face(*face)?
                        .surface
                        .as_ref()
                        .ok_or_else(|| bound_surface_removed(*face))?,
                ))
            }
        }
    }

    /// `GetFilletSurface()` for writing: the surface owned here or, once transferred,
    /// the surface of its face in `owner` (see [`Self::fillet_surface`]).
    ///
    /// # Errors
    /// As [`Self::fillet_surface`].
    pub fn fillet_surface_mut<'a>(
        &'a mut self,
        owner: Option<FilletSurfaceOwner<&'a mut Brep>>,
    ) -> Result<Option<&'a mut Surface>> {
        match self.fillet_surface.as_mut() {
            None => Ok(None),
            Some(FilletSurfaceStorage::Owned(surface)) => Ok(Some(surface)),
            Some(FilletSurfaceStorage::ManagedFace { body, face }) => {
                let owner = managed_owner(owner, *body)?;
                Ok(Some(
                    owner
                        .face_mut(*face)?
                        .surface
                        .as_mut()
                        .ok_or_else(|| bound_surface_removed(*face))?,
                ))
            }
        }
    }

    /// `GetRail(lRailIndex)`; `None` for an index past the two rails (upstream reads
    /// out of bounds).
    #[must_use]
    pub fn rail(&self, rail_index: usize) -> Option<EdgeId> {
        self.rails.get(rail_index).copied().flatten()
    }

    /// (Not upstream; #19502, #23835) The side (0 or 1) whose rails hold `rail`, its main rail
    /// or one of its other rails; `None` for a rail not this geometry's.
    #[must_use]
    pub fn rail_side(&self, rail: EdgeId) -> Option<usize> {
        (0..2).find(|&side| {
            self.rail(side) == Some(rail)
                || if side == 0 {
                    self.other_rails1.contains(&rail)
                } else {
                    self.other_rails2.contains(&rail)
                }
        })
    }

    /// (Not upstream; #19502, #23835) Puts `pieces`, split off the end of `rail` in the order
    /// they follow it, among the other rails of `rail`'s side right after it: before the
    /// side's other rails when `rail` is the side's main rail. A side's rails then still run
    /// in order from the main rail's start, as the face reads them
    /// (`FilletBrep::make_face_brep`). `false`, and nothing changed, for a rail not this
    /// geometry's.
    pub fn insert_rail_pieces_after(
        &mut self,
        rail: EdgeId,
        pieces: impl IntoIterator<Item = EdgeId>,
    ) -> bool {
        let Some(side) = self.rail_side(rail) else {
            return false;
        };
        let others = if side == 0 {
            &mut self.other_rails1
        } else {
            &mut self.other_rails2
        };
        let at = others.iter().position(|&o| o == rail).map_or(0, |k| k + 1);
        *others = others
            .iter()
            .take(at)
            .copied()
            .chain(pieces)
            .chain(others.iter().skip(at).copied())
            .collect();
        true
    }

    /// `GetOffsetSurface(lRailIndex)`: this geometry's offset surface for the rail,
    /// else the solver's (`SmFilletSolver::GetSurface`, read from the co-ported
    /// `solver`, the geometry's [`FilletSolver`]).
    ///
    /// # Errors
    ///
    /// [`BlendFailure::FilletSetUpInvalid`] ([`FilletSetUp::RailOffsetSurface`],
    /// `SM_ERR_NULL_POINTER`) when the fallback is needed and the caller passed no
    /// `solver` (upstream dereferences `NULL`); [`SolidError::InvalidInput`] for a rail
    /// index past the two rails (upstream reads out of bounds).
    pub fn offset_surface<'a>(
        &'a self,
        rail_index: usize,
        solver: Option<&'a FilletSolver>,
    ) -> Result<Option<&'a OffsetSurface>> {
        let own = self
            .off_surfs
            .get(rail_index)
            .ok_or_else(|| SolidError::invalid_input(OP_OFFSET, "rail index past 1"))?;
        if let Some(s) = own {
            return Ok(Some(s));
        }
        let fs = solver.ok_or_else(|| no_solver_passed(OP_OFFSET))?;
        Ok(fs.surface(rail_index)?.map(|slot| &slot.surface))
    }

    /// `SetOffsetSurface(lWhichSrf, pNewOffSrf)`: replaces (deleting) the rail's offset
    /// surface.
    ///
    /// # Errors
    ///
    /// [`SolidError::Upstream`] (`SM_ERR_INVALID_INPUT`) for a rail index past 1.
    pub fn set_offset_surface(
        &mut self,
        which: usize,
        new_off_srf: Option<OffsetSurface>,
    ) -> Result<()> {
        let slot = self.off_surfs.get_mut(which).ok_or_else(|| {
            SolidError::invalid_input(OP_SET_OFFSET, "offset surface index above 1")
        })?;
        *slot = new_off_srf;
        Ok(())
    }

    /// `SetFilletSurface`.
    pub fn set_fillet_surface(&mut self, surface: Option<Surface>) {
        self.fillet_surface = surface.map(|surface| FilletSurfaceStorage::Owned(Box::new(surface)));
        // (not upstream, #2489) a new surface is traced unless its exact class marks it
        self.exact_class = false;
    }

    /// `SetFilletGeomType`.
    pub fn set_fillet_geom_type(&mut self, geom_type: FilletGeomType) {
        self.geom_type = geom_type;
    }

    /// `SetRail(lIndex, pRailE)`; an index past the two rails is ignored (upstream
    /// writes out of bounds).
    pub fn set_rail(&mut self, index: usize, rail: Option<EdgeId>) {
        if let Some(slot) = self.rails.get_mut(index) {
            *slot = rail;
        }
    }
}

// ---- the pseudo B-rep ----------------------------------------------------------------

/// The pseudo B-rep holding the fillet edges and vertices (`SmFilletBrep`), with the
/// fillet members of its topology records and the fillet geometries referenced from
/// them.
#[derive(Debug)]
pub struct FilletBrep {
    /// The topology records (`SmBrep`).
    brep: Brep,
    /// `m_pEdgeListHead`'s list, in list order.
    edge_list: Vec<EdgeId>,
    vertices: BTreeMap<VertexId, FilletVertex>,
    edges: BTreeMap<EdgeId, FilletEdge>,
    edgeuses: BTreeMap<EdgeuseId, FilletEdgeuse>,
    vertexuses: BTreeMap<VertexuseId, FilletVertexuse>,
    geoms: Vec<FilletGeom>,
    /// `m_bEditingEnabled`.
    editing_enabled: bool,
    /// Not upstream: the knees of the end ribs built at tangent ends
    /// ([`FilletBrep::note_end_rib_knee`]).
    end_rib_knees: Vec<EndRibKnee>,
    /// Not upstream (tangency-labs/solidcraft#46261): whether a rail's end is looked for past a
    /// vertex where a line splits its face and the end face together
    /// ([`FilletBrep::set_ends_past_split_faces`]).
    ends_past_split_faces: bool,
    /// Whether a rail's search came to such a vertex ([`FilletBrep::met_split_faces`]).
    met_split_faces: bool,
}

/// Not upstream: the middle point of each of a list of B-rep edges, found at the first ask.
/// Every fillet edge is matched against every edge of the fillet B-rep by its middle, so
/// without them each middle is evaluated once a fillet edge. Good for one list of edges, by
/// place in it, while their body does not change.
#[derive(Debug, Default)]
pub struct EdgeMiddles(Vec<Option<Point3>>);

impl EdgeMiddles {
    /// The middle of `edge`, the list's edge at place `at`; `None` for one without a curve.
    ///
    /// # Errors
    /// The curve evaluation's, each time it is asked.
    fn middle(&mut self, k: &Kernel, at: usize, edge: &Edge) -> Result<Option<Point3>> {
        if let Some(&Some(known)) = self.0.get(at) {
            return Ok(Some(known));
        }
        let Some(curve) = edge.curve.as_ref() else {
            return Ok(None);
        };
        let middle = curve.evaluate_point(k, edge.interval.evaluate(0.5))?;
        if self.0.len() <= at {
            self.0.resize(at + 1, None);
        }
        if let Some(slot) = self.0.get_mut(at) {
            *slot = Some(middle);
        }
        Ok(Some(middle))
    }
}

/// Not upstream: the fillet's edges and vertices on one target face
/// ([`FilletBrep::members_on`]): all that a split of that face can move to its new half.
#[derive(Debug, Default)]
pub(crate) struct FaceMembers {
    /// The edges whose original face it is, in id order.
    edges: Vec<EdgeId>,
    /// The vertices classified to it, in id order.
    vertices: Vec<VertexId>,
}

impl FaceMembers {
    /// Whether the fillet edge `e` is on the face.
    pub(crate) fn has_edge(&self, e: EdgeId) -> bool {
        self.edges.binary_search(&e).is_ok()
    }

    /// Whether the fillet vertex `v` is on the face.
    pub(crate) fn has_vertex(&self, v: VertexId) -> bool {
        self.vertices.binary_search(&v).is_ok()
    }
}

/// Not upstream: the knee of a round's end rib at a tangent end its end surface crosses at
/// a small angle (`tangent_end_rib::TangentEndRib::knee`), as points of the rib, which the
/// result's edge along the rib is found by once the fillet faces are in the target.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EndRibKnee {
    /// The rib's tangent end.
    pub tangent_end: Point3,
    /// The rib's point where the knee ends.
    pub at: Point3,
}

impl Default for FilletBrep {
    /// [`FilletBrep::new`] (editing enabled, as `SmFilletBrep()` leaves it).
    fn default() -> Self {
        Self::new()
    }
}

impl FilletBrep {
    /// `SmFilletBrep()` (CO-PORTED from `blend.fillet_geom_p6`): an empty B-rep with
    /// editing enabled and `SmBrep()`'s infinite void region
    /// ([`Brep::new_with_infinite_region`]; see the module's Constructors).
    #[must_use]
    pub fn new() -> Self {
        // (cannot fail on an empty B-rep; were it to, the region stays missing and
        // `new_fillet_edgeuse` refuses it as the null upstream never has)
        let brep = Brep::new_with_infinite_region().unwrap_or_else(|_| Brep::new());
        Self {
            brep,
            edge_list: Vec::new(),
            vertices: BTreeMap::new(),
            edges: BTreeMap::new(),
            edgeuses: BTreeMap::new(),
            vertexuses: BTreeMap::new(),
            geoms: Vec::new(),
            editing_enabled: true,
            end_rib_knees: Vec::new(),
            ends_past_split_faces: false,
            met_split_faces: false,
        }
    }

    /// Not upstream (tangency-labs/solidcraft#46261): whether the search for a rail's end goes on
    /// past a vertex where a line splits the rail's face and the end face together
    /// ([`side_edgeuse_across_both_faces`]). Off by default: the search is then the one it was
    /// before, and only notes that it came to a vertex that may be one
    /// ([`FilletBrep::met_split_faces`]).
    ///
    /// [`side_edgeuse_across_both_faces`]:
    ///     crate::blend::blend_corner::end::side_edgeuse_across_both_faces
    pub fn set_ends_past_split_faces(&mut self, on: bool) {
        self.ends_past_split_faces = on;
    }

    /// Whether the search goes on past such a vertex ([`FilletBrep::set_ends_past_split_faces`]).
    pub(crate) const fn ends_past_split_faces(&self) -> bool {
        self.ends_past_split_faces
    }

    /// Notes what [`FilletBrep::met_split_faces`] says.
    pub(crate) fn note_split_faces(&mut self) {
        self.met_split_faces = true;
    }

    /// Whether a search came to a vertex that may be such a one, or, with
    /// [`FilletBrep::set_ends_past_split_faces`] on, went on past one.
    #[must_use]
    pub const fn met_split_faces(&self) -> bool {
        self.met_split_faces
    }

    /// Not upstream: notes the knee of an end rib just built ([`EndRibKnee`]).
    pub fn note_end_rib_knee(&mut self, knee: EndRibKnee) {
        self.end_rib_knees.push(knee);
    }

    /// Not upstream: the knees noted ([`FilletBrep::note_end_rib_knee`]), taken out.
    pub fn take_end_rib_knees(&mut self) -> Vec<EndRibKnee> {
        std::mem::take(&mut self.end_rib_knees)
    }

    /// `m_bEditingEnabled`.
    #[must_use]
    pub const fn editing_enabled(&self) -> bool {
        self.editing_enabled
    }

    /// The topology records.
    #[must_use]
    pub const fn brep(&self) -> &Brep {
        &self.brep
    }

    /// The topology records, for the friend writes of construction (the fillet corner
    /// and solver units build the pseudo B-rep's topology).
    pub fn brep_mut(&mut self) -> &mut Brep {
        &mut self.brep
    }

    /// `m_pEdgeListHead`'s edges in list order.
    #[must_use]
    pub fn edge_list(&self) -> &[EdgeId] {
        &self.edge_list
    }

    /// The fillet vertices in id order.
    pub fn fillet_vertices(&self) -> impl Iterator<Item = (VertexId, &FilletVertex)> + '_ {
        self.vertices.iter().map(|(&id, v)| (id, v))
    }

    /// The fillet geometries in id order.
    #[must_use]
    pub fn geoms(&self) -> &[FilletGeom] {
        &self.geoms
    }

    /// Records the fillet members of the pseudo-B-rep vertex `v` (a friend write of
    /// construction: `new (pPseudoBrep) SmFilletVertex(..)`).
    pub fn insert_fillet_vertex(&mut self, v: VertexId, record: FilletVertex) {
        self.vertices.insert(v, record);
    }

    /// Records the fillet members of the pseudo-B-rep edge `e` without adding it to
    /// [`FilletBrep::edge_list`] (a friend write of construction).
    pub fn insert_fillet_edge(&mut self, e: EdgeId, record: FilletEdge) {
        self.edges.insert(e, record);
    }

    /// Records the fillet members of the pseudo-B-rep edge use `eu` (a friend write of
    /// construction).
    pub fn insert_fillet_edgeuse(&mut self, eu: EdgeuseId, record: FilletEdgeuse) {
        self.edgeuses.insert(eu, record);
    }

    /// Records the fillet members of the pseudo-B-rep vertex use `vu` (a friend write
    /// of construction).
    pub fn insert_fillet_vertexuse(&mut self, vu: VertexuseId, record: FilletVertexuse) {
        self.vertexuses.insert(vu, record);
    }

    /// Stores a fillet geometry and returns its id.
    pub fn add_geom(&mut self, geom: FilletGeom) -> FilletGeomId {
        let id = FilletGeomId(self.geoms.len() as u32);
        self.geoms.push(geom);
        id
    }

    /// `SmFilletEdge(SmFilletBrep*, SmFilletCorner*)` (CO-PORTED from
    /// `blend.fillet_geom_p2`): a new pseudo-B-rep edge between `start` and `end`
    /// (`SmEdge()`: no curve, no uses), its fillet members, added to the edge list
    /// (`pPseudoBrep->AddEdge(this)`).
    ///
    /// # Errors
    ///
    /// Those of [`Brep::add_edge`].
    pub fn new_fillet_edge(
        &mut self,
        start: VertexId,
        end: VertexId,
        corner: Option<FilletCornerId>,
    ) -> Result<EdgeId> {
        let e = self.brep.add_edge(start, end)?;
        // SmEdge(): m_sZoneTol3d(0.0)
        self.brep.edge_mut(e)?.tolerance = 0.0;
        self.edges.insert(e, FilletEdge::with_corner(corner));
        self.add_edge(e);
        Ok(e)
    }

    /// `SmFilletEdgeuse(SmFilletBrep*)`: a new edge use connected to the first shell of
    /// the pseudo B-rep's infinite region (made with `MakeShellVertexTopology` when the
    /// region has none).
    ///
    /// # Errors
    ///
    /// The errors of `SmBrep::MakeShellVertexTopology` when the region has no shell;
    /// a blend failure (`SM_ERR_NULL_POINTER`) without an infinite region
    /// (upstream dereferences it; `SmBrep()` always makes one); a blend failure
    /// (`SM_ERR_NULL_POINTER`) when the region still has no shell (upstream reads
    /// `sShells[0]` of an empty array).
    pub fn new_fillet_edgeuse(&mut self) -> Result<EdgeuseId> {
        // upstream dereferences m_pInfiniteRegion unchecked: SmFilletBrep() runs SmBrep(),
        // which always creates the infinite region, so it is never NULL there
        let Some(reg) = infinite_region(&self.brep) else {
            return Err(broken_link(OP_EDGEUSE, NO_INFINITE_REGION));
        };
        let mut shells = region_shells(&self.brep, reg)?;
        if shells.is_empty() {
            // Just an artifact vertex
            let (_shell, _new_v) = make_shell_vertex_topology(&mut self.brep, reg)?;
            shells = region_shells(&self.brep, reg)?;
        }
        let shell = *shells
            .first()
            .ok_or_else(|| broken_link(OP_EDGEUSE, NO_SHELL_AFTER_MAKE))?;
        // SmEdgeuse(), then m_pSorLU = sShells[0], m_tEdgeuseType = SmShell_TYPE
        let eu = self.brep.add_edgeuse_record(Edgeuse {
            owner: EdgeuseOwner::Shell(Some(shell)),
            ..Edgeuse::default()
        })?;
        // m_pFilletGeom(NULL)
        self.edgeuses.insert(eu, FilletEdgeuse::default());
        Ok(eu)
    }

    /// `SmFilletBrep::AddEdge`: appends the edge to the edge list (`PostInsert`).
    pub fn add_edge(&mut self, e: EdgeId) {
        self.edge_list.push(e);
    }

    /// `SmFilletBrep::RemoveEdge`: unlinks the edge from the edge list (the record is
    /// kept).
    pub fn remove_edge(&mut self, e: EdgeId) {
        self.edge_list.retain(|&x| x != e);
    }

    /// Not upstream: what lies on the target face `face` ([`FaceMembers`]), read off the
    /// records in one pass.
    pub(crate) fn members_on(&self, face: FaceId) -> FaceMembers {
        let target = Some(EntityRef::Face(face));
        FaceMembers {
            edges: self
                .edges
                .iter()
                .filter(|(_, edge)| edge.original_face() == Some(face))
                .map(|(&e, _)| e)
                .collect(),
            vertices: self
                .vertices
                .iter()
                .filter(|(_, v)| {
                    v.point_class.face_object() == target || v.point_class.face() == target
                })
                .map(|(&v, _)| v)
                .collect(),
        }
    }

    /// The fillet members of vertex `v`.
    ///
    /// # Errors
    ///
    /// [`SolidError::NotFound`] when `v` is not a fillet vertex.
    pub fn fillet_vertex(&self, v: VertexId) -> Result<&FilletVertex> {
        self.vertices.get(&v).ok_or(SolidError::NotFound {
            operation: OP_VERTEX,
            entity: EntityRef::Vertex(v),
        })
    }

    /// The fillet members of vertex `v`, for writing.
    ///
    /// # Errors
    ///
    /// [`SolidError::NotFound`] when `v` is not a fillet vertex.
    pub fn fillet_vertex_mut(&mut self, v: VertexId) -> Result<&mut FilletVertex> {
        self.vertices.get_mut(&v).ok_or(SolidError::NotFound {
            operation: OP_VERTEX,
            entity: EntityRef::Vertex(v),
        })
    }

    /// The fillet members of edge `e`.
    ///
    /// # Errors
    ///
    /// [`SolidError::NotFound`] when `e` is not a fillet edge.
    pub fn fillet_edge(&self, e: EdgeId) -> Result<&FilletEdge> {
        self.edges.get(&e).ok_or(SolidError::NotFound {
            operation: OP_EDGE,
            entity: EntityRef::Edge(e),
        })
    }

    /// The fillet members of edge `e`, for writing.
    ///
    /// # Errors
    ///
    /// [`SolidError::NotFound`] when `e` is not a fillet edge.
    pub fn fillet_edge_mut(&mut self, e: EdgeId) -> Result<&mut FilletEdge> {
        self.edges.get_mut(&e).ok_or(SolidError::NotFound {
            operation: OP_EDGE,
            entity: EntityRef::Edge(e),
        })
    }

    /// Lend actual pseudo topology and its attached rail classification separately.
    ///
    /// # Errors
    /// Missing rail/classification, or the callback's error with partial writes retained.
    pub fn with_rail_classification<T>(
        &mut self,
        rail: EdgeId,
        call: impl FnOnce(&Brep, &mut CurveClassification<FilletClassObject>) -> Result<T>,
    ) -> Result<T> {
        let record = self.edges.get_mut(&rail).ok_or_else(|| {
            SolidError::invalid_input(
                "blend::fillet_geom::with_rail_classification",
                "fillet edge is not live",
            )
        })?;
        let class = record.curve_class.as_mut().ok_or_else(|| {
            broken_link(
                "blend::fillet_geom::with_rail_classification",
                RAIL_NOT_CLASSIFIED,
            )
        })?;
        call(&self.brep, class)
    }

    /// The fillet members of edge use `eu`.
    ///
    /// # Errors
    ///
    /// [`SolidError::NotFound`] when `eu` is not a fillet edge use.
    pub fn fillet_edgeuse(&self, eu: EdgeuseId) -> Result<&FilletEdgeuse> {
        self.edgeuses.get(&eu).ok_or(SolidError::NotFound {
            operation: OP_EDGEUSE,
            entity: EntityRef::Edgeuse(eu),
        })
    }

    /// The fillet members of vertex use `vu`.
    ///
    /// # Errors
    ///
    /// [`SolidError::NotFound`] when `vu` is not a fillet vertex use.
    pub fn fillet_vertexuse(&self, vu: VertexuseId) -> Result<&FilletVertexuse> {
        self.vertexuses.get(&vu).ok_or(SolidError::NotFound {
            operation: OP_VERTEXUSE,
            entity: EntityRef::Vertexuse(vu),
        })
    }

    /// The fillet members of vertex use `vu`, for writing.
    ///
    /// # Errors
    ///
    /// [`SolidError::NotFound`] when `vu` is not a fillet vertex use.
    pub fn fillet_vertexuse_mut(&mut self, vu: VertexuseId) -> Result<&mut FilletVertexuse> {
        self.vertexuses.get_mut(&vu).ok_or(SolidError::NotFound {
            operation: OP_VERTEXUSE,
            entity: EntityRef::Vertexuse(vu),
        })
    }

    /// The fillet geometry `g`.
    ///
    /// # Errors
    ///
    /// [`SolidError::InvalidInput`] for an unknown id.
    pub fn geom(&self, g: FilletGeomId) -> Result<&FilletGeom> {
        self.geoms
            .get(g.0 as usize)
            .ok_or_else(|| SolidError::invalid_input(OP_GEOM, "unknown fillet geometry"))
    }

    /// Not upstream: the rail of geometry `g`'s side `side` that lies on the face it rolls
    /// on: its main rail, or where that one is a link off the face
    /// ([`FilletEdge::off_face`]), the first of the side's other links that is not. `None`
    /// where the side has no rail, or none on its face, and for a `side` that is neither 0
    /// nor 1, as [`FilletGeom::rail`].
    ///
    /// # Errors
    ///
    /// [`SolidError::InvalidInput`] for an unknown id; [`SolidError::NotFound`] for a rail
    /// that is not a fillet edge.
    pub fn rail_on_face(&self, g: FilletGeomId, side: usize) -> Result<Option<EdgeId>> {
        let geom = self.geom(g)?;
        let others = match side {
            0 => &geom.other_rails1,
            1 => &geom.other_rails2,
            _ => return Ok(None),
        };
        for rail in geom.rail(side).into_iter().chain(others.iter().copied()) {
            if !self.fillet_edge(rail)?.off_face {
                return Ok(Some(rail));
            }
        }
        Ok(None)
    }

    /// The fillet geometry `g`, for writing.
    ///
    /// # Errors
    ///
    /// [`SolidError::InvalidInput`] for an unknown id.
    pub fn geom_mut(&mut self, g: FilletGeomId) -> Result<&mut FilletGeom> {
        self.geoms
            .get_mut(g.0 as usize)
            .ok_or_else(|| SolidError::invalid_input(OP_GEOM, "unknown fillet geometry"))
    }

    // ---- SmFilletVertexuse ----------------------------------------------------------

    /// `SmFilletVertexuse::SetProperty(pEU)`: the vertex use becomes the use at the
    /// start of edge use `eu` (`m_tVertexuseType = SmEdgeuse_TYPE`, `m_pSorLUorEU`).
    ///
    /// # Errors
    ///
    /// [`SolidError::NotFound`] for a dangling vertex use id.
    pub fn set_vertexuse_property(&mut self, vu: VertexuseId, eu: EdgeuseId) -> Result<()> {
        self.brep.vertexuse_mut(vu)?.owner = VertexuseOwner::Edgeuse(Some(eu));
        Ok(())
    }

    // ---- SmFilletVertex -------------------------------------------------------------

    /// `SmFilletVertex::GetPoint` (`m_vPoint`).
    ///
    /// # Errors
    ///
    /// [`SolidError::NotFound`] for a dangling id.
    pub fn vertex_point(&self, v: VertexId) -> Result<Point3> {
        Ok(self.brep.vertex(v)?.point)
    }

    /// `SmFilletVertex::~SmFilletVertex`: deletes the vertex's vertex uses (unlinking
    /// them from the vertex, `SmTopology::~SmTopology`) and clears the mate pointers
    /// pointing back at it; then drops the fillet members (the `SmVertex` record stays
    /// in the arena, unreferenced).
    ///
    /// # Errors
    ///
    /// [`SolidError::NotFound`] when `v` is not a fillet vertex.
    pub fn delete_fillet_vertex(&mut self, v: VertexId) -> Result<()> {
        let record = self.fillet_vertex(v)?.clone();

        // delete all vertexuses
        let uses = vertexuses(&self.brep, v)?;
        for vu in uses {
            self.vertexuses.remove(&vu);
            // ~SmTopology: m_pListOwner->Remove(this)
            self.brep.vertex_mut(v)?.vertexuses.retain(|&x| x != vu);
        }

        // clear mate pointers
        for mate in record.mates.into_iter().flatten() {
            if let Some(m) = self.vertices.get_mut(&mate) {
                if m.mates.first().copied().flatten() == Some(v) {
                    m.set_mate(0, None);
                } else if m.mates.get(1).copied().flatten() == Some(v) {
                    m.set_mate(1, None);
                }
            }
        }

        self.vertices.remove(&v);
        Ok(())
    }

    /// `SmFilletVertex::CalcVertOnVert`: a vertex of type `SM_FV_ON_VERTEX` takes the
    /// position of the target B-rep vertex its classification maps to and is
    /// processed.
    ///
    /// # Errors
    ///
    /// [`SolidError::InvalidInput`] when the classification object is not a vertex
    /// (upstream casts blindly); [`SolidError::NotFound`] for dangling ids.
    pub fn calc_vert_on_vert(&mut self, v: VertexId, target: &Brep) -> Result<()> {
        let point = match self.fillet_vertex(v)?.point_class_object() {
            Some(EntityRef::Vertex(tv)) => target.vertex(tv)?.point,
            Some(_) => {
                return Err(SolidError::invalid_input(
                    OP_VERT_ON_VERT,
                    "classification object is not a vertex",
                ))
            }
            None => return Err(broken_link(OP_VERT_ON_VERT, VERTEX_NOT_CLASSIFIED)),
        };
        self.set_vertex_point(v, point)?;
        self.fillet_vertex_mut(v)?.set_status(FilStatus::Processed);
        Ok(())
    }

    /// `SmVertex::SetPoint`: `Notify(SM_NO_CHANGE_GEOMETRY)` resets the cached gaps of
    /// every vertex use of the vertex, then the point is stored.
    pub(crate) fn set_vertex_point(&mut self, v: VertexId, point: Point3) -> Result<()> {
        for vu in self.brep.vertex(v)?.vertexuses.clone() {
            let vu = self.brep.vertexuse_mut(vu)?;
            vu.vertex_edge_gap.reset();
            vu.vertex_face_gap.reset();
        }
        self.brep.vertex_mut(v)?.point = point;
        Ok(())
    }

    /// `SmFilletVertex::CalcCliffRailIntEdge`: sets the vertex to the intersection of
    /// the fillet surface with the target B-rep curve of the edge use its
    /// classification maps to, within `this_approx_tol_3d`, and marks it processed.
    ///
    /// # Errors
    ///
    /// [`SolidError::InvalidInput`] when the classification object is not an edge use
    /// (upstream casts blindly); a blend failure (`SM_ERR_NULL_POINTER`) for
    /// an edge without a curve; `SM_ERR` when no intersection is found; those of
    /// [`Surface::global_curve_intersect`].
    pub fn calc_cliff_rail_int_edge(
        &mut self,
        k: &Kernel,
        v: VertexId,
        target: &Brep,
        fillet_surface: &Surface,
        this_approx_tol_3d: f64,
    ) -> Result<()> {
        // get origBrep object mapping to this FilletVertex - known to be an Edgeuse
        let eu = match self.fillet_vertex(v)?.point_class_object() {
            Some(EntityRef::Edgeuse(eu)) => eu,
            Some(_) => {
                return Err(SolidError::invalid_input(
                    OP_CLIFF,
                    "classification object is not an edge use",
                ))
            }
            None => return Err(broken_link(OP_CLIFF, VERTEX_NOT_CLASSIFIED)),
        };
        let edge = target
            .edgeuse(eu)?
            .edge
            .ok_or_else(|| broken_link(OP_CLIFF, EU_NO_EDGE))?;
        let curve_3d = target
            .edge(edge)?
            .curve
            .as_ref()
            .ok_or_else(|| broken_link(OP_CLIFF, CLASS_EDGE_NO_CURVE))?;
        let ivl = curve_3d.natural_interval();

        // get FilletSurface/OrigBrepCurve intersection marking this FilletVertex Position3d
        let solutions = fillet_surface.global_curve_intersect(
            k,
            [
                CliffHandle::Curve(curve_3d),
                CliffHandle::Surface(fillet_surface),
            ],
            &fillet_surface.natural_uv_domain_with_nurb(k)?,
            curve_3d,
            &ivl,
            this_approx_tol_3d,
        )?;
        let first = solutions.get(0).ok_or_else(|| {
            Failure::new(
                OP_CLIFF,
                BlendFailure::CliffSurfaceMissesEdge {
                    edge,
                    tolerance: this_approx_tol_3d,
                },
            )
            .at(EntityRef::Edge(edge))
            .into_error()
        })?;

        // side effect: Set SmFilletVertex::m_vPoint = XSectPoint(FilletSurface, Orig BrepCurve)
        let t = first
            .start
            .parameters
            .first()
            .copied()
            .ok_or_else(|| defect(OP_CLIFF, SOLUTION_NO_PARAMETER))?;
        let pnt = curve_3d.evaluate_point(k, t)?;
        self.set_vertex_point(v, pnt)?;
        self.fillet_vertex_mut(v)?.set_status(FilStatus::Processed);
        Ok(())
    }

    /// `SmFilletVertex::UpdateSplitFace`: when the target face `orig_face` was split
    /// into it and `new_face`, moves this vertex's classification to `new_face` if the
    /// vertex now lies in it ([`classify_face_point`] returns `2`).
    ///
    /// # Errors
    ///
    /// Those of [`classify_face_point`] (deferred: `topology.face_p3` and the unported
    /// callees of `SmFace::Point3DClassify`);
    /// [`SolidError::NotFound`] for dangling ids.
    pub fn update_split_face(
        &mut self,
        k: &Kernel,
        v: VertexId,
        target: &mut Brep,
        orig_face: FaceId,
        new_face: FaceId,
    ) -> Result<()> {
        self.update_split_face_apart_from(k, v, target, orig_face, new_face, SplitHints::default())
    }

    /// [`Self::update_split_face`] with a proved box holding the split-off face: a
    /// vertex farther than the classification's zone tolerance from it cannot move to
    /// that face, so it is left as upstream would leave it without classifying. A
    /// saving only; not upstream (#2811).
    pub(crate) fn update_split_face_apart_from(
        &mut self,
        k: &Kernel,
        v: VertexId,
        target: &mut Brep,
        orig_face: FaceId,
        new_face: FaceId,
        split: SplitHints<'_>,
    ) -> Result<()> {
        let pos = self.vertex_point(v)?;
        let fv = self.fillet_vertex_mut(v)?;
        let pc = &mut fv.point_class;
        if let Some(new_box) = split.new_face_box {
            let would_classify = pc.face_object() == Some(EntityRef::Face(orig_face))
                || pc.face() == Some(EntityRef::Face(orig_face));
            if would_classify {
                let zone = zone_tol3d(k, face2::tolerance(target, orig_face)?);
                if Extent3d::from_point(pos).min_distance(new_box) > zone {
                    return Ok(());
                }
            }
        }
        let mut which_face: i32 = -1; // Unset. values: 0: neither Face; 1: 1st Face; 2: 2nd Face; 3: both.

        if pc.face_object() == Some(EntityRef::Face(orig_face)) {
            which_face =
                classify_face_point_in(k, target, pos, orig_face, new_face, split.domains)?;
            if which_face == 2 {
                pc.set_class_object(PointClassType::Face, Some(EntityRef::Face(new_face)));
            }
        }

        // It also has another Face pointer:
        if pc.face() == Some(EntityRef::Face(orig_face)) {
            if which_face < 0 {
                which_face =
                    classify_face_point_in(k, target, pos, orig_face, new_face, split.domains)?;
            }
            if which_face == 2 {
                pc.set_face(Some(EntityRef::Face(new_face)));
            }
        }

        Ok(())
    }

    /// `SmFilletVertex::GetFilletGeoms`: the fillet geometries of the `SM_FE_RAIL`
    /// edges connected to the vertex, in vertex use order.
    ///
    /// # Errors
    ///
    /// [`SolidError::NotFound`] for dangling ids or a use that is not a fillet record;
    /// a blend failure (`SM_ERR_NULL_POINTER`) for a vertex use without an
    /// edge use or an edge use without an edge.
    pub fn vertex_fillet_geoms(&self, v: VertexId) -> Result<Vec<FilletGeomId>> {
        let mut geoms = Vec::new();
        for vu in vertexuses(&self.brep, v)? {
            let eu = eu1::vertexuse_edgeuse(&self.brep, vu)?
                .ok_or_else(|| broken_link(OP_VERTEX, VU_NO_EU))?;
            let e = self
                .brep
                .edgeuse(eu)?
                .edge
                .ok_or_else(|| broken_link(OP_VERTEX, EU_NO_EDGE))?;

            // skip edges not of type SM_FE_RAIL
            if self.fillet_edge(e)?.fillet_edge_type() != FilletEdgeType::Rail {
                continue;
            }

            // accumulate all the FilletEdgeuse->FilletGeoms
            if let Some(g) = self.fillet_edgeuse(eu)?.fillet_geom() {
                geoms.push(g);
            }
        }
        Ok(geoms)
    }

    /// `SmFilletVertex::GetVUAtRailEnd`: the first vertex use of `v` attached to an
    /// `SM_FE_RAIL` or `SM_FE_CLIFF_RAIL` edge, skipping `opt_exclude_vu`, uses whose
    /// edge use's fillet geometry is not `opt_fillet_geom` (when given) and uses on
    /// rails other than `opt_fillet_rail` (when given); `None` when there is none.
    ///
    /// # Errors
    ///
    /// As [`FilletBrep::vertex_fillet_geoms`].
    pub fn vu_at_rail_end(
        &self,
        v: VertexId,
        opt_fillet_geom: Option<FilletGeomId>,
        opt_exclude_vu: Option<VertexuseId>,
        opt_fillet_rail: Option<EdgeId>,
    ) -> Result<Option<VertexuseId>> {
        for vu in vertexuses(&self.brep, v)? {
            let eu = eu1::vertexuse_edgeuse(&self.brep, vu)?
                .ok_or_else(|| broken_link(OP_VERTEX, VU_NO_EU))?;
            let e = self
                .brep
                .edgeuse(eu)?
                .edge
                .ok_or_else(|| broken_link(OP_VERTEX, EU_NO_EDGE))?;
            let edge_type = self.fillet_edge(e)?.fillet_edge_type();

            // when edge is a RAIL or CLIFF_RAIL type
            if edge_type == FilletEdgeType::Rail || edge_type == FilletEdgeType::CliffRail {
                // skip excluded filletVertices
                if opt_exclude_vu == Some(vu) {
                    continue;
                }

                // skip excluded filletGeoms
                let fg = self.fillet_edgeuse(eu)?.fillet_geom();
                if opt_fillet_geom.is_some() && fg != opt_fillet_geom {
                    continue;
                }

                // skip excluded fillet Rails
                if opt_fillet_rail.is_some_and(|rail| rail != e) {
                    continue;
                }

                return Ok(Some(vu));
            }
        }
        Ok(None) // Could not find it!
    }

    // ---- SmFilletEdgeuse ------------------------------------------------------------

    /// `SmFilletEdgeuse::SetFilletGeom`: sets the back pointer, adding the use to the
    /// geometry's referenced edge uses.
    ///
    /// # Errors
    ///
    /// [`SolidError::NotFound`] when `eu` is not a fillet edge use;
    /// [`SolidError::InvalidInput`] for an unknown geometry.
    pub fn set_edgeuse_fillet_geom(
        &mut self,
        eu: EdgeuseId,
        fillet_geom: Option<FilletGeomId>,
    ) -> Result<()> {
        if !self.edgeuses.contains_key(&eu) {
            return Err(SolidError::NotFound {
                operation: OP_EDGEUSE,
                entity: EntityRef::Edgeuse(eu),
            });
        }
        if let Some(g) = fillet_geom {
            self.geom_mut(g)?.add_referenced_fillet_edgeuse(eu);
        }
        if let Some(rec) = self.edgeuses.get_mut(&eu) {
            rec.fillet_geom = fillet_geom;
        }
        Ok(())
    }

    /// `SmFilletEdgeuse::SetFilletVertexuse` (`m_pVU`).
    ///
    /// # Errors
    ///
    /// [`SolidError::NotFound`] for a dangling edge use id.
    pub fn set_edgeuse_fillet_vertexuse(
        &mut self,
        eu: EdgeuseId,
        vu: Option<VertexuseId>,
    ) -> Result<()> {
        self.brep.edgeuse_mut(eu)?.vertexuse = vu;
        Ok(())
    }

    /// `SmFilletEdgeuse::SetUVCurve(pUVTrimCurve, bDeleteOldCurve, bDbgWarnLeaks)`:
    /// replaces the edge use's UV trim curve (an old curve that is not deleted is
    /// leaked upstream and only warned about; here it is always dropped).
    ///
    /// # Errors
    ///
    /// [`SolidError::NotFound`] for a dangling edge use id.
    pub fn set_edgeuse_uv_curve(
        &mut self,
        eu: EdgeuseId,
        uv_trim_curve: Option<Curve>,
        delete_old_curve: bool,
        dbg_warn_leaks: bool,
    ) -> Result<()> {
        let _ = (delete_old_curve, dbg_warn_leaks);
        self.brep.edgeuse_mut(eu)?.uv_trim_curve = uv_trim_curve;
        Ok(())
    }

    // ---- SmFilletEdge ---------------------------------------------------------------

    /// Drops edge use `eu`'s fillet record and takes it off every geometry's referenced and
    /// side edge uses: a use re-pointed to another geometry stays listed by the first
    /// ([`FilletBrep::set_edgeuse_fillet_geom`] only adds), so every list is searched.
    /// Not upstream: `~SmFilletEdgeuse` leaves the deleted use in `m_vRefEUs` and
    /// `m_vSideEUs`, which `SmFilletGeom::TopologySplit` then reads (#16936).
    fn drop_fillet_edgeuse(&mut self, eu: EdgeuseId) {
        self.edgeuses.remove(&eu);
        for geom in &mut self.geoms {
            geom.ref_eus.retain(|&x| x != eu);
            geom.side_eus.retain(|&x| x != eu);
        }
    }

    /// `SmFilletEdge::~SmFilletEdge`: deletes the curve classification, every edge use
    /// of the edge and its vertex use (unlinked from the vertex, `SmVertex::Remove`),
    /// then (`~SmEdge`, `~SmTopology`) the edge's curve and its place in the edge
    /// list; the fillet members are dropped (the topology records stay in the arena,
    /// unreferenced).
    ///
    /// # Errors
    ///
    /// [`SolidError::NotFound`] when `e` is not a fillet edge or an id dangles;
    /// a blend failure (`SM_ERR_NULL_POINTER`) for an edge use without a
    /// vertex use or a vertex use without a vertex.
    pub fn delete_fillet_edge(&mut self, e: EdgeId) -> Result<()> {
        self.fillet_edge(e)?;

        // delete all connected edgeuses and the edgeuses' connected vertexuses
        let uses = edge_unit::edgeuses(&self.brep, e, None, None)?;
        for eu in uses {
            let vu = self
                .brep
                .edgeuse(eu)?
                .vertexuse
                .ok_or_else(|| broken_link(OP_EDGE, EU_NO_VU))?;
            let v = self
                .brep
                .vertexuse(vu)?
                .vertex
                .ok_or_else(|| broken_link(OP_EDGE, VU_NO_VERTEX))?;
            self.brep.vertex_mut(v)?.vertexuses.retain(|&x| x != vu);
            // delete pEU (~SmTopology: unlinked from the edge's list)
            self.brep.edge_mut(e)?.edgeuses.retain(|&x| x != eu);
            self.drop_fillet_edgeuse(eu);
            // delete pVU
            self.vertexuses.remove(&vu);
        }

        // ~SmEdge: the owned curve; ~SmTopology: the edge list
        self.brep.edge_mut(e)?.curve = None;
        self.edge_list.retain(|&x| x != e);
        self.edges.remove(&e);
        Ok(())
    }

    /// `pFilletEdge->GetBrep()->DeleteEdge(pFilletEdge)` on this pseudo-B-rep: the wire
    /// edge is deleted by `SmBrep::DeleteEdge` ([`crate::topology::brep::p4::delete_edge`],
    /// which unlinks its edge uses and vertex uses, keeps a vertex use as a shell
    /// vertex use where its vertex would be left without any, and splits the shell as
    /// needed); `~SmFilletEdge` then finds no edge uses left. The fillet records of the
    /// edge, of its edge uses and of the vertex uses `DeleteEdge` deleted go with them.
    ///
    /// # Errors
    /// Those of the deletion (`SmBrep::DeleteEdge`'s checks among them).
    pub fn delete_wire_fillet_edge(&mut self, k: &mut Kernel, e: EdgeId) -> Result<()> {
        // upstream checks m_bEditingEnabled first: it is never off here, since nothing
        // turns off the flag `FilletBrep::new` sets
        self.fillet_edge(e)?;
        let uses = edge_unit::edgeuses(&self.brep, e, None, None)?;
        let mut vus = Vec::new();
        for &eu in &uses {
            if let Some(vu) = self.brep.edgeuse(eu)?.vertexuse {
                vus.push(vu);
            }
        }
        // The pseudo-B-rep's m_bEditingEnabled is this record's flag (checked above).
        let inner_editing = self.brep.editing_enabled();
        self.brep.set_editing_enabled(true);
        let deleted = crate::topology::brep::p4::with_local_env(|d| {
            crate::topology::brep::p4::delete_edge(k, &mut self.brep, d, e, None)
        });
        self.brep.set_editing_enabled(inner_editing);
        deleted?;
        for eu in uses {
            self.drop_fillet_edgeuse(eu);
        }
        for vu in vus {
            if self.brep.vertexuse(vu).is_err() {
                self.vertexuses.remove(&vu);
            }
        }
        self.edge_list.retain(|&x| x != e);
        self.edges.remove(&e);
        Ok(())
    }

    /// `SmFilletEdge::GetOriginalUVCurve`: the UV trim curve of the primary edge use's
    /// mate.
    ///
    /// # Errors
    ///
    /// A blend failure (`SM_ERR_NULL_POINTER`) for an edge without a primary
    /// edge use or a primary use without a mate.
    pub fn original_uv_curve(&self, e: EdgeId) -> Result<Option<&Curve>> {
        let primary = primary_edgeuse(&self.brep, e)?
            .ok_or_else(|| broken_link(OP_EDGE, FE_NO_PRIMARY_EU))?;
        let mate_eu = mate(&self.brep, primary)?.ok_or_else(|| broken_link(OP_EDGE, EU_NO_MATE))?;
        Ok(self.brep.edgeuse(mate_eu)?.uv_trim_curve.as_ref())
    }

    /// `SmFilletEdge::FindFilletBrepEdge`: matches this fillet edge's curve to an edge
    /// of `fillet_brep` among `edges` (the fillet B-rep's edges) and records it as the
    /// fillet B-rep edge. Without `find_multiple_edges`, the first edge whose midpoint
    /// is within the edge tolerance of the curve midpoint (exactly, else the closest
    /// such); with it, the first two edges whose midpoints lie on the curve within the
    /// edge tolerance (exactly, else the two closest).
    ///
    /// # Errors
    ///
    /// A blend failure (`SM_ERR_NULL_POINTER`) for an edge without a curve,
    /// `SM_ERR` when no edge matches; those of the curve evaluations and point solve.
    pub fn find_fillet_brep_edge(
        &mut self,
        k: &Kernel,
        e: EdgeId,
        fillet_brep: &Brep,
        edges: &[EdgeId],
        find_multiple_edges: bool,
    ) -> Result<()> {
        let middles = &mut EdgeMiddles::default();
        self.find_fillet_brep_edge_with(k, e, fillet_brep, edges, middles, find_multiple_edges)
    }

    /// [`Self::find_fillet_brep_edge`], with the middles of `edges` found so far. One set of
    /// them serves every fillet edge matched to the same, unchanged `edges` of `fillet_brep`.
    ///
    /// # Errors
    /// As [`Self::find_fillet_brep_edge`].
    pub fn find_fillet_brep_edge_with(
        &mut self,
        k: &Kernel,
        e: EdgeId,
        fillet_brep: &Brep,
        edges: &[EdgeId],
        middles: &mut EdgeMiddles,
        find_multiple_edges: bool,
    ) -> Result<()> {
        self.fillet_edge(e)?;

        // get this Fillet Edge's curve
        let curve_3d = self
            .brep
            .edge(e)?
            .curve
            .as_ref()
            .ok_or_else(|| broken_link(OP_FIND_EDGE, FE_NO_CURVE))?;
        if curve_3d.is_degenerate(k, EFF_ZERO, None)? {
            return Ok(());
        }

        // let sPnt = curve's midPoint
        let ivl = curve_3d.natural_interval();
        let pnt = curve_3d.evaluate_point(k, ivl.evaluate(0.5))?;

        // These values are for checking tolerance slop.
        let mut best_edge1: Option<EdgeId> = None;
        let mut best_edge2: Option<EdgeId> = None;
        let mut best_dist1 = BIG_DOUBLE;
        let mut best_dist2 = BIG_DOUBLE;
        let scaled_zero = 10.0 * EFF_ZERO * (1.0 + pnt.max_dimension());

        let record = self.edges.get_mut(&e).ok_or(SolidError::NotFound {
            operation: OP_EDGE,
            entity: EntityRef::Edge(e),
        })?;

        // First just look for a matching midpoint.
        for (at, &pe) in edges.iter().enumerate() {
            let edge = fillet_brep.edge(pe)?;

            // let sEdgePnt = edge midPoint
            let edge_pnt = middles
                .middle(k, at, edge)?
                .ok_or_else(|| broken_link(OP_FIND_EDGE, BREP_EDGE_NO_CURVE))?;

            if find_multiple_edges {
                // Drop the point onto p3DCurve
                let solutions = curve_3d.global_point_solve::<NoObject>(
                    k,
                    &ivl,
                    SolverOperation::Intersect,
                    edge_pnt,
                    edge.tolerance,
                    SolutionRequested::Single,
                    &GlobalPointSolveOptions::default(),
                )?;

                // when EdgePnt is within tolerance of FilletEdge->Curve
                if let Some(first) = solutions.get(0) {
                    let dist = first.start.solution_value;
                    if dist < scaled_zero {
                        if record.fillet_brep_edge1.is_none() {
                            record.fillet_brep_edge1 = Some(pe);
                        } else if record.fillet_brep_edge2.is_none() {
                            record.fillet_brep_edge2 = Some(pe);
                            break; // Found two good ones, all done.
                        }
                        // else: "Unexpected branch" (debug warning only)
                    } else {
                        // Close, but not a great result.
                        if dist < best_dist1 {
                            best_dist2 = best_dist1;
                            best_dist1 = dist;
                            best_edge2 = best_edge1;
                            best_edge1 = Some(pe);
                        } else if dist < best_dist2 {
                            best_dist2 = dist;
                            best_edge2 = Some(pe);
                        }
                    }
                }
            } else {
                // when distance between midpoints is less than tolerance
                let dist = edge_pnt.distance(pnt);
                if dist < edge.tolerance {
                    if dist < scaled_zero {
                        // Remember that this edge maps to this fillet edge.
                        record.fillet_brep_edge1 = Some(pe);
                        return Ok(());
                    }

                    // Close, but not a great result.
                    if dist < best_dist1 {
                        best_edge1 = Some(pe);
                        best_dist1 = dist;
                    }
                }
            }
        }

        // WR-612 (fork ceb3272): looking for both
        // edges of a fillet edge split in two, one half's midpoint can lie on the curve to
        // scaled zero while the other's lies on it only to the edges' tolerance. The close
        // one is the other half: kept as the second edge, not dropped, when its ends lie on
        // the curve too (a different curve passing near the midpoint [B332] is not taken).
        if find_multiple_edges
            && record.fillet_brep_edge1.is_some()
            && record.fillet_brep_edge2.is_none()
        {
            if let Some(best) = best_edge1.filter(|&b| Some(b) != record.fillet_brep_edge1) {
                let edge = fillet_brep.edge(best)?;
                let edge_curve = edge
                    .curve
                    .as_ref()
                    .ok_or_else(|| broken_link(OP_FIND_EDGE, BREP_EDGE_NO_CURVE))?;
                let mut on_curve = true;
                for end in 0..2 {
                    if !on_curve {
                        break;
                    }
                    let t = if end == 0 {
                        edge.interval.min()
                    } else {
                        edge.interval.max()
                    };
                    let end_pnt = edge_curve.evaluate_point(k, t)?;
                    let ends = curve_3d.global_point_solve::<NoObject>(
                        k,
                        &ivl,
                        SolverOperation::Intersect,
                        end_pnt,
                        edge.tolerance,
                        SolutionRequested::Single,
                        &GlobalPointSolveOptions::default(),
                    )?;
                    on_curve = ends.get(0).is_some();
                }
                if on_curve {
                    record.fillet_brep_edge2 = Some(best);
                }
            }
        }

        // every filletEdge should map to a Brep edge
        if record.fillet_brep_edge1.is_some() {
            return Ok(());
        }

        // Didn't set it.  See if we have a close approach.
        record.fillet_brep_edge1 = best_edge1;
        if find_multiple_edges {
            record.fillet_brep_edge2 = best_edge2;
        }

        // If that got it, we're done.
        if record.fillet_brep_edge1.is_some() {
            return Ok(());
        }

        // (not upstream) a fillet edge shorter than the stitch's reach, a rail's piece between
        // a crease and the section it ends at, is squeezed out of the fillet B-rep when its
        // faces are stitched (`squeeze_small_edges`): its two ends become one vertex and no
        // edge is left to match. It maps to none, as a degenerate one does above, where the
        // whole of it lies within that vertex's tolerance: the points whose hull holds the
        // curve, each with its error bound, not samples of it. Only for an edge whose ends lie
        // more than the zone tolerance apart, the ones the face builder makes edges of their
        // own (`make_face_with_curves`); a shorter one, such as a chamfer's rail collapsed onto
        // an axis, still matches none and is refused as before.
        let from = curve_3d.evaluate_point(k, ivl.min())?;
        let to = curve_3d.evaluate_point(k, ivl.max())?;
        if from.distance(to) > fillet_brep.tolerance() {
            if let Some(hull) = curve_3d.piece_hull_points(&ivl) {
                for &v in fillet_brep.vertex_list() {
                    let vertex = fillet_brep.vertex(v)?;
                    if hull
                        .iter()
                        .all(|&(p, err)| p.distance(vertex.point) + err <= vertex.tolerance)
                    {
                        return Ok(());
                    }
                }
            }
        }

        // (not upstream; #36152) no edge has this curve's midpoint. Where two rails coincide
        // the stitch glues them into one edge that carries the other rail's curve, whose
        // middle parameter can be another point of the same shape. The one edge with this
        // curve's ends that is proved to follow the whole of it, both ways, within the
        // edge's tolerance is it. Two such edges are not chosen between. Which way the edge
        // runs is not asked here, as for a match by midpoint.
        let mut followers = Vec::new();
        for &pe in edges {
            let edge = fillet_brep.edge(pe)?;
            let Some(edge_curve) = edge.curve.as_ref() else {
                continue;
            };
            let tol = edge.tolerance;
            let a = edge_curve.evaluate_point(k, edge.interval.min())?;
            let b = edge_curve.evaluate_point(k, edge.interval.max())?;
            let same_ends = (a.distance(from) <= tol && b.distance(to) <= tol)
                || (a.distance(to) <= tol && b.distance(from) <= tol);
            if same_ends
                && tol > 0.0
                && curve_3d.proved_together(k, &ivl, edge_curve, &edge.interval, tol, &[])?
            {
                followers.push(pe);
            }
        }
        if let [only] = followers.as_slice() {
            record.fillet_brep_edge1 = Some(*only);
            return Ok(());
        }

        Err(SolidError::blend(
            OP_FIND_EDGE,
            BlendFailure::FilletEdgeMatchesNoBrepEdge {
                candidates: edges.len(),
            },
        ))
    }

    /// (Not upstream; #19502) Where the stitch split rail `e` in the fillet B-rep: the
    /// intervals of `e`'s curve that edges of `fillet_brep` (of `edges`), each proved to
    /// follow it, cover end to end, two or more, in the order of the curve's parameter.
    /// `None` when an edge matches `e`
    /// as [`Self::find_fillet_brep_edge`] finds one (by its midpoint), or when the edges
    /// proved to follow `e`'s curve (`coincidence_bound`, within each edge's tolerance) do
    /// not cover it end to end.
    ///
    /// Two rounds whose rails meet along part of one of them (a full round whose rails run
    /// unequal lengths) share one edge there in the stitched fillet B-rep, and the longer
    /// rail runs on as another: no one edge has its midpoint, so each piece is mapped on
    /// its own once the rail is split where the fillet B-rep splits it.
    ///
    /// # Errors
    ///
    /// [`SolidError::NotFound`] for an edge that is not a fillet edge or a dangling id;
    /// those of the evaluations and the drops.
    pub fn fillet_brep_pieces_along(
        &self,
        k: &Kernel,
        e: EdgeId,
        fillet_brep: &Brep,
        edges: &[EdgeId],
        middles: &mut EdgeMiddles,
    ) -> Result<Option<Vec<Extent1d>>> {
        self.fillet_edge(e)?;
        let Some(curve_3d) = self.brep.edge(e)?.curve.as_ref() else {
            return Ok(None);
        };
        if curve_3d.is_degenerate(k, EFF_ZERO, None)? {
            return Ok(None);
        }
        let ivl = curve_3d.natural_interval();
        let pnt = curve_3d.evaluate_point(k, ivl.evaluate(0.5))?;

        // the parameter of `p` on the rail's curve, where it lies on it within `tol`
        let on_rail = |p: Point3, tol: f64| -> Result<Option<f64>> {
            let dropped =
                curve_3d.drop_point(k, &ivl, p, None, tol, None, SolverOperation::Minimize)?;
            if !dropped.success {
                return Ok(None);
            }
            let q = curve_3d.evaluate_point(k, dropped.parameter)?;
            Ok((q.distance(p) <= tol).then_some(dropped.parameter))
        };

        let ends = [
            curve_3d.evaluate_point(k, ivl.min())?,
            curve_3d.evaluate_point(k, ivl.max())?,
        ];
        // First, by evaluations alone: an edge with the rail's midpoint and ends is the
        // rail's whole (FindFilletBrepEdge's match), and there is nothing to split. This is
        // every rail of a fillet that built before, so the drops below run only for a rail
        // no edge matches whole. An edge with the rail's midpoint alone is a middle piece,
        // the rail running on past both its ends (a plate at each end of a wall). A rail
        // is split only where two or more edges cover it end to end, so one matched by its
        // midpoint with ends a little off it maps as before.
        for (at, &pe) in edges.iter().enumerate() {
            let edge = fillet_brep.edge(pe)?;
            let (Some(edge_curve), Some(mid)) = (edge.curve.as_ref(), middles.middle(k, at, edge)?)
            else {
                continue;
            };
            let tol = edge.tolerance;
            if mid.distance(pnt) >= tol {
                continue;
            }
            let a = edge_curve.evaluate_point(k, edge.interval.min())?;
            let b = edge_curve.evaluate_point(k, edge.interval.max())?;
            let whole = |p: Point3| ends.iter().any(|e| e.distance(p) <= tol);
            if whole(a) && whole(b) {
                return Ok(None);
            }
        }

        let mut pieces: Vec<(f64, f64, f64)> = Vec::new();
        for &pe in edges {
            let edge = fillet_brep.edge(pe)?;
            let Some(edge_curve) = edge.curve.as_ref() else {
                continue;
            };
            let tol = edge.tolerance;
            let a = edge_curve.evaluate_point(k, edge.interval.min())?;
            let b = edge_curve.evaluate_point(k, edge.interval.max())?;
            let (Some(ta), Some(tb)) = (on_rail(a, tol)?, on_rail(b, tol)?) else {
                continue;
            };
            // the edge follows the rail over the piece: proved over the whole of both, never
            // sampled (`Curve::proved_together`: lines, B-splines rational or not, and
            // conics; the glued edge may carry the other rail's curve, a rational circle
            // where a round meets a boss's round, #23835)
            let piece = Extent1d::from_min_max(ta.min(tb), ta.max(tb));
            if !edge_curve.proved_together(k, &edge.interval, curve_3d, &piece, tol, &[])? {
                continue;
            }
            pieces.push((piece.min(), piece.max(), tol));
        }
        if pieces.len() < 2 {
            return Ok(None);
        }
        pieces.sort_by(|x, y| x.0.total_cmp(&y.0));

        // end to end: from the curve's start, each piece starting where the one before
        // ends, to its end
        let at = |t: f64| curve_3d.evaluate_point(k, t);
        let mut out = Vec::new();
        let mut from = ivl.min();
        for (i, &(t0, t1, tol)) in pieces.iter().enumerate() {
            if at(from)?.distance(at(t0)?) > tol || t1 <= from {
                return Ok(None);
            }
            let to = if i + 1 == pieces.len() {
                if at(t1)?.distance(at(ivl.max())?) > tol {
                    return Ok(None);
                }
                ivl.max()
            } else {
                t1
            };
            out.push(Extent1d::from_min_max(from, to));
            from = to;
        }
        Ok(Some(out))
    }

    // ---- SmFilletGeom ---------------------------------------------------------------

    /// `SmFilletGeom::GetRailVertexuse(lRailIndex, lEndIndex)`: the vertex use of the
    /// rail's edge use at the given end (the primary edge use's, or its mate's when the
    /// primary use is reversed; the other mate for the end `1`).
    ///
    /// # Errors
    ///
    /// [`SolidError::InvalidInput`] for an index past 1; a blend failure
    /// (`SM_ERR_NULL_POINTER`) for a missing rail, primary edge use or mate (upstream
    /// asserts); [`SolidError::NotFound`] for dangling ids.
    pub fn rail_vertexuse(
        &self,
        g: FilletGeomId,
        rail_index: usize,
        end_index: usize,
    ) -> Result<Option<VertexuseId>> {
        if rail_index >= 2 || end_index >= 2 {
            return Err(SolidError::invalid_input(OP_RAIL_VU, "index past 1"));
        }
        let rail = self
            .geom(g)?
            .rail(rail_index)
            .ok_or_else(|| broken_link(OP_RAIL_VU, GEOM_NO_RAIL))?;
        let mut eu = primary_edgeuse(&self.brep, rail)?
            .ok_or_else(|| broken_link(OP_RAIL_VU, FE_NO_PRIMARY_EU))?;
        if self.brep.edgeuse(eu)?.orientation == OrientType::Opposite {
            eu = mate(&self.brep, eu)?.ok_or_else(|| broken_link(OP_RAIL_VU, EU_NO_MATE))?;
        }
        if end_index != 0 {
            eu = mate(&self.brep, eu)?.ok_or_else(|| broken_link(OP_RAIL_VU, EU_NO_MATE))?;
        }
        Ok(self.brep.edgeuse(eu)?.vertexuse)
    }

    /// `SmFilletGeom::Trim(rTrimInterval)`: trims the rails and other rails (curve and
    /// edge interval), the centre line and the fillet surface's U domain to
    /// `trim_interval` (the curve trims may snap it to existing knots).
    ///
    /// # Errors
    ///
    /// A blend failure (`SM_ERR_NULL_POINTER`) for a missing rail;
    /// [`SolidError::NotFound`] for dangling ids; every curve/surface trim and
    /// interval-intersection error (upstream drops them and goes on with an unset
    /// interval; WR-604). Earlier successful edits and parameter snapping remain when a
    /// later step fails.
    pub fn trim_geom(
        &mut self,
        k: &Kernel,
        g: FilletGeomId,
        trim_interval: &mut Extent1d,
    ) -> Result<()> {
        // upstream drops these statuses; fork 9b7cd48 passes them on (SER)
        let geom = self.geom(g)?;
        let mut rails: Vec<EdgeId> = Vec::new();
        for rail in geom.rails {
            rails.push(rail.ok_or_else(|| broken_link(OP_TRIM, GEOM_NO_RAIL))?);
        }
        rails.extend_from_slice(&geom.other_rails1);
        rails.extend_from_slice(&geom.other_rails2);

        // Rails and OtherRails:
        for rail in rails {
            // `Trim` reads `SmTol::GetZoneTol3d(pRailCurve)`: the rail edge's tolerance
            let rail_tol = super::p5::held_curve_zone_tol_3d(k, &self.brep, Some(rail))?;
            let edge = self.brep.edge_mut(rail)?;
            if let Some(curve) = edge.curve.as_mut() {
                // may snap sIvl by tol to existing knots
                curve.trim_with_zone_tol(k, trim_interval, TrimMode::Notify, rail_tol)?;
                let temp = edge.interval.intersect(trim_interval)?;
                set_interval(&mut self.brep, rail, &temp)?;
            }
        }

        let geom = self.geom_mut(g)?;

        // Spine curve:
        if let Some(center) = geom.center_line_curve.as_mut() {
            center.trim(k, trim_interval, TrimMode::Notify)?;
        }

        // Fillet Surface:
        if let Some(surface) = geom.fillet_surface_mut(None)? {
            let mut domain = surface.natural_uv_domain_with_nurb(k)?;
            // Trimming is in the u-direction.
            let u_domain = domain.u_interval();
            let temp = u_domain.intersect(trim_interval)?;
            domain.set_u_interval(&temp);

            // trim to domain
            surface.trim_with_domain(k, &mut domain)?;
        }

        Ok(())
    }
}

/// The solution handles of `SmFilletVertex::CalcCliffRailIntEdge`'s intersection:
/// upstream's solutions point at the target curve and the fillet surface, whose
/// natural domains the solver reads back (`SmSolution::GetParameterInterval`).
#[derive(Clone, Copy)]
pub(crate) enum CliffHandle<'a> {
    Curve(&'a Curve),
    Surface(&'a Surface),
}

impl PartialEq for CliffHandle<'_> {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Curve(a), Self::Curve(b)) => std::ptr::eq(*a, *b),
            (Self::Surface(a), Self::Surface(b)) => std::ptr::eq(*a, *b),
            _ => false,
        }
    }
}

impl SolutionObject for CliffHandle<'_> {
    fn kind(&self) -> ObjectKind {
        match self {
            Self::Curve(_) => ObjectKind::Curve,
            Self::Surface(_) => ObjectKind::Surface,
        }
    }

    fn natural_interval(&self) -> Option<Extent1d> {
        match self {
            Self::Curve(c) => Some(c.natural_interval()),
            Self::Surface(_) => None,
        }
    }

    fn natural_uv_domain(&self) -> Option<Extent2d> {
        match self {
            Self::Curve(_) => None,
            // (kernel-free: a lazy analytic answers its NURB-less base's empty domain)
            Self::Surface(s) => Some(s.natural_uv_domain_if_built()),
        }
    }
}

/// The surface the point solves of `sm_SurfaceDropPoint` (and so of
/// `sm_TwoPntsIntersection`) name: upstream's solutions point at `pSurface`
/// (`SmSurface::GlobalPointSolve`, `this`, SmFilletGeom.cpp:161), whose natural UV domain
/// `SmSolution::GetParameterInterval` reads back. `SmGlobalSolver::IdenticalSolutions`
/// (SmGlobalSolver.cpp:1910-1931) merges two solutions whose parameters differ by less
/// than `1e-4` of that domain's sides, so a seam point dropped onto a closed surface keeps
/// exactly the solutions upstream keeps (`sm_TwoPntsIntersection` branches on
/// `GetSize() == 2`, SmFilletGeom.cpp:286). Compares by identity, like a pointer.
#[derive(Debug, Clone, Copy)]
pub struct SurfaceHandle<'a>(pub &'a Surface);

impl PartialEq for SurfaceHandle<'_> {
    fn eq(&self, other: &Self) -> bool {
        std::ptr::eq(self.0, other.0)
    }
}

impl SolutionObject for SurfaceHandle<'_> {
    fn kind(&self) -> ObjectKind {
        ObjectKind::Surface
    }

    fn natural_uv_domain(&self) -> Option<Extent2d> {
        // (kernel-free: a lazy analytic answers its NURB-less base's empty domain)
        Some(self.0.natural_uv_domain_if_built())
    }
}

/// The curve object a curve solve's solutions name (upstream the curve itself, `this`
/// of `SmCurve::GlobalPointSolve` / `GlobalCurveIntersect`, or the analytic replacement
/// its curve cache may make of it), with the natural interval
/// `SmSolution::GetParameterInterval` reads back from it. `SmGlobalSolver::IdenticalSolutions`
/// (SmGlobalSolver.cpp:1910-1931) merges two solutions whose parameters differ by less
/// than `1e-4` of that interval, so the solutions must name the curve, as upstream's do.
///
/// `id` tells the objects of one solve apart (two curves, and their analytic
/// replacements). Assumption: an analytic replacement carries the same interval as its
/// curve (`ivl` of the handle for it is the curve's own). That holds only if the curve
/// cache's analytic replacement keeps the B-spline's parameterisation; upstream reads the
/// replacement's own `GetNaturalInterval()`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CurveObjectHandle {
    /// Which object of the solve this is.
    pub id: u8,
    /// Its natural parameter interval.
    pub ivl: Extent1d,
}

impl SolutionObject for CurveObjectHandle {
    fn kind(&self) -> ObjectKind {
        ObjectKind::Curve
    }

    fn natural_interval(&self) -> Option<Extent1d> {
        Some(self.ivl)
    }
}

// ---- static helpers ---------------------------------------------------------------------

/// The UV point of a surface point-solve solution.
fn solution_uv<O: SolutionObject>(solutions: &SolutionArray<O>, index: usize) -> Point2 {
    solutions.get(index).map_or(Point2::new(0.0, 0.0), |s| {
        Point2::new(
            s.start.parameters.first().copied().unwrap_or(0.0),
            s.start.parameters.get(1).copied().unwrap_or(0.0),
        )
    })
}

/// `sm_EvaluateMate`: the point of a `SM_FV_MATE` vertex on `face`'s surface at `uv`,
/// using the surface's extension when `uv` is outside its natural domain.
///
/// # Errors
///
/// A blend failure (`SM_ERR_NULL_POINTER`) for a face without a surface or one
/// that is not a B-spline surface (the `SM_CAST_PTR` upstream); those of the
/// evaluations.
pub fn evaluate_mate(k: &Kernel, brep: &Brep, face: FaceId, uv: Point2) -> Result<Point3> {
    let surface = face2::surface(brep, face)?
        .ok_or_else(|| broken_link(OP_EVALUATE_MATE, MATE_FACE_NO_SURFACE))?;
    // SM_CAST_PTR(SmBSplineSurface, ..) and NER before the domain test: B-spline surfaces
    // and the kinds deriving from them (planes, surfaces of revolution, cones, spheres,
    // tori); the other kinds fail the cast
    if !matches!(
        surface.kind(),
        SurfaceKind::BSpline(_)
            | SurfaceKind::Plane(_)
            | SurfaceKind::SurfOfRevolution(_)
            | SurfaceKind::SurfOfExtrusion(_)
            | SurfaceKind::Cone(_)
            | SurfaceKind::Sphere(_)
            | SurfaceKind::Torus(_)
            | SurfaceKind::ProceduralBlend(_)
            | SurfaceKind::BallPatch(_)
    ) {
        return Err(Failure::new(
            OP_EVALUATE_MATE,
            BlendFailure::MateFaceSurfaceNotBSpline {
                face,
                kind: surface.type_string(),
            },
        )
        .with_status(SM_ERR_NULL_POINTER)
        .at(EntityRef::Face(face))
        .into_error());
    }
    let natural_uv_domain = surface.natural_uv_domain_with_nurb(k)?;
    if natural_uv_domain.contains_point(uv, 0.0) {
        surface.evaluate_point(k, uv)
    } else {
        match surface.kind_with_nurb(k)? {
            SurfaceKind::BSpline(s) => s.evaluate_point_on_extended_surface(uv),
            SurfaceKind::Plane(p) => p.base_for_query().evaluate_point_on_extended_surface(uv),
            SurfaceKind::SurfOfRevolution(s) => s.base().evaluate_point_on_extended_surface(uv),
            SurfaceKind::SurfOfExtrusion(s) => s.base().evaluate_point_on_extended_surface(uv),
            SurfaceKind::Cone(c) => c.rev().base().evaluate_point_on_extended_surface(uv),
            SurfaceKind::Sphere(s) => s.base().base().evaluate_point_on_extended_surface(uv),
            SurfaceKind::Torus(s) => s.base().base().evaluate_point_on_extended_surface(uv),
            // (the fork's SmProceduralBlend: the net's extension, NLib on its NURB)
            SurfaceKind::ProceduralBlend(pb) => pb.net().evaluate_point_on_extended_surface(uv),
            // (the fork's SmBallPatch is an SmBSplineSurface too: its net)
            SurfaceKind::BallPatch(pb) => pb.net().evaluate_point_on_extended_surface(uv),
            _ => Err(broken_link(OP_EVALUATE_MATE, MATE_KIND_CHECKED)),
        }
    }
}

/// `sm_SurfaceDropPoint`: drops a point known to be on the surface onto it
/// (`GlobalPointSolve` with `SM_SO_INTERSECT`, every solution kept) with a tolerance
/// starting at `approx_tol / 100` and multiplied by 10 up to four times until a solution
/// is found.
///
/// `None` when no tolerance finds a solution (upstream's `SM_ERR` "Unable to drop
/// point"): the point is not on the surface after all. Its callers take that as "no
/// curve here" and go on, so it is an answer, not a failure.
///
/// # Errors
///
/// A blend failure (`SM_ERR_NULL_POINTER`) when the surface cache cannot be built; those
/// of the point solve.
///
/// `handle` names `surface` in the solutions (upstream's solutions point at it).
pub fn surface_drop_point<O: SolutionObject>(
    k: &Kernel,
    surface: &Surface,
    handle: Option<O>,
    pnt: Point3,
    approx_tol: f64,
) -> Result<Option<SolutionArray<O>>> {
    // the untrimmed surface cache the solves below use (point testing is off below);
    // during a Boolean or filleting operation match the deferred tree build instead
    // of building and discarding a subdivision tree before the point solves; a
    // surface whose cache cannot be built (its Bezier decomposition fails, UB-166's
    // u direction) is a null pointer here
    let cache_ok = if k.context.doing_boolean() {
        cache_tolerances(k, surface).map(|_| ())
    } else {
        make_surface_cache(k, surface, handle).map(|_| ())
    };
    if let Err(e) = cache_ok {
        return Err(if e.is_unported_or_cancelled() {
            e
        } else {
            Failure::new(
                OP_SURFACE_DROP_POINT,
                BlendFailure::Defect {
                    why: NO_SURFACE_CACHE,
                },
            )
            .with_status(SM_ERR_NULL_POINTER)
            .caused_by(e)
            .into_error()
        });
    }
    let domain = surface.natural_uv_domain_with_nurb(k)?;

    // for a sequence of intersection tolerance distances
    let mut dropping_tol = approx_tol / 100.0;
    for _ in 0..5 {
        // intersect the point with the surface; the double converts to the solve's
        // SmZoneTol3d parameter (USE_DEFAULT -> zone tolerance, then fabs)
        // with point testing off (`m_bPointTestEnabled = FALSE` around the solves), so
        // every solution is kept without classifying it against the trim boundaries
        let solutions = surface.global_point_solve_point_test_off::<O>(
            k,
            handle,
            &domain,
            SolverOperation::Intersect,
            pnt,
            zone_tol3d(k, dropping_tol),
            None,
            SolutionRequested::All,
        )?;
        if !solutions.is_empty() {
            return Ok(Some(solutions));
        }
        dropping_tol *= 10.0;
    }

    // Unable to drop point
    Ok(None)
}

/// Whether the surface is closed in `param` over `domain` (`IsClosed`).
fn is_closed(
    k: &Kernel,
    surface: &Surface,
    domain: &Extent2d,
    param: SurfParamType,
) -> Result<bool> {
    Ok(surface.is_closed(k, domain, param, None, false)?.0)
}

/// `sm_TwoPntsIntersection`: the surface/surface intersection curve through a start
/// point (and optionally an end point) known to be on both surfaces, headed along
/// `direction`. The points are dropped onto both surfaces (on a closed surface, the
/// seam copy on the side `direction` points to), then `PointBasedSurfaceIntersect` traces
/// the curve at `tol_3d` with a 30 degree angle tolerance.
///
/// The drops' solutions name their surface ([`SurfaceHandle`]), as upstream's do
/// (`sm_SurfaceDropPoint`, SmFilletGeom.cpp:161): `SmGlobalSolver::IdenticalSolutions`
/// then merges seam near-duplicates within `1e-4` of the surface's UV domain, and the
/// `solutions.len() == 2` seam test (cpp:286) counts what upstream counts (review of
/// #264; with the object-less handle the tolerance was only `100 * EFF_ZERO * (1 + |s|)`).
///
/// `None` when a point does not drop onto a surface ([`surface_drop_point`]'s `None`,
/// upstream's `SM_ERR` from that drop), before `direction` is touched: there is no curve
/// through the points.
///
/// # Errors
///
/// Those of the point drops ([`surface_drop_point`]) and of
/// [`Surface::point_based_surface_intersect`]; [`SolidError::InvalidInput`] for a zero
/// direction. `direction` is unitised in place before the intersection (upstream
/// `pDirection->Unitize()`).
pub fn two_pnts_intersection(
    k: &Kernel,
    start_pnt: Point3,
    opt_end_pnt: Option<Point3>,
    direction: &mut Vec3,
    opt_end_direction: Option<Vec3>,
    surf1: &Surface,
    surf2: &Surface,
    tol_3d: f64,
) -> Result<Option<PointIntersection>> {
    // surface size locals
    let domain1 = surf1.natural_uv_domain_with_nurb(k)?;
    let domain2 = surf2.natural_uv_domain_with_nurb(k)?;

    let ssi_tol = tol_3d; // use caller-specified tol for SSI.
    let angle_tol = deg2rad(30.0);
    let dropping_tol = ssi_tol;

    // Drop start point onto surf1 - watch for closed surfaces
    let mut surface1_points: Vec<Point2> = Vec::new();
    let mut surface2_points: Vec<Point2> = Vec::new();
    // (the solutions name the surface they were dropped onto, as upstream's do)
    let Some(solutions) = surface_drop_point(
        k,
        surf1,
        Some(SurfaceHandle(surf1)),
        start_pnt,
        dropping_tol,
    )?
    else {
        return Ok(None);
    };
    let mut index11 = 0;
    // Please note that it is possible that this point lies on the seam of a closed surface.
    if solutions.len() == 2 {
        // Closed surface
        let uv = solution_uv(&solutions, 0);
        let uv_dir = drop_vector(k, surf1, uv, *direction)?;
        if (is_closed(k, surf1, &domain1, SurfParamType::U)? && uv_dir.x < 0.0)
            || (is_closed(k, surf1, &domain1, SurfParamType::V)? && uv_dir.y < 0.0)
        {
            index11 = 1;
        }
    }
    let uv11 = solution_uv(&solutions, index11);

    // Drop start point onto surf2 - watch for closed surfaces
    let Some(solutions) = surface_drop_point(
        k,
        surf2,
        Some(SurfaceHandle(surf2)),
        start_pnt,
        dropping_tol,
    )?
    else {
        return Ok(None);
    };
    let mut index21 = 0;
    if solutions.len() == 2 {
        // Closed surface
        let uv = solution_uv(&solutions, 0);
        let uv_dir = drop_vector(k, surf2, uv, *direction)?;
        if (is_closed(k, surf2, &domain2, SurfParamType::U)? && uv_dir.x < 0.0)
            || (is_closed(k, surf2, &domain2, SurfParamType::V)? && uv_dir.y < 0.0)
        {
            index21 = 1;
        }
    }
    let uv21 = solution_uv(&solutions, index21);

    // add start points into surfacePoint arrays
    surface1_points.push(uv11);
    surface2_points.push(uv21);

    // when given a stop point - drop it onto the surfaces
    if let Some(end_pnt) = opt_end_pnt {
        // Drop end point onto surf1 - watch for closed surfaces
        let Some(solutions) =
            surface_drop_point(k, surf1, Some(SurfaceHandle(surf1)), end_pnt, dropping_tol)?
        else {
            return Ok(None);
        };
        let mut index12 = 0;
        if solutions.len() == 2 {
            // Closed surface
            for ii in 0..2 {
                let uv = solution_uv(&solutions, ii);
                let uv_dir = drop_vector(k, surf1, uv, *direction)?;
                if uv_dir.dot(uv - uv11) < 0.0 {
                    index12 = 1;
                    break;
                }
            }
        }
        let uv12 = solution_uv(&solutions, index12);

        // Drop end point onto surf2 - watch for closed surfaces
        let Some(solutions) =
            surface_drop_point(k, surf2, Some(SurfaceHandle(surf2)), end_pnt, dropping_tol)?
        else {
            return Ok(None);
        };
        let mut index22 = 0;
        if solutions.len() == 2 {
            // Closed surface
            for ii in 0..2 {
                let uv = solution_uv(&solutions, ii);
                let uv_dir = drop_vector(k, surf2, uv, *direction)?;
                if uv_dir.dot(uv - uv21) < 0.0 {
                    index22 = 1;
                }
            }
        }
        let uv22 = solution_uv(&solutions, index22);

        // add dropped endPoints to SurfacePoint arrays
        surface1_points = ends_on_one_pass(
            k,
            surf1,
            &domain1,
            [start_pnt, end_pnt],
            [uv11, uv12],
            tol_3d,
        )?
        .to_vec();
        surface2_points = ends_on_one_pass(
            k,
            surf2,
            &domain2,
            [start_pnt, end_pnt],
            [uv21, uv22],
            tol_3d,
        )?
        .to_vec();
    }

    // SER(pDirection->Unitize()): a zero direction is stored as (0,0,1) before the
    // error is returned
    *direction = match direction.unitize() {
        Ok(unit) => unit,
        Err(e) => {
            *direction = Vec3::Z;
            return Err(e);
        }
    };

    surf1
        .point_based_surface_intersect(
            k,
            &domain1,
            surf2,
            &domain2,
            &surface1_points,
            &surface2_points,
            [false, false],
            [Some(*direction), opt_end_direction],
            Some(ssi_tol),
            Some(angle_tol),
        )
        .map(Some)
}

/// Not upstream (solidcraft#41697): the UV points on `surface` of a trace's start and end
/// (`points`), found as `picked`, on one pass of the surface where it passes a point more than
/// once without being closed. A round is built on past both ends of its edge, and along the edge
/// of a face that closes on itself it runs round again. Where that face closes in a sharp corner
/// the round ends there, and it passes the corner's point a second time, a whole turn along
/// itself and equally near: which of the two a search by the point alone returns is its
/// rounding's, so it changed with the part's place. The two ends of one trace lie on one pass.
///
/// Each point is searched for again beside the other's place, in each direction of the surface,
/// where the surface there is nearer the point than the other point is. A place found within
/// `tol` of the point is taken where it is less than half as far from the other's in that
/// direction, and no farther in the other one. `picked` stands otherwise, and on a surface
/// closed over `domain`, whose two places of a point are its seam's (the trace's direction
/// chooses there).
///
/// # Errors
/// Those of the closure tests, the drops and the evaluations.
fn ends_on_one_pass(
    k: &Kernel,
    surface: &Surface,
    domain: &Extent2d,
    points: [Point3; 2],
    picked: [Point2; 2],
    tol: f64,
) -> Result<[Point2; 2]> {
    if is_closed(k, surface, domain, SurfParamType::U)?
        || is_closed(k, surface, domain, SurfParamType::V)?
    {
        return Ok(picked);
    }
    let [start, end] = points;
    let [start_uv, end_uv] = picked;
    let between = start.distance(end);
    // the place of `p` beside `to`, where `from` is on another pass than `to`
    let beside = |p: Point3, from: Point2, to: Point2| -> Result<Option<Point2>> {
        for along_u in [true, false] {
            let guess = if along_u {
                Point2::new(to.x, from.y)
            } else {
                Point2::new(from.x, to.y)
            };
            if guess == from || surface.evaluate_point(k, guess)?.distance(p) > between {
                continue;
            }
            let options = DropPointOptions {
                guess_uv: Some(guess),
                ..DropPointOptions::default()
            };
            let found = surface.drop_point::<NoObject>(k, p, domain, &options)?;
            if !found.success || found.gap > tol {
                continue;
            }
            let (was, now) = (from - to, found.result_uv - to);
            let (along, across) = if along_u {
                ((was.x, now.x), (was.y, now.y))
            } else {
                ((was.y, now.y), (was.x, now.x))
            };
            if along.1.abs() < 0.5 * along.0.abs() && across.1.abs() <= across.0.abs() + EFF_ZERO {
                return Ok(Some(found.result_uv));
            }
        }
        Ok(None)
    };
    if let Some(start_uv) = beside(start, start_uv, end_uv)? {
        return Ok([start_uv, end_uv]);
    }
    if let Some(end_uv) = beside(end, end_uv, start_uv)? {
        return Ok([start_uv, end_uv]);
    }
    Ok(picked)
}

/// `DropVectors(uv, TRUE, TRUE, 1, &direction, &uv_dir)`.
fn drop_vector(k: &Kernel, surface: &Surface, uv: Point2, direction: Vec3) -> Result<Vec2> {
    let dropped = drop_vectors_at(k, surface, uv, Side::Left, Side::Left, &[direction])?;
    dropped
        .first()
        .copied()
        .ok_or_else(|| defect(OP_TWO_PNTS, NO_DROPPED_VECTOR))
}

/// `sm_FindStepoffUV`: the guess UVs for `PointOnPlaneSolve`: for each of the solver's
/// two edge uses, the point stepped off the edge along the binormal by
/// `|stepoff_dist|` at `curve_param`, dropped (closest point) onto the edge use's face
/// surface within the face's UV domain.
///
/// # Errors
///
/// A blend failure (`SM_ERR_NULL_POINTER`) for a solver without both edge
/// uses, an edge use without a face or a face without a surface; `SM_ERR` when a drop
/// finds nothing; those of the step-off evaluation and point solve.
pub fn find_stepoff_uv(
    k: &Kernel,
    brep: &mut Brep,
    solver: &ConstantRadiusAssistedFs,
    curve_param: f64,
    stepoff_dist: f64,
) -> Result<[Point2; 2]> {
    let mut uvs = [Point2::new(0.0, 0.0); 2];
    for (slot, edgeuse) in uvs.iter_mut().zip(solver.solver.edgeuses) {
        let eu = edgeuse.ok_or_else(|| broken_link(OP_STEPOFF, SOLVER_NO_EU))?;
        let face =
            edgeuse_face(brep, eu)?.ok_or_else(|| broken_link(OP_STEPOFF, SOLVER_EU_NO_FACE))?;
        face2::surface(brep, face)?
            .ok_or_else(|| broken_link(OP_STEPOFF, SOLVER_FACE_NO_SURFACE))?;
        // Step off the edge along the binormal direction
        let step = evaluate_binormal_step_off(
            k,
            brep,
            eu,
            curve_param,
            stepoff_dist.abs(),
            &StepOffOptions::default(),
        )?;
        // The step-off needs the B-rep mutably, so the face's surface (checked above,
        // in upstream's order) is borrowed again after it.
        let surface = face2::surface(brep, face)?
            .ok_or_else(|| broken_link(OP_STEPOFF, SOLVER_FACE_NO_SURFACE))?;
        let tol = solver.solver.approx_tol_3d;
        // Make the surface think that it is a standalone surface (point testing off).
        let solutions = surface.global_point_solve_point_test_off::<NoObject>(
            k,
            Some(NoObject),
            &face2::uv_domain(brep, face)?,
            SolverOperation::Minimize,
            step.point,
            zone_tol3d(k, tol),
            None,
            SolutionRequested::Single,
        )?;
        if solutions.is_empty() {
            return Err(defect(OP_STEPOFF, STEPOFF_NO_FOOT));
        }
        *slot = solution_uv(&solutions, 0);
    }
    Ok(uvs)
}

/// `CalculateUVDomainFromUVTrimCurves(rNewFaceDomain)` with upstream's defaults
/// (`bLimitDomain = TRUE`, no loop gaps) and its status ignored, as upstream does: on
/// any error but an unported callee the input domain stands.
fn uv_domain_from_uv_trim_curves(
    k: &Kernel,
    brep: &mut Brep,
    face: FaceId,
    domain: Extent2d,
) -> Result<Extent2d> {
    match calculate_uv_domain_from_uv_trim_curves(k, brep, face, true, false, false) {
        Ok(d) => Ok(d.domain),
        Err(e) if e.is_unported_or_cancelled() => Err(e),
        Err(_) => Ok(domain),
    }
}

/// `SmFace::Point3DClassify` ([`crate::query::face::p1::point_3d_classify`]): the
/// classification's point class and whether the call returned `SM_SUCCESS` (upstream
/// compares the status and does not propagate it). `zone_tol_3d` is
/// `SmTol::GetZoneTol3d(pOrigFace)` for both faces; the flags are upstream's `TRUE`
/// (check boundaries first), `FALSE` (target loops only), `NULL` (target loops) and
/// `TRUE` (okay to work in UV space). A failed call keeps the class written before the
/// failure; an unported callee propagates.
#[allow(clippy::too_many_arguments)]
fn point_3d_classify(
    k: &Kernel,
    brep: &mut Brep,
    face: FaceId,
    pos: Point3,
    zone_tol_3d: f64,
    check_boundaries_first: bool,
    guess_uv: Option<Point2>,
    target_loops_only: bool,
    target_loops: Option<&[crate::topology::LoopId]>,
    ok_in_uv_space: bool,
) -> Result<(PointClassType, bool)> {
    let mut pc = PointClassification::<EntityRef>::new(zone_tol_3d);
    let r = crate::query::face::p1::point_3d_classify(
        k,
        brep,
        face,
        pos,
        zone_tol_3d,
        check_boundaries_first,
        &mut pc,
        crate::query::face::p1::Point3dClassifyOptions {
            guess_uv,
            tgt_loops_only: target_loops_only,
            tgt_loops: target_loops,
            uv_space_okay: ok_in_uv_space,
        },
    );
    match r {
        Ok(()) => Ok((pc.point_class(), true)),
        Err(e) if e.is_unported_or_cancelled() => Err(e),
        Err(_) => Ok((pc.point_class(), false)),
    }
}

/// What a split's updates know about it, kept for all its objects (#2811, #6478).
#[derive(Clone, Copy, Default)]
pub(crate) struct SplitHints<'a> {
    /// A proved box holding the split-off face: an object farther than the zone tolerance
    /// from it cannot lie on that face.
    pub(crate) new_face_box: Option<&'a Extent3d>,
    /// The split's two faces' UV domains, worked out at its first classification.
    pub(crate) domains: Option<&'a FaceDomains>,
}

/// Each face's UV domain from its trim curves ([`uv_domain_from_uv_trim_curves`]), worked
/// out once and kept for one split's updates. They do not change the two faces' trims (a
/// classification makes any missing UV trim curve before it reads the domain, and a made one
/// is not made again), so every later classification of the split would work out the same
/// domain. On the pegboard of #6478 this was a pass over all edge uses of a face with hundreds
/// of hole loops, about 12 times per split.
#[derive(Default)]
pub(crate) struct FaceDomains(std::cell::RefCell<Vec<(FaceId, Extent2d)>>);

impl FaceDomains {
    fn get(&self, k: &Kernel, brep: &mut Brep, face: FaceId) -> Result<Extent2d> {
        if let Some(&(_, d)) = self.0.borrow().iter().find(|(f, _)| *f == face) {
            return Ok(d);
        }
        let d = face_trim_domain(k, brep, face)?;
        self.0.borrow_mut().push((face, d));
        Ok(d)
    }
}

/// The face's UV domain from its trim curves, as [`classify_face_point`] reads it.
fn face_trim_domain(k: &Kernel, brep: &mut Brep, face: FaceId) -> Result<Extent2d> {
    k.work_counters.add_face_trim_domain();
    let domain = face2::uv_domain(brep, face)?;
    uv_domain_from_uv_trim_curves(k, brep, face, domain)
}

/// `sm_ClassifyFacePoint`: which of two faces that were one face before a split
/// contains `pos`: `0` neither, `1` `orig_face` only, `2` `new_face` only, `3` both.
/// Both surfaces get a normalised point drop (success only inside the face's trimmed UV
/// domain); when that does not decide (both or neither drop, gaps within a factor 20),
/// each face's `Point3DClassify` does.
///
/// # Errors
///
/// [`SolidError::Unported`]: `SmFace::CreateUVTrimCurves` (`topology.face_p3`, through
/// `SmFace::CalculateUVDomainFromUVTrimCurves`), the unported callees of
/// `SmFace::Point3DClassify` ([`crate::query::face::p1::point_3d_classify`]);
/// a blend failure (`SM_ERR_NULL_POINTER`) for a face without a surface.
pub fn classify_face_point(
    k: &Kernel,
    brep: &mut Brep,
    pos: Point3,
    orig_face: FaceId,
    new_face: FaceId,
) -> Result<i32> {
    classify_face_point_in(k, brep, pos, orig_face, new_face, None)
}

/// [`classify_face_point`] reading the faces' domains from `domains`, the ones its split
/// already worked out (#6478).
pub(crate) fn classify_face_point_in(
    k: &Kernel,
    brep: &mut Brep,
    pos: Point3,
    orig_face: FaceId,
    new_face: FaceId,
    domains: Option<&FaceDomains>,
) -> Result<i32> {
    k.work_counters.add_fillet_split_face_classification();
    let face_domain1 = match domains {
        Some(d) => d.get(k, brep, orig_face)?,
        None => face_trim_domain(k, brep, orig_face)?,
    };

    // Use Normalize: it should be over the Face it's in, and don't bother finding the
    // closest approach if it's not.
    let (stat1, mut success1, uv1, gap1) = normalized_drop(k, brep, orig_face, pos, &face_domain1)?;
    if success1 && !face_domain1.contains_point(uv1, 0.0) {
        success1 = false;
    }

    let face_domain2 = match domains {
        Some(d) => d.get(k, brep, new_face)?,
        None => face_trim_domain(k, brep, new_face)?,
    };

    let (stat2, mut success2, uv2, gap2) = normalized_drop(k, brep, new_face, pos, &face_domain2)?;
    if success2 && !face_domain2.contains_point(uv2, 0.0) {
        success2 = false;
    }

    // Best situation: the point drops to one Face and not the other.
    if stat1 && !stat2 {
        return Ok(1);
    }
    if success1 && !success2 {
        return Ok(1);
    }
    if stat2 && !stat1 {
        return Ok(2);
    }
    if success2 && !success1 {
        return Ok(2);
    }

    // SmTol::GetZoneTol3d(pOrigFace): the face's tolerance returned as an SmZoneTol3d,
    // used for both faces
    let tol = zone_tol3d(k, face2::tolerance(brep, orig_face)?);

    // If both succeeded, check gaps. (not upstream: only a gap past the tolerance says the
    // point is off a face. Below it the point lies on both surfaces, and the ratio of two
    // gaps of rounding size says nothing: a point on the new face's boundary, dropped
    // there within a trimmed domain that ends 1e-11 short of it, went to the other face,
    // and its rail with it, #25836.)
    if success1 && gap1.max(gap2) > tol {
        if gap2 > 0.0 && gap1 > gap2 * 20.0 {
            return Ok(2);
        }
        if gap1 > 0.0 && gap2 > gap1 * 20.0 {
            return Ok(1);
        }
    }

    // If we're still here, we'll have to do the more expensive point-in-Face test.
    let guess_uv = if success1 { Some(uv1) } else { None };
    let (class1, stat1) = point_3d_classify(
        k, brep, orig_face, pos, tol, true, guess_uv, false, None, true,
    )?;
    let success1 = class1 != PointClassType::Unknown;

    let guess_uv = if success2 { Some(uv2) } else { None };
    let (class2, stat2) = point_3d_classify(
        k, brep, new_face, pos, tol, true, guess_uv, false, None, true,
    )?;
    let success2 = class2 != PointClassType::Unknown;

    if stat1 && !stat2 {
        return Ok(1);
    }
    if success1 && !success2 {
        return Ok(1);
    }
    if stat2 && !stat1 {
        return Ok(2);
    }
    if success2 && !success1 {
        return Ok(2);
    }

    // Here again, bSuccess1 == bSuccess2.
    if success1 {
        return Ok(3);
    }

    // Point is on the surface, and within both Face domains, but it's not actually
    // within the boundaries of either Face. Let the caller deal with it.
    Ok(0)
}

/// `pFace->GetSurface()->DropPoint(pos, domain, NULL, success, uv, gap, multi,
/// SM_SO_NORMALIZE)`: whether the call succeeded, and its outputs.
fn normalized_drop(
    k: &Kernel,
    brep: &Brep,
    face: FaceId,
    pos: Point3,
    domain: &Extent2d,
) -> Result<(bool, bool, Point2, f64)> {
    let surface = face2::surface(brep, face)?
        .ok_or_else(|| broken_link(OP_CLASSIFY, CLASSIFY_FACE_NO_SURFACE))?;
    let opts = DropPointOptions {
        guess_uv: None,
        operation: SolverOperation::Normalize,
        tgt_seam_side: None,
        want_solutions: false,
    };
    match surface.drop_point::<NoObject>(k, pos, domain, &opts) {
        Ok(d) => Ok((true, d.success, d.result_uv, d.gap)),
        Err(e) if e.is_unported_or_cancelled() => Err(e),
        // DropPoint sets dGap = SM_BIG_DOUBLE before failing
        Err(_) => Ok((false, false, Point2::new(0.0, 0.0), BIG_DOUBLE)),
    }
}

/// `sm_InterpolateEndptsAndTangents`: a curve of dimension `curve_dim` (2 or 3; else 3)
/// from two end points and tangents: a line when the tangents are colinear with the
/// chord, else a conic (a circular arc, or a parabola) through the tangent lines'
/// intersection when it lies between the points and not too close to either, else a
/// cubic Hermite with tangent lengths scaled by the intersection distances. The tangents
/// are unitised, then scaled for the Hermite case, in place.
///
/// # Errors
///
/// Those of the line/line closest point, the angle computation and the curve creation.
pub fn interpolate_endpts_and_tangents(
    start_pnt: Point3,
    end_pnt: Point3,
    start_vec: &mut Vec3,
    end_vec: &mut Vec3,
    curve_dim: u64,
) -> Result<BSplineCurve> {
    let curve_dim = if (2..=3).contains(&curve_dim) {
        curve_dim
    } else {
        3
    };

    // Unitize tangents  // Don't quit just because of zero vectors.
    *start_vec = start_vec.unitize_or_z();
    *end_vec = end_vec.unitize_or_z();

    // Note: IsColinearWith() returns TRUE if the points are coincident.
    let dist_between_pts = start_pnt.distance(end_pnt);

    if dist_between_pts > EFF_ZERO && start_vec.is_colinear_with(*end_vec, start_pnt, end_pnt) {
        // Will create a line first
        return BSplineCurve::create_line_segment(curve_dim, start_pnt, end_pnt);
    }

    // Will attempt to make a conic
    let (t1, t2) = line_line_closest_point(start_pnt, *start_vec, end_pnt, *end_vec)?;

    // If the intersection is between the points, the intersection parameters will
    // have opposite signs.
    let mut can_make_conic = t1 * t2 < -EFF_ZERO;

    // Also don't make conic if it hits right next to one point.
    can_make_conic &= t1.abs() > 0.1 * dist_between_pts;
    can_make_conic &= t2.abs() > 0.1 * dist_between_pts;

    let knots = [0.0, 1.0];
    if can_make_conic {
        // Make conic
        let mid_pnt = start_pnt + *start_vec * t1;
        let cntrl_poly = [start_pnt, mid_pnt, end_pnt];
        let knot_mult = [3usize, 3];
        let mut weights = [1.0, 1.0, 1.0];
        if (t1 + t2).abs() < EFF_ZERO_SQRT {
            // Make circular arc
            let vec = end_pnt - start_pnt;
            let angle = vec.angle_between(*start_vec)?;
            weights[1] = det::cos(angle);
            BSplineCurve::create_canonical(&CanonicalData {
                dim: curve_dim,
                degree: 2,
                control_points: &cntrl_poly,
                form: BSplineCurveForm::Unspecified,
                knot_multiplicities: &knot_mult,
                knots: &knots,
                knot_type: KnotType::Unspecified,
                weights: Some(&weights),
                trim: None,
            })
        } else {
            // Make parabola: no weights.
            BSplineCurve::create_canonical(&CanonicalData {
                dim: curve_dim,
                degree: 2,
                control_points: &cntrl_poly,
                form: BSplineCurveForm::Unspecified,
                knot_multiplicities: &knot_mult,
                knots: &knots,
                knot_type: KnotType::Unspecified,
                weights: None,
                trim: None,
            })
        }
    } else {
        // Can not make conic curve, create cubic Hermite instead
        // First, Adjust the lengths of direction vectors
        let mut t1 = t1.abs();
        let mut t2 = t2.abs();
        // Don't allow zero-length vectors (coincident control points)
        if t1 < t2 / 10.0 {
            t1 = t2 / 10.0;
        }
        if t2 < t1 / 10.0 {
            t2 = t1 / 10.0;
        }
        let sum = t1 + t2;
        *start_vec *= dist_between_pts * t1 / sum;
        *end_vec *= dist_between_pts * t2 / sum;
        let herm = HermiteCurve::new(start_pnt, *start_vec, end_pnt, *end_vec, curve_dim);
        let cntrl_poly = herm.bezier_points();
        let knot_mult = [4usize, 4];
        BSplineCurve::create_canonical(&CanonicalData {
            dim: curve_dim,
            degree: 3,
            control_points: &cntrl_poly,
            form: BSplineCurveForm::Unspecified,
            knot_multiplicities: &knot_mult,
            knots: &knots,
            knot_type: KnotType::Unspecified,
            weights: None,
            trim: None,
        })
    }
}

/// `sm_AdjustUVOnSeam`: when `uv` lies on a seam of a closed surface (within a
/// thousandth of the domain length), moves it to the other side of the seam if the
/// surface derivative across the seam there points away from `ref_direction` (angle
/// above 90 degrees).
///
/// # Errors
///
/// Those of the derivative evaluation and the angle computations.
pub fn adjust_uv_on_seam(
    k: &Kernel,
    surf: &Surface,
    ref_direction: Vec3,
    uv: &mut Point2,
) -> Result<()> {
    let domain = surf.natural_uv_domain_with_nurb(k)?;
    let min = domain.min();
    let max = domain.max();

    let (_pnt, mut du, mut dv) = surf.evaluate_1st_derivatives(k, *uv, true, true)?;

    if is_closed(k, surf, &domain, SurfParamType::U)? {
        let tolerance_2d = domain.x_length() / 1000.0;
        if (uv.x - min.x).abs() < tolerance_2d {
            let angle = du.angle_between(ref_direction)?;
            if angle > PI / 2.0 {
                uv.x += domain.x_length();
            }
        } else if (uv.x - max.x).abs() < tolerance_2d {
            du = -du; // Backwards from top of domain.
            let angle = du.angle_between(ref_direction)?;
            if angle > PI / 2.0 {
                uv.x -= domain.x_length();
            }
        }
    }

    if is_closed(k, surf, &domain, SurfParamType::V)? {
        let tolerance_2d = domain.y_length() / 1000.0;
        if (uv.y - min.y).abs() < tolerance_2d {
            let angle = dv.angle_between(ref_direction)?;
            if angle > PI / 2.0 {
                uv.y += domain.y_length();
            }
        } else if (uv.y - max.y).abs() < tolerance_2d {
            dv = -dv; // Backwards from top of domain.
            let angle = dv.angle_between(ref_direction)?;
            if angle > PI / 2.0 {
                uv.y -= domain.y_length();
            }
        }
    }

    Ok(())
}

/// `sm_CreateCubicRailRailInterpolant`: a 2D (parameter space) cubic round the
/// intersection of two solvers' rails on `face`, from `start_pnt` with `start_tangent`
/// to `end_pnt` with `end_tangent`; `bulge_factor` in `[0, 1]` sets how far towards the
/// intersection its handles go (bigger is sharper). The curve itself is
/// [`cubic_rail_rail_curve`]. `hold_end_radii` is passed to `RailRailIntersect` (the
/// fork's `bHoldEndRadii`, tangency-labs/smlib@465b62b; `true` is upstream).
///
/// # Errors
///
/// Those of `SmFilletSolver::FindIndexOfRailOnFace` and `RailRailIntersect`
/// ([`SolidError::Unported`] at its `SmTemporaryRadiusChange`,
/// `blend.fillet_executive_p2`); a blend failure (`SM_ERR_NULL_POINTER`) for a
/// rail index past the solver's two edge uses, a missing edge use or vertex use (all
/// dereferenced unchecked upstream); `SM_ERR` when the rails do not intersect; those of
/// the angle computations and [`BSplineCurve::create_canonical`].
pub fn create_cubic_rail_rail_interpolant(
    k: &Kernel,
    brep: &mut Brep,
    fil_solver1: &mut dyn FilletSolverOps,
    fil_solver2: &mut dyn FilletSolverOps,
    face: FaceId,
    corner_vert: VertexId,
    start_pnt: Point3,
    start_tangent: Vec3,
    end_pnt: Point3,
    end_tangent: Vec3,
    bulge_factor: f64,
    hold_end_radii: bool,
) -> Result<BSplineCurve> {
    const OP: &str = "blend::fillet_geom::p1::create_cubic_rail_rail_interpolant";
    let solver_edgeuse = |fs: &FilletSolver, i: usize| {
        fs.edgeuses
            .get(i)
            .copied()
            .flatten()
            .ok_or_else(|| broken_link(OP, RAIL_INDEX_NO_EU))
    };
    // First, calculate the intersection of two rails
    let rail_index = fil_solver1
        .solver()
        .find_index_of_rail_on_face(brep, Some(face))?;
    let other_rail_index = fil_solver2
        .solver()
        .find_index_of_rail_on_face(brep, Some(face))?;
    // Derive guess uv point here
    let mut eu = solver_edgeuse(fil_solver1.solver(), rail_index)?;
    let eu_vertex = |brep: &Brep, eu: EdgeuseId| -> Result<(VertexuseId, Option<VertexId>)> {
        let vu = eu1::vertexuse(brep, eu)?.ok_or_else(|| broken_link(OP, EU_NO_VU))?;
        Ok((vu, vertexuse_unit::vertex(brep, vu)?))
    };
    if eu_vertex(brep, eu)?.1 != Some(corner_vert) {
        eu = solver_edgeuse(fil_solver2.solver(), other_rail_index)?;
    }
    let (vu, _) = eu_vertex(brep, eu)?;
    // ComputeUVPoint(sUVGuess) with its default bOKToMakeUVTrimCurve = TRUE; its status
    // is ignored upstream, so a failure leaves SmPoint2d()'s undefined point;
    // fork 9b7cd48 passes this on (SER)
    let uv_guess = vertexuse_unit::compute_uv_point(k, brep, vu, true)?;

    let mut tsect_pnt1 = TsectPnt::default();
    let mut tsect_pnt2 = TsectPnt::default();
    let found_intersection = FilletSolver::rail_rail_intersect(
        fil_solver1,
        fil_solver2,
        k,
        Some(&mut *brep),
        uv_guess,
        rail_index,
        other_rail_index,
        &mut tsect_pnt1,
        &mut tsect_pnt2,
        hold_end_radii,
    )?;
    if !found_intersection {
        return Err(
            Failure::new(OP, BlendFailure::RailCrossingNotConverged { face })
                .at(EntityRef::Face(face))
                .into_error(),
        );
    }
    let rail_srf = match rail_index {
        0 => SrfIndex::First,
        1 => SrfIndex::Second,
        _ => return Err(broken_link(OP, RAIL_INDEX_PAST)),
    };
    // SmPoint2d to SmPoint3d: z = 0
    let uv_pnt = Point3::from(tsect_pnt1.uv_pos(rail_srf));

    cubic_rail_rail_curve(
        start_pnt,
        start_tangent,
        end_pnt,
        end_tangent,
        uv_pnt,
        bulge_factor,
    )
}

/// The curve of [`create_cubic_rail_rail_interpolant`] from its data: a 2D cubic of two
/// spans from `start_pnt` to `end_pnt`, leaving along `start_tangent` and `end_tangent`
/// (each pointing away from its end; only their directions are read) and bending round
/// `crossing`, where the two rails meet. Its control points are the ends, the crossing,
/// and between them one handle on each tangent line, placed so that its projection on
/// the line from its end to the crossing is `bulge_factor` of that line. So the curve
/// stays inside its control polygon, and it is the same curve from either end.
///
/// Not as upstream (#29150). `sm_CreateCubicRailRailInterpolant` passes degree 2 to
/// `SmBSplineCurve::CreateCanonical` with these five control points and the knot
/// multiplicities 4, 1, 4 of a cubic, and `N_IgesCorrectCrvKnots` then drops the start
/// handle only: the curve depended on which rail it started from. It also scales the
/// handles by the lengths of the tangents it is given, which are first derivatives of
/// the rails' interpolant over its parameter range, not directions: a handle's distance
/// grew with the square of the corner's size and went past the crossing (at the rib tip
/// of #29150 by 14.7 mm, off the face).
///
/// # Errors
///
/// Those of the unitisations (a zero tangent), the angle computations and
/// [`BSplineCurve::create_canonical`].
pub(crate) fn cubic_rail_rail_curve(
    start_pnt: Point3,
    start_tangent: Vec3,
    end_pnt: Point3,
    end_tangent: Vec3,
    crossing: Point3,
    bulge_factor: f64,
) -> Result<BSplineCurve> {
    let handle = |end: Point3, tangent: Vec3| -> Result<Point3> {
        let direction = tangent.unitize()?;
        let to_crossing = crossing - end;
        let angle = direction.angle_between(to_crossing)?;
        let len = (bulge_factor * to_crossing.length() / det::cos(angle)).abs();
        Ok(end + direction * len)
    };
    let p1 = handle(start_pnt, start_tangent)?;
    let p2 = handle(end_pnt, end_tangent)?;

    let cntrl_poly = [start_pnt, p1, crossing, p2, end_pnt];
    let knots = [0.0, 0.5, 1.0];
    let knot_mult = [4, 1, 4];
    BSplineCurve::create_canonical(&CanonicalData {
        dim: 2,
        degree: 3,
        control_points: &cntrl_poly,
        form: BSplineCurveForm::Unspecified,
        knot_multiplicities: &knot_mult,
        knots: &knots,
        knot_type: KnotType::Unspecified,
        weights: None,
        trim: None,
    })
}

/// `smos_CleanUpNoise`: removes floating-point noise up to four decimal places
/// (`1.1300000000007` becomes `1.13`); a value with no such noise is returned
/// unchanged.
#[must_use]
pub fn clean_up_noise(x: f64) -> f64 {
    const NUM_DECIMAL_PLACES: u32 = 4;
    // let   x = dRound + dDecimals
    // where  dRound    = largest integer smaller than x
    // and    dDecimals = the decimals in x.
    let mut tol_scaled = EFF_ZERO * (1.0 + x.abs());
    let mut round = x.floor();
    let mut decimals = x - round;
    let mut incr = 1.0;
    for _ in 1..=NUM_DECIMAL_PLACES {
        // if dDecimals are equal to 1.0
        if 1.0 - decimals < tol_scaled {
            // return integer value (dRound + 1)
            round += incr;
            return round;
        }

        // when dDecimals are equal to 0.0
        if decimals < tol_scaled {
            // return integer value (dRound)
            return round;
        }

        // left shift (base 10) dDecimals so that its largest numeral is now an integer
        incr *= 0.1;
        decimals *= 10.0;
        tol_scaled *= 10.0;
        let one_digit = decimals.floor();
        decimals -= one_digit;
        round += incr * one_digit;
    }
    x // No change
}

/// `sm_CleanupNoise`: [`clean_up_noise`] on both coordinates.
#[must_use]
pub fn cleanup_noise(uv: Point2) -> Point2 {
    Point2::new(clean_up_noise(uv.x), clean_up_noise(uv.y))
}

/// `sm_ExamineNFixFilletGeoms`: at an Nx2 tangent corner where the rails of two
/// adjacent fillets (`geom1` at its start or end, `geom2` likewise) fail to meet at
/// the fillet vertices `start_fv` and `end_fv`, copies the boundary control-point row
/// of the fillet surface that does meet them (within `dist_tol`) onto the one that
/// does not (reversed when the surfaces run in opposite directions; end points only
/// when the rows differ in length) and rebuilds the adjusted surface's rails as its
/// iso-curves. Only cubic-or-higher B-spline fillet surfaces are examined; nothing is
/// done when neither surface needs adjusting. Not upstream (#23151): a round kept as its
/// definition needs none either where both vertices lie on it within `dist_tol`, inside
/// its domain: the shared section then runs across it.
///
/// # Errors
///
/// `solvers` are the two geometries' fillet solvers (`GetFilletSolver()`), used on the
/// adjusting path for the offset surface each rebuilt rail is dropped onto. The same
/// geometry may be passed twice (`SmFilletEdge::CalcCrossSection` does so for a closed
/// loop).
///
/// # Errors
///
/// A blend failure (`SM_ERR_NULL_POINTER`) for a geometry without a fillet
/// surface or rails, or, on the adjusting path, a solver without the rail's offset
/// surface (upstream dereferences them); [`BlendFailure::FilletSetUpInvalid`]
/// ([`FilletSetUp::RailOffsetSurface`], `SM_ERR_NULL_POINTER`) when the adjusting path
/// needs a solver the caller did not pass in `solvers`; `SM_ERR` when both surfaces
/// need adjusting and one does not hold both vertices; those of the rail drop onto the solver's offset surface
/// (`SmSurface::DropCurve`, unit `intersect.surface_drop_lib_p3`; a failed drop only
/// skips the rail, [`SolidError::Unported`] propagates).
pub fn examine_n_fix_fillet_geoms(
    k: &Kernel,
    fb: &mut FilletBrep,
    geom1: FilletGeomId,
    at_start_of_geom1: bool,
    geom2: FilletGeomId,
    at_start_of_geom2: bool,
    start_fv: VertexId,
    end_fv: VertexId,
    dist_tol: f64,
    solvers: [Option<&mut ConstantRadiusAssistedFs>; 2],
) -> Result<()> {
    let [solver1, solver2] = solvers;
    examine_n_fix_fillet_geoms_with_solvers(
        k,
        fb,
        geom1,
        at_start_of_geom1,
        geom2,
        at_start_of_geom2,
        start_fv,
        end_fv,
        dist_tol,
        [solver1.map(|s| &s.solver), solver2.map(|s| &s.solver)],
    )
    .map(|_| ())
}

/// [`examine_n_fix_fillet_geoms`] with the geometries' `SmFilletSolver` bases
/// (`GetFilletSolver()`, resolved by the caller; the same solver may be passed twice).
/// The rebuilt rail is dropped onto a copy of the solver's offset surface with its
/// offset distance set to `0` (upstream sets it on the solver's surface and restores it
/// after the drop, which itself runs on a copy here).
///
/// Returns the round the shared section runs across short of its end, if there is one
/// (not upstream, #23151): a round kept as its definition that holds both vertices away
/// from its end row. It is not adjusted; its trim there is the section lifted onto it
/// ([`crate::blend::blend_corner::proved_trim::lifted_trim`]), which the caller makes.
///
/// # Errors
///
/// As [`examine_n_fix_fillet_geoms`]; `Unsupported` where the section runs across one
/// round and is not the other's end row either.
#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
pub fn examine_n_fix_fillet_geoms_with_solvers(
    k: &Kernel,
    fb: &mut FilletBrep,
    geom1: FilletGeomId,
    at_start_of_geom1: bool,
    geom2: FilletGeomId,
    at_start_of_geom2: bool,
    start_fv: VertexId,
    end_fv: VertexId,
    dist_tol: f64,
    solvers: [Option<&FilletSolver>; 2],
) -> Result<Option<FilletGeomId>> {
    // the round the shared section runs across, short of its end
    let mut crossed = None;
    let start_pnt = fb.vertex_point(start_fv)?;
    let end_pnt = fb.vertex_point(end_fv)?;

    let geoms = [geom1, geom2];
    let at_start_of_geom = [at_start_of_geom1, at_start_of_geom2];

    // check state - only high degree bspline surfaces can be examined
    {
        let surface1 = fb
            .geom(geom1)?
            .fillet_surface(None)?
            .ok_or_else(|| broken_link(OP_EXAMINE, GEOM_NO_SURFACE))?;
        let surface2 = fb
            .geom(geom2)?
            .fillet_surface(None)?
            .ok_or_else(|| broken_link(OP_EXAMINE, GEOM_NO_SURFACE))?;
        if surface1.degree_with_nurb(k, SurfParamType::U)? < 3
            || surface2.degree_with_nurb(k, SurfParamType::U)? < 3
            || !surface1.is_kind_of(BSplineSurface::TYPE)?
            || !surface2.is_kind_of(BSplineSurface::TYPE)?
        {
            // Can only fix non-analytic nurb fillets
            return Ok(crossed);
        }
    }

    // Determine which fillet surface need be adjusted
    let mut adjust_surf = [true, true];
    let mut orient = [OrientType::Same, OrientType::Same];
    // the corners of each surface's end row the two vertices are matched with
    let mut matched = [[Point2::new(0.0, 0.0); 2]; 2];

    // iter each Surface
    for ((((&geom, &at_start), adjust), orient_i), matched_i) in geoms
        .iter()
        .zip(&at_start_of_geom)
        .zip(adjust_surf.iter_mut())
        .zip(orient.iter_mut())
        .zip(matched.iter_mut())
    {
        let surface = fb
            .geom(geom)?
            .fillet_surface(None)?
            .ok_or_else(|| broken_link(OP_EXAMINE, GEOM_NO_SURFACE))?;
        let domain = surface.natural_uv_domain_with_nurb(k)?;
        let (uv1, uv2) = if at_start {
            (domain.evaluate(0.0, 0.0), domain.evaluate(0.0, 1.0))
        } else {
            (domain.evaluate(1.0, 0.0), domain.evaluate(1.0, 1.0))
        };

        let pnt1 = surface.evaluate_point(k, uv1)?;
        let pnt2 = surface.evaluate_point(k, uv2)?;
        let mut start_dist = start_pnt.distance(pnt1);
        let dist2 = start_pnt.distance(pnt2);
        let end_dist;
        // the corner of the end row each vertex is matched with
        let (start_uv, end_uv);
        if start_dist < dist2 {
            end_dist = end_pnt.distance(pnt2);
            (start_uv, end_uv) = (uv1, uv2);
        } else {
            start_dist = dist2;
            end_dist = end_pnt.distance(pnt1);
            *orient_i = OrientType::Opposite;
            (start_uv, end_uv) = (uv2, uv1);
        }
        *matched_i = [start_uv, end_uv];

        if start_dist < dist_tol && end_dist < dist_tol {
            *adjust = false;
        } else if matches!(surface.kind(), SurfaceKind::ProceduralBlend(_)) {
            // Not upstream (#23151): a round by its definition that holds both vertices is
            // not adjusted either. Two rounds meeting at a slight angle `a` share the first
            // one's section (a Join over the second, `blend_corner::join_gap`): the second
            // round's own end row stands its reach times `sin a` from that section along
            // its rail on the face they share, while the section lies on its surface to
            // second order in `a`. The section is then a curve across the round, lifted
            // onto it and proved against the edge by the cross section's step; moving the
            // end row onto it would move the round off its definition by the first-order
            // distance.
            if holds_both(
                k,
                surface,
                [(start_pnt, start_uv), (end_pnt, end_uv)],
                dist_tol,
            )? {
                *adjust = false;
                crossed = Some(geom);
            }
        }
    }

    let [adjust0, adjust1] = adjust_surf;
    if (crossed.is_some() && (adjust0 || adjust1)) || (adjust0 && adjust1) {
        // Not upstream (solidcraft#36730): where both surfaces hold both vertices, the section
        // runs across both, short of either's end row: two rounds meeting at a slight angle,
        // each with a vertex at its own end (a small round along a chamfer that turns by a
        // fraction of a degree where its edge runs on into an arc). Neither end row moves. The
        // section is drawn on one and lifted onto the other, proved within the tolerance.
        let mut both = geom1 != geom2;
        for (&geom, uv) in geoms.iter().zip(matched) {
            let surface = fb
                .geom(geom)?
                .fillet_surface(None)?
                .ok_or_else(|| broken_link(OP_EXAMINE, GEOM_NO_SURFACE))?;
            let [start_uv, end_uv] = uv;
            both = both
                && holds_both(
                    k,
                    surface,
                    [(start_pnt, start_uv), (end_pnt, end_uv)],
                    dist_tol,
                )?;
        }
        if both {
            return Ok(crossed.or(Some(geom2)));
        }
    }
    if crossed.is_some() && (adjust0 || adjust1) {
        // the section is the end row of neither round: there is no row to share
        return Err(SolidError::Unsupported {
            operation: OP_EXAMINE,
            reason: "two rounds that meet at a corner apart by more than the tolerance: \
                     the section they would share is the end of neither",
        });
    }
    if !adjust0 && !adjust1 {
        // Nothing need to be adjusted at the ends
        if crossed.is_none() && geom1 != geom2 {
            share_end_section(
                fb,
                (geom1, at_start_of_geom1),
                (geom2, at_start_of_geom2),
                orient,
                dist_tol,
            )?;
        }
        return Ok(crossed);
    }
    if adjust0 && adjust1 {
        // Can not adjust both surfaces
        return Err(defect(OP_EXAMINE, BOTH_NEED_ADJUSTING));
    }

    // Copy one row of control points from the 'good' fillet to the 'bad' fillet.
    let (to_geom, to_at_start, from_geom, from_at_start) = if adjust0 {
        (geom1, at_start_of_geom1, geom2, at_start_of_geom2)
    } else {
        (geom2, at_start_of_geom2, geom1, at_start_of_geom1)
    };
    let from_row: Vec<CPoint>;
    {
        let from_surface = fb
            .geom_mut(from_geom)?
            .fillet_surface_mut(None)?
            .ok_or_else(|| broken_link(OP_EXAMINE, GEOM_NO_SURFACE))?;
        let Some(bs) = b_spline_net_mut(from_surface) else {
            return Ok(crossed);
        };
        let gw = bs.get_or_create_gw_nurb()?;
        let row_index = if from_at_start { 0 } else { gw.n() };
        from_row = gw.row(row_index)?.to_vec();
    }
    {
        let to_surface = fb
            .geom_mut(to_geom)?
            .fillet_surface_mut(None)?
            .ok_or_else(|| broken_link(OP_EXAMINE, GEOM_NO_SURFACE))?;
        // Not upstream (#17015): a blend by its definition takes the row on a copy, whose
        // net's distance from the definition is proved again before it replaces the blend.
        // The row moves the net's end by about the gap the join closes, so the old bound
        // no longer holds; the copy keeps the larger of the old bound and the proved one, and
        // a net not proved within the fillet's tolerance (`dist_tol`, the gap this join
        // allows) is refused, never kept with a bound it does not meet.
        if let SurfaceKind::ProceduralBlend(pb) = to_surface.kind_mut() {
            let mut edited = (**pb).clone();
            write_end_row(&mut edited.net, &from_row, to_at_start, orient)?;
            let bound = pb.bound();
            // (a net not proved within the tolerance is the join's refusal; any other
            // failure of the proof, a cancel among them, is passed on as it is)
            let Some(proved) =
                crate::blend::fillet_section::recertify::rebound(k, &edited, dist_tol.max(bound))?
            else {
                return Err(SolidError::Unsupported {
                    operation: OP_EXAMINE,
                    reason: "two rounds that meet at a corner apart by more than the tolerance: \
                             joining them moves a round off its definition",
                });
            };
            edited.def.bound = bound.max(proved);
            edited.def.proved_with_room = false;
            **pb = edited;
        } else {
            let Some(bs) = b_spline_net_mut(to_surface) else {
                return Ok(crossed);
            };
            write_end_row(bs, &from_row, to_at_start, orient)?;
        }
    }

    // Recreate rail curves
    let adjust_fg = to_geom;
    // pAdjustFG->GetFilletSolver()
    let [solver1, solver2] = solvers;
    let adjust_solver = if adjust0 { solver1 } else { solver2 };
    let (surf_domain, rails) = {
        let g = fb.geom(adjust_fg)?;
        let surface = g
            .fillet_surface(None)?
            .ok_or_else(|| broken_link(OP_EXAMINE, GEOM_NO_SURFACE))?;
        (surface.natural_uv_domain_with_nurb(k)?, g.rails)
    };

    for (kk, rail) in rails.into_iter().enumerate() {
        let rail = rail.ok_or_else(|| broken_link(OP_EXAMINE, GEOM_NO_RAIL))?;
        let iso_parameter = if kk == 1 {
            surf_domain.max().y
        } else {
            surf_domain.min().y
        };

        // Produce iso-curve for rail
        let iso = {
            let surface = fb
                .geom(adjust_fg)?
                .fillet_surface(None)?
                .ok_or_else(|| broken_link(OP_EXAMINE, GEOM_NO_SURFACE))?;
            surface.create_iso_parametric_curve(
                k,
                SurfParamType::V,
                iso_parameter,
                0.0,
                None,
                false,
            )?
        };
        // pRail->SetCurve(pIsoCrv, TRUE): the old curve is deleted and the change
        // notification clears the edge uses' UV trim curves and cached gaps
        set_rail_curve(fb.brep_mut(), rail, iso.curve)?;

        // Project the new curve onto the surface of the original brep
        drop_rail_onto_offset_surface(k, fb, adjust_solver, kk, rail, dist_tol)?;
    }

    Ok(crossed)
}

/// Not upstream (#17390): one end section for two blends that end at one ball, each on its own
/// circle of it through the same two feet: the second is led over the sliver of the ball between
/// them ([`shared_section::lead_in`]). Ends that are not so are left as they are.
fn share_end_section(
    fb: &mut FilletBrep,
    (from_geom, from_at_start): (FilletGeomId, bool),
    (to_geom, to_at_start): (FilletGeomId, bool),
    [orient0, orient1]: [OrientType; 2],
    dist_tol: f64,
) -> Result<()> {
    let mut section = {
        let Some(SurfaceKind::BSpline(bs)) = fb
            .geom_mut(from_geom)?
            .fillet_surface_mut(None)?
            .map(Surface::kind_mut)
        else {
            return Ok(());
        };
        let net = bs.get_or_create_gw_nurb()?;
        net.row(if from_at_start { 0 } else { net.n() })?.to_vec()
    };
    if orient0 != orient1 {
        section.reverse();
    }
    if let Some(SurfaceKind::BSpline(bs)) = fb
        .geom_mut(to_geom)?
        .fillet_surface_mut(None)?
        .map(Surface::kind_mut)
    {
        let net = bs.get_or_create_gw_nurb()?;
        if let Some(led) = shared_section::lead_in(net, &section, to_at_start, dist_tol)? {
            *net = led;
        }
    }
    Ok(())
}

/// Whether `surface` holds each of `points` within `tol`, inside its domain: at the parameters
/// given with it, or at its foot on the surface sought from there.
fn holds_both(
    k: &Kernel,
    surface: &Surface,
    points: [(Point3, Point2); 2],
    tol: f64,
) -> Result<bool> {
    let domain = surface.natural_uv_domain_with_nurb(k)?;
    for (pnt, uv) in points {
        if surface.evaluate_point(k, uv)?.distance(pnt) < tol {
            continue;
        }
        let on = crate::blend::blend_corner::foot_on_surface(k, surface, pnt, uv)?
            .filter(|&foot| domain.contains_point(foot, 0.0))
            .map(|foot| surface.evaluate_point(k, foot))
            .transpose()?;
        if !on.is_some_and(|on| pnt.distance(on) < tol) {
            return Ok(false);
        }
    }
    Ok(true)
}

/// `sm_ExamineNFixFilletGeoms`'s copy of the good fillet's end row (`from_row`) into the
/// end of `bs` the join is at (its first row `to_at_start`, else its last): the whole row
/// where the two are as wide, else only its two end points, reversed where the two
/// geometries run opposite ways (`orient`).
fn write_end_row(
    bs: &mut BSplineSurface,
    from_row: &[CPoint],
    to_at_start: bool,
    orient: [OrientType; 2],
) -> Result<()> {
    let from_count = from_row.len().saturating_sub(1);
    let gw = bs.get_or_create_gw_nurb()?;
    let to_count = gw.m();
    let copy_end_points_only = from_count != to_count;
    let row_index = if to_at_start { 0 } else { gw.n() };

    let from_at = |kk: usize| -> Result<CPoint> {
        from_row
            .get(kk)
            .copied()
            .ok_or_else(|| SolidError::invalid_input(OP_EXAMINE, "control net row too short"))
    };
    let [orient0, orient1] = orient;
    if orient0 == orient1 {
        if copy_end_points_only {
            *gw.cpt_mut(row_index, 0)? = from_at(0)?;
            *gw.cpt_mut(row_index, to_count)? = from_at(from_count)?;
        } else {
            for kk in 0..=to_count {
                *gw.cpt_mut(row_index, kk)? = from_at(kk)?;
            }
        }
    } else if copy_end_points_only {
        *gw.cpt_mut(row_index, 0)? = from_at(from_count)?;
        *gw.cpt_mut(row_index, to_count)? = from_at(0)?;
    } else {
        for kk in 0..=to_count {
            *gw.cpt_mut(row_index, kk)? = from_at(to_count - kk)?;
        }
    }
    Ok(())
}

/// The B-spline net of a fillet surface that `IsKindOf(SmBSplineSurface_TYPE)`: a
/// B-spline surface, or the base net of a surface of revolution; a plane never gets
/// here (its degree 1 fails the degree check).
fn b_spline_net_mut(surface: &mut Surface) -> Option<&mut BSplineSurface> {
    match surface.kind_mut() {
        SurfaceKind::BSpline(bs) => Some(bs),
        SurfaceKind::SurfOfRevolution(s) => Some(s.base_mut()),
        SurfaceKind::SurfOfExtrusion(s) => Some(s.base_mut()),
        // (the fork's SmProceduralBlend: its net's control points)
        SurfaceKind::ProceduralBlend(pb) => Some(pb.net_mut()),
        // (the fork's SmBallPatch is an SmBSplineSurface too: its net)
        SurfaceKind::BallPatch(pb) => Some(pb.net_mut()),
        _ => None,
    }
}

/// `SmEdge::SetCurve(pCurve, TRUE)` on a pseudo-B-rep rail: the `SM_NO_CHANGE_GEOMETRY`
/// notification clears each edge use's UV trim curve and drop-curve record and resets
/// its cached edge/face gap (its mate's too) and the cached gaps of the edge's vertex
/// uses; then the curve replaces the old one.
pub(crate) fn set_rail_curve(brep: &mut Brep, rail: EdgeId, curve: Curve) -> Result<()> {
    for eu in edge_unit::edgeuses(brep, rail, None, None)? {
        let mate_eu = mate(brep, eu)?;
        let rec = brep.edgeuse_mut(eu)?;
        rec.uv_trim_curve = None;
        rec.drop_curve_fail = None;
        rec.max_edge_face_gap.reset();
        let vu = rec.vertexuse;
        if let Some(m) = mate_eu {
            brep.edgeuse_mut(m)?.max_edge_face_gap.reset();
        }
        if let Some(vu) = vu {
            let vu = brep.vertexuse_mut(vu)?;
            vu.vertex_edge_gap.reset();
            vu.vertex_face_gap.reset();
        }
    }
    brep.edge_mut(rail)?.curve = Some(curve);
    Ok(())
}

/// The tail of `sm_ExamineNFixFilletGeoms` for one rebuilt rail: drops the rail's new
/// curve onto the solver's offset surface for that rail with its offset distance set to
/// `0` and, when the drop yields one UV curve, makes it the rail's mate edge use's UV
/// curve.
///
/// `adjust_solver` is the adjusted geometry's `GetFilletSolver()`; upstream dereferences
/// it (and `GetSurface(k)` with `NER`) without a null check, so a missing solver or
/// offset surface is `SM_ERR_NULL_POINTER`.
fn drop_rail_onto_offset_surface(
    k: &Kernel,
    fb: &mut FilletBrep,
    adjust_solver: Option<&FilletSolver>,
    rail_index: usize,
    rail: EdgeId,
    dist_tol: f64,
) -> Result<()> {
    let solver = adjust_solver.ok_or_else(|| no_solver_passed(OP_EXAMINE))?;
    // SmFilletSolver::GetSurface(k); NER(pOffsetSurf). The offset distance is set to
    // 0 on a copy (upstream sets it on the solver's surface and restores it below).
    let mut offset_surf = solver
        .surface(rail_index)?
        .ok_or_else(|| broken_link(OP_EXAMINE, SOLVER_NO_OFFSET_SURFACE))?
        .surface
        .clone();
    let offset_surf = &mut offset_surf;
    offset_surf.set_offset_distance(0.0);

    // Drop the 3d curve onto the surface
    let iso_crv = fb
        .brep()
        .edge(rail)?
        .curve
        .as_ref()
        .ok_or_else(|| broken_link(OP_EXAMINE, REBUILT_RAIL_NO_CURVE))?;
    let domain = offset_natural_uv_domain(offset_surf);
    let drop = offset_surface_drop_curve(
        k,
        offset_surf,
        &domain,
        iso_crv,
        &iso_crv.natural_interval(),
        // the double converts to DropCurve's SmApproxTol3d parameter
        approx_tol3d(k, dist_tol),
    );
    let uv_curves = match drop {
        // the sampled max distance and the deviation are not used
        Ok((_max_dist_to_surf, _deviation, uv_curves)) => uv_curves,
        Err(e) if e.is_unported_or_cancelled() => return Err(e),
        // if (eStatus != SM_SUCCESS) continue
        Err(_) => return Ok(()),
    };

    // Will replace the original UV-curve when we have only one result
    if let Ok([uv_curve]) = <[Curve; 1]>::try_from(uv_curves) {
        // upstream dereferences the primary edge use and its mate unchecked
        let prim_eu = primary_edgeuse(fb.brep(), rail)?
            .ok_or_else(|| broken_link(OP_EXAMINE, FE_NO_PRIMARY_EU))?;
        let mate_eu =
            mate(fb.brep(), prim_eu)?.ok_or_else(|| broken_link(OP_EXAMINE, EU_NO_MATE))?;
        // SetUVCurve(pUVCurve) with its defaults (bDeleteOldCurve = FALSE, bDbgWarnLeaks =
        // TRUE); upstream then deletes the curve it replaced
        fb.set_edgeuse_uv_curve(mate_eu, Some(uv_curve), false, true)?;
    }
    Ok(())
}

/// `SmBrep::GetInfiniteRegion` ([`Brep::infinite_region`], unit `topology.brep_p1`):
/// `m_pInfiniteRegion`, which may be NULL.
fn infinite_region(brep: &Brep) -> Option<RegionId> {
    brep.infinite_region()
}

/// `SmRegion::GetShells(rShells)` ([`Region::get_shells`](crate::topology::Region::get_shells))
/// with upstream's default `pOptAttributeId = NULL`: no attribute filter, so the
/// attribute lookup is never called.
fn region_shells(brep: &Brep, region: RegionId) -> Result<Vec<ShellId>> {
    brep.region(region)?.get_shells(None, |_, _| Ok(false))
}

/// `SmBrep::MakeShellVertexTopology(pRegion, rpShell, rpVertex)`
/// ([`topology::brep::p2::make_shell_vertex_topology`](crate::topology::brep::p2::make_shell_vertex_topology)):
/// the new shell and vertex.
fn make_shell_vertex_topology(brep: &mut Brep, region: RegionId) -> Result<(ShellId, VertexId)> {
    crate::topology::brep::p2::make_shell_vertex_topology(brep, Some(region))
}

/// `SmOffsetSurface::Copy(crContext, rpNewSurf)` ([`OffsetSurface::copy`](crate::surface::offset_surface::OffsetSurface::copy);
/// the solver's creation context is the kernel). A solver's offset surface does not own
/// its base (`SmOffsetSurface(d, rSurface, FALSE, ..)`), so the copy shares the base
/// pointer and keeps its [`SurfaceId`](crate::blend::fillet_custom_solver::SurfaceId).
fn offset_surface_copy(k: &Kernel, surface: &OffsetSurface) -> Result<OffsetSurface> {
    Ok(OffsetSurface {
        surface: surface.surface.copy(k)?,
        base_id: surface.base_id,
    })
}

/// `SmOffsetSurface::GetNaturalUVDomain`
/// ([`OffsetSurface::natural_uv_domain`](crate::surface::offset_surface::OffsetSurface::natural_uv_domain)).
fn offset_natural_uv_domain(surface: &OffsetSurface) -> Extent2d {
    surface.surface.natural_uv_domain()
}

/// `SmSurface::DropCurve(crContext, crDropDomain, cr3DCurve, crInterval, dDistTol,
/// rdMaxDistToSurf, rdDeviation, rUVCurves)` on an offset surface (unit
/// `intersect.surface_drop_lib_p3`): the out-parameters `(rdMaxDistToSurf,
/// rdDeviation, rUVCurves)`.
fn offset_surface_drop_curve(
    k: &Kernel,
    surface: &OffsetSurface,
    drop_domain: &Extent2d,
    curve_3d: &Curve,
    interval: &Extent1d,
    dist_tol: f64,
) -> Result<(f64, f64, Vec<Curve>)> {
    // `SmOffsetSurface` does not override `DropCurve`: the general drop
    // (`bKeepAllDropCurves = TRUE`, no fail record) runs on the offset surface as a
    // surface; the port's drop takes a `Surface`, so it runs on a copy of the offset.
    let as_surface = Surface::from(surface.surface.copy(k)?);
    let dropped = as_surface.drop_curve::<NoObject>(
        k,
        drop_domain,
        curve_3d,
        interval,
        dist_tol,
        true,
        None,
        true,
    )?;
    Ok((
        dropped.max_drop_to_surf,
        dropped.max_approx_dev,
        dropped.uv_curves,
    ))
}

/// `JoinVertsByCapping`: when the end of `uv_curve1` (at its max parameter, or min when
/// `orient1` is opposite) and the end of `uv_curve2` (likewise with `orient2`) do not
/// coincide on the fillet surface, fills the gap with up to three iso-parameter UV
/// lines (to the U domain boundary on curve 1's side, along it, and back to curve 2),
/// each lifted to a 3D curve at `this_approx_tol_3d`; the new UV curves, 3D curves and
/// `SM_OT_SAME` orientations are appended to the three lists.
///
/// # Errors
///
/// Those of the curve evaluations, the line creation and [`Surface::lift_curve`].
pub fn join_verts_by_capping(
    k: &Kernel,
    this_approx_tol_3d: f64,
    surface: &Surface,
    uv_curve1: &Curve,
    orient1: OrientType,
    uv_curve2: &Curve,
    orient2: OrientType,
    curves_3d: &mut Vec<Curve>,
    uv_curves: &mut Vec<Curve>,
    orients: &mut Vec<OrientType>,
) -> Result<()> {
    // locals
    let ivl1 = uv_curve1.natural_interval();
    let ivl2 = uv_curve2.natural_interval();
    let t_val1 = if orient1 == OrientType::Opposite {
        ivl1.min()
    } else {
        ivl1.max()
    };
    let t_val2 = if orient2 == OrientType::Opposite {
        ivl2.min()
    } else {
        ivl2.max()
    };
    let domain = surface.natural_uv_domain_with_nurb(k)?;

    // let sUV1 = UVTrimCurve1 UV endPoint
    let pnt = uv_curve1.evaluate_point(k, t_val1)?;
    let uv1 = Point2::new(pnt.x, pnt.y);

    // let sUV4 = UVTrimCurve2 UV endPoint
    let pnt = uv_curve2.evaluate_point(k, t_val2)?;
    let uv4 = Point2::new(pnt.x, pnt.y);

    // let sUV2 = UVTrimCurve1->EndPoint moved to Surface V_Dir domain boundary
    // let sUV3 = UVTrimCurve2->EndPoint moved to Surface V_Dir domain boundary
    let uv2 = Point2::new(
        if orient1 == OrientType::Opposite {
            domain.u_min()
        } else {
            domain.u_max()
        },
        uv1.y,
    );
    let uv3 = Point2::new(uv2.x, uv4.y);

    for (a, b) in [(uv1, uv2), (uv2, uv3), (uv3, uv4)] {
        // when the gap is more than tol, make a curve to fill it
        if a.distance(b) > EFF_ZERO_SQRT {
            // create a isoParameter UV Line
            let uv_curve = Curve::from(BSplineCurve::create_line_segment(
                2,
                Point3::new(a.x, a.y, 0.0),
                Point3::new(b.x, b.y, 0.0),
            )?);

            // let p3DCurve = SurfaceProjection of new UV Line
            let lifted = surface.lift_curve(
                k,
                &domain,
                &uv_curve,
                &uv_curve.natural_interval(),
                // the double converts to LiftCurve's SmApproxTol3d parameter
                approx_tol3d(k, this_approx_tol_3d),
                false,
            )?;

            // add the curves to the output arrays
            uv_curves.push(uv_curve);
            curves_3d.push(lifted.curve);
            orients.push(OrientType::Same);
        }
    }

    Ok(())
}

/// Whether the UV point carries the "unset" marker `-SM_BIG_DOUBLE` (or below).
fn is_unset_uv(uv: Point2) -> bool {
    uv.x <= -BIG_DOUBLE || uv.y <= -BIG_DOUBLE
}

/// `sm_CheckSeamOut`: when `uv` is outside the surface's natural domain (by more than
/// `tol`) in a closed direction of `closure`, moves it in by one period and returns
/// `true`; an unset `uv` or no closure returns `false`.
#[must_use]
pub fn check_seam_out(surf: &Surface, uv: &mut Point2, tol: f64, closure: SurfParamType) -> bool {
    if closure == SurfParamType::Neither {
        return false;
    }
    if is_unset_uv(*uv) {
        return false;
    }

    // (kernel-free: a lazy analytic answers its NURB-less base's empty domain)
    let dom = surf.natural_uv_domain_if_built();

    if dom.contains_point(*uv, tol) {
        return false;
    }

    let mut ret = false;

    if closure == SurfParamType::U || closure == SurfParamType::Both {
        let dom_u = dom.u_interval();
        if uv.x < dom_u.min() - tol {
            uv.x += dom_u.length();
            ret = true;
        }
        if uv.x > dom_u.max() + tol {
            uv.x -= dom_u.length();
            ret = true;
        }
    }

    if closure == SurfParamType::V || closure == SurfParamType::Both {
        let dom_v = dom.v_interval();
        if uv.y < dom_v.min() - tol {
            uv.y += dom_v.length();
            ret = true;
        }
        if uv.y > dom_v.max() + tol {
            uv.y -= dom_v.length();
            ret = true;
        }
    }

    ret
}

/// `sm_CheckSeamOn`: when `uv` is on a domain boundary (within `tol`) that is a seam
/// (a closed direction of `closure`), moves it to the other side of the seam and
/// returns `true`; an unset `uv` or no closure returns `false`.
#[must_use]
pub fn check_seam_on(surf: &Surface, uv: &mut Point2, tol: f64, closure: SurfParamType) -> bool {
    if closure == SurfParamType::Neither {
        return false;
    }
    if is_unset_uv(*uv) {
        return false;
    }

    // (kernel-free: a lazy analytic answers its NURB-less base's empty domain)
    let dom = surf.natural_uv_domain_if_built();

    let mut ret = false;

    if closure == SurfParamType::U || closure == SurfParamType::Both {
        let dom_u = dom.u_interval();
        if (uv.x - dom_u.min()).abs() < tol {
            uv.x = dom_u.max();
            ret = true;
        } else if (uv.x - dom_u.max()).abs() < tol {
            uv.x = dom_u.min();
            ret = true;
        }
    }

    if closure == SurfParamType::V || closure == SurfParamType::Both {
        let dom_v = dom.v_interval();
        if (uv.y - dom_v.min()).abs() < tol {
            uv.y = dom_v.max();
            ret = true;
        } else if (uv.y - dom_v.max()).abs() < tol {
            uv.y = dom_v.min();
            ret = true;
        }
    }

    ret
}

/// `sm_IsOrderCorrect`: whether the intersection point at `idx1` points towards the one
/// at `idx2` (the 3D tangent at `idx1` has a positive dot product with the chord).
///
/// # Errors
///
/// [`SolidError::InvalidInput`] for an index past the slice.
pub fn is_order_correct(tsect_pnts: &[TsectPnt], idx1: usize, idx2: usize) -> Result<bool> {
    let tsp1 = tsect_pnts
        .get(idx1)
        .ok_or_else(|| SolidError::invalid_input(OP_ORDER, "index 1 out of range"))?;
    let tsp2 = tsect_pnts
        .get(idx2)
        .ok_or_else(|| SolidError::invalid_input(OP_ORDER, "index 2 out of range"))?;

    let diff = tsp2.crv_pos() - tsp1.crv_pos();
    let tan = tsp1.crv_deriv();

    Ok(diff.dot(tan) > 0.0)
}

/// `sm_SetSurfaceClosure`: the surface's closure over `domain`: `U`, `V`, `Both` or
/// `Neither`.
///
/// # Errors
///
/// Those of the closure tests.
pub fn set_surface_closure(k: &Kernel, surf: &Surface, domain: &Extent2d) -> Result<SurfParamType> {
    let mut ret = SurfParamType::Neither;

    if is_closed(k, surf, domain, SurfParamType::U)? {
        ret = SurfParamType::U;
    }
    if is_closed(k, surf, domain, SurfParamType::V)? {
        ret = if ret == SurfParamType::Neither {
            SurfParamType::V
        } else {
            SurfParamType::Both
        };
    }

    Ok(ret)
}

/// A defect ([`BlendFailure::Defect`]) with the status `SM_ERR` of the `SER` it replaces.
#[track_caller]
fn defect(op: &'static str, why: &'static str) -> SolidError {
    SolidError::blend(op, BlendFailure::Defect { why })
}

/// A defect ([`BlendFailure::Defect`]) of an object the kernel built and that is not
/// there, with the status `SM_ERR_NULL_POINTER` of the `NER` it replaces.
#[track_caller]
fn broken_link(op: &'static str, why: &'static str) -> SolidError {
    Failure::new(op, BlendFailure::Defect { why })
        .with_status(SM_ERR_NULL_POINTER)
        .into_error()
}

/// The face a fillet surface was transferred to has no surface in the `owner` body the
/// caller passed: the caller removed it after `MakeFaceBrep`, so a check of the caller's
/// input ([`BlendFailure::BoundSurfaceRemoved`] at the face, status
/// `SM_ERR_NULL_POINTER`), as for the insertion's stale surface binding.
#[track_caller]
fn bound_surface_removed(face: FaceId) -> SolidError {
    Failure::new(OP_FILLET_SURFACE, BlendFailure::BoundSurfaceRemoved)
        .at(EntityRef::Face(face))
        .into_error()
}

/// The caller passed no solver where a geometry without its own offset surface needs
/// the solver's: the geometry and its solvers are the caller's arguments (`FilletGeom::new`
/// takes no solver), so a check of the caller's set-up
/// ([`BlendFailure::FilletSetUpInvalid`] of [`FilletSetUp::RailOffsetSurface`], status
/// `SM_ERR_NULL_POINTER` of the `NULL` upstream dereferences).
#[track_caller]
fn no_solver_passed(op: &'static str) -> SolidError {
    Failure::new(
        op,
        BlendFailure::FilletSetUpInvalid(FilletSetUp::RailOffsetSurface),
    )
    .into_error()
}

/// Why a corner id resolves to no corner ([`CornerLookup::corner`]).
const CORNER_NOT_RECORDED: &str = "the corner id is neither the running corner nor a corner \
     the executive or the table holds, though every corner id a fillet vertex or edge keeps \
     was set when the kernel made that corner";
/// Why the pseudo B-rep has no infinite region.
const NO_INFINITE_REGION: &str = "the pseudo B-rep has no infinite region, though \
     FilletBrep::new makes one in every pseudo B-rep";
/// Why the infinite region has no shell.
const NO_SHELL_AFTER_MAKE: &str = "the infinite region has no shell, though one was just made \
     in it because it had none";
/// Why a rail has no curve classification.
const RAIL_NOT_CLASSIFIED: &str = "the rail has no curve classification, though every caller \
     sets the rail's classification before it classifies with it";
/// Why a fillet vertex has no classification object.
const VERTEX_NOT_CLASSIFIED: &str = "the fillet vertex has no classification object, though \
     the kernel takes the vertex's type from what it classified the vertex to";
/// Why an edge use has no edge.
const EU_NO_EDGE: &str = "an edge use has no edge, though the kernel links every edge use to \
     its edge";
/// Why the edge a vertex is classified to has no curve.
const CLASS_EDGE_NO_CURVE: &str = "the body's edge the fillet vertex is classified to has no \
     curve, though the classification found the vertex on that curve";
/// Why an intersection solution has no parameter.
const SOLUTION_NO_PARAMETER: &str = "the curve/surface intersection's first solution has no \
     curve parameter, though the intersection writes one into every solution";
/// Why a vertex use has no edge use.
const VU_NO_EU: &str = "a use of the fillet vertex belongs to no edge use, though the callers \
     ask only about vertices at the ends of live fillet edges, whose uses belong to edge uses";
/// Why an edge use has no vertex use.
const EU_NO_VU: &str = "an edge use has no vertex use, though the kernel makes every edge use \
     with its vertex use";
/// Why a vertex use has no vertex.
const VU_NO_VERTEX: &str = "a vertex use has no vertex, though the kernel makes every vertex \
     use at its vertex";
/// Why a fillet edge has no primary edge use.
const FE_NO_PRIMARY_EU: &str = "a fillet edge has no primary edge use, though the kernel makes \
     every fillet edge with its edge uses";
/// Why an edge use has no mate.
const EU_NO_MATE: &str = "an edge use of a fillet edge has no mate, though the kernel makes the \
     edge uses of a fillet edge in mated pairs";
/// Why a fillet edge has no curve when its B-rep edge is looked for.
const FE_NO_CURVE: &str = "the fillet edge has no curve, though the edge map is built only \
     after every fillet edge's curve is calculated";
/// Why an edge of the fillet B-rep has no curve.
const BREP_EDGE_NO_CURVE: &str = "an edge of the fillet B-rep has no curve, though the B-rep's \
     faces are made from fillet surfaces whose boundary edges all carry curves";
/// Why a geometry has no rail.
const GEOM_NO_RAIL: &str = "the fillet geometry has no rail at that index, though the solver \
     makes every geometry with its two rails";
/// Why the face of a mate vertex has no surface.
const MATE_FACE_NO_SURFACE: &str = "the face the mate vertex is classified to has no surface, \
     though the classification found the vertex on that surface";
/// Why a B-spline class surface's NURB form is of another kind.
const MATE_KIND_CHECKED: &str = "the surface's form with its NURB is of none of the kinds whose \
     extension is evaluated, though the surface just passed the test of those kinds";
/// Why the surface cache a point drop needs is not there.
const NO_SURFACE_CACHE: &str = "the surface cache the point drops solve on could not be built \
     (the cause says why), though the surface is a fillet or face surface the kernel evaluates \
     elsewhere";
/// Why a vector dropped into a surface's UV space is not there.
const NO_DROPPED_VECTOR: &str = "the drop of one vector into the surface's UV space succeeded \
     but returned none, though the drop returns one vector for each vector given";
/// Why a solver lacks an edge use.
const SOLVER_NO_EU: &str = "the solver lacks one of its two edge uses, though every solver is \
     made on the two edge uses of the edge it blends";
/// Why a solver's edge use has no face.
const SOLVER_EU_NO_FACE: &str = "an edge use of the solver has no face, though a solver is made \
     only on the edge uses of the two faces that meet at its edge";
/// Why the face of a solver's edge use has no surface.
const SOLVER_FACE_NO_SURFACE: &str = "the face of the solver's edge use has no surface, though \
     the solver made its offset surface from that face's surface";
/// Why the stepped-off point has no foot on the face's surface.
const STEPOFF_NO_FOOT: &str = "the closest-point solve of the stepped-off point on the face's \
     surface found nothing, though a closest point over the face's bounded UV domain always \
     exists";
/// Why the face to classify a point on has no surface.
const CLASSIFY_FACE_NO_SURFACE: &str = "the face a fillet vertex is classified against has no \
     surface, though the callers pass a face of the body the vertex was classified to and its \
     piece split off it, both made with the original face's surface";
/// Why a solver has no edge use at a rail's index.
const RAIL_INDEX_NO_EU: &str = "the solver has no edge use at the rail index \
     FindIndexOfRailOnFace returned, though that index names one of the solver's two edge \
     uses";
/// Why a rail index is past the two rails.
const RAIL_INDEX_PAST: &str = "the rail index is past the solver's two rails, though \
     FindIndexOfRailOnFace returns 0 or 1";
/// Why a geometry has no fillet surface.
const GEOM_NO_SURFACE: &str = "the fillet geometry has no fillet surface, though the solver \
     gives every geometry its surface before the joins between geometries are examined";
/// Why both fillet surfaces of a join need adjusting.
const BOTH_NEED_ADJUSTING: &str = "the ends of both fillet surfaces at the join are farther \
     than the distance tolerance from the corner's section vertices, though the kernel built \
     the surfaces and the vertices from the same solve, so one surface at least ends on them";
/// Why a solver has no offset surface.
const SOLVER_NO_OFFSET_SURFACE: &str = "the solver has no offset surface for the rail, though \
     the solver makes both offset surfaces before it traces its geometries";
/// Why a rebuilt rail has no curve.
const REBUILT_RAIL_NO_CURVE: &str = "the rebuilt rail has no curve, though its iso curve was set \
     just before";

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nurbs::math::NOW;
    use crate::nurbs::srf_basic::Surface as NurbSurface;
    use crate::topology::{Edgeuse, Vertexuse};

    fn bilinear_patch() -> Surface {
        let net = vec![
            vec![
                CPoint::new(0.0, 0.0, 0.0, NOW),
                CPoint::new(0.0, 2.0, 0.0, NOW),
            ],
            vec![
                CPoint::new(3.0, 0.0, 0.0, NOW),
                CPoint::new(3.0, 2.0, 0.5, NOW),
            ],
        ];
        let nurb = NurbSurface::new(
            net,
            1,
            1,
            vec![0.0, 0.0, 1.0, 1.0],
            vec![0.0, 0.0, 1.0, 1.0],
        )
        .unwrap();
        Surface::from(BSplineSurface::from_nurb(nurb, false))
    }

    fn trim_test_curve(end: f64) -> BSplineCurve {
        let mut curve = BSplineCurve::create_line_segment(
            3,
            Point3::new(0.0, 0.0, 0.0),
            Point3::new(1.0, 0.0, 0.0),
        )
        .unwrap();
        curve
            .edit_parameterization(&Extent1d::from_min_max(0.0, end))
            .unwrap();
        curve
    }

    fn trim_test_geom() -> (FilletBrep, FilletGeomId, [EdgeId; 4]) {
        let k = Kernel::default();
        let mut fb = FilletBrep::new();
        let start = fb
            .brep_mut()
            .add_vertex(Point3::new(0.0, 0.0, 0.0))
            .unwrap();
        let end = fb
            .brep_mut()
            .add_vertex(Point3::new(1.0, 0.0, 0.0))
            .unwrap();
        let rails = std::array::from_fn(|_| {
            let edge = fb.new_fillet_edge(start, end, None).unwrap();
            let record = fb.brep_mut().edge_mut(edge).unwrap();
            record.curve = Some(Curve::from(trim_test_curve(1.0)));
            record.interval = Extent1d::from_min_max(0.0, 1.0);
            edge
        });
        let mut geom = FilletGeom::new(&k, None, FilletGeomType::Blends).unwrap();
        geom.rails = [Some(rails[0]), Some(rails[1])];
        geom.other_rails1.push(rails[2]);
        geom.other_rails2.push(rails[3]);
        let g = fb.add_geom(geom);
        (fb, g, rails)
    }

    /// A side's rail on its face is its main rail, or the first of its other links where the
    /// main rail is off the face; a side that is neither 0 nor 1 has none, as
    /// [`FilletGeom::rail`] has none: side 1's other links are not its rails.
    #[test]
    fn rail_on_face_is_of_side_0_or_1_and_no_other() {
        let (mut fb, g, rails) = trim_test_geom();
        assert_eq!(fb.rail_on_face(g, 0).unwrap(), Some(rails[0]));
        assert_eq!(fb.rail_on_face(g, 1).unwrap(), Some(rails[1]));
        for main in [rails[0], rails[1]] {
            fb.fillet_edge_mut(main).unwrap().off_face = true;
        }
        assert_eq!(fb.rail_on_face(g, 0).unwrap(), Some(rails[2]));
        assert_eq!(fb.rail_on_face(g, 1).unwrap(), Some(rails[3]));
        for side in [2, 3, usize::MAX] {
            assert_eq!(fb.geom(g).unwrap().rail(side), None);
            assert_eq!(fb.rail_on_face(g, side).unwrap(), None, "side {side}");
        }
    }

    #[test]
    fn trim_geom_propagates_each_rail_curve_error_and_stops() {
        let k = Kernel::default();
        for failed in 0..4 {
            let (mut fb, g, rails) = trim_test_geom();
            fb.brep_mut().edge_mut(rails[failed]).unwrap().curve =
                Some(Curve::from(trim_test_curve(0.5)));
            let mut interval = Extent1d::from_min_max(0.25, 0.75);
            let mut failing_curve = trim_test_curve(0.5);
            let expected = failing_curve
                .trim(&k, &mut interval, TrimMode::Notify)
                .unwrap_err();
            assert_eq!(fb.trim_geom(&k, g, &mut interval).unwrap_err(), expected);
            for (i, rail) in rails.iter().enumerate() {
                let expected_interval = if i < failed {
                    interval
                } else {
                    Extent1d::from_min_max(0.0, 1.0)
                };
                assert_eq!(fb.brep().edge(*rail).unwrap().interval, expected_interval);
            }
        }
    }

    #[test]
    fn trim_geom_does_not_install_failed_rail_intersection() {
        let k = Kernel::default();
        let (mut fb, g, rails) = trim_test_geom();
        let old = Extent1d::from_min_max(2.0, 3.0);
        fb.brep_mut().edge_mut(rails[0]).unwrap().interval = old;
        let mut interval = Extent1d::from_min_max(0.25, 0.75);
        let expected = old.intersect(&interval).unwrap_err();
        assert_eq!(fb.trim_geom(&k, g, &mut interval).unwrap_err(), expected);
        assert_eq!(fb.brep().edge(rails[0]).unwrap().interval, old);
        // Successful curve edits before the failure remain, but later rails are untouched.
        assert_eq!(
            fb.brep()
                .edge(rails[0])
                .unwrap()
                .curve
                .as_ref()
                .unwrap()
                .natural_interval(),
            interval
        );
        assert_eq!(
            fb.brep().edge(rails[1]).unwrap().interval,
            Extent1d::from_min_max(0.0, 1.0)
        );
    }

    #[test]
    fn trim_geom_propagates_center_line_error_before_surface_edit() {
        let k = Kernel::default();
        let (mut fb, g, _) = trim_test_geom();
        let geom = fb.geom_mut(g).unwrap();
        geom.center_line_curve = Some(Curve::from(trim_test_curve(0.5)));
        geom.set_fillet_surface(Some(bilinear_patch()));
        let mut interval = Extent1d::from_min_max(0.25, 0.75);
        let expected = trim_test_curve(0.5)
            .trim(&k, &mut interval, TrimMode::Notify)
            .unwrap_err();
        assert_eq!(fb.trim_geom(&k, g, &mut interval).unwrap_err(), expected);
        assert_eq!(
            fb.geom(g)
                .unwrap()
                .fillet_surface(None)
                .unwrap()
                .unwrap()
                .natural_uv_domain_if_built()
                .u_interval(),
            Extent1d::from_min_max(0.0, 1.0)
        );
    }

    #[test]
    fn trim_geom_rejects_disjoint_surface_domain() {
        let k = Kernel::default();
        let (mut fb, g, rails) = trim_test_geom();
        for rail in rails {
            fb.brep_mut().edge_mut(rail).unwrap().curve = None;
        }
        fb.geom_mut(g)
            .unwrap()
            .set_fillet_surface(Some(bilinear_patch()));
        let mut interval = Extent1d::from_min_max(2.0, 3.0);
        let expected = Extent1d::from_min_max(0.0, 1.0)
            .intersect(&interval)
            .unwrap_err();
        assert_eq!(fb.trim_geom(&k, g, &mut interval).unwrap_err(), expected);
        assert_eq!(
            fb.geom(g)
                .unwrap()
                .fillet_surface(None)
                .unwrap()
                .unwrap()
                .natural_uv_domain_if_built()
                .u_interval(),
            Extent1d::from_min_max(0.0, 1.0)
        );
    }

    #[test]
    fn trim_geom_propagates_surface_trim_failure() {
        let k = Kernel::default();
        let (mut fb, g, rails) = trim_test_geom();
        for rail in rails {
            fb.brep_mut().edge_mut(rail).unwrap().curve = None;
        }
        let mut surface = bilinear_patch();
        fb.geom_mut(g)
            .unwrap()
            .set_fillet_surface(Some(bilinear_patch()));
        let mut interval = Extent1d::from_min_max(0.5, 0.5);
        let mut domain = surface.natural_uv_domain_if_built();
        domain.set_u_interval(&interval);
        let expected = surface.trim_with_domain(&k, &mut domain).unwrap_err();
        assert_eq!(fb.trim_geom(&k, g, &mut interval).unwrap_err(), expected);
    }

    #[test]
    fn crossed_surface_rejects_disjoint_rails() {
        let k = Kernel::default();
        let (mut fb, g, rails) = trim_test_geom();
        fb.geom_mut(g)
            .unwrap()
            .set_fillet_surface(Some(bilinear_patch()));
        let left = Extent1d::from_min_max(0., 0.4);
        let right = Extent1d::from_min_max(0.6, 1.);
        for (rail, span) in rails.into_iter().zip([left, right]) {
            let mut curve = trim_test_curve(1.);
            curve.edit_parameterization(&span).unwrap();
            let edge = fb.brep_mut().edge_mut(rail).unwrap();
            edge.interval = span;
            edge.curve = Some(Curve::from(curve));
        }
        assert_eq!(
            fb.trim_crossed_surface(&k, g).unwrap_err(),
            left.intersect(&right).unwrap_err()
        );
    }

    /// Two individually trimmed rails on the bilinear patch. Only the longer
    /// rail has an interior knot within snapping distance of the shorter end.
    #[test]
    fn crossed_surface_preserves_both_rail_ends_when_only_one_can_snap() {
        let k = Kernel::default();
        let short = 0.5 + 1e-11;
        let long = 0.5 + 1e-5;
        for reverse in [false, true] {
            let mut fb = FilletBrep::new();
            let mut geom = FilletGeom::new(&k, None, FilletGeomType::Blends).unwrap();
            geom.set_fillet_surface(Some(bilinear_patch()));
            let mut ends = Vec::new();
            for (i, (v, end)) in [(0., long), (1., short)].into_iter().enumerate() {
                let point = |u| Point3::new(3. * u, 2. * v, 0.5 * u * v);
                let start = fb.brep_mut().add_vertex(point(0.)).unwrap();
                let finish = fb.brep_mut().add_vertex(point(end)).unwrap();
                let rail = fb.new_fillet_edge(start, finish, None).unwrap();
                let mut knots = vec![0., 0.];
                if i == 0 {
                    knots.push(0.5);
                }
                knots.extend([end, end]);
                let points = knots[1..knots.len() - 1]
                    .iter()
                    .map(|&u| {
                        let p = point(u);
                        CPoint::new(p.x, p.y, p.z, NOW)
                    })
                    .collect();
                let n = crate::nurbs::crv_basic::Curve::new(points, 1, knots).unwrap();
                let curve = Curve::from(BSplineCurve::from_nurb(n, 3, false));
                let edge = fb.brep_mut().edge_mut(rail).unwrap();
                edge.interval = curve.natural_interval();
                edge.curve = Some(curve);
                geom.rails[i] = Some(rail);
                ends.push((rail, end, point(end)));
            }
            if reverse {
                geom.rails.reverse();
            }
            let g = fb.add_geom(geom);
            fb.trim_crossed_surface(&k, g).unwrap();
            for (rail, end, vertex) in ends {
                let edge = fb.brep().edge(rail).unwrap();
                let curve = edge.curve.as_ref().unwrap();
                assert_eq!(curve.natural_interval().max(), end, "reverse {reverse}");
                assert_eq!(edge.interval.max(), end);
                assert!(curve.evaluate_point(&k, end).unwrap().distance(vertex) < 1e-12);
            }
            let surface = fb.geom(g).unwrap().fillet_surface(None).unwrap().unwrap();
            assert_eq!(
                surface.natural_uv_domain_if_built().u_interval().max(),
                long
            );
        }
    }

    #[test]
    fn trim_geom_keeps_successful_snapping_and_trims_all_geometry() {
        let k = Kernel::default();
        let (mut fb, g, rails) = trim_test_geom();
        fb.geom_mut(g).unwrap().center_line_curve = Some(Curve::from(trim_test_curve(1.0)));
        fb.geom_mut(g)
            .unwrap()
            .set_fillet_surface(Some(bilinear_patch()));
        let mut interval = Extent1d::from_min_max(-1e-14, 0.75);
        fb.trim_geom(&k, g, &mut interval).unwrap();
        assert_eq!(interval, Extent1d::from_min_max(0.0, 0.75));
        for rail in rails {
            let edge = fb.brep().edge(rail).unwrap();
            assert_eq!(edge.interval, interval);
            assert_eq!(edge.curve.as_ref().unwrap().natural_interval(), interval);
        }
        let geom = fb.geom(g).unwrap();
        assert_eq!(
            geom.center_line_curve.as_ref().unwrap().natural_interval(),
            interval
        );
        assert_eq!(
            geom.fillet_surface(None)
                .unwrap()
                .unwrap()
                .natural_uv_domain_if_built()
                .u_interval(),
            interval
        );
    }

    /// gen1440 (`blend.fillet_geom_p1`): `SmBSplineCurve::Trim` maps
    /// `SmTol::GetZoneTol3d(this)`, the rail edge's tolerance (zero on a fillet B-rep's
    /// rails), to find degenerate end spans. A tiny rail whose short last span is far
    /// below the system zone tolerance keeps its interior knot, as in C++; with the
    /// system tolerance the span was removed (3 control points instead of 4).
    #[test]
    fn trim_geom_maps_the_rail_edges_tolerance() {
        let k = Kernel::default();
        let (mut fb, g, rails) = trim_test_geom();
        let tiny = || {
            let nurb = crate::nurbs::crv_basic::Curve::new(
                vec![
                    CPoint::new(0.0, 0.0, 0.0, NOW),
                    CPoint::new(1e-9, 1e-9, 0.0, NOW),
                    CPoint::new(2e-9, 0.0, 0.0, NOW),
                    CPoint::new(3e-9, 1e-9, 0.0, NOW),
                ],
                2,
                vec![0.0, 0.0, 0.0, 0.5, 1.0, 1.0, 1.0],
            )
            .unwrap();
            Curve::from(BSplineCurve::from_nurb(nurb, 3, false))
        };
        for rail in rails {
            assert_eq!(edge_unit::tolerance(fb.brep(), rail).unwrap(), 0.0);
            fb.brep_mut().edge_mut(rail).unwrap().curve = Some(tiny());
        }
        let mut interval = Extent1d::from_min_max(0.1, 0.55);
        fb.trim_geom(&k, g, &mut interval).unwrap();
        assert_eq!(interval, Extent1d::from_min_max(0.1, 0.55));
        for rail in rails {
            let curve = fb.brep().edge(rail).unwrap().curve.as_ref().unwrap();
            assert_eq!(curve.natural_interval(), interval);
            let crate::curve::curve::CurveKind::BSpline(b) = curve.kind() else {
                panic!("a B-spline rail");
            };
            assert_eq!(
                b.knots(None).unwrap(),
                (vec![0.1, 0.5, 0.55], vec![3, 1, 3])
            );
        }
    }

    #[test]
    fn noise_cleanup_rounds_near_decimals() {
        assert_eq!(clean_up_noise(1.0 + 1e-13), 1.0);
        assert_eq!(clean_up_noise(2.0 - 1e-13), 2.0);
        // the digits are re-assembled as 1 + 0.1 + 0.01 * 3 (as upstream)
        assert!((clean_up_noise(1.13 + 1e-13) - 1.13).abs() < 1e-15);
        assert_eq!(clean_up_noise(0.5 + 1e-14), 0.5);
        assert_eq!(clean_up_noise(0.123456789), 0.123456789);
        assert_eq!(clean_up_noise(-0.5), -0.5);
        let uv = cleanup_noise(Point2::new(1.0 + 1e-13, 2.5));
        assert_eq!(uv, Point2::new(1.0, 2.5));
    }

    #[test]
    fn seam_checks_move_points_by_a_period() {
        let s = bilinear_patch();
        let mut uv = Point2::new(1.2, 0.5);
        assert!(check_seam_out(&s, &mut uv, 1e-9, SurfParamType::U));
        assert_eq!(uv, Point2::new(1.2 - 1.0, 0.5));
        let mut uv = Point2::new(0.5, 0.5);
        assert!(!check_seam_out(&s, &mut uv, 1e-9, SurfParamType::Both));
        assert!(!check_seam_out(&s, &mut uv, 1e-9, SurfParamType::Neither));
        let mut unset = Point2::new(-BIG_DOUBLE, 0.5);
        assert!(!check_seam_out(&s, &mut unset, 1e-9, SurfParamType::U));

        let mut uv = Point2::new(0.0, 0.3);
        assert!(check_seam_on(&s, &mut uv, 1e-9, SurfParamType::U));
        assert_eq!(uv, Point2::new(1.0, 0.3));
        let mut uv = Point2::new(0.3, 1.0);
        assert!(check_seam_on(&s, &mut uv, 1e-9, SurfParamType::V));
        assert_eq!(uv, Point2::new(0.3, 0.0));
        assert!(!check_seam_on(&s, &mut uv, 1e-9, SurfParamType::Neither));
    }

    /// A flat bilinear patch over [0,3] x [0,2] at height `z`.
    fn flat_patch(z: f64) -> Surface {
        let net = vec![
            vec![CPoint::new(0.0, 0.0, z, NOW), CPoint::new(0.0, 2.0, z, NOW)],
            vec![CPoint::new(3.0, 0.0, z, NOW), CPoint::new(3.0, 2.0, z, NOW)],
        ];
        let nurb = NurbSurface::new(
            net,
            1,
            1,
            vec![0.0, 0.0, 1.0, 1.0],
            vec![0.0, 0.0, 1.0, 1.0],
        )
        .unwrap();
        Surface::from(BSplineSurface::from_nurb(nurb, false))
    }

    /// #19827 (TE-B-F1): a point that no tolerance drops onto the surface is an answer,
    /// `None`, not an error (upstream's `SM_ERR` "Unable to drop point"); a point on the
    /// surface drops.
    #[test]
    fn a_point_off_the_surface_drops_to_none() {
        let k = &Kernel::default();
        let s = bilinear_patch();
        let miss = surface_drop_point(
            k,
            &s,
            Some(SurfaceHandle(&s)),
            Point3::new(1.0, 1.0, 5.0),
            1e-3,
        )
        .unwrap();
        assert!(miss.is_none());
        let hit = surface_drop_point(
            k,
            &s,
            Some(SurfaceHandle(&s)),
            Point3::new(0.0, 0.0, 0.0),
            1e-3,
        )
        .unwrap()
        .unwrap();
        assert!(!hit.is_empty());
    }

    #[test]
    fn surface_drop_point_accepts_face_owned_surface() {
        use solidcore_kernel::geom::assert_array::labels::FACE_TYPE;
        use solidcore_kernel::geom::attribute::ObjectKey;
        use solidcore_kernel::geom::object::ObjectRef;

        let mut s = bilinear_patch();
        s.set_owner(Some(ObjectRef {
            type_code: FACE_TYPE,
            key: ObjectKey(1),
        }));
        s.set_owner_zone_tol_3d(Some(1e-5));

        let mut plane = Surface::from(solidcore_kernel::surface::plane::Plane::new(
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
            Vec2::new(1.0, 1.0),
            &Extent2d::from_bounds(-10.0, -10.0, 10.0, 10.0),
        ));
        plane.set_owner(Some(ObjectRef {
            type_code: FACE_TYPE,
            key: ObjectKey(2),
        }));
        plane.set_owner_zone_tol_3d(Some(1e-5));

        for doing_boolean in [false, true] {
            let mut k = Kernel::default();
            k.context.set_doing_boolean(doing_boolean);
            for surf in [&s, &plane] {
                let hit = surface_drop_point(
                    &k,
                    surf,
                    Some(SurfaceHandle(surf)),
                    Point3::new(0.0, 0.0, 0.0),
                    1e-3,
                )
                .expect("untrimmed surface_drop_point must not require SmFace")
                .expect("point lies on surface");
                assert!(!hit.is_empty());
            }
        }
    }

    /// #19827 (TE-B-F1): a start point that drops onto one surface but not the other gives
    /// no curve (`None`), before the direction is unitised, as upstream returns the drop's
    /// status before `Unitize`.
    #[test]
    fn two_points_off_a_surface_give_no_curve_and_keep_the_direction() {
        let k = &Kernel::default();
        let s1 = flat_patch(0.0);
        let s2 = flat_patch(10.0);
        // off both surfaces: the first drop misses
        let mut dir = Vec3::new(0.0, 2.0, 0.0);
        let r = two_pnts_intersection(
            k,
            Point3::new(1.0, 1.0, 5.0),
            None,
            &mut dir,
            None,
            &s1,
            &s2,
            1e-6,
        )
        .unwrap();
        assert!(r.is_none());
        assert_eq!(dir, Vec3::new(0.0, 2.0, 0.0));
        // on the first surface only: the second drop misses
        let r = two_pnts_intersection(
            k,
            Point3::new(1.0, 1.0, 0.0),
            None,
            &mut dir,
            None,
            &s1,
            &s2,
            1e-6,
        )
        .unwrap();
        assert!(r.is_none());
        assert_eq!(dir, Vec3::new(0.0, 2.0, 0.0));
        // a start on both and an end off both: the end drop onto the first surface misses
        let r = two_pnts_intersection(
            k,
            Point3::new(1.0, 1.0, 0.0),
            Some(Point3::new(2.0, 1.0, 3.0)),
            &mut dir,
            None,
            &s1,
            &s1,
            1e-6,
        )
        .unwrap();
        assert!(r.is_none());
        assert_eq!(dir, Vec3::new(0.0, 2.0, 0.0));
        // the plane x = 1 over y in [0,2], z in [-1,1]: the start (1,1,0) is on both
        // surfaces, the end (2,1,0) on the first only, so the end drop onto the second misses
        let net = vec![
            vec![
                CPoint::new(1.0, 0.0, -1.0, NOW),
                CPoint::new(1.0, 0.0, 1.0, NOW),
            ],
            vec![
                CPoint::new(1.0, 2.0, -1.0, NOW),
                CPoint::new(1.0, 2.0, 1.0, NOW),
            ],
        ];
        let wall = Surface::from(BSplineSurface::from_nurb(
            NurbSurface::new(
                net,
                1,
                1,
                vec![0.0, 0.0, 1.0, 1.0],
                vec![0.0, 0.0, 1.0, 1.0],
            )
            .unwrap(),
            false,
        ));
        let r = two_pnts_intersection(
            k,
            Point3::new(1.0, 1.0, 0.0),
            Some(Point3::new(2.0, 1.0, 0.0)),
            &mut dir,
            None,
            &s1,
            &wall,
            1e-6,
        )
        .unwrap();
        assert!(r.is_none());
        assert_eq!(dir, Vec3::new(0.0, 2.0, 0.0));
    }

    #[test]
    fn surface_closure_of_an_open_patch_is_neither() {
        let k = &Kernel::default();
        let s = bilinear_patch();
        let closure = set_surface_closure(k, &s, &s.natural_uv_domain_if_built()).unwrap();
        assert_eq!(closure, SurfParamType::Neither);
    }

    #[test]
    fn order_check_uses_chord_and_tangent() {
        let mut a = TsectPnt::new();
        *a.crv_pos_mut() = Point3::new(0.0, 0.0, 0.0);
        *a.crv_deriv_mut() = Vec3::new(1.0, 0.0, 0.0);
        let mut b = TsectPnt::new();
        *b.crv_pos_mut() = Point3::new(2.0, 0.0, 0.0);
        *b.crv_deriv_mut() = Vec3::new(1.0, 0.0, 0.0);
        let pts = vec![a, b];
        assert!(is_order_correct(&pts, 0, 1).unwrap());
        assert!(!is_order_correct(&pts, 1, 0).unwrap());
        assert!(is_order_correct(&pts, 0, 2).is_err());
    }

    #[test]
    fn interpolation_picks_line_conic_and_hermite() {
        // colinear: a line
        let mut sv = Vec3::new(1.0, 0.0, 0.0);
        let mut ev = Vec3::new(1.0, 0.0, 0.0);
        let c = interpolate_endpts_and_tangents(
            Point3::new(0.0, 0.0, 0.0),
            Point3::new(2.0, 0.0, 0.0),
            &mut sv,
            &mut ev,
            3,
        )
        .unwrap();
        assert_eq!(c.degree().unwrap(), 1);

        // tangents meeting between the points at 90 degrees: a circular arc
        let mut sv = Vec3::new(1.0, 0.0, 0.0);
        let mut ev = Vec3::new(0.0, 1.0, 0.0);
        let c = interpolate_endpts_and_tangents(
            Point3::new(0.0, 0.0, 0.0),
            Point3::new(1.0, 1.0, 0.0),
            &mut sv,
            &mut ev,
            3,
        )
        .unwrap();
        assert_eq!(c.degree().unwrap(), 2);
        let mid = c.evaluate_point(0.5).unwrap();
        let r = (mid - Point3::new(0.0, 1.0, 0.0)).length();
        assert!((r - 1.0).abs() < 1e-12);

        // tangent lines meeting behind the start point: a cubic Hermite
        let mut sv = Vec3::new(0.0, 1.0, 0.0);
        let mut ev = Vec3::new(1.0, 1.0, 0.0);
        let c = interpolate_endpts_and_tangents(
            Point3::new(0.0, 0.0, 0.0),
            Point3::new(2.0, 0.0, 0.0),
            &mut sv,
            &mut ev,
            2,
        )
        .unwrap();
        assert_eq!(c.degree().unwrap(), 3);
        assert_eq!(c.dim(), 2);
    }

    /// The corner curve at the tip of a rib 1 mm rounds run up to (#29150), in the
    /// parameter space of the wall the rib stands on: from `s` on the upright round's
    /// contact line to `e` on the level one's, round their crossing `x`. The tangents
    /// are the first derivatives of the rails' interpolant there, as the caller has
    /// them: 11.7 and 4 long.
    fn rib_tip_corner_curve_data() -> (Point3, Vec3, Point3, Vec3, Point3) {
        let s = Point3::new(11.0, 16.323_825_022_320_094, 0.0);
        let e = Point3::new(13.0, 22.176_174_977_679_9, 0.0);
        let x = Point3::new(11.0, 22.176_174_977_679_9, 0.0);
        let ts = Vec3::new(0.0, 11.704_699_910_719_611, 0.0);
        let te = Vec3::new(-4.0, 0.0, 0.0);
        (s, ts, e, te, x)
    }

    /// The curve is the same whichever rail it starts from: the mirror image of a
    /// corner has the mirror image of its curve (#29150, where one side of a rib got a
    /// curve that shot 14.7 mm past the crossing and the other side one that did not).
    #[test]
    fn cubic_rail_rail_curve_is_the_same_from_either_end() {
        let (s, ts, e, te, x) = rib_tip_corner_curve_data();
        let forward = cubic_rail_rail_curve(s, ts, e, te, x, 0.3).unwrap();
        let backward = cubic_rail_rail_curve(e, te, s, ts, x, 0.3).unwrap();
        for i in 0..=16 {
            let t = f64::from(i) / 16.0;
            let a = forward.evaluate_point(t).unwrap();
            let b = backward.evaluate_point(1.0 - t).unwrap();
            assert!(a.distance(b) < 1e-12, "at {t}: {a:?} and {b:?}");
        }
    }

    /// The curve is a cubic whose handles lie on the rails, `bulge_factor` of the way
    /// from each end to the crossing, however long the tangents passed in are: it
    /// stays in the triangle of its ends and the crossing, and leaves along the rails.
    #[test]
    fn cubic_rail_rail_curve_stays_between_its_ends_and_the_crossing() {
        let (s, ts, e, te, x) = rib_tip_corner_curve_data();
        let c = cubic_rail_rail_curve(s, ts, e, te, x, 0.3).unwrap();
        assert_eq!(c.degree().unwrap(), 3);
        assert_eq!(c.dim(), 2);
        let handles: Vec<Point3> = c
            .control_points()
            .unwrap()
            .iter()
            .map(|p| Point3::new(p.x, p.y, 0.0))
            .collect();
        let expected = [s, s + (x - s) * 0.3, x, e + (x - e) * 0.3, e];
        assert_eq!(handles.len(), expected.len());
        for (h, want) in handles.iter().zip(expected) {
            assert!(h.distance(want) < 1e-12, "{h:?} for {want:?}");
        }
        // inside the triangle s, x, e: right of the upright rail, below the level one,
        // and on the crossing's side of the chord
        let chord = e - s;
        for i in 0..=64 {
            let p = c.evaluate_point(f64::from(i) / 64.0).unwrap();
            assert!(
                p.x >= s.x - 1e-12 && p.y <= e.y + 1e-12,
                "{p:?} is past a rail"
            );
            let side = chord.x * (p.y - s.y) - chord.y * (p.x - s.x);
            assert!(side >= -1e-12, "{p:?} is on the far side of the chord");
        }
        // the same curve for unit tangents
        let unit = cubic_rail_rail_curve(
            s,
            Vec3::new(0.0, 1.0, 0.0),
            e,
            Vec3::new(-1.0, 0.0, 0.0),
            x,
            0.3,
        )
        .unwrap();
        for i in 0..=16 {
            let t = f64::from(i) / 16.0;
            let a = c.evaluate_point(t).unwrap();
            let b = unit.evaluate_point(t).unwrap();
            assert!(a.distance(b) < 1e-12, "at {t}: {a:?} and {b:?}");
        }
    }

    #[test]
    fn capping_fills_the_gap_with_iso_lines() {
        let k = Kernel::default();
        let s = bilinear_patch();
        let c1 = Curve::from(
            BSplineCurve::create_line_segment(
                2,
                Point3::new(0.2, 0.2, 0.0),
                Point3::new(0.6, 0.3, 0.0),
            )
            .unwrap(),
        );
        let c2 = Curve::from(
            BSplineCurve::create_line_segment(
                2,
                Point3::new(0.7, 0.9, 0.0),
                Point3::new(0.8, 0.8, 0.0),
            )
            .unwrap(),
        );
        let mut c3 = Vec::new();
        let mut uv = Vec::new();
        let mut or = Vec::new();
        // the cap lines are iso-parametric and lifted through sm_ExtractIsoCurve
        join_verts_by_capping(
            &k,
            1e-6,
            &s,
            &c1,
            OrientType::Same,
            &c2,
            OrientType::Same,
            &mut c3,
            &mut uv,
            &mut or,
        )
        .unwrap();
        assert_eq!(uv.len(), 3);
        assert_eq!(c3.len(), 3);
        assert_eq!(or, vec![OrientType::Same; 3]);
    }

    #[test]
    fn pseudo_brep_records_and_destructors() {
        let k = Kernel::default();
        let mut fb = FilletBrep::new();
        assert!(fb.editing_enabled());
        let v0 = fb
            .brep_mut()
            .add_vertex(Point3::new(0.0, 0.0, 0.0))
            .unwrap();
        let v1 = fb
            .brep_mut()
            .add_vertex(Point3::new(1.0, 0.0, 0.0))
            .unwrap();
        fb.insert_fillet_vertex(v0, FilletVertex::new(&k, None));
        fb.insert_fillet_vertex(v1, FilletVertex::new(&k, Some(FilletCornerId(3))));
        let e = fb.new_fillet_edge(v0, v1, None).unwrap();
        assert_eq!(fb.edge_list(), &[e]);
        fb.fillet_edge_mut(e)
            .unwrap()
            .set_fillet_edge_type(FilletEdgeType::Rail);
        assert_eq!(fb.fillet_edge(e).unwrap().name(), Some("SM_FE_RAIL"));

        // two edge uses with their vertex uses, as MakeFilletEdge builds them
        let eu1 = fb
            .brep_mut()
            .add_edgeuse_record(Edgeuse::default())
            .unwrap();
        let eu2 = fb
            .brep_mut()
            .add_edgeuse_record(Edgeuse::default())
            .unwrap();
        let vu1 = fb
            .brep_mut()
            .add_vertexuse_record(Vertexuse::default())
            .unwrap();
        let vu2 = fb
            .brep_mut()
            .add_vertexuse_record(Vertexuse::default())
            .unwrap();
        for (eu, vu, v, o) in [
            (eu1, vu1, v0, OrientType::Same),
            (eu2, vu2, v1, OrientType::Opposite),
        ] {
            let b = fb.brep_mut();
            b.edgeuse_mut(eu).unwrap().edge = Some(e);
            b.edgeuse_mut(eu).unwrap().orientation = o;
            b.edgeuse_mut(eu).unwrap().vertexuse = Some(vu);
            b.vertexuse_mut(vu).unwrap().vertex = Some(v);
            b.vertexuse_mut(vu).unwrap().owner = VertexuseOwner::Edgeuse(Some(eu));
            b.vertex_mut(v).unwrap().vertexuses.push(vu);
            b.edge_mut(e).unwrap().edgeuses.push(eu);
            fb.insert_fillet_edgeuse(eu, FilletEdgeuse::default());
            fb.insert_fillet_vertexuse(vu, FilletVertexuse::new());
        }
        let g = fb.add_geom(FilletGeom::new(&k, None, FilletGeomType::Blends).unwrap());
        fb.geom_mut(g).unwrap().set_rail(0, Some(e));
        fb.set_edgeuse_fillet_geom(eu1, Some(g)).unwrap();
        assert_eq!(fb.geom(g).unwrap().ref_eus, vec![eu1]);
        assert_eq!(fb.vertex_fillet_geoms(v0).unwrap(), vec![g]);
        assert_eq!(
            fb.vertex_fillet_geoms(v1).unwrap(),
            Vec::<FilletGeomId>::new()
        );
        assert_eq!(
            fb.vu_at_rail_end(v0, Some(g), None, None).unwrap(),
            Some(vu1)
        );
        assert_eq!(fb.vu_at_rail_end(v0, None, Some(vu1), None).unwrap(), None);
        assert_eq!(fb.rail_vertexuse(g, 0, 0).unwrap(), Some(vu1));
        assert_eq!(fb.rail_vertexuse(g, 0, 1).unwrap(), Some(vu2));
        assert!(fb.rail_vertexuse(g, 1, 0).is_err());

        // mates
        fb.fillet_vertex_mut(v0).unwrap().set_mate(1, Some(v1));
        fb.fillet_vertex_mut(v1).unwrap().set_mate(0, Some(v0));
        fb.delete_fillet_vertex(v0).unwrap();
        assert!(fb.fillet_vertex(v0).is_err());
        assert_eq!(fb.fillet_vertex(v1).unwrap().mate(0), None);
        assert!(fb.brep().vertex(v0).unwrap().vertexuses.is_empty());

        // a use re-pointed to another geometry stays listed by the first (AddUnique only),
        // and a side use is listed by its geometry: the deleted uses leave every list
        let g2 = fb.add_geom(FilletGeom::new(&k, None, FilletGeomType::Blends).unwrap());
        fb.set_edgeuse_fillet_geom(eu1, Some(g2)).unwrap();
        fb.geom_mut(g2).unwrap().add_side_fillet_edgeuse(eu2);
        assert_eq!(fb.geom(g).unwrap().ref_eus, vec![eu1]);
        assert_eq!(fb.geom(g2).unwrap().ref_eus, vec![eu1]);

        fb.delete_fillet_edge(e).unwrap();
        assert!(fb.edge_list().is_empty());
        assert!(fb.fillet_edge(e).is_err());
        assert!(fb.brep().vertex(v1).unwrap().vertexuses.is_empty());
        for geom in [g, g2] {
            assert!(fb.geom(geom).unwrap().ref_eus.is_empty(), "{geom:?}");
            assert!(fb.geom(geom).unwrap().side_eus.is_empty(), "{geom:?}");
        }
        // SmFilletBrep() made the infinite region: the edge use is owned by its first
        // shell (an artifact shell vertex when the region had none)
        let eu = fb.new_fillet_edgeuse().unwrap();
        let reg = fb.brep().infinite_region().unwrap();
        let shell = *fb
            .brep()
            .region(reg)
            .unwrap()
            .get_shells(None, |_, _| Ok(false))
            .unwrap()
            .first()
            .unwrap();
        assert_eq!(
            fb.brep().edgeuse(eu).unwrap().owner,
            EdgeuseOwner::Shell(Some(shell))
        );
    }

    /// `delete_wire_fillet_edge` (an End's wire edge, `SmBrep::DeleteEdge`): its edge uses
    /// leave the lists of every geometry that named them, as `delete_fillet_edge`'s do; a
    /// geometry split later reads its referenced uses' records (`TopologySplit`).
    #[test]
    fn a_deleted_wire_edge_s_uses_leave_every_geometry() {
        let mut k = Kernel::default();
        let mut fb = FilletBrep::new();
        let v0 = fb
            .brep_mut()
            .add_vertex(Point3::new(0.0, 0.0, 0.0))
            .unwrap();
        let v1 = fb
            .brep_mut()
            .add_vertex(Point3::new(1.0, 0.0, 0.0))
            .unwrap();
        fb.insert_fillet_vertex(v0, FilletVertex::new(&k, None));
        fb.insert_fillet_vertex(v1, FilletVertex::new(&k, None));
        let e = fb.make_fillet_edge(Some(v0), Some(v1), None).unwrap();
        let prim = primary_edgeuse(fb.brep(), e).unwrap().unwrap();
        let mate_eu = mate(fb.brep(), prim).unwrap().unwrap();
        let g = fb.add_geom(FilletGeom::new(&k, None, FilletGeomType::Blends).unwrap());
        let g2 = fb.add_geom(FilletGeom::new(&k, None, FilletGeomType::Blends).unwrap());
        fb.set_edgeuse_fillet_geom(prim, Some(g)).unwrap();
        fb.set_edgeuse_fillet_geom(prim, Some(g2)).unwrap();
        fb.geom_mut(g2).unwrap().add_side_fillet_edgeuse(mate_eu);
        fb.delete_wire_fillet_edge(&mut k, e).unwrap();
        assert!(fb.fillet_edge(e).is_err());
        for geom in [g, g2] {
            assert!(fb.geom(geom).unwrap().ref_eus.is_empty(), "{geom:?}");
            assert!(fb.geom(geom).unwrap().side_eus.is_empty(), "{geom:?}");
        }
    }

    #[test]
    fn kind_of_chains_and_type_codes() {
        assert!(fillet_vertex_is_kind_of(FILLET_VERTEX_TYPE));
        assert!(fillet_vertex_is_kind_of(crate::topology::vertex::TYPE));
        assert!(fillet_vertex_is_kind_of(crate::topology::topology::TYPE));
        assert!(!fillet_vertex_is_kind_of(FILLET_EDGE_TYPE));
        assert!(fillet_edge_is_kind_of(edge_unit::TYPE));
        assert!(fillet_edgeuse_is_kind_of(eu1::TYPE));
        assert!(fillet_vertexuse_is_kind_of(
            crate::topology::vertexuse::TYPE
        ));
        assert!(!fillet_vertexuse_is_kind_of(FILLET_BREP_TYPE));
        assert_eq!(FilStatus::from_code(7), Some(FilStatus::NoIntRailEu));
        assert_eq!(FilletEdgeType::from_code(99), None);
    }
    /// A cubic-by-linear B-spline strip: rows `i = 0..4` at `x = x0 + i`, columns at
    /// `y = 0` and `y = 2`, `z = 0`.
    fn cubic_strip(x0: f64) -> Surface {
        let net = (0..4)
            .map(|i| {
                let x = x0 + f64::from(i);
                vec![CPoint::new(x, 0.0, 0.0, NOW), CPoint::new(x, 2.0, 0.0, NOW)]
            })
            .collect();
        let nurb = NurbSurface::new(
            net,
            3,
            1,
            vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
            vec![0.0, 0.0, 1.0, 1.0],
        )
        .unwrap();
        Surface::from(BSplineSurface::from_nurb(nurb, false))
    }

    /// Two fillet geometries at an Nx2 corner: geometry 0's strip starts at `x = 0.5`
    /// (its rails are two edges with one edge use and vertex use each), geometry 1's
    /// ends at `x = 3`, where the corner vertices sit. Returns the B-rep, the
    /// geometries, the corner vertices and the edge use / vertex use of rail 0.
    fn corner_for_examine(
        k: &Kernel,
    ) -> (
        FilletBrep,
        [FilletGeomId; 2],
        [VertexId; 2],
        EdgeuseId,
        VertexuseId,
    ) {
        let mut fb = FilletBrep::new();
        let add_v = |fb: &mut FilletBrep, p: Point3| {
            let v = fb.brep_mut().add_vertex(p).unwrap();
            fb.insert_fillet_vertex(v, FilletVertex::new(k, None));
            v
        };
        let start_fv = add_v(&mut fb, Point3::new(3.0, 0.0, 0.0));
        let end_fv = add_v(&mut fb, Point3::new(3.0, 2.0, 0.0));
        let mut rails = [None, None];
        let mut rail0_uses = None;
        for rail in &mut rails {
            let va = add_v(&mut fb, Point3::new(0.5, 0.0, 0.0));
            let vb = add_v(&mut fb, Point3::new(3.5, 0.0, 0.0));
            let e = fb.new_fillet_edge(va, vb, None).unwrap();
            let eu = fb
                .brep_mut()
                .add_edgeuse_record(Edgeuse::default())
                .unwrap();
            let vu = fb
                .brep_mut()
                .add_vertexuse_record(Vertexuse::default())
                .unwrap();
            let b = fb.brep_mut();
            b.edgeuse_mut(eu).unwrap().edge = Some(e);
            b.edgeuse_mut(eu).unwrap().vertexuse = Some(vu);
            b.vertexuse_mut(vu).unwrap().vertex = Some(va);
            b.vertexuse_mut(vu).unwrap().owner = VertexuseOwner::Edgeuse(Some(eu));
            b.vertex_mut(va).unwrap().vertexuses.push(vu);
            b.edge_mut(e).unwrap().edgeuses.push(eu);
            fb.insert_fillet_edgeuse(eu, FilletEdgeuse::default());
            fb.insert_fillet_vertexuse(vu, FilletVertexuse::new());
            *rail = Some(e);
            rail0_uses.get_or_insert((eu, vu));
        }
        let mut g0 = FilletGeom::new(k, None, FilletGeomType::Blends).unwrap();
        g0.set_fillet_surface(Some(cubic_strip(0.5)));
        g0.rails = rails;
        let mut g1 = FilletGeom::new(k, None, FilletGeomType::Blends).unwrap();
        g1.set_fillet_surface(Some(cubic_strip(0.0)));
        let g0 = fb.add_geom(g0);
        let g1 = fb.add_geom(g1);
        let (eu, vu) = rail0_uses.unwrap();
        (fb, [g0, g1], [start_fv, end_fv], eu, vu)
    }

    #[test]
    fn examine_copies_the_good_row_rebuilds_the_rail_and_drops_it() {
        use crate::blend::fillet_custom_solver::SurfaceId;
        let k = Kernel::default();
        let (mut fb, [g0, g1], [start_fv, end_fv], eu, vu) = corner_for_examine(&k);
        // stale cached state the rail's SetCurve notification must clear
        {
            let mut sv = Vec3::new(1.0, 0.0, 0.0);
            let mut ev = Vec3::new(1.0, 0.0, 0.0);
            let line = interpolate_endpts_and_tangents(
                Point3::new(0.0, 0.0, 0.0),
                Point3::new(1.0, 0.0, 0.0),
                &mut sv,
                &mut ev,
                2,
            )
            .unwrap();
            let b = fb.brep_mut();
            let rec = b.edgeuse_mut(eu).unwrap();
            rec.uv_trim_curve = Some(Curve::from(line));
            rec.max_edge_face_gap.edgeuse = Some(eu);
            rec.max_edge_face_gap.gap_3d = 0.25;
            let vrec = b.vertexuse_mut(vu).unwrap();
            vrec.vertex_edge_gap.vertexuse = Some(vu);
            vrec.vertex_face_gap.vertexuse = Some(vu);
        }
        let mut solver = ConstantRadiusAssistedFs::from_parts(
            1e-6,
            1e-3,
            1e-6,
            [0.25, 0.25],
            [
                Some(
                    OffsetSurface::new(&k, 0.25, cubic_strip(0.0), SurfaceId::Free(1), 0).unwrap(),
                ),
                None,
            ],
            [1.0, -1.0],
            [None, None],
        );
        let err = examine_n_fix_fillet_geoms(
            &k,
            &mut fb,
            g0,
            true,
            g1,
            false,
            start_fv,
            end_fv,
            1e-6,
            [Some(&mut solver), None],
        )
        .unwrap_err();
        // the real drop runs on rail 0 (a failed drop skips the rail); rail 1 has no
        // solver offset surface, which upstream dereferences without a check
        // #13790, #15034: a defect with the status of the bare `Upstream` it replaced
        assert_eq!(
            (err.operation(), err.blend_failure()),
            (
                OP_EXAMINE,
                Some(&BlendFailure::Defect {
                    why: SOLVER_NO_OFFSET_SURFACE
                })
            )
        );
        assert_eq!(err.upstream_status(), Some(1006));
        // the offset distance was zeroed for the drop and restored
        assert_eq!(
            solver.solver.surfaces[0]
                .as_ref()
                .unwrap()
                .surface
                .offset_distance(),
            0.25
        );
        // geometry 0's start row is now geometry 1's end row; its other rows are its own
        let near = |a: Point3, b: Point3| a.distance(b) < 1e-12;
        let s0 = fb.geom(g0).unwrap().fillet_surface(None).unwrap().unwrap();
        let at = |u: f64, v: f64| s0.evaluate_point(&k, Point2::new(u, v)).unwrap();
        assert!(near(at(0.0, 0.0), Point3::new(3.0, 0.0, 0.0)));
        assert!(near(at(0.0, 1.0), Point3::new(3.0, 2.0, 0.0)));
        assert!(near(at(1.0, 0.0), Point3::new(3.5, 0.0, 0.0)));
        // rail 0 is the v = 0 iso-curve of the adjusted surface; rail 1's iso-curve is
        // set before its drop hits the missing offset surface
        let rails = fb.geom(g0).unwrap().rails;
        let rail0 = fb.brep().edge(rails[0].unwrap()).unwrap();
        let curve = rail0.curve.as_ref().unwrap();
        let ivl = curve.natural_interval();
        assert!(near(
            curve.evaluate_point(&k, ivl.min()).unwrap(),
            Point3::new(3.0, 0.0, 0.0)
        ));
        assert!(near(
            curve.evaluate_point(&k, ivl.max()).unwrap(),
            Point3::new(3.5, 0.0, 0.0)
        ));
        assert!(fb.brep().edge(rails[1].unwrap()).unwrap().curve.is_some());
        // the SetCurve notification cleared the cached state of rail 0's uses
        let rec = fb.brep().edgeuse(eu).unwrap();
        assert!(rec.uv_trim_curve.is_none());
        assert!(rec.drop_curve_fail.is_none());
        assert!(!rec.max_edge_face_gap.is_init());
        let vrec = fb.brep().vertexuse(vu).unwrap();
        assert!(!vrec.vertex_edge_gap.is_init());
        assert!(!vrec.vertex_face_gap.is_init());

        // without the solver the same path is upstream's null dereference
        let (mut fb, [g0, g1], [start_fv, end_fv], _, _) = corner_for_examine(&k);
        let err = examine_n_fix_fillet_geoms(
            &k,
            &mut fb,
            g0,
            true,
            g1,
            false,
            start_fv,
            end_fv,
            1e-6,
            [None, None],
        )
        .unwrap_err();
        assert_eq!(
            (err.operation(), err.blend_failure()),
            (
                OP_EXAMINE,
                Some(&BlendFailure::FilletSetUpInvalid(
                    FilletSetUp::RailOffsetSurface
                ))
            )
        );
        assert_eq!(err.upstream_status(), Some(1006));
        assert_eq!(err.kind(), crate::error::ErrorKind::InvalidInput);
        // and with the good surface meeting the corner nothing is adjusted
        let (mut fb, [_, g1], [start_fv, end_fv], _, _) = corner_for_examine(&k);
        examine_n_fix_fillet_geoms(
            &k,
            &mut fb,
            g1,
            false,
            g1,
            false,
            start_fv,
            end_fv,
            1e-6,
            [None, None],
        )
        .unwrap();
    }

    #[test]
    fn transferred_fillet_surface_resolves_in_its_owning_body() {
        use crate::geom::attribute::ObjectKey;
        use crate::geom::object::ObjectRef;
        let k = Kernel::default();
        let mut body = Brep::new_with_infinite_region().unwrap();
        let shell = ShellId::from_index(0);
        let face = body
            .add_face_record(crate::topology::Face {
                surface: Some(bilinear_patch()),
                ..crate::topology::Face::new(shell)
            })
            .unwrap();
        let identity = ObjectRef {
            type_code: 1,
            key: ObjectKey(7),
        };
        let mut g = FilletGeom::new(&k, None, FilletGeomType::Blends).unwrap();
        g.set_fillet_surface(Some(bilinear_patch()));
        // Before MakeFaceBrep the geometry owns the surface; no body is needed.
        assert!(g.fillet_surface(None).unwrap().is_some());
        g.fillet_surface = Some(FilletSurfaceStorage::ManagedFace {
            body: identity,
            face,
        });
        let installed = g
            .fillet_surface(Some(FilletSurfaceOwner {
                identity,
                body: &body,
            }))
            .unwrap()
            .unwrap();
        assert!(core::ptr::eq(
            installed,
            body.face(face).unwrap().surface.as_ref().unwrap()
        ));
        for owner in [
            None,
            Some(FilletSurfaceOwner {
                identity: ObjectRef {
                    type_code: 1,
                    key: ObjectKey(8),
                },
                body: &body,
            }),
        ] {
            assert!(matches!(
                g.fillet_surface(owner),
                Err(SolidError::InvalidInput { .. })
            ));
        }
        // Writes go to the face's surface.
        let flat = Surface::from(crate::surface::plane::Plane::from_normal(
            Vec3::ZERO,
            Vec3::Z,
        ));
        *g.fillet_surface_mut(Some(FilletSurfaceOwner {
            identity,
            body: &mut body,
        }))
        .unwrap()
        .unwrap() = flat;
        assert!(matches!(
            g.fillet_surface_mut(None),
            Err(SolidError::InvalidInput { .. })
        ));
        assert!(matches!(
            body.face(face).unwrap().surface.as_ref().unwrap().kind(),
            SurfaceKind::Plane(_)
        ));
        // A face without a surface is upstream's NULL. The caller removed it from its own
        // owner body, so it is the caller's input (#21321 review), at the face.
        body.face_mut(face).unwrap().surface = None;
        let removed = |e: &SolidError| {
            assert_eq!(
                (e.operation(), e.blend_failure(), e.upstream_status()),
                (
                    OP_FILLET_SURFACE,
                    Some(&BlendFailure::BoundSurfaceRemoved),
                    Some(SM_ERR_NULL_POINTER)
                ),
                "{e:?}"
            );
            assert_eq!(e.kind(), crate::error::ErrorKind::InvalidInput, "{e:?}");
            assert!(!e.is_defect(), "{e:?}");
            assert_eq!(e.entity(), Some(EntityRef::Face(face)), "{e:?}");
        };
        removed(
            &g.fillet_surface(Some(FilletSurfaceOwner {
                identity,
                body: &body,
            }))
            .unwrap_err(),
        );
        removed(
            &g.fillet_surface_mut(Some(FilletSurfaceOwner {
                identity,
                body: &mut body,
            }))
            .unwrap_err(),
        );
    }

    /// #21321 review: a geometry without its own offset surface reads its solver's, and
    /// `FilletGeom::new` takes no solver, so a missing `solver` is the caller's set-up
    /// (`RailOffsetSurface`, `SM_ERR_NULL_POINTER`), not a defect; an own offset surface
    /// needs no solver.
    #[test]
    fn offset_surface_without_its_solver_is_the_callers_set_up() {
        let k = Kernel::default();
        let mut g = FilletGeom::new(&k, None, FilletGeomType::Blends).unwrap();
        for rail in 0..2 {
            let e = g.offset_surface(rail, None).unwrap_err();
            assert_eq!(
                (e.operation(), e.blend_failure(), e.upstream_status()),
                (
                    OP_OFFSET,
                    Some(&BlendFailure::FilletSetUpInvalid(
                        FilletSetUp::RailOffsetSurface
                    )),
                    Some(SM_ERR_NULL_POINTER)
                ),
                "{e:?}"
            );
            assert_eq!(e.kind(), crate::error::ErrorKind::InvalidInput, "{e:?}");
            assert!(!e.is_defect(), "{e:?}");
        }
        let own = OffsetSurface::new(
            &k,
            0.5,
            bilinear_patch(),
            crate::blend::fillet_custom_solver::SurfaceId::Free(0),
            0,
        )
        .unwrap();
        g.set_offset_surface(0, Some(own)).unwrap();
        assert!(g.offset_surface(0, None).unwrap().is_some());
        assert!(g.offset_surface(1, None).is_err());
    }

    /// WR-612 (fork ceb3272): a fillet edge along the x axis from 0 to 10, split in two in
    /// the fillet B-rep. The first half lies on its curve exactly; the second half only to
    /// its tolerance (1e-8 off, a different evaluation of the same curve). Both halves are
    /// found; upstream keeps only the first. A near edge whose ends are off the curve (a different curve crossing near its
    /// midpoint) is never taken.
    #[test]
    fn wr_612_split_fillet_edge_keeps_its_near_half() {
        let line =
            |a: Point3, b: Point3| Curve::from(BSplineCurve::create_line_segment(3, a, b).unwrap());
        let found = |second: (Point3, Point3)| {
            let k = Kernel::default();
            let mut fb = FilletBrep::new();
            let start = fb
                .brep_mut()
                .add_vertex(Point3::new(0.0, 0.0, 0.0))
                .unwrap();
            let end = fb
                .brep_mut()
                .add_vertex(Point3::new(10.0, 0.0, 0.0))
                .unwrap();
            let e = fb.new_fillet_edge(start, end, None).unwrap();
            let record = fb.brep_mut().edge_mut(e).unwrap();
            record.curve = Some(line(
                Point3::new(0.0, 0.0, 0.0),
                Point3::new(10.0, 0.0, 0.0),
            ));
            record.interval = Extent1d::from_min_max(0.0, 1.0);
            // the fillet B-rep: the two halves
            let mut body = FilletBrep::new();
            let mut half = |a: Point3, b: Point3| {
                let va = body.brep_mut().add_vertex(a).unwrap();
                let vb = body.brep_mut().add_vertex(b).unwrap();
                let h = body.new_fillet_edge(va, vb, None).unwrap();
                let r = body.brep_mut().edge_mut(h).unwrap();
                r.curve = Some(line(a, b));
                r.interval = Extent1d::from_min_max(0.0, 1.0);
                r.tolerance = 1e-5;
                h
            };
            let first = half(Point3::new(0.0, 0.0, 0.0), Point3::new(5.0, 0.0, 0.0));
            let other = half(second.0, second.1);
            fb.find_fillet_brep_edge(&k, e, body.brep(), &[first, other], true)
                .unwrap();
            (fb.fillet_edge(e).unwrap().fillet_brep_edges(), first, other)
        };
        let near = (Point3::new(5.0, 1e-8, 0.0), Point3::new(10.0, 1e-8, 0.0));
        let (edges, first, other) = found(near);
        assert_eq!(edges, vec![first, other], "both halves");
        // a curve crossing near the midpoint of the second half, its ends off the curve
        let crossing = (Point3::new(5.0, -1.0, 1e-8), Point3::new(10.0, 1.0, 1e-8));
        let (edges, first, _) = found(crossing);
        assert_eq!(edges, vec![first], "a crossing curve is not taken");
    }
}
