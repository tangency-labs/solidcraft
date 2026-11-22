//! Points and picks ([`Points`]): distances, displacements and the centroid of points, a point's
//! nearest place on a polyline, whether a stored pick still lies on its face or edge, and where a
//! tool's flat faces sit back to back on a target. The values are plain numbers and the record's
//! bodies, so the application holds no kernel type.

use solidcore_record::brep::Brep;

use crate::Backend;

/// A distance between two points, with the proved bound on its rounding.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Distance {
    /// The distance.
    pub value: f64,
    /// The proved bound on its rounding.
    pub bound: f64,
}

/// A planar point set's centroid and mean distance from it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PointSetSummary {
    /// The arithmetic mean of the points.
    pub centroid: [f64; 2],
    /// The arithmetic mean of each point's distance from `centroid`.
    pub mean_distance: f64,
}

/// A point query the kernel refuses, in its words: a coordinate not finite, an empty set, a
/// distance that overflows, a record it cannot read.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct PointsRefused(pub String);

/// A unit normal with its proved bound: the exact unit normal is within `bound` of `value`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct UnitNormal {
    /// The unit normal.
    pub value: [f64; 3],
    /// The proved bound on its distance from the exact one.
    pub bound: f64,
}

/// The face a point classification reads the normal of, when one is picked.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PointNormalFace {
    /// A record face index.
    Index(usize),
    /// A point on the face; the first containing face in record order is chosen.
    Point([f64; 3]),
}

/// A point's material class and, on the boundary, its face (by record index) and normal.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ClassifiedPoint {
    /// Inside a material region.
    Inside,
    /// Outside material, including holes and cavities.
    Outside,
    /// On a trimmed face within the body's modelling tolerance.
    On {
        /// Face index in the record's order.
        face: usize,
        /// Unit normal facing out of material.
        normal: UnitNormal,
    },
}

/// What the centres of round items lie on, seen along their shared axis.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpacingPattern {
    /// One straight line: a row.
    Line,
    /// One circle and not one line: a bolt circle.
    Circle,
    /// Neither.
    None,
}

/// The circle a bolt circle's centres lie on.
#[derive(Clone, Debug, PartialEq)]
pub struct PitchCircle {
    /// The pitch-circle diameter.
    pub diameter: f64,
    /// Its centre, in the plane of the first item's centre.
    pub centre: [f64; 3],
    /// The angle at the centre between neighbours, in degrees, one for each gap.
    pub angles_deg: Vec<f64>,
    /// Where the gaps are even: the angle between neighbouring items, in degrees.
    pub angle_pitch_deg: Option<f64>,
}

/// The spacing of round items that share one axis direction ([`Points::hole_spacing`]).
#[derive(Clone, Debug, PartialEq)]
pub struct HoleSpacing {
    /// What the centres lie on.
    pub pattern: SpacingPattern,
    /// The items' indices in order along the row or round the circle; the given order where
    /// they lie on neither.
    pub order: Vec<usize>,
    /// The centre-to-centre distance of each neighbouring pair in `order`. A circle has one
    /// more, from the last item back to the first.
    pub gaps: Vec<f64>,
    /// The two centres each gap lies between, in the plane of the first item's centre.
    pub gap_points: Vec<[[f64; 3]; 2]>,
    /// The distance from the first centre in `order` to the last.
    pub span: f64,
    /// Whether every gap is the same.
    pub even: bool,
    /// The gaps' mean where they are even; otherwise the gap most of the others equal, and
    /// none where no two gaps are the same.
    pub pitch: Option<f64>,
    /// The gaps (indices into `gaps`) that differ from `pitch`.
    pub odd_gaps: Vec<usize>,
    /// The circle of a bolt circle.
    pub circle: Option<PitchCircle>,
}

