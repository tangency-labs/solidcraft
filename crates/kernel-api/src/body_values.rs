//! The plain answers of a body's queries, which name no kernel: the closest points between two
//! bodies ([`BodyDistance`]) and the faces or edges a measurement is on ([`Members`]), where a
//! point lies against a body ([`PointClass`]), and a face's surface by its kernel's own label
//! ([`FaceLabel`]), and the sides of a plane through a point that enter its material
//! ([`MaterialSides`]), where a ray first meets it ([`RayPick`]), and a face or edge as the
//! application sees it ([`FaceInfo`], [`EdgeInfo`]), and what kind of curve an edge runs on
//! ([`EdgeCurveKind`]), an edge that runs along one straight line ([`EdgeLine`]), and an edge of
//! a face's boundary with the face across it ([`BoundaryEdge`]).
//! Moved unchanged from solidcore's adapter, which re-exports them, so a build
//! with no kernel names them too.

use cad_values::Vec3;
use serde::Serialize;

/// The nearest points of two meshes, and the triangles they lie on: what a distance shape's mesh
/// query answers before any exact one.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MeshClosest {
    /// How far apart the two points are (mm).
    pub distance: f64,
    /// The nearest point on the first mesh.
    pub a: Vec3,
    /// The nearest point on the second mesh.
    pub b: Vec3,
    /// The first mesh's triangle `a` lies on.
    pub tri_a: u32,
    /// The second mesh's triangle `b` lies on.
    pub tri_b: u32,
}

/// The minimum distance between two bodies and the points where it is reached.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BodyDistance {
    pub distance: f64,
    /// On the first body.
    pub from: Vec3,
    /// On the second body.
    pub to: Vec3,
    /// Measured on the exact faces and edges (false: on the meshes, for a mesh body or where the
    /// exact geometry gave no answer; or on the faces, by a search that ended while the gap was
    /// still closing).
    pub exact: bool,
    /// How much less the distance between two edges could still be, where the kernel's search
    /// stopped before it proved it the least one (#42337): infinite where nothing is known. 0 where
    /// it is proved, and for everything but two edges, where no search says so.
    pub unproved: f64,
}

/// A bounded minimum distance between two solid bodies in their placements.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub enum BodyGap {
    /// The gap is beyond the requested cutoff.
    Apart,
    /// Distance, its absolute error bound, and witness points on or in the two solids.
    Within { distance: f64, error: f64, at: [Vec3; 2] },
    /// The search did not decide the gap within its work allowance.
    WorkLimit,
}

/// What a search for the deepest penetration of two bodies found.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub enum Penetration {
    /// The witnessed lower bound and the certified upper bound, in millimetres.
    Bracket([f64; 2]),
    /// An exact surface definition has no depth enclosure.
    Undecided,
    /// The search spent its work allowance before it reached an answer.
    WorkLimit,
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

/// Where a ray first meets a body (a body's `fire_ray`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RayPick {
    /// The face it meets, by its index in the record (0 for a mesh body).
    pub face: usize,
    /// The edge it meets, when it passes through one.
    pub edge: Option<usize>,
    /// The vertex it meets, when it passes through one.
    pub vertex: Option<usize>,
    /// The point on the ray.
    pub point: Vec3,
    /// The face's outward unit normal there.
    pub normal: Vec3,
    /// The distance from the ray's origin to the point.
    pub depth: f64,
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

/// An edge of a face's boundary loop (the kernel's `face_boundaries`): its index in the body's edge
/// order and the one other face it bounds, if exactly one.
#[derive(Clone, Debug)]
pub struct BoundaryEdge {
    pub edge: usize,
    pub neighbor: Option<usize>,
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

/// What kind of curve an edge runs on (the router's `EdgeCurve::kind` and `Body::edge_curve_kind`): the kind its kernel holds it as,
/// not its shape (a straight B-spline is a spline), with the defining numbers of a circle.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum EdgeCurveKind {
    /// A straight line.
    Line,
    /// Straight pieces end to end.
    Polyline,
    /// A circle, or an arc of one: its centre, the axis the edge turns counter-clockwise about
    /// from its start to its end, its radius, and the angle the edge spans (radians, a full turn
    /// for a closed edge).
    Circle { center: Vec3, axis: cad_geom::UnitVec3, radius: f64, span: f64 },
    /// An ellipse, or an arc of one.
    Ellipse,
    /// A B-spline or NURBS curve.
    Spline,
    /// Any other curve (a traced intersection of two surfaces), a circle whose numbers do not
    /// read (an axis with no length, a radius not more than 0, a span not in (0, 2π]), or one
    /// whose kind is not given.
    Other,
}

