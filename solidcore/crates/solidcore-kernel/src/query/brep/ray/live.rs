//! Ray solves with live topology and immutable evaluation geometry.
//!
//! Upstream: `source/SMLib/src/SmShell.cpp`, `SmTopologySolver.cpp`.
//!
//! | Rust | Upstream |
//! |------|----------|
//! | `solve_mutable_ray` | `SmShell::RayFire`'s `ShapePointSolve` |
//! | `solve_mutable_brep_point` | `SmBrep::RayFire`'s `BrepPointSolve` |
//! | `solve_mutable_brep_point_kept`, `KeptFaceCaches` | the same, finding the face surface caches earlier ray fires made (`smsurf_GetSurfaceCache`) |
//! | [`LiveBrepObjects`] | Geometry pointers and live topology reads during the solve |
//! | [`BrepFaceServices`], [`FaceCaches`], [`SidedFaceServices`], [`SideObject`] | `smsurf_GetSurfaceCache` / `SmFace::PointClassify` of face surfaces on mutable B-reps |
//! | [`CurveFaceServices`], [`CurveFaceObject`] | the same for a free curve's solve against a face's surface |
//!
//! Deviations: exact evaluation copies satisfy the solver's borrowed-geometry API. Each
//! is made the first time a solve reads that edge's curve or face's surface, so a solve
//! copies only the geometry it reaches, not the whole B-rep's (a copy that fails fails
//! that read, not the solve's setup).
//! A checked, operation-local `RefCell` lends the original B-rep to lazy face queries;
//! topology remains in its typed arenas. No B-rep copy or restarted solve is used.

use std::cell::{Cell, OnceCell, RefCell};
use std::collections::BTreeMap;
use std::sync::Arc;

use super::{cache_handle, face_surface_cache, prepare_surface_cache, FaceBuildMarks};
use crate::curve::curve::Curve;
use crate::error::query::QueryFailure;
use crate::error::{EntityRef, Result, SolidError};
use crate::geom::extent1d::Extent1d;
use crate::geom::extent2d::Extent2d;
use crate::geom::object::Shape;
use crate::geom::object::ShapeMember;
use crate::geom::solution_array::SolutionArray;
use crate::intersect::point_class::PointClassification;
use crate::intersect::topology_solver::p1::{TopologyObjects, TopologySolver};
use crate::intersect::topology_solver::p2::TopologySolveOptions;
use crate::kernel::Kernel;
use crate::math::{Point2, Point3};
use crate::query::brep::BrepIdentity;
use crate::query::face::p1::Point3dClassifyOptions;
use crate::query::face::p2::{point_classify_live, PointClassifyOptions};
use crate::surface::surface::p1::{LentSurfaceCache, SurfaceSolveContext};
use crate::surface::surface::Surface;
use crate::surface::surface_cache::face_context::FaceQueries;
use crate::surface::surface_cache::{SurfaceCache, SurfaceCacheState};
use crate::topology::brep_cache::{BrepCache, BrepObjects, CacheObject};
use crate::topology::{Brep, BrepEdit, FaceId};

const OP: &str = "query::brep::ray::live";
fn borrow_conflict(_: impl core::fmt::Debug) -> SolidError {
    SolidError::invalid_input(OP, "recursive topology borrow during ray solve")
}

pub fn solve_mutable_ray(
    k: &Kernel,
    brep: &mut Brep,
    identity: &BrepIdentity<'_>,
    shape: &Shape,
    point: Point3,
    options: TopologySolveOptions<'_>,
) -> Result<SolutionArray<CacheObject>> {
    let objects = LiveBrepObjects::new(brep, identity, None)?;
    TopologySolver::shape_point_solve(k, &objects, shape, point, options)
}

/// The solutions of `point` against the live B-rep `brep`, its face caches read from and kept in `cache`.
pub fn solve_mutable_brep_point(
    k: &Kernel,
    brep: &mut Brep,
    identity: &BrepIdentity<'_>,
    cache: &BrepCache,
    point: Point3,
    options: TopologySolveOptions<'_>,
) -> Result<SolutionArray<CacheObject>> {
    let objects = LiveBrepObjects::new(brep, identity, Some(cache))?;
    TopologySolver::brep_point_solve(k, &objects, Some(CacheObject::Brep), point, options)
}

/// [`solve_mutable_brep_point`] with the face caches `kept` holds from the earlier
/// solves of the same B-rep (made in the same kernel and editing state), which it
/// keeps for the next: upstream's `smsurf_GetSurfaceCache` finds a face surface's
/// cache made by an earlier ray fire, so each face's cache is made once.
pub fn solve_mutable_brep_point_kept(
    k: &Kernel,
    mut brep: BrepEdit<'_>,
    identity: &BrepIdentity<'_>,
    cache: &BrepCache,
    kept: &KeptFaceCaches,
    point: Point3,
    options: TopologySolveOptions<'_>,
) -> Result<SolutionArray<CacheObject>> {
    let key = FaceCacheKey::of(k, &brep);
    let caches = kept.take(&key);
    let built_before: Vec<FaceId> = built_faces(&caches).collect();
    let objects = LiveBrepObjects::with_face_caches(
        brep.reborrow(),
        identity,
        Some(cache),
        caches,
        kept.copies.take(),
    );
    let solved =
        TopologySolver::brep_point_solve(k, &objects, Some(CacheObject::Brep), point, options);
    let (caches, copies) = objects.into_face_caches();
    kept.copies.set(copies);
    // (#6478) `built_faces` walks a `BTreeMap` in key order, so `built_before` is sorted: a
    // binary search, where a scan of it per face made every ray fire quadratic in the faces
    // with a tree (a plate with many holes, solved once per blend section).
    let built = built_faces(&caches)
        .filter(|f| built_before.binary_search(f).is_err())
        .count();
    kept.put(&key, caches, built);
    solved
}

/// The faces of `caches` whose cache has its tree (made by a solve's `GetTree`).
fn built_faces(caches: &FaceCaches) -> impl Iterator<Item = FaceId> + '_ {
    caches
        .kept
        .iter()
        .filter(|(_, cache)| cache.tree().is_some())
        .map(|(&face, _)| face)
}

/// What a face cache's build reads besides the B-rep's geometry and topology (not
/// upstream): the kernel's tolerances, its context scalars and fixes, and whether
/// the B-rep is being edited. Kept face caches serve a later solve only under an
/// equal key (the scalars bit for bit), so a solve gets the cache a build in its own
/// state would have made first.
#[derive(Debug, Clone, Copy, PartialEq)]
struct FaceCacheKey {
    tolerances: crate::kernel::Tolerances,
    context_bits: [u64; 3],
    doing_boolean: bool,
    fixes: crate::kernel::UpstreamFixes,
    editing_enabled: bool,
}

impl FaceCacheKey {
    fn of(k: &Kernel, b: &Brep) -> Self {
        let c = &k.context;
        Self {
            tolerances: k.tolerances,
            context_bits: [
                c.this_zone_tol_3d().to_bits(),
                c.stored_model_size_estimate().to_bits(),
                c.stored_large_small_size_ratio().to_bits(),
            ],
            doing_boolean: c.doing_boolean(),
            fixes: k.fixes,
            editing_enabled: b.editing_enabled(),
        }
    }
}

/// The face caches the ray solves of one B-rep keep from one solve to the next
/// (upstream keeps each face surface's trimmed cache on the surface,
/// `SmCacheMgrTSrf::CacheMakeOrValidate`, until the face is edited). Held by the
/// operation that owns the B-rep's queries ([`crate::query::brep::BrepQuery`]), which
/// is made again after the B-rep is edited; never global. A solve takes the caches
/// and hands them back, so a solve nested in another (on the same holder) starts
/// without them, as before.
pub struct KeptFaceCaches {
    kept: Cell<Option<(FaceCacheKey, FaceCaches)>>,
    /// The emptied slots of the last solve's evaluation copies, for the next one to fill.
    copies: Cell<EvaluationCopies>,
    /// How many face cache trees the solves built (a measure only; no result reads it).
    builds: Cell<usize>,
}

