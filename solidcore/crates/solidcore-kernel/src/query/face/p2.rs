//! `SmFace` queries, part 2: classification of a parameter point
//! (`SmFace::PointClassify`) and of a curve (`SmFace::CurveOnClassify`) against the
//! face boundary, the two-face parameter classification of the proto topology
//! (`sm_ClassifyParamOnFaces`), and the point containment of a proto vertex.
//!
//! Upstream: `source/SMLib/src/SmFace.cpp`, `source/SMLib/src/SmProtoTopology.cpp`,
//! `source/SMLib/inc/SmProtoTopology.h`.
//!
//! | Rust                                  | Upstream                                          |
//! |---------------------------------------|---------------------------------------------------|
//! | [`point_classify`], [`point_classify_prepared`], [`PointClassifyOptions`] | `SmFace::PointClassify` |
//! | [`curve_on_classify`], [`CurveOnClassifyObjects`] | `SmFace::CurveOnClassify`             |
//! | [`curve_on_classify_mut`], [`CurveOnClassifyBrep`], [`FaceBrep`] | `SmFace::CurveOnClassify` on the face's own B-rep |
//! | [`classify_param_on_faces`]           | `sm_ClassifyParamOnFaces` (file static)           |
//! | [`proto_vertex_distance_to`]          | `SmProtoVertex::DistanceTo`                       |
//! | [`proto_vertex_capture_distance`]     | `SmProtoVertex::GetCaptureDistance`               |
//! | [`proto_vertex_contains_point`]       | `SmProtoVertex::ContainsPoint`                    |
//! | [`proto_vertex_containment_radius`]   | fork `SmProtoVertex::GetContainmentRadius`        |
//! | [`ProtoTopologyManager::capture_distance`] | `SmProtoTopologyManager::GetCaptureDistance` (already in `topology::proto_topology`) |
//! | [`face_vertices`]                     | `SmFace::GetVertices(SmTArray&, ..)` (CO-PORTED, `topology.face_p4`) |
//! | `ClassObject for EntityRef`           | the `SmObject*` of a classification of B-rep topology |
//! | [`BrepCacheFace`] | `GetFace()` of a face surface's trimmed cache (`SmTrimSrfCache::BuildTree`, `PointClassify`) |
//! | [`face_surface_cache`], [`FaceSurfaceCache`], [`note_face_surface_cache`] | `smsurf_GetSurfaceCache(GetSurface())` through `SmCacheMgrTSrf::CacheMakeOrValidate` |
//! | [`owned_surface_cache`], [`solve_surface_cache_of_face`] | `smsurf_GetSurfaceCache(pSurface)` / `GetTree` of a face-owned surface (a solve's cache) |
//! | [`surface_cache_state_of_face`] | `smsurf_GetSurfaceCache(pSurface)` of a face-owned surface without `GetTree` |
//! | [`face_cache_tree`] | `SmSurfaceCache::GetTree` of a face surface's trimmed cache |
//!
//! Deviations:
//! - **WR-305 (#1057).** `CurveOnClassify` runs the fork's `ClassifyEdgeInterval` on each
//!   interval before `ClassifyFaceInterval` (`CurveClassification::classify_edge_interval`):
//!   a straight interval along a straight edge is certified by its ends, a curved one on
//!   control points over the whole piece (the fork reads its midpoint only). Not upstream
//!   (#18065): a curved interval within a certified distance of the edge that is past the
//!   band but within the tolerance of a vertex of the edge holding one of its ends raises the
//!   edge's tolerance to that distance (cascading to its vertices) and is then classified on
//!   the edge. Every caller of `CurveOnClassify` (booleans, queries, sweep, offset, face
//!   splits) can so raise an edge's tolerance, on the B-rep it classifies on (the private copy
//!   for [`curve_on_classify`]). The raise lands while the intervals are classified in order:
//!   the edge crossings of step 1 were found at the old tolerance (still valid, as the raise
//!   only widens), and later intervals on that edge see the raised one.
//! - **Classification B-rep (temporary).** [`curve_on_classify_mut`] runs on the face's own
//!   B-rep through [`CurveOnClassifyBrep`] and makes upstream's lazy edits (UV trim curves,
//!   gap caches, the trimmed cache's tolerance growth) on it in place, in upstream order.
//!   Callers that still hold only `&Brep` use [`curve_on_classify`] /
//!   `curve_on_classify_cached`, which run the same code on a private copy of the B-rep
//!   (`SnapshotObjects` over `CurveOnClassifyCache`'s snapshot; the healer copies some of
//!   its edits back). That entry goes once its last callers are converted: the stage 3 /
//!   `ClassifyLoops` path, the `intersect::topology_solver` (its face silhouettes'
//!   `CreateCurvesByTrimming`, through `topology::face::p2`'s snapshot entry, and its
//!   range classifications on adapters that lend no live B-rep) and
//!   `blend::fillet_solver` classifications, `sm_CountContainedSamples`'
//!   `CalculateAnInternalPoint` in `query::api_queries`, the `&self`
//!   `ProtoBrep::face_curve_on_classify` (proto-topology's coincident-curve
//!   classifications), `topology::face::p3`'s `FaceBreps::Shared` callers, and the fillet
//!   session classifiers.
//! - **Object model.** The face is a record of a [`Brep`]; the functions take the
//!   B-rep and the face's id. Classification objects are [`EntityRef`]s (the face, edge
//!   or vertex). `SmFace::PointClassify`'s status is the result: `Ok(())` for
//!   `SM_SUCCESS`, a [`QueryFailure`](crate::error::query::QueryFailure) at the face with
//!   status `SM_ERR` when no loop classifies the point
//!   (the classification is still updated, as upstream).
//! - **Unused parameters.** `PointClassify`'s `sSrcZoneTol3d`,
//!   `bDoBoundaryIntersections` and `bUVSpaceOkay` are `NotUsed` upstream; they are
//!   kept in [`PointClassifyOptions`] and ignored. `bUseUVClassification` only chooses
//!   between two identical `SM_ERR` returns.
//! - **Trimmed surface cache.** A face surface keeps its trimmed cache in its cache
//!   slot ([`Surface::take_trim_cache`]; upstream's `SM_OC_TRIMSRF` queue entry), made
//!   by the first [`face_surface_cache`] and reused by later ones as
//!   `CacheMakeOrValidate` reuses it (whether it was built with the face or
//!   standalone, while the owner was cleared). A lookup made while the cache is in use
//!   (taken out of the slot) gets a cache built the same way that is not kept. The
//!   global cache queue's size limit (200 trimmed caches, least recently used out) is
//!   not modelled. `SmCacheMgr::GetObjectCache(SM_OC_TRIMSRF, surface)` of
//!   `PointClassify` is the caller's [`PointClassifyOptions::trim_cache`], else the
//!   surface's kept cache (none while it is in use). The test
//!   `GetSurface()->GetFace() == this` is "the face's surface has a face owner"
//!   (the owner of a face's surface is that face).
//! - **Out-of-bounds evaluation.** `SmTemporaryChangeValue` on the surface's
//!   `GetOutOfBoundsEnabled()` becomes a copy of the surface with out-of-bounds
//!   evaluation enabled (B-spline kinds only), used for the evaluation and the loop
//!   containment tests; the B-rep is not changed.
//! - **Loop containment.** [`crate::query::loop::contains_uv_point`] walks the loop in
//!   the B-rep, which therefore is taken mutably (`SmEdgeuse::GetOrCreateUVTrimCurve`
//!   attaches the UV trim curves the loops lack); [`point_classify`] and
//!   [`classify_param_on_faces`] take `&mut Brep`. The surface it is given is an
//!   owned copy of the face's. Its zone tolerance (`SmTol::GetZoneTol3d(pSurface)`) is
//!   the loop face's tolerance. An edge use without edge or an edge without curve is
//!   [`SolidError::InvalidInput`] (upstream dereferences them).
//!   [`point_classify_prepared`] shares the same walk over read-only topology;
//!   missing UV trims or a required cache-tree build report [`SolidError::Unported`]
//!   only when reached. Evaluation copies retain exact NURBS data and tolerances.
//! - **Inner loops left out (not upstream).** Classifying against every loop, with
//!   `Kernel::memoize_curve_caches`, an inner loop whose walk provably answers neither
//!   inside nor on the loop, cannot fail and cannot edit the B-rep
//!   (`query::loop::WalkExclusion`) is not walked: such an answer never stops
//!   the classification, so its result is the same. A face holding many holes no longer
//!   walks every hole for every point (a plate's holes placed into it one by one).
//! - **Ignored statuses.** `Evaluate1stDerivatives` of the surface and `EvaluatePoint`
//!   of the on-boundary edge curve: on failure the point stays `SmPoint3d()`
//!   ([`Vec3::UNDEF`]); [`SolidError::Unported`] still propagates. The `PointClassify`
//!   statuses `sm_ClassifyParamOnFaces` ignores are ignored the same way.
//!   Part-9 boundary views also ignore ordinary `ComputeUVPoint` failures and keep
//!   the initialized [`Point2::UNDEF`]; unported errors still propagate.
//! - **Null dereferences** upstream (a face, loop, edge use or vertex use without the
//!   object it points to) are [`SolidError::InvalidInput`]; a face without surface is
//!   `NER` ([`SolidError::null_pointer`]).
//! - **`sm_ClassifyParamOnFaces`** takes the faces' tolerances for
//!   `SmTol::GetZoneTol3d_ForXSectResult(pFace1, pFace2)` (`SM_USE_OLDTOL`:
//!   `SmFace::GetTolerance`).
//! - **`SmProtoVertex`** keeps no pointer to its manager; the manager is passed.
//! - **`CurveOnClassify`** stores handles of the caller's choosing in the curve
//!   classification; [`CurveOnClassifyObjects`] makes the face and surface handles and
//!   resolves curve and loop handles, and the caller's [`ClassGeometry`] resolves them
//!   for `ClassifyFaceInterval` (`lFaceIndx` left at its default).
//!   `SmCurveClassification::ReSet` is [`CurveClassification::reset`]; its callees
//!   `IntersectTSBound` / `IntersectEdges` (part 9, wired through borrowed boundary
//!   views) and `SmFace::GetEdges` (`topology.face_p4`) retain their dependency
//!   boundaries. `pbOptModifiedCurve` is the result. `IntersectVertices` and
//!   `ClassifyFaceInterval` call their landed implementations through the caller's
//!   classification handles and [`ClassGeometry`] callbacks.
//! - Boundary views use required handle mappings and the same [`ClassGeometry`]
//!   implementation as part 5. Lazy UV and gap calculations run on a private B-rep
//!   snapshot. Mutable healer callers explicitly retain its vertex/face and edge/face
//!   gap-cache writes, including invalidations before errors; read-only callers discard
//!   them. Geometry, topology and UV trim edits are not copied back.
//! - **Vertex/face gaps.** With `bHasBigGaps`, `IntersectVertices` reads each vertex's
//!   `GetVertexuseOfFace(pFace)->GetVertexFaceGap()` length. [`curve_on_classify`]
//!   computes them from the B-rep (on one private snapshot per call, which keeps the
//!   gap caches across both passes) for the face's vertices before the vertex
//!   intersections, and answers [`ClassGeometry::vertex_face_gap`] for them around the
//!   caller's [`ClassGeometry`]; a gap error therefore surfaces before the earlier
//!   vertices are intersected (upstream: a null dereference or the same unported
//!   callee). A vertex without a face use is unresolved (upstream dereferences null).
//! - **`IntersectTSBound`** fetches the face surface's trimmed cache itself
//!   ([`face_surface_cache`] on the classification snapshot, whose face surfaces share
//!   the B-rep's cache slots: [`Brep::clone_sharing_surface_caches`]); when it is up to
//!   date the cached branch visits only the vertex uses and edge uses of the leaf nodes
//!   the curve's box meets, under a context mark
//!   ([`crate::geom::context::Context::claim_mark`]), and makes a visited edge use's
//!   missing UV trim curve on the snapshot (`GetOrCreateUVTrimCurve`).
//!   `IntersectVertices` / `IntersectEdges` clear the surface's owner while they read
//!   the vertex/face and edge/face gaps, so the gap reads run in an owner-cleared scope
//!   ([`Brep::begin_surface_owner_cleared`]) and a cache they make is standalone.
//! - The UV trim curves `IntersectTSBound`'s `ComputeUVPoint` calls make there (upstream
//!   on the face's own B-rep) stay visible for the rest of the classification through
//!   the private `WithMadeTrimCurves` geometry. The gap caches and these trim curves
//!   share one snapshot per call, as upstream mutates the one B-rep. The healer shares
//!   that snapshot across both seam directions before applying its gap-cache values, and
//!   across the faces of a pass while they write nothing but vertex/face gaps
//!   ([`CurveOnClassifyCache::finish_heal_face`]).
//!   `WithMadeTrimCurves` forwards the topology hooks (`topology_entity`,
//!   `topology_handle(_in)`, `brep_id`, `owner_entity`, the intersector mate) to the
//!   caller's geometry with the face's B-rep resolved in the snapshot, and is the
//!   [`ClassGeometryMut`] of `ClassifyFaceInterval`
//!   ([`CurveClassification::classify_face_interval_mut`]): its face queries edit the
//!   snapshot, so their UV trims and tolerance changes stay for the rest of the
//!   classification (not for the caller's B-rep).
//! - **Vertex index (#431, fork `ef9041d`).** `SmBrep::AssertValid` classifies every
//!   vertex of a face on it, and each `PointClassify` listed the face's vertices
//!   again. `point_classify_indexed` takes a `FaceVertexIndex` built once per face
//!   and tests first the vertices a box search finds near the point (all of them
//!   when none of those is at it).
//! - No recursion.

use std::collections::{BTreeMap, BTreeSet};

use crate::curve::curve::{Curve, CurveKind};
use crate::error::query::QueryFailure;
use crate::error::{ignored, EntityRef, Result, SolidError};
use crate::geom::extent1d::Extent1d;
use crate::geom::extent2d::Extent2d;
use crate::geom::extent3d::Extent3d;
use crate::geom::point_set::PointContainment;
use crate::geom::tree::{NodeClass, NodeData};
use crate::intersect::curve_class::p1::{src_zone_tol_3d_of, CurveClassification};
use crate::intersect::curve_class::p2::ResetOptions;
use crate::intersect::curve_class::p5::ClassGeometryMut;
use crate::intersect::curve_class::p9::{
    BoundaryEdge, BoundaryEdgeuse, BoundaryFace, BoundaryLoop, BoundaryVertex,
    IntersectEdgesOptions, SeamEnds,
};
use crate::intersect::point_class::{
    ClassGeometry, ClassObject, ClassObjectKind, PointClassType, PointClassification,
};
use crate::kernel::Kernel;
use crate::math::{max2, Point2, Point3, Vec3, BIG_DOUBLE, EFF_ZERO, EFF_ZERO_SQRT};
use crate::nurbs::b_spline_curve::BSplineCurve;
use crate::nurbs::b_spline_surface::p1::SurfParamType;
use crate::query::r#loop::{
    contains_uv_point_with_topology, FaceLoopIndex, FaceWalkIndex, NearWalk, UvContainment,
    WalkExclusion,
};
use crate::surface::surface::p1::{
    get_surface_cache_with_face, get_trim_surface_cache, make_surface_cache, make_trim_srf_cache,
    make_trim_srf_cache_with_face,
};
use crate::surface::surface::{Surface, SurfaceKind, TrimCacheSlot};
use crate::surface::surface_cache::p1::{FaceContainment, SurfaceCache, SurfaceCacheState};
use crate::surface::trim_srf_cache::{CacheFace, TrimSrfCache};
use crate::topology::brep::validation::spatial::SpatialIndex;
use crate::topology::edgeuse::p1 as eu1;
use crate::topology::face::p2 as fp2;
use crate::topology::loopuse;
use crate::topology::loopuse::QueryTopology;
use crate::topology::proto_topology::{ProtoTopologyManager, ProtoVertex};
use crate::topology::{
    Brep, EdgeId, EdgeuseId, FaceId, FaceTopologyStamps, FaceuseId, GapMark, LoopId, LoopuseId,
    VertexId, VertexuseId,
};

const OP_CLASSIFY: &str = "query::face::p2::point_classify";
const OP_CURVE: &str = "query::face::p2::curve_on_classify";

impl ClassObject for EntityRef {
    fn class_kind(&self) -> ClassObjectKind {
        match self {
            Self::Face(_) => ClassObjectKind::Face,
            Self::Edge(_) => ClassObjectKind::Edge,
            Self::Vertex(_) => ClassObjectKind::Vertex,
            Self::Loop(_) => ClassObjectKind::Loop,
            Self::Region(_) => ClassObjectKind::Region,
            Self::Faceuse(_) => ClassObjectKind::Faceuse,
            Self::Loopuse(_) => ClassObjectKind::Loopuse,
            Self::Edgeuse(_) => ClassObjectKind::Edgeuse,
            Self::Vertexuse(_) => ClassObjectKind::Vertexuse,
            Self::Brep(_) | Self::Shell(_) => ClassObjectKind::Other,
        }
    }
}

fn null(operation: &'static str, reason: &'static str) -> SolidError {
    SolidError::invalid_input(operation, reason)
}

// ---- the face of a face surface's trimmed cache ------------------------------------------

const OP_CACHE_FACE: &str = "query::face::p2::BrepCacheFace";

/// A face of a B-rep as the owning face of its surface's trimmed surface cache
/// ([`CacheFace`]: what `SmTrimSrfCache` reads through `GetFace()`). Handles are
/// [`EntityRef`]s; the B-rep is borrowed mutably because `CreateUVTrimCurves` and
/// `ComputeUVPoint` attach UV trim curves and the classification may too.
#[derive(Debug)]
pub struct BrepCacheFace<'a> {
    /// The B-rep holding the face.
    pub b: &'a mut Brep,
    /// The face.
    pub f: FaceId,
}

fn cache_face_entity(reason: &'static str) -> SolidError {
    SolidError::invalid_input(OP_CACHE_FACE, reason)
}

impl CacheFace<EntityRef> for BrepCacheFace<'_> {
    fn face(&self) -> EntityRef {
        EntityRef::Face(self.f)
    }

    fn brep_editing_enabled(&self) -> Result<bool> {
        Ok(self.b.editing_enabled())
    }

    fn set_brep_editing_enabled(&mut self, enabled: bool) -> Result<()> {
        self.b.set_editing_enabled(enabled);
        Ok(())
    }

    fn create_uv_trim_curves(&mut self, k: &Kernel) -> Result<()> {
        // No given curves. A validate-only body keeps its tolerances: a check must report
        // the gaps it finds, not hide them by growing a vertex over one (#19593).
        let adjust_tolerances = !self.b.validate_only();
        crate::topology::face::p3::create_uv_trim_curves(k, self.b, self.f, adjust_tolerances, None)
            .map(|_| ())
    }

    fn upward_loopuses(&self) -> Result<Vec<EntityRef>> {
        Ok(
            crate::topology::face::p4::upward_loopuses(self.b, self.f, false, None)?
                .into_iter()
                .map(EntityRef::Loopuse)
                .collect(),
        )
    }

    fn has_loopuses(&self) -> Result<bool> {
        crate::topology::face::p4::has_loopuses(self.b, self.f)
    }

    fn loopuse_edgeuses(&self, loopuse: EntityRef) -> Result<Vec<EntityRef>> {
        let EntityRef::Loopuse(lu) = loopuse else {
            return Err(cache_face_entity("not a loop use"));
        };
        Ok(loopuse::edgeuses(self.b, lu, None, None)?
            .into_iter()
            .map(EntityRef::Edgeuse)
            .collect())
    }

    fn loopuse_vertexuses(&self, loopuse: EntityRef) -> Result<Vec<EntityRef>> {
        let EntityRef::Loopuse(lu) = loopuse else {
            return Err(cache_face_entity("not a loop use"));
        };
        let mut out = Vec::new();
        for vu in loopuse::vertexuses(self.b, lu, None)? {
            // a null vertex use is dereferenced by ImplantVertexuse upstream
            let vu = vu.ok_or_else(|| cache_face_entity("null vertex use"))?;
            out.push(EntityRef::Vertexuse(vu));
        }
        Ok(out)
    }

    fn edgeuse_uv_trim_curve(&self, edgeuse: EntityRef) -> Result<Option<BSplineCurve>> {
        let EntityRef::Edgeuse(eu) = edgeuse else {
            return Err(cache_face_entity("not an edge use"));
        };
        // SM_CAST_PTR(SmBSplineCurve, ..): the analytic curves derive from it upstream
        Ok(match eu1::uv_trim_curve(self.b, eu)?.0.map(Curve::kind) {
            Some(CurveKind::BSpline(c)) => Some(c.clone_exact()),
            Some(CurveKind::Line(c)) => Some(c.base.clone_exact()),
            Some(CurveKind::Ellipse(c)) => Some(c.base().clone_exact()),
            Some(CurveKind::Hyperbola(c)) => Some(c.base().clone_exact()),
            Some(CurveKind::Parabola(c)) => Some(c.base().clone_exact()),
            _ => None,
        })
    }

    fn edgeuse_uv_trim_memo(
        &self,
        edgeuse: EntityRef,
    ) -> Result<Option<crate::surface::trim_srf_cache::TrimCurveMemo>> {
        let EntityRef::Edgeuse(eu) = edgeuse else {
            return Err(cache_face_entity("not an edge use"));
        };
        Ok(eu1::uv_trim_curve(self.b, eu)?
            .0
            .map(crate::surface::trim_srf_cache::TrimCurveMemo::of))
    }

    fn vertexuse_uv_point(&mut self, k: &Kernel, vertexuse: EntityRef) -> Result<Point2> {
        let EntityRef::Vertexuse(vu) = vertexuse else {
            return Err(cache_face_entity("not a vertex use"));
        };
        crate::topology::vertexuse::compute_uv_point(k, self.b, vu, true)
    }

    fn vertexuse_vertex_tolerance(&self, vertexuse: EntityRef) -> Result<f64> {
        let EntityRef::Vertexuse(vu) = vertexuse else {
            return Err(cache_face_entity("not a vertex use"));
        };
        let v = crate::topology::vertexuse::vertex(self.b, vu)?
            .ok_or_else(|| cache_face_entity("vertex use without vertex"))?;
        crate::topology::vertex::tolerance(self.b, v)
    }

    fn zone_tol_3d(&self, _k: &Kernel, object: EntityRef) -> Result<f64> {
        // SmTol::GetZoneTol3d(const SmObject*): the topology's GetTolerance
        match object {
            EntityRef::Face(f) => fp2::tolerance(self.b, f),
            EntityRef::Edge(e) => crate::topology::edge::tolerance(self.b, e),
            EntityRef::Vertex(v) => crate::topology::vertex::tolerance(self.b, v),
            EntityRef::Edgeuse(eu) => eu1::tolerance(self.b, eu),
            // no GetTolerance override: SmTopology::GetTolerance
            _ => Ok(crate::geom::tol::ZONE_TOL_3D),
        }
    }

    fn natural_uv_domain(&self) -> Result<Option<Extent2d>> {
        Ok(Some(
            fp2::surface(self.b, self.f)?
                .ok_or_else(|| SolidError::query(OP_CACHE_FACE, QueryFailure::FaceWithoutSurface))?
                // (kernel-free: a lazy analytic answers its NURB-less base's empty domain)
                .natural_uv_domain_if_built(),
        ))
    }

    fn point_classify(
        &mut self,
        k: &Kernel,
        uv_point: Point2,
        src_zone_tol_3d: f64,
    ) -> Result<(i32, Option<EntityRef>)> {
        // SmPointClassification sPC(sSrcZoneTol3d, ..); sPC.SetSrcZoneTol3d(..)
        let mut pc = PointClassification::new(src_zone_tol_3d);
        pc.set_src_zone_tol_3d(src_zone_tol_3d);
        // PointClassify(uv, tol, FALSE, TRUE, sPC); the trimmed cache it would find is
        // the one asking (under construction, or the caller's)
        point_classify(
            k,
            self.b,
            self.f,
            uv_point,
            &mut pc,
            PointClassifyOptions {
                src_zone_tol_3d,
                do_boundary_intersections: false,
                use_uv_classification: true,
                ..PointClassifyOptions::default()
            },
        )?;
        Ok((pc.point_class() as i32, pc.object()))
    }
}

/// A face surface's cache as `smsurf_GetSurfaceCache` hands it out
/// ([`face_surface_cache`]).
#[derive(Debug)]
pub struct FaceSurfaceCache {
    /// The cache. Its handles are the face's topology ([`EntityRef`]); the surface's
    /// own handle is the face.
    pub cache: TrimSrfCache<EntityRef>,
    /// Whether [`FaceSurfaceCache::cache`] is the surface's trimmed surface cache
    /// (`SM_OC_TRIMSRF`), else the surface cache (`SM_OC_SURFACE`) the lookup falls back
    /// to when no trimmed cache could be made, wrapped as one
    /// ([`TrimSrfCache::from_base`]).
    pub trimmed: bool,
    /// Whether the cache was taken out of the surface's cache slot (the surface's own
    /// trimmed cache, put back by [`FaceSurfaceCache::release`]).
    kept: bool,
}

impl FaceSurfaceCache {
    /// Ends the use of the cache: the surface's own trimmed cache goes back into its
    /// cache slot (shared with every copy of the surface), with what the use did to it
    /// (a tree built on demand, a face containment computed); any other cache is
    /// dropped.
    pub fn release(self) {
        if self.kept {
            Surface::store_trim_cache(self.cache);
        }
    }

    fn discard(self) {
        if self.kept {
            self.cache.base().surface().delete_trim_cache();
        }
    }
}

/// `smsurf_GetSurfaceCache(pFace->GetSurface())` (through
/// `SmCacheMgrTSrf::CacheMakeOrValidate`): the trimmed surface cache of face `f`'s
/// surface, else its plain surface cache wrapped as one. Like upstream's, the trimmed
/// cache is an object of the surface ([`Surface::take_trim_cache`]), made by the first
/// lookup and reused by every later one:
/// - a cache the surface already has is reused as it is (whether or not it was built
///   with the face), unless its face was modified (`m_bFaceWasModified`) and the
///   face's B-rep is not being edited, when it is deleted and made again;
/// - a new cache is built with the face ([`make_trim_srf_cache_with_face`]; this creates
///   the face's UV trim curves) unless the surface's owner is cleared
///   ([`Brep::is_surface_owner_cleared`], inside `CreateUVTrimCurve(s)`): the surface
///   then has no face upstream, so the cache is built standalone
///   ([`make_trim_srf_cache`]) and makes no UV trim curves; either way it is kept;
/// - a lookup while the cache is in use (taken out of the slot by an enclosing lookup,
///   upstream the same object, e.g. during its construction) gets a cache built the
///   same way that is not kept.
///
/// When no trimmed cache can be made, the surface cache is built fresh and not kept
/// ([`FaceSurfaceCache::trimmed`] is false). The caller ends the use with
/// [`FaceSurfaceCache::release`].
///
/// # Errors
///
/// `SM_ERR_NULL_POINTER` for a face without surface; those of the surface cache build
/// when neither cache can be made; [`SolidError::Unported`],
/// [`SolidError::InvalidInput`] and [`SolidError::NotFound`] from the trimmed cache
/// build.
pub fn face_surface_cache(k: &Kernel, b: &mut Brep, f: FaceId) -> Result<FaceSurfaceCache> {
    // the cache copies the surface; the face's B-rep is changed while it is built
    let surface = b
        .face(f)?
        .surface
        .as_ref()
        .ok_or_else(|| SolidError::query(OP_CACHE_FACE, QueryFailure::FaceWithoutSurface))?
        .clone_for_evaluation()?;
    // `GetFace()` is NULL while the owner is cleared
    let cleared = b.is_surface_owner_cleared(f);
    surface_cache_of_face(k, b, f, &surface, cleared)
}

/// [`face_surface_cache`] where it reuses the trimmed cache face `f`'s surface keeps as it
/// is, which writes nothing to `b`: that cache, taken out of the slot as
/// [`face_surface_cache`] takes it (the same steps: its surface adopts the face surface's
/// owner, `kept`), else `None` with the slot untouched (no cache kept, one in use, or one
/// the lookup deletes and makes again: a face modified while the B-rep is not edited).
/// Not upstream: lets a query on a B-rep lent copy on write
/// ([`crate::topology::BrepEdit`]) ask for the write only where the lookup makes one.
///
/// # Errors
///
/// `SM_ERR_NULL_POINTER` for a face without surface (as [`face_surface_cache`]); those of
/// the surface copies.
pub fn stored_face_surface_cache(b: &Brep, f: FaceId) -> Result<Option<FaceSurfaceCache>> {
    let face_surface = b
        .face(f)?
        .surface
        .as_ref()
        .ok_or_else(|| SolidError::query(OP_CACHE_FACE, QueryFailure::FaceWithoutSurface))?;
    let cleared = b.is_surface_owner_cleared(f);
    let editing = b.editing_enabled();
    // `surface_cache_of_face`'s test for reusing the stored cache as it is
    if !face_surface
        .stored_trim_cache_is(|cache| !(cache.base().face_was_modified && !cleared && !editing))
    {
        return Ok(None);
    }
    // from here `surface_cache_of_face`'s steps for a stored cache it reuses
    let surface = face_surface.clone_for_evaluation()?;
    let mut standalone = surface.clone_for_evaluation()?;
    if cleared {
        let _ = standalone.set_owner(None::<crate::geom::object::ObjectRef>);
    }
    let TrimCacheSlot::Stored(mut cache) = surface.take_trim_cache() else {
        return Ok(None);
    };
    cache
        .base_mut()
        .surface_mut()
        .adopt_owner_of(if cleared { &standalone } else { &surface });
    Ok(Some(FaceSurfaceCache {
        cache: *cache,
        trimmed: true,
        kept: true,
    }))
}

/// [`face_surface_cache`] of `surface`, a surface whose owner is face `f`: the face's
/// own surface, or a copy of it that kept the face as owner (an offset's extended
/// surface). The cache kept is `surface`'s own (its cache slot, shared with its
/// evaluation copies), as upstream keys it by the surface object; the face's surface
/// owner being cleared only matters when `surface` is that surface.
///
/// # Errors
///
/// Those of [`face_surface_cache`].
pub fn owned_surface_cache(
    k: &Kernel,
    b: &mut Brep,
    f: FaceId,
    surface: &Surface,
) -> Result<FaceSurfaceCache> {
    let cleared = b.is_surface_owner_cleared(f)
        && b.face(f)?
            .surface
            .as_ref()
            .is_some_and(|fs| fs.shares_cache_slot_with(surface));
    surface_cache_of_face(k, b, f, surface, cleared)
}

/// The cache a numerical solve on `surface` (owned by face `f`, owner key `owner`)
/// gets through `smsurf_GetSurfaceCache` / `GetTree`: the surface's trimmed cache
/// ([`owned_surface_cache`]: the one it keeps, else one made with the face and kept),
/// its tree built with the face as `GetTree` builds it ([`face_cache_tree`]), handed
/// out as a copy in the solve's handle space (`map`, with the solve's surface `handle`)
/// while the kept cache goes back to the surface. `None` when no trimmed cache could be made (the caller builds
/// the plain surface cache, as upstream falls back to it).
///
/// # Errors
///
/// Those of [`owned_surface_cache`], of the tree build and of `map`.
pub fn solve_surface_cache_of_face<O: Copy + PartialEq>(
    k: &Kernel,
    b: &mut Brep,
    f: FaceId,
    owner: crate::geom::object::ObjectRef,
    surface: &Surface,
    handle: Option<O>,
    map: impl Fn(EntityRef) -> Result<O>,
) -> Result<Option<SurfaceCache<O>>> {
    read_surface_cache_of_face(k, b, f, owner, surface, true, |cache| {
        map_solve_cache(cache.base(), handle, map)
    })
}

/// The tree the trimmed cache of face `f`'s own surface keeps, bound to the face and
/// handed out as a copy in a solve's handle space (`map`, with the solve's surface
/// `handle`), when that tree is built and [`face_cache_tree`] would not build it again.
/// `None` otherwise (no trimmed cache, or no usable tree yet): the caller builds its own.
/// The lookup makes the kept cache when the surface has none, as
/// [`owned_surface_cache`] does.
///
/// # Errors
///
/// Those of [`owned_surface_cache`], of the face binding and of `map`.
pub(crate) fn kept_face_tree<O: Copy + PartialEq>(
    k: &Kernel,
    b: &mut Brep,
    f: FaceId,
    handle: O,
    map: impl Fn(EntityRef) -> Result<O>,
) -> Result<Option<SurfaceCache<O>>> {
    let Some(surface) = b.face(f)?.surface.as_ref() else {
        return Ok(None);
    };
    let Some(owner) = surface.face()? else {
        return Ok(None);
    };
    let surface = surface.clone_for_evaluation()?;
    let mut lease = owned_surface_cache(k, b, f, &surface)?;
    if !lease.trimmed || tree_needs_build(lease.cache.base())? {
        lease.release();
        return Ok(None);
    }
    let read = (|| {
        let tolerance = BrepCacheFace { b: &mut *b, f }.zone_tol_3d(k, EntityRef::Face(f))?;
        lease
            .cache
            .bind_face(owner, EntityRef::Face(f), tolerance)?;
        map_solve_cache(lease.cache.base(), Some(handle), map)
    })();
    lease.release();
    read.map(Some)
}

