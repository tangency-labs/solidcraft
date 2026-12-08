//! The stub build's bodies (`docs/design/kernel-layer.md` §3, "The acceptance test";
//! §12 step 10c): [`Body`] is a body another kernel holds, the only kind a build with no
//! kernel of its own can have, and each operation that makes or reads a body's geometry refuses,
//! with the words "this build has no geometry kernel". The solidcore build re-exports the
//! adapter's `Body` and these operations instead, under the same names, so a caller compiles in
//! both builds.

use solidcraft_math::det::DetMath;
use std::sync::{Arc, OnceLock};

use solidcraft_kernel_api::points::{ClassifiedPoint, UnitNormal};
use solidcraft_kernel_api::record::{Plane, Region2, Vec2, Vec3};
use solidcraft_kernel_api::topology::{BodyTopology, Numbering, Topology, canonical};
use solidcraft_kernel_api::{FaceHit, HeldBody, HeldCurve, MembersClosest, PlaneDirection, SquareFaceLevel};

pub use solidcraft_kernel_api::BoolOp;
pub use solidcraft_kernel_api::body_values::{BodyDistance, FaceLabel, MaterialSides, Members, PointClass};
pub use solidcraft_kernel_api::face_surface::FaceSurface;

use super::{NO_KERNEL, unanswered};
use crate::{KernelError, Result};

/// The stub's refusal of `what`: the operation's failure, in the stub's words.
fn refused<T>(what: &str) -> Result<T> {
    Err(KernelError::Failed(format!("{what}: {NO_KERNEL}")))
}

/// A body another kernel holds. The stub makes none itself. Its faces, edges and vertices are
/// numbered once, in the record's canonical order, from the topology its kernel gives
/// ([`canonical`], the solidcore build's walk), so an index means the same item in both builds.
#[derive(Clone, Debug)]
pub struct Body(Arc<dyn HeldBody>, Arc<OnceLock<Option<(Topology, Numbering)>>>);

/// The topology of a body whose kernel gives none: no faces, edges or vertices.
static NO_TOPOLOGY: Topology = Topology { faces: Vec::new(), edges: Vec::new(), vertices: 0, material_regions: 0, shells: 0, face_shells: 0 };

/// An edge's curve, as the kernel holding its body gives it.
#[derive(Debug)]
pub struct EdgeCurve(Box<dyn HeldCurve>);

impl EdgeCurve {
    /// The edge's parameter interval on its curve.
    #[must_use]
    pub fn interval(&self) -> [f64; 2] {
        self.0.interval()
    }

    /// The point at parameter `t`.
    #[must_use]
    pub fn point(&self, t: f64) -> Option<Vec3> {
        self.0.point(t).map(Vec3::from)
    }

    /// The unit tangent at parameter `t`.
    #[must_use]
    pub fn tangent(&self, t: f64) -> Option<Vec3> {
        self.0.tangent(t).map(Vec3::from)
    }
}

impl Body {
    /// The body `held`, which its own kernel holds.
    #[must_use]
    pub fn held(held: Arc<dyn HeldBody>) -> Body {
        Body(held, Arc::new(OnceLock::new()))
    }

    /// The body's topology in canonical order and its kernel's ids for each item, numbered the
    /// first time it is asked for; `None` where its kernel gives no topology, or one that does
    /// not number (logged).
    fn numbered(&self) -> Option<&(Topology, Numbering)> {
        self.1
            .get_or_init(|| match self.0.topology()? {
                Ok(t) => {
                    canonical(&t).map_err(|e| log::warn!("the body {} holds gives a topology the stub cannot number ({e})", self.0.backend())).ok()
                }
                Err(e) => {
                    log::warn!("the body {} holds gives no topology ({e})", self.0.backend());
                    None
                }
            })
            .as_ref()
    }