impl core::fmt::Debug for KeptFaceCaches {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("KeptFaceCaches")
            .field("builds", &self.builds.get())
            .finish_non_exhaustive()
    }
}

impl Default for KeptFaceCaches {
    fn default() -> Self {
        Self::new()
    }
}

impl KeptFaceCaches {
    /// None kept yet.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            kept: Cell::new(None),
            copies: Cell::new(EvaluationCopies::new()),
            builds: Cell::new(0),
        }
    }

    /// The kept caches when they were made under `key`, else none.
    fn take(&self, key: &FaceCacheKey) -> FaceCaches {
        match self.kept.take() {
            Some((kept_key, caches)) if kept_key == *key => caches,
            _ => FaceCaches::new(),
        }
    }

    /// Keeps `caches`, made under `key`, of which `built` built their tree.
    fn put(&self, key: &FaceCacheKey, caches: FaceCaches, built: usize) {
        self.kept.set(Some((*key, caches)));
        self.builds.set(self.builds.get().saturating_add(built));
    }

    /// Keeps the kept caches (and lent copies) of the faces `keep` names only, for a
    /// B-rep whose other faces' caches no longer fit it: what a face's cache build read
    /// changed for them (a trim made, a tolerance raised), and for the kept ones it did
    /// not, so each answers as the cache a build now would make.
    pub fn retain_faces(&self, mut keep: impl FnMut(FaceId) -> bool) {
        if let Some((key, mut caches)) = self.kept.take() {
            let FaceCaches { kept, lent, marks } = &mut caches;
            kept.retain(|&face, _| keep(face));
            lent.retain(|face, _| kept.contains_key(face));
            // (a dropped face's marks go with its cache: the next build marks it afresh)
            marks.retain(|face, _| kept.contains_key(face));
            self.kept.set(Some((key, caches)));
        }
    }

    /// The faces with a kept cache, in id order.
    #[must_use]
    pub fn kept_faces(&self) -> Vec<FaceId> {
        let kept = self.kept.take();
        let faces = kept
            .as_ref()
            .map(|(_, caches)| caches.kept.keys().copied().collect())
            .unwrap_or_default();
        self.kept.set(kept);
        faces
    }

    /// Runs `f` with a [`BrepFaceServices`] seeded from the kept face caches for `(k, brep)`
    /// and puts the updated caches back afterwards.
    pub fn with_services<T>(
        &self,
        k: &Kernel,
        brep: &mut Brep,
        f: impl FnOnce(&mut BrepFaceServices<'_>) -> Result<T>,
    ) -> Result<T> {
        let key = FaceCacheKey::of(k, brep);
        let caches = self.take(&key);
        let built_before: Vec<FaceId> = built_faces(&caches).collect();
        let mut services = BrepFaceServices::with_caches(brep, caches);
        let res = f(&mut services);
        let caches = services.into_caches();
        let built = built_faces(&caches)
            .filter(|face| !built_before.contains(face))
            .count();
        self.put(&key, caches, built);
        res
    }

    /// Classifies `uv` on `face` using the kept face cache if present under `(k, brep)`.
    pub fn point_classify(
        &self,
        k: &Kernel,
        brep: &mut Brep,
        face: FaceId,
        uv: Point2,
        pc: &mut PointClassification<EntityRef>,
        options: PointClassifyOptions,
    ) -> Result<()> {
        let key = FaceCacheKey::of(k, brep);
        let mut caches = self.take(&key);
        if let Err(e) = caches.drop_if_stale(brep, face) {
            self.put(&key, caches, 0);
            return Err(e);
        }
        let res = point_classify_live(k, brep.into(), face, uv, pc, options, caches.get(&face));
        self.put(&key, caches, 0);
        res
    }

    /// How many face cache trees the solves built.
    #[cfg(test)]
    pub(crate) fn builds(&self) -> usize {
        self.builds.get()
    }
}

impl<'a, 'i> LiveBrepObjects<'a, 'i> {
    /// The topology solver's view of `brep` for one solve: the geometry as exact
    /// evaluation copies, each made when the solve first reads it, the topology read
    /// live, and the face caches and classifications the solve requests made on `brep`
    /// itself (upstream's `smsurf_GetSurfaceCache` and `SmFace::PointClassify`, which
    /// create UV trim curves). `cache` is the B-rep's cache for `BrepPointSolve`, `None`
    /// for shape solves.
    ///
    /// # Errors
    ///
    /// None at present; the evaluation copies' errors are those of the reads.
    pub fn new(
        brep: &'a mut Brep,
        identity: &'a BrepIdentity<'i>,
        cache: Option<&'a BrepCache>,
    ) -> Result<Self> {
        Ok(Self::with_face_caches(
            brep.into(),
            identity,
            cache,
            FaceCaches::new(),
            EvaluationCopies::new(),
        ))
    }

    /// [`LiveBrepObjects::new`] with the face caches earlier solves of the same
    /// unchanged B-rep made ([`BrepFaceServices::with_caches`]).
    fn with_face_caches(
        brep: BrepEdit<'a>,
        identity: &'a BrepIdentity<'i>,
        cache: Option<&'a BrepCache>,
        face_caches: FaceCaches,
        mut copies: EvaluationCopies,
    ) -> Self {
        copies.fit(&brep);
        Self {
            faces: BrepFaceServices::with_edit(brep, face_caches),
            identity,
            cache,
            copies,
        }
    }

    /// The face caches made so far and the emptied evaluation copies, for
    /// [`LiveBrepObjects::with_face_caches`].
    fn into_face_caches(self) -> (FaceCaches, EvaluationCopies) {
        let mut copies = self.copies;
        copies.clear();
        (self.faces.into_caches(), copies)
    }
}

/// Live topology objects for the topology solver over one mutable B-rep (see
/// [`LiveBrepObjects::new`]).
pub struct LiveBrepObjects<'a, 'i> {
    faces: BrepFaceServices<'a>,
    identity: &'a BrepIdentity<'i>,
    cache: Option<&'a BrepCache>,
    copies: EvaluationCopies,
}

/// The evaluation copies one solve made of the edge curves and face surfaces it read. A solve
/// reads a few of them, so what it leaves to the next is the slots alone, emptied where it
/// filled them: laying them out anew for every solve is a walk over every edge and face.
#[derive(Default)]
struct EvaluationCopies {
    /// The copy of each edge curve, made on first read, by arena slot.
    curves: Vec<OnceCell<Box<Curve>>>,
    /// The copy of each face surface, made on first read, by arena slot.
    surfaces: Vec<OnceCell<Box<Surface>>>,
    /// The filled slots.
    filled: RefCell<Vec<CacheObject>>,
}

impl EvaluationCopies {
    const fn new() -> Self {
        Self {
            curves: Vec::new(),
            surfaces: Vec::new(),
            filled: RefCell::new(Vec::new()),
        }
    }

    /// One slot for each edge and face slot of `brep`.
    fn fit(&mut self, brep: &Brep) {
        self.curves
            .resize_with(brep.edges().slot_count(), OnceCell::new);
        self.surfaces
            .resize_with(brep.faces().slot_count(), OnceCell::new);
    }