fn map_solve_cache<O: Copy + PartialEq>(
    base: &SurfaceCache<EntityRef>,
    handle: Option<O>,
    map: impl Fn(EntityRef) -> Result<O>,
) -> Result<SurfaceCache<O>> {
    let mut copy = base.map_handles_with_surface(&map, |entity| {
        // The kept tree uses the face's entity for its own surface. The
        // solver names the surface and its owning face separately.
        if Some(entity) == base.surface_handle() {
            Ok(handle)
        } else {
            map(entity).map(Some)
        }
    })?;
    copy.set_surface_handle(handle);
    Ok(copy)
}

/// [`solve_surface_cache_of_face`] without the solve's `GetTree`, for a reader of the
/// cache's state bits only (`GlobalPointSolve`'s fast-drop face test): the state of the
/// surface's trimmed cache as `smsurf_GetSurfaceCache` hands it out, read in place as the
/// copy in the solve's handle space (`map`) would read it
/// ([`TrimSrfCache::mapped_state`]). A kept cache is read as it is; a new one has its
/// tree only when its factory builds it (not during a Boolean operation). Upstream also
/// reuses a cache an earlier call built, with the built tree's bits; the port keeps no
/// record of that.
/// Deviation: a cache left without tree gets the face's missing UV trim curves made
/// now, which upstream's classification makes when it first needs them.
///
/// # Errors
///
/// As [`solve_surface_cache_of_face`].
pub fn surface_cache_state_of_face<O: Copy + PartialEq>(
    k: &Kernel,
    b: &mut Brep,
    f: FaceId,
    owner: crate::geom::object::ObjectRef,
    surface: &Surface,
    map: impl Fn(EntityRef) -> O,
) -> Result<Option<SurfaceCacheState<O>>> {
    read_surface_cache_of_face(k, b, f, owner, surface, false, |cache| {
        cache.mapped_state(map)
    })
}

/// [`owned_surface_cache`] of face `f`'s `surface`, bound to the face, with its tree
/// built when `get_tree` (else the face's missing UV trim curves made), read by `read`
/// before the kept cache goes back to the surface. `None` when no trimmed cache could be
/// made.
fn read_surface_cache_of_face<T>(
    k: &Kernel,
    b: &mut Brep,
    f: FaceId,
    owner: crate::geom::object::ObjectRef,
    surface: &Surface,
    get_tree: bool,
    read: impl FnOnce(&TrimSrfCache<EntityRef>) -> Result<T>,
) -> Result<Option<T>> {
    let mut lease = owned_surface_cache(k, b, f, surface)?;
    if !lease.trimmed {
        return Ok(None);
    }
    let built = (|| {
        let tolerance = BrepCacheFace { b: &mut *b, f }.zone_tol_3d(k, EntityRef::Face(f))?;
        lease
            .cache
            .bind_face(owner, EntityRef::Face(f), tolerance)?;
        if get_tree {
            face_cache_tree(k, b, f, &mut lease.cache)?;
        } else if lease.cache.base().tree().is_none() {
            // The state reader's face classifications are read-only
            // (`PreparedFaceQueries`), so the UV trim curves upstream's classification
            // makes on the face (`GetOrCreateUVTrimCurve`) are made here, as the tree
            // build makes them; the tree and its state bits wait for `GetTree`.
            let mut face = BrepCacheFace { b: &mut *b, f };
            let created = face.create_uv_trim_curves(k);
            // Creation may raise the owning face's tolerance even on an error.
            let refreshed = face
                .zone_tol_3d(k, EntityRef::Face(f))
                .map(|tol| lease.cache.base_mut().set_owner_zone_tol_3d(tol));
            created?;
            refreshed?;
        }
        Ok(())
    })();
    if let Err(error) = built {
        // A failed build can leave an allocated tree with unfinished nodes.
        // Drop the lease instead of publishing any part of that build.
        lease.discard();
        return Err(error);
    }
    let result = read(&lease.cache);
    lease.release();
    result.map(Some)
}

fn surface_cache_of_face(
    k: &Kernel,
    b: &mut Brep,
    f: FaceId,
    surface: &Surface,
    cleared: bool,
) -> Result<FaceSurfaceCache> {
    let mut standalone = surface.clone_for_evaluation()?;
    if cleared {
        let _ = standalone.set_owner(None::<crate::geom::object::ObjectRef>);
    }
    let handle = Some(EntityRef::Face(f));
    match surface.take_trim_cache() {
        TrimCacheSlot::Stored(mut cache) => {
            // the cache's surface is the face's surface: its owner as it is now
            cache.base_mut().surface_mut().adopt_owner_of(if cleared {
                &standalone
            } else {
                surface
            });
            // If the face was modified and Brep editing is no longer enabled
            // then delete the old cache and create a new one.
            if !(cache.base().face_was_modified && !cleared && !b.editing_enabled()) {
                // the Face was not modified or m_bEditingEnabled == TRUE,
                // then use the old cache
                return Ok(FaceSurfaceCache {
                    cache: *cache,
                    trimmed: true,
                    kept: true,
                });
            }
            surface.delete_trim_cache();
        }
        TrimCacheSlot::CheckedOut => {
            // the enclosing lookup's cache: build one the same way, not kept
            let built = if cleared {
                get_trim_surface_cache(k, &standalone, handle)
            } else {
                get_surface_cache_with_face(k, surface, handle, &mut BrepCacheFace { b, f })
            }?;
            let trimmed = built.base().trimmed_dispatch;
            return Ok(FaceSurfaceCache {
                cache: built,
                trimmed,
                kept: false,
            });
        }
        TrimCacheSlot::Empty => {}
    }

    // next create a new SmTrimSrfCache and store it with the surface (before its tree
    // is built: lookups during the build find it in use)
    surface.check_out_trim_cache();
    let built = if cleared {
        make_trim_srf_cache(k, &standalone, handle)
    } else {
        make_trim_srf_cache_with_face(k, surface, handle, &mut BrepCacheFace { b, f })
    };
    match built {
        Ok(cache) => Ok(FaceSurfaceCache {
            cache,
            trimmed: true,
            kept: true,
        }),
        Err(e) => {
            // when construction failed - the cache is deleted
            surface.delete_trim_cache();
            match e {
                SolidError::Unported { .. }
                | SolidError::Cancelled { .. }
                | SolidError::OutOfFuel { .. }
                | SolidError::InvalidInput { .. }
                | SolidError::PortInvariant { .. }
                | SolidError::NotFound { .. } => Err(e),
                // else - get or make SurfaceCache
                _ => Ok(FaceSurfaceCache {
                    cache: TrimSrfCache::from_base(make_surface_cache(
                        k,
                        if cleared { &standalone } else { surface },
                        handle,
                    )?),
                    trimmed: false,
                    kept: false,
                }),
            }
        }
    }
}

/// [`face_surface_cache`] for a caller that only needs its side effects on the face
/// (the UV trim curves a new cache creates) and the cache kept on the surface.
///
/// # Errors
///
/// Those of [`face_surface_cache`].
pub fn note_face_surface_cache(k: &Kernel, b: &mut Brep, f: FaceId) -> Result<()> {
    face_surface_cache(k, b, f).map(FaceSurfaceCache::release)
}

/// `SmSurfaceCache::GetTree` of a face surface's trimmed cache: builds the tree with the
/// face when there is none, or when the surface belongs to a face whose boundary is
/// not in the tree yet and no build is under way.
///
/// # Errors
///
/// Those of [`TrimSrfCache::build_tree_with_face`].
pub fn face_cache_tree(
    k: &Kernel,
    b: &mut Brep,
    f: FaceId,
    cache: &mut TrimSrfCache<EntityRef>,
) -> Result<()> {
    if tree_needs_build(cache.base())? {
        cache.build_tree_with_face(k, &mut BrepCacheFace { b, f })?;
    }
    Ok(())
}

/// Whether [`face_cache_tree`] builds the tree of `base`: it has none, or its surface
/// belongs to a face whose boundary is not in the tree yet and no build is under way.
fn tree_needs_build(base: &SurfaceCache<EntityRef>) -> Result<bool> {
    Ok(base.tree().is_none()
        || (!base.have_t_surface_cache
            && base.surface().face()?.is_some()
            && base.face_containment_done != FaceContainment::UnderConstruction))
}

// ---- co-ported topology access ----------------------------------------------------------

/// `SmFace::GetVertices(SmTArray&, NULL, bTgtLoopsOnly, pOptTgtLoops)`
/// ([`crate::topology::face::p4::vertices`] without attribute filter): the vertices of the loop uses of the upward face use
/// selected as [`eu1::faceuse_loopuses`] selects them ([`loopuse::vertices`]: the vertex
/// of a vertex loop use, else the distinct start vertices of its edge uses in CCW
/// order), appended (a vertex shared by two loops is listed twice). None without face
/// use.
///
/// # Errors
///
/// Those of [`eu1::faceuse_loopuses`] and [`loopuse::vertices`];
/// [`SolidError::InvalidInput`] for a vertex use without vertex (upstream dereferences
/// it).
pub fn face_vertices(
    b: &Brep,
    f: FaceId,
    tgt_loops_only: bool,
    tgt_loops: Option<&[LoopId]>,
) -> Result<Vec<VertexId>> {
    crate::topology::face::p4::vertices(b, f, None, tgt_loops_only, tgt_loops)
}

/// A copy of `surface` with out-of-bounds evaluation enabled, when it is an
/// `SmBSplineSurface` (B-spline, plane, surface of revolution) without it; `None`
/// when nothing changes (`SmTemporaryChangeValue` on `GetOutOfBoundsEnabled()`).
fn with_out_of_bounds_enabled(surface: &Surface) -> Result<Option<Surface>> {
    let enabled = match surface.kind() {
        SurfaceKind::BSpline(s) => s.is_out_of_bounds_enabled(),
        SurfaceKind::ProceduralBlend(pb) => {
            let s = pb.net();
            s.is_out_of_bounds_enabled()
        }
        SurfaceKind::BallPatch(bp) => {
            let s = bp.net();
            s.is_out_of_bounds_enabled()
        }
        SurfaceKind::Plane(p) => p.base().is_out_of_bounds_enabled(),
        SurfaceKind::Cone(s) => s.rev().base().is_out_of_bounds_enabled(),
        SurfaceKind::Sphere(s) => s.base().base().is_out_of_bounds_enabled(),
        SurfaceKind::Torus(s) => s.base().base().is_out_of_bounds_enabled(),
        SurfaceKind::SurfOfRevolution(s) => s.base().is_out_of_bounds_enabled(),
        SurfaceKind::SurfOfExtrusion(s) => s.base().is_out_of_bounds_enabled(),
        SurfaceKind::OffsetSurface(_)
        | SurfaceKind::CurveBounded(_)
        | SurfaceKind::Step(_)
        | SurfaceKind::SrfInVolume(_) => {
            return Ok(None);
        }
    };
    if enabled {
        return Ok(None);
    }
    let mut copy = surface.clone_for_evaluation()?;
    match copy.kind_mut() {
        SurfaceKind::BSpline(s) => *s.out_of_bounds_enabled_mut() = true,
        SurfaceKind::ProceduralBlend(pb) => {
            let s = pb.net_mut();
            *s.out_of_bounds_enabled_mut() = true;
        }
        SurfaceKind::BallPatch(bp) => {
            let s = bp.net_mut();
            *s.out_of_bounds_enabled_mut() = true;
        }
        SurfaceKind::Plane(p) => *p.out_of_bounds_enabled_mut() = true,
        SurfaceKind::Cone(s) => *s.rev.base_mut().out_of_bounds_enabled_mut() = true,
        SurfaceKind::Sphere(s) => *s.base.base_mut().out_of_bounds_enabled_mut() = true,
        SurfaceKind::Torus(s) => *s.base.base_mut().out_of_bounds_enabled_mut() = true,
        SurfaceKind::SurfOfRevolution(s) => *s.base_mut().out_of_bounds_enabled_mut() = true,
        SurfaceKind::SurfOfExtrusion(s) => *s.base_mut().out_of_bounds_enabled_mut() = true,
        SurfaceKind::OffsetSurface(_)
        | SurfaceKind::CurveBounded(_)
        | SurfaceKind::Step(_)
        | SurfaceKind::SrfInVolume(_) => {}
    }
    Ok(Some(copy))
}

// ---- SmFace::PointClassify --------------------------------------------------------------

/// The optional arguments of [`point_classify`]; [`Default`] gives upstream's
/// defaults for the defaulted ones (`bTgtLoopsOnly = FALSE`, `pOptTgtLoops = NULL`,
/// `bUVSpaceOkay = TRUE`) and `0` / `false` for the others.
#[derive(Debug)]
#[allow(clippy::struct_excessive_bools)] // upstream's SmBoolean arguments
pub struct PointClassifyOptions<'a> {
    /// `sSrcZoneTol3d` (`NotUsed` upstream).
    pub src_zone_tol_3d: f64,
    /// `bDoBoundaryIntersections` (`NotUsed` upstream).
    pub do_boundary_intersections: bool,
    /// `bUseUVClassification` (no longer used: both of its branches return
    /// `SM_ERR`).
    pub use_uv_classification: bool,
    /// `bTgtLoopsOnly`: only classify against [`PointClassifyOptions::tgt_loops`]
    /// (default `false`: all loops of the face).
    pub tgt_loops_only: bool,
    /// `pOptTgtLoops`: with `tgt_loops_only`, the loops to classify against (`None` or
    /// empty: the outer loop).
    pub tgt_loops: Option<&'a [LoopId]>,
    /// `bUVSpaceOkay` (`NotUsed` upstream; upstream default `TRUE`).
    pub uv_space_okay: bool,
    /// The face surface's trimmed surface cache
    /// (`SmCacheMgr::GetObjectCache(SM_OC_TRIMSRF, GetSurface())`), `None` when the
    /// surface has none.
    pub trim_cache: Option<&'a mut TrimSrfCache<EntityRef>>,
}

impl Default for PointClassifyOptions<'_> {
    fn default() -> Self {
        Self {
            src_zone_tol_3d: 0.0,
            do_boundary_intersections: false,
            use_uv_classification: false,
            tgt_loops_only: false,
            tgt_loops: None,
            uv_space_okay: true,
            trim_cache: None,
        }
    }
}

/// `SmFace::PointClassify`: classifies the parameter point `uv` of face `f` into `pc`:
/// [`PointClassType::Face`] with the face when inside, [`PointClassType::Edge`] /
/// [`PointClassType::Vertex`] with the edge (and its parameter) or vertex when on the
/// boundary, [`PointClassType::Unknown`] when outside (a point outside the face's UV
/// domain, outside the outer loop or inside an inner loop). The face surface's
/// trimmed surface cache answers first when it is up to date; then the point's
/// surface position is tested against every face vertex (within the larger of the
/// face, vertex and `pc` tolerances), then the point against every loop
/// (`query::loop::contains_uv_point`). With `tgt_loops_only`, only the
/// selected loops (and their vertices) are used. `pc` keeps its other members; its
/// tolerance (`GetTolerance`) enters the vertex and loop tolerances.
///
/// # Errors
///
/// A query failure at the face with status `SM_ERR` when the point is neither outside
/// nor inside nor on the checked loops (a loop that cannot classify it, or only inner
/// loops checked without the point being outside all of them); `SM_ERR_NULL_POINTER` for a face
/// without surface; those of the trimmed surface cache search, of [`face_vertices`]
/// and `query::loop::contains_uv_point`; [`SolidError::InvalidInput`] for an
/// on-boundary edge without curve.
pub fn point_classify(
    k: &Kernel,
    b: &mut Brep,
    f: FaceId,
    uv: Point2,
    pc: &mut PointClassification<EntityRef>,
    opts: PointClassifyOptions<'_>,
) -> Result<()> {
    point_classify_with_topology(
        k,
        &mut QueryTopology::Mutable(b.into()),
        f,
        uv,
        pc,
        opts,
        None,
        None,
        None,
        None,
    )
}

/// Classify `uv` against face `f` without mutating its prepared topology.
///
/// Uses the same algorithm, tolerances, options and lazy traversal order as
/// [`point_classify`]. All UV trims actually needed by the traversal must already
/// exist (on the edge use or its mate). Early domain, cache and vertex exits do not
/// require trims. An up-to-date trim cache may be read when its tree already exists.
///
/// # Errors
///
/// Those of [`point_classify`], plus [`SolidError::Unported`] if a visited edge use
/// needs a UV trim created or an applicable trim cache needs its tree built.
pub fn point_classify_prepared(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    uv: Point2,
    pc: &mut PointClassification<EntityRef>,
    opts: PointClassifyOptions<'_>,
) -> Result<()> {
    point_classify_with_topology(
        k,
        &mut QueryTopology::Prepared(b),
        f,
        uv,
        pc,
        opts,
        None,
        None,
        None,
        None,
    )
}

/// [`point_classify_prepared`] with the face's `index` ([`point_classify_by_index`]).
///
/// # Errors
///
/// Those of [`point_classify_prepared`].
pub(crate) fn point_classify_prepared_by_index(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    uv: Point2,
    pc: &mut PointClassification<EntityRef>,
    opts: PointClassifyOptions<'_>,
    index: Option<&FaceClassifyIndex>,
) -> Result<()> {
    point_classify_with_topology(
        k,
        &mut QueryTopology::Prepared(b),
        f,
        uv,
        pc,
        opts,
        None,
        None,
        None,
        index,
    )
}

/// Which of two faces each point of `uvs` lies in, worked out beside each other
/// ([`crate::beside::work_beside`]): 1 for inside the first, 2 for inside the second and not the
/// first, 0 for neither, as `ClassifyParamOnFaces` asks them in turn, by the faces' `indices`
/// where they have one. The B-rep is only read. `None` where the caller classifies the points
/// itself: where nothing is worked out beside, or where a point fails, as one that needs a trim
/// made does. A repair on one point can affect how a later one is classified, so the caller
/// then takes all of them, in order.
///
/// # Errors
///
/// [`SolidError::Cancelled`] for a cancelled kernel.
pub(crate) fn points_on_faces_beside(
    k: &Kernel,
    b: &Brep,
    faces: [FaceId; 2],
    uvs: &[Point2],
    tolerance: f64,
    indices: [Option<&FaceClassifyIndex>; 2],
) -> Result<Option<Vec<i32>>> {
    let ([first, second], [first_index, second_index]) = (faces, indices);
    let classified = crate::beside::work_beside(k, uvs.len(), |wk, i| -> Result<i32> {
        let &uv = uvs
            .get(i)
            .ok_or_else(|| SolidError::invalid_input(OP_CLASSIFY, "missing split point"))?;
        wk.work_counters.add_split_face_classification();
        for (face, side, index) in [(first, 1, first_index), (second, 2, second_index)] {
            let mut pc = PointClassification::new(tolerance);
            let options = PointClassifyOptions {
                src_zone_tol_3d: tolerance,
                do_boundary_intersections: true,
                use_uv_classification: true,
                ..PointClassifyOptions::default()
            };
            wk.work_counters.add_split_child_classification();
            point_classify_prepared_by_index(wk, b, face, uv, &mut pc, options, index)?;
            if pc.point_class() == PointClassType::Face {
                return Ok(side);
            }
        }
        Ok(0)
    });
    let Some(classified) = classified else {
        return Ok(None);
    };
    if classified.iter().any(|(side, _)| side.is_err()) {
        k.check_cancelled("classify split points")?;
        return Ok(None);
    }
    let mut sides = Vec::with_capacity(uvs.len());
    for (side, counted) in classified {
        k.work_counters.add_counted(&counted);
        sides.push(side?);
    }
    Ok(Some(sides))
}

pub(crate) fn point_classify_requested(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    uv: Point2,
    pc: &mut PointClassification<EntityRef>,
    opts: PointClassifyOptions<'_>,
    preparation: &crate::query::brep::RayPreparation,
) -> Result<()> {
    point_classify_with_topology(
        k,
        &mut QueryTopology::Requested(b, preparation),
        f,
        uv,
        pc,
        opts,
        None,
        None,
        None,
        None,
    )
}

