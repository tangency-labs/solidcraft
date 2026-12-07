//! The stub build's bodies (`docs/design/kernel-layer.md` §3, "The acceptance test";
//! §12 step 10c): [`Body`] is a body another kernel holds, the only kind a build with no
//! kernel of its own can have, and each operation that makes or reads a body's geometry refuses,
//! with the words "this build has no geometry kernel". The solidcore build re-exports the
//! adapter's `Body` and these operations instead, under the same names, so a caller compiles in
//! both builds.

use std::sync::Arc;

use solidcraft_kernel_api::points::{ClassifiedPoint, UnitNormal};
use solidcraft_kernel_api::record::{Plane, Region2, Vec2, Vec3};
use solidcraft_kernel_api::{FaceHit, HeldBody, MembersClosest, PlaneDirection, SquareFaceLevel};

pub use solidcraft_kernel_api::BoolOp;
pub use solidcraft_kernel_api::body_values::{BodyDistance, FaceLabel, MaterialSides, Members, PointClass};

use super::{NO_KERNEL, unanswered};
use crate::{KernelError, Result};

/// The stub's refusal of `what`: the operation's failure, in the stub's words.
fn refused<T>(what: &str) -> Result<T> {
    Err(KernelError::Failed(format!("{what}: {NO_KERNEL}")))
}

/// A body another kernel holds. The stub makes none itself.
#[derive(Clone, Debug)]
pub struct Body(Arc<dyn HeldBody>);

impl Body {
    /// The body `held`, which its own kernel holds.
    #[must_use]
    pub fn held(held: Arc<dyn HeldBody>) -> Body {
        Body(held)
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
        let d = self.0.bounds().map_or(0.0, |[lo, hi]| ((hi[0] - lo[0]).powi(2) + (hi[1] - lo[1]).powi(2) + (hi[2] - lo[2]).powi(2)).sqrt());
        if d.is_finite() && d > 0.0 { d } else { 1.0 }
    }

    /// The body's modelling tolerance, as its kernel gives it; counted, and NaN, where it gives
    /// none (the stub reads no record).
    #[must_use]
    pub fn tolerance(&self) -> f64 {
        self.0.tolerance().unwrap_or_else(|| unanswered("Body::tolerance", f64::NAN))
    }

    /// A body made from the record `record`.
    ///
    /// # Errors
    /// Always, in the stub build: it makes no body of its own.
    pub fn from_record(_record: solidcraft_kernel_api::record::brep::Brep) -> Result<Body> {
        refused("a body from its record")
    }

    /// The body's record.
    ///
    /// # Errors
    /// Always, in the stub build: it numbers no body's record.
    pub fn try_record(&self) -> Result<&solidcraft_kernel_api::record::brep::Brep> {
        refused("the body's record")
    }

    /// Whether solidcore's operation `what` can run on this body: never, in the stub build.
    ///
    /// # Errors
    /// Always, in the stub build, in `what`'s words.
    pub fn require_brep(&self, what: &str) -> Result<()> {
        refused(what)
    }

    /// What is wrong with the body as a solid: counted, and the stub's words, since the stub
    /// checks no body (never empty, so no caller takes the body for a sound one).
    #[must_use]
    pub fn validity(&self) -> Vec<String> {
        unanswered("Body::validity", vec![NO_KERNEL.to_owned()])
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

    /// The point of vertex `vertex`: none, since the stub numbers no vertices.
    #[must_use]
    pub fn vertex_point(&self, _vertex: usize) -> Option<Vec3> {
        None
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

/// `regions` on `plane` extruded from `start` to `end` along its normal.
///
/// # Errors
/// Always, in the stub build.
pub fn extrude(_plane: &Plane, _regions: &[Region2], _start: f64, _end: f64) -> Result<Vec<Body>> {
    refused("extrude")
}

/// `body` turned by `angle` about `axis` through `origin`, then moved by `translate`.
///
/// # Errors
/// Always, in the stub build.
pub fn transform(_body: &Body, _translate: Vec3, _origin: Vec3, _axis: Vec3, _angle: f64) -> Result<Body> {
    refused("transform")
}

/// `f` run with a panic in it caught, as the solidcore build guards a feature's kernel work: its
/// answer or refusal as it is, a panic as the internal error naming `what`.
///
/// # Errors
/// `f`'s, or [`KernelError::Internal`] when it panics.
pub fn guard<T>(what: &str, f: impl FnOnce() -> Result<T>) -> Result<T> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)).unwrap_or_else(|p| {
        let words = p.downcast_ref::<&str>().map(|s| (*s).to_owned()).or_else(|| p.downcast_ref::<String>().cloned()).unwrap_or_default();
        Err(KernelError::Internal(format!("{what}: {words}")))
    })
}