    /// Empties the filled slots.
    fn clear(&mut self) {
        while let Some(object) = self.filled.get_mut().pop() {
            match object {
                CacheObject::Curve(edge) => {
                    if let Some(slot) = self.curves.get_mut(slot_of(edge.index())) {
                        slot.take();
                    }
                }
                CacheObject::Surface(face) => {
                    if let Some(slot) = self.surfaces.get_mut(slot_of(face.index())) {
                        slot.take();
                    }
                }
                _ => {}
            }
        }
    }
}

/// The index of an arena slot in [`LiveBrepObjects`]' copy vectors.
fn slot_of(index: u32) -> usize {
    usize::try_from(index).unwrap_or(usize::MAX)
}

impl LiveBrepObjects<'_, '_> {
    /// Runs `f` on the B-rep between solves (what a caller reads from it after one).
    ///
    /// # Errors
    ///
    /// `InvalidInput` when called from inside a solve that holds the B-rep mutably;
    /// those of `f`.
    pub fn with_brep<T>(&self, f: impl FnOnce(&Brep) -> Result<T>) -> Result<T> {
        self.faces.with_brep(f)
    }

    fn read<T>(&self, f: impl FnOnce(&BrepObjects<'_>) -> Result<T>) -> Result<T> {
        let brep = self.faces.brep.try_borrow().map_err(borrow_conflict)?;
        f(&BrepObjects {
            preparation: None,
            brep: &brep,
            brep_id: self.identity.brep_id,
            cache: self.cache,
            keys: self.identity.keys,
            owner_of: self.identity.owner_of,
        })
    }

    fn cache(&self, k: &Kernel, face: FaceId) -> Result<SurfaceCache<CacheObject>> {
        self.faces.cache(k, face)
    }

    #[allow(clippy::too_many_arguments)]
    fn classify(
        &self,
        k: &Kernel,
        face: CacheObject,
        uv: Point2,
        src_tol: f64,
        do_boundaries: bool,
        use_uv: bool,
        ignore_native_status: bool,
    ) -> Result<(i32, Option<CacheObject>)> {
        self.faces.classify(
            k,
            face,
            uv,
            src_tol,
            do_boundaries,
            use_uv,
            ignore_native_status,
        )
    }
}

impl TopologyObjects<CacheObject> for LiveBrepObjects<'_, '_> {
    fn brep_cache(&self, brep: CacheObject) -> Result<&BrepCache> {
        if brep != CacheObject::Brep {
            return Err(SolidError::invalid_input(OP, "expected B-rep handle"));
        }
        self.cache
            .ok_or_else(|| SolidError::invalid_input(OP, "ray solve has no B-rep cache"))
    }
    fn surface_solve_context(&self) -> Option<Box<dyn SurfaceSolveContext<CacheObject> + '_>> {
        Some(Box::new(LiveSurfaceContext(self)))
    }
    fn classify_face_point(
        &self,
        k: &Kernel,
        face: CacheObject,
        uv: Point2,
        tolerance: f64,
        boundaries: bool,
        use_uv: bool,
    ) -> Option<Result<i32>> {
        Some(
            self.classify(k, face, uv, tolerance, boundaries, use_uv, true)
                .map(|r| r.0),
        )
    }
    fn classifies_on_face(
        &self,
        k: &Kernel,
        face: CacheObject,
        point: Point3,
        tolerance: f64,
    ) -> Option<Result<bool>> {
        Some((|| {
            let CacheObject::Face(face) = face else {
                return Err(SolidError::invalid_input(OP, "expected face handle"));
            };
            // the B-rep lent on: written only where the classification makes a lazy edit
            // (a face's first trimmed cache, a missing UV trim)
            let mut door = self.faces.brep.try_borrow_mut().map_err(borrow_conflict)?;
            let mut pc = PointClassification::new(tolerance);
            for tol in [tolerance, tolerance * 100.0] {
                match crate::query::face::p1::point_3d_classify_edit(
                    k,
                    door.reborrow(),
                    face,
                    point,
                    tol,
                    true,
                    &mut pc,
                    Point3dClassifyOptions::default(),
                ) {
                    Ok(_) => {
                        return Ok(
                            pc.point_class() == crate::intersect::point_class::PointClassType::Face
                        )
                    }
                    Err(e) if e.is_unported_or_cancelled() => return Err(e),
                    Err(_) => {}
                }
            }
            Ok(false)
        })())
    }
    fn curve(&self, object: CacheObject) -> Result<&Curve> {
        let CacheObject::Curve(edge) = object else {
            return Err(SolidError::invalid_input(OP, "expected curve handle"));
        };
        let cell = self
            .copies
            .curves
            .get(slot_of(edge.index()))
            .ok_or_else(|| SolidError::query(OP, QueryFailure::EdgeWithoutCurve))?;
        if let Some(curve) = cell.get() {
            return Ok(curve.as_ref());
        }
        let copy = self.with_brep(|b| {
            b.edges()
                .get(edge)
                .and_then(|edge| edge.curve.as_ref())
                .ok_or_else(|| SolidError::query(OP, QueryFailure::EdgeWithoutCurve))?
                .clone_for_evaluation()
                .map(Box::new)
        })?;
        self.copies.filled.borrow_mut().push(object);
        Ok(cell.get_or_init(|| copy).as_ref())
    }
    fn surface(&self, object: CacheObject) -> Result<&Surface> {
        let CacheObject::Surface(face) = object else {
            return Err(SolidError::invalid_input(OP, "expected surface handle"));
        };
        let cell = self
            .copies
            .surfaces
            .get(slot_of(face.index()))
            .ok_or_else(|| SolidError::query(OP, QueryFailure::FaceWithoutSurface))?;
        if let Some(surface) = cell.get() {
            return Ok(surface.as_ref());
        }
        let copy = self.with_brep(|b| {
            b.faces()
                .get(face)
                .and_then(|face| face.surface.as_ref())
                .ok_or_else(|| SolidError::query(OP, QueryFailure::FaceWithoutSurface))?
                .clone_for_evaluation()
                .map(Box::new)
        })?;
        self.copies.filled.borrow_mut().push(object);
        Ok(cell.get_or_init(|| copy).as_ref())
    }
    fn analytic_curve_handle(&self, curve: CacheObject) -> Option<CacheObject> {
        Some(curve)
    }
    fn vertex_point(&self, vertex: CacheObject) -> Result<Point3> {
        self.read(|b| b.vertex_point(vertex))
    }
    fn vertex_tolerance(&self, vertex: CacheObject) -> Result<f64> {
        self.read(|b| b.vertex_tolerance(vertex))
    }
    fn curve_edge(&self, curve: CacheObject) -> Result<Option<CacheObject>> {
        self.read(|b| b.curve_edge(curve))
    }
    fn edge_curve(&self, edge: CacheObject) -> Result<Option<CacheObject>> {
        self.read(|b| b.edge_curve(edge))
    }
    fn edge_interval(&self, edge: CacheObject) -> Result<Extent1d> {
        self.read(|b| b.edge_interval(edge))
    }
    fn edge_tolerance(&self, edge: CacheObject) -> Result<f64> {
        self.read(|b| b.edge_tolerance(edge))
    }
    fn surface_face(&self, surface: CacheObject) -> Result<Option<CacheObject>> {
        self.read(|b| b.surface_face(surface))
    }
    fn face_surface(&self, face: CacheObject) -> Result<CacheObject> {
        self.read(|b| b.face_surface(face))
    }
    fn face_uv_domain(&self, face: CacheObject) -> Result<Extent2d> {
        self.read(|b| b.face_uv_domain(face))
    }
    fn face_tolerance(&self, face: CacheObject) -> Result<f64> {
        self.read(|b| b.face_tolerance(face))
    }
    fn with_face_entity_mut(
        &self,
        face: CacheObject,
        f: &mut dyn FnMut(&mut Brep, FaceId) -> Result<()>,
    ) -> Option<Result<()>> {
        Some((|| {
            let CacheObject::Face(face) = face else {
                return Err(SolidError::invalid_input(OP, "expected face handle"));
            };
            // the classification's lazy face queries (UV trim curves, gap caches,
            // tolerance growth) stay on the B-rep, as upstream's; they are queries, so
            // the kept face caches stay
            let mut brep = self.faces.brep.try_borrow_mut().map_err(borrow_conflict)?;
            f(brep.edit()?, face)
        })())
    }
    fn surface_owner(&self, surface: CacheObject) -> Result<Option<CacheObject>> {
        self.read(|b| b.surface_owner(surface))
    }
    fn object_zone_tol_3d(&self, k: &Kernel, object: CacheObject) -> Result<f64> {
        self.read(|b| b.object_zone_tol_3d(k, object))
    }
    fn shape_member_object(&self, member: ShapeMember) -> Result<CacheObject> {
        self.read(|b| b.shape_member_object(member))
    }
    fn shape_member(&self, object: CacheObject) -> ShapeMember {
        let brep = self.identity.brep_id;
        match object {
            CacheObject::Vertex(v) => ShapeMember::Vertex((brep, v)),
            CacheObject::Edge(e) => ShapeMember::Edge((brep, e)),
            CacheObject::Face(f) => ShapeMember::Face((brep, f)),
            _ => ShapeMember::Other,
        }
    }
}