    /// The body's topology in canonical order; none (counted) where its kernel gives none.
    #[must_use]
    pub fn topology(&self) -> BodyTopology<'_> {
        BodyTopology::Held(self.numbered().map_or_else(|| unanswered("Body::topology", &NO_TOPOLOGY), |(t, _)| t))
    }

    /// Edge `edge`'s curve (canonical index), as its kernel gives it; `None` past the edges or
    /// where its kernel gives none.
    #[must_use]
    pub fn edge_curve(&self, edge: usize) -> Option<EdgeCurve> {
        let id = self.numbered()?.1.edge_id(edge)?;
        match self.0.edge_curve(id)? {
            Ok(curve) => Some(EdgeCurve(curve)),
            Err(e) => {
                log::warn!("the body {} holds gives no curve for edge {edge} ({e})", self.0.backend());
                None
            }
        }
    }

    /// Vertex `vertex`'s point (canonical index), as its kernel gives it; `None` past the
    /// vertices or where its kernel gives none.
    #[must_use]
    pub fn vertex_point(&self, vertex: usize) -> Option<Vec3> {
        let id = self.numbered()?.1.vertex_id(vertex)?;
        self.0.vertex_point(id)?.ok().map(Vec3::from)
    }

    /// The body's record.
    ///
    /// # Errors
    /// Always, in the stub build: it numbers no body's record.
    pub fn try_record(&self) -> Result<&solidcraft_kernel_api::record::brep::Brep> {
        refused("the body's record")
    }

    /// The kernel's own body.
    #[must_use]
    pub fn held_body(&self) -> Option<&dyn HeldBody> {
        Some(&*self.0)
    }

    /// Its faces, as its kernel counts them.
    #[must_use]
    pub fn face_count(&self) -> usize {
        self.0.counts().map_or_else(|| unanswered("Body::face_count", 0), |(faces, _)| faces)
    }

    /// Its edges, as its kernel counts them.
    #[must_use]
    pub fn edge_count(&self) -> usize {
        self.0.counts().map_or_else(|| unanswered("Body::edge_count", 0), |(_, edges)| edges)
    }

    /// Whether it is a mesh body: a body another kernel holds is that kernel's B-rep, never one.
    #[must_use]
    pub fn is_mesh(&self) -> bool {
        false
    }

    /// Whether it is a sheet (open surfaces) rather than a solid, as its kernel says.
    #[must_use]
    pub fn is_surface(&self) -> bool {
        self.0.is_sheet().unwrap_or_else(|| unanswered("Body::is_surface", false))
    }

    /// Characteristic size for tolerances: the diagonal of its kernel's box, or 1 where the
    /// kernel gives none (the adapter's own fallback).
    #[must_use]
    pub fn size(&self) -> f64 {
        let d =
            self.0.bounds().map_or(0.0, |[lo, hi]| ((hi[0] - lo[0]).det_powi(2) + (hi[1] - lo[1]).det_powi(2) + (hi[2] - lo[2]).det_powi(2)).sqrt());
        if d.is_finite() && d > 0.0 { d } else { 1.0 }
    }

    /// The exact box of the body's faces, edges and vertices, as its kernel measures it.
    ///
    /// # Errors
    /// A kernel that gives no box: the stub measures no record.
    pub fn exact_bounds(&self) -> Result<cad_geom::Aabb3> {
        match self.0.bounds() {
            Some([lo, hi]) => Ok(cad_geom::Aabb3 { min: Vec3::from(lo), max: Vec3::from(hi) }),
            None => refused("the exact box of the body"),
        }
    }

    /// Where `p` lies against the body, as its kernel classifies it.
    ///
    /// # Errors
    /// A point that is not finite; the kernel's failure; a kernel that does not classify points.
    pub fn classify_point(&self, p: Vec3) -> Result<PointClass> {
        if !(p.x.is_finite() && p.y.is_finite() && p.z.is_finite()) {
            return Err(KernelError::Invalid("the point to classify is not finite".into()));
        }
        match self.0.classify([p.x, p.y, p.z]) {
            Some(Ok(ClassifiedPoint::Inside)) => Ok(PointClass::Inside),
            Some(Ok(ClassifiedPoint::Outside)) => Ok(PointClass::Outside),
            Some(Ok(ClassifiedPoint::On { .. })) => Ok(PointClass::OnBoundary),
            Some(Err(e)) => Err(e.into()),
            None => refused("classify point"),
        }
    }

    /// Its pieces.
    ///
    /// # Errors
    /// Always, in the stub build.
    pub fn lumps(&self) -> Result<Vec<Body>> {
        refused("lumps")
    }

    /// The edges round faces `faces`.
    ///
    /// # Errors
    /// Always, in the stub build.
    pub fn rim_edges(&self, _faces: &[usize]) -> Result<Vec<usize>> {
        refused("rim edges")
    }

    /// The faces the ray from `origin` along `direction` meets, nearest first.
    ///
    /// # Errors
    /// Always, in the stub build, which numbers no faces.
    pub fn face_hits_by_ray(&self, _origin: [f64; 3], _direction: [f64; 3]) -> Result<Vec<FaceHit>> {
        refused("faces along a ray")
    }

    /// Face `face_index`'s outward normal at `point`.
    ///
    /// # Errors
    /// Always, in the stub build.
    pub fn face_normal_at(&self, _face_index: usize, _point: Vec3) -> Result<Option<Vec3>> {
        refused("face normal")
    }

    /// The angles face `face_index`'s normals make with `direction`.
    ///
    /// # Errors
    /// Always, in the stub build.
    pub fn face_normal_angle_interval(&self, _face_index: usize, _direction: Vec3) -> Result<Option<[f64; 2]>> {
        refused("face normal angles")
    }

    /// Flat face `face`'s outward unit normal.
    ///
    /// # Errors
    /// Always, in the stub build.
    pub fn face_plane_normal(&self, _face: usize) -> Result<Option<UnitNormal>> {
        refused("flat face normal")
    }

    /// The points of faces `faces` and edges `edges` nearest `p`.
    ///
    /// # Errors
    /// Always, in the stub build.
    pub fn closest_to_point(&self, _faces: &[usize], _edges: &[usize], _p: [f64; 3]) -> Result<Option<MembersClosest>> {
        refused("closest to a point")
    }

    /// The points of faces `faces` and edges `edges` nearest edge `edge` of `other`.
    ///
    /// # Errors
    /// Always, in the stub build.
    pub fn closest_to_edge_of(&self, _faces: &[usize], _edges: &[usize], _other: &Body, _edge: usize) -> Result<Option<MembersClosest>> {
        refused("closest to an edge")
    }

    /// Whether the stub answers exact queries of the body: never, it holds no exact form (its
    /// kernel answers through the probe interface it gives, or not at all).
    #[must_use]
    pub fn takes_exact_queries(&self) -> bool {
        false
    }

    /// Which sides of the plane through `p` with normal `normal` enter the body's material.
    ///
    /// # Errors
    /// Always, in the stub build.
    pub fn material_sides_at(&self, _p: Vec3, _normal: Vec3) -> Result<MaterialSides> {
        refused("material sides")
    }

    /// The plane flat face `index` lies on: none, since the stub numbers no faces.
    #[must_use]
    pub fn planar_face(&self, _index: usize) -> Option<Plane> {
        None
    }

    /// The point of face `face_index` within `tolerance` of `point`.
    ///
    /// # Errors
    /// Always, in the stub build.
    pub fn point_lies_on_face(&self, _face_index: usize, _point: Vec3, _tolerance: f64) -> Result<Option<Vec3>> {
        refused("point on face")
    }

    /// How square face `face_index` stands to `direction` through `origin`.
    ///
    /// # Errors
    /// Always, in the stub build.
    pub fn face_square_level(&self, _face_index: usize, _direction: Vec3, _origin: Vec3) -> Result<Option<SquareFaceLevel>> {
        refused("square face level")
    }
}

