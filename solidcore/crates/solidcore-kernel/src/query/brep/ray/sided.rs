//! Live topology objects of several B-reps, for a topology solve between them.
//!
//! Not upstream: there a solve between two B-reps names their objects by pointer, so one solve
//! reads both. Here each B-rep has arenas of its own, and a handle alone does not say whose it
//! is: [`SidedBrepObjects`] names each object with its B-rep ([`SideObject`]) and asks that
//! B-rep's own [`LiveBrepObjects`], so no B-rep has to be merged into another to be measured
//! against it.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::sync::Arc;

use super::live::{borrow_conflict, LiveBrepObjects, LiveSurfaceContext, SideObject};
use super::FaceBuildMarks;
use crate::curve::curve::Curve;
use crate::error::{Result, SolidError};
use crate::geom::extent1d::Extent1d;
use crate::geom::extent2d::Extent2d;
use crate::geom::object::ShapeMember;
use crate::intersect::topology_solver::p1::TopologyObjects;
use crate::kernel::Kernel;
use crate::math::{Point2, Point3};
use crate::surface::surface::p1::{LentSurfaceCache, SurfaceSolveContext};
use crate::surface::surface::Surface;
use crate::surface::surface_cache::face_context::FaceQueries;
use crate::surface::surface_cache::{SurfaceCache, SurfaceCacheState};
use crate::topology::brep_cache::CacheObject;
use crate::topology::{Brep, BrepId, FaceId};

const OP: &str = "query::brep::ray::sided";

/// A face's cache on [`SideObject`] handles, which every solve only reading it is handed, with
/// the marks of what it was made from.
type Lent = (FaceBuildMarks, Arc<SurfaceCache<SideObject>>);

/// The topology solver's view of several B-reps at once (see the module docs). A shape given to
/// a solve on it names B-rep `i` as [`BrepId::from_index`]`(i)`, whatever the B-rep's own
/// identity says.
pub struct SidedBrepObjects<'a, 'i> {
    sides: Vec<LiveBrepObjects<'a, 'i>>,
    lent: RefCell<BTreeMap<(usize, FaceId), Lent>>,
}

impl<'a, 'i> SidedBrepObjects<'a, 'i> {
    /// The objects of `sides`, B-rep `i` that of `sides[i]`.
    #[must_use]
    pub fn new(sides: Vec<LiveBrepObjects<'a, 'i>>) -> Self {
        Self {
            sides,
            lent: RefCell::default(),
        }
    }

    /// The objects given to [`SidedBrepObjects::new`], with the caches the solves made.
    #[must_use]
    pub fn into_sides(self) -> Vec<LiveBrepObjects<'a, 'i>> {
        self.sides
    }

    fn side(&self, i: usize) -> Result<&LiveBrepObjects<'a, 'i>> {
        self.sides
            .get(i)
            .ok_or_else(|| SolidError::invalid_input(OP, "handle of an absent B-rep"))
    }
}

/// The side a shape member's B-rep is, and the B-rep's id there.
fn side_of(brep: BrepId) -> Result<usize> {
    usize::try_from(brep.index()).map_err(|_| SolidError::invalid_input(OP, "B-rep index"))
}

fn on_side(i: usize) -> impl Fn(CacheObject) -> SideObject {
    move |o| SideObject(i, o)
}

