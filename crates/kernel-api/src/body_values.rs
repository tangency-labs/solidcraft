//! The plain answers of a body's queries, which name no kernel: the closest points between two
//! bodies ([`BodyDistance`]) and the faces or edges a measurement is on ([`Members`]), where a
//! point lies against a body ([`PointClass`]), and a face's surface by its kernel's own label
//! ([`FaceLabel`]), and the sides of a plane through a point that enter its material
//! ([`MaterialSides`]), and a face or edge as the application sees it ([`FaceInfo`], [`EdgeInfo`]).
//! Moved unchanged from solidcore's adapter, which re-exports them, so a build
//! with no kernel names them too.

use cad_values::Vec3;
use serde::Serialize;

/// The minimum distance between two bodies and the points where it is reached.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BodyDistance {
    pub distance: f64,
    /// On the first body.
    pub from: Vec3,
    /// On the second body.
    pub to: Vec3,
    /// Measured on the exact faces and edges (false: on the meshes, for a mesh body or where the
    /// exact geometry gave no answer).
    pub exact: bool,
}

/// Faces or edges of a body, by their index in the body's face or edge order: what one item of a
/// measurement is on the body's exact B-rep (the kernel's `edges_closest`, `point_closest`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Members<'a> {
    Faces(&'a [usize]),
    Edges(&'a [usize]),
}

/// Where a point lies against a body (a body's `classify_point`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PointClass {
    /// In the body's material.
    Inside,
    /// Outside the material, or in a cavity.
    Outside,
    /// Within the body's tolerance of a face, an edge or a vertex.
    OnBoundary,
}

/// What kind of surface a face is held as, by its kernel's own label (the kernel's `face_label`):
/// a face labelled a plane, a B-spline or NURBS surface, or anything else. Unlike the kernel's
/// `face_surface_kind` no surface is recognised in another (a flat spline is a spline).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FaceLabel {
    /// A plane whose outward side the kernel reads.
    Plane,
    /// A B-spline or NURBS surface.
    Spline,
    /// Any other surface, a face of a mesh body, or an index past the body's faces.
    Other,
}

/// Which sides of the plane through a point with a given normal immediately enter a body's
/// material (a body's `material_sides_at`): `negative` for `-normal`, `positive` for `+normal`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MaterialSides {
    /// Material lies immediately on the `-normal` side.
    pub negative: bool,
    /// Material lies immediately on the `+normal` side.
    pub positive: bool,
}

/// A B-rep edge as seen by the rest of the application.
#[derive(Clone, Debug, Serialize)]
pub struct EdgeInfo {
    pub index: usize,
    /// Polyline approximation.
    pub points: Vec<Vec3>,
    /// Point halfway along the polyline (used to re-find the edge).
    pub mid: Vec3,
    pub length: f64,
}

/// A B-rep face.
#[derive(Clone, Debug, Serialize)]
pub struct FaceInfo {
    pub index: usize,
    pub area: f64,
    pub centroid: Vec3,
    /// Unit normal if the face is planar.
    pub plane_normal: Option<Vec3>,
}