/// `a` combined with `b` by `op`.
///
/// # Errors
/// Always, in the stub build.
pub fn boolean(_a: &Body, _b: &Body, _op: BoolOp) -> Result<Option<Body>> {
    refused("boolean")
}

/// The union of `bodies`.
///
/// # Errors
/// Always, in the stub build.
pub fn union_all(_bodies: &[&Body]) -> Result<Body> {
    refused("union")
}

/// The box with corners `a` and `b`.
///
/// # Errors
/// Always, in the stub build.
pub fn box_solid(_a: Vec3, _b: Vec3) -> Result<Body> {
    refused("box")
}

/// A cylinder.
///
/// # Errors
/// Always, in the stub build.
pub fn cylinder(_base: Vec3, _axis: Vec3, _radius: f64, _height: f64) -> Result<Body> {
    refused("cylinder")
}

/// `body` moved by the affine map `m`.
///
/// # Errors
/// Always, in the stub build.
pub fn transform_matrix(_body: &Body, _m: [[f64; 4]; 4]) -> Result<Body> {
    refused("transform")
}

/// Faces `faces` of `body` offset by `distance`.
///
/// # Errors
/// Always, in the stub build.
pub fn offset_surface(_body: &Body, _faces: &[usize], _distance: f64, _tolerance: f64) -> Result<Body> {
    refused("offset")
}

/// The sheet `body` thickened.
///
/// # Errors
/// Always, in the stub build.
pub fn thicken(_body: &Body, _thickness: f64, _symmetric: bool) -> Result<Body> {
    refused("thicken")
}

/// `body` split by face `face` of `sheet` where it cuts.
///
/// # Errors
/// Always, in the stub build.
pub fn split_body_by_sheet_where_it_cuts(_body: &Body, _sheet: &Body, _face: usize) -> Result<Option<Vec<Body>>> {
    refused("split")
}

/// The point of `b`'s members `to` closest to `p`.
///
/// # Errors
/// Always, in the stub build.
pub fn point_closest(_p: Vec3, _b: &Body, _to: Members) -> Result<Option<BodyDistance>> {
    refused("closest point")
}