impl TopologyObjects<SideObject> for SidedBrepObjects<'_, '_> {
    fn surface_solve_context(&self) -> Option<Box<dyn SurfaceSolveContext<SideObject> + '_>> {
        Some(Box::new(SidedSurfaceContext(self)))
    }
    fn classify_face_point(
        &self,
        k: &Kernel,
        face: SideObject,
        uv: Point2,
        tolerance: f64,
        boundaries: bool,
        use_uv: bool,
    ) -> Option<Result<i32>> {
        match self.side(face.0) {
            Ok(side) => side.classify_face_point(k, face.1, uv, tolerance, boundaries, use_uv),
            Err(e) => Some(Err(e)),
        }
    }
    fn classifies_on_face(
        &self,
        k: &Kernel,
        face: SideObject,
        point: Point3,
        tolerance: f64,
    ) -> Option<Result<bool>> {
        match self.side(face.0) {
            Ok(side) => side.classifies_on_face(k, face.1, point, tolerance),
            Err(e) => Some(Err(e)),
        }
    }
    fn curve(&self, object: SideObject) -> Result<&Curve> {
        self.side(object.0)?.curve(object.1)
    }
    fn surface(&self, object: SideObject) -> Result<&Surface> {
        self.side(object.0)?.surface(object.1)
    }
    fn analytic_curve_handle(&self, curve: SideObject) -> Option<SideObject> {
        self.side(curve.0)
            .ok()?
            .analytic_curve_handle(curve.1)
            .map(on_side(curve.0))
    }
    fn vertex_point(&self, vertex: SideObject) -> Result<Point3> {
        self.side(vertex.0)?.vertex_point(vertex.1)
    }
    fn vertex_tolerance(&self, vertex: SideObject) -> Result<f64> {
        self.side(vertex.0)?.vertex_tolerance(vertex.1)
    }
    fn curve_edge(&self, curve: SideObject) -> Result<Option<SideObject>> {
        let edge = self.side(curve.0)?.curve_edge(curve.1)?;
        Ok(edge.map(on_side(curve.0)))
    }
    fn edge_curve(&self, edge: SideObject) -> Result<Option<SideObject>> {
        let curve = self.side(edge.0)?.edge_curve(edge.1)?;
        Ok(curve.map(on_side(edge.0)))
    }
    fn edge_interval(&self, edge: SideObject) -> Result<Extent1d> {
        self.side(edge.0)?.edge_interval(edge.1)
    }
    fn edge_tolerance(&self, edge: SideObject) -> Result<f64> {
        self.side(edge.0)?.edge_tolerance(edge.1)
    }
    fn surface_face(&self, surface: SideObject) -> Result<Option<SideObject>> {
        let face = self.side(surface.0)?.surface_face(surface.1)?;
        Ok(face.map(on_side(surface.0)))
    }
    fn face_surface(&self, face: SideObject) -> Result<SideObject> {
        self.side(face.0)?.face_surface(face.1).map(on_side(face.0))
    }
    fn face_uv_domain(&self, face: SideObject) -> Result<Extent2d> {
        self.side(face.0)?.face_uv_domain(face.1)
    }
    fn face_tolerance(&self, face: SideObject) -> Result<f64> {
        self.side(face.0)?.face_tolerance(face.1)
    }
    fn with_face_entity_mut(
        &self,
        face: SideObject,
        f: &mut dyn FnMut(&mut Brep, FaceId) -> Result<()>,
    ) -> Option<Result<()>> {
        match self.side(face.0) {
            Ok(side) => side.with_face_entity_mut(face.1, f),
            Err(e) => Some(Err(e)),
        }
    }
    fn surface_owner(&self, surface: SideObject) -> Result<Option<SideObject>> {
        let owner = self.side(surface.0)?.surface_owner(surface.1)?;
        Ok(owner.map(on_side(surface.0)))
    }
    fn object_zone_tol_3d(&self, k: &Kernel, object: SideObject) -> Result<f64> {
        self.side(object.0)?.object_zone_tol_3d(k, object.1)
    }
    fn shape_member_object(&self, member: ShapeMember) -> Result<SideObject> {
        let (brep, object) = match member {
            ShapeMember::Vertex((b, v)) => (b, CacheObject::Vertex(v)),
            ShapeMember::Edge((b, e)) => (b, CacheObject::Edge(e)),
            ShapeMember::Face((b, f)) => (b, CacheObject::Face(f)),
            ShapeMember::Other => return Err(SolidError::port_invariant(OP, "not a shape member")),
        };
        let i = side_of(brep)?;
        self.side(i)?;
        Ok(SideObject(i, object))
    }
    fn shape_member(&self, object: SideObject) -> ShapeMember {
        let Ok(i) = u32::try_from(object.0) else {
            return ShapeMember::Other;
        };
        let brep = BrepId::from_index(i);
        match object.1 {
            CacheObject::Vertex(v) => ShapeMember::Vertex((brep, v)),
            CacheObject::Edge(e) => ShapeMember::Edge((brep, e)),
            CacheObject::Face(f) => ShapeMember::Face((brep, f)),
            _ => ShapeMember::Other,
        }
    }
}

struct SidedSurfaceContext<'s, 'a, 'i>(&'s SidedBrepObjects<'a, 'i>);

impl core::fmt::Debug for SidedSurfaceContext<'_, '_, '_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("SidedSurfaceContext")
            .finish_non_exhaustive()
    }
}