impl EdgeCurveKind {
    /// The kind a held body's kernel gives.
    pub fn from_held(k: crate::HeldCurveKind) -> EdgeCurveKind {
        use crate::HeldCurveKind as H;
        match k {
            H::Line => EdgeCurveKind::Line,
            H::Polyline => EdgeCurveKind::Polyline,
            H::Circle { center, axis, radius, span } => match cad_geom::UnitVec3::from_unit(Vec3::from(axis)) {
                Some(axis) => EdgeCurveKind::Circle { center: Vec3::from(center), axis, radius, span }.checked(),
                None => EdgeCurveKind::Other,
            },
            H::Ellipse => EdgeCurveKind::Ellipse,
            H::Spline => EdgeCurveKind::Spline,
            H::Other => EdgeCurveKind::Other,
        }
    }

    /// The kind as a held body's kernel gives it.
    pub fn to_held(self) -> crate::HeldCurveKind {
        use crate::HeldCurveKind as H;
        match self {
            EdgeCurveKind::Line => H::Line,
            EdgeCurveKind::Polyline => H::Polyline,
            EdgeCurveKind::Circle { center, axis, radius, span } => {
                let axis = axis.vec();
                H::Circle { center: [center.x, center.y, center.z], axis: [axis.x, axis.y, axis.z], radius, span }
            }
            EdgeCurveKind::Ellipse => H::Ellipse,
            EdgeCurveKind::Spline => H::Spline,
            EdgeCurveKind::Other => H::Other,
        }
    }

    /// A circle whose numbers read (every one finite, a radius more than 0, a span in (0, 2π]);
    /// [`EdgeCurveKind::Other`] for one that does not.
    #[must_use]
    pub fn checked(self) -> EdgeCurveKind {
        match self {
            EdgeCurveKind::Circle { center, radius, span, .. }
                if !(center.is_finite() && radius.is_finite() && radius > 0.0 && span > 0.0 && span <= std::f64::consts::TAU) =>
            {
                EdgeCurveKind::Other
            }
            k => k,
        }
    }
}

/// An edge that runs along one straight line: its ends from its start vertex to its end, and the
/// line's unit direction in the edge's way from its start to its end.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EdgeLine {
    /// The edge's start.
    pub start: Vec3,
    /// The edge's end.
    pub end: Vec3,
    /// The unit direction of the line it runs along.
    pub direction: Vec3,
}

/// How the kernel stores one edge use's UV curve. A straight spline is still a spline.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UseCurveKind {
    Line,
    /// Counts include repeated knots and all control points.
    Spline {
        knots: usize,
        controls: usize,
        rational: bool,
    },
    /// A known curve of another kind. A missing curve gives no answer.
    Other,
}

/// One edge use's UV curve, described without fetching its coefficients.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct UseCurveInfo {
    pub kind: UseCurveKind,
    /// Start and end parameters of the edge, independent of the direction of this use. The
    /// `parameter` of [`HeldBody::use_curve_uv`](crate::HeldBody::use_curve_uv) always lies in it.
    pub edge_interval: [f64; 2],
    /// The curve's own active interval, when available. It is in the same parameter as the edge's
    /// but can differ from it by rounding, and the curve may give no point outside its own. So
    /// clamp an edge parameter to this interval before evaluating; never rescale it.
    pub interval: Option<[f64; 2]>,
}

/// One use of an edge round a face's loop with its pcurve (a body's `face_pcurves`): the edge
/// (canonical index), whether the loop runs along it, and the edge in the face's (u, v), on the
/// edge's own interval and running from its start to its end whatever `forward` says.
#[derive(Clone, Debug, PartialEq)]
pub struct UsePcurve {
    pub edge: u32,
    pub forward: bool,
    pub pcurve: crate::record::brep::Curve2,
}

/// The largest normal angle and curvature jump along one seam (a body's `seam_extremes`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SeamExtreme {
    /// The edge, by its index in the record.
    pub edge: usize,
    /// G1: the largest angle between the two faces' outward normals, degrees.
    pub normal_angle_deg: f64,
    /// G2: the largest jump of the normal sections' curvature across the seam, 1/mm.
    pub curvature_jump_per_mm: f64,
    /// Whether every station is within the angle and curvature tolerances. The gap is not
    /// judged: a fit sewn within its own tolerance may leave one past Inspect Continuity's.
    pub smooth_at_stations: bool,
    /// Whether the kernel proves the normals part by more than the angle tolerance somewhere.
    pub kink_proved: bool,
}

/// Every seam between two faces of a body, each with its extremes (a body's `seam_extremes`).
#[derive(Clone, Debug, PartialEq)]
pub struct SeamExtremes {
    /// The seams measured, in record order.
    pub seams: Vec<SeamExtreme>,
    /// Seams between two faces of which no station measured, in record indices.
    pub unmeasured: Vec<usize>,
}