struct LiveSurfaceContext<'a, 'b, 'i>(&'a LiveBrepObjects<'b, 'i>);
impl core::fmt::Debug for LiveSurfaceContext<'_, '_, '_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("LiveSurfaceContext").finish_non_exhaustive()
    }
}
impl SurfaceSolveContext<CacheObject> for LiveSurfaceContext<'_, '_, '_> {
    fn build_surface_cache(
        &mut self,
        k: &Kernel,
        surface: &Surface,
        handle: Option<CacheObject>,
    ) -> Result<SurfaceCache<CacheObject>> {
        let face = match handle {
            Some(CacheObject::Surface(face)) => face,
            // a surface outside the B-rep (no handle): its own cache, as a solve
            // without context builds it
            None => return crate::surface::surface::p2::surface_cache(k, surface, None),
            Some(_) => return Err(SolidError::invalid_input(OP, "expected surface handle")),
        };
        self.0.cache(k, face)
    }
    fn lend_surface_cache(
        &mut self,
        k: &Kernel,
        surface: &Surface,
        handle: Option<CacheObject>,
    ) -> Result<LentSurfaceCache<CacheObject>> {
        match handle {
            Some(CacheObject::Surface(face)) => self.0.faces.lend(k, face),
            _ => self
                .build_surface_cache(k, surface, handle)
                .map(LentSurfaceCache::Owned),
        }
    }
    fn surface_cache_without_get_tree(
        &mut self,
        k: &Kernel,
        surface: &Surface,
        handle: Option<CacheObject>,
    ) -> Result<SurfaceCacheState<CacheObject>> {
        let face = match handle {
            Some(CacheObject::Surface(face)) => face,
            None => return crate::surface::surface::p2::surface_cache(k, surface, None)?.state(),
            Some(_) => return Err(SolidError::invalid_input(OP, "expected surface handle")),
        };
        self.0.faces.cache_state_mapped(k, face, |c| c)
    }
    fn face_queries(&self) -> Option<&dyn FaceQueries<CacheObject>> {
        Some(self)
    }
}
impl FaceQueries<CacheObject> for LiveSurfaceContext<'_, '_, '_> {
    fn face_zone_tol_3d(&self, face: CacheObject) -> Result<f64> {
        self.0.face_tolerance(face)
    }
    fn face_has_loopuses(&self, face: CacheObject) -> Result<bool> {
        self.0.faces.face_has_loopuses(face)
    }
    fn face_point_classify(
        &self,
        k: &Kernel,
        face: CacheObject,
        uv: Point2,
        tolerance: f64,
    ) -> Result<(i32, Option<CacheObject>)> {
        self.0.classify(k, face, uv, tolerance, false, true, false)
    }
    fn face_point_classify_fast_drop(
        &self,
        k: &Kernel,
        face: CacheObject,
        uv: Point2,
        tolerance: f64,
    ) -> Result<(i32, Option<CacheObject>)> {
        self.0.classify(k, face, uv, tolerance, true, false, false)
    }
    fn curve_edge_tolerance(&self, curve: CacheObject) -> Option<Result<f64>> {
        match self.0.curve_edge(curve) {
            Ok(Some(edge)) => Some(self.0.edge_tolerance(edge)),
            Ok(None) => None,
            Err(e) => Some(Err(e)),
        }
    }
}

/// A mutable B-rep's owning-face services for surface solves (upstream's
/// `smsurf_GetSurfaceCache` and `SmFace::PointClassify` on a face's surface): the
/// trimmed cache of a face's surface is made on the B-rep (creating its UV trim
/// curves) the first time a solve asks for it and kept for the operation, and the
/// face classifications run on the B-rep with it. Handles are
/// [`CacheObject::Surface`] of a face; a surface without handle gets its own cache.
pub struct BrepFaceServices<'a> {
    /// The B-rep, written only through [`BrepEdit::edit`] (its lazy edits).
    brep: RefCell<BrepEdit<'a>>,
    caches: RefCell<FaceCaches>,
}

/// The trimmed surface caches a [`BrepFaceServices`] made, by face. A caller that
/// gives several services the same unchanged B-rep keeps them from one to the next
/// ([`BrepFaceServices::with_caches`], [`BrepFaceServices::into_caches`]), as
/// upstream keeps each cache on its surface until the face changes.
#[derive(Debug, Default)]
pub struct FaceCaches {
    /// The kept cache of each face.
    kept: BTreeMap<FaceId, SurfaceCache<CacheObject>>,
    /// The one copy of a face's kept cache that each solve only reading it is handed
    /// ([`BrepFaceServices::lend`]): made on first lend, kept while the kept cache is
    /// (which is not replaced once it has its tree).
    lent: BTreeMap<FaceId, Arc<SurfaceCache<CacheObject>>>,
    /// What each kept cache was built against (#28544): a cache whose marks no longer
    /// hold is dropped before it is read ([`FaceCaches::drop_if_stale`]).
    marks: BTreeMap<FaceId, FaceBuildMarks>,
}

impl FaceCaches {
    /// None made yet.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// The face's kept cache.
    #[must_use]
    pub fn get(&self, face: &FaceId) -> Option<&SurfaceCache<CacheObject>> {
        self.kept.get(face)
    }

    /// How many faces have a kept cache.
    #[must_use]
    pub fn len(&self) -> usize {
        self.kept.len()
    }