impl SidedSurfaceContext<'_, '_, '_> {
    /// The side and face of a surface handle.
    fn face_of(handle: SideObject) -> Result<(usize, FaceId)> {
        match handle {
            SideObject(i, CacheObject::Surface(face)) => Ok((i, face)),
            _ => Err(SolidError::invalid_input(OP, "expected surface handle")),
        }
    }

    /// `f` on the face queries of the side `i`.
    fn queries<T>(
        &self,
        i: usize,
        f: impl FnOnce(&LiveSurfaceContext<'_, '_, '_>) -> T,
    ) -> Result<T> {
        Ok(f(&LiveSurfaceContext(self.0.side(i)?)))
    }
}

impl SurfaceSolveContext<SideObject> for SidedSurfaceContext<'_, '_, '_> {
    fn build_surface_cache(
        &mut self,
        k: &Kernel,
        surface: &Surface,
        handle: Option<SideObject>,
    ) -> Result<SurfaceCache<SideObject>> {
        let Some(handle) = handle else {
            return crate::surface::surface::p2::surface_cache(k, surface, None);
        };
        let (i, face) = Self::face_of(handle)?;
        let of_side = on_side(i);
        let faces = &self.0.side(i)?.faces;
        faces.cache_mapped(k, face, |c| Ok(of_side(c)))
    }

    /// As [`LiveBrepObjects`] lends its caches: every solve that only reads a face's cache is
    /// handed one copy of it, made again once the face's trims or tolerances are others.
    fn lend_surface_cache(
        &mut self,
        k: &Kernel,
        surface: &Surface,
        handle: Option<SideObject>,
    ) -> Result<LentSurfaceCache<SideObject>> {
        let Some(key) = handle.map(Self::face_of).transpose()? else {
            return self
                .build_surface_cache(k, surface, handle)
                .map(LentSurfaceCache::Owned);
        };
        let side = self.0.side(key.0)?;
        if let Some((marks, lent)) = self.0.lent.try_borrow().map_err(borrow_conflict)?.get(&key) {
            if side.with_brep(|b| marks.hold(b, key.1))? {
                return Ok(LentSurfaceCache::Shared(Arc::clone(lent)));
            }
        }
        let cache = self.build_surface_cache(k, surface, handle)?;
        if cache.tree().is_none() || !cache.reads_leave_unchanged()? {
            return Ok(LentSurfaceCache::Owned(cache));
        }
        let lent = Arc::new(cache);
        let marks = side.with_brep(|b| FaceBuildMarks::of(b, key.1))?;
        self.0
            .lent
            .try_borrow_mut()
            .map_err(borrow_conflict)?
            .insert(key, (marks, Arc::clone(&lent)));
        Ok(LentSurfaceCache::Shared(lent))
    }

    fn surface_cache_without_get_tree(
        &mut self,
        k: &Kernel,
        surface: &Surface,
        handle: Option<SideObject>,
    ) -> Result<SurfaceCacheState<SideObject>> {
        let Some(handle) = handle else {
            return crate::surface::surface::p2::surface_cache(k, surface, None)?.state();
        };
        let (i, face) = Self::face_of(handle)?;
        let faces = &self.0.side(i)?.faces;
        faces.cache_state_mapped(k, face, on_side(i))
    }

    fn face_queries(&self) -> Option<&dyn FaceQueries<SideObject>> {
        Some(self)
    }
}

impl FaceQueries<SideObject> for SidedSurfaceContext<'_, '_, '_> {
    fn face_zone_tol_3d(&self, face: SideObject) -> Result<f64> {
        self.queries(face.0, |q| q.face_zone_tol_3d(face.1))?
    }
    fn face_has_loopuses(&self, face: SideObject) -> Result<bool> {
        self.queries(face.0, |q| q.face_has_loopuses(face.1))?
    }
    fn face_point_classify(
        &self,
        k: &Kernel,
        face: SideObject,
        uv: Point2,
        tolerance: f64,
    ) -> Result<(i32, Option<SideObject>)> {
        let (class, object) =
            self.queries(face.0, |q| q.face_point_classify(k, face.1, uv, tolerance))??;
        Ok((class, object.map(on_side(face.0))))
    }
    fn face_point_classify_fast_drop(
        &self,
        k: &Kernel,
        face: SideObject,
        uv: Point2,
        tolerance: f64,
    ) -> Result<(i32, Option<SideObject>)> {
        let (class, object) = self.queries(face.0, |q| {
            q.face_point_classify_fast_drop(k, face.1, uv, tolerance)
        })??;
        Ok((class, object.map(on_side(face.0))))
    }
    fn curve_edge_tolerance(&self, curve: SideObject) -> Option<Result<f64>> {
        self.queries(curve.0, |q| q.curve_edge_tolerance(curve.1))
            .unwrap_or_else(|e| Some(Err(e)))
    }
}
