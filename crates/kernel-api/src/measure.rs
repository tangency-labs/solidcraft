//! Measuring bodies ([`Measures`]): volume, area, centre and box ([`MassMeasure`]), the same with
//! the topology counts ([`BodyMeasure`]), the inertia about the centre, and how far a body reaches
//! along a plane's normal or past a point.

use cad_geom::Aabb3;
use cad_values::{Plane, Vec3};
use serde::Serialize;
use std::collections::BTreeMap;

use crate::Backend;

/// A body's faces, edges and vertices counted, and its faces by the kind of their surface.
#[derive(Clone, Debug, Default, Serialize, PartialEq)]
pub struct TopoCounts {
    pub faces: usize,
    pub edges: usize,
    pub vertices: usize,
    pub face_types: BTreeMap<String, usize>,
}

/// Measured properties of a body.
#[derive(Clone, Debug, Serialize)]
pub struct BodyMeasure {
    pub volume: f64,
    pub area: f64,
    pub centroid: Vec3,
    pub bbox: Aabb3,
    /// Raw kernel topology counts (closed curves and surfaces may be split in pieces).
    pub faces: usize,
    pub edges: usize,
    pub vertices: usize,
    pub shells: usize,
    /// Counts after merging split pieces of the same analytic surface/curve (comparable with
    /// systems that use periodic faces and edges).
    pub merged: TopoCounts,
    /// What volume, area and centre come from: `smlib` (exact, integrated on the surfaces),
    /// `mesh` (a mesh body's own triangles), or the name of the kernel holding the body.
    pub measured_by: &'static str,
    /// Anything the measurement says about itself.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<String>,
}

/// Volume, area, centre and box of a body, as [`Measures::measure`] works them out, without the
/// topology counts.
#[derive(Clone, Debug, Serialize)]
pub struct MassMeasure {
    pub volume: f64,
    pub area: f64,
    pub centroid: Vec3,
    pub bbox: Aabb3,
    /// As [`BodyMeasure::measured_by`].
    pub measured_by: &'static str,
    /// As [`BodyMeasure::notes`].
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<String>,
}

/// The measurements of one kernel's bodies ([`crate::OpKind::Measure`]).
pub trait Measures: Backend {
    /// `body`'s volume, area, centre, box and topology counts.
    fn measure(&self, body: &Self::Form) -> Result<BodyMeasure, Self::Error>;
    /// `body`'s volume, area, centre and box, without the topology counts.
    fn measure_mass(&self, body: &Self::Form) -> Result<MassMeasure, Self::Error>;
    /// The inertia tensor of `body` about its centre at unit density (mm⁵, world axes, row by
    /// row), or `None` where the kernel integrates no exact inertia for that kind of body.
    fn measure_inertia(&self, body: &Self::Form) -> Result<Option<[[f64; 3]; 3]>, Self::Error>;
    /// The least and greatest level of `body`'s points along `plane`'s normal, from the plane.
    fn levels_along(&self, body: &Self::Form, plane: &Plane) -> Result<[f64; 2], Self::Error>;
    /// [`Measures::levels_along`] the plane through `at` square to `dir`: how far `body` reaches
    /// along `dir`, measured from `at`. Refused when `dir` is not a direction.
    fn levels_along_direction(&self, body: &Self::Form, at: Vec3, dir: Vec3) -> Result<[f64; 2], Self::Error>;
    /// How far `body`'s exact box reaches along `plane`'s normal from it, `[low, high]`.
    fn box_levels(&self, body: &Self::Form, plane: &Plane) -> Result<[f64; 2], Self::Error>;
    /// Whether some of `body` lies more than `tol` past `plane`, along its normal.
    fn reaches_past_plane(&self, body: &Self::Form, plane: &Plane, tol: f64) -> Result<bool, Self::Error>;
    /// How far `body` runs past `end` along `toward` (mm); 0 when none of it lies past.
    fn reach_past(&self, body: &Self::Form, end: Vec3, toward: Vec3) -> Result<f64, Self::Error>;
    /// The facts about each face of `body` against `pull`, in the body's face order: how it
    /// lies against the pull, its normals' proved angles to it, what keeps it from pulling free
    /// and the faces it is tangent to ([`crate::pull_side::FaceFacts`]). Exact, from the faces'
    /// surfaces; never a mesh.
    fn pull_side_facts(&self, body: &Self::Form, pull: &crate::pull_side::Pull) -> Result<Vec<crate::pull_side::FaceFacts>, Self::Error>;
    /// The faces of `body` in the plane `pull` starts from, by the way each faces; refused for a
    /// pull with no direction, as [`Measures::pull_side_facts`] refuses it.
    fn faces_on_pull_plane(&self, body: &Self::Form, pull: &crate::pull_side::Pull) -> Result<crate::pull_side::PlaneFaces, Self::Error>;
    /// Where `body` reaches `measure`'s best, then the best along each of `then` in turn among
    /// the parts that tied, over its faces `faces` and edges `edges` (record indices) with the
    /// edges and vertices that bound them, or the whole body where both are empty; parts within
    /// `tol` (mm) tie ([`crate::extreme::Extreme`]). Exact, on the body's own faces and edges;
    /// never a mesh. Refused for directions that do not each add one the earlier ones do not
    /// span (at most two after a direction, three after a distance), or an extreme the kernel
    /// cannot settle.
    fn extreme(
        &self,
        body: &Self::Form,
        faces: &[usize],
        edges: &[usize],
        measure: crate::extreme::ExtremeMeasure,
        then: &[Vec3],
        tol: f64,
    ) -> Result<crate::extreme::Extreme, Self::Error>;
}

/// Why a turn about an axis cannot make a side parallel to a line (`turn_to_parallel`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ParallelTurnError {
    /// The given normal is not square to the axis.
    NotASide,
    /// The axis, normal or line is a zero or non-finite vector.
    NotALine,
    /// The line runs along the axis: turning about the axis never makes a perpendicular direction
    /// parallel to it.
    AlongAxis,
}