    /// Whether no face has a kept cache.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.kept.is_empty()
    }

    /// Drops every kept cache (and lent copy).
    pub fn clear(&mut self) {
        self.kept.clear();
        self.lent.clear();
        self.marks.clear();
    }

    /// Drops the face's kept cache, its lent copy and its marks when the face's trims or
    /// tolerances are no longer those the cache was built against
    /// ([`FaceBuildMarks::hold`]): the next read builds it again against the B-rep as it
    /// is. Not upstream (#28544): upstream keeps the cache until the face itself is edited,
    /// and another face's UV trim pass can rewrite this face's trims meanwhile.
    ///
    /// # Errors
    ///
    /// Those of the topology reads.
    pub(super) fn drop_if_stale(&mut self, b: &Brep, face: FaceId) -> Result<()> {
        if let Some(marks) = self.marks.get(&face) {
            if !marks.hold(b, face)? {
                self.kept.remove(&face);
                self.lent.remove(&face);
                self.marks.remove(&face);
            }
        }
        Ok(())
    }

    /// Records what the face's kept cache was just built against.
    ///
    /// # Errors
    ///
    /// Those of the topology reads.
    fn mark_built(&mut self, b: &Brep, face: FaceId) -> Result<()> {
        self.marks.insert(face, FaceBuildMarks::of(b, face)?);
        Ok(())
    }

    /// The face's kept cache, to change in a test (its lent copy is dropped).
    #[cfg(test)]
    pub(crate) fn get_mut(&mut self, face: FaceId) -> Option<&mut SurfaceCache<CacheObject>> {
        self.lent.remove(&face);
        self.kept.get_mut(&face)
    }

    /// Keeps `cache` as the face's cache, in place of any it had (and of its lent copy).
    pub(super) fn insert(&mut self, face: FaceId, cache: SurfaceCache<CacheObject>) {
        self.lent.remove(&face);
        self.kept.insert(face, cache);
    }
}

impl core::fmt::Debug for BrepFaceServices<'_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("BrepFaceServices").finish_non_exhaustive()
    }
}

impl<'a> BrepFaceServices<'a> {
    /// The services of `brep` (no cache is made yet).
    #[must_use]
    pub fn new(brep: &'a mut Brep) -> Self {
        Self::with_caches(brep, FaceCaches::new())
    }

    /// The services of `brep` with the face caches an earlier service of the same
    /// B-rep made (see [`FaceCaches`]); the B-rep must not have changed since.
    #[must_use]
    pub fn with_caches(brep: &'a mut Brep, caches: FaceCaches) -> Self {
        Self::with_edit(BrepEdit::new(brep), caches)
    }

    /// [`BrepFaceServices::with_caches`] of a lent B-rep: its lazy edits go through
    /// [`BrepEdit::edit`] (copy on write under [`Brep::with_rollback_on_write`]).
    #[must_use]
    pub fn with_edit(brep: BrepEdit<'a>, caches: FaceCaches) -> Self {
        Self {
            brep: RefCell::new(brep),
            caches: RefCell::new(caches),
        }
    }

    /// The face caches made so far, for [`BrepFaceServices::with_caches`].
    #[must_use]
    pub fn into_caches(self) -> FaceCaches {
        self.caches.into_inner()
    }

    /// Runs `f` on the B-rep between solves.
    ///
    /// # Errors
    ///
    /// `InvalidInput` when called from inside a solve that holds the B-rep mutably;
    /// those of `f`.
    pub fn with_brep<T>(&self, f: impl FnOnce(&Brep) -> Result<T>) -> Result<T> {
        let brep = self.brep.try_borrow().map_err(borrow_conflict)?;
        f(&brep)
    }

    /// [`BrepFaceServices::with_brep`] for an `f` that may make lazy edits on the B-rep (a
    /// classification's trim curves). A face cache they outdate is dropped before its next read.
    ///
    /// # Errors
    ///
    /// As [`BrepFaceServices::with_brep`]; those of [`BrepEdit::edit`].
    pub(crate) fn with_brep_mut<T>(&self, f: impl FnOnce(&mut Brep) -> Result<T>) -> Result<T> {
        let mut brep = self.brep.try_borrow_mut().map_err(borrow_conflict)?;
        f(brep.edit()?)
    }

    fn cache(&self, k: &Kernel, face: FaceId) -> Result<SurfaceCache<CacheObject>> {
        self.cache_mapped(k, face, Ok)
    }

    /// [`BrepFaceServices::cache`] with its handles mapped by `map`: one copy of the
    /// kept cache, made directly in the caller's handle space.
    fn cache_mapped<P: Copy + PartialEq>(
        &self,
        k: &Kernel,
        face: FaceId,
        map: impl Fn(CacheObject) -> Result<P>,
    ) -> Result<SurfaceCache<P>> {
        self.drop_if_stale(face)?;
        // (a kept cache without tree, made for `cache_state_mapped`, is made again
        // and built: its first `GetTree`)
        if let Some(cache) = self
            .caches
            .try_borrow()
            .map_err(borrow_conflict)?
            .get(&face)
            .filter(|cache| cache.tree().is_some())
        {
            return cache.map_handles(map);
        }
        let cache = prepare_surface_cache(
            k,
            self.brep
                .try_borrow_mut()
                .map_err(borrow_conflict)?
                .edit()?,
            face,
        )?;
        let result = cache.map_handles(map)?;
        self.keep(face, cache)?;
        Ok(result)
    }

    /// [`FaceCaches::drop_if_stale`] on this services' B-rep.
    fn drop_if_stale(&self, face: FaceId) -> Result<()> {
        let brep = self.brep.try_borrow().map_err(borrow_conflict)?;
        self.caches
            .try_borrow_mut()
            .map_err(borrow_conflict)?
            .drop_if_stale(&brep, face)
    }

    /// Keeps `cache`, just built, as the face's, with the marks of what it was built
    /// against.
    fn keep(&self, face: FaceId, cache: SurfaceCache<CacheObject>) -> Result<()> {
        let brep = self.brep.try_borrow().map_err(borrow_conflict)?;
        let mut caches = self.caches.try_borrow_mut().map_err(borrow_conflict)?;
        caches.insert(face, cache);
        caches.mark_built(&brep, face)
    }

    /// [`BrepFaceServices::cache`] for a solve that only reads it: the face's lent copy
    /// when there is one, else the copy `cache` makes, kept as the lent copy when it
    /// has its tree and reads leave it as it was
    /// ([`SurfaceCache::reads_leave_unchanged`]). The kept cache is not replaced once
    /// it has its tree, and the lent copy is only read, so every reader reads what a
    /// copy of its own would hold.
    fn lend(&self, k: &Kernel, face: FaceId) -> Result<LentSurfaceCache<CacheObject>> {
        self.drop_if_stale(face)?;
        if let Some(lent) = self
            .caches
            .try_borrow()
            .map_err(borrow_conflict)?
            .lent
            .get(&face)
        {
            return Ok(LentSurfaceCache::Shared(Arc::clone(lent)));
        }
        let cache = self.cache(k, face)?;
        if cache.tree().is_none() || !cache.reads_leave_unchanged()? {
            return Ok(LentSurfaceCache::Owned(cache));
        }
        let lent = Arc::new(cache);
        self.caches
            .try_borrow_mut()
            .map_err(borrow_conflict)?
            .lent
            .insert(face, Arc::clone(&lent));
        Ok(LentSurfaceCache::Shared(lent))
    }

    /// The state bits of the face's cache as `smsurf_GetSurfaceCache` hands it out
    /// without a `GetTree` (those `GlobalPointSolve`'s fast-drop face test reads): of
    /// the kept cache, else of a new one kept without the tree its factory defers
    /// (`face_surface_cache`), until a solve's [`BrepFaceServices::cache_mapped`]
    /// builds it. The state is read from the kept cache in place, as a copy of it
    /// mapped by `map` would answer it ([`SurfaceCache::mapped_state`]).
    fn cache_state_mapped<P: Copy + PartialEq>(
        &self,
        k: &Kernel,
        face: FaceId,
        map: impl Fn(CacheObject) -> P,
    ) -> Result<SurfaceCacheState<P>> {
        self.drop_if_stale(face)?;
        if let Some(cache) = self
            .caches
            .try_borrow()
            .map_err(borrow_conflict)?
            .get(&face)
        {
            return cache.mapped_state(map);
        }
        let cache = face_surface_cache(
            k,
            self.brep
                .try_borrow_mut()
                .map_err(borrow_conflict)?
                .edit()?,
            face,
            false,
        )?;
        let result = cache.mapped_state(map)?;
        self.keep(face, cache)?;
        Ok(result)
    }