pub(crate) fn point_classify_live(
    k: &Kernel,
    b: crate::topology::BrepEdit<'_>,
    f: FaceId,
    uv: Point2,
    pc: &mut PointClassification<EntityRef>,
    opts: PointClassifyOptions<'_>,
    cache: Option<&SurfaceCache<crate::topology::brep_cache::CacheObject>>,
) -> Result<()> {
    point_classify_live_cached(k, b, f, uv, pc, opts, cache, None, None)
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn point_classify_live_cached(
    k: &Kernel,
    b: crate::topology::BrepEdit<'_>,
    f: FaceId,
    uv: Point2,
    pc: &mut PointClassification<EntityRef>,
    opts: PointClassifyOptions<'_>,
    cache: Option<&SurfaceCache<crate::topology::brep_cache::CacheObject>>,
    point_cache: Option<&FacePointCache>,
    index: Option<&FaceClassifyIndex>,
) -> Result<()> {
    let (vtx_idx, loop_idx) = match point_cache {
        Some(c) => (Some(&c.vertex_index), Some(&c.loop_index)),
        None => (None, None),
    };
    point_classify_with_topology(
        k,
        &mut QueryTopology::Mutable(b),
        f,
        uv,
        pc,
        opts,
        cache,
        vtx_idx,
        loop_idx,
        index,
    )
}

/// One immutable spatial bucket of face vertices in ascending `face_vertices` order.
struct VertexBucket {
    vertices: Vec<VertexId>,
    points: Vec<Point3>,
    search: SpatialIndex,
}

impl VertexBucket {
    fn new(vertices: Vec<VertexId>, points: Vec<Point3>) -> Self {
        let search = SpatialIndex::new(
            points
                .iter()
                .copied()
                .map(|p| Some(Extent3d::from_point(p))),
        );
        Self {
            vertices,
            points,
            search,
        }
    }
}

/// The vertices of a face in [`face_vertices`] order (all loops) with a box search
/// over their points, for a run of [`point_classify_indexed`] calls on a face whose
/// topology does not change between them (the fork's `SmFaceVertexIndex`, #431).
///
/// Validated by [`FaceTopologyStamps`]: while fresh, a box-search miss provably rules out
/// every face vertex without falling back to a full linear scan. Supports incremental
/// loop-vertex append via logarithmic Bentley-Saxe buckets (`O(N log N)` total work across
/// `N` appends) while preserving exact [`face_vertices`] hit order.
pub(crate) struct FaceVertexIndex {
    face: FaceId,
    buckets: Vec<VertexBucket>,
    tail_vertices: Vec<VertexId>,
    tail_points: Vec<Point3>,
    max_vertex_tol: f64,
    all_tols_finite: bool,
    faceuse: Option<FaceuseId>,
    stamps: FaceTopologyStamps,
}

impl FaceVertexIndex {
    /// Flush threshold for the linear append tail before merging into logarithmic buckets.
    const TAIL_FLUSH_LEN: usize = 64;

    /// The index of face `f`'s vertices; `None` when they cannot be listed (the
    /// classification then lists them itself, and fails as it would).
    pub(crate) fn new(b: &Brep, f: FaceId) -> Option<Self> {
        Self::of_loops(b, f, false)
    }

    /// [`FaceVertexIndex::new`] of all loops, or of the outer loop alone.
    fn of_loops(b: &Brep, f: FaceId, outer_only: bool) -> Option<Self> {
        let vertices = face_vertices(b, f, outer_only, None).ok()?;
        let mut points = Vec::new();
        let mut max_vertex_tol = 0.0_f64;
        let mut all_tols_finite = true;
        for &v in &vertices {
            let vertex = b.vertex(v).ok()?;
            points.push(vertex.point);
            if vertex.tolerance.is_finite() && vertex.tolerance >= 0.0 {
                max_vertex_tol = max_vertex_tol.max(vertex.tolerance);
            } else {
                all_tols_finite = false;
            }
        }
        let mut buckets = Vec::new();
        if !vertices.is_empty() {
            buckets.push(VertexBucket::new(vertices, points));
        }
        Some(Self {
            face: f,
            buckets,
            tail_vertices: Vec::new(),
            tail_points: Vec::new(),
            max_vertex_tol,
            all_tols_finite,
            faceuse: b.face(f).ok()?.faceuse,
            stamps: b.face_topology_stamps(),
        })
    }

    /// Whether the B-rep's loop/edge/vertex arenas are untouched since this index was built
    /// or last synced, and the face still has the face use the vertices were listed from. A
    /// write to face records alone (a surface's owner cleared for a classification and put
    /// back) moves no vertex of the face.
    #[must_use]
    pub(crate) fn is_fresh(&self, b: &Brep) -> bool {
        self.stamps.matches_boundary(b)
            && b.face(self.face).is_ok_and(|f| f.faceuse == self.faceuse)
    }

    /// Advances the cached write stamps after caller-verified edits that left this face's
    /// vertices, points, and tolerances untouched.
    pub(crate) fn advance_stamps(&mut self, b: &Brep) {
        self.stamps = b.face_topology_stamps();
    }

    /// Appends the vertices of newly added loop use `lu` (in `loopuse::vertices` order,
    /// matching `face_vertices`), flushing the bounded linear tail into binary-merged
    /// logarithmic buckets so `N` appends take `O(N log N)` total work without re-fetching
    /// earlier vertices.
    pub(crate) fn append_loopuse_vertices(&mut self, b: &Brep, lu: LoopuseId) -> Option<()> {
        let new_verts = loopuse::vertices(b, lu, None).ok()?;
        for v in new_verts {
            let v = v?;
            let vertex = b.vertex(v).ok()?;
            if vertex.tolerance.is_finite() && vertex.tolerance >= 0.0 {
                self.max_vertex_tol = self.max_vertex_tol.max(vertex.tolerance);
            } else {
                self.all_tols_finite = false;
            }
            self.tail_vertices.push(v);
            self.tail_points.push(vertex.point);
        }
        if self.tail_vertices.len() >= Self::TAIL_FLUSH_LEN {
            let verts = core::mem::take(&mut self.tail_vertices);
            let pts = core::mem::take(&mut self.tail_points);
            self.buckets.push(VertexBucket::new(verts, pts));
            while self.buckets.len() >= 2 {
                let should_merge = match (
                    self.buckets
                        .len()
                        .checked_sub(2)
                        .and_then(|i| self.buckets.get(i)),
                    self.buckets.last(),
                ) {
                    (Some(prev), Some(last)) => {
                        prev.vertices.len() < last.vertices.len().saturating_mul(2)
                    }
                    _ => false,
                };
                if !should_merge {
                    break;
                }
                if let (Some(mut last), Some(mut prev)) = (self.buckets.pop(), self.buckets.pop()) {
                    prev.vertices.append(&mut last.vertices);
                    prev.points.append(&mut last.points);
                    let merged = VertexBucket::new(prev.vertices, prev.points);
                    self.buckets.push(merged);
                }
            }
        }
        self.stamps = b.face_topology_stamps();
        Some(())
    }

    /// The vertices a box search finds within `pad` of `p`, plus any unindexed tail
    /// vertices, in [`face_vertices`] order (all of them when `p` or `pad` is not finite).
    fn near(&self, p: Point3, pad: f64) -> Vec<VertexId> {
        let mut out = Vec::new();
        for bucket in &self.buckets {
            out.extend(
                bucket
                    .search
                    .near_point(p, pad)
                    .into_iter()
                    .filter_map(|i| bucket.vertices.get(i).copied()),
            );
        }
        out.extend_from_slice(&self.tail_vertices);
        out
    }
}

/// Call-local spatial & coordinate-bound cache for repeated point classifications on one
/// face (not upstream).
pub(crate) struct FacePointCache {
    face: FaceId,
    face_tolerance: f64,
    uv_domain: Extent2d,
    coords_ok: bool,
    vertex_index: FaceVertexIndex,
    loop_index: FaceLoopIndex,
}

impl FacePointCache {
    /// Builds a fresh cache for `face`. When `check_coords` is true, validates
    /// `check_face_coordinates` first so any HANG-29 error propagates in exact original order.
    pub(crate) fn new(
        k: &Kernel,
        b: &Brep,
        face: FaceId,
        check_coords: bool,
        operation: &'static str,
    ) -> Result<Option<Self>> {
        if check_coords {
            crate::query::face::p3::check_face_coordinates(k, b, face, operation)?;
        }
        let Ok(face_rec) = b.face(face) else {
            return Ok(None);
        };
        let (Some(vertex_index), Some(loop_index)) = (
            FaceVertexIndex::new(b, face),
            FaceLoopIndex::new(k, b, face),
        ) else {
            return Ok(None);
        };
        Ok(Some(Self {
            face,
            face_tolerance: face_rec.tolerance,
            uv_domain: face_rec.uv_domain,
            coords_ok: check_coords,
            vertex_index,
            loop_index,
        }))
    }

    /// The face it was built for.
    #[must_use]
    pub(crate) const fn face(&self) -> FaceId {
        self.face
    }

    #[must_use]
    pub(crate) fn is_fresh(&self, b: &Brep) -> bool {
        self.vertex_index.is_fresh(b) && self.loop_index.is_fresh(b)
    }

    /// Whether the coordinates checked when this cache was built are the face's still: nothing
    /// of the B-rep's faces, loops, edges and vertices was written since.
    #[must_use]
    pub(crate) fn coords_verified_fresh(&self, b: &Brep) -> bool {
        self.coords_ok && self.vertex_index.stamps.matches_all(b)
    }

    /// [`Self::coords_verified_fresh`] for the face's vertices and edges alone: its surface is
    /// to be checked again, since face records may have been written.
    #[must_use]
    pub(crate) fn boundary_coords_verified(&self, b: &Brep) -> bool {
        self.coords_ok && self.is_fresh(b)
    }

    /// Incrementally updates this cache after a caller (such as `create_faces_with_curves`)
    /// appended one disjoint new inner loop onto `self.face` without modifying pre-existing
    /// loops, vertices, edges, trims, or surface geometry. Returns `false` if any invariant
    /// does not hold (the caller must then drop this cache and rebuild lazily on next use).
    pub(crate) fn sync_after_disjoint_loop_append(
        &mut self,
        k: &Kernel,
        b: &Brep,
        operation: &'static str,
    ) -> bool {
        let Ok(face_rec) = b.face(self.face) else {
            return false;
        };
        if face_rec.tolerance.to_bits() != self.face_tolerance.to_bits()
            || face_rec.uv_domain != self.uv_domain
            || !self.loop_index.all_have_trims()
        {
            return false;
        }
        let Ok(Some(up_fu)) = fp2::upward_faceuse(b, self.face) else {
            return false;
        };
        let Ok(fu_rec) = b.faceuse(up_fu) else {
            return false;
        };
        let prev_lus = self.loop_index.loopuses();
        if fu_rec.loopuses.len() != prev_lus.len() + 1 || !fu_rec.loopuses.starts_with(prev_lus) {
            return false;
        }
        let Some(&new_lu) = fu_rec.loopuses.last() else {
            return false;
        };
        if self.coords_ok
            && crate::query::face::p3::check_loopuse_coordinates(k, b, new_lu, operation).is_err()
        {
            return false;
        }
        self.vertex_index
            .append_loopuse_vertices(b, new_lu)
            .is_some()
            && self.loop_index.append_inner_loopuse(k, b, new_lu).is_some()
    }

    /// Advances write stamps for an untouched face after an edit on a different face that
    /// created only disjoint entities. Returns `false` if this face's tolerance, domain, or
    /// loop-use list changed.
    pub(crate) fn advance_stamps_for_untouched_face(&mut self, b: &Brep) -> bool {
        let Ok(face_rec) = b.face(self.face) else {
            return false;
        };
        if face_rec.tolerance.to_bits() != self.face_tolerance.to_bits()
            || face_rec.uv_domain != self.uv_domain
            || !self.loop_index.all_have_trims()
        {
            return false;
        }
        let Ok(Some(up_fu)) = fp2::upward_faceuse(b, self.face) else {
            return false;
        };
        let Ok(fu_rec) = b.faceuse(up_fu) else {
            return false;
        };
        if fu_rec.loopuses.as_slice() != self.loop_index.loopuses() {
            return false;
        }
        self.vertex_index.advance_stamps(b);
        self.loop_index.advance_stamps(b);
        true
    }
}

/// [`point_classify`] with the index of the face's vertices `vertex_index` (built by
/// [`FaceVertexIndex::new`] on the same face and topology), for `SmFace::AssertValid`
/// test 12, which reads only the class: the same class without listing the face's
/// vertices on every call. While `vertex_index` is fresh on `b`, a box-search miss proves
/// no face vertex lies within tolerance; if `b` was mutated since build, falls back to a
/// full vertex scan.
///
/// # Errors
///
/// Those of [`point_classify`].
pub(crate) fn point_classify_indexed(
    k: &Kernel,
    b: &mut Brep,
    f: FaceId,
    uv: Point2,
    pc: &mut PointClassification<EntityRef>,
    opts: PointClassifyOptions<'_>,
    vertex_index: Option<&FaceVertexIndex>,
) -> Result<()> {
    point_classify_with_topology(
        k,
        &mut QueryTopology::Mutable(b.into()),
        f,
        uv,
        pc,
        opts,
        None,
        vertex_index,
        None,
        None,
    )
}

/// The vertices and the loops' edge uses of one face with box searches over them, for a run
/// of point classifications of the face between which its topology and geometry stay as they
/// are ([`FaceVertexIndex`], [`FaceWalkIndex`]). Not upstream: a boolean that splits a face
/// along a detailed outline classifies every crossing left on it at every split, each of
/// them over every vertex and edge use of the face.
pub struct FaceClassifyIndex {
    vertices: FaceVertexIndex,
    walk: FaceWalkIndex,
}

impl FaceClassifyIndex {
    /// The index of face `f` by all its loops, or by its outer loop alone (`outer_only`: for
    /// classifications with `tgt_loops_only` and no loops named). `None` where one cannot be
    /// kept ([`FaceWalkIndex::new`]); each point is then classified without.
    pub(crate) fn new(k: &Kernel, b: &Brep, f: FaceId, outer_only: bool) -> Option<Self> {
        if !k.memoize_curve_caches {
            return None;
        }
        Some(Self {
            walk: FaceWalkIndex::new(k, b, f, outer_only)?,
            vertices: FaceVertexIndex::of_loops(b, f, outer_only)?,
        })
    }
}

/// [`point_classify`] with the face's `index`: the same classification, looking only at the vertices and edge uses near the point.
///
/// # Errors
///
/// Those of [`point_classify`].
#[allow(clippy::too_many_arguments)]
pub(crate) fn point_classify_by_index(
    k: &Kernel,
    b: crate::topology::BrepEdit<'_>,
    f: FaceId,
    uv: Point2,
    pc: &mut PointClassification<EntityRef>,
    opts: PointClassifyOptions<'_>,
    index: Option<&FaceClassifyIndex>,
) -> Result<()> {
    point_classify_with_topology(
        k,
        &mut QueryTopology::Mutable(b),
        f,
        uv,
        pc,
        opts,
        None,
        None,
        None,
        index,
    )
}

/// Whether some of a face's loops alone, `loops`, show that [`point_classify`] of `uv` with the
/// face's every loop does not end inside the face: the point is on an edge or a vertex of theirs,
/// outside the outer loop or in a hole. `false` when they do not show it. Not upstream.
///
/// With every loop, the same vertices are tested among the others, and the same walks are made
/// among the others. One of them ends the classification on the boundary or outside the face,
/// unless another loop's does so first, and none can end it inside: that takes every loop. Only
/// the surface's trimmed cache answers before the loops, so a face where it applies is never
/// told here.
///
/// # Errors
///
/// Those of [`point_classify`] that are not a failure to classify the point.
pub(crate) fn is_off_face_by_loops(
    k: &Kernel,
    b: crate::topology::BrepEdit<'_>,
    f: FaceId,
    uv: Point2,
    source_tolerance: f64,
    loops: &[LoopId],
) -> Result<bool> {
    let mut b = QueryTopology::Mutable(b);
    let Some(surface) = b.face(f)?.surface.as_ref().filter(|_| !loops.is_empty()) else {
        return Ok(false);
    };
    let face_owned = surface.face()?.is_some();
    match surface.take_trim_cache() {
        TrimCacheSlot::Stored(cache) => {
            let applies = trim_cache_applies(&cache, face_owned);
            Surface::store_trim_cache(*cache);
            if applies {
                return Ok(false);
            }
        }
        TrimCacheSlot::Empty => {}
        TrimCacheSlot::CheckedOut => return Ok(false),
    }
    let mut pc = PointClassification::new(source_tolerance);
    let opts = PointClassifyOptions {
        src_zone_tol_3d: source_tolerance,
        do_boundary_intersections: true,
        use_uv_classification: true,
        tgt_loops_only: true,
        tgt_loops: Some(loops),
        ..PointClassifyOptions::default()
    };
    match point_classify_with_topology(k, &mut b, f, uv, &mut pc, opts, None, None, None, None) {
        Ok(()) => Ok(pc.point_class() != PointClassType::Face),
        Err(error) if error.is_unported_or_cancelled() => Err(error),
        Err(_) => Ok(false),
    }
}

fn cache_is_current<O: Copy + PartialEq>(cache: &SurfaceCache<O>) -> bool {
    cache.have_t_surface_cache
        && cache.face_containment_done == FaceContainment::Done
        && !cache.face_was_modified
}

fn classify_trim_cache<O: Copy + PartialEq>(
    k: &Kernel,
    cache: &SurfaceCache<O>,
    uv: Point2,
    pc: &mut PointClassification<EntityRef>,
    entity_of: impl Fn(O) -> Result<EntityRef>,
) -> Result<bool> {
    let nodes = cache.find_uv_nodes_built(k, &Extent2d::from_point(uv), false)?;
    let tree = cache
        .tree()
        .ok_or_else(|| null(OP_CLASSIFY, "trimmed surface cache without tree"))?;
    for node in nodes {
        let node = tree.node(node)?;
        if node.child1.is_some() {
            continue;
        }
        let NodeData::Surface(aux) = &node.data else {
            return Err(null(OP_CLASSIFY, "leaf node without surface data"));
        };
        if aux.node_class == NodeClass::Outside {
            pc.set_class_object(PointClassType::Unknown, None);
            return Ok(true);
        }
        if aux.node_class == NodeClass::Inside {
            pc.set_class_object(PointClassType::Face, aux.face.map(&entity_of).transpose()?);
            pc.set_gap_3d(0.0);
            pc.set_pre_snap_param(BIG_DOUBLE);
            pc.set_uv_param(uv);
            return Ok(true);
        }
    }
    Ok(false)
}

/// Whether the trimmed cache `tsc` of a face surface (`face_owned`: the surface has its
/// face) is up to date, so `PointClassify` classifies by it first.
fn trim_cache_applies(tsc: &TrimSrfCache<EntityRef>, face_owned: bool) -> bool {
    tsc.base().have_t_surface_cache
        && tsc.base().face_containment_done == FaceContainment::Done
        && !tsc.base().face_was_modified
        && face_owned
}

/// Whether a [`point_classify`] of a point in face `f` with the default trim cache option
/// would build the tree of the face surface's own trimmed cache, which
/// [`point_classify_prepared`] does not: the cache applies ([`trim_cache_applies`]) and has
/// no tree yet. A read of the surface's cache flags, its slot taken and returned at once as
/// the classification takes it.
///
/// # Errors
///
/// [`SolidError::NotFound`] for a dangling id; those of the surface's owner.
pub(crate) fn classification_builds_tree(b: &Brep, f: FaceId) -> Result<bool> {
    let Some(surface) = b.face(f)?.surface.as_ref() else {
        return Ok(false);
    };
    let face_owned = surface.face()?.is_some();
    Ok(match surface.take_trim_cache() {
        TrimCacheSlot::Stored(cache) => {
            let builds = trim_cache_applies(&cache, face_owned) && cache.base().tree().is_none();
            Surface::store_trim_cache(*cache);
            builds
        }
        TrimCacheSlot::Empty | TrimCacheSlot::CheckedOut => false,
    })
}

/// `PointClassify`'s fast classification by the face surface's trimmed cache `tsc`
/// when it is up to date (`own`: the surface's own cache, whose tree is built with the
/// face when it has none): `true` when the cache decided the point.
#[allow(clippy::too_many_arguments)]
fn classify_by_trim_cache(
    k: &Kernel,
    b: &mut QueryTopology<'_>,
    f: FaceId,
    tsc: &mut TrimSrfCache<EntityRef>,
    own: bool,
    face_owned: bool,
    uv: Point2,
    pc: &mut PointClassification<EntityRef>,
) -> Result<bool> {
    if !trim_cache_applies(tsc, face_owned) {
        return Ok(false);
    }
    // get every TrimSrfCache leaf node intersecting the UVPoint
    if tsc.base().tree().is_none() {
        match b {
            QueryTopology::Prepared(_) | QueryTopology::Requested(..) => {
                return Err(SolidError::Unported {
                    upstream: "SmSurfaceCache::BuildTree (prepared query requires a built tree)",
                    unit: "surface.surface_cache_p1",
                });
            }
            QueryTopology::Mutable(b) if own => face_cache_tree(k, b.edit()?, f, tsc)?,
            QueryTopology::Mutable(_) => tsc.build_tree(k)?,
        }
    }
    classify_trim_cache(k, tsc.base(), uv, pc, Ok)
}

#[allow(clippy::too_many_arguments)]
fn point_classify_with_topology(
    k: &Kernel,
    b: &mut QueryTopology<'_>,
    f: FaceId,
    uv: Point2,
    pc: &mut PointClassification<EntityRef>,
    opts: PointClassifyOptions<'_>,
    prepared_cache: Option<&SurfaceCache<crate::topology::brep_cache::CacheObject>>,
    vertex_index: Option<&FaceVertexIndex>,
    loop_index: Option<&FaceLoopIndex>,
    index: Option<&FaceClassifyIndex>,
) -> Result<()> {
    let PointClassifyOptions {
        tgt_loops_only,
        tgt_loops,
        use_uv_classification,
        trim_cache,
        ..
    } = opts;
    let face = b.face(f)?;
    let this = EntityRef::Face(f);
    let (face_tolerance, face_uv_domain) = (face.tolerance, face.uv_domain);

    // init output - SM_PC_UNKNOWN == 'Outside' Face
    pc.set_class_object(PointClassType::Unknown, None);

    // No Work: TargetPoint outside of Face->UVDomain
    let scaled_zero = EFF_ZERO_SQRT * (1.0 + face_uv_domain.size().length());
    // Not upstream: a closed surface repeats a UV point every period, and a solve may name the
    // seam's far side. A drop the face stops short of is the same point as one whole period
    // away on the face's own chart, so classify that point but keep the stored drop (#23204).
    let mut uv = uv;
    if !face_uv_domain.contains_point(uv, scaled_zero) {
        let Some(surface) = face.surface.as_ref() else {
            return Ok(());
        };
        let nat_domain = surface.natural_uv_domain_with_nurb(k)?;
        let mut on_chart = None;
        for (axis, period) in [
            (SurfParamType::U, nat_domain.x_length()),
            (SurfParamType::V, nat_domain.y_length()),
        ] {
            if !period.is_finite() || period <= 0.0 {
                continue;
            }
            if !surface.is_closed(k, &nat_domain, axis, None, false)?.0 {
                continue;
            }
            for n in [1.0, -1.0] {
                let candidate = match axis {
                    SurfParamType::U => Point2::new(uv.x + n * period, uv.y),
                    _ => Point2::new(uv.x, uv.y + n * period),
                };
                if face_uv_domain.contains_point(candidate, scaled_zero) {
                    on_chart = Some(candidate);
                    break;
                }
            }
            if on_chart.is_some() {
                break;
            }
        }
        let Some(point) = on_chart else {
            // TargetPoint is outside of Face
            return Ok(());
        };
        uv = point;
    }

    // locals
    let surface = face.surface.as_ref();

    // The operation cache is the same cache the preceding surface solve built.
    // Consult its native fast path before the vertex/loop fallback.
    if !tgt_loops_only && surface.map_or(Ok(false), |s| s.face().map(|f| f.is_some()))? {
        let cache = prepared_cache.or_else(|| match &*b {
            QueryTopology::Requested(_, preparation) => preparation.prepared_cache(f),
            _ => None,
        });
        if let Some(cache) = cache {
            if cache_is_current(cache)
                && classify_trim_cache(k, cache, uv, pc, |object| match object {
                    crate::topology::brep_cache::CacheObject::Face(face) => {
                        Ok(EntityRef::Face(face))
                    }
                    _ => Err(SolidError::invalid_input(
                        OP_CLASSIFY,
                        "trim cache leaf without face",
                    )),
                })?
            {
                return Ok(());
            }
        }
    }

    // when doing all loops
    if !tgt_loops_only {
        let face_owned = surface.map_or(Ok(false), |s| s.face().map(|o| o.is_some()))?;
        // 1. try fast point TrimSrfCache classification.
        // First try to get the cache - will be NULL when object has no cache: the
        // caller's, else the surface's own (taken out of its slot while it is used)
        let tsc = if surface.is_some() { trim_cache } else { None };
        let own = match (&tsc, surface) {
            (None, Some(s)) => match s.take_trim_cache() {
                TrimCacheSlot::Stored(cache) => Some(*cache),
                TrimCacheSlot::Empty | TrimCacheSlot::CheckedOut => None,
            },
            _ => None,
        };
        let classified = if let Some(tsc) = tsc {
            classify_by_trim_cache(k, b, f, tsc, false, face_owned, uv, pc)
        } else if let Some(mut own) = own {
            let classified = classify_by_trim_cache(k, b, f, &mut own, true, face_owned, uv, pc);
            Surface::store_trim_cache(own);
            classified
        } else {
            Ok(false)
        };
        if classified? {
            return Ok(());
        }
    } // end when doing all loops

    // arrive here when PointClassify by TrimSrfCache failed or when bTgtLoopsOnly

    // init
    pc.set_class_object(PointClassType::Unknown, None);

    // We must enable out-of-bounds evaluation, otherwise a point outside the surface
    // domain will be classified on a boundary. On a read-only B-rep (`Prepared`/`Requested`),
    // borrow the face's surface directly without cloning when out-of-bounds is already enabled
    // or when a `Plane`'s analytic domain already contains `uv` (so clamping cannot fire).
    let ro_brep: Option<&Brep> = match &*b {
        QueryTopology::Prepared(brep) | QueryTopology::Requested(brep, _) => Some(brep),
        QueryTopology::Mutable(_) => None,
    };
    let mut owned_surface: Option<Surface> = None;
    let surface: &Surface = if let Some(ro_brep) = ro_brep {
        let s = ro_brep
            .face(f)?
            .surface
            .as_ref()
            .ok_or_else(|| SolidError::query(OP_CLASSIFY, QueryFailure::FaceWithoutSurface))?;
        let plane_inside =
            matches!(s.kind(), SurfaceKind::Plane(p) if p.step_uv_domain().contains_point(uv, 0.0));
        if plane_inside {
            s
        } else if let Some(copy) = with_out_of_bounds_enabled(s)? {
            owned_surface.insert(copy)
        } else {
            s
        }
    } else {
        let s = b
            .face(f)?
            .surface
            .as_ref()
            .ok_or_else(|| SolidError::query(OP_CLASSIFY, QueryFailure::FaceWithoutSurface))?;
        // (an owned surface: the loop classification edits the B-rep while it walks)
        let copy = if let Some(copy) = with_out_of_bounds_enabled(s)? {
            copy
        } else {
            s.clone_for_evaluation()?
        };
        owned_surface.insert(copy)
    };

    // Eval Surface at TargetPoint (status ignored)
    let surf_pt = ignored(surface.evaluate_1st_derivatives(k, uv, false, false))?
        .map_or(Vec3::UNDEF, |(p, _, _)| p);

    // the caller's index, when it is of the loops asked for
    let index = index.filter(|index| {
        tgt_loops.is_none_or(<[LoopId]>::is_empty) && index.walk.holds(f, tgt_loops_only)
    });
    // (not upstream) else the one kept with the outline of a face with many edges
    let outline = if index.is_none()
        && vertex_index.is_none()
        && tgt_loops.is_none_or(<[LoopId]>::is_empty)
    {
        super::outline_memo::outline(k, b, f)
    } else {
        None
    };
    let index = index.or_else(|| outline.as_ref()?.by_loops(k, b, tgt_loops_only));

    {
        // begin Scope for TargetPoint/Vertex intersection
        // (#431) with a fresh index of this face's vertices (validated via Brep stamps),
        // every vertex within max(face_tol, max_vertex_tol, pc.tol) of surf_pt is returned
        // in `face_vertices` order (non-finite tolerances or query coords fall back to all
        // indexed vertices), so a miss requires no full linear fallback scan.
        // (the vertices of the caller's own index of the face, and those of a kept outline,
        // are of the face as it is; an outline without an index, for want of a trim, still
        // has the vertices)
        let own_vertices = index.map(|index| &index.vertices).or_else(|| {
            let outline = outline.as_ref().filter(|_| !tgt_loops_only)?;
            Some(outline.vertex_index())
        });
        let vertex_index =
            vertex_index.filter(|index| !tgt_loops_only && index.face == f && index.is_fresh(b));
        let pc_tol = pc.tolerance();
        let mut check_vertex = |v: VertexId| -> Result<bool> {
            let vert = b.vertex(v)?;
            let mut vert_tol = max2(face_tolerance, vert.tolerance);
            vert_tol = max2(vert_tol, pc_tol);
            if vert.point.closer_than(vert_tol, surf_pt) {
                pc.set_class_object(PointClassType::Vertex, Some(EntityRef::Vertex(v)));
                // Need to calculate the deviation.
                pc.set_deviation(vert.point.distance(surf_pt));
                pc.set_src_zone_tol_3d(vert_tol);
                pc.set_pre_snap_param(BIG_DOUBLE);
                return Ok(true);
            }
            Ok(false)
        };
        if let Some(index) = own_vertices.or(vertex_index) {
            let verts = if index.buckets.is_empty() && index.tail_vertices.is_empty() {
                Vec::new()
            } else {
                let pad = if index.all_tols_finite
                    && face_tolerance.is_finite()
                    && pc_tol.is_finite()
                    && surf_pt.x.is_finite()
                    && surf_pt.y.is_finite()
                    && surf_pt.z.is_finite()
                {
                    face_tolerance.max(index.max_vertex_tol).max(pc_tol)
                } else {
                    f64::NAN
                };
                index.near(surf_pt, pad)
            };
            for v in verts {
                if check_vertex(v)? {
                    return Ok(());
                }
            }
        } else if tgt_loops.is_none_or(<[LoopId]>::is_empty) {
            // Walk the face's selected loop uses directly without allocating `Vec<VertexId>`
            // or a dedup `BTreeSet`: checking the first matching vertex in loop/CCW order
            // produces the exact same hit or miss as iterating `face_vertices`.
            if let Some(fu) = b.face(f)?.faceuse {
                let lus = &b.faceuse(fu)?.loopuses;
                let lu_slice = if tgt_loops_only {
                    lus.get(..1).unwrap_or(&[])
                } else {
                    lus.as_slice()
                };
                let max_steps = b.edgeuses().len();
                for &lu in lu_slice {
                    match b.loopuse(lu)?.start {
                        crate::topology::LoopuseStart::Vertexuse(Some(vu)) => {
                            let v = b.vertexuse(vu)?.vertex.ok_or_else(|| {
                                null(OP_CLASSIFY, "GetVertices: vertex use without vertex")
                            })?;
                            if check_vertex(v)? {
                                return Ok(());
                            }
                        }
                        crate::topology::LoopuseStart::Vertexuse(None) => {
                            return Err(null(
                                OP_CLASSIFY,
                                "GetVertices: vertex use without vertex",
                            ));
                        }
                        crate::topology::LoopuseStart::Unknown
                        | crate::topology::LoopuseStart::Edgeuse(None) => {}
                        crate::topology::LoopuseStart::Edgeuse(Some(start)) => {
                            let mut cur = start;
                            let mut steps = 0usize;
                            loop {
                                if steps > max_steps {
                                    return Err(SolidError::invalid_input(
                                        "topology::loopuse",
                                        "loop use CCW chain does not close",
                                    ));
                                }
                                steps += 1;
                                let rec = b.edgeuse(cur)?;
                                let vu = rec.vertexuse.ok_or_else(|| {
                                    null(OP_CLASSIFY, "GetVertices: vertex use without vertex")
                                })?;
                                let v = b.vertexuse(vu)?.vertex.ok_or_else(|| {
                                    null(OP_CLASSIFY, "GetVertices: vertex use without vertex")
                                })?;
                                if check_vertex(v)? {
                                    return Ok(());
                                }
                                let next = rec.ccw.ok_or_else(|| {
                                    SolidError::invalid_input(
                                        "topology::loopuse",
                                        "loop use CCW chain does not close",
                                    )
                                })?;
                                if next == start {
                                    break;
                                }
                                cur = next;
                            }
                        }
                    }
                }
            }
        } else {
            for v in face_vertices(b, f, tgt_loops_only, tgt_loops)? {
                if check_vertex(v)? {
                    return Ok(());
                }
            }
        }
    }

    // arrive here when TargetPoint is not on a vertex,
    // next: check TargetPoint Loop containment.
    let mut type_inner = PointContainment::Unknown;
    let mut type_outer = PointContainment::Unknown;
    let mut checked_outer_loop = false;

    let face_loop_count = match b.face(f)?.faceuse {
        Some(fu) => b.faceuse(fu)?.loopuses.len(),
        None => 0,
    };
    let indexed_loops = if !tgt_loops_only && index.is_none() && k.memoize_curve_caches {
        loop_index.filter(|idx| idx.face() == f && idx.is_fresh(b) && idx.outer_is_first())
    } else {
        None
    };
    // (not upstream) what is needed to leave out walks or edge uses at this point; only
    // needed when an index is active or when the face actually has inner loops to exclude.
    let need_exclusion =
        index.is_some() || indexed_loops.is_some() || (!tgt_loops_only && face_loop_count > 1);
    let exclusion = if need_exclusion && k.memoize_curve_caches {
        WalkExclusion::at(k, b, f, surface, uv)
    } else {
        None
    };
    // with the caller's index: every loop with the edge uses its walk has to look at
    let indexed = index
        .zip(exclusion.as_ref())
        .map(|(index, at)| (index.walk.outer(), index.walk.near(at)));

    // Get tolerance
    let tol_3d = max2(face_tolerance, pc.tolerance());

    // (not upstream) with every loop classified, an inner loop's walk only decides when
    // it answers inside or on the loop, so with the curve memos' shortcuts an inner loop
    // whose walk provably answers neither, without failing or editing the B-rep, is not
    // walked (`WalkExclusion`): the same answer, where every inner loop was walked for
    // every point (each hole of a plate placed into it walking every hole placed before)
    let exclusion = exclusion.filter(|_| !tgt_loops_only);

    let indexed_loops = if indexed.is_none() {
        indexed_loops
    } else {
        None
    };

    if let (Some(loop_idx), Some(excl)) = (indexed_loops, exclusion) {
        if let Some(outer) = loop_idx.outer_loop() {
            let UvContainment {
                containment,
                on_edge,
                edge_param,
                ..
            } = contains_uv_point_with_topology(k, b, outer, Some(surface), uv, tol_3d, None)?;
            type_outer = containment;
            checked_outer_loop = true;

            if type_outer == PointContainment::Outside {
                return Ok(());
            } else if type_outer == PointContainment::OnBoundary {
                return set_on_edge(k, b, pc, on_edge, edge_param, surf_pt, tol_3d);
            }

            // Use the dual 2D UV ∪ 3D edge spatial index if walking the outer loop left
            // the B-rep's topology/trims/tolerances untouched; if any walk lazily edits
            // the B-rep, finish remaining loops via the direct scan.
            let mut resume_after: Option<LoopId> = None;
            let mut need_fallback = !loop_idx.is_fresh(b);
            if !need_fallback {
                for l in loop_idx.candidate_inner_loops(b, &excl) {
                    let UvContainment {
                        containment,
                        on_edge,
                        edge_param,
                        ..
                    } = contains_uv_point_with_topology(k, b, l, Some(surface), uv, tol_3d, None)?;
                    type_inner = containment;
                    if type_inner == PointContainment::Inside {
                        return Ok(());
                    } else if type_inner == PointContainment::OnBoundary {
                        return set_on_edge(k, b, pc, on_edge, edge_param, surf_pt, tol_3d);
                    }
                    if !loop_idx.is_fresh(b) {
                        resume_after = Some(l);
                        need_fallback = true;
                        break;
                    }
                }
            }
            if need_fallback {
                let loops = fp2::loops(b, f, false, None)?;
                let mut skipping = resume_after.is_some();
                for l in loops {
                    if l == outer {
                        continue;
                    }
                    if skipping {
                        if Some(l) == resume_after {
                            skipping = false;
                        }
                        continue;
                    }
                    if excl.excludes(k, b, l) {
                        continue;
                    }
                    let UvContainment {
                        containment,
                        on_edge,
                        edge_param,
                        ..
                    } = contains_uv_point_with_topology(k, b, l, Some(surface), uv, tol_3d, None)?;
                    type_inner = containment;
                    if type_inner == PointContainment::Inside {
                        return Ok(());
                    } else if type_inner == PointContainment::OnBoundary {
                        return set_on_edge(k, b, pc, on_edge, edge_param, surf_pt, tol_3d);
                    }
                }
            }
        }
    } else if indexed.is_none()
        && tgt_loops.is_none_or(<[LoopId]>::is_empty)
        && face_loop_count <= 1
    {
        // Fast path for the common single-loop (or zero-loop) face: avoid allocating three
        // temporary `Vec`s in `fp2::outer_loops` + `fp2::loops`.
        if face_loop_count == 0 {
            return Ok(());
        }
        let Some(fu) = b.face(f)?.faceuse else {
            return Ok(());
        };
        let Some(&lu) = b.faceuse(fu)?.loopuses.first() else {
            return Ok(());
        };
        let l = b
            .loopuse(lu)?
            .loop_
            .ok_or_else(|| null(OP_CLASSIFY, "GetLoops: loop use without loop"))?;
        let UvContainment {
            containment,
            on_edge,
            edge_param,
            ..
        } = contains_uv_point_with_topology(k, b, l, Some(surface), uv, tol_3d, None)?;
        type_outer = containment;
        checked_outer_loop = true;
        if type_outer == PointContainment::Outside {
            return Ok(());
        } else if type_outer == PointContainment::OnBoundary {
            return set_on_edge(k, b, pc, on_edge, edge_param, surf_pt, tol_3d);
        }
    } else {
        let (outer_loop, loops) = if let Some((outer, near)) = indexed {
            let loops = near.into_iter();
            let loops: Vec<_> = loops.map(|(l, eus, near)| (l, Some((eus, near)))).collect();
            (outer, loops)
        } else {
            let outer = fp2::outer_loops(b, f)?.first().copied();
            let loops = fp2::loops(b, f, tgt_loops_only, tgt_loops)?;
            (outer, loops.into_iter().map(|l| (l, None)).collect())
        };

        // no work - no loops to check
        if loops.is_empty() {
            return Ok(());
        }

        // For every loop: check containment
        for (l, near) in loops {
            let is_outer = Some(l) == outer_loop;
            // (not upstream) outside a loop the index gives no edge use of (`FaceWalkIndex`)
            if near.as_ref().is_some_and(|(_, near)| near.is_empty()) {
                if is_outer {
                    return Ok(()); // outside the outer loop - outside the face
                }
                type_inner = PointContainment::Outside;
                continue;
            }
            // (a long loop with a kept index is not listed again: the few edge uses near the
            // point are walked as fast)
            let is_short = near.as_ref().is_none_or(|(eus, _)| eus.len() < 32);
            if !is_outer && is_short && exclusion.is_some_and(|x| x.excludes(k, b, l)) {
                continue; // neither in nor on this InnerLoop
            }
            let near = near.as_ref().map(|(eus, near)| NearWalk::new(eus, near));

            // check TargetPoint containment
            let UvContainment {
                containment,
                on_edge,
                edge_param,
                ..
            } = contains_uv_point_with_topology(k, b, l, Some(surface), uv, tol_3d, near)?;
            // when checking an outerloop
            if is_outer {
                type_outer = containment;

                // remember outer loop has been checked
                checked_outer_loop = true;

                // Exit Case: when outside the outer loop - outside the face
                if type_outer == PointContainment::Outside {
                    return Ok(());
                }
                // Exit Case: when on outer loop - on a Face->Edge - Get Deviation
                else if type_outer == PointContainment::OnBoundary {
                    return set_on_edge(k, b, pc, on_edge, edge_param, surf_pt, tol_3d);
                }
                // arrive here when TargetPoint is 'in' OuterLoop
            } else {
                // when checking an InnerLoop branch
                type_inner = containment;

                // Exit Case: Inside an InnerLoop = Outside Face
                if type_inner == PointContainment::Inside {
                    return Ok(());
                }
                // Exit Case: On an InnerLoop bound = On a Face->Edge - Get Deviation
                else if type_inner == PointContainment::OnBoundary {
                    return set_on_edge(k, b, pc, on_edge, edge_param, surf_pt, tol_3d);
                }
                // arrive here when TargetPoint is 'Out' of this InnerLoop
            }
        } // end iter every Loop to Check
    }

    // When TargetPoint is 'in' Face
    if type_outer == PointContainment::Inside
        || (tgt_loops_only && !checked_outer_loop && type_inner == PointContainment::Outside)
    {
        // inside Face
        pc.set_class_object(PointClassType::Face, Some(this));
        pc.set_pre_snap_param(BIG_DOUBLE);
        pc.set_deviation(0.0);
        pc.set_src_zone_tol_3d(tol_3d);
        pc.set_uv_param(uv);
        return Ok(());
    }

    // PointClassify() fails for BadDatabase loops that cross seam boundaries
    let _ = use_uv_classification;
    Err(no_loop_classifies(this))
}

/// The failure of [`point_classify`] when no loop of the face `this` classifies the point
/// (upstream `SM_ERR`, about the face).
fn no_loop_classifies(this: EntityRef) -> SolidError {
    crate::error::Failure::new(OP_CLASSIFY, QueryFailure::NoLoopClassifies)
        .at(this)
        .into_error()
}

/// The on-boundary exit of [`point_classify`]: the edge, its parameter, the gap from
/// the edge point to the surface point and the loop tolerance.
fn set_on_edge(
    k: &Kernel,
    b: &Brep,
    pc: &mut PointClassification<EntityRef>,
    on_edge: Option<EdgeId>,
    edge_param: f64,
    surf_pt: Point3,
    tol_3d: f64,
) -> Result<()> {
    pc.set_class_object(PointClassType::Edge, on_edge.map(EntityRef::Edge));
    pc.set_t_param(edge_param, false);

    // Need to calculate the deviation.
    let on_edge = on_edge.ok_or_else(|| null(OP_CLASSIFY, "on-boundary without edge"))?;
    let curve = b
        .edge(on_edge)?
        .curve
        .as_ref()
        .ok_or_else(|| null(OP_CLASSIFY, "edge without curve"))?;
    let edge_pt = ignored(curve.evaluate_point(k, edge_param))?.unwrap_or(Vec3::UNDEF);
    pc.set_deviation(edge_pt.distance(surf_pt));
    pc.set_src_zone_tol_3d(tol_3d);
    pc.set_pre_snap_param(BIG_DOUBLE);
    Ok(())
}

// ---- sm_ClassifyParamOnFaces ----------------------------------------------------------------

/// `sm_ClassifyParamOnFaces`: which of two faces the parameter point `uv` lies on: `1`
/// when it is in `domain1` only or classifies in `face1`, `2` when it is in `domain2`
/// only or classifies in `face2`, `0` when it is on the boundary of both or classifies
/// cleanly to neither. `src_zone_tol_3d` above `SM_EFF_ZERO` is the classification
/// tolerance, else the larger face tolerance. The statuses of the face classifications
/// are ignored.
///
/// # Errors
///
/// [`SolidError::Unported`] from the classifications; their
/// [`SolidError::InvalidInput`] and [`SolidError::NotFound`] (malformed B-rep).
pub fn classify_param_on_faces(
    k: &Kernel,
    b: &mut Brep,
    uv: Point2,
    src_zone_tol_3d: f64,
    face1: FaceId,
    domain1: &Extent2d,
    face2: FaceId,
    domain2: &Extent2d,
) -> Result<i32> {
    // quick BBox containment check
    let in_face1 = domain1.contains_point(uv, EFF_ZERO);
    let in_face2 = domain2.contains_point(uv, EFF_ZERO);

    // low work case - TgtUVParam is in only one TgtFace Domain BBox
    if in_face1 && !in_face2 {
        return Ok(1);
    } else if !in_face1 && in_face2 {
        return Ok(2);
    }

    // ZoneTol3d. When input ZoneTol3d is zero - set ZoneTol3d = Max(pFace1->ZoneTol3d,
    // pFace2->ZoneTol3d)
    let src_tol = if src_zone_tol_3d > EFF_ZERO {
        src_zone_tol_3d
    } else {
        max2(fp2::tolerance(b, face1)?, fp2::tolerance(b, face2)?)
    };

    // classify sFaceUVParam against pFace1
    let mut classify = |face: FaceId| -> Result<PointClassType> {
        let mut pc = PointClassification::new(src_tol);
        let opts = PointClassifyOptions {
            src_zone_tol_3d: src_tol,
            do_boundary_intersections: true,
            use_uv_classification: true,
            uv_space_okay: true,
            ..PointClassifyOptions::default()
        };
        match point_classify(k, b, face, uv, &mut pc, opts) {
            Err(
                e @ (SolidError::Unported { .. }
                | SolidError::Cancelled { .. }
                | SolidError::OutOfFuel { .. }
                | SolidError::InvalidInput { .. }
                | SolidError::PortInvariant { .. }
                | SolidError::NotFound { .. }),
            ) => Err(e),
            _ => Ok(pc.point_class()),
        }
    };
    let pc1 = classify(face1)?;
    if pc1 == PointClassType::Face {
        return Ok(1);
    }

    // classify sFaceUVParam against pFace2
    let pc2 = classify(face2)?;
    if pc2 == PointClassType::Face {
        return Ok(2);
    }

    // when UVParam is on both FaceBndrys its probably on the XSectCrve between the
    // faces - no action required
    if pc1 == PointClassType::Edge && pc2 == PointClassType::Edge {
        return Ok(0);
    }

    // arrive here when the UVPoint did not classify cleanly to one face or the other
    Ok(0)
}

// ---- SmProtoVertex --------------------------------------------------------------------------

/// `SmProtoVertex::DistanceTo`: the distance from the proto vertex's position to
/// `position`.
#[must_use]
pub fn proto_vertex_distance_to(pv: &ProtoVertex, position: Point3) -> f64 {
    pv.position().distance(position)
}

/// `SmProtoVertex::GetCaptureDistance`: the capture distance of the owning manager.
#[must_use]
pub fn proto_vertex_capture_distance<O: ClassObject>(mgr: &ProtoTopologyManager<O>) -> f64 {
    mgr.capture_distance()
}

/// The radius of the ball around the proto vertex's position whose points are in it:
/// the larger of its own tolerance (`m_dTol`) and the manager's capture distance (the
/// SMLib fork's `SmProtoVertex::GetContainmentRadius`, split out of `ContainsPoint`).
#[must_use]
pub fn proto_vertex_containment_radius<O: ClassObject>(
    mgr: &ProtoTopologyManager<O>,
    pv: &ProtoVertex,
) -> f64 {
    // m_dTol >= Local object Tols. Takes precedence over CaptureDistance [B673]
    max2(pv.raw_tolerance(), proto_vertex_capture_distance(mgr))
}

/// `SmProtoVertex::ContainsPoint`: whether `position` is within
/// [`proto_vertex_containment_radius`] of the proto vertex's position.
#[must_use]
pub fn proto_vertex_contains_point<O: ClassObject>(
    mgr: &ProtoTopologyManager<O>,
    pv: &ProtoVertex,
    position: Point3,
) -> bool {
    pv.position()
        .closer_than(proto_vertex_containment_radius(mgr, pv), position)
}

// ---- SmFace::CurveOnClassify ------------------------------------------------------------

/// What [`curve_on_classify`] needs of the caller's classification handles.
pub trait CurveOnClassifyObjects<O: ClassObject>: ClassGeometry<O> {
    /// The handle of face `f` (`this`).
    fn face(&self, f: FaceId) -> O;
    /// The classification handle of vertex `v`.
    fn vertex(&self, v: VertexId) -> O;
    /// The classification handle of edge `e`.
    fn edge(&self, e: EdgeId) -> O;
    /// The identity of vertex use `vu`, also used by trim-cache lists.
    fn vertexuse(&self, vu: VertexuseId) -> O;
    /// The identity of edge use `eu`, also used by trim-cache lists.
    fn edgeuse(&self, eu: EdgeuseId) -> O;
    /// The handle of edge `e`'s curve, resolvable through [`ClassGeometry::curve`].
    fn edge_curve(&self, e: EdgeId) -> O;
    /// The handle of the trim curve stored on `eu`, which may be the selected
    /// edgeuse's mate. Resolvable through [`ClassGeometry::curve`].
    fn trim_curve(&self, eu: EdgeuseId) -> O;
    /// The handle of face `f`'s surface, `None` without one.
    fn face_surface(&self, f: FaceId) -> Option<O>;
    /// The loop behind a target loop handle.
    fn loop_id(&self, tgt_loop: O) -> Option<LoopId>;
    /// Whether this adapter resolves vertex points, vertex tolerances, edge curves, and
    /// topology entities directly from the face's B-rep without overriding or hiding them.
    /// Defaults to `false` so synthetic test adapters never bypass custom hooks.
    fn direct_brep_boundary(&self) -> bool {
        false
    }
}

/// The B-rep of the face a classification runs on (`SmFace`'s owning `SmBrep`), as the
/// calls so far have left it.
pub trait FaceBrep {
    /// The B-rep.
    fn brep(&self) -> &Brep;
}

impl FaceBrep for &Brep {
    fn brep(&self) -> &Brep {
        self
    }
}

impl FaceBrep for &mut Brep {
    fn brep(&self) -> &Brep {
        self
    }
}

/// What [`curve_on_classify_mut`] needs: the caller's classification handles over the
/// face's own B-rep, which the classification edits in place where upstream's `const` face
/// queries edit theirs. The adapter owns the B-rep borrow; its [`ClassGeometry`] reads
/// must read [`FaceBrep::brep`] as it is now (raised tolerances, made UV trim curves).
pub trait CurveOnClassifyBrep<O: ClassObject>:
    CurveOnClassifyObjects<O> + ClassGeometryMut<O> + FaceBrep
{
    /// The face's B-rep, mutably.
    fn brep_mut(&mut self) -> &mut Brep;
    /// The surface of face `f` the classification evaluates (`Face->GetSurface()`).
    ///
    /// # Errors
    ///
    /// [`SolidError::NotFound`] for a dangling face id.
    fn classify_surface(&self, f: FaceId) -> Result<Option<&Surface>> {
        Ok(self.brep().face(f)?.surface.as_ref())
    }
    /// Whether a UV trim curve the classification makes on `eu` must be carried with
    /// the classification because [`ClassGeometry::curve`] cannot resolve it: `false`
    /// for an adapter that reads the B-rep it edits.
    ///
    /// # Errors
    ///
    /// [`SolidError::NotFound`] for a dangling edge use.
    fn keeps_made_trim(&self, _eu: EdgeuseId) -> Result<bool> {
        Ok(false)
    }
}

/// Minimum vertex/edge count on a face before building a [`FaceBoundaryIndex`] R-tree.
/// Small faces (e.g. 4-edge planar faces) stay on the direct scan with zero build cost.
const FACE_BOUNDARY_INDEX_THRESHOLD: usize = 12;

/// Maximum finite coordinate or tolerance magnitude admitted into [`FaceBoundaryIndex`]
/// boxes; larger values (including `Vec3::UNDEF`) are routed to `SpatialIndex`'s `unbounded`
/// list so no overflow or finite-sentinel mismatch can drop a candidate.
const BOUNDARY_MAX_COORD: f64 = 1.0e140;

/// Call-local / cache-scoped 3D spatial index over one face's boundary vertices and edges
/// for [`curve_on_classify_mut_with_seams_and_own_edge_and_index`].
///
/// Validated against [`FaceTopologyStamps::matches_boundary`] so `clear_surface_owner` /
/// `restore_surface_owner` writes to `faces` do not invalidate it while any vertex, edge,
/// trim, or loop mutation, and a gap written over another, immediately triggers a clean
/// rebuild. A gap filled into an empty cache leaves it good (#36542): a use whose gap is not
/// known is a candidate of every curve until [`Self::drop_known_gaps`] finds it filled.
pub(crate) struct FaceBoundaryIndex {
    face: FaceId,
    stamps: FaceTopologyStamps,
    tracks_big_gaps: bool,
    loopuses: Vec<LoopuseId>,
    vertices: Vec<VertexId>,
    vtx_loopuse: Vec<usize>,
    vtx_index: SpatialIndex,
    vtx_uncached_gaps: Vec<usize>,
    edges: Vec<EdgeId>,
    edge_loopuse: Vec<usize>,
    edge_index: SpatialIndex,
    edge_uncached_gaps: Vec<usize>,
}

/// Per-face cache entry for [`FaceBoundaryIndex`] in [`CurveOnClassifyCache`] and
/// [`crate::topology::face::p3::FaceIntersectCaches`].
pub(crate) enum FaceBoundaryCacheEntry {
    /// Seen once on this B-rep state; defers `SpatialIndex` construction until a second
    /// classification touches the same face (zero build overhead on 1-shot cuts).
    SeenOnce(FaceTopologyStamps),
    /// Face has at most `FACE_BOUNDARY_INDEX_THRESHOLD` vertices and edges.
    TooSmall(FaceTopologyStamps),
    /// Built 3D boundary spatial index ready for `O(log N + hits)` queries.
    Indexed(Box<FaceBoundaryIndex>),
}

/// Whether vertex `v`'s gap to `face` is still to be measured, by whichever curve meets it.
///
/// # Errors
///
/// Dangling ids.
fn vertex_needs_gap(b: &Brep, v: VertexId, face: FaceId) -> Result<bool> {
    let Some(vu) = crate::topology::vertex::vertexuse_of_face(b, v, Some(face))? else {
        return Ok(true);
    };
    Ok(crate::topology::vertexuse::has_vertex_face_gap(b, vu)?
        && !b.vertexuse(vu)?.vertex_face_gap.is_init())
}

/// Whether edge `e`'s largest gap to `face` is still to be measured, or is so wide against the
/// edge's tolerance that the edge reaches past its box.
///
/// # Errors
///
/// Dangling ids.
fn edge_needs_gap(b: &Brep, e: EdgeId, face: FaceId) -> Result<bool> {
    let tol = b.edge(e)?.tolerance;
    Ok(
        match crate::topology::edge::edgeuse_of_face(b, e, Some(face))? {
            Some(eu) if eu1::has_edge_face_gap(b, eu)? => {
                let g = b.edgeuse(eu)?.max_edge_face_gap;
                !g.is_init()
                    || !g.gap_3d.is_finite()
                    || g.gap_3d < 0.0
                    || !tol.is_finite()
                    || g.gap_3d * 1.1 > tol
            }
            _ => false,
        },
    )
}

impl FaceBoundaryIndex {
    /// Builds a 3D boundary index for `face` on `b` when it exceeds
    /// `FACE_BOUNDARY_INDEX_THRESHOLD`; returns `Ok(None)` for smaller faces or faces
    /// without a face use.
    pub(crate) fn new(
        k: &Kernel,
        b: &Brep,
        face: FaceId,
        track_big_gaps: bool,
    ) -> Result<Option<Self>> {
        let Some(fu) = b.face(face)?.faceuse else {
            return Ok(None);
        };
        let loopuses = b.faceuse(fu)?.loopuses.clone();
        let mut vertices = Vec::new();
        let mut vtx_loopuse = Vec::new();
        let mut edges = Vec::new();
        let mut edge_loopuse = Vec::new();
        let mut vtx_seen = BTreeSet::new();
        let mut edge_seen = BTreeSet::new();
        for (lu_idx, &lu) in loopuses.iter().enumerate() {
            crate::topology::face::p4::append_loopuse_vertices(
                b,
                lu,
                None,
                &mut vertices,
                &mut vtx_seen,
            )?;
            vtx_loopuse.resize(vertices.len(), lu_idx);
            crate::topology::face::p4::append_loopuse_edges(
                b,
                lu,
                None,
                &mut edges,
                &mut edge_seen,
            )?;
            edge_loopuse.resize(edges.len(), lu_idx);
        }
        if vertices.len() <= FACE_BOUNDARY_INDEX_THRESHOLD
            && edges.len() <= FACE_BOUNDARY_INDEX_THRESHOLD
        {
            return Ok(None);
        }
        k.work_counters.add_face_boundary_search();

        let mut vtx_boxes = Vec::new();
        let mut vtx_uncached_gaps = Vec::new();
        for (ord, &v) in vertices.iter().enumerate() {
            let rec = b.vertex(v)?;
            let p = rec.point;
            let tol = rec.tolerance;
            let box_opt = if tol.is_finite()
                && (0.0..=BOUNDARY_MAX_COORD).contains(&tol)
                && p.x.is_finite()
                && p.y.is_finite()
                && p.z.is_finite()
                && p.max_dimension().abs() <= BOUNDARY_MAX_COORD
            {
                // Absorb vertex tolerance + `drop_reach_box`'s `1e-9 * |p|_max` term
                // (2x slack absorbs floating-point rounding in box expansion & sum).
                let pad = tol + 2.0e-9 * p.max_dimension().abs();
                if pad.is_finite() {
                    let mut ext = Extent3d::from_point(p);
                    ext.expand_absolute(pad);
                    Some(ext)
                } else {
                    None
                }
            } else {
                None
            };
            vtx_boxes.push(box_opt);
            if track_big_gaps && vertex_needs_gap(b, v, face)? {
                vtx_uncached_gaps.push(ord);
            }
        }
        let vtx_index = SpatialIndex::new(vtx_boxes);

        let mut edge_boxes = Vec::new();
        let mut edge_uncached_gaps = Vec::new();
        for (ord, &e) in edges.iter().enumerate() {
            let rec = b.edge(e)?;
            let tol = rec.tolerance;
            let box_opt = if tol.is_finite() && (0.0..=BOUNDARY_MAX_COORD).contains(&tol) {
                rec.curve.as_ref().and_then(|crv| {
                    if crv.dim() != 3 {
                        return None;
                    }
                    let (e_lo, e_hi) = crv.interval_hull_box(k, &rec.interval)?;
                    if ![e_lo.x, e_lo.y, e_lo.z, e_hi.x, e_hi.y, e_hi.z]
                        .iter()
                        .all(|v| v.is_finite())
                        || e_lo.x > e_hi.x
                        || e_lo.y > e_hi.y
                        || e_lo.z > e_hi.z
                    {
                        return None;
                    }
                    let e_scale = e_lo
                        .x
                        .abs()
                        .max(e_hi.x.abs())
                        .max(e_lo.y.abs())
                        .max(e_hi.y.abs())
                        .max(e_lo.z.abs())
                        .max(e_hi.z.abs());
                    if e_scale > BOUNDARY_MAX_COORD {
                        return None;
                    }
                    let e_span = (e_hi.x - e_lo.x)
                        .max(e_hi.y - e_lo.y)
                        .max(e_hi.z - e_lo.z)
                        .max(0.0);
                    // Cover edge tolerance + edge-side `boxes_apart` rounding slack (2x).
                    let pad = tol + 2.0e-6 * (e_span + e_scale + tol);
                    if !pad.is_finite() {
                        return None;
                    }
                    let mut ext = Extent3d::from_point(e_lo);
                    ext.add_point(e_hi);
                    ext.expand_absolute(pad);
                    Some(ext)
                })
            } else {
                None
            };
            edge_boxes.push(box_opt);
            if track_big_gaps && edge_needs_gap(b, e, face)? {
                edge_uncached_gaps.push(ord);
            }
        }
        let edge_index = SpatialIndex::new(edge_boxes);

        Ok(Some(Self {
            face,
            stamps: b.face_topology_stamps(),
            tracks_big_gaps: track_big_gaps,
            loopuses,
            vertices,
            vtx_loopuse,
            vtx_index,
            vtx_uncached_gaps,
            edges,
            edge_loopuse,
            edge_index,
            edge_uncached_gaps,
        }))
    }

    #[must_use]
    pub(crate) fn is_fresh(&self, b: &Brep) -> bool {
        self.stamps.matches_boundary(b)
    }

    /// Leaves out of every curve's candidates the vertices and edges whose gap to the face an
    /// earlier curve filled in since (#36542): the first curve on a face measures them all, and
    /// each later one meets those near it.
    ///
    /// # Errors
    ///
    /// Those of [`vertex_needs_gap`] and [`edge_needs_gap`].
    fn drop_known_gaps(&mut self, b: &Brep) -> Result<()> {
        let mut unknown = Vec::new();
        for &ord in &self.vtx_uncached_gaps {
            if let Some(&v) = self.vertices.get(ord) {
                if vertex_needs_gap(b, v, self.face)? {
                    unknown.push(ord);
                }
            }
        }
        self.vtx_uncached_gaps = core::mem::take(&mut unknown);
        for &ord in &self.edge_uncached_gaps {
            if let Some(&e) = self.edges.get(ord) {
                if edge_needs_gap(b, e, self.face)? {
                    unknown.push(ord);
                }
            }
        }
        self.edge_uncached_gaps = unknown;
        Ok(())
    }

    /// Resolves `tgt_loops` on `self.face` in `fu.loopuses` order; returns `Ok(Some(mask))`
    /// when `faceuse_loopuses` yields a strictly increasing subsequence of `self.loopuses`,
    /// or `Ok(None)` when callers pass duplicates / reordered target loops (unindexed fallback).
    fn resolve_loopuse_mask(&self, b: &Brep, tgt_loops: &[LoopId]) -> Result<Option<Vec<bool>>> {
        let Some(fu) = b.face(self.face)?.faceuse else {
            return Ok(None);
        };
        let selected = eu1::faceuse_loopuses(b, fu, true, Some(tgt_loops))?;
        let mut mask = vec![false; self.loopuses.len()];
        let mut cursor = 0usize;
        for lu in selected {
            let mut matched = None;
            while let Some(&existing) = self.loopuses.get(cursor) {
                let idx = cursor;
                cursor += 1;
                if existing == lu {
                    matched = Some(idx);
                    break;
                }
            }
            let Some(idx) = matched else {
                return Ok(None);
            };
            if let Some(slot) = mask.get_mut(idx) {
                *slot = true;
            }
        }
        Ok(Some(mask))
    }

    /// Sorted vertex ordinals in `self.vertices` that may pass `intersect_vertices_in`'s
    /// `drop_reach_box` check for a 3D classification `curve` over `interval`. Returns `None`
    /// when the curve has no certified reach box or inputs are non-finite / out of range.
    fn candidate_vertex_ordinals(
        &self,
        k: &Kernel,
        curve: &Curve,
        interval: &Extent1d,
        source_zone: f64,
        has_big_gaps: bool,
        loopuse_mask: Option<&[bool]>,
    ) -> Option<Vec<usize>> {
        if curve.dim() != 3
            || !source_zone.is_finite()
            || source_zone < 0.0
            || source_zone > BOUNDARY_MAX_COORD
        {
            return None;
        }
        if has_big_gaps && !self.tracks_big_gaps {
            return None;
        }
        let reach_box = crate::intersect::curve_class::p5::drop_reach_box(k, curve, interval)?;
        let box_max = reach_box.max_dimension().abs();
        if !box_max.is_finite() || box_max > BOUNDARY_MAX_COORD {
            return None;
        }
        let pad = source_zone + 2.0e-9 * (1.0 + box_max + source_zone);
        if !pad.is_finite() {
            return None;
        }
        let mut ords = self.vtx_index.boxes_in_box(&reach_box, pad);
        if has_big_gaps && !self.vtx_uncached_gaps.is_empty() {
            ords.extend_from_slice(&self.vtx_uncached_gaps);
            ords.sort_unstable();
            ords.dedup();
        }
        if let Some(mask) = loopuse_mask {
            ords.retain(|&ord| {
                self.vtx_loopuse
                    .get(ord)
                    .and_then(|&lu_idx| mask.get(lu_idx))
                    .copied()
                    .unwrap_or(false)
            });
        }
        Some(ords)
    }

    /// Sorted edge ordinals in `self.edges` that may pass `edge_solutions`'s `boxes_apart`
    /// check for a 3D `working` curve over `interval`. Returns `None` when `working` has no
    /// certified hull box or inputs are non-finite / out of range.
    #[allow(clippy::too_many_arguments)]
    fn candidate_edge_ordinals(
        &self,
        k: &Kernel,
        working: &Curve,
        interval: &Extent1d,
        source_zone: f64,
        source_edge_zone: Option<f64>,
        has_big_gaps: bool,
        loopuse_mask: Option<&[bool]>,
    ) -> Option<Vec<usize>> {
        if working.dim() != 3
            || !source_zone.is_finite()
            || source_zone < 0.0
            || source_zone > BOUNDARY_MAX_COORD
        {
            return None;
        }
        if has_big_gaps && !self.tracks_big_gaps {
            return None;
        }
        let eff_source_zone = match source_edge_zone {
            Some(z) if !z.is_finite() || z < 0.0 || z > BOUNDARY_MAX_COORD => return None,
            Some(z) if z > source_zone => z,
            _ => source_zone,
        };
        let contact = crate::geom::tol::contact_tol_3d(k);
        if !contact.is_finite() || contact < 0.0 || contact > BOUNDARY_MAX_COORD {
            return None;
        }
        let (s_lo, s_hi) = working.interval_hull_box(k, interval)?;
        if ![s_lo.x, s_lo.y, s_lo.z, s_hi.x, s_hi.y, s_hi.z]
            .iter()
            .all(|v| v.is_finite())
            || s_lo.x > s_hi.x
            || s_lo.y > s_hi.y
            || s_lo.z > s_hi.z
        {
            return None;
        }
        let s_scale = s_lo
            .x
            .abs()
            .max(s_hi.x.abs())
            .max(s_lo.y.abs())
            .max(s_hi.y.abs())
            .max(s_lo.z.abs())
            .max(s_hi.z.abs());
        if s_scale > BOUNDARY_MAX_COORD {
            return None;
        }
        let s_span = (s_hi.x - s_lo.x)
            .max(s_hi.y - s_lo.y)
            .max(s_hi.z - s_lo.z)
            .max(0.0);
        let s_reach = eff_source_zone.max(contact);
        let pad = s_reach + 2.0e-6 * (1.0 + s_span + s_scale + s_reach);
        if !pad.is_finite() {
            return None;
        }
        let mut s_ext = Extent3d::from_point(s_lo);
        s_ext.add_point(s_hi);
        let mut ords = self.edge_index.boxes_in_box(&s_ext, pad);
        if has_big_gaps && !self.edge_uncached_gaps.is_empty() {
            ords.extend_from_slice(&self.edge_uncached_gaps);
            ords.sort_unstable();
            ords.dedup();
        }
        if let Some(mask) = loopuse_mask {
            ords.retain(|&ord| {
                self.edge_loopuse
                    .get(ord)
                    .and_then(|&lu_idx| mask.get(lu_idx))
                    .copied()
                    .unwrap_or(false)
            });
        }
        Some(ords)
    }
}

/// Fetches or lazily builds a fresh [`FaceBoundaryIndex`] in `map` for `face` on `b`.
/// With `eager == false`, the first lookup on a face state records `SeenOnce` without
/// building an R-tree (zero overhead on 1-shot cuts), promoting to `Indexed` on the second
/// lookup; with `eager == true`, builds immediately.
pub(crate) fn get_or_build_face_boundary<'a>(
    map: &'a mut BTreeMap<FaceId, FaceBoundaryCacheEntry>,
    k: &Kernel,
    b: &Brep,
    face: FaceId,
    eager: bool,
    track_big_gaps: bool,
) -> Result<Option<&'a FaceBoundaryIndex>> {
    enum Action {
        ReturnIndexed,
        ReturnNone,
        Build,
        RecordSeenOnce,
    }
    if let Some(FaceBoundaryCacheEntry::Indexed(idx)) = map.get_mut(&face) {
        if track_big_gaps && idx.is_fresh(b) {
            idx.drop_known_gaps(b)?;
        }
    }
    let action = match map.get(&face) {
        Some(FaceBoundaryCacheEntry::Indexed(idx))
            if idx.is_fresh(b) && (!track_big_gaps || idx.tracks_big_gaps) =>
        {
            Action::ReturnIndexed
        }
        Some(FaceBoundaryCacheEntry::TooSmall(stamps)) if stamps.matches_boundary(b) => {
            Action::ReturnNone
        }
        Some(FaceBoundaryCacheEntry::SeenOnce(stamps)) if stamps.matches_boundary(b) => {
            Action::Build
        }
        _ if eager => Action::Build,
        _ => Action::RecordSeenOnce,
    };
    match action {
        Action::ReturnIndexed => match map.get(&face) {
            Some(FaceBoundaryCacheEntry::Indexed(idx)) => Ok(Some(idx)),
            _ => Ok(None),
        },
        Action::ReturnNone => Ok(None),
        Action::RecordSeenOnce => {
            map.insert(
                face,
                FaceBoundaryCacheEntry::SeenOnce(b.face_topology_stamps()),
            );
            Ok(None)
        }
        Action::Build => {
            let entry = match FaceBoundaryIndex::new(k, b, face, track_big_gaps)? {
                Some(idx) => FaceBoundaryCacheEntry::Indexed(Box::new(idx)),
                None => FaceBoundaryCacheEntry::TooSmall(b.face_topology_stamps()),
            };
            map.insert(face, entry);
            match map.get(&face) {
                Some(FaceBoundaryCacheEntry::Indexed(idx)) => Ok(Some(idx)),
                _ => Ok(None),
            }
        }
    }
}