/// The points of `body`'s members `to` and of the segment closest to each other.
///
/// # Errors
/// Always, in the stub build.
pub fn segment_closest(_start: Vec3, _end: Vec3, _body: &Body, _to: Members) -> Result<Option<BodyDistance>> {
    refused("closest point")
}

/// The regions where `plane` cuts `body`.
///
/// # Errors
/// Always, in the stub build.
pub fn plane_section_regions(_body: &Body, _plane: &Plane, _tolerance: f64) -> Result<Vec<Region2>> {
    refused("plane section")
}

/// Planar regions `a` combined with `b` by `op`.
///
/// # Errors
/// Always, in the stub build.
pub fn planar_regions_boolean(_a: &[Region2], _b: &[Region2], _op: BoolOp, _tolerance: f64) -> Result<Vec<Region2>> {
    refused("planar region boolean")
}

/// Planar `regions` of `plane` extruded from `start` to `end` along its normal.
///
/// # Errors
/// Always, in the stub build.
pub fn extrude_planar_regions(_plane: &Plane, _regions: &[Region2], _start: f64, _end: f64) -> Result<Body> {
    refused("planar material extrusion")
}

/// How far `region` reaches from `from` along `along`: none in the stub build.
#[must_use]
pub fn region_reach_lower(_region: &Region2, _from: Vec2, _along: PlaneDirection) -> Option<f64> {
    None
}

/// The label of face `face` of `b`: counted, since the stub reads no face's surface.
#[must_use]
pub fn face_label(_b: &Body, _face: usize) -> FaceLabel {
    unanswered("face_label", FaceLabel::Other)
}

/// The surface of face `face` (in the record's canonical face order), if it is one of the
/// analytic kinds, as the kernel that holds the body gives it; `None` past the faces, or where
/// its kernel gives no topology to number the faces by or no surface.
#[must_use]
pub fn face_surface(b: &Body, face: usize) -> Option<FaceSurface> {
    let id = b.numbered()?.1.face_id(face)?;
    match b.0.face_surface(id)? {
        Ok(s) => FaceSurface::from_held(s),
        Err(e) => {
            log::warn!("the body {} holds gives no surface for face {face} ({e})", b.0.backend());
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use solidcraft_kernel_api::{BackendError, BackendId, Exported};

    /// A body another kernel holds that gives its counts, box and kind and classifies points.
    #[derive(Debug)]
    struct Held;

    impl HeldBody for Held {
        fn backend(&self) -> BackendId {
            BackendId("test")
        }
        fn export(&self) -> std::result::Result<Exported, BackendError> {
            Err(BackendError::Unsupported("export".into()))
        }
        fn as_any(&self) -> &dyn std::any::Any {
            self
        }
        fn bounds(&self) -> Option<[[f64; 3]; 2]> {
            Some([[0.0; 3], [3.0, 4.0, 0.0]])
        }
        fn counts(&self) -> Option<(usize, usize)> {
            Some((6, 12))
        }
        fn is_sheet(&self) -> Option<bool> {
            Some(false)
        }
        fn classify(&self, point: [f64; 3]) -> Option<std::result::Result<ClassifiedPoint, BackendError>> {
            Some(Ok(if point[0] < 1.0 { ClassifiedPoint::Inside } else { ClassifiedPoint::Outside }))
        }
    }

    /// A held body answers what its kernel gives; every operation on its geometry is refused in
    /// the stub's words.
    #[test]
    fn a_held_body_answers_through_its_kernel_and_the_rest_refuses() {
        let body = Body::held(std::sync::Arc::new(Held));
        assert_eq!((body.face_count(), body.edge_count(), body.is_surface(), body.is_mesh()), (6, 12, false, false));
        assert_eq!(body.size(), 5.0);
        assert_eq!(body.classify_point(Vec3::new(0.5, 0.0, 0.0)), Ok(PointClass::Inside));
        assert_eq!(body.classify_point(Vec3::new(2.0, 0.0, 0.0)), Ok(PointClass::Outside));
        assert!(matches!(body.classify_point(Vec3::new(f64::NAN, 0.0, 0.0)), Err(KernelError::Invalid(_))));
        let words = |r: Result<Body>| r.map(|_| ()).unwrap_err().to_string();
        assert_eq!(words(union_all(&[&body])), "the operation failed: union: this build has no geometry kernel");
        assert_eq!(
            words(box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(1.0, 1.0, 1.0))),
            "the operation failed: box: this build has no geometry kernel"
        );
        assert!(boolean(&body, &body, BoolOp::Union).is_err());
        assert_eq!(body.vertex_point(0), None);
    }
}