    fn classify(
        &self,
        k: &Kernel,
        face: CacheObject,
        uv: Point2,
        src_tol: f64,
        do_boundaries: bool,
        use_uv: bool,
        ignore_native_status: bool,
    ) -> Result<(i32, Option<CacheObject>)> {
        let CacheObject::Face(face) = face else {
            return Err(SolidError::invalid_input(OP, "expected face handle"));
        };
        let mut pc = PointClassification::new(src_tol);
        self.drop_if_stale(face)?;
        let caches = self.caches.try_borrow().map_err(borrow_conflict)?;
        let status = point_classify_live(
            k,
            self.brep
                .try_borrow_mut()
                .map_err(borrow_conflict)?
                .reborrow(),
            face,
            uv,
            &mut pc,
            PointClassifyOptions {
                src_zone_tol_3d: src_tol,
                do_boundary_intersections: do_boundaries,
                use_uv_classification: use_uv,
                ..Default::default()
            },
            caches.get(&face),
        );
        match status {
            Err(
                e @ (SolidError::Unported { .. }
                | SolidError::Cancelled { .. }
                | SolidError::OutOfFuel { .. }
                | SolidError::InvalidInput { .. }
                | SolidError::PortInvariant { .. }
                | SolidError::PreparationRequired { .. }),
            ) => return Err(e),
            Err(_) if ignore_native_status => {}
            status => status?,
        }
        Ok((
            pc.point_class().code(),
            pc.object().map(cache_handle).transpose()?,
        ))
    }
}

impl SurfaceSolveContext<CacheObject> for BrepFaceServices<'_> {
    fn build_surface_cache(
        &mut self,
        k: &Kernel,
        surface: &Surface,
        handle: Option<CacheObject>,
    ) -> Result<SurfaceCache<CacheObject>> {
        match handle {
            Some(CacheObject::Surface(face)) => self.cache(k, face),
            // a surface outside the B-rep: its own cache, as a solve without context
            None => crate::surface::surface::p2::surface_cache(k, surface, None),
            Some(_) => Err(SolidError::invalid_input(OP, "expected surface handle")),
        }
    }
    fn lend_surface_cache(
        &mut self,
        k: &Kernel,
        surface: &Surface,
        handle: Option<CacheObject>,
    ) -> Result<LentSurfaceCache<CacheObject>> {
        match handle {
            Some(CacheObject::Surface(face)) => self.lend(k, face),
            _ => self
                .build_surface_cache(k, surface, handle)
                .map(LentSurfaceCache::Owned),
        }
    }
    fn surface_cache_without_get_tree(
        &mut self,
        k: &Kernel,
        surface: &Surface,
        handle: Option<CacheObject>,
    ) -> Result<SurfaceCacheState<CacheObject>> {
        match handle {
            Some(CacheObject::Surface(face)) => self.cache_state_mapped(k, face, |c| c),
            None => crate::surface::surface::p2::surface_cache(k, surface, None)?.state(),
            Some(_) => Err(SolidError::invalid_input(OP, "expected surface handle")),
        }
    }
    fn face_queries(&self) -> Option<&dyn FaceQueries<CacheObject>> {
        Some(self)
    }
}

impl FaceQueries<CacheObject> for BrepFaceServices<'_> {
    fn face_zone_tol_3d(&self, face: CacheObject) -> Result<f64> {
        let CacheObject::Face(id) = face else {
            return Err(SolidError::invalid_input(OP, "expected face handle"));
        };
        Ok(self
            .brep
            .try_borrow()
            .map_err(borrow_conflict)?
            .face(id)?
            .tolerance)
    }
    fn face_has_loopuses(&self, face: CacheObject) -> Result<bool> {
        let CacheObject::Face(id) = face else {
            return Err(SolidError::invalid_input(OP, "expected face handle"));
        };
        let brep = self.brep.try_borrow().map_err(borrow_conflict)?;
        crate::topology::face::p4::has_loopuses(&brep, id)
    }
    fn face_point_classify(
        &self,
        k: &Kernel,
        face: CacheObject,
        uv: Point2,
        tolerance: f64,
    ) -> Result<(i32, Option<CacheObject>)> {
        self.classify(k, face, uv, tolerance, false, true, false)
    }
    fn face_point_classify_fast_drop(
        &self,
        k: &Kernel,
        face: CacheObject,
        uv: Point2,
        tolerance: f64,
    ) -> Result<(i32, Option<CacheObject>)> {
        self.classify(k, face, uv, tolerance, true, false, false)
    }
    fn curve_edge_tolerance(&self, curve: CacheObject) -> Option<Result<f64>> {
        let (CacheObject::Curve(edge) | CacheObject::Edge(edge)) = curve else {
            return None;
        };
        Some(
            self.brep
                .try_borrow()
                .map_err(borrow_conflict)
                .and_then(|brep| crate::topology::edge::tolerance(&brep, edge)),
        )
    }
}

/// An object of one of several B-reps: the index of its B-rep and its handle there.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SideObject(pub usize, pub CacheObject);

impl crate::geom::solution_array::SolutionObject for SideObject {
    fn kind(&self) -> crate::geom::solution_array::ObjectKind {
        self.1.kind()
    }
}

/// The owning-face services of several mutable B-reps, on [`SideObject`] handles
/// (B-rep `i` is `self.0[i]`).
#[derive(Debug)]
pub struct SidedFaceServices<'a>(pub Vec<BrepFaceServices<'a>>);

impl<'a> SidedFaceServices<'a> {
    fn side(&self, o: SideObject) -> Result<&BrepFaceServices<'a>> {
        self.0
            .get(o.0)
            .ok_or_else(|| SolidError::invalid_input(OP, "handle of an absent B-rep"))
    }
}

impl SurfaceSolveContext<SideObject> for SidedFaceServices<'_> {
    fn build_surface_cache(
        &mut self,
        k: &Kernel,
        surface: &Surface,
        handle: Option<SideObject>,
    ) -> Result<SurfaceCache<SideObject>> {
        let Some(SideObject(i, c)) = handle else {
            return crate::surface::surface::p2::surface_cache(k, surface, None);
        };
        let services = self
            .0
            .get(i)
            .ok_or_else(|| SolidError::invalid_input(OP, "handle of an absent B-rep"))?;
        // (as `BrepFaceServices::build_surface_cache`, mapped to this side in the one
        // copy the fetch makes)
        match c {
            CacheObject::Surface(face) => services.cache_mapped(k, face, |c| Ok(SideObject(i, c))),
            _ => Err(SolidError::invalid_input(OP, "expected surface handle")),
        }
    }
    fn surface_cache_without_get_tree(
        &mut self,
        k: &Kernel,
        surface: &Surface,
        handle: Option<SideObject>,
    ) -> Result<SurfaceCacheState<SideObject>> {
        let Some(SideObject(i, c)) = handle else {
            return crate::surface::surface::p2::surface_cache(k, surface, None)?.state();
        };
        let services = self
            .0
            .get(i)
            .ok_or_else(|| SolidError::invalid_input(OP, "handle of an absent B-rep"))?;
        match c {
            CacheObject::Surface(face) => {
                services.cache_state_mapped(k, face, |c| SideObject(i, c))
            }
            _ => Err(SolidError::invalid_input(OP, "expected surface handle")),
        }
    }
    fn face_queries(&self) -> Option<&dyn FaceQueries<SideObject>> {
        Some(self)
    }
}