/// The points and picks of one kernel ([`crate::OpKind::Points`]).
pub trait Points: Backend {
    /// The spacing of round items, each its centre and its axis direction: holes along a row or
    /// round a bolt circle, measured centre to centre in the plane square to the axis. Refused
    /// for fewer than two items, axes that are not parallel and two items on one centre.
    fn hole_spacing(&self, items: &[([f64; 3], [f64; 3])]) -> Result<HoleSpacing, PointsRefused>;
    /// The distance from `a` to `b`, with its proved rounding bound.
    fn point_distance(&self, a: [f64; 3], b: [f64; 3]) -> Result<Distance, PointsRefused>;
    /// The centre of the tight 3D box around the finite input points.
    fn point_bounds_center(&self, points: impl IntoIterator<Item = [f64; 3]>) -> Option<[f64; 3]>;
    /// The finite point where the line meets a plane.
    fn line_plane_point(
        &self,
        plane: &solidcore_record::Plane,
        origin: solidcore_record::Vec3,
        direction: solidcore_record::Vec3,
    ) -> Option<solidcore_record::Vec3>;
    /// Approximate a polyline within the given tolerance and merge points closer than `min_step`.
    fn simplify_polyline(&self, points: &[solidcore_record::Vec3], tolerance: f64, min_step: f64) -> Vec<solidcore_record::Vec3>;
    /// Whether `a` and `b` meet: their rounded distance is not more than `tol`.
    fn points_meet(&self, a: [f64; 3], b: [f64; 3], tol: f64) -> Result<bool, PointsRefused>;
    /// The vector from `from` to `to`.
    fn point_displacement(&self, from: [f64; 2], to: [f64; 2]) -> Result<[f64; 2], PointsRefused>;
    /// The centroid and mean radial distance of a non-empty planar point set.
    fn centroid_and_mean_radius(&self, points: &[[f64; 2]]) -> Result<PointSetSummary, PointsRefused>;
    /// The distance from `point` to the polyline through `points`, and its closest point; `None`
    /// for a polyline of no points.
    fn polyline_2d_closest_point(&self, point: [f64; 2], points: &[[f64; 2]]) -> Result<Option<(f64, [f64; 2])>, PointsRefused>;
    /// A point of the trace within the axis's linearly varying radius.
    fn segment_band_contact(&self, trace: [[f64; 2]; 2], axis: [[f64; 2]; 2], radii: [f64; 2]) -> Option<[f64; 2]>;
    /// Axis-aligned `(min, max)` bounds of a 2D polyline; `None` for an empty slice.
    fn polyline_2d_bounds(&self, points: &[[f64; 2]]) -> Result<Option<([f64; 2], [f64; 2])>, PointsRefused>;
    /// Intersection point of two 2D segments within `tol`, if they meet.
    fn segment_2d_intersection(&self, a1: [f64; 2], a2: [f64; 2], b1: [f64; 2], b2: [f64; 2], tol: f64) -> Result<Option<[f64; 2]>, PointsRefused>;
    /// Crossing points between two 2D polylines within `tol`.
    fn polyline_2d_crossings(&self, a: &[[f64; 2]], b: &[[f64; 2]], tol: f64) -> Result<Vec<[f64; 2]>, PointsRefused>;
    /// Tangent contact point between a 2D line `(a, b)` and circle `(center, radius)` within `tol`.
    fn tangent_contact_line_circle_2d(
        &self,
        a: [f64; 2],
        b: [f64; 2],
        center: [f64; 2],
        radius: f64,
        tol: f64,
    ) -> Result<Option<[f64; 2]>, PointsRefused>;
    /// Tangent contact point between two 2D circles `(c1, r1)` and `(c2, r2)` within `tol`.
    fn tangent_contact_circle_circle_2d(&self, c1: [f64; 2], r1: f64, c2: [f64; 2], r2: f64, tol: f64) -> Result<Option<[f64; 2]>, PointsRefused>;
    /// Whether `point` still lies on face `face` of `record`, on its surface and within its trims,
    /// to a thousandth of the body's box diagonal.
    fn stored_face(&self, record: &Brep, face: usize, point: [f64; 3]) -> Result<bool, PointsRefused>;
    /// Whether `point` still lies on edge `edge` of `record`, its closest-point distance within a
    /// thousandth of the body's box diagonal.
    fn stored_edge(&self, record: &Brep, edge: usize, point: [f64; 3]) -> Result<bool, PointsRefused>;
    /// Centroids of `tool`'s planar faces that lie back to back on a planar face of `target`; `None`
    /// where either record doesn't convert or the kernel fails.
    fn flush_contact_points(&self, target: &Brep, tool: &Brep) -> Option<Vec<[f64; 3]>>;
    /// `direction` made unit, however short it is: only a direction that is exactly zero or not
    /// finite has none.
    fn unit_direction(&self, direction: [f64; 3]) -> Option<[f64; 3]>;
}