/// What the classifications of many curves on the faces of one body learn of those faces and
/// keep for the next one ([`curve_on_classify_mut_keeping`]; not upstream, #36542): a blend
/// classifies every rail on the face beside its edge, and each asked every vertex, edge and
/// loop of that face again, so the rims of a plate cost the square of their count.
///
/// Each part names the write stamps it was read at and is read again once they have moved. A
/// face is only noted the first time, so a body whose faces are each asked once pays for a
/// reading of the stamps and nothing else.
#[derive(Default)]
pub struct FaceClassifyCaches {
    seams: BTreeMap<FaceId, SeenFace>,
    boundaries: BTreeMap<FaceId, FaceBoundaryCacheEntry>,
    points: BTreeMap<FaceId, FacePointCache>,
}

/// A face a curve was classified on: the stamps it was seen at and, once `asked`, whether it
/// has a seam edge ([`face_has_seam`]).
struct SeenFace {
    stamps: FaceTopologyStamps,
    asked: bool,
    seam: Option<bool>,
}

impl core::fmt::Debug for FaceClassifyCaches {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("FaceClassifyCaches")
            .field("faces", &self.seams.len())
            .field("boundaries", &self.boundaries.len())
            .field("points", &self.points.len())
            .finish()
    }
}

impl FaceClassifyCaches {
    /// Whether face `f` of `b` has a seam edge; `None` where it is not known: the face is seen
    /// for the first time since its boundary was last written, or its edges cannot be read.
    fn seam(&mut self, k: &Kernel, b: &Brep, f: FaceId) -> Option<bool> {
        match self.seams.get_mut(&f) {
            Some(seen) if seen.stamps.matches_boundary(b) => {
                if !seen.asked {
                    seen.asked = true;
                    seen.seam = face_has_seam(k, b, f);
                }
                seen.seam
            }
            _ => {
                let seen = SeenFace {
                    stamps: b.face_topology_stamps(),
                    asked: false,
                    seam: None,
                };
                self.seams.insert(f, seen);
                None
            }
        }
    }
}

/// The point cache of face `f` of `b` in `points`, made anew where its boundary was written
/// since; `None` where none can be made (the query then reads the face itself, and fails as it
/// would).
///
/// # Errors
///
/// A cancelled or unported query.
fn kept_points<'a>(
    points: &'a mut BTreeMap<FaceId, FacePointCache>,
    k: &Kernel,
    b: &Brep,
    f: FaceId,
) -> Result<Option<&'a FacePointCache>> {
    if points.get(&f).is_none_or(|c| !c.is_fresh(b)) {
        points.remove(&f);
        if let Some(made) = ignored(FacePointCache::new(k, b, f, true, OP_CLASSIFY))?.flatten() {
            points.insert(f, made);
        }
    }
    Ok(points.get(&f))
}

/// The lazy B-rep query state shared by classifications of the same face, or of faces of
/// one B-rep that does not change between them (keep features' walls). Only gap
/// caches are copied back: replacing the B-rep would also replace geometry ownership
/// and unrelated topology. Keep this state alive on error, since `CalcVertexFaceGap`
/// invalidates same-face siblings before attempting the projection.
#[derive(Default)]
pub struct CurveOnClassifyCache {
    snapshot: Option<Brep>,
    boundaries: BTreeMap<FaceId, FaceBoundaryCacheEntry>,
    eager_boundary: bool,
}

impl CurveOnClassifyCache {
    /// Marks this cache as serving multiple classifications on the same face (e.g.
    /// `classify_loops_cached`), enabling immediate [`FaceBoundaryIndex`] construction.
    pub(crate) fn set_eager_boundary(&mut self, eager: bool) {
        self.eager_boundary = eager;
    }

    /// The B-rep as the queries sharing this state have left it: a copy of `b` (sharing
    /// its surface caches) made on first use.
    pub(crate) fn snapshot(&mut self, k: &Kernel, b: &Brep) -> &mut Brep {
        classification_snapshot(&mut self.snapshot, k, b)
    }

    /// Copies back to `b` what one face of a healing pass left on the snapshot marked at
    /// `mark` ([`Brep::mark_gap_writes`]). When that is vertex/face gaps alone, only the gaps
    /// written are copied and the snapshot, equal to `b` again, stays for the next face.
    /// Otherwise, and without a mark (the face failed), the whole snapshot is compared
    /// ([`Self::apply_uv_trim_updates`]) and the next face starts on a new copy. The boundary
    /// indices are the face's own and never stay.
    pub(crate) fn finish_heal_face(&mut self, b: &mut Brep, mark: Option<&GapMark>) -> Result<()> {
        let mut cache = std::mem::take(self);
        if let (Some(snapshot), Some(mark)) = (&cache.snapshot, mark) {
            if let Some(ids) = snapshot.gaps_written(mark) {
                for id in ids {
                    let gap = snapshot.vertexuse(id)?.vertex_face_gap;
                    if b.vertexuse(id)?.vertex_face_gap != gap {
                        b.vertexuse_mut(id)?.vertex_face_gap = gap;
                    }
                }
                self.snapshot = cache.snapshot.take();
                return Ok(());
            }
        }
        cache.apply_uv_trim_updates(b)
    }

    /// Copy back what the classification's lazy queries left on its snapshot that
    /// upstream keeps on the face's B-rep: the gap caches ([`Self::apply_gap_updates`]),
    /// the edge uses' UV trim curves and the edge and vertex tolerances
    /// `SetUVTrimCurve` raised to fit them.
    pub fn apply_uv_trim_updates(self, b: &mut Brep) -> Result<()> {
        if let Some(snapshot) = &self.snapshot {
            for (id, eu) in snapshot.edgeuses().iter() {
                if b.edgeuse(id)?.uv_trim_curve.is_none() {
                    if let Some(trim) = eu.uv_trim_curve.as_ref() {
                        // The trim `SetUVTrimCurve` made on the snapshot, owned by its
                        // edge use there; an exact copy keeps that owner (a plain
                        // clone is another object, without owner;
                        // tangency-labs/solidcore#1678).
                        b.edgeuse_mut(id)?.uv_trim_curve = Some(trim.clone_for_evaluation()?);
                    }
                }
            }
            for (id, e) in snapshot.edges().iter() {
                if e.tolerance > b.edge(id)?.tolerance {
                    b.edge_mut(id)?.tolerance = e.tolerance;
                }
            }
            for (id, v) in snapshot.vertices().iter() {
                if v.tolerance > b.vertex(id)?.tolerance {
                    b.vertex_mut(id)?.tolerance = v.tolerance;
                }
            }
        }
        self.apply_gap_updates(b)
    }

    pub(crate) fn apply_gap_updates(self, b: &mut Brep) -> Result<()> {
        if let Some(snapshot) = self.snapshot {
            for (id, vu) in snapshot.vertexuses().iter() {
                if b.vertexuse(id)?.vertex_face_gap != vu.vertex_face_gap {
                    b.vertexuse_mut(id)?.vertex_face_gap = vu.vertex_face_gap;
                }
            }
            for (id, eu) in snapshot.edgeuses().iter() {
                if b.edgeuse(id)?.max_edge_face_gap != eu.max_edge_face_gap {
                    b.edgeuse_mut(id)?.max_edge_face_gap = eu.max_edge_face_gap;
                }
            }
        }
        Ok(())
    }
}

/// [`CurveOnClassifyCache::snapshot`] on the cache's field alone: `snapshot`, made from `b`
/// and counted on first use.
fn classification_snapshot<'a>(
    snapshot: &'a mut Option<Brep>,
    k: &Kernel,
    b: &Brep,
) -> &'a mut Brep {
    snapshot.get_or_insert_with(|| {
        k.work_counters.add_classification_snapshot();
        b.clone_sharing_surface_caches()
    })
}

/// `pVertex->GetVertexuseOfFace(pFace)->GetVertexFaceGap()->GetLength()`, 0 when the
/// vertex use has no vertex/face gap (`IntersectVertices`' `dMaxGap3d`), on the B-rep
/// snapshot `b` (which keeps the gap cache `GetVertexFaceGap` fills). `None` for a
/// vertex without a use on a face (upstream dereferences the null vertex use; part 5
/// reports the unresolved gap as invalid input).
fn vertex_face_gap_length(k: &Kernel, b: &mut Brep, v: VertexId, f: FaceId) -> Result<Option<f64>> {
    let Some(vu) = crate::topology::vertex::vertexuse_of_face(b, v, Some(f))? else {
        return Ok(None);
    };
    Ok(Some(
        crate::topology::vertexuse::vertex_face_gap(k, b, vu, false)?.map_or(0.0, |g| g.gap_3d),
    ))
}

/// The caller's [`ClassGeometry`] answering [`ClassGeometry::vertex_face_gap`] for the
/// vertices `IntersectVertices` intersects (their gaps computed from the B-rep, as
/// upstream's vertex pointers reach them); everything else, and the edits of its
/// surf/surf/surf block ([`ClassGeometryMut`]), is the caller's.
///
/// Every [`ClassGeometry`] and [`ClassGeometryMut`] method must be forwarded to `inner`
/// here, including any added later: a trait default would otherwise silently replace the
/// inner adapter's override.
struct WithVertexFaceGaps<'g, G, O> {
    inner: &'g mut G,
    gaps: Vec<(O, Option<f64>)>,
}