impl FaceQueries<SideObject> for SidedFaceServices<'_> {
    fn face_zone_tol_3d(&self, face: SideObject) -> Result<f64> {
        self.side(face)?.face_zone_tol_3d(face.1)
    }
    fn face_has_loopuses(&self, face: SideObject) -> Result<bool> {
        self.side(face)?.face_has_loopuses(face.1)
    }
    fn face_point_classify(
        &self,
        k: &Kernel,
        face: SideObject,
        uv: Point2,
        tolerance: f64,
    ) -> Result<(i32, Option<SideObject>)> {
        let (class, object) = self
            .side(face)?
            .face_point_classify(k, face.1, uv, tolerance)?;
        Ok((class, object.map(|o| SideObject(face.0, o))))
    }
    fn face_point_classify_fast_drop(
        &self,
        k: &Kernel,
        face: SideObject,
        uv: Point2,
        tolerance: f64,
    ) -> Result<(i32, Option<SideObject>)> {
        let (class, object) = self
            .side(face)?
            .face_point_classify_fast_drop(k, face.1, uv, tolerance)?;
        Ok((class, object.map(|o| SideObject(face.0, o))))
    }
    fn curve_edge_tolerance(&self, curve: SideObject) -> Option<Result<f64>> {
        match self.side(curve) {
            Ok(side) => side.curve_edge_tolerance(curve.1),
            Err(e) => Some(Err(e)),
        }
    }
}

/// A solution object of a free curve's solve against a B-rep face's surface (upstream's
/// solutions name the curve, which belongs to no B-rep, and the face's surface): the
/// curve with its natural interval, or a [`CacheObject`] of the B-rep.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum CurveFaceObject {
    /// The free curve (`SmCurve::GetNaturalInterval` is its interval).
    Curve(Extent1d),
    /// An object of the B-rep.
    Brep(CacheObject),
}

impl crate::geom::solution_array::SolutionObject for CurveFaceObject {
    fn kind(&self) -> crate::geom::solution_array::ObjectKind {
        match self {
            Self::Curve(_) => crate::geom::solution_array::ObjectKind::Curve,
            Self::Brep(c) => c.kind(),
        }
    }

    fn natural_interval(&self) -> Option<Extent1d> {
        match self {
            Self::Curve(ivl) => Some(*ivl),
            Self::Brep(_) => None,
        }
    }
}

/// A [`BrepFaceServices`] on [`CurveFaceObject`] handles: the face caches and
/// classifications of its B-rep for a free curve's solve against a face's surface.
#[derive(Debug)]
pub struct CurveFaceServices<'s, 'a>(pub &'s BrepFaceServices<'a>);

fn brep_object(o: CurveFaceObject) -> Result<CacheObject> {
    match o {
        CurveFaceObject::Brep(c) => Ok(c),
        CurveFaceObject::Curve(_) => Err(SolidError::invalid_input(OP, "expected B-rep handle")),
    }
}

impl SurfaceSolveContext<CurveFaceObject> for CurveFaceServices<'_, '_> {
    fn build_surface_cache(
        &mut self,
        k: &Kernel,
        surface: &Surface,
        handle: Option<CurveFaceObject>,
    ) -> Result<SurfaceCache<CurveFaceObject>> {
        // (as `BrepFaceServices::build_surface_cache`, mapped in the one copy the fetch
        // makes)
        match handle {
            Some(CurveFaceObject::Brep(CacheObject::Surface(face))) => {
                self.0
                    .cache_mapped(k, face, |c| Ok(CurveFaceObject::Brep(c)))
            }
            None => crate::surface::surface::p2::surface_cache(k, surface, None),
            Some(_) => Err(SolidError::invalid_input(OP, "expected surface handle")),
        }
    }
    fn surface_cache_without_get_tree(
        &mut self,
        k: &Kernel,
        surface: &Surface,
        handle: Option<CurveFaceObject>,
    ) -> Result<SurfaceCacheState<CurveFaceObject>> {
        match handle {
            Some(CurveFaceObject::Brep(CacheObject::Surface(face))) => {
                self.0.cache_state_mapped(k, face, CurveFaceObject::Brep)
            }
            None => crate::surface::surface::p2::surface_cache(k, surface, None)?.state(),
            Some(_) => Err(SolidError::invalid_input(OP, "expected surface handle")),
        }
    }
    fn face_queries(&self) -> Option<&dyn FaceQueries<CurveFaceObject>> {
        Some(self)
    }

    fn line_operand_interval(&self, curve: CurveFaceObject) -> Option<Extent1d> {
        match curve {
            CurveFaceObject::Curve(interval) if interval.is_bounded() => Some(interval),
            _ => None,
        }
    }
}