/// The stub build's face offsets, as `solidcraft_kernel::surfaces` in the solidcore build.
pub mod surfaces {
    use super::{Body, Result, refused};

    /// Faces `picked` of `body` offset by `distance`, stitched within `tolerance`.
    ///
    /// # Errors
    /// Always, in the stub build.
    pub fn offset_faces(_body: &Body, _picked: &[usize], _distance: f64, _tolerance: f64) -> Result<Body> {
        refused("offset")
    }
}

/// The stub build's joining of pieces, as `solidcraft_kernel::ops` in the solidcore build.
pub mod ops {
    use super::{Body, Result, refused};

    /// Bodies apart from each other as one body of several pieces: none for no pieces, the one
    /// piece as it is, and otherwise refused, since joining needs a kernel.
    ///
    /// # Errors
    /// Two or more pieces, in the stub build.
    pub fn join_pieces(pieces: Vec<Body>) -> Result<Option<Body>> {
        match pieces.len() {
            0 => Ok(None),
            1 => Ok(pieces.into_iter().next()),
            _ => refused("join"),
        }
    }
}

/// The stub build's cap test, as `solidcraft_kernel::splitface` in the solidcore build.
pub mod splitface {
    use super::{Body, Plane, unanswered};

    /// Whether `body` has a planar face square to `plane`'s normal at `height`: counted, and
    /// false, since the stub reads no face's surface.
    #[must_use]
    pub fn has_cap_at(_body: &Body, _plane: &Plane, _height: f64, _span: f64) -> bool {
        unanswered("splitface::has_cap_at", false)
    }
}

/// The record of `body`.
///
/// # Errors
/// Always, in the stub build: it numbers no body's faces and edges.
pub fn brep_record(_body: &Body) -> Result<solidcraft_kernel_api::record::brep::Brep> {
    refused("the body's record")
}

/// The record of `body`, shared with it.
///
/// # Errors
/// As [`brep_record`].
pub fn shared_brep_record(_body: &Body) -> Result<Arc<solidcraft_kernel_api::record::brep::Brep>> {
    refused("the body's record")
}

/// The label of face `face` of `b`: counted, since the stub reads no face's surface.
#[must_use]
pub fn face_label(_b: &Body, _face: usize) -> FaceLabel {
    unanswered("face_label", FaceLabel::Other)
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

    /// The plastic features' calls: refused in the stub's words, a lone piece passed through, and
    /// a feature's panic caught as the internal error.
    #[test]
    fn plastic_calls_refuse_or_pass_through() {
        let body = Body::held(std::sync::Arc::new(Held));
        let words = |r: Result<Body>| r.map(|_| ()).unwrap_err().to_string();
        let (o, z) = (Vec3::new(0.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 1.0));
        assert_eq!(words(transform(&body, o, o, z, 1.0)), "the operation failed: transform: this build has no geometry kernel");
        assert_eq!(words(surfaces::offset_faces(&body, &[0], 1.0, 1e-6)), "the operation failed: offset: this build has no geometry kernel");
        assert!(extrude(&Plane::XY, &[], 0.0, 1.0).is_err());
        assert!(matches!(ops::join_pieces(Vec::new()), Ok(None)));
        assert_eq!(ops::join_pieces(vec![body.clone()]).ok().flatten().map(|b| b.face_count()), Some(6));
        assert!(ops::join_pieces(vec![body.clone(), body.clone()]).is_err());
        assert!(!splitface::has_cap_at(&body, &Plane::XY, 0.0, 1.0));
        assert!(body.tolerance().is_nan());
        assert_eq!(body.validity(), vec![NO_KERNEL.to_owned()]);
        assert!(body.try_record().is_err());
        assert_eq!(body.require_brep("a lip"), Err(KernelError::Failed(format!("a lip: {NO_KERNEL}"))));
        assert!(brep_record(&body).is_err() && shared_brep_record(&body).is_err());
        assert_eq!(guard("lip", || Ok(3)), Ok(3));
        #[allow(clippy::panic)]
        let caught = guard::<()>("lip", || panic!("boom"));
        assert_eq!(caught, Err(KernelError::Internal("lip: boom".into())));
    }
}