impl<G: ClassGeometry<O>, O: ClassObject> ClassGeometry<O> for WithVertexFaceGaps<'_, G, O> {
    fn curve(&self, o: O) -> Option<&Curve> {
        self.inner.curve(o)
    }
    fn intersect_curve(&self, o: O) -> Option<&Curve> {
        self.inner.intersect_curve(o)
    }
    fn surface(&self, o: O) -> Option<&Surface> {
        self.inner.surface(o)
    }
    fn volume(&self, o: O) -> Option<&crate::surface::volume::Volume> {
        self.inner.volume(o)
    }
    fn point(&self, o: O) -> Option<Point3> {
        self.inner.point(o)
    }
    fn classification_vertex_point(&self, vertex: O) -> Option<Point3> {
        self.inner.classification_vertex_point(vertex)
    }
    fn topology_zone_tol_3d(&self, object: O) -> Option<f64> {
        self.inner.topology_zone_tol_3d(object)
    }
    fn vertex_face_gap(&self, vertex: O, surface: &Surface, face: Option<O>) -> Option<f64> {
        match self.gaps.iter().find(|(h, _)| *h == vertex) {
            Some((_, gap)) => *gap,
            None => self.inner.vertex_face_gap(vertex, surface, face),
        }
    }
    fn topology_entity(&self, object: O) -> Option<(&Brep, EntityRef)> {
        self.inner.topology_entity(object)
    }
    fn topology_handle(&self, entity: EntityRef) -> Option<O> {
        self.inner.topology_handle(entity)
    }
    fn owner_of(
        &self,
        owner: crate::geom::object::ObjectRef,
    ) -> Option<crate::geom::object::ObjectRef> {
        self.inner.owner_of(owner)
    }
}

impl<G: ClassGeometryMut<O>, O: ClassObject> ClassGeometryMut<O> for WithVertexFaceGaps<'_, G, O> {
    fn curve_mut(&mut self, o: O) -> Option<&mut Curve> {
        self.inner.curve_mut(o)
    }
    fn topology_entity_mut(&mut self, o: O) -> Option<(&mut Brep, EntityRef)> {
        self.inner.topology_entity_mut(o)
    }
    fn set_filleting_edge_curve(&mut self, edge: O, curve: Curve) -> Result<()> {
        self.inner.set_filleting_edge_curve(edge, curve)
    }
    fn topology_entity_for_query(&mut self, o: O) -> Option<(&mut Brep, EntityRef)> {
        self.inner.topology_entity_for_query(o)
    }
}

/// Attempts to certify `vertex_face_gap <= tol_floor` (exact single-point bound) on a
/// procedural surface via its certified B-spline net so `vertex_big_gap_tolerance`
/// (`gap > tolerance`) is proven false without solving exact `S`.
fn certified_vertex_face_gap_below(
    k: &Kernel,
    b: &Brep,
    v: VertexId,
    f: FaceId,
    tol_floor: f64,
) -> Result<Option<f64>> {
    if !k.memoize_curve_caches {
        return Ok(None);
    }
    let Some(vu) = crate::topology::vertex::vertexuse_of_face(b, v, Some(f))? else {
        return Ok(None);
    };
    if b.vertexuse(vu)?.vertex_face_gap.is_init()
        || !crate::topology::vertexuse::has_vertex_face_gap(b, vu)?
    {
        return Ok(None);
    }
    let Some(surface) = b.face(f)?.surface.as_ref() else {
        return Ok(None);
    };
    let Some(bound) = crate::heal::gap::certified_net_bound(k, surface) else {
        return Ok(None);
    };
    if bound > tol_floor {
        return Ok(None);
    }
    let v_pt = b.vertex(v)?.point;
    let mut witnesses = Vec::new();
    let vu_uv = b.vertexuse(vu)?.uv_point;
    if vu_uv.x.is_finite() && vu_uv.y.is_finite() {
        witnesses.push(vu_uv);
    }
    if let Some(eu) = crate::topology::vertexuse::edgeuse(b, vu)? {
        if let (Some(e), Some(trim)) = (eu1::edge(b, eu)?, b.edgeuse(eu)?.uv_trim_curve.as_ref()) {
            let ivl = b.edge(e)?.interval;
            for t in [ivl.min(), ivl.max()] {
                if trim.natural_interval().contains_value(t, EFF_ZERO) {
                    if let Some(p) = ignored(trim.evaluate_point(k, t))? {
                        witnesses.push(Point2::new(p.x, p.y));
                    }
                }
            }
        }
    }
    crate::heal::gap::certified_pt_srf_upper_bound(k, surface, v_pt, &witnesses, bound, tol_floor)
}

/// Net-accelerated sampled upper bound for `max_edge_face_gap <= tol_floor` on a
/// procedural surface: bounds the same 20 sample parameters that `max_edge_face_gap`
/// measures via the face's certified B-spline net so `IntersectEdges` (`gap > tolerance`)
/// avoids solving exact `S` when every sample is already bounded `<= tol_floor`.
///
/// This is a sampled measurement matching `max_edge_face_gap`, NOT a full-span curve
/// enclosure (`docs/validity-and-tolerances.md` §10).
fn sampled_edge_face_gap_below_on_net(
    k: &Kernel,
    b: &Brep,
    face: FaceId,
    edge: EdgeId,
    eu: EdgeuseId,
    tol_floor: f64,
) -> Result<Option<f64>> {
    if !k.memoize_curve_caches {
        return Ok(None);
    }
    if b.edgeuse(eu)?.max_edge_face_gap.is_init() || !eu1::has_edge_face_gap(b, eu)? {
        return Ok(None);
    }
    let Some(surface) = b.face(face)?.surface.as_ref() else {
        return Ok(None);
    };
    let Some(bound) = crate::heal::gap::certified_net_bound(k, surface) else {
        return Ok(None);
    };
    if bound > tol_floor {
        return Ok(None);
    }
    let rec = b.edge(edge)?;
    let interval = rec.interval;
    if interval.min() == interval.max() {
        return Ok(None);
    }
    let Some(curve) = rec.curve.as_ref() else {
        return Ok(None);
    };
    let uv_trim = match b.edgeuse(eu)?.uv_trim_curve.as_ref() {
        Some(t) => Some(t),
        None => match eu1::mate(b, eu)? {
            Some(m) => b.edgeuse(m)?.uv_trim_curve.as_ref(),
            None => None,
        },
    };
    let xsect_tol = crate::geom::tol::context_xsect_tol_3d(
        k,
        None,
        crate::geom::tol::SmallTopoType::NormalSize,
    );
    let mut gf = crate::heal::gap::GapFunction::crv_srf(xsect_tol, curve, &interval, surface, 20);
    gf.sampled_crv_srf_upper_bound_on_net(k, uv_trim, bound, tol_floor)
}

/// Resolve stored edge data and its optional gap on this face, on the face's B-rep
/// (whose gap cache `GetMaxEdgeFaceGap` fills).
fn boundary_edge<O: ClassObject>(
    k: &Kernel,
    objects: &mut impl CurveOnClassifyBrep<O>,
    face: FaceId,
    edge: EdgeId,
    has_big_gaps: bool,
    seam_free: bool,
    big_gap_source_zone: Option<f64>,
) -> Result<BoundaryEdge<O>> {
    let seam = if seam_free {
        None
    } else {
        seam_ends(k, objects.brep(), edge, face)?
    };
    let face_gap = if has_big_gaps {
        match crate::topology::edge::edgeuse_of_face(objects.brep(), edge, Some(face))? {
            Some(eu) => {
                let sampled_net_gap = if let Some(source_zone) = big_gap_source_zone {
                    let edge_zone = objects.brep().edge(edge)?.tolerance;
                    let summed =
                        crate::geom::tol::xsect_tol_3d_from_zones(k, edge_zone, source_zone);
                    let tol_floor = if seam.is_none() {
                        summed
                    } else {
                        source_zone.min(summed)
                    };
                    sampled_edge_face_gap_below_on_net(
                        k,
                        objects.brep(),
                        face,
                        edge,
                        eu,
                        tol_floor,
                    )?
                } else {
                    None
                };
                match sampled_net_gap {
                    Some(upper) => Some(upper),
                    None => {
                        eu1::max_edge_face_gap(k, objects.brep_mut(), eu, false)?.map(|g| g.gap_3d)
                    }
                }
            }
            None => None,
        }
    } else {
        None
    };
    let record = objects.brep().edge(edge)?;
    if record.curve.is_none() {
        return Err(SolidError::query(OP_CURVE, QueryFailure::EdgeWithoutCurve));
    }
    Ok(BoundaryEdge {
        edge: objects.edge(edge),
        curve: objects.edge_curve(edge),
        interval: record.interval,
        zone_tol_3d: record.tolerance,
        face_gap,
        // (a face known to have no seam edge has no seam to find)
        seam,
    })
}

/// Not upstream: for a seam of `face` (the face on both sides of `edge`), its two ends
/// that bound material: a vertex that is no pole of the face
/// ([`crate::topology::vertex::inside_face`]), with its point and tolerance
/// (docs/booleans.md, "Seams and poles"). `None` for an edge that is no seam.
fn seam_ends(k: &Kernel, b: &Brep, edge: EdgeId, face: FaceId) -> Result<Option<SeamEnds>> {
    k.work_counters.add_seam_test();
    if !crate::topology::edge::face_on_both_sides(b, edge, face)? {
        return Ok(None);
    }
    let (first, second) = crate::topology::edge::start_end_vertices(b, edge)?;
    let mut ends = [None, None];
    for (slot, v) in ends.iter_mut().zip([first, second]) {
        let Some(v) = v else { continue };
        k.work_counters.add_seam_test();
        if !crate::topology::vertex::inside_face(b, v, face)? {
            *slot = Some((
                b.vertex(v)?.point,
                crate::topology::vertex::tolerance(b, v)?,
            ));
        }
    }
    Ok(Some(ends))
}

/// The caller's classification objects `inner` over a private copy `snapshot` of the
/// face's B-rep `brep` (see the module Deviations: a temporary stand-in for callers that
/// hold only `&Brep`).
///
/// The topology hooks forward to the caller's geometry, with `brep`'s entities
/// resolved in the snapshot (and the snapshot's handles and B-rep id looked up as
/// `brep`'s), so the topology members the classification calls read the B-rep as
/// upstream's calls leave it. Through [`ClassGeometryMut`] the face queries of
/// `ClassifyFaceInterval` edit the snapshot, as upstream's `const` members edit the
/// face's B-rep. Entities of another B-rep resolve as the caller's geometry resolves
/// them (read-only). The UV trim curves the classification makes on the snapshot are
/// unknown to `inner`; they are carried with the classification
/// ([`CurveOnClassifyBrep::keeps_made_trim`]).
pub(crate) struct SnapshotObjects<'g, G> {
    inner: &'g G,
    brep: &'g Brep,
    snapshot: &'g mut Brep,
}

impl<'g, G> SnapshotObjects<'g, G> {
    /// `inner` over `brep`, classifying on `snapshot` (a copy of `brep` sharing its
    /// surface caches, [`Brep::clone_sharing_surface_caches`]).
    pub(crate) fn new(inner: &'g G, brep: &'g Brep, snapshot: &'g mut Brep) -> Self {
        Self {
            inner,
            brep,
            snapshot,
        }
    }
    /// `b` as the caller's geometry knows it: the snapshot stands for `brep`.
    fn caller_brep<'a>(&'a self, b: &'a Brep) -> &'a Brep {
        if core::ptr::eq(b, &raw const *self.snapshot) {
            self.brep
        } else {
            b
        }
    }
    /// An entity the caller's geometry resolved, with `brep`'s moved to the snapshot.
    fn in_snapshot<'a>(
        &'a self,
        r: Option<(&'a Brep, EntityRef)>,
    ) -> Option<(&'a Brep, EntityRef)> {
        match r {
            Some((b, e)) if core::ptr::eq(b, self.brep) => Some((&*self.snapshot, e)),
            other => other,
        }
    }
}

impl<O: ClassObject, G: ClassGeometry<O>> ClassGeometry<O> for SnapshotObjects<'_, G> {
    fn curve(&self, o: O) -> Option<&Curve> {
        self.inner.curve(o)
    }
    fn intersect_curve(&self, o: O) -> Option<&Curve> {
        self.inner.intersect_curve(o)
    }
    fn surface(&self, o: O) -> Option<&Surface> {
        self.inner.surface(o)
    }
    fn volume(&self, o: O) -> Option<&crate::surface::volume::Volume> {
        self.inner.volume(o)
    }
    fn point(&self, o: O) -> Option<Point3> {
        self.inner.point(o)
    }
    fn classification_vertex_point(&self, vertex: O) -> Option<Point3> {
        self.inner.classification_vertex_point(vertex)
    }
    fn topology_zone_tol_3d(&self, object: O) -> Option<f64> {
        // `SmTol::GetZoneTol3d` of an entity of the face's B-rep reads it as the
        // classification has left it: the trimmed cache it builds on the snapshot
        // (`smsurf_GetSurfaceCache`, upstream on the face's own B-rep) can raise vertex
        // and edge tolerances
        match self.inner.topology_entity(object) {
            Some((b, e)) if core::ptr::eq(b, self.brep) => {
                let s: &Brep = self.snapshot;
                match e {
                    EntityRef::Vertex(v) => s.vertex(v).ok().map(|v| v.tolerance),
                    EntityRef::Edge(ed) => s.edge(ed).ok().map(|ed| ed.tolerance),
                    EntityRef::Face(f) => s.face(f).ok().map(|f| f.tolerance),
                    _ => self.inner.topology_zone_tol_3d(object),
                }
            }
            _ => self.inner.topology_zone_tol_3d(object),
        }
    }
    fn vertex_face_gap(&self, vertex: O, surface: &Surface, face: Option<O>) -> Option<f64> {
        self.inner.vertex_face_gap(vertex, surface, face)
    }
    fn topology_entity(&self, object: O) -> Option<(&Brep, EntityRef)> {
        self.in_snapshot(self.inner.topology_entity(object))
    }
    fn topology_handle(&self, entity: EntityRef) -> Option<O> {
        self.inner.topology_handle(entity)
    }
    fn topology_handle_in(&self, brep: &Brep, entity: EntityRef) -> Option<O> {
        self.inner
            .topology_handle_in(self.caller_brep(brep), entity)
    }
    fn topology_intersector_mate(&self, ti: O, entity: O) -> Option<Option<O>> {
        self.inner.topology_intersector_mate(ti, entity)
    }
    fn brep_id(&self, brep: &Brep) -> Option<crate::topology::BrepId> {
        self.inner.brep_id(self.caller_brep(brep))
    }
    fn owner_entity(&self, owner: crate::geom::object::ObjectRef) -> Option<(&Brep, EntityRef)> {
        self.in_snapshot(self.inner.owner_entity(owner))
    }
    fn owner_of(
        &self,
        owner: crate::geom::object::ObjectRef,
    ) -> Option<crate::geom::object::ObjectRef> {
        self.inner.owner_of(owner)
    }
}

impl<O: ClassObject, G: CurveOnClassifyObjects<O>> CurveOnClassifyObjects<O>
    for SnapshotObjects<'_, G>
{
    fn face(&self, f: FaceId) -> O {
        self.inner.face(f)
    }
    fn vertex(&self, v: VertexId) -> O {
        self.inner.vertex(v)
    }
    fn edge(&self, e: EdgeId) -> O {
        self.inner.edge(e)
    }
    fn vertexuse(&self, vu: VertexuseId) -> O {
        self.inner.vertexuse(vu)
    }
    fn edgeuse(&self, eu: EdgeuseId) -> O {
        self.inner.edgeuse(eu)
    }
    fn edge_curve(&self, e: EdgeId) -> O {
        self.inner.edge_curve(e)
    }
    fn trim_curve(&self, eu: EdgeuseId) -> O {
        self.inner.trim_curve(eu)
    }
    fn face_surface(&self, f: FaceId) -> Option<O> {
        self.inner.face_surface(f)
    }
    fn loop_id(&self, tgt_loop: O) -> Option<LoopId> {
        self.inner.loop_id(tgt_loop)
    }
    fn direct_brep_boundary(&self) -> bool {
        self.inner.direct_brep_boundary()
    }
}

impl<O: ClassObject, G: ClassGeometry<O>> ClassGeometryMut<O> for SnapshotObjects<'_, G> {
    fn curve_mut(&mut self, _o: O) -> Option<&mut Curve> {
        // the classification curve is the caller's (read-only); ClassifyFaceInterval
        // does not edit it
        None
    }
    fn topology_entity_mut(&mut self, o: O) -> Option<(&mut Brep, EntityRef)> {
        match self.inner.topology_entity(o) {
            Some((b, e)) if core::ptr::eq(b, self.brep) => Some((&mut *self.snapshot, e)),
            _ => None,
        }
    }
}

impl<G> FaceBrep for SnapshotObjects<'_, G> {
    fn brep(&self) -> &Brep {
        self.snapshot
    }
}

impl<O: ClassObject, G: CurveOnClassifyObjects<O>> CurveOnClassifyBrep<O>
    for SnapshotObjects<'_, G>
{
    fn brep_mut(&mut self) -> &mut Brep {
        self.snapshot
    }
    fn classify_surface(&self, f: FaceId) -> Result<Option<&Surface>> {
        // the caller's surface: its handles and gap lookups know that one
        Ok(self.brep.face(f)?.surface.as_ref())
    }
    fn keeps_made_trim(&self, eu: EdgeuseId) -> Result<bool> {
        Ok(eu1::uv_trim_curve(self.brep, eu)?.0.is_none())
    }
}

/// The classification objects `inner` (`&G` or `&mut G`) plus the UV trim curves the
/// classification made that `inner` cannot resolve (`trims`: their handles and curves;
/// empty for an adapter over the face's own B-rep).
///
/// `IntersectTSBound`'s `pVertexuse->ComputeUVPoint(sUV)` (SmCurveClass.cpp:15964,
/// `bOKToMakeUVTrimCurve = TRUE`) makes the missing UV trim curves of the vertex use's
/// edge use and its predecessor (`NormalizedEvaluate(.., bOKToMakeUVTrimCurve)`,
/// SmVertexuse.cpp:223-226) on the face's B-rep, so the edge use pass after it
/// (`pEU->GetUVTrimCurve(); NER(..)`, SmCurveClass.cpp:16092) and the interval
/// classification see them.
///
/// Every [`ClassGeometry`] and [`ClassGeometryMut`] method must be forwarded to
/// `inner` here, including any added later.
struct WithMadeTrimCurves<'t, O, R> {
    inner: R,
    trims: &'t [(O, Curve)],
}

impl<O: ClassObject, R: core::ops::Deref> ClassGeometry<O> for WithMadeTrimCurves<'_, O, R>
where
    R::Target: ClassGeometry<O>,
{
    fn curve(&self, o: O) -> Option<&Curve> {
        match self.trims.iter().find(|(h, _)| *h == o) {
            Some((_, c)) => Some(c),
            None => self.inner.curve(o),
        }
    }
    fn intersect_curve(&self, o: O) -> Option<&Curve> {
        if self.trims.iter().any(|(h, _)| *h == o) {
            return None;
        }
        self.inner.intersect_curve(o)
    }
    fn surface(&self, o: O) -> Option<&Surface> {
        self.inner.surface(o)
    }
    fn volume(&self, o: O) -> Option<&crate::surface::volume::Volume> {
        self.inner.volume(o)
    }
    fn point(&self, o: O) -> Option<Point3> {
        self.inner.point(o)
    }
    fn classification_vertex_point(&self, vertex: O) -> Option<Point3> {
        self.inner.classification_vertex_point(vertex)
    }
    fn topology_zone_tol_3d(&self, object: O) -> Option<f64> {
        self.inner.topology_zone_tol_3d(object)
    }
    fn vertex_face_gap(&self, vertex: O, surface: &Surface, face: Option<O>) -> Option<f64> {
        self.inner.vertex_face_gap(vertex, surface, face)
    }
    fn topology_entity(&self, object: O) -> Option<(&Brep, EntityRef)> {
        self.inner.topology_entity(object)
    }
    fn topology_handle(&self, entity: EntityRef) -> Option<O> {
        self.inner.topology_handle(entity)
    }
    fn topology_handle_in(&self, brep: &Brep, entity: EntityRef) -> Option<O> {
        self.inner.topology_handle_in(brep, entity)
    }
    fn topology_intersector_mate(&self, ti: O, entity: O) -> Option<Option<O>> {
        self.inner.topology_intersector_mate(ti, entity)
    }
    fn brep_id(&self, brep: &Brep) -> Option<crate::topology::BrepId> {
        self.inner.brep_id(brep)
    }
    fn owner_entity(&self, owner: crate::geom::object::ObjectRef) -> Option<(&Brep, EntityRef)> {
        self.inner.owner_entity(owner)
    }
    fn owner_of(
        &self,
        owner: crate::geom::object::ObjectRef,
    ) -> Option<crate::geom::object::ObjectRef> {
        self.inner.owner_of(owner)
    }
}

impl<O: ClassObject, R: core::ops::DerefMut> ClassGeometryMut<O> for WithMadeTrimCurves<'_, O, R>
where
    R::Target: ClassGeometryMut<O>,
{
    fn curve_mut(&mut self, o: O) -> Option<&mut Curve> {
        self.inner.curve_mut(o)
    }
    fn topology_entity_mut(&mut self, o: O) -> Option<(&mut Brep, EntityRef)> {
        self.inner.topology_entity_mut(o)
    }
}

/// The start of an `SmTemporaryChangeValue<SmObject*>(pSurface->m_pOwner, NULL)` scope
/// on the snapshot's face `f`: its surface loses its owner (so `GetFace()` finds no face
/// and the system zone tolerance applies), recorded on the B-rep
/// ([`Brep::begin_surface_owner_cleared`]); [`restore_surface_owner`] ends it.
fn clear_surface_owner(snapshot: &mut Brep, f: FaceId) -> Result<Option<fp2::RescueSurfaceOwner>> {
    let rescue = snapshot
        .face(f)?
        .surface
        .as_ref()
        .map(fp2::RescueSurfaceOwner::new);
    if let Some(s) = snapshot.face_mut(f)?.surface.as_mut() {
        s.set_owner(None);
    }
    snapshot.begin_surface_owner_cleared(f);
    Ok(rescue)
}

/// The end of a [`clear_surface_owner`] scope: the owner and face tolerance come back.
fn restore_surface_owner(
    snapshot: &mut Brep,
    f: FaceId,
    rescue: Option<fp2::RescueSurfaceOwner>,
) -> Result<()> {
    snapshot.end_surface_owner_cleared(f);
    if let (Some(rescue), Some(s)) = (rescue, snapshot.face_mut(f)?.surface.as_mut()) {
        rescue.restore(s);
    }
    snapshot.sync_face_surface_tolerance(f)
}

/// Build real ordered topology views; only handle identity is caller-specific.
/// UV computation uses the existing vertexuse port on the face's B-rep; the UV trim
/// curves it makes that `objects` cannot resolve are added to `made_trims`.
fn boundary_loops<O: ClassObject>(
    k: &Kernel,
    objects: &mut impl CurveOnClassifyBrep<O>,
    made_trims: &mut Vec<(O, Curve)>,
    face: FaceId,
    cached: bool,
) -> Result<Vec<BoundaryLoop<O>>> {
    let fu = fp2::upward_faceuse(objects.brep(), face)?
        .ok_or_else(|| SolidError::query(OP_CURVE, QueryFailure::FaceWithoutFaceuse))?;
    let loopuses = objects.brep().faceuse(fu)?.loopuses.clone();
    let mut loops = Vec::new();
    for lu in loopuses {
        let mut vertices = Vec::new();
        for vu in loopuse::vertexuses(objects.brep(), lu, None)? {
            let vu = vu.ok_or_else(|| {
                SolidError::query(OP_CURVE, QueryFailure::LoopuseWithoutVertexuse)
            })?;
            let b = objects.brep();
            let vertex = b
                .vertexuse(vu)?
                .vertex
                .ok_or_else(|| SolidError::query(OP_CURVE, QueryFailure::VertexuseWithoutVertex))?;
            let record = b.vertex(vertex)?;
            let (point, zone_tol_3d) = (record.point, record.tolerance);
            // Cached traversal supplies its own UV only for visited vertices.
            let uv = if cached {
                Point2::UNDEF
            } else {
                ignored(crate::topology::vertexuse::compute_uv_point(
                    k,
                    objects.brep_mut(),
                    vu,
                    true,
                ))?
                .unwrap_or(Point2::UNDEF)
            };
            vertices.push(BoundaryVertex {
                vertexuse: objects.vertexuse(vu),
                vertex: objects.vertex(vertex),
                uv,
                point,
                zone_tol_3d,
            });
        }
        let mut edges = Vec::new();
        for eu in loopuse::edgeuses(objects.brep(), lu, None, None)? {
            let edge = objects.brep().edgeuse(eu)?.edge.ok_or_else(|| {
                crate::error::Failure::new(OP_CURVE, QueryFailure::EdgeuseWithoutEdge)
                    .with_status(crate::error::SM_ERR_NULL_POINTER)
                    .into_error()
            })?;
            // the trim curve as of now: ComputeUVPoint above may have made it
            let (trim, owner) = eu1::uv_trim_curve(objects.brep(), eu)?;
            let trim_curve = match (trim, owner) {
                (Some(trim), Some(owner)) => {
                    let handle = objects.trim_curve(owner);
                    if objects.keeps_made_trim(eu)? && !made_trims.iter().any(|(h, _)| *h == handle)
                    {
                        made_trims.push((handle, trim.clone()));
                    }
                    Some(handle)
                }
                _ => None,
            };
            edges.push(BoundaryEdgeuse {
                edgeuse: objects.edgeuse(eu),
                edge: boundary_edge(k, objects, face, edge, false, false, None)?,
                trim_curve,
            });
        }
        loops.push(BoundaryLoop { vertices, edges });
    }
    Ok(loops)
}

/// `SmFace::CurveOnClassify`: splits the curve of `cc` into intervals at its
/// intersections with the face boundary (the trim curves of a 2D curve, else the face's
/// vertices and edges, redone once when the intersection changed the curve) and
/// classifies each interval in, out or on the face (by the interval end
/// classifications, or by point classification with `do_point_classify`). Returns
/// `pbOptModifiedCurve`: whether the curve was modified and the classification rebuilt.
///
/// Runs on a private copy of `b` (module Deviations); callers that can lend the face's
/// B-rep mutably use [`curve_on_classify_mut`].
///
/// # Errors
///
/// [`SolidError::Unported`]: the boundary intersections and interval classification (see
/// the module Deviations); `SM_ERR` when the trim boundary intersection fails;
/// [`SolidError::InvalidInput`] for a classification without (resolvable) curve or an
/// unresolvable target loop.
#[allow(clippy::fn_params_excessive_bools)] // upstream's SmBoolean arguments
pub fn curve_on_classify<O: ClassObject>(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    objects: &impl CurveOnClassifyObjects<O>,
    do_point_classify: bool,
    cc: &mut CurveClassification<O>,
    has_big_gaps: bool,
    do_check_3d: bool,
    uv_space_okay: bool,
) -> Result<bool> {
    curve_on_classify_cached(
        k,
        b,
        f,
        objects,
        do_point_classify,
        cc,
        has_big_gaps,
        do_check_3d,
        uv_space_okay,
        &mut CurveOnClassifyCache::default(),
    )
}

/// Whether at least one of the [`FaceBoundaryIndex`] queries (vertex reach-box via
/// `drop_reach_box` on `cc.curve()`, or edge hull-box via `interval_hull_box` on the
/// working intersection curve) supports the curve kind of `cc`, so building both boundary
/// trees is not wasted on unsupported kinds such as a healer bisector's `CrvOnSurf` or
/// on 2D UV classifications.
fn source_curve_supports_boundary_index<O: ClassObject>(
    objects: &impl CurveOnClassifyObjects<O>,
    cc: &CurveClassification<O>,
) -> bool {
    let Some(handle) = cc.curve() else {
        return false;
    };
    let vertex_eligible = objects.curve(handle).is_some_and(|c| {
        c.dim() == 3
            && match c.kind() {
                CurveKind::Line(_)
                | CurveKind::Ellipse(_)
                | CurveKind::Hyperbola(_)
                | CurveKind::Parabola(_) => true,
                CurveKind::BSpline(bs) => {
                    !(bs.degree().ok() == Some(2) && bs.is_rational().ok() == Some(true))
                }
                _ => false,
            }
    });
    if vertex_eligible {
        return true;
    }
    objects
        .intersect_curve(handle)
        .or_else(|| objects.curve(handle))
        .is_some_and(|c| {
            c.dim() == 3
                && matches!(
                    c.kind(),
                    CurveKind::Line(_) | CurveKind::BSpline(_) | CurveKind::Ellipse(_)
                )
        })
}

/// The same classification with explicit query state (the private copy of `b` it runs
/// on), shared by the healer's seam directions and retained even when the
/// classification returns an error.
#[allow(clippy::fn_params_excessive_bools)] // upstream's SmBoolean arguments
pub fn curve_on_classify_cached<O: ClassObject>(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    objects: &impl CurveOnClassifyObjects<O>,
    do_point_classify: bool,
    cc: &mut CurveClassification<O>,
    has_big_gaps: bool,
    do_check_3d: bool,
    uv_space_okay: bool,
    cache: &mut CurveOnClassifyCache,
) -> Result<bool> {
    let CurveOnClassifyCache {
        snapshot,
        boundaries,
        eager_boundary,
    } = cache;
    let snap = classification_snapshot(snapshot, k, b);
    let seam_free = cc.seam_hint() == Some((objects.face(f), false));
    let boundary_index = if k.memoize_curve_caches
        && seam_free
        && objects.direct_brep_boundary()
        && (!cc.tgt_loops_only() || !cc.tgt_loops().is_empty())
        && source_curve_supports_boundary_index(objects, cc)
    {
        get_or_build_face_boundary(boundaries, k, snap, f, *eager_boundary, has_big_gaps)?
    } else {
        None
    };
    curve_on_classify_body(
        k,
        f,
        &mut SnapshotObjects::new(objects, b, snap),
        do_point_classify,
        cc,
        has_big_gaps,
        do_check_3d,
        uv_space_okay,
        None,
        boundary_index,
        None,
    )
}

/// [`curve_on_classify`] on the face's own B-rep (`objects`' [`FaceBrep::brep`]): the
/// UV trim curves `ComputeUVPoint` / `GetOrCreateUVTrimCurve` make, the gap caches
/// `GetVertexFaceGap` / `GetMaxEdgeFaceGap` fill, the trimmed surface cache and the
/// tolerance growth it brings, and the edits of `ClassifyFaceInterval`'s face queries
/// stay on that B-rep, made in upstream's order.
///
/// # Errors
///
/// As [`curve_on_classify`].
#[allow(clippy::fn_params_excessive_bools)] // upstream's SmBoolean arguments
pub fn curve_on_classify_mut<O: ClassObject>(
    k: &Kernel,
    f: FaceId,
    objects: &mut impl CurveOnClassifyBrep<O>,
    do_point_classify: bool,
    cc: &mut CurveClassification<O>,
    has_big_gaps: bool,
    do_check_3d: bool,
    uv_space_okay: bool,
) -> Result<bool> {
    curve_on_classify_mut_with_seams(
        k,
        f,
        objects,
        do_point_classify,
        cc,
        has_big_gaps,
        do_check_3d,
        uv_space_okay,
        None,
    )
}

/// [`curve_on_classify_mut`] for one of many curves on the faces of a body that stay as they
/// are between them (not upstream, #36542): what a classification reads of a whole face (its
/// seams, a search of its vertices and edges, one of its loops) is kept in `caches` for the
/// next curve on that face, which then meets only the vertices, edges and loops near it, in the
/// face's own order. The same intervals as [`curve_on_classify_mut`]'s.
///
/// # Errors
///
/// As [`curve_on_classify_mut`].
#[allow(clippy::fn_params_excessive_bools, clippy::too_many_arguments)] // upstream's arguments
pub fn curve_on_classify_mut_keeping<O: ClassObject>(
    k: &Kernel,
    f: FaceId,
    objects: &mut impl CurveOnClassifyBrep<O>,
    do_point_classify: bool,
    cc: &mut CurveClassification<O>,
    has_big_gaps: bool,
    do_check_3d: bool,
    uv_space_okay: bool,
    caches: &mut FaceClassifyCaches,
) -> Result<bool> {
    let keeps = k.memoize_curve_caches && objects.direct_brep_boundary();
    let seam = if keeps {
        caches.seam(k, objects.brep(), f)
    } else {
        None
    };
    let FaceClassifyCaches {
        boundaries, points, ..
    } = caches;
    let boundary = if seam == Some(false)
        && (!cc.tgt_loops_only() || !cc.tgt_loops().is_empty())
        && source_curve_supports_boundary_index(objects, cc)
    {
        get_or_build_face_boundary(boundaries, k, objects.brep(), f, true, has_big_gaps)?
    } else {
        None
    };
    // (a face too small for the search of its boundary needs none of its loops either)
    let points = if boundary.is_some() {
        kept_points(points, k, objects.brep(), f)?
    } else {
        None
    };
    let (earlier, earlier_own) = (cc.seam_hint(), cc.own_edge());
    cc.set_seam_hint(seam.map(|s| (objects.face(f), s)));
    cc.set_own_edge(None);
    let result = curve_on_classify_body(
        k,
        f,
        objects,
        do_point_classify,
        cc,
        has_big_gaps,
        do_check_3d,
        uv_space_okay,
        None,
        boundary,
        points,
    );
    cc.set_seam_hint(earlier);
    cc.set_own_edge(earlier_own);
    result
}