/// A body's edges as polylines (a body's `edge_lines`), by record edge index.
#[derive(Clone, Debug, Default)]
pub struct EdgeLines(Vec<(usize, Vec<Vec3>)>);

impl EdgeLines {
    /// The polylines, each with its record edge index.
    #[must_use]
    pub fn new(lines: Vec<(usize, Vec<Vec3>)>) -> EdgeLines {
        EdgeLines(lines)
    }

    /// The bytes these polylines hold on the heap, by capacity: for a cache with a byte budget,
    /// as a mesh's `heap_bytes` is.
    #[must_use]
    pub fn heap_bytes(&self) -> usize {
        let list = |bytes: usize, item: usize| bytes.saturating_mul(item);
        self.0.iter().fold(list(self.0.capacity(), std::mem::size_of::<(usize, Vec<Vec3>)>()), |n, (_, pts)| {
            n.saturating_add(list(pts.capacity(), std::mem::size_of::<Vec3>()))
        })
    }

    /// The edge nearest `p` (the first of equally near ones), or `None` when there is none or
    /// `p` is not a finite point.
    #[must_use]
    pub fn nearest(&self, p: Vec3) -> Option<usize> {
        use cad_geom::vec_geom::Vec3Geom as _;
        if !p.is_finite() {
            return None;
        }
        self.0
            .iter()
            .map(|(i, pts)| (pts.windows(2).map(|w| p.dist_to_segment(w[0], w[1])).fold(f64::MAX, f64::min), *i))
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(_, i)| i)
    }
}

/// A physical material as a STEP file states it (the CAx-IF practice for material identification
/// and density): its name and its density in g/cm³.
#[derive(Clone, Debug, PartialEq)]
pub struct PhysicalMaterial {
    pub name: String,
    /// Density (g/cm³).
    pub density: f64,
}

/// Why the kernel refuses a body, and the face it refuses on its own when one does: the kernel's
/// import says only that it refuses the body, so each face is then sent on its own to find which.
#[derive(Clone, Debug, PartialEq)]
pub struct Refusal {
    /// The first face (in the body's face order) the kernel refuses on its own; `None` when it
    /// takes each face alone (the faces do not fit together) or the body has too many to try.
    pub face: Option<usize>,
    /// That face's surface.
    pub surface: Option<crate::op_values::SurfaceKind>,
    /// The kernel's reason for the whole body, as the log words it.
    pub why: String,
    /// The reason is a panic the wrapper caught, not a refusal.
    pub internal: bool,
}

/// Whether a face lies in a plane, for a sketch on it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SketchPlane {
    /// The face lies in this plane.
    Flat(cad_values::Plane),
    /// The face is not flat.
    NotFlat,
    /// The kernel was stopped or re-entered before it decided: not an answer to keep.
    Undecided,
}

/// One body's answer to one ray fired at several bodies.
#[derive(Clone, Debug, PartialEq)]
pub struct BodyRayHit {
    /// The body's index in the bodies given.
    pub body: usize,
    /// Where the ray first meets it, or the error firing at it failed with.
    pub hit: crate::error::Result<RayPick>,
}

/// Fewest teeth along one curve of a curvature comb.
pub const MIN_COMB_TEETH: usize = 2;
/// Most teeth along one curve of a curvature comb.
pub const MAX_COMB_TEETH: usize = 2000;

/// One tooth of a curvature comb.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CombTooth {
    /// Where the tooth stands, on the curve.
    pub at: Vec3,
    /// The curvature vector there, 1/mm: towards the centre of curvature, its length the
    /// curvature (a face's: the normal curvature along the iso line, along the surface normal).
    pub curvature: Vec3,
}

/// A circular edge with its axis out of the body.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RimCircle {
    /// The circle's centre.
    pub center: Vec3,
    /// The circle's axis, pointing out of the body the edge bounds.
    pub axis: cad_geom::UnitVec3,
    /// The circle's radius (mm).
    pub radius: f64,
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The heap edge polylines hold: the list of edges by its capacity, and each polyline's points.
    #[test]
    fn edge_lines_heap_bytes_counts_the_list_and_every_polyline() {
        let lines = EdgeLines::new(vec![(0, vec![Vec3::ZERO, Vec3::X]), (3, vec![Vec3::Y])]);
        assert_eq!(lines.heap_bytes(), 2 * size_of::<(usize, Vec<Vec3>)>() + 3 * size_of::<Vec3>());
        assert_eq!(EdgeLines::default().heap_bytes(), 0);
    }
}