impl FaceQueries<CurveFaceObject> for CurveFaceServices<'_, '_> {
    fn face_zone_tol_3d(&self, face: CurveFaceObject) -> Result<f64> {
        self.0.face_zone_tol_3d(brep_object(face)?)
    }
    fn face_has_loopuses(&self, face: CurveFaceObject) -> Result<bool> {
        self.0.face_has_loopuses(brep_object(face)?)
    }
    fn face_point_classify(
        &self,
        k: &Kernel,
        face: CurveFaceObject,
        uv: Point2,
        tolerance: f64,
    ) -> Result<(i32, Option<CurveFaceObject>)> {
        let (class, object) = self
            .0
            .face_point_classify(k, brep_object(face)?, uv, tolerance)?;
        Ok((class, object.map(CurveFaceObject::Brep)))
    }
    fn face_point_classify_fast_drop(
        &self,
        k: &Kernel,
        face: CurveFaceObject,
        uv: Point2,
        tolerance: f64,
    ) -> Result<(i32, Option<CurveFaceObject>)> {
        let (class, object) =
            self.0
                .face_point_classify_fast_drop(k, brep_object(face)?, uv, tolerance)?;
        Ok((class, object.map(CurveFaceObject::Brep)))
    }
    fn curve_edge_tolerance(&self, curve: CurveFaceObject) -> Option<Result<f64>> {
        // (the free curve has no owning edge: upstream's `GetOwner()` is NULL)
        match curve {
            CurveFaceObject::Curve(_) => None,
            CurveFaceObject::Brep(c) => self.0.curve_edge_tolerance(c),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::primitive::api_primitives::create_box;

    /// A solve hands the next one the slots it was given, emptied: nothing it read is left in
    /// them, and they are not laid out again.
    #[test]
    fn a_solve_leaves_its_evaluation_copies_slots_empty_for_the_next() {
        let mut k = Kernel::default();
        let mut b = create_box(&mut k, Point3::ZERO, 1.0, 1.0, 1.0).unwrap();
        let (edge, face) = (
            b.edges().ids().next().unwrap(),
            b.faces().ids().next().unwrap(),
        );
        let identity = BrepIdentity::default();
        let mut copies = EvaluationCopies::new();
        let mut laid_out = None;
        for _ in 0..3 {
            let objects = LiveBrepObjects::with_face_caches(
                (&mut b).into(),
                &identity,
                None,
                FaceCaches::new(),
                copies,
            );
            objects.curve(CacheObject::Curve(edge)).unwrap();
            objects.surface(CacheObject::Surface(face)).unwrap();
            assert_eq!(objects.copies.filled.borrow().len(), 2);
            copies = objects.into_face_caches().1;
            assert!(copies.curves.iter().all(|slot| slot.get().is_none()));
            assert!(copies.surfaces.iter().all(|slot| slot.get().is_none()));
            let slots = (copies.curves.as_ptr(), copies.surfaces.as_ptr());
            assert_eq!(*laid_out.get_or_insert(slots), slots);
        }
        assert_eq!(copies.curves.len(), b.edges().slot_count());
        assert_eq!(copies.surfaces.len(), b.faces().slot_count());
    }
}

/// Encodes a B-rep [`CacheObject`] into an [`OperandObject::Keyed`] handle so free-curve
/// face solves share the single [`OperandObject`] solver monomorphizations.
pub(crate) fn cache_object_to_operand(
    c: CacheObject,
) -> crate::geom::solution_array::OperandObject {
    use crate::geom::solution_array::OperandObject;
    use crate::intersect::point_class::ClassObjectKind;
    match c {
        CacheObject::Brep => OperandObject::keyed(1u64 << 56, ClassObjectKind::Other, None),
        CacheObject::Edge(id) => OperandObject::keyed(
            (2u64 << 56) | u64::from(id.index()),
            ClassObjectKind::Edge,
            None,
        ),
        CacheObject::Face(id) => OperandObject::keyed(
            (3u64 << 56) | u64::from(id.index()),
            ClassObjectKind::Face,
            None,
        ),
        CacheObject::Vertex(id) => OperandObject::keyed(
            (4u64 << 56) | u64::from(id.index()),
            ClassObjectKind::Vertex,
            None,
        ),
        CacheObject::Curve(id) => OperandObject::keyed(
            (5u64 << 56) | u64::from(id.index()),
            ClassObjectKind::Curve,
            None,
        ),
        CacheObject::Surface(id) => OperandObject::keyed(
            (6u64 << 56) | u64::from(id.index()),
            ClassObjectKind::Surface,
            None,
        ),
        CacheObject::PolyVertex(id) => OperandObject::keyed(
            (7u64 << 56) | u64::from(id.index()),
            ClassObjectKind::Other,
            None,
        ),
        CacheObject::PolyEdge(id) => OperandObject::keyed(
            (8u64 << 56) | u64::from(id.index()),
            ClassObjectKind::Other,
            None,
        ),
        CacheObject::PolyFace(id) => OperandObject::keyed(
            (9u64 << 56) | u64::from(id.index()),
            ClassObjectKind::Other,
            None,
        ),
        CacheObject::Other(r) => {
            let mixed = (r.key.0 & 0x00ff_ffff_ffff_ffff)
                ^ ((r.type_code as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15)
                    & 0x00ff_ffff_ffff_ffff);
            OperandObject::keyed((10u64 << 56) | mixed, ClassObjectKind::Other, None)
        }
    }
}

fn operand_to_cache_object(o: crate::geom::solution_array::OperandObject) -> Result<CacheObject> {
    use crate::geom::solution_array::OperandObject;
    let OperandObject::Keyed { key, .. } = o else {
        return Err(SolidError::invalid_input(OP, "expected B-rep handle"));
    };
    let tag = key >> 56;
    let idx = (key & 0xffff_ffff) as u32;
    match tag {
        1 => Ok(CacheObject::Brep),
        2 => Ok(CacheObject::Edge(crate::topology::EdgeId::from_index(idx))),
        3 => Ok(CacheObject::Face(FaceId::from_index(idx))),
        4 => Ok(CacheObject::Vertex(crate::topology::VertexId::from_index(
            idx,
        ))),
        5 => Ok(CacheObject::Curve(crate::topology::EdgeId::from_index(idx))),
        6 => Ok(CacheObject::Surface(FaceId::from_index(idx))),
        7 => Ok(CacheObject::PolyVertex(
            crate::query::poly::PolyVertexId::from_index(idx),
        )),
        8 => Ok(CacheObject::PolyEdge(
            crate::query::poly::PolyEdgeId::from_index(idx),
        )),
        9 => Ok(CacheObject::PolyFace(
            crate::query::poly::PolyFaceId::from_index(idx),
        )),
        _ => Err(SolidError::invalid_input(OP, "expected B-rep handle")),
    }
}

impl CurveFaceServices<'_, '_> {
    /// Encodes a B-rep [`CacheObject`] into an [`OperandObject::Keyed`] handle so free-curve
    /// face solves share the single [`OperandObject`] solver monomorphizations.
    pub(crate) fn operand(c: CacheObject) -> crate::geom::solution_array::OperandObject {
        cache_object_to_operand(c)
    }
}

impl SurfaceSolveContext<crate::geom::solution_array::OperandObject> for CurveFaceServices<'_, '_> {
    fn build_surface_cache(
        &mut self,
        k: &Kernel,
        surface: &Surface,
        handle: Option<crate::geom::solution_array::OperandObject>,
    ) -> Result<SurfaceCache<crate::geom::solution_array::OperandObject>> {
        match handle.map(operand_to_cache_object).transpose()? {
            Some(CacheObject::Surface(face)) => self
                .0
                .cache_mapped(k, face, |c| Ok(cache_object_to_operand(c))),
            None => crate::surface::surface::p2::surface_cache(k, surface, None),
            Some(_) => Err(SolidError::invalid_input(OP, "expected surface handle")),
        }
    }

    fn surface_cache_without_get_tree(
        &mut self,
        k: &Kernel,
        surface: &Surface,
        handle: Option<crate::geom::solution_array::OperandObject>,
    ) -> Result<SurfaceCacheState<crate::geom::solution_array::OperandObject>> {
        match handle.map(operand_to_cache_object).transpose()? {
            Some(CacheObject::Surface(face)) => {
                self.0.cache_state_mapped(k, face, cache_object_to_operand)
            }
            None => crate::surface::surface::p2::surface_cache(k, surface, None)?.state(),
            Some(_) => Err(SolidError::invalid_input(OP, "expected surface handle")),
        }
    }

    fn face_queries(&self) -> Option<&dyn FaceQueries<crate::geom::solution_array::OperandObject>> {
        Some(self)
    }

    fn line_operand_interval(
        &self,
        curve: crate::geom::solution_array::OperandObject,
    ) -> Option<Extent1d> {
        match curve {
            crate::geom::solution_array::OperandObject::CurveTag(0, interval)
                if interval.is_bounded() =>
            {
                Some(interval)
            }
            _ => None,
        }
    }
}

impl FaceQueries<crate::geom::solution_array::OperandObject> for CurveFaceServices<'_, '_> {
    fn face_zone_tol_3d(&self, face: crate::geom::solution_array::OperandObject) -> Result<f64> {
        self.0.face_zone_tol_3d(operand_to_cache_object(face)?)
    }

    fn face_has_loopuses(&self, face: crate::geom::solution_array::OperandObject) -> Result<bool> {
        self.0.face_has_loopuses(operand_to_cache_object(face)?)
    }

    fn face_point_classify(
        &self,
        k: &Kernel,
        face: crate::geom::solution_array::OperandObject,
        uv: Point2,
        tolerance: f64,
    ) -> Result<(i32, Option<crate::geom::solution_array::OperandObject>)> {
        let (class, object) =
            self.0
                .face_point_classify(k, operand_to_cache_object(face)?, uv, tolerance)?;
        Ok((class, object.map(cache_object_to_operand)))
    }

    fn face_point_classify_fast_drop(
        &self,
        k: &Kernel,
        face: crate::geom::solution_array::OperandObject,
        uv: Point2,
        tolerance: f64,
    ) -> Result<(i32, Option<crate::geom::solution_array::OperandObject>)> {
        let (class, object) = self.0.face_point_classify_fast_drop(
            k,
            operand_to_cache_object(face)?,
            uv,
            tolerance,
        )?;
        Ok((class, object.map(cache_object_to_operand)))
    }

    fn curve_edge_tolerance(
        &self,
        curve: crate::geom::solution_array::OperandObject,
    ) -> Option<Result<f64>> {
        match curve {
            crate::geom::solution_array::OperandObject::CurveTag(0, _) => None,
            other => match operand_to_cache_object(other) {
                Ok(c) => self.0.curve_edge_tolerance(c),
                Err(_) => None,
            },
        }
    }
}