/// Not upstream: whether face `f` has a seam edge (an edge with the face on both sides,
/// [`crate::topology::edge::face_on_both_sides`]); `None` where its edges cannot be read,
/// so the vertices and edges test for themselves as before.
pub(crate) fn face_has_seam(k: &Kernel, b: &Brep, f: FaceId) -> Option<bool> {
    let mut seam = false;
    for e in face_edges(b, f, false, None).ok()? {
        k.work_counters.add_seam_test();
        seam = seam || crate::topology::edge::face_on_both_sides(b, e, f).ok()?;
    }
    Some(seam)
}

/// Not upstream: [`curve_on_classify_mut`] told whether face `f` has a seam edge
/// ([`face_has_seam`]; `None`: not known, and every edge and vertex is asked as in
/// [`curve_on_classify_mut`]). A face's seam is one of its own edges, and a pole's edges
/// are all seams, so on a face without one no edge is a seam and no vertex a pole: their
/// tests are skipped instead of each asking again (#18705). The classification's earlier
/// hint is restored before returning.
///
/// # Errors
///
/// As [`curve_on_classify_mut`].
#[allow(clippy::fn_params_excessive_bools, clippy::too_many_arguments)]
pub fn curve_on_classify_mut_with_seams<O: ClassObject>(
    k: &Kernel,
    f: FaceId,
    objects: &mut impl CurveOnClassifyBrep<O>,
    do_point_classify: bool,
    cc: &mut CurveClassification<O>,
    has_big_gaps: bool,
    do_check_3d: bool,
    uv_space_okay: bool,
    face_has_seam_known: Option<bool>,
) -> Result<bool> {
    curve_on_classify_mut_with_seams_and_own_edge(
        k,
        f,
        objects,
        do_point_classify,
        cc,
        has_big_gaps,
        do_check_3d,
        uv_space_okay,
        face_has_seam_known,
        None,
    )
}

/// [`curve_on_classify_mut_with_seams`], when the curve being classified is already known to be
/// boundary edge `own_edge` of face `f` (as in a coincident face-pair intersection). Restricting
/// the self-classification of `own_edge` on its own face to `own_edge`, its endpoints, and edges
/// of `f` adjacent to those endpoints preserves tangent-corner overlaps while preventing an
/// unrelated vertex or parallel edge of `f` across a narrow `(1e-5, 2e-5]` gap from falsely
/// splitting `own_edge` on its own face. A point or a range of `own_edge` on such an adjacent
/// edge that lies in their run to the vertex they share, proved within the tolerance, is
/// their contact at that vertex ([`crate::intersect::curve_class::shared_vertex_run`],
/// #15417): the classification names `own_edge` for this run, and its earlier value is
/// restored before returning.
#[allow(clippy::fn_params_excessive_bools, clippy::too_many_arguments)]
pub(crate) fn curve_on_classify_mut_with_seams_and_own_edge<O: ClassObject>(
    k: &Kernel,
    f: FaceId,
    objects: &mut impl CurveOnClassifyBrep<O>,
    do_point_classify: bool,
    cc: &mut CurveClassification<O>,
    has_big_gaps: bool,
    do_check_3d: bool,
    uv_space_okay: bool,
    face_has_seam_known: Option<bool>,
    own_edge: Option<EdgeId>,
) -> Result<bool> {
    curve_on_classify_mut_with_seams_and_own_edge_and_index(
        k,
        f,
        objects,
        do_point_classify,
        cc,
        has_big_gaps,
        do_check_3d,
        uv_space_okay,
        face_has_seam_known,
        own_edge,
        None,
    )
}

/// [`curve_on_classify_mut_with_seams_and_own_edge`] supplied with an optional cached
/// [`FaceBoundaryIndex`] for `f` (used only when `cc.face_known_seam_free()` and
/// `objects.direct_brep_boundary()` hold and the index is fresh on `objects.brep()`).
#[allow(clippy::fn_params_excessive_bools, clippy::too_many_arguments)]
pub(crate) fn curve_on_classify_mut_with_seams_and_own_edge_and_index<O: ClassObject>(
    k: &Kernel,
    f: FaceId,
    objects: &mut impl CurveOnClassifyBrep<O>,
    do_point_classify: bool,
    cc: &mut CurveClassification<O>,
    has_big_gaps: bool,
    do_check_3d: bool,
    uv_space_okay: bool,
    face_has_seam_known: Option<bool>,
    own_edge: Option<EdgeId>,
    boundary_index: Option<&FaceBoundaryIndex>,
) -> Result<bool> {
    let earlier = cc.seam_hint();
    cc.set_seam_hint(face_has_seam_known.map(|s| (objects.face(f), s)));
    // the own edge is named for this run: its run along a neighbour edge to the vertex
    // they share is their contact at that vertex (`curve_class::shared_vertex_run`)
    let earlier_own = cc.own_edge();
    cc.set_own_edge(own_edge.map(|e| objects.edge(e)));
    let result = curve_on_classify_body(
        k,
        f,
        objects,
        do_point_classify,
        cc,
        has_big_gaps,
        do_check_3d,
        uv_space_okay,
        own_edge,
        boundary_index,
        None,
    );
    cc.set_seam_hint(earlier);
    cc.set_own_edge(earlier_own);
    result
}

/// Computes `has_big_gaps` vertex/face gaps for `vertices` on `f` under `clear_surface_owner`.
fn compute_vertex_gaps<O: ClassObject>(
    k: &Kernel,
    objects: &mut impl CurveOnClassifyBrep<O>,
    f: FaceId,
    cc: &CurveClassification<O>,
    has_big_gaps: bool,
    vertices: &[VertexId],
) -> Result<Vec<(O, Option<f64>)>> {
    if !has_big_gaps || vertices.is_empty() {
        return Ok(Vec::new());
    }
    let source_zone = src_zone_tol_3d_of(k, Some(cc));
    let brep_xsect = if cc.doing_fillets() {
        Some(crate::topology::vertex::corner::xsect_tol_3d_of_brep(
            k,
            objects.brep(),
        ))
    } else {
        None
    };
    // IntersectVertices reads them with the surface's owner cleared
    // (SmTemporaryChangeValue on m_pOwner), so a surface cache made for
    // them is a standalone one
    let rescue = clear_surface_owner(objects.brep_mut(), f)?;
    let mut gaps = Ok(Vec::new());
    for &v in vertices {
        let v_zone = objects.brep().vertex(v).map_or(0.0, |r| r.tolerance);
        let summed = crate::geom::tol::xsect_tol_3d_from_zones(k, v_zone, source_zone);
        let mut tol_floor = source_zone.min(summed);
        if let Some(bx) = brep_xsect {
            tol_floor = tol_floor.min(bx);
        }
        let gap_res = match certified_vertex_face_gap_below(k, objects.brep(), v, f, tol_floor) {
            Ok(Some(upper)) => Ok(Some(upper)),
            Ok(None) => vertex_face_gap_length(k, objects.brep_mut(), v, f),
            Err(e) => Err(e),
        };
        match gap_res {
            Ok(gap) => {
                if let Ok(g) = gaps.as_mut() {
                    g.push((objects.vertex(v), gap));
                }
            }
            Err(e) => {
                gaps = Err(e);
                break;
            }
        }
    }
    restore_surface_owner(objects.brep_mut(), f, rescue)?;
    gaps
}

/// The body of [`curve_on_classify_mut_with_seams`].
#[allow(
    clippy::fn_params_excessive_bools,
    clippy::too_many_arguments,
    clippy::too_many_lines
)]
fn curve_on_classify_body<O: ClassObject>(
    k: &Kernel,
    f: FaceId,
    objects: &mut impl CurveOnClassifyBrep<O>,
    do_point_classify: bool,
    cc: &mut CurveClassification<O>,
    has_big_gaps: bool,
    do_check_3d: bool,
    uv_space_okay: bool,
    own_edge: Option<EdgeId>,
    boundary_index: Option<&FaceBoundaryIndex>,
    points: Option<&FacePointCache>,
) -> Result<bool> {
    // init output
    reset_classification(k, cc)?;
    cc.set_face(Some(objects.face(f)));
    cc.set_native_material_contacts(!has_big_gaps);
    let mut modified = false;
    // the UV trim curves made by the trim boundary intersection's ComputeUVPoint calls
    // that `objects` cannot resolve (see WithMadeTrimCurves)
    let mut made_trims: Vec<(O, Curve)> = Vec::new();

    // for two iterations to allow the surf/surf/surf intersection heuristic a chance to
    // update curve and edge shapes.
    for ii in 0..2 {
        // skip 2nd classification when its not needed else set up for DoOver
        if ii > 0 {
            if cc.is_curve_current() {
                continue;
            }
            modified = true;
            reset_classification(k, cc)?;
        }

        let curve_dim = classification_curve(&*objects, cc)?.dim();
        if curve_dim == 2 {
            // 2D Curve branch - work in surface's uv space directly on the Face's UVcurves
            cc.set_surface1(objects.face_surface(f));
            match intersect_ts_bound(k, objects, &mut made_trims, cc, f, do_check_3d) {
                Ok(()) => {}
                Err(e) if e.is_unported_or_cancelled() => return Err(e),
                Err(e) => return Err(boundary_not_intersected(e)),
            }
        } else {
            // 3D Curve Branch
            // 1st intersect face vertices with the curve
            let tgt_loops = cc
                .tgt_loops()
                .iter()
                .map(|&o| {
                    objects
                        .loop_id(o)
                        .ok_or_else(|| null(OP_CURVE, "unresolvable target loop"))
                })
                .collect::<Result<Vec<_>>>()?;
            let own_endpoints = if let Some(e) = own_edge.filter(|_| !cc.tgt_loops_only()) {
                let (v0, v1) = crate::topology::edge::start_end_vertices(objects.brep(), e)?;
                let mut vs = Vec::with_capacity(2);
                if let Some(v) = v0 {
                    vs.push(v);
                }
                if let Some(v) = v1 {
                    if !vs.contains(&v) {
                        vs.push(v);
                    }
                }
                Some((e, vs))
            } else {
                None
            };
            let eligible_index = boundary_index.filter(|idx| {
                k.memoize_curve_caches
                    && cc.face_known_seam_free()
                    && objects.direct_brep_boundary()
                    && own_endpoints.is_none()
                    && curve_dim == 3
                    && idx.face == f
                    && idx.is_fresh(objects.brep())
                    && (!has_big_gaps || idx.tracks_big_gaps)
            });
            let loopuse_mask = if cc.tgt_loops_only() {
                if tgt_loops.is_empty() {
                    None
                } else if let Some(idx) = eligible_index {
                    idx.resolve_loopuse_mask(objects.brep(), &tgt_loops)?
                } else {
                    None
                }
            } else {
                None
            };
            let active_vtx_index = if cc.tgt_loops_only() {
                eligible_index.filter(|_| loopuse_mask.is_some())
            } else {
                eligible_index
            };
            let vtx_candidates = active_vtx_index.and_then(|idx| {
                let c = classification_curve(&*objects, cc).ok()?;
                idx.candidate_vertex_ordinals(
                    k,
                    c,
                    &cc.interval(),
                    src_zone_tol_3d_of(k, Some(cc)),
                    has_big_gaps,
                    loopuse_mask.as_deref(),
                )
                .map(|ords| (idx, ords))
            });
            if let Some((idx, cand_ords)) = vtx_candidates {
                if objects.classify_surface(f)?.is_none() {
                    return Err(null(OP_CURVE, "face without surface"));
                }
                let cand_ids: Vec<VertexId> = cand_ords
                    .iter()
                    .filter_map(|&ord| idx.vertices.get(ord).copied())
                    .collect();
                k.work_counters
                    .add_boundary_vertices_classified(cand_ids.len());
                let gaps = compute_vertex_gaps(k, objects, f, cc, has_big_gaps, &cand_ids)?;
                let cand_handles: Vec<O> = cand_ids.iter().map(|&v| objects.vertex(v)).collect();
                let surface = objects
                    .classify_surface(f)?
                    .ok_or_else(|| null(OP_CURVE, "face without surface"))?
                    .clone_for_evaluation()?;
                let stopped = {
                    let mut geometry = WithVertexFaceGaps {
                        inner: &mut *objects,
                        gaps,
                    };
                    cc.intersect_vertices_mut_stopping_on_refine(
                        k,
                        &mut geometry,
                        &cand_handles,
                        &surface,
                        has_big_gaps,
                        true,
                    )?
                };
                if let Some(stop_pos) = stopped {
                    // Rare SSS refinement entered: visit all remaining face vertices after
                    // `cand_ords[stop_pos]` against the possibly edited curve.
                    let last_ord = cand_ords
                        .get(stop_pos)
                        .copied()
                        .unwrap_or(idx.vertices.len());
                    let mut tail_ids = Vec::new();
                    for (ord, &v) in idx.vertices.iter().enumerate().skip(last_ord + 1) {
                        let in_mask = loopuse_mask.as_deref().is_none_or(|mask| {
                            idx.vtx_loopuse
                                .get(ord)
                                .and_then(|&lu_idx| mask.get(lu_idx))
                                .copied()
                                .unwrap_or(false)
                        });
                        if in_mask {
                            tail_ids.push(v);
                        }
                    }
                    if !tail_ids.is_empty() {
                        let tail_gaps =
                            compute_vertex_gaps(k, objects, f, cc, has_big_gaps, &tail_ids)?;
                        let tail_handles: Vec<O> =
                            tail_ids.iter().map(|&v| objects.vertex(v)).collect();
                        let mut geometry = WithVertexFaceGaps {
                            inner: &mut *objects,
                            gaps: tail_gaps,
                        };
                        cc.intersect_vertices_mut(
                            k,
                            &mut geometry,
                            &tail_handles,
                            &surface,
                            has_big_gaps,
                            true,
                        )?;
                    }
                }
            } else {
                let vertices = if let Some((_, ref vs)) = own_endpoints {
                    vs.clone()
                } else {
                    face_vertices(objects.brep(), f, cc.tgt_loops_only(), Some(&tgt_loops))?
                };
                if objects.classify_surface(f)?.is_none() {
                    return Err(null(OP_CURVE, "face without surface"));
                }
                k.work_counters
                    .add_boundary_vertices_classified(vertices.len());
                let gaps = compute_vertex_gaps(k, objects, f, cc, has_big_gaps, &vertices)?;
                let vertices = vertices
                    .iter()
                    .map(|&v| objects.vertex(v))
                    .collect::<Vec<_>>();
                // (an evaluation copy of the face's surface: the classification below edits
                // through `objects`; the copy keeps the owner, so the face tolerance)
                let surface = objects
                    .classify_surface(f)?
                    .ok_or_else(|| null(OP_CURVE, "face without surface"))?
                    .clone_for_evaluation()?;
                // the surf/surf/surf block's edits (sm_SetXSectCurveThroughPoint on the
                // classification curve, the vertices' edge uses' UV trim curves) are made
                let mut geometry = WithVertexFaceGaps {
                    inner: &mut *objects,
                    gaps,
                };
                cc.intersect_vertices_mut(
                    k,
                    &mut geometry,
                    &vertices,
                    &surface,
                    has_big_gaps,
                    true,
                )?;
            }

            // 2nd intersect face edges with the curve
            let edge_candidates = active_vtx_index
                .filter(|idx| idx.is_fresh(objects.brep()))
                .and_then(|idx| {
                    let source_handle = cc.curve()?;
                    let working = objects
                        .intersect_curve(source_handle)
                        .or_else(|| objects.curve(source_handle))?;
                    idx.candidate_edge_ordinals(
                        k,
                        working,
                        &cc.interval(),
                        src_zone_tol_3d_of(k, Some(cc)),
                        cc.source_edge_zone(),
                        has_big_gaps,
                        loopuse_mask.as_deref(),
                    )
                    .map(|ords| (idx, ords))
                });
            if let Some((idx, cand_ords)) = edge_candidates {
                intersect_edges_indexed(
                    k,
                    objects,
                    cc,
                    idx,
                    &cand_ords,
                    loopuse_mask.as_deref(),
                    f,
                    has_big_gaps,
                )?;
            } else {
                let edges = if let Some((own_e, ref vs)) = own_endpoints {
                    // (not upstream) from the kept outline of a face with many edges
                    let all_edges = match super::outline_memo::outline(k, objects.brep(), f)
                        .filter(|_| tgt_loops.is_empty())
                    {
                        Some(outline) => outline.edges().to_vec(),
                        None => face_edges(objects.brep(), f, false, Some(&tgt_loops))?,
                    };
                    let mut kept = Vec::new();
                    for e in all_edges {
                        if e == own_e {
                            kept.push(e);
                            continue;
                        }
                        let (a, b) = crate::topology::edge::start_end_vertices(objects.brep(), e)?;
                        if a.is_some_and(|v| vs.contains(&v)) || b.is_some_and(|v| vs.contains(&v))
                        {
                            kept.push(e);
                        }
                    }
                    kept
                } else {
                    face_edges(objects.brep(), f, cc.tgt_loops_only(), Some(&tgt_loops))?
                };
                intersect_edges(k, objects, cc, &edges, f, has_big_gaps)?;
            }
        }
    }

    // 2. classify each interval relative to the face
    let src_zone_tol_3d = src_zone_tol_3d_of(k, Some(cc));
    let face_handle = objects.face(f);
    for ii in 0..cc.size() {
        let degenerate = classification_curve(&*objects, cc)?.is_degenerate(k, EFF_ZERO, None)?;
        let ivl = cc.at_mut(ii)?;

        // set Face_BackPtr and SrcZoneTol3d values in interval's PointClassifications
        for p in [&mut ivl.start, &mut ivl.mid, &mut ivl.end] {
            p.set_face(Some(face_handle));
            p.set_src_zone_tol_3d(src_zone_tol_3d);
        }

        // when curve is degenerate
        if degenerate {
            ivl.mid = ivl.start;
            ivl.end = ivl.start;
        }

        // low work - go to next interval
        if !do_point_classify
            && ivl.start.point_class() == PointClassType::Unknown
            && ivl.end.point_class() == PointClassType::Unknown
        {
            continue;
        }

        // WR-305: an interval running along a boundary edge between two points on it is
        // on that edge (straight pieces by their ends, curved ones by `curve_runs_along`)
        if let Some(raise) = cc.classify_edge_interval(k, &*objects, ii)? {
            // Not upstream (#18065): the interval runs along the edge at the certified distance
            // the classification found; raised on the face's B-rep (cascading to its
            // vertices) it is on the edge, else left for the face classification. Later
            // intervals on that edge see the raised tolerance (module docs)
            let edge = match objects.topology_entity(raise.edge) {
                Some((b, EntityRef::Edge(e))) if core::ptr::eq(b, objects.brep()) => Some(e),
                _ => None,
            };
            if let Some(e) = edge {
                crate::topology::edge::set_tolerance(
                    objects.brep_mut(),
                    e,
                    raise.tolerance,
                    true,
                    true,
                )?;
                cc.set_edge_interval(&raise)?;
            }
        }

        // classify the interval - avoiding point classification if possible
        if cc.at(ii)?.mid.point_class() == PointClassType::Unknown {
            cc.classify_face_interval_mut_cached(
                k,
                &mut WithMadeTrimCurves {
                    inner: &mut *objects,
                    trims: made_trims.as_slice(),
                },
                ii,
                do_point_classify,
                face_handle,
                None,
                uv_space_okay,
                None,
                points,
            )?;
        }
    }
    Ok(modified)
}

/// The curve of `cc` (`GetCurve()`, which upstream dereferences).
fn classification_curve<'o, O: ClassObject>(
    objects: &'o impl CurveOnClassifyObjects<O>,
    cc: &CurveClassification<O>,
) -> Result<&'o Curve> {
    cc.curve()
        .and_then(|c| objects.curve(c))
        .ok_or_else(|| null(OP_CURVE, "classification without curve"))
}

/// `SmCurveClassification::ReSet()` with its defaults.
fn reset_classification<O: ClassObject>(k: &Kernel, cc: &mut CurveClassification<O>) -> Result<()> {
    cc.reset(k, &ResetOptions::default())
}

/// The face boundary's intersection with the 2D classification curve failed with `e`:
/// upstream's `SM_ERR`, with `e` kept as the cause. Its own class is `failed`
/// ([`SolidError::kind`]); whether it is a defect or a refusal is decided by its cause
/// ([`SolidError::is_defect`] and [`SolidError::is_refusal`] follow the chain).
fn boundary_not_intersected(e: SolidError) -> SolidError {
    crate::error::Failure::new(OP_CURVE, QueryFailure::BoundaryNotIntersected)
        .caused_by(e)
        .into_error()
}

/// `SmCurveClassification::IntersectTSBound(this, bDoCheck3d)`, on the face's B-rep
/// (see [`WithMadeTrimCurves`]).
fn intersect_ts_bound<O: ClassObject>(
    k: &Kernel,
    objects: &mut impl CurveOnClassifyBrep<O>,
    made_trims: &mut Vec<(O, Curve)>,
    cc: &mut CurveClassification<O>,
    face: FaceId,
    do_check_3d: bool,
) -> Result<()> {
    if objects.classify_surface(face)?.is_none() {
        return Err(SolidError::query(
            OP_CURVE,
            QueryFailure::FaceWithoutSurface,
        ));
    }
    // Face->surface and TrimCache: smsurf_GetSurfaceCache(pSurface) (made on the
    // face's B-rep); NER of a surface cache that is not a trimmed one
    let lease = face_surface_cache(k, objects.brep_mut(), face)?;
    if !lease.trimmed {
        lease.release();
        return Err(SolidError::query(OP_CURVE, QueryFailure::NoTrimmedCache));
    }
    // the cached branch reads the vertex uses' UV points from the cache
    let base = lease.cache.base();
    let cached = !base.face_was_modified
        && base.have_t_surface_cache
        && base.face_containment_done != FaceContainment::NotDone;
    let result = boundary_loops(k, objects, made_trims, face, cached).and_then(|loops| {
        let visits = {
            let surface = objects
                .classify_surface(face)?
                .ok_or_else(|| SolidError::query(OP_CURVE, QueryFailure::FaceWithoutSurface))?;
            let objects_r = &*objects;
            let cache_handle = |h: EntityRef| match h {
                EntityRef::Vertexuse(vu) => Some(objects_r.vertexuse(vu)),
                EntityRef::Edgeuse(eu) => Some(objects_r.edgeuse(eu)),
                _ => None,
            };
            let boundary = BoundaryFace {
                surface,
                loops: &loops,
                cache: &lease.cache,
                cache_handle: &cache_handle,
            };
            let geometry = WithMadeTrimCurves {
                inner: objects_r,
                trims: made_trims.as_slice(),
            };
            match cc.ts_bound_cached_visits(k, &geometry, &boundary)? {
                // no up-to-date trimmed cache: every vertex use and edge use of the face
                None => None,
                // no work - curve is outside of the domain of the surface
                Some(visits) if visits.no_nodes => return Ok(()),
                Some(visits) => Some(visits),
            }
        };
        if let Some(visits) = visits {
            return cached_ts_bound(k, objects, made_trims, cc, face, visits, do_check_3d);
        }
        // no up-to-date trimmed cache: every vertex use and edge use of the face
        for lp in loops {
            for vertex in lp.vertices {
                ts_bound_vertex(k, &*objects, made_trims, cc, face, vertex, do_check_3d)?;
            }
            for edgeuse in lp.edges {
                ts_bound_edgeuse(k, objects, made_trims, cc, face, edgeuse, false)?;
            }
        }
        Ok(())
    });
    lease.release();
    result
}

/// One vertex use of `IntersectTSBound` ([`CurveClassification::ts_bound_vertex`]), read
/// on the face's B-rep.
fn ts_bound_vertex<O: ClassObject>(
    k: &Kernel,
    objects: &impl CurveOnClassifyBrep<O>,
    made_trims: &[(O, Curve)],
    cc: &mut CurveClassification<O>,
    face: FaceId,
    vertex: BoundaryVertex<O>,
    do_check_3d: bool,
) -> Result<()> {
    let surface = objects
        .classify_surface(face)?
        .ok_or_else(|| SolidError::query(OP_CURVE, QueryFailure::FaceWithoutSurface))?;
    cc.ts_bound_vertex(
        k,
        &WithMadeTrimCurves {
            inner: objects,
            trims: made_trims,
        },
        surface,
        vertex,
        do_check_3d,
    )
}

/// One edge use of `IntersectTSBound`: its hits with the classification curve are found
/// reading the face's B-rep ([`CurveClassification::ts_bound_edgeuse_hits`]; `cached`:
/// the up-to-date trimmed cache branch) and inserted through it
/// ([`CurveClassification::insert_edgeuse_hits_mut`]), so the insertion's edits are made
/// there as upstream makes them on the face's B-rep: an edge-end vertex whose tolerance
/// is below its edge's is raised to it (`SmVertex::SetTolerance`), and a hit with large
/// gaps is refined onto the surfaces (`sm_RefineCCIToSurfaces`).
fn ts_bound_edgeuse<O: ClassObject>(
    k: &Kernel,
    objects: &mut impl CurveOnClassifyBrep<O>,
    made_trims: &[(O, Curve)],
    cc: &mut CurveClassification<O>,
    face: FaceId,
    edgeuse: BoundaryEdgeuse<O>,
    cached: bool,
) -> Result<()> {
    let hits = {
        let surface = objects
            .classify_surface(face)?
            .ok_or_else(|| SolidError::query(OP_CURVE, QueryFailure::FaceWithoutSurface))?;
        cc.ts_bound_edgeuse_hits(
            k,
            &WithMadeTrimCurves {
                inner: &*objects,
                trims: made_trims,
            },
            surface,
            edgeuse,
            cached,
        )?
    };
    cc.insert_edgeuse_hits_mut(
        k,
        &mut WithMadeTrimCurves {
            inner: &mut *objects,
            trims: made_trims,
        },
        hits,
    )
}

/// The traversals of `IntersectTSBound`'s up-to-date trimmed cache branch, under its
/// context mark (`SmNewMarkAndLock`): the vertex uses, then the edge uses, whose
/// `GetOrCreateUVTrimCurve` makes a missing UV trim curve on the face's B-rep (status
/// ignored, `SE`) and whose edge tolerance is read when it is visited.
fn cached_ts_bound<O: ClassObject>(
    k: &Kernel,
    objects: &mut impl CurveOnClassifyBrep<O>,
    made_trims: &mut Vec<(O, Curve)>,
    cc: &mut CurveClassification<O>,
    face: FaceId,
    visits: crate::intersect::curve_class::p9::CachedVisits<O>,
    do_check_3d: bool,
) -> Result<()> {
    // the face's edge uses behind the handles
    let b = objects.brep();
    let fu = fp2::upward_faceuse(b, face)?
        .ok_or_else(|| SolidError::query(OP_CURVE, QueryFailure::FaceWithoutFaceuse))?;
    let mut ids = Vec::new();
    for &lu in &b.faceuse(fu)?.loopuses {
        for eu in loopuse::edgeuses(b, lu, None, None)? {
            let edge = b.edgeuse(eu)?.edge.ok_or_else(|| {
                crate::error::Failure::new(OP_CURVE, QueryFailure::EdgeuseWithoutEdge)
                    .with_status(crate::error::SM_ERR_NULL_POINTER)
                    .into_error()
            })?;
            ids.push((objects.edgeuse(eu), eu, edge));
        }
    }

    // increment the mark on the context by 1
    let _mark_lock = k.context.claim_mark(crate::geom::context::ALL_MARKS);
    for vertex in visits.vertices {
        ts_bound_vertex(k, &*objects, made_trims, cc, face, vertex, do_check_3d)?;
    }
    for mut edgeuse in visits.edgeuses {
        let &(_, eu, edge) = ids
            .iter()
            .find(|(h, _, _)| *h == edgeuse.edgeuse)
            // the caller's adapter named a visited edge use the face's loops do not hold
            .ok_or_else(|| {
                SolidError::intersect(
                    OP_CURVE,
                    crate::error::intersect::IntersectFailure::CacheItemNotOnBoundary,
                )
            })?;
        // get/create the UVCurve for this Edgeuse
        if edgeuse.trim_curve.is_none() {
            let fetch = crate::topology::edgeuse::p3::get_or_create_uv_trim_curve(
                k,
                objects.brep_mut(),
                eu,
                false,
                false,
                true,
            )?;
            // SE: a failed status is only reported
            let _ = fetch.status;
            if let (Some(trim), Some(owner)) = eu1::uv_trim_curve(objects.brep(), eu)? {
                let handle = objects.trim_curve(owner);
                if objects.keeps_made_trim(eu)? && !made_trims.iter().any(|(h, _)| *h == handle) {
                    made_trims.push((handle, trim.clone()));
                }
                edgeuse.trim_curve = Some(handle);
            }
        }
        // SmTol::GetZoneTol3d(pE) as it is now
        edgeuse.edge = boundary_edge(k, objects, face, edge, false, false, None)?;
        ts_bound_edgeuse(k, objects, made_trims, cc, face, edgeuse, true)?;
    }
    Ok(())
}

/// `SmFace::GetEdges(SmTArray&, NULL, bTgtLoopsOnly, pOptTgtLoops)`.
fn face_edges(
    b: &Brep,
    f: FaceId,
    tgt_loops_only: bool,
    tgt_loops: Option<&[LoopId]>,
) -> Result<Vec<EdgeId>> {
    crate::topology::face::p4::edges(b, f, None, tgt_loops_only, tgt_loops)
}

/// `SmCurveClassification::IntersectEdges(edges, *this, bHasBigGaps)`, its gap reads on
/// the face's B-rep.
fn intersect_edges<O: ClassObject>(
    k: &Kernel,
    objects: &mut impl CurveOnClassifyBrep<O>,
    cc: &mut CurveClassification<O>,
    edges: &[EdgeId],
    face: FaceId,
    has_big_gaps: bool,
) -> Result<()> {
    if objects.classify_surface(face)?.is_none() {
        return Err(SolidError::query(
            OP_CURVE,
            QueryFailure::FaceWithoutSurface,
        ));
    }
    // IntersectEdges reads the edge/face gaps with the surface's owner cleared
    // (SmTemporaryChangeValue on m_pOwner)
    let seam_free = cc.face_known_seam_free();
    let big_gap_source_zone = has_big_gaps.then(|| src_zone_tol_3d_of(k, Some(cc)));
    let rescue = clear_surface_owner(objects.brep_mut(), face)?;
    let mut views = Ok(Vec::new());
    for &edge in edges {
        match boundary_edge(
            k,
            objects,
            face,
            edge,
            has_big_gaps,
            seam_free,
            big_gap_source_zone,
        ) {
            Ok(view) => {
                if let Ok(v) = views.as_mut() {
                    v.push(view);
                }
            }
            Err(e) => {
                views = Err(e);
                break;
            }
        }
    }
    let views = match views {
        Ok(v) => v,
        Err(e) => {
            restore_surface_owner(objects.brep_mut(), face, rescue)?;
            return Err(e);
        }
    };
    // the owner stays cleared over the edge loop, as upstream's SmTemporaryChangeValue;
    // the insertions refine and edit the curves through the mutable adapter
    // (bUVSpaceOkay is TRUE: the surface lifts no 2D source)
    let r = cc.intersect_edges_mut(
        k,
        objects,
        &views,
        None,
        IntersectEdgesOptions {
            has_big_gaps,
            ..IntersectEdgesOptions::default()
        },
    );
    restore_surface_owner(objects.brep_mut(), face, rescue)?;
    r
}

/// [`intersect_edges`] using pre-pruned edge ordinals `cand_ords` from `index`, falling back
/// to the remaining unvisited tail of `index.edges` inside the same `clear_surface_owner`
/// scope if an insertion writes to non-vertex geometry (rare surf/surf/surf refinement).
#[allow(clippy::too_many_arguments)]
fn intersect_edges_indexed<O: ClassObject>(
    k: &Kernel,
    objects: &mut impl CurveOnClassifyBrep<O>,
    cc: &mut CurveClassification<O>,
    index: &FaceBoundaryIndex,
    cand_ords: &[usize],
    loopuse_mask: Option<&[bool]>,
    face: FaceId,
    has_big_gaps: bool,
) -> Result<()> {
    if objects.classify_surface(face)?.is_none() {
        return Err(SolidError::query(
            OP_CURVE,
            QueryFailure::FaceWithoutSurface,
        ));
    }
    let seam_free = cc.face_known_seam_free();
    let big_gap_source_zone = has_big_gaps.then(|| src_zone_tol_3d_of(k, Some(cc)));
    let rescue = clear_surface_owner(objects.brep_mut(), face)?;
    let mut views = Ok(Vec::new());
    for &ord in cand_ords {
        let Some(&edge) = index.edges.get(ord) else {
            continue;
        };
        match boundary_edge(
            k,
            objects,
            face,
            edge,
            has_big_gaps,
            seam_free,
            big_gap_source_zone,
        ) {
            Ok(view) => {
                if let Ok(v) = views.as_mut() {
                    v.push(view);
                }
            }
            Err(e) => {
                views = Err(e);
                break;
            }
        }
    }
    let views = match views {
        Ok(v) => v,
        Err(e) => {
            restore_surface_owner(objects.brep_mut(), face, rescue)?;
            return Err(e);
        }
    };
    let opts = IntersectEdgesOptions {
        has_big_gaps,
        ..IntersectEdgesOptions::default()
    };
    let r = match cc.intersect_edges_mut_stopping_on_write(k, objects, &views, None, opts) {
        Ok(None) => Ok(()),
        Ok(Some(stop_pos)) => {
            // An insertion wrote to non-vertex geometry; evaluate every remaining face edge
            // after `cand_ords[stop_pos]` against the updated curve/edges.
            let last_ord = cand_ords
                .get(stop_pos)
                .copied()
                .unwrap_or(index.edges.len());
            let mut tail_views = Ok(Vec::new());
            for (ord, &edge) in index.edges.iter().enumerate().skip(last_ord + 1) {
                let in_mask = loopuse_mask.is_none_or(|mask| {
                    index
                        .edge_loopuse
                        .get(ord)
                        .and_then(|&lu_idx| mask.get(lu_idx))
                        .copied()
                        .unwrap_or(false)
                });
                if !in_mask {
                    continue;
                }
                match boundary_edge(
                    k,
                    objects,
                    face,
                    edge,
                    has_big_gaps,
                    seam_free,
                    big_gap_source_zone,
                ) {
                    Ok(view) => {
                        if let Ok(v) = tail_views.as_mut() {
                            v.push(view);
                        }
                    }
                    Err(e) => {
                        tail_views = Err(e);
                        break;
                    }
                }
            }
            match tail_views {
                Ok(tv) if tv.is_empty() => Ok(()),
                Ok(tv) => cc.intersect_edges_mut(k, objects, &tv, None, opts),
                Err(e) => Err(e),
            }
        }
        Err(e) => Err(e),
    };
    restore_surface_owner(objects.brep_mut(), face, rescue)?;
    r
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::curve::curve::Curve;
    use crate::curve::line::{BoundedLineOptions, Line};
    use crate::geom::vector2d::Vec2;
    use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
    use crate::surface::plane::Plane;
    use crate::topology::{
        Edge, Edgeuse, EdgeuseId, EdgeuseOwner, Face, Faceuse, FaceuseId, Loop, Loopuse, LoopuseId,
        LoopuseStart, Vertex, Vertexuse, VertexuseId, VertexuseOwner,
    };

    /// A unit-square planar face over `[0, 1]^2` with UV trim lines.
    pub(crate) fn square(b: &mut Brep) -> FaceId {
        let s = b.add_shell().unwrap();
        let o = Point3::new(0.0, 0.0, 0.0);
        let dom = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
        let plane = Plane::new(o, Vec3::X, Vec3::Y, Vec2::new(1.0, 1.0), &dom);
        let f = b
            .add_face_record(Face {
                surface: Some(Surface::from(plane)),
                faceuse: Some(FaceuseId::from_index(0)),
                uv_domain: dom,
                tolerance: 1e-6,
                ..Face::new(s)
            })
            .unwrap();
        let corners = [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)];
        for &(x, y) in &corners {
            b.add_vertex_record(Vertex {
                point: Point3::new(x, y, 0.0),
                tolerance: 1e-6,
                ..Vertex::default()
            })
            .unwrap();
        }
        b.add_faceuse_record(Faceuse {
            shell: Some(s),
            face: Some(f),
            mate: None,
            orientation: OrientType::Same,
            loopuses: vec![LoopuseId::from_index(0)],
            sibling_links: None,
        })
        .unwrap();
        b.add_loopuse_record(Loopuse {
            faceuse: Some(FaceuseId::from_index(0)),
            loop_: Some(LoopId::from_index(0)),
            mate: None,
            start: LoopuseStart::Edgeuse(Some(EdgeuseId::from_index(0))),
            ..Loopuse::default()
        })
        .unwrap();
        b.add_loop_record(Loop {
            face: f,
            edges: Vec::new(),
            loopuse: Some(LoopuseId::from_index(0)),
        })
        .unwrap();
        for i in 0..4u32 {
            let (x0, y0) = corners[i as usize];
            let (x1, y1) = corners[((i + 1) % 4) as usize];
            let a = Point3::new(x0, y0, 0.0);
            let c = Point3::new(x1, y1, 0.0);
            let unit = Extent1d::from_min_max(0.0, 1.0);
            let line = |a: Point3, c: Point3| {
                Curve::from(Line::bounded(
                    a,
                    c - a,
                    &unit,
                    &BoundedLineOptions::default(),
                ))
            };
            b.add_edge_record(Edge {
                vertices: [VertexId::from_index(i), VertexId::from_index((i + 1) % 4)],
                edgeuses: vec![EdgeuseId::from_index(i)],
                interval: Extent1d::from_min_max(0.0, 1.0),
                tolerance: 1e-6,
                curve: Some(line(a, c)),
            })
            .unwrap();
            let uv_line = Curve::from(Line::bounded(
                a,
                c - a,
                &unit,
                &BoundedLineOptions {
                    dim: 2,
                    ..BoundedLineOptions::default()
                },
            ));
            b.add_edgeuse_record(Edgeuse {
                edge: Some(EdgeId::from_index(i)),
                owner: EdgeuseOwner::Loopuse(Some(LoopuseId::from_index(0))),
                ccw: Some(EdgeuseId::from_index((i + 1) % 4)),
                cw: Some(EdgeuseId::from_index((i + 3) % 4)),
                vertexuse: Some(VertexuseId::from_index(i)),
                orientation: OrientType::Same,
                uv_trim_curve: Some(uv_line),
                ..Edgeuse::default()
            })
            .unwrap();
            b.add_vertexuse_record(Vertexuse {
                vertex: Some(VertexId::from_index(i)),
                owner: VertexuseOwner::Edgeuse(Some(EdgeuseId::from_index(i))),
                ..Vertexuse::default()
            })
            .unwrap();
        }
        f
    }

    fn classify(
        b: &mut Brep,
        f: FaceId,
        uv: Point2,
    ) -> (Result<()>, PointClassification<EntityRef>) {
        let k = Kernel::default();
        let mut pc = PointClassification::new(1e-6);
        let r = point_classify(&k, b, f, uv, &mut pc, PointClassifyOptions::default());
        (r, pc)
    }

    /// The seam failure stays the `SM_ERR` it replaced, about the face, with a typed
    /// reason.
    #[test]
    fn no_loop_classifying_the_point_is_a_query_failure_at_the_face() {
        let face = EntityRef::Face(FaceId::from_index(3));
        let e = no_loop_classifies(face);
        assert_eq!(e.operation(), OP_CLASSIFY);
        assert_eq!(e.upstream_status(), Some(crate::error::SM_ERR));
        assert_eq!(e.sm_status(), Some(crate::error::SM_ERR));
        assert_eq!(e.entity(), Some(face));
        assert_eq!(e.kind(), crate::error::ErrorKind::Failed);
        assert!(matches!(
            e.query_failure(),
            Some(QueryFailure::NoLoopClassifies)
        ));
    }

    #[test]
    fn outside_the_domain_is_unknown_without_work() {
        let mut b = Brep::new();
        let f = square(&mut b);
        let (r, pc) = classify(&mut b, f, Point2::new(2.0, 0.5));
        assert!(r.is_ok());
        assert_eq!(pc.point_class(), PointClassType::Unknown);
        assert_eq!(pc.object(), None);
    }

    #[test]
    fn vertices_are_found_first() {
        let mut b = Brep::new();
        let f = square(&mut b);
        assert_eq!(
            face_vertices(&b, f, false, None).unwrap(),
            (0..4).map(VertexId::from_index).collect::<Vec<_>>()
        );
        let (r, pc) = classify(&mut b, f, Point2::new(1.0, 1.0));
        assert!(r.is_ok());
        assert_eq!(pc.point_class(), PointClassType::Vertex);
        assert_eq!(
            pc.object(),
            Some(EntityRef::Vertex(VertexId::from_index(2)))
        );
        assert_eq!(pc.pre_snap_param(), BIG_DOUBLE);
    }

    #[test]
    fn interior_point_is_on_the_face() {
        let mut b = Brep::new();
        let f = square(&mut b);
        let (r, pc) = classify(&mut b, f, Point2::new(0.25, 0.5));
        r.unwrap();
        assert_eq!(pc.point_class(), PointClassType::Face);
        assert_eq!(pc.object(), Some(EntityRef::Face(f)));
        assert_eq!(pc.uv_param(), Point2::new(0.25, 0.5));
        assert_eq!(pc.src_zone_tol_3d(), 1e-6);
    }

    #[test]
    fn face_surface_cache_is_kept_on_the_surface_and_reused() {
        let k = Kernel::default();
        let mut b = Brep::new();
        let f = square(&mut b);
        let surface = || b.face(f).unwrap().surface.as_ref().unwrap();
        assert!(!surface().has_trim_cache());

        // the first lookup makes the cache and keeps it on the surface
        let mut lease = face_surface_cache(&k, &mut b, f).unwrap();
        assert!(lease.trimmed);
        let surface = b.face(f).unwrap().surface.as_ref().unwrap();
        assert!(surface.trim_cache_in_use());
        // a lookup while it is in use gets a cache that is not kept
        let nested = face_surface_cache(&k, &mut b, f).unwrap();
        assert!(!nested.kept);
        nested.release();
        // a later lookup finds the same object, with what its use did to it
        lease.cache.base_mut().process_boundary_curves = true;
        let flag_before = lease.cache.base().point_test_enabled;
        lease.cache.base_mut().point_test_enabled = !flag_before;
        lease.release();
        let surface = b.face(f).unwrap().surface.as_ref().unwrap();
        assert!(surface.has_trim_cache() && !surface.trim_cache_in_use());
        let mut lease = face_surface_cache(&k, &mut b, f).unwrap();
        assert!(lease.kept);
        assert_eq!(lease.cache.base().point_test_enabled, !flag_before);

        // a modified face while its B-rep is edited: still reused
        lease.cache.base_mut().face_was_modified = true;
        lease.release();
        b.set_editing_enabled(true);
        let lease = face_surface_cache(&k, &mut b, f).unwrap();
        assert!(lease.cache.base().face_was_modified);
        lease.release();
        // editing over: deleted and made again
        b.set_editing_enabled(false);
        let lease = face_surface_cache(&k, &mut b, f).unwrap();
        assert!(!lease.cache.base().face_was_modified);
        assert_eq!(lease.cache.base().point_test_enabled, flag_before);
        lease.release();

        // a pre-edit notification marks the kept cache modified, also while in use
        let surface = b.face(f).unwrap().surface.as_ref().unwrap();
        surface.mark_trim_cache_face_modified();
        let lease = face_surface_cache(&k, &mut b, f).unwrap();
        // (editing is off: the modified cache was made again)
        assert!(!lease.cache.base().face_was_modified);
        b.face(f)
            .unwrap()
            .surface
            .as_ref()
            .unwrap()
            .mark_trim_cache_face_modified();
        lease.release();
        b.set_editing_enabled(true);
        let lease = face_surface_cache(&k, &mut b, f).unwrap();
        assert!(lease.cache.base().face_was_modified);
        lease.release();
    }

    #[test]
    fn a_cache_made_while_the_owner_is_cleared_is_standalone_and_kept() {
        let k = Kernel::default();
        let mut b = Brep::new();
        let f = square(&mut b);
        b.begin_surface_owner_cleared(f);
        let lease = face_surface_cache(&k, &mut b, f).unwrap();
        assert!(lease.kept && !lease.cache.base().have_t_surface_cache);
        lease.release();
        b.end_surface_owner_cleared(f);
        // reused as it is: no face data, so IntersectTSBound walks the loop uses
        let lease = face_surface_cache(&k, &mut b, f).unwrap();
        assert!(lease.kept && !lease.cache.base().have_t_surface_cache);
        lease.release();
    }

    #[test]
    fn a_classification_snapshot_shares_the_surface_caches() {
        let mut b = Brep::new();
        let f = square(&mut b);
        let snapshot = b.clone_sharing_surface_caches();
        let original = b.face(f).unwrap().surface.as_ref().unwrap();
        let copy = snapshot.face(f).unwrap().surface.as_ref().unwrap();
        assert!(copy.shares_cache_slot_with(original));
    }

    #[test]
    fn prepared_classification_matches_mutable_state() {
        let k = Kernel::default();
        let mut b = Brep::new();
        let f = square(&mut b);
        let targets = [LoopId::from_index(0)];
        for tgt_loops_only in [false, true] {
            for (uv, expected) in [
                (Point2::new(2.0, 0.5), PointClassType::Unknown),
                (Point2::new(1.0, 1.0), PointClassType::Vertex),
                (Point2::new(0.25, 0.5), PointClassType::Face),
                (Point2::new(0.5, 0.0), PointClassType::Edge),
                (Point2::new(1.0, 0.5), PointClassType::Edge),
            ] {
                let mut prepared = PointClassification::new(7e-6);
                prepared.set_face(Some(EntityRef::Face(f)));
                prepared.set_t_param(0.125, false);
                prepared.set_uv_param(Point2::new(0.75, 0.25));
                prepared.set_sss_point(Point3::new(3.0, 4.0, 5.0));
                let mut mutable = prepared;
                let options = || PointClassifyOptions {
                    tgt_loops_only,
                    tgt_loops: Some(&targets),
                    src_zone_tol_3d: 0.25, // ignored upstream: pc's tolerance is used
                    do_boundary_intersections: true,
                    use_uv_classification: true,
                    uv_space_okay: false,
                    ..PointClassifyOptions::default()
                };
                point_classify_prepared(&k, &b, f, uv, &mut prepared, options()).unwrap();
                point_classify(&k, &mut b, f, uv, &mut mutable, options()).unwrap();
                assert_eq!(prepared.point_class(), expected);
                assert_eq!(prepared, mutable, "uv={uv:?}, target-only={tgt_loops_only}");
            }
        }
    }

    #[test]
    fn prepared_classification_does_not_require_unvisited_trims() {
        let k = Kernel::default();
        let mut b = Brep::new();
        let f = square(&mut b);
        for i in 0..4 {
            b.edgeuse_mut(EdgeuseId::from_index(i))
                .unwrap()
                .uv_trim_curve = None;
        }
        for (uv, expected) in [
            (Point2::new(2.0, 0.5), PointClassType::Unknown),
            (Point2::new(1.0, 1.0), PointClassType::Vertex),
        ] {
            let mut prepared = PointClassification::new(1e-6);
            let mut mutable = prepared;
            point_classify_prepared(
                &k,
                &b,
                f,
                uv,
                &mut prepared,
                PointClassifyOptions::default(),
            )
            .unwrap();
            point_classify(
                &k,
                &mut b,
                f,
                uv,
                &mut mutable,
                PointClassifyOptions::default(),
            )
            .unwrap();
            assert_eq!(prepared.point_class(), expected);
            assert_eq!(prepared, mutable);
        }
        let mut pc = PointClassification::new(1e-6);
        assert!(matches!(
            point_classify_prepared(
                &k,
                &b,
                f,
                Point2::new(0.5, 0.5),
                &mut pc,
                PointClassifyOptions::default(),
            ),
            Err(SolidError::Unported {
                unit: "topology.edgeuse_p3",
                ..
            })
        ));
        assert!(b
            .edgeuses()
            .iter()
            .all(|(_, eu)| eu.uv_trim_curve.is_none()));
    }

    #[test]
    fn out_of_bounds_evaluation_copy_keeps_surface_tolerance() {
        let mut b = Brep::new();
        let f = square(&mut b);
        let surface = b.face_mut(f).unwrap().surface.as_mut().unwrap();
        let SurfaceKind::Plane(plane) = surface.kind_mut() else {
            panic!("expected plane")
        };
        *plane.out_of_bounds_enabled_mut() = false;
        surface.set_owner(Some(crate::geom::object::ObjectRef {
            type_code: crate::geom::assert_array::labels::FACE_TYPE,
            key: crate::geom::attribute::ObjectKey(u64::from(f.index())),
        }));
        surface.set_owner_zone_tol_3d(Some(0.03125));
        let copy = with_out_of_bounds_enabled(surface).unwrap().unwrap();
        assert_eq!(copy.owner(), surface.owner());
        assert_eq!(copy.owner_zone_tol_3d(), Some(0.03125));
        let SurfaceKind::Plane(copy_plane) = copy.kind() else {
            panic!("expected plane")
        };
        assert!(copy_plane.base().is_out_of_bounds_enabled());
        let SurfaceKind::Plane(original_plane) = surface.kind() else {
            panic!("expected plane")
        };
        assert!(!original_plane.base().is_out_of_bounds_enabled());
    }

    #[test]
    fn classify_param_on_faces_by_domain() {
        let mut b = Brep::new();
        let f = square(&mut b);
        let k = Kernel::default();
        let d1 = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
        let d2 = Extent2d::from_bounds(2.0, 2.0, 3.0, 3.0);
        let uv = Point2::new(0.5, 0.5);
        assert_eq!(
            classify_param_on_faces(&k, &mut b, uv, 0.0, f, &d1, f, &d2).unwrap(),
            1
        );
        assert_eq!(
            classify_param_on_faces(&k, &mut b, uv, 0.0, f, &d2, f, &d1).unwrap(),
            2
        );
        assert_eq!(
            classify_param_on_faces(&k, &mut b, uv, 0.0, f, &d1, f, &d1).unwrap(),
            1
        );
    }

    #[test]
    fn missing_surface_is_a_null_pointer() {
        let mut b = Brep::new();
        let f = square(&mut b);
        b.face_mut(f).unwrap().surface = None;
        let (r, _) = classify(&mut b, f, Point2::new(0.5, 0.5));
        assert!(
            matches!(&r, Err(e) if e.upstream_status() == Some(crate::error::SM_ERR_NULL_POINTER)),
            "{r:?}"
        );
        assert_eq!(
            r.as_ref().err().and_then(SolidError::query_failure),
            Some(&QueryFailure::FaceWithoutSurface)
        );
    }

    #[test]
    fn proto_vertex_containment_uses_the_larger_tolerance() {
        let e = Brep::new();
        let mut mgr: ProtoTopologyManager<EntityRef> = ProtoTopologyManager::new(
            &Kernel::default(),
            (EntityRef::Face(FaceId::from_index(0)), &e),
            (EntityRef::Face(FaceId::from_index(1)), &e),
            EntityRef::Face(FaceId::from_index(2)),
            1e-3,
            0.5,
            0.0,
        )
        .unwrap();
        let id = mgr
            .new_proto_vertex(Point3::new(0.0, 0.0, 0.0), 0.1)
            .unwrap();
        let pv = mgr.proto_vertex(id).unwrap().clone();
        assert!(proto_vertex_contains_point(
            &mgr,
            &pv,
            Point3::new(0.4, 0.0, 0.0)
        ));
        assert!(!proto_vertex_contains_point(
            &mgr,
            &pv,
            Point3::new(0.6, 0.0, 0.0)
        ));
        assert_eq!(
            proto_vertex_distance_to(&pv, Point3::new(3.0, 4.0, 0.0)),
            5.0
        );
        mgr.set_capture_distance(0.0);
        assert_eq!(proto_vertex_capture_distance(&mgr), 0.0);
        assert!(!proto_vertex_contains_point(
            &mgr,
            &pv,
            Point3::new(0.4, 0.0, 0.0)
        ));
    }
    #[derive(Clone, Copy, PartialEq)]
    enum Handle {
        Topology(EntityRef),
        Source,
        EdgeCurve(EdgeId),
        Trim(EdgeuseId),
        Surface(FaceId),
    }
    impl ClassObject for Handle {
        fn class_kind(&self) -> ClassObjectKind {
            match self {
                Self::Topology(entity) => entity.class_kind(),
                Self::Source | Self::EdgeCurve(_) | Self::Trim(_) => ClassObjectKind::Curve,
                Self::Surface(_) => ClassObjectKind::Surface,
            }
        }
    }
    struct Handles<'a> {
        b: &'a Brep,
        source: Curve,
    }
    impl ClassGeometry<Handle> for Handles<'_> {
        fn curve(&self, h: Handle) -> Option<&Curve> {
            match h {
                Handle::Source => Some(&self.source),
                Handle::EdgeCurve(e) => self.b.edge(e).ok()?.curve.as_ref(),
                Handle::Trim(eu) => eu1::uv_trim_curve(self.b, eu).ok()?.0,
                _ => None,
            }
        }
        fn surface(&self, h: Handle) -> Option<&Surface> {
            if let Handle::Surface(f) = h {
                self.b.face(f).ok()?.surface.as_ref()
            } else {
                None
            }
        }
        fn volume(&self, _: Handle) -> Option<&crate::surface::volume::Volume> {
            None
        }
        fn point(&self, _: Handle) -> Option<Point3> {
            None
        }
        fn topology_zone_tol_3d(&self, h: Handle) -> Option<f64> {
            match h {
                Handle::Topology(EntityRef::Vertex(v)) => {
                    self.b.vertex(v).ok().map(|v| v.tolerance)
                }
                Handle::Topology(EntityRef::Edge(e)) => self.b.edge(e).ok().map(|e| e.tolerance),
                _ => None,
            }
        }
    }
    impl CurveOnClassifyObjects<Handle> for Handles<'_> {
        fn face(&self, f: FaceId) -> Handle {
            Handle::Topology(EntityRef::Face(f))
        }
        fn vertex(&self, v: VertexId) -> Handle {
            Handle::Topology(EntityRef::Vertex(v))
        }
        fn edge(&self, e: EdgeId) -> Handle {
            Handle::Topology(EntityRef::Edge(e))
        }
        fn vertexuse(&self, vu: VertexuseId) -> Handle {
            Handle::Topology(EntityRef::Vertexuse(vu))
        }
        fn edgeuse(&self, eu: EdgeuseId) -> Handle {
            Handle::Topology(EntityRef::Edgeuse(eu))
        }
        fn edge_curve(&self, e: EdgeId) -> Handle {
            Handle::EdgeCurve(e)
        }
        fn trim_curve(&self, eu: EdgeuseId) -> Handle {
            Handle::Trim(eu)
        }
        fn face_surface(&self, f: FaceId) -> Option<Handle> {
            Some(Handle::Surface(f))
        }
        fn loop_id(&self, _: Handle) -> Option<LoopId> {
            None
        }
    }

    fn with_same_face_sibling(b: &mut Brep) -> (FaceId, VertexuseId) {
        let f = square(b);
        for i in 0..4 {
            b.vertex_mut(VertexId::from_index(i))
                .unwrap()
                .vertexuses
                .push(VertexuseId::from_index(i));
        }
        let sibling = b
            .add_vertexuse_record(Vertexuse {
                vertex: Some(VertexId::from_index(0)),
                owner: VertexuseOwner::Loopuse(Some(LoopuseId::from_index(0))),
                ..Vertexuse::default()
            })
            .unwrap();
        b.vertex_mut(VertexId::from_index(0))
            .unwrap()
            .vertexuses
            .push(sibling);
        b.vertexuse_mut(sibling).unwrap().vertex_face_gap = crate::heal::gap::VertexFaceGap {
            gap_3d: 7.0,
            vertexuse: Some(sibling),
            face_uv: Point2::ZERO,
        };
        (f, sibling)
    }

    #[test]
    fn heal_snapshot_keeps_sibling_resets_and_discards_untracked_edits() {
        let k = Kernel::default();
        let mut b = Brep::new();
        let (_, sibling) = with_same_face_sibling(&mut b);
        let first = VertexuseId::from_index(0);
        let mut cache = CurveOnClassifyCache::default();
        let snap = cache.snapshot(&k, &b);
        let mark = snap.mark_gap_writes();
        crate::topology::vertexuse::calc_vertex_face_gap(&k, snap, first, false, true).unwrap();
        cache.finish_heal_face(&mut b, Some(&mark)).unwrap();
        assert!(cache.snapshot.is_some());
        assert!(b.vertexuse(first).unwrap().vertex_face_gap.is_init());
        assert!(!b.vertexuse(sibling).unwrap().vertex_face_gap.is_init());

        // A write outside the gap log still reaches the source through the full scan.
        let snap = cache.snapshot(&k, &b);
        let mark = snap.mark_gap_writes();
        snap.vertexuse_mut(first).unwrap().vertex_face_gap.reset();
        cache.finish_heal_face(&mut b, Some(&mark)).unwrap();
        assert!(cache.snapshot.is_none());
        assert!(!b.vertexuse(first).unwrap().vertex_face_gap.is_init());

        // So does an edge/face gap filled into an empty cache, which no boundary stamp counts.
        let eu = EdgeuseId::from_index(0);
        assert!(!b.edgeuse(eu).unwrap().max_edge_face_gap.is_init());
        let gap = crate::heal::gap::EdgeFaceGap {
            gap_3d: 2.0,
            edgeuse: Some(eu),
            ..crate::heal::gap::EdgeFaceGap::new()
        };
        let snap = cache.snapshot(&k, &b);
        let mark = snap.mark_gap_writes();
        snap.store_edge_face_gap(eu, gap).unwrap();
        cache.finish_heal_face(&mut b, Some(&mark)).unwrap();
        assert!(cache.snapshot.is_none());
        assert_eq!(b.edgeuse(eu).unwrap().max_edge_face_gap, gap);
    }

    #[test]
    fn query_gap_state_retains_sibling_invalidation_after_classification_error() {
        let k = Kernel::default();
        let mut b = Brep::new();
        let (f, sibling) = with_same_face_sibling(&mut b);
        let objects = Handles {
            b: &b,
            source: Curve::from(Line::from_points(Vec3::ZERO, Vec3::X, 3)),
        };
        let mut cc = CurveClassification::with_curve_interval(
            &k,
            Handle::Source,
            Extent1d::from_min_max(0.0, 1.0),
            1e-6,
        );
        let mut cache = CurveOnClassifyCache::default();
        // Handles deliberately supplies no vertex points: IntersectVertices fails,
        // but its preceding lazy gap queries have already written their caches.
        let result = curve_on_classify_cached(
            &k, &b, f, &objects, false, &mut cc, true, false, false, &mut cache,
        );
        assert!(matches!(result, Err(SolidError::InvalidInput { .. })));
        assert_eq!(b.vertexuse(sibling).unwrap().vertex_face_gap.gap_3d, 7.0);
        let snapshot = cache.snapshot.as_ref().unwrap();
        let first = VertexuseId::from_index(0);
        assert!(snapshot.vertexuse(first).unwrap().vertex_face_gap.is_init());
        assert_eq!(
            snapshot.vertexuse(sibling).unwrap().vertex_face_gap,
            crate::heal::gap::VertexFaceGap::new()
        );
        cache.apply_gap_updates(&mut b).unwrap();
        assert!(b.vertexuse(first).unwrap().vertex_face_gap.is_init());
        assert_eq!(
            b.vertexuse(sibling).unwrap().vertex_face_gap,
            crate::heal::gap::VertexFaceGap::new()
        );
        assert_eq!(b.vertex(VertexId::from_index(0)).unwrap().point, Vec3::ZERO);
    }

    #[test]
    fn query_gap_state_keeps_resets_before_a_failed_projection() {
        let k = Kernel::default();
        let mut b = Brep::new();
        let (f, sibling) = with_same_face_sibling(&mut b);
        let first = VertexuseId::from_index(0);
        b.vertexuse_mut(first).unwrap().vertex_face_gap = crate::heal::gap::VertexFaceGap {
            gap_3d: 3.0,
            vertexuse: Some(first),
            face_uv: Point2::ZERO,
        };
        b.face_mut(f).unwrap().surface = None;
        let mut cache = CurveOnClassifyCache {
            snapshot: Some(b.clone_standing_for_self().unwrap()),
            ..CurveOnClassifyCache::default()
        };
        let result = crate::topology::vertexuse::calc_vertex_face_gap(
            &k,
            cache.snapshot.as_mut().unwrap(),
            first,
            false,
            true,
        );
        assert!(result.is_err());
        cache.apply_gap_updates(&mut b).unwrap();
        for vu in [first, sibling] {
            assert_eq!(
                b.vertexuse(vu).unwrap().vertex_face_gap,
                crate::heal::gap::VertexFaceGap::new()
            );
        }
    }

    #[test]
    fn unused_query_cache_does_not_force_gap_calculation() {
        let mut b = Brep::new();
        let (_, sibling) = with_same_face_sibling(&mut b);
        let before = *b.vertexuse(sibling).unwrap();
        CurveOnClassifyCache::default()
            .apply_gap_updates(&mut b)
            .unwrap();
        assert_eq!(b.vertexuse(sibling).unwrap(), &before);
        assert!(!b
            .vertexuse(VertexuseId::from_index(0))
            .unwrap()
            .vertex_face_gap
            .is_init());
    }

    #[test]
    fn nonempty_boundary_adapters_reach_both_part9_methods() {
        let k = Kernel::default();
        let mut b = Brep::new();
        let f = square(&mut b);
        // Edge-loop UV computation retains its genuine NormalizedEvaluate
        // dependency. An isolated vertex loop can use the existing projection.
        b.vertexuse_mut(VertexuseId::from_index(0)).unwrap().owner =
            VertexuseOwner::Loopuse(Some(LoopuseId::from_index(0)));
        b.loopuse_mut(LoopuseId::from_index(0)).unwrap().start =
            LoopuseStart::Vertexuse(Some(VertexuseId::from_index(0)));
        let objects = Handles {
            b: &b,

            source: Curve::from(Line::from_points(
                Point3::new(0.2, 1.5, 0.),
                Point3::new(0.8, 1.5, 0.),
                2,
            )),
        };
        let mut copy = b.clone_standing_for_self().unwrap();
        let loops = boundary_loops(
            &k,
            &mut SnapshotObjects::new(&objects, &b, &mut copy),
            &mut Vec::new(),
            f,
            false,
        )
        .unwrap();
        assert_eq!(loops.len(), 1);
        assert_eq!(loops[0].vertices.len(), 1);
        assert!(loops[0].edges.is_empty());
        assert!(
            loops[0].vertices[0].vertex
                == Handle::Topology(EntityRef::Vertex(VertexId::from_index(0)))
        );
        let mut cc = CurveClassification::with_curve_interval(
            &k,
            Handle::Source,
            Extent1d::from_min_max(0., 1.),
            1e-6,
        );
        let mut snapshot = b.clone_standing_for_self().unwrap();
        let mut made = Vec::new();
        intersect_ts_bound(
            &k,
            &mut SnapshotObjects::new(&objects, &b, &mut snapshot),
            &mut made,
            &mut cc,
            f,
            false,
        )
        .unwrap();
        assert_eq!(cc.size(), 1);
        let objects = Handles {
            b: &b,

            source: Curve::from(Line::from_points(
                Point3::new(0.2, 0.5, 2.),
                Point3::new(0.8, 0.5, 2.),
                3,
            )),
        };
        let mut copy = b.clone_standing_for_self().unwrap();
        intersect_edges(
            &k,
            &mut SnapshotObjects::new(&objects, &b, &mut copy),
            &mut cc,
            &[EdgeId::from_index(0)],
            f,
            false,
        )
        .unwrap();
        assert_eq!(cc.size(), 1);
    }
    /// A failed boundary intersection stays upstream's `SM_ERR` and keeps its cause.
    #[test]
    fn a_failed_boundary_intersection_keeps_its_cause() {
        let cause = SolidError::query(OP_CURVE, QueryFailure::FaceWithoutSurface);
        // invalid input is neither a refusal nor a defect, so neither is the wrapper
        assert!(!cause.is_refusal() && !cause.is_defect());
        let e = boundary_not_intersected(cause);
        assert_eq!(e.kind(), crate::error::ErrorKind::Failed);
        assert!(!e.is_refusal());
        assert!(!e.is_defect());
        assert_eq!(
            e.query_failure(),
            Some(&QueryFailure::BoundaryNotIntersected)
        );
        assert_eq!(e.sm_status(), Some(crate::error::SM_ERR));
        assert_eq!(
            e.cause().and_then(SolidError::query_failure),
            Some(&QueryFailure::FaceWithoutSurface)
        );
        let defect = crate::error::Failure::new(
            OP_CURVE,
            QueryFailure::Defect {
                why: "a test defect",
            },
        )
        .into_error();
        let e = boundary_not_intersected(defect);
        assert_eq!(e.kind(), crate::error::ErrorKind::Failed);
        assert!(e.is_defect());
        // a refusal cause makes the wrapper a refusal, keeping its own class
        let refusal = SolidError::blend(
            "blend::op",
            crate::error::blend::BlendFailure::NoRoom(
                crate::error::blend::NoRoomReason::TangentContinuationEndUnsupported,
            ),
        );
        assert!(refusal.is_refusal());
        let e = boundary_not_intersected(refusal);
        assert_eq!(e.kind(), crate::error::ErrorKind::Failed);
        assert!(e.is_refusal() && !e.is_defect());
    }

    /// Each broken link of the caller's body the boundary walk reads is named, keeping
    /// upstream's `SM_ERR_NULL_POINTER` (the edge use's missing edge through the
    /// status override, as its cause defaults to `SM_ERR`).
    #[test]
    fn broken_boundary_links_are_named_null_pointers() {
        let k = Kernel::default();
        let walk = |b: &Brep, f: FaceId| {
            let objects = Handles {
                b,
                source: Curve::from(Line::from_points(Vec3::ZERO, Vec3::X, 2)),
            };
            let mut copy = b.clone_standing_for_self().unwrap();
            boundary_loops(
                &k,
                &mut SnapshotObjects::new(&objects, b, &mut copy),
                &mut Vec::new(),
                f,
                true,
            )
            .map(|_| ())
        };
        let check = |r: Result<()>, want: QueryFailure| {
            let e = r.unwrap_err();
            assert_eq!(e.query_failure(), Some(&want), "{e:?}");
            assert_eq!(e.sm_status(), Some(crate::error::SM_ERR_NULL_POINTER));
            assert_eq!(e.kind(), crate::error::ErrorKind::InvalidInput);
        };

        let mut b = Brep::new();
        let f = square(&mut b);
        b.face_mut(f).unwrap().faceuse = None;
        check(walk(&b, f), QueryFailure::FaceWithoutFaceuse);

        let mut b = Brep::new();
        let f = square(&mut b);
        b.edgeuse_mut(EdgeuseId::from_index(1)).unwrap().vertexuse = None;
        check(walk(&b, f), QueryFailure::LoopuseWithoutVertexuse);

        let mut b = Brep::new();
        let f = square(&mut b);
        b.vertexuse_mut(VertexuseId::from_index(2)).unwrap().vertex = None;
        check(walk(&b, f), QueryFailure::VertexuseWithoutVertex);

        let mut b = Brep::new();
        let f = square(&mut b);
        b.edgeuse_mut(EdgeuseId::from_index(3)).unwrap().edge = None;
        check(walk(&b, f), QueryFailure::EdgeuseWithoutEdge);
    }

    #[test]
    fn cached_boundary_views_resolve_real_edge_and_trim_handles() {
        let k = Kernel::default();
        let mut b = Brep::new();
        let f = square(&mut b);
        let objects = Handles {
            b: &b,
            source: Curve::from(Line::from_points(Vec3::ZERO, Vec3::X, 2)),
        };
        let mut copy = b.clone_standing_for_self().unwrap();
        let loops = boundary_loops(
            &k,
            &mut SnapshotObjects::new(&objects, &b, &mut copy),
            &mut Vec::new(),
            f,
            true,
        )
        .unwrap();
        assert_eq!(loops[0].vertices.len(), 4);
        assert_eq!(loops[0].edges.len(), 4);
        for eu in &loops[0].edges {
            assert_eq!(objects.curve(eu.edge.curve).unwrap().dim(), 3);
            assert_eq!(objects.curve(eu.trim_curve.unwrap()).unwrap().dim(), 2);
        }
    }

    #[test]
    fn face_vertex_index_stale_nan_and_miss_soundness() {
        let k = Kernel::default();
        let mut b = Brep::new();
        let f = square(&mut b);
        let index = FaceVertexIndex::new(&b, f).unwrap();
        assert!(index.is_fresh(&b));

        // Interior point misses every vertex via spatial index without fallback.
        let mut pc = PointClassification::new(1e-5);
        point_classify_indexed(
            &k,
            &mut b,
            f,
            Point2::new(0.5, 0.5),
            &mut pc,
            PointClassifyOptions::default(),
            Some(&index),
        )
        .unwrap();
        assert_eq!(pc.point_class(), PointClassType::Face);

        // Mutating vertex tolerance invalidates the index; lookup falls back and hits!
        let v0 = face_vertices(&b, f, false, None).unwrap()[0];
        b.vertex_mut(v0).unwrap().tolerance = 0.25;
        assert!(!index.is_fresh(&b));
        let mut pc_grown = PointClassification::new(1e-5);
        point_classify_indexed(
            &k,
            &mut b,
            f,
            Point2::new(0.1, 0.1),
            &mut pc_grown,
            PointClassifyOptions::default(),
            Some(&index),
        )
        .unwrap();
        assert_eq!(pc_grown.point_class(), PointClassType::Vertex);
        assert_eq!(pc_grown.object(), Some(EntityRef::Vertex(v0)));

        // A NaN vertex tolerance must not be masked by later finite tolerances.
        b.vertex_mut(v0).unwrap().tolerance = f64::NAN;
        let nan_index = FaceVertexIndex::new(&b, f).unwrap();
        assert!(!nan_index.all_tols_finite);
        assert!(nan_index.is_fresh(&b));
        let mut pc_nan = PointClassification::new(1e-5);
        point_classify_indexed(
            &k,
            &mut b,
            f,
            Point2::new(1.0, 0.0),
            &mut pc_nan,
            PointClassifyOptions::default(),
            Some(&nan_index),
        )
        .unwrap();
        assert_eq!(pc_nan.point_class(), PointClassType::Vertex);
    }

    #[test]
    fn face_point_cache_matches_unindexed_on_collinear_rectangular_holes() {
        use crate::primitive::api_curves::create_line_segment;
        use crate::primitive::api_trim_ops::create_planar_faces;

        let mut k = Kernel {
            memoize_curve_caches: true,
            ..Kernel::default()
        };
        let rect = |x0: f64, y0: f64, x1: f64, y1: f64| -> Vec<Curve> {
            let pts = [
                Point3::new(x0, y0, 0.0),
                Point3::new(x1, y0, 0.0),
                Point3::new(x1, y1, 0.0),
                Point3::new(x0, y1, 0.0),
                Point3::new(x0, y0, 0.0),
            ];
            pts.windows(2)
                .map(|w| Curve::from(create_line_segment(w[0], w[1]).unwrap()))
                .collect()
        };
        // 4x4 grid of collinear square holes inside a 100x100 plate.
        let mut curves = rect(0.0, 0.0, 100.0, 100.0);
        for ix in 0..4 {
            for iy in 0..4 {
                let x = 10.0 + f64::from(ix) * 20.0;
                let y = 10.0 + f64::from(iy) * 20.0;
                curves.extend(rect(x, y, x + 8.0, y + 8.0));
            }
        }
        k.work_counters.reset();
        let mut b = create_planar_faces(&mut k, &curves).unwrap();
        // 16 collinear rectangular holes placed in one call: 2 natural-face walks + 1 plate
        // outer-loop walk per hole, 0 inner-hole walks (collinear Line holes excluded cleanly).
        assert_eq!(k.work_counters.loop_walks(), 3 * 16);
        let f = b.face_list()[0];
        // Drop any stored TrimSrfCache so the direct FaceLoopIndex path runs on every sample.
        if let Some(s) = b.face(f).unwrap().surface.as_ref() {
            let _ = s.take_trim_cache();
        }
        let cache = FacePointCache::new(&k, &b, f, true, OP_CLASSIFY)
            .unwrap()
            .unwrap();
        let surf = b
            .face(f)
            .unwrap()
            .surface
            .as_ref()
            .unwrap()
            .clone_for_evaluation()
            .unwrap();
        let dom = surf.natural_uv_domain_with_nurb(&k).unwrap();
        let to_uv = |x: f64, y: f64| {
            surf.drop_point::<crate::surface::surface::p4::NoObject>(
                &k,
                Point3::new(x, y, 0.0),
                &dom,
                &crate::surface::surface::p5::DropPointOptions::default(),
            )
            .unwrap()
            .result_uv
        };

        // Sample points: plate interior collinear with hole rows/cols, hole centers,
        // hole edges, hole vertices, and exterior points.
        let samples = [
            (5.0, 10.0, true),   // collinear with bottom row of 4 holes, in plate
            (10.0, 5.0, true),   // collinear with left col of 4 holes, in plate
            (14.0, 14.0, false), // inside hole (0,0) -> Unknown
            (10.0, 14.0, false), // on edge of hole (0,0) -> Edge
            (10.0, 10.0, false), // on vertex of hole (0,0) -> Vertex
            (44.0, 44.0, true),  // in plate between holes -> Face
            (50.0, 50.0, false), // on vertex of hole (2,2) -> Vertex
            (-5.0, 50.0, false), // outside plate -> Unknown
        ];
        for (x, y, expect_outer_only) in samples {
            let uv = to_uv(x, y);
            let mut pc_cached = PointClassification::new(1e-5);
            k.work_counters.reset();
            point_classify_live_cached(
                &k,
                (&mut b).into(),
                f,
                uv,
                &mut pc_cached,
                PointClassifyOptions::default(),
                None,
                Some(&cache),
                None,
            )
            .unwrap();
            let cached_walks = k.work_counters.loop_walks();

            let k_off = Kernel {
                memoize_curve_caches: false,
                ..Kernel::default()
            };
            let mut pc_full = PointClassification::new(1e-5);
            point_classify(
                &k_off,
                &mut b,
                f,
                uv,
                &mut pc_full,
                PointClassifyOptions::default(),
            )
            .unwrap();
            assert_eq!(
                pc_cached.point_class(),
                pc_full.point_class(),
                "pt=({x},{y})"
            );
            assert_eq!(pc_cached.object(), pc_full.object(), "pt=({x},{y})");

            // Collinear interior point walks ONLY the outer loop (1 walk, 0 inner holes).
            if expect_outer_only {
                assert_eq!(
                    cached_walks, 1,
                    "collinear interior point ({x},{y}) should walk only outer loop"
                );
            }
        }
    }

    /// #36542: a search of a face's boundary made before the gaps of its vertices and edges to
    /// the face are known has each of them as a candidate of every curve. Measuring the gaps
    /// fills empty caches only, so the search stays good, and the next curve is tried against
    /// those near it alone. A gap written over a known one is a change of the face as before.
    #[test]
    fn a_search_made_before_the_gaps_are_known_narrows_once_they_are() {
        use crate::primitive::api_curves::create_line_segment;
        use crate::primitive::api_trim_ops::create_planar_faces;
        let mut k = Kernel {
            memoize_curve_caches: true,
            ..Kernel::default()
        };
        let segment = |x0: f64, y0: f64, x1: f64, y1: f64| {
            let (p, q) = (Point3::new(x0, y0, 0.0), Point3::new(x1, y1, 0.0));
            Curve::from(create_line_segment(p, q).unwrap())
        };
        let square = |x: f64, y: f64, side: f64| {
            let (u, v) = (x + side, y + side);
            [
                segment(x, y, u, y),
                segment(u, y, u, v),
                segment(u, v, x, v),
                segment(x, v, x, y),
            ]
        };
        let mut curves = Vec::from(square(0.0, 0.0, 100.0));
        for i in 0..16 {
            let (x, y) = (f64::from(i % 4), f64::from(i / 4));
            curves.extend(square(10.0 + 20.0 * x, 10.0 + 20.0 * y, 8.0));
        }
        let mut b = create_planar_faces(&mut k, &curves).unwrap();
        let f = b.face_list()[0];
        let vertices = face_vertices(&b, f, false, None).unwrap();
        let edges = face_edges(&b, f, false, None).unwrap();
        let vertexuses: Vec<VertexuseId> = b.vertexuses().ids().collect();
        let edgeuses: Vec<EdgeuseId> = b.edgeuses().ids().collect();
        for vu in vertexuses {
            b.vertexuse_mut(vu).unwrap().vertex_face_gap.reset();
        }
        for eu in edgeuses {
            b.edgeuse_mut(eu).unwrap().max_edge_face_gap.reset();
        }

        // a short curve by the corner (30, 30) of one hole
        let curve = segment(29.0, 29.5, 29.5, 29.0);
        let ivl = curve.natural_interval();
        let mut map = BTreeMap::new();
        let near = |map: &mut BTreeMap<_, _>, b: &Brep| {
            let index = get_or_build_face_boundary(map, &k, b, f, true, true)
                .unwrap()
                .unwrap();
            let v = index.candidate_vertex_ordinals(&k, &curve, &ivl, 1.0, true, None);
            let e = index.candidate_edge_ordinals(&k, &curve, &ivl, 1.0, None, true, None);
            (v.unwrap().len(), e.unwrap().len())
        };
        k.work_counters.reset();
        assert_eq!(near(&mut map, &b), (68, 68), "no gap is known yet");
        for v in vertices {
            vertex_face_gap_length(&k, &mut b, v, f).unwrap();
        }
        assert_eq!(near(&mut map, &b), (1, 68), "the vertices' gaps are known");
        let mut measured = None;
        for e in edges {
            let eu = crate::topology::edge::edgeuse_of_face(&b, e, Some(f)).unwrap();
            measured = eu;
            eu1::max_edge_face_gap(&k, &mut b, eu.unwrap(), false).unwrap();
        }
        assert_eq!(near(&mut map, &b), (1, 2), "the edges' gaps are known");
        assert_eq!(k.work_counters.face_boundary_searches(), 1);

        eu1::max_edge_face_gap(&k, &mut b, measured.unwrap(), true).unwrap();
        near(&mut map, &b);
        assert_eq!(
            k.work_counters.face_boundary_searches(),
            2,
            "a gap written over a known one is a change of the face"
        );
    }

    #[test]
    fn face_boundary_index_prunes_multi_hole_face_and_preserves_seam_and_big_gap_semantics() {
        use crate::primitive::api_curves::{create_arc, create_line_segment};
        use crate::primitive::api_trim_ops::create_planar_faces;

        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        enum TestObj {
            Source,
            Topology(EntityRef),
            EdgeCurve(EdgeId),
            Trim(EdgeuseId),
            Surface(FaceId),
        }
        impl ClassObject for TestObj {
            fn class_kind(&self) -> ClassObjectKind {
                match self {
                    Self::Source | Self::EdgeCurve(_) | Self::Trim(_) => ClassObjectKind::Curve,
                    Self::Surface(_) => ClassObjectKind::Surface,
                    Self::Topology(e) => e.class_kind(),
                }
            }
        }
        struct DirectAdapter<'a> {
            b: &'a mut Brep,
            source: Curve,
        }
        impl ClassGeometry<TestObj> for DirectAdapter<'_> {
            fn curve(&self, o: TestObj) -> Option<&Curve> {
                match o {
                    TestObj::Source => Some(&self.source),
                    TestObj::EdgeCurve(e) => self.b.edge(e).ok()?.curve.as_ref(),
                    TestObj::Trim(eu) => eu1::uv_trim_curve(self.b, eu).ok()?.0,
                    _ => None,
                }
            }
            fn surface(&self, o: TestObj) -> Option<&Surface> {
                match o {
                    TestObj::Surface(f) => self.b.face(f).ok()?.surface.as_ref(),
                    _ => None,
                }
            }
            fn volume(&self, _: TestObj) -> Option<&crate::surface::volume::Volume> {
                None
            }
            fn point(&self, _: TestObj) -> Option<Point3> {
                None
            }
            fn classification_vertex_point(&self, o: TestObj) -> Option<Point3> {
                match o {
                    TestObj::Topology(EntityRef::Vertex(v)) => {
                        self.b.vertex(v).ok().map(|v| v.point)
                    }
                    _ => None,
                }
            }
            fn topology_zone_tol_3d(&self, o: TestObj) -> Option<f64> {
                match o {
                    TestObj::Topology(EntityRef::Vertex(v)) => {
                        self.b.vertex(v).ok().map(|v| v.tolerance)
                    }
                    TestObj::Topology(EntityRef::Edge(e)) => {
                        self.b.edge(e).ok().map(|e| e.tolerance)
                    }
                    TestObj::Topology(EntityRef::Face(f)) => {
                        self.b.face(f).ok().map(|f| f.tolerance)
                    }
                    _ => None,
                }
            }
            fn topology_entity(&self, o: TestObj) -> Option<(&Brep, EntityRef)> {
                match o {
                    TestObj::Topology(e) => Some((self.b, e)),
                    _ => None,
                }
            }
            fn topology_handle(&self, e: EntityRef) -> Option<TestObj> {
                Some(TestObj::Topology(e))
            }
        }
        impl ClassGeometryMut<TestObj> for DirectAdapter<'_> {
            fn curve_mut(&mut self, o: TestObj) -> Option<&mut Curve> {
                match o {
                    TestObj::Source => Some(&mut self.source),
                    _ => None,
                }
            }
            fn topology_entity_mut(&mut self, o: TestObj) -> Option<(&mut Brep, EntityRef)> {
                match o {
                    TestObj::Topology(e) => Some((self.b, e)),
                    _ => None,
                }
            }
        }
        impl FaceBrep for DirectAdapter<'_> {
            fn brep(&self) -> &Brep {
                self.b
            }
        }
        impl CurveOnClassifyObjects<TestObj> for DirectAdapter<'_> {
            fn face(&self, f: FaceId) -> TestObj {
                TestObj::Topology(EntityRef::Face(f))
            }
            fn vertex(&self, v: VertexId) -> TestObj {
                TestObj::Topology(EntityRef::Vertex(v))
            }
            fn edge(&self, e: EdgeId) -> TestObj {
                TestObj::Topology(EntityRef::Edge(e))
            }
            fn vertexuse(&self, vu: VertexuseId) -> TestObj {
                TestObj::Topology(EntityRef::Vertexuse(vu))
            }
            fn edgeuse(&self, eu: EdgeuseId) -> TestObj {
                TestObj::Topology(EntityRef::Edgeuse(eu))
            }
            fn edge_curve(&self, e: EdgeId) -> TestObj {
                TestObj::EdgeCurve(e)
            }
            fn trim_curve(&self, eu: EdgeuseId) -> TestObj {
                TestObj::Trim(eu)
            }
            fn face_surface(&self, f: FaceId) -> Option<TestObj> {
                Some(TestObj::Surface(f))
            }
            fn loop_id(&self, o: TestObj) -> Option<LoopId> {
                match o {
                    TestObj::Topology(EntityRef::Loop(l)) => Some(l),
                    _ => None,
                }
            }
            fn direct_brep_boundary(&self) -> bool {
                true
            }
        }
        impl CurveOnClassifyBrep<TestObj> for DirectAdapter<'_> {
            fn brep_mut(&mut self) -> &mut Brep {
                self.b
            }
        }

        let mut k = Kernel {
            memoize_curve_caches: true,
            ..Kernel::default()
        };
        let rect = |x0: f64, y0: f64, x1: f64, y1: f64| -> Vec<Curve> {
            let pts = [
                Point3::new(x0, y0, 0.0),
                Point3::new(x1, y0, 0.0),
                Point3::new(x1, y1, 0.0),
                Point3::new(x0, y1, 0.0),
                Point3::new(x0, y0, 0.0),
            ];
            pts.windows(2)
                .map(|w| Curve::from(create_line_segment(w[0], w[1]).unwrap()))
                .collect()
        };
        let mut curves = rect(0.0, 0.0, 100.0, 100.0);
        for ix in 0..4 {
            for iy in 0..4 {
                let x = 10.0 + f64::from(ix) * 20.0;
                let y = 10.0 + f64::from(iy) * 20.0;
                curves.extend(rect(x, y, x + 8.0, y + 8.0));
            }
        }
        let mut b = create_planar_faces(&mut k, &curves).unwrap();
        let f = b.face_list()[0];

        // 1. Lazy 2nd-use promotion (`SeenOnce` -> `Indexed`) & small-face `TooSmall` bypass.
        let mut map = BTreeMap::new();
        assert!(
            get_or_build_face_boundary(&mut map, &k, &b, f, false, false)
                .unwrap()
                .is_none()
        );
        assert!(matches!(
            map.get(&f),
            Some(FaceBoundaryCacheEntry::SeenOnce(_))
        ));
        let built = get_or_build_face_boundary(&mut map, &k, &b, f, false, false)
            .unwrap()
            .expect("second lookup on 68-edge face promotes to Indexed");
        assert_eq!(built.vertices.len(), 68);
        assert_eq!(built.edges.len(), 68);

        let mut small_b = Brep::new();
        let small_f = square(&mut small_b);
        let mut small_map = BTreeMap::new();
        assert!(
            get_or_build_face_boundary(&mut small_map, &k, &small_b, small_f, true, false)
                .unwrap()
                .is_none()
        );
        assert!(matches!(
            small_map.get(&small_f),
            Some(FaceBoundaryCacheEntry::TooSmall(_))
        ));

        // 2. `clear_surface_owner`/`restore_surface_owner` preserves freshness; boundary edits
        // invalidate immediately.
        let idx = FaceBoundaryIndex::new(&k, &b, f, true).unwrap().unwrap();
        assert!(idx.is_fresh(&b));
        let rescue = clear_surface_owner(&mut b, f).unwrap();
        assert!(idx.is_fresh(&b));
        restore_surface_owner(&mut b, f, rescue).unwrap();
        assert!(idx.is_fresh(&b));

        // 3. Multi-curve parity vs unindexed (including lines, edges, vertices, exterior, arc).
        let test_curves = [
            Curve::from(
                create_line_segment(Point3::new(22.0, 22.0, 0.0), Point3::new(26.0, 26.0, 0.0))
                    .unwrap(),
            ),
            Curve::from(
                create_line_segment(Point3::new(5.0, 14.0, 0.0), Point3::new(35.0, 14.0, 0.0))
                    .unwrap(),
            ),
            Curve::from(
                create_line_segment(Point3::new(10.0, 10.0, 0.0), Point3::new(18.0, 10.0, 0.0))
                    .unwrap(),
            ),
            Curve::from(
                create_line_segment(Point3::new(-20.0, 5.0, 0.0), Point3::new(-5.0, 5.0, 0.0))
                    .unwrap(),
            ),
            Curve::from(create_arc(Point3::new(24.0, 24.0, 0.0), 3.0, 0.0, 180.0).unwrap()),
        ];
        // Verify candidate pruning is active on a short interior segment between holes.
        let short_ivl = test_curves[0].natural_interval();
        let cand_v = idx
            .candidate_vertex_ordinals(&k, &test_curves[0], &short_ivl, 1e-5, false, None)
            .unwrap();
        let cand_e = idx
            .candidate_edge_ordinals(&k, &test_curves[0], &short_ivl, 1e-5, None, false, None)
            .unwrap();
        assert!(
            cand_v.len() < 8 && cand_e.len() < 8,
            "expected tight pruning on 68-entity plate, got v={} e={}",
            cand_v.len(),
            cand_e.len()
        );

        let snapshot_cc = |cc: &CurveClassification<TestObj>| {
            (0..cc.size())
                .map(|i| {
                    let ivl = cc.at(i).unwrap();
                    (
                        ivl.interval.min().to_bits(),
                        ivl.interval.max().to_bits(),
                        ivl.start.point_class(),
                        ivl.start.object(),
                        ivl.mid.point_class(),
                        ivl.mid.object(),
                        ivl.end.point_class(),
                        ivl.end.object(),
                    )
                })
                .collect::<Vec<_>>()
        };

        for has_big_gaps in [false, true] {
            for (ci, crv) in test_curves.iter().enumerate() {
                let ivl = crv.natural_interval();
                let mut b_idx = b.clone_standing_for_self().unwrap();
                let mut b_ref = b.clone_standing_for_self().unwrap();
                let local_idx = FaceBoundaryIndex::new(&k, &b_idx, f, has_big_gaps)
                    .unwrap()
                    .unwrap();
                let mut cc_idx =
                    CurveClassification::with_curve_interval(&k, TestObj::Source, ivl, 1e-5);
                let mut cc_ref =
                    CurveClassification::with_curve_interval(&k, TestObj::Source, ivl, 1e-5);
                let mut obj_idx = DirectAdapter {
                    b: &mut b_idx,
                    source: crv.clone(),
                };
                let mut obj_ref = DirectAdapter {
                    b: &mut b_ref,
                    source: crv.clone(),
                };
                curve_on_classify_mut_with_seams_and_own_edge_and_index(
                    &k,
                    f,
                    &mut obj_idx,
                    true,
                    &mut cc_idx,
                    has_big_gaps,
                    false,
                    true,
                    Some(false),
                    None,
                    Some(&local_idx),
                )
                .unwrap();
                curve_on_classify_mut_with_seams_and_own_edge_and_index(
                    &k,
                    f,
                    &mut obj_ref,
                    true,
                    &mut cc_ref,
                    has_big_gaps,
                    false,
                    true,
                    Some(false),
                    None,
                    None,
                )
                .unwrap();
                assert_eq!(
                    snapshot_cc(&cc_idx),
                    snapshot_cc(&cc_ref),
                    "curve={ci} has_big_gaps={has_big_gaps}"
                );
            }
        }

        // 4. Seam-bearing bypass: when `face_has_seam_known` is `None` or `Some(true)`,
        // pre-pruning is bypassed and `seam_tests` matches the unindexed path exactly.
        for seam_flag in [None, Some(true)] {
            let crv = &test_curves[0];
            let ivl = crv.natural_interval();
            let mut b_idx = b.clone_standing_for_self().unwrap();
            let mut b_ref = b.clone_standing_for_self().unwrap();
            let local_idx = FaceBoundaryIndex::new(&k, &b_idx, f, false)
                .unwrap()
                .unwrap();
            let mut cc_idx =
                CurveClassification::with_curve_interval(&k, TestObj::Source, ivl, 1e-5);
            let mut cc_ref =
                CurveClassification::with_curve_interval(&k, TestObj::Source, ivl, 1e-5);
            k.work_counters.reset();
            let mut obj_idx = DirectAdapter {
                b: &mut b_idx,
                source: crv.clone(),
            };
            curve_on_classify_mut_with_seams_and_own_edge_and_index(
                &k,
                f,
                &mut obj_idx,
                true,
                &mut cc_idx,
                false,
                false,
                true,
                seam_flag,
                None,
                Some(&local_idx),
            )
            .unwrap();
            let indexed_seams = k.work_counters.seam_tests();

            k.work_counters.reset();
            let mut obj_ref = DirectAdapter {
                b: &mut b_ref,
                source: crv.clone(),
            };
            curve_on_classify_mut_with_seams_and_own_edge_and_index(
                &k,
                f,
                &mut obj_ref,
                true,
                &mut cc_ref,
                false,
                false,
                true,
                seam_flag,
                None,
                None,
            )
            .unwrap();
            let ref_seams = k.work_counters.seam_tests();
            assert_eq!(indexed_seams, ref_seams, "seam_flag={seam_flag:?}");
            assert!(indexed_seams >= 68);
        }

        // 5. Mutating a vertex tolerance immediately invalidates `FaceBoundaryIndex::is_fresh`.
        let v0 = b.vertex_list()[0];
        b.vertex_mut(v0).unwrap().tolerance = 1e-3;
        assert!(!idx.is_fresh(&b));
    }

    /// What some of a plate's loops say of a point is so with all of them: a point on, in or a
    /// hair off one hole of nine, on the outline or outside it is not inside the face, and one
    /// that the loops asked leave open is asked again.
    #[test]
    fn a_point_told_by_some_loops_is_told_the_same_by_all() {
        use crate::boolean::api_brep::boolean_difference;
        use crate::primitive::api_primitives::{create_box, create_cylinder};

        let mut k = Kernel::default();
        let mut b = create_box(&mut k, Point3::ZERO, 40.0, 40.0, 3.0).unwrap();
        for i in 0..9 {
            let (x, y) = (5.0 + 12.0 * f64::from(i % 3), 5.0 + 12.0 * f64::from(i / 3));
            let tool = if i % 2 == 0 {
                create_box(&mut k, Point3::new(x, y, -1.0), 5.0, 5.0, 5.0)
            } else {
                create_cylinder(&mut k, Point3::new(x + 2.5, y + 2.5, -1.0), 2.5, 5.0)
            };
            b = boolean_difference(&mut k, b, tool.unwrap()).unwrap();
        }
        let holed: Vec<FaceId> = faces_with_loops(&b, 10);
        assert_eq!(holed.len(), 2, "top and underside");
        let (mut told, mut open) = (0, 0);
        for f in holed {
            let loops = fp2::loops(&b, f, false, None).unwrap();
            let domain = b.face(f).unwrap().uv_domain;
            let size = domain.size();
            for some in loops.iter().map(|&l| vec![l]).chain([loops[..3].to_vec()]) {
                for i in 0..=80 {
                    for j in 0..=80 {
                        // half a millimetre apart, on the holes' sides too, and a hair off them
                        let off = f64::from((i + j) % 3) * 2e-7;
                        let uv = Point2::new(
                            domain.min.x + size.x * (f64::from(i) / 80.0) + off,
                            domain.min.y + size.y * (f64::from(j) / 80.0) - off,
                        );
                        if !is_off_face_by_loops(&k, (&mut b).into(), f, uv, 1e-6, &some).unwrap() {
                            open += 1;
                            continue;
                        }
                        told += 1;
                        let mut pc = PointClassification::new(1e-6);
                        let _ = point_classify(
                            &k,
                            &mut b,
                            f,
                            uv,
                            &mut pc,
                            PointClassifyOptions::default(),
                        );
                        assert_ne!(pc.point_class(), PointClassType::Face, "{uv:?} by {some:?}");
                    }
                }
            }
        }
        assert!(told > 2000 && open > 20000, "{told} told, {open} open");
    }

    fn faces_with_loops(b: &Brep, count: usize) -> Vec<FaceId> {
        let faces = crate::topology::brep::p1::faces(b, None).unwrap();
        let has = |&f: &FaceId| fp2::loops(b, f, false, None).unwrap().len() == count;
        faces.into_iter().filter(has).collect()
    }

    #[test]
    fn incremental_vertex_and_loop_buckets_preserve_exact_order_and_logarithmic_count() {
        use crate::primitive::api_curves::create_line_segment;
        use crate::primitive::api_trim_ops::create_planar_faces;

        let mut k = Kernel::default();
        // Outer square plus 70 disjoint square holes (284 vertices total): crosses both
        // `FaceVertexIndex::TAIL_FLUSH_LEN` (64) and `FaceLoopIndex::TAIL_FLUSH_LEN` (32)
        // multiple times, triggering binary bucket merges.
        let mut curves = Vec::new();
        let outer = [
            Point3::new(-10.0, -10.0, 0.0),
            Point3::new(200.0, -10.0, 0.0),
            Point3::new(200.0, 200.0, 0.0),
            Point3::new(-10.0, 200.0, 0.0),
            Point3::new(-10.0, -10.0, 0.0),
        ];
        for w in outer.windows(2) {
            curves.push(Curve::from(create_line_segment(w[0], w[1]).unwrap()));
        }
        for i in 0..70usize {
            let gx = (i % 10) as f64 * 15.0 + 5.0;
            let gy = (i / 10) as f64 * 15.0 + 5.0;
            let hole = [
                Point3::new(gx, gy, 0.0),
                Point3::new(gx + 4.0, gy, 0.0),
                Point3::new(gx + 4.0, gy + 4.0, 0.0),
                Point3::new(gx, gy + 4.0, 0.0),
                Point3::new(gx, gy, 0.0),
            ];
            for w in hole.windows(2) {
                curves.push(Curve::from(create_line_segment(w[0], w[1]).unwrap()));
            }
        }
        let mut b = create_planar_faces(&mut k, &curves).unwrap();
        let f = b.face_list()[0];
        crate::topology::face::p3::create_uv_trim_curves(&k, &mut b, f, false, None).unwrap();
        let up_fu = fp2::upward_faceuse(&b, f).unwrap().unwrap();
        let all_lus = b.faceuse(up_fu).unwrap().loopuses.clone();
        assert_eq!(all_lus.len(), 71);

        // Seed indices with only the outer loop, then append all 70 holes one by one.
        b.faceuse_mut(up_fu).unwrap().loopuses.truncate(1);
        let mut vtx_idx = FaceVertexIndex::new(&b, f).unwrap();
        let mut loop_idx = FaceLoopIndex::new(&k, &b, f).unwrap();
        for &lu in &all_lus[1..] {
            b.faceuse_mut(up_fu).unwrap().loopuses.push(lu);
            vtx_idx.append_loopuse_vertices(&b, lu).unwrap();
            loop_idx.append_inner_loopuse(&k, &b, lu).unwrap();
        }

        // Logarithmic bucket count: strictly fewer than 6 buckets for 284 vertices / 70 loops.
        assert!(vtx_idx.buckets.len() <= 5);
        assert!(loop_idx.bucket_count() <= 4);

        // Exact face_vertices order preserved on both global and local queries.
        let full_verts = face_vertices(&b, f, false, None).unwrap();
        assert_eq!(vtx_idx.near(Point3::ZERO, f64::NAN), full_verts);
        let local_hits = vtx_idx.near(Point3::new(50.0, 50.0, 0.0), 10.0);
        let full_pos = |v: VertexId| full_verts.iter().position(|&x| x == v).unwrap();
        assert!(local_hits
            .windows(2)
            .all(|w| full_pos(w[0]) < full_pos(w[1])));

        // Exact ascending loop order preserved on inner-loop candidate queries across every
        // bucket and the tail, matching a freshly built index.
        let fresh_loop_idx = FaceLoopIndex::new(&k, &b, f).unwrap();
        let full_loops = fp2::loops(&b, f, false, None).unwrap();
        let full_loop_pos = |l: LoopId| full_loops.iter().position(|&x| x == l).unwrap();
        for &lu_idx in &[1usize, 35, 70] {
            let lu = all_lus[lu_idx];
            let eu = loopuse::edgeuses(&b, lu, None, None).unwrap()[0];
            let trim_pt = crate::topology::edgeuse::p3::normalized_evaluate(
                &k, &mut b, eu, 0.5, true, false, false,
            )
            .unwrap()
            .point;
            let surface = b.face(f).unwrap().surface.as_ref().unwrap();
            let excl =
                WalkExclusion::at(&k, &b, f, surface, Point2::new(trim_pt.x, trim_pt.y)).unwrap();
            let cands = loop_idx.candidate_inner_loops(&b, &excl);
            let fresh_cands = fresh_loop_idx.candidate_inner_loops(&b, &excl);
            assert!(!cands.is_empty());
            assert_eq!(cands, fresh_cands);
            assert!(cands
                .windows(2)
                .all(|w| full_loop_pos(w[0]) < full_loop_pos(w[1])));
        }
    }
}
